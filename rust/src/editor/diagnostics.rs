use super::*;
use crate::ui::ReportLine;
use padrelay::{
    axis::GYRO_REFERENCE,
    calibration::{Calibration, Category, DiagSnapshot, Sampler},
    health::{Health, Session, State},
    relay::OutputReport,
};
use std::{sync::mpsc, time::Duration};

#[derive(Default)]
pub(super) struct Tools {
    health: Option<SetupCheck>,
    ticket: u32,
    cal: Capture,
    monitor: Option<usize>,
    stats: DiagSnapshot,
    puck: Option<(usize, u32)>,
    signal: padrelay::signal::Reading,
    drawn: Option<Instant>,
    last_reading: Option<(Option<u32>, Option<padrelay::input::Frame>)>,
    new_stats: bool,
    suggestion: Option<[u8; 2]>,
}

struct SetupCheck {
    session: Session,
    scan: mpsc::Receiver<Health>,
    local: Option<Health>,
    deadline: Instant,
    report: Option<OutputReport>,
}

impl Tools {
    pub(super) fn report(&mut self, ticket: u32, report: OutputReport) {
        if ticket == self.ticket
            && let Some(check) = self.health.as_mut()
        {
            check.report = Some(report);
        }
    }
}

impl SetupCheck {
    // The local scan and the relay can finish in either order. A stalled
    // controller service must not hide the driver's status or a suggested fix.
    fn poll(&mut self, now: Instant) -> Result<Option<Health>, mpsc::TryRecvError> {
        if self.local.is_none() {
            match self.scan.try_recv() {
                Ok(health) => self.local = Some(health),
                Err(mpsc::TryRecvError::Empty) => return Ok(None),
                Err(e) => return Err(e),
            }
        }
        if self.report.is_none() && now < self.deadline {
            return Ok(None);
        }
        Ok(self.local.take().map(|mut health| {
            health.add_session(self.session, self.report);
            health
        }))
    }
}

#[derive(Default)]
struct Capture {
    sampler: Sampler,
    source: Option<(usize, u32)>,
    last_ms: Option<u64>,
    gyro_ns: Option<u64>,
    samples: u32,
}

struct ResultReading {
    calibration: Calibration,
    status: String,
    suggested: Option<[u8; 2]>,
}

fn category(tab: i32) -> Category {
    match tab {
        1 => Category::Triggers,
        2 => Category::Gyro,
        _ => Category::Sticks,
    }
}

impl Capture {
    fn start(&mut self, tab: i32, slot: usize, id: u32, now: u64) {
        *self = Self {
            source: Some((slot, id)),
            ..Default::default()
        };
        match category(tab) {
            Category::Sticks => self.sampler.start_sticks(now, 0),
            Category::Triggers => self.sampler.start_triggers(),
            Category::Gyro => self.sampler.start_gyro(now, 0),
        }
    }
    fn push(&mut self, slot: usize, s: &Snapshot) -> Result<(), String> {
        if self.source.is_none() {
            return Ok(());
        }
        if s.ids[slot].map(|id| (slot, id)) != self.source || s.frames[slot].is_none() {
            *self = Self::default();
            return Err(
                "Controller changed. Start another measurement with the selected pad.".into(),
            );
        }
        if self.last_ms != Some(s.time_ms) {
            self.last_ms = Some(s.time_ms);
            let frame = &s.frames[slot].unwrap();
            if self.sampler.gyro_active() {
                if let Some(ns) = frame.gyro_ns
                    && (ns == 0 || self.gyro_ns == Some(ns))
                {
                    return Ok(());
                }
                self.gyro_ns = frame.gyro_ns;
            }
            self.sampler.push(frame);
            self.samples += 1;
        }
        Ok(())
    }
    fn done(&self, now: u64) -> bool {
        self.sampler.sticks_ready(now) || self.sampler.gyro_ready(now)
    }
    fn progress(&self, now: u64) -> f32 {
        if self.sampler.triggers_active() {
            return (0..2)
                .filter_map(|i| self.sampler.trigger_live(i))
                .map(|v| v.peak_percent as f32 / 200.0)
                .sum();
        }
        self.sampler
            .stick_progress(now)
            .max(self.sampler.gyro_progress(now)) as f32
    }
    fn finish(&mut self, mut calibration: Calibration) -> Result<ResultReading, String> {
        let mut run = std::mem::take(self);
        if run.source.is_none() || run.samples < 8 {
            return Err("Too few controller readings. Please measure again.".into());
        }
        let mut suggested = None;
        let status = if run.sampler.sticks_active() {
            let sticks = run.sampler.finish_sticks();
            if !sticks.iter().all(|r| r.usable()) {
                return Err(
                    "The sticks moved during capture. Let go of both sticks and measure again."
                        .into(),
                );
            }
            calibration.adopt_sticks(sticks);
            let [left, right] = sticks.map(|s| s.recommended_deadzone);
            suggested = Some([left, right]);
            format!(
                "Centers measured. Suggested deadzones for this set are {left}% left and {right}% right."
            )
        } else if run.sampler.gyro_active() {
            let gyro = run.sampler.finish_gyro();
            if !gyro.usable() {
                return Err(
                    "The pad moved during capture. Place it on a still surface and try again."
                        .into(),
                );
            }
            calibration.adopt_gyro(gyro);
            "Bias measured. Tilt the pad and check the corrected reading.".to_owned()
        } else {
            let triggers = run.sampler.finish_triggers();
            if !triggers.iter().all(|t| t.usable()) {
                return Err("Capture both triggers from rest to full pull. The previous ranges are unchanged.".into());
            }
            calibration.adopt_triggers(triggers);
            "Both ranges measured. Check that the green bars reach 100% at full pull.".to_owned()
        };
        Ok(ResultReading {
            calibration,
            status,
            suggested,
        })
    }
}

fn puck_summary(reading: padrelay::signal::Reading) -> String {
    let current = reading.dbm.map_or_else(
        || "Signal unavailable".to_string(),
        |v| format!("Signal {v} dBm"),
    );
    let range = match (reading.min, reading.max) {
        (Some(min), Some(max)) if min != max => format!("   ·   Range {min} to {max} dBm"),
        _ => String::new(),
    };
    format!(
        "Puck   ·   {current}{range}   ·   {} reports   ·   {} timeouts",
        reading.packets, reading.timeouts
    )
}

fn small_ms(ns: u64) -> String {
    if ns == 0 {
        "—".into()
    } else {
        format!("{:.2} ms", ns as f64 / 1e6)
    }
}

impl Editor {
    pub(super) fn setup(&mut self, w: &App) -> Result<(), String> {
        w.set_page("health".into());
        self.version.clear_signin_error(w);
        self.check_setup(w)
    }

    /// Check setup and the Guide share one scan.
    pub(super) fn check_setup(&mut self, w: &App) -> Result<(), String> {
        if self.tools.health.is_some() {
            return Ok(());
        }
        self.scan_setup(w)
    }

    pub(super) fn recheck_after_signin(&mut self, w: &App) {
        // Supersede any scan begun while Windows was still applying the change.
        // Keep a failure message next to the newly offered action.
        if let Err(error) = self.scan_setup(w) {
            w.set_hint(error.into());
        }
    }

    fn scan_setup(&mut self, w: &App) -> Result<(), String> {
        let session = self.route.session(self.shell.offline);
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("setup-check".into())
            .spawn(move || {
                let _ = tx.send(Health::scan_for(session));
            })
            .map_err(|e| e.to_string())?;
        self.tools.ticket = self.tools.ticket.wrapping_add(1);
        let mut deadline = Instant::now();
        if self.client.is_some() && self.send(Request::CheckOutput(self.tools.ticket)).is_ok() {
            deadline += Duration::from_millis(1500);
        }
        self.tools.health = Some(SetupCheck {
            session,
            scan: rx,
            deadline,
            local: None,
            report: None,
        });
        w.set_checking(true);
        w.set_setup_state(3);
        w.set_setup_summary("".into());
        w.set_setup_lines(Default::default());
        if w.get_page() == "health" && w.get_signin_error().is_empty() {
            w.set_hint("Checking local setup…".into());
        }
        Ok(())
    }
    pub(super) fn signal(&self) -> padrelay::signal::Reading {
        match self.tools.puck {
            Some((i, id)) if i == self.slot && self.snapshot.ids[i] == Some(id) => {
                self.tools.signal
            }
            _ => Default::default(),
        }
    }
    pub(super) fn display_signal(
        &mut self,
        slot: usize,
        id: u32,
        reading: padrelay::signal::Reading,
    ) {
        if self.tools.puck == Some((slot, id)) && self.snapshot.ids[slot] == Some(id) {
            self.tools.signal = reading;
            self.tools.new_stats = true;
        }
    }
    pub(super) fn diagnostic_tick(&mut self, w: &App) {
        if let Some(check) = &mut self.tools.health {
            match check.poll(Instant::now()) {
                Ok(Some(health)) => {
                    let problem = health.lines.iter().find(|l| l.state == State::Warning);
                    w.set_setup_state(if problem.is_some() { 2 } else { 1 });
                    w.set_setup_headline(problem.map_or("", |l| l.title.as_ref()).into());
                    w.set_setup_summary(health.summary().into());
                    w.set_setup_lines(model(health.lines.into_iter().map(|line| ReportLine {
                        fix: line.fix().map_or("", super::repair::key).into(),
                        title: line.title.into(),
                        detail: line.detail.into(),
                        severity: match line.state {
                            State::Good => 0,
                            State::Info => 1,
                            State::Warning => 2,
                        },
                    })));
                    self.tools.health = None;
                    w.set_checking(false);
                    if w.get_page() == "health" && w.get_signin_error().is_empty() {
                        w.set_hint("Check complete. The summary leaves out personal paths.".into());
                    }
                }
                Ok(None) => {}
                Err(_) => {
                    self.tools.health = None;
                    w.set_checking(false);
                    w.set_setup_state(0);
                    if w.get_page() == "health" {
                        w.set_hint("Setup check was interrupted. Try Check again.".into());
                    }
                }
            }
        }
        let active = w.get_page() == "cal";
        let watch = self.snapshot.ids[self.slot]
            .filter(|_| {
                self.client.is_some()
                    && !w.get_playing()
                    && !self.opening
                    && self.snapshot.devices[self.slot].puck()
            })
            .map(|id| (self.slot, id));
        if watch != self.tools.puck {
            self.tools.signal = Default::default();
            self.tools.puck = watch;
            if self.client.is_some()
                && let Err(e) = self.send(Request::Signal(watch, false))
            {
                w.set_hint(e.into());
            }
        }
        let monitor = (self.client.is_some()
            && !w.get_playing()
            && !self.opening
            && (active || w.get_testing())
            && self.snapshot.ids[self.slot].is_some())
        .then_some(self.slot);
        if monitor != self.tools.monitor {
            if self.client.is_some()
                && let Err(e) = self.send(Request::Monitor(monitor))
            {
                w.set_hint(e.into());
            }
            self.tools.stats = DiagSnapshot::default();
            self.tools.monitor = monitor;
            w.set_diagnostic("".into());
        }
        if !active {
            if self.tools.cal.source.is_some() {
                self.end_capture(w);
            }
            return;
        }
        let now = self.snapshot.time_ms * 1_000_000;
        if self.tools.cal.source.is_some() {
            if let Err(e) = self.tools.cal.push(self.slot, &self.snapshot) {
                self.end_capture(w);
                w.set_cal_status(e.into());
            } else if self.tools.cal.done(now) {
                self.finish_measure(w);
            } else {
                w.set_cal_progress(self.tools.cal.progress(now));
            }
        }
        let raw = (
            self.snapshot.ids[self.slot],
            self.snapshot.frames[self.slot],
        );
        if !self.tools.new_stats && self.tools.last_reading == Some(raw) && !w.get_cal_running() {
            return;
        }
        if self
            .tools
            .drawn
            .is_none_or(|v| v.elapsed() >= Duration::from_millis(33))
        {
            self.draw_cal(w);
        }
    }
    pub(super) fn display_stats(&mut self, w: &App, slot: usize, id: u32, stats: DiagSnapshot) {
        if slot != self.slot || self.snapshot.ids[slot] != Some(id) {
            return;
        }
        self.tools.new_stats = w.get_cal_tab() == 3;
        self.tools.stats = stats;
        if w.get_testing() {
            w.set_delay_reading(self.preview.timing().into());
            w.set_diagnostic(if stats.streaming && stats.rate_hz > 0.0 {
                format!(
                    "Input events   {:.0} Hz  ·  {} average interval",
                    stats.rate_hz,
                    small_ms(stats.avg_interval_ns)
                )
                .into()
            } else {
                "Move a stick to measure input intervals.".into()
            });
        }
    }
    pub(super) fn calibration_tab(&mut self, w: &App, tab: i32) {
        self.end_capture(w);
        let tab = if self.route.steam() { 3 } else { tab };
        self.tools.suggestion = None;
        w.set_cal_recommend(false);
        w.set_cal_tab(tab.clamp(0, 3));
        w.set_cal_status(match tab {
            1=>"Start at rest, squeeze both triggers fully and release them. Then finish the capture.",
            2=>"Set the controller on a still, flat surface before measuring.",
            3=>"Move your sticks to see input timing.",
            _=>"Let go of both sticks and leave the controller still for 1.5 seconds.",
        }.into());
        self.draw_cal(w);
    }
    fn end_capture(&mut self, w: &App) {
        self.tools.cal = Capture::default();
        w.set_cal_running(false);
        w.set_cal_progress(0.0);
    }
    fn finish_measure(&mut self, w: &App) {
        let result = self
            .tools
            .cal
            .finish(self.book.library.calibration[self.slot]);
        self.end_capture(w);
        match result {
            Ok(reading) => {
                self.apply_measure(w, reading.calibration);
                self.tools.suggestion = reading.suggested;
                w.set_cal_recommend(reading.suggested.is_some());
                w.set_cal_status(reading.status.into());
            }
            Err(e) => w.set_cal_status(e.into()),
        }
    }
    fn apply_measure(&mut self, w: &App, cal: Calibration) {
        if cal == self.book.library.calibration[self.slot] {
            return;
        }
        self.book.remember(self.layer, self.source, true, "");
        self.book.library.calibration[self.slot] = cal;
        self.restart(w);
        w.set_hint("Calibration stays on this computer. Test it before saving.".into());
    }
    pub(super) fn cal_command(&mut self, w: &App, key: &str) -> Result<(), String> {
        let tab = w.get_cal_tab();
        if self.route.steam()
            && (matches!(key, "cal-start" | "cal-done") || (key == "cal-reset" && tab != 3))
        {
            return Err("Choose PadRelay input to calibrate a physical controller.".into());
        }
        match key {
            "cal" => {
                w.set_page("cal".into());
                self.calibration_tab(w, 0);
                w.set_hint(
                    if self.route.steam() {
                        "Steam handles calibration. Choose PadRelay input to measure your controller."
                    } else {
                        "Calibration applies to this pad number in every game. Choose Save to keep it."
                    }.into(),
                );
            }
            "cal-start" => {
                let id =
                    self.snapshot.ids[self.slot].ok_or("Connect a controller to measure it.")?;
                if tab == 2 && !self.snapshot.devices[self.slot].gyro {
                    return Err("No gyro is available for this controller.".into());
                }
                self.tools
                    .cal
                    .start(tab, self.slot, id, self.snapshot.time_ms * 1_000_000);
                w.set_cal_running(true);
                self.tools.suggestion = None;
                w.set_cal_recommend(false);
                w.set_cal_status(
                    if tab == 1 {
                        "Squeeze both triggers to the end, release, then choose Finish capture."
                    } else {
                        "Measuring… Keep the controller still."
                    }
                    .into(),
                );
            }
            "cal-done" if self.tools.cal.sampler.triggers_active() => {
                self.tools.cal.push(self.slot, &self.snapshot)?;
                self.finish_measure(w);
            }
            "cal-cancel" => self.calibration_tab(w, tab),
            "cal-reset" if tab == 3 => {
                self.tools.stats = DiagSnapshot::default();
                if self.client.is_some() {
                    self.send(Request::Monitor(Some(self.slot)))?;
                    if self.tools.puck.is_some() {
                        self.send(Request::Signal(self.tools.puck, true))?;
                    }
                }
            }
            "cal-reset" => {
                let mut cal = self.book.library.calibration[self.slot];
                cal.reset(category(tab));
                self.apply_measure(w, cal);
                self.calibration_tab(w, tab);
            }
            "cal-apply" if tab == 0 => {
                if let Some(zones) = self.tools.suggestion.take() {
                    let mut next = self.book.profile().layout.clone();
                    for (i, deadzone) in zones.into_iter().enumerate() {
                        let mut a = next.axis(self.layer, i);
                        a.deadzone = deadzone;
                        next.set_axis(self.layer, i, a)?;
                    }
                    self.record();
                    self.book.profile_mut().layout = next;
                    self.restart(w);
                    w.set_cal_recommend(false);
                    w.set_cal_status("Suggested deadzones applied to this set.".into());
                }
            }
            _ if key.starts_with("gyro-speed-") => {
                let speed = match key {
                    "gyro-speed-0" => 60,
                    "gyro-speed-1" => 100,
                    "gyro-speed-2" => 165,
                    "gyro-speed-3" => 230,
                    _ => return Ok(()),
                };
                let mut a = self.book.profile().layout.axis(self.layer, 6);
                if a.sensitivity != speed {
                    a.sensitivity = speed;
                    self.record();
                    self.book.profile_mut().layout.set_axis(self.layer, 6, a)?;
                    self.restart(w);
                }
                w.set_cal_status(format!("Gyro sensitivity is {speed}% in this set.").into());
            }
            _ => {}
        }
        self.draw_cal(w);
        Ok(())
    }

    fn draw_cal(&mut self, w: &App) {
        self.tools.drawn = Some(Instant::now());
        self.tools.last_reading = Some((
            self.snapshot.ids[self.slot],
            self.snapshot.frames[self.slot],
        ));
        self.tools.new_stats = false;
        let info = self.snapshot.devices[self.slot];
        let tab = w.get_cal_tab();
        let connected = self.snapshot.frames[self.slot].is_some();
        let pad = if connected {
            format!("Pad {}   ·   {}", self.slot + 1, info.connection())
        } else {
            format!("Pad {}   ·   Offline", self.slot + 1)
        };
        w.set_cal_pad(pad.clone().into());
        w.set_cal_ready(connected && (tab != 2 || info.gyro));
        let raw = self.snapshot.frames[self.slot].unwrap_or_default();
        let cal = self.calibration();
        let corrected = cal.apply(&raw);
        let mut values = [0.0f32; 10];
        let mut labels = std::array::from_fn::<_, 4, _>(|_| String::new());
        let l = &self.book.profile().layout;
        match tab {
            1 => {
                for (side, label) in labels.iter_mut().enumerate().take(2) {
                    let i = side * 5;
                    let axis = l.axis(self.layer, side + 2);
                    let before = raw.axes[4 + side].max(0) as f32 / 32767.0;
                    let after = corrected.axes[4 + side].max(0) as f32 / 32767.0;
                    values[i..i + 4].copy_from_slice(&[
                        before,
                        after,
                        axis.soft_threshold() as f32 / 100.0,
                        axis.threshold as f32 / 100.0,
                    ]);
                    let (floor, ceil) = cal.triggers[side].span();
                    *label = if w.get_cal_running() {
                        let v = self.tools.cal.sampler.trigger_live(side).unwrap();
                        format!(
                            "Rest {}%    ·    Peak {}%\nCurrently {:.0}%",
                            v.rest_percent,
                            v.peak_percent,
                            before * 100.0
                        )
                    } else {
                        format!(
                            "Raw {:.0}%   ·   Corrected {:.0}%\nRange {floor}% to {ceil}%",
                            before * 100.0,
                            after * 100.0
                        )
                    };
                }
            }
            2 => {
                values[..5].copy_from_slice(&[
                    -raw.gyro[1] / GYRO_REFERENCE,
                    -raw.gyro[0] / GYRO_REFERENCE,
                    -corrected.gyro[1] / GYRO_REFERENCE,
                    -corrected.gyro[0] / GYRO_REFERENCE,
                    l.axis(self.layer, 6).gyro_deadzone_rad() / GYRO_REFERENCE,
                ]);
                let [pitch, yaw, roll] = corrected.gyro.map(f32::to_degrees);
                labels[0] = format!(
                    "Corrected pitch {pitch:.1}°/s    ·    Yaw {yaw:.1}°/s    ·    Roll {roll:.1}°/s\nStored bias {:.2}°/s",
                    cal.gyro.magnitude().to_degrees()
                );
            }
            3 => {
                let d = self.tools.stats;
                let rate = if d.streaming && d.rate_hz > 0.0 {
                    format!("{:.0} Hz", d.rate_hz)
                } else {
                    "—".to_string()
                };
                labels = [
                    rate,
                    small_ms(d.avg_interval_ns),
                    small_ms(d.peak_interval_ns),
                    d.total_gaps.to_string(),
                ];
                w.set_cal_intervals(model(d.recent().iter().map(|n| *n as f32 / 1_000_000.0)));
                let status = if !connected {
                    "Connect a controller to see timing and battery readings.".into()
                } else if !d.streaming {
                    "Move a stick or press a button to measure input intervals.".into()
                } else {
                    let battery = if raw.battery >= 0 {
                        format!("{}% battery", raw.battery)
                    } else {
                        "Battery unavailable".into()
                    };
                    format!(
                        "{battery}    ·    {} events    ·    Gap threshold {}    ·    Longest gap {}",
                        d.total_reports,
                        small_ms(d.gap_threshold_ns),
                        small_ms(d.max_gap_ns)
                    )
                };
                let status = if info.puck() {
                    format!("{status}\n{}", puck_summary(self.signal()))
                } else {
                    status
                };
                w.set_cal_status(status.clone().into());
                w.set_cal_report(if connected{
                    format!("PadRelay {}\n{pad}\nEvent rate {}\nAverage interval {}\nLongest interval {}\nGaps {}\n{status}",padrelay::build_label(),labels[0],labels[1],labels[2],labels[3]).into()
                }else{"".into()});
            }
            _ => {
                for (side, label) in labels.iter_mut().enumerate().take(2) {
                    let i = side * 5;
                    let index = side * 2;
                    let deadzone = l.axis(self.layer, side).deadzone;
                    values[i..i + 5].copy_from_slice(&[
                        raw.axes[index] as f32 / 32767.0,
                        raw.axes[index + 1] as f32 / 32767.0,
                        corrected.axes[index] as f32 / 32767.0,
                        corrected.axes[index + 1] as f32 / 32767.0,
                        deadzone as f32 / 100.0,
                    ]);
                    let (x, y) = cal.sticks[side].percent();
                    *label = format!(
                        "Center {x:.1}%, {y:.1}%   ·   Deadzone {deadzone}%\nCorrected X {:.1}%    Y {:.1}%",
                        values[i + 2] * 100.0,
                        values[i + 3] * 100.0
                    );
                }
            }
        }
        if !connected && tab != 3 {
            labels[0] = "Connect a controller to measure".to_owned();
            labels[1] = labels[0].clone();
        } else if tab == 2 && !info.gyro {
            labels[0] = "Gyroscope unavailable".to_owned();
        }
        w.set_cal_values(model(values.into_iter()));
        w.set_cal_readings(strings(labels));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use padrelay::input::Frame;
    #[test]
    fn local_setup_results_survive_a_slow_or_restarted_reader() {
        let now = Instant::now();
        let start = || {
            let (tx, scan) = mpsc::channel();
            let probe = SetupCheck {
                session: Session::Reader(padrelay::input::Source::Direct),
                scan,
                deadline: now + Duration::from_millis(1500),
                local: None,
                report: None,
            };
            (
                tx,
                Tools {
                    ticket: 101,
                    health: Some(probe),
                    ..Default::default()
                },
            )
        };
        let local = || Health {
            lines: vec![padrelay::health::Line {
                title: "Test driver".into(),
                detail: "Local result".into(),
                state: State::Good,
            }],
        };
        let (tx, mut t) = start();
        tx.send(local()).unwrap();
        t.report(100, OutputReport::default());
        let pending = t.health.as_mut().unwrap();
        assert!(pending.poll(now).unwrap().is_none());
        let text = pending.poll(pending.deadline).unwrap().unwrap().summary();
        assert!(text.contains("did not reply") && text.contains("Local result"));

        for local_first in [false, true] {
            let (tx, mut t) = start();
            if local_first {
                tx.send(local()).unwrap();
                assert!(t.health.as_mut().unwrap().poll(now).unwrap().is_none());
            }
            t.report(101, OutputReport::default());
            if !local_first {
                assert!(t.health.as_mut().unwrap().poll(now).unwrap().is_none());
                tx.send(local()).unwrap();
            }
            let text = t
                .health
                .as_mut()
                .unwrap()
                .poll(now)
                .unwrap()
                .unwrap()
                .summary();
            assert!(text.contains("Waiting for a controller") && text.contains("Local result"));
            assert!(!text.contains("did not reply"));
        }
    }

    #[test]
    fn stale_puck_data_never_claims_a_current_signal() {
        let mut meter = padrelay::signal::Reading {
            dbm: Some(-54),
            min: Some(-68),
            max: Some(-50),
            packets: 11,
            timeouts: 0,
        };
        let good = puck_summary(meter);
        assert!(good.contains("-54 dBm") && good.contains("-68 to -50"));
        meter.dbm = None;
        meter.timeouts = 1;
        let stale = puck_summary(meter);
        assert!(
            stale.contains("unavailable") && stale.contains("11 reports") && !stale.contains("-54")
        );
    }
    fn frame(id: u32, ms: u64, pos: i16) -> Snapshot {
        let mut s = Snapshot {
            time_ms: ms,
            ..Default::default()
        };
        s.ids[1] = Some(id);
        s.frames[1] = Some(Frame {
            axes: [pos, 0, 0, pos, 0, 0],
            ..Default::default()
        });
        s
    }

    #[test]
    fn gyro_calibration_needs_distinct_sensor_samples() {
        let mut cap = Capture::default();
        cap.start(2, 1, 9, 0);
        for ms in 0..100 {
            let mut s = frame(9, ms * 15, 0);
            s.frames[1].as_mut().unwrap().gyro_ns = Some(if ms < 4 { 12345 } else { 0 });
            cap.push(1, &s).unwrap();
        }
        assert_eq!(cap.samples, 1);
        assert!(cap.finish(Calibration::default()).is_err());
    }

    #[test]
    fn cannot_calibrate_a_stale_or_replaced_controller() {
        let mut cap = Capture::default();
        cap.start(0, 1, 9, 0);
        for _ in 0..100 {
            cap.push(1, &frame(9, 0, 500)).unwrap();
        }
        assert!(cap.finish(Calibration::default()).is_err());
        cap.start(0, 1, 9, 0);
        cap.push(1, &frame(9, 1200, 500)).unwrap();
        assert!(cap.push(1, &frame(10, 1300, 500)).is_err());
        assert!(cap.source.is_none());
        assert!(cap.finish(Calibration::default()).is_err());
        cap.start(1, 1, 10, 0);
        assert!(cap.push(1, &Snapshot::default()).is_err());
        assert!(cap.source.is_none());
    }

    #[test]
    fn rest_capture_yields_corrected_axes_and_rejects_motion() {
        let mut cap = Capture::default();
        for drift in [1600, 20000] {
            cap.start(0, 1, 3, 0);
            for n in 0..100 {
                cap.push(1, &frame(3, n * 15, drift)).unwrap();
            }
            assert!(cap.done(1_500_000_000));
            let result = cap.finish(Calibration::default());
            if drift > 10000 {
                assert!(result.is_err());
            } else {
                let r = result.unwrap();
                assert!(r.suggested.is_some());
                assert!(
                    r.calibration
                        .apply(&frame(3, 0, drift).frames[1].unwrap())
                        .axes[0]
                        .abs()
                        < 2
                );
            }
        }
    }
}
