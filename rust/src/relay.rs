//! The relay owns SDL on its main thread. Editing pauses input while keeping
//! existing Xbox endpoints connected to the game. The editor gets snapshots,
//! never raw handles. Its closed control pipe stops all input.
pub mod client;
mod delivery;
mod finder;
mod pointer;
mod sounds;
mod use_notice;
pub use finder::{Find, FindStatus};
pub use sounds::Audition;
pub use use_notice::InputStatus;
mod timing;
use crate::{
    actions::{EDITOR, OPEN_BIG_PICTURE, Outputs, TOGGLE_OSK},
    axis::{Axis, Target, activation::DesktopButtons},
    calibration::DiagSnapshot,
    desktop::{Desktop, DesktopState},
    feedback,
    input::{DeviceInfo, Frame, Input, Protection, Source},
    profiles::{Library, Store, root},
    runtime::{GyroKeys, Mapper, Sample, sdl_path},
};
pub use delivery::{Delivery, OutputReport};
use delivery::{Fault, PendingDesktop};
use serde::{Deserialize, Serialize};
use std::{
    io::{BufRead, Read, Write},
    sync::mpsc::{self, Receiver, TryRecvError},
    time::Duration,
};
pub use timing::Observation;
#[cfg(windows)]
pub(crate) use timing::edge_ms;

#[cfg(target_os = "linux")]
use crate::linux_output::Output;
#[cfg(windows)]
use crate::windows_output::Output;

pub const SLOTS: usize = 4;
pub type Choices = [usize; SLOTS];
type Frames = [Option<Frame>; SLOTS];
type Ids = [Option<u32>; SLOTS];

#[derive(Serialize, Deserialize, Debug)]
pub enum Request {
    WatchUse(Option<u32>),
    SoundCues(Box<[crate::sounds::Cue; 3]>),
    BlockGoodbye(bool),
    PreviewSound(Audition),
    StopSound,
    Locate(Find),
    StopLocator,
    CheckOutput(u32),
    RetryOutput(Option<usize>),
    Play(Choices, [u8; 32]),
    /// The desktop editor confirms focus with Pause. A terminal session
    /// instead stops immediately to hand off to a separate editor process.
    PlayWithEditor(Choices, [u8; 32], [bool; SLOTS]),
    Switch(Choices),
    Monitor(Option<usize>),
    Signal(Option<(usize, u32)>, bool),
    /// Move the desktop pointer with the right pad in PadRelay's own window.
    Navigate(Option<Reach>),
    Pause,
    Rumble {
        slot: usize,
        low: u16,
        high: u16,
        ms: u32,
    },
}

/// How far the pointer goes while editing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Reach {
    /// The editor. Its dialogs belong to the same process.
    pub process: u32,
    /// R2 clicks, except while its own range is being measured.
    pub trigger: bool,
    /// The pointer is over the editor. Windows looks for itself.
    pub over: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub ids: Ids,
    pub frames: Frames,
    pub devices: [DeviceInfo; SLOTS],
    pub observation: Option<Observation>,
    pub time_ms: u64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Edge {
    pub slot: usize,
    pub id: u32,
    pub frame: Frame,
    pub time_ms: u64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct EditorShortcut {
    pub player: usize,
    pub id: u32,
    pub profile: usize,
    pub layer: usize,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Notice {
    Protection([Protection; SLOTS]),
    /// Which pads aim the pointer in the editor right now.
    Pointing([bool; SLOTS]),
    OpenEditor(EditorShortcut),
    OpenBigPicture,
    OpenApp {
        profile: usize,
        layer: usize,
        source: usize,
        fingerprint: [u8; 32],
    },
    FirstUse(u32, InputStatus),
    SoundPreview(u32, FindStatus),
    Speaker(crate::sounds::Event),
    Finder(u32, FindStatus),
    Output(u32, Box<OutputReport>),
    Input(Box<Snapshot>, Vec<Edge>),
    Started,
    Signal {
        slot: usize,
        id: u32,
        reading: crate::signal::Reading,
    },
    Timing {
        slot: usize,
        id: u32,
        stats: Box<DiagSnapshot>,
    },
    Editing {
        player: Option<usize>,
        profile: usize,
        layers: [usize; SLOTS],
        state: Box<Snapshot>,
    },
    Set {
        player: usize,
        profile: usize,
        previous: usize,
        layer: usize,
    },
    Warning(String),
    Error(String),
}

/// Avoid turning an existing hold into a new press or release in a different
/// profile. Movement should resume immediately. Stick gestures bound to
/// mouse or D-pad actions must return to center before beginning a new press.
#[derive(Default)]
pub(crate) struct Gate {
    initial: Option<Frame>,
    modifiers: u64,
    buttons: u64,
    sticks: [Option<Axis>; 2],
    triggers: [bool; 2],
    pads: [bool; 2],
}

impl Gate {
    pub(crate) fn at(f: &Frame) -> Self {
        Self {
            initial: Some(*f),
            modifiers: 0,
            buttons: f.buttons,
            sticks: [None; 2],
            triggers: std::array::from_fn(|i| f.axes[i + 4] > 512),
            pads: f.pads.map(|p| p.is_some()),
        }
    }
    fn deflected(f: &Frame, i: usize, axis: Axis) -> bool {
        let x = f32::from(f.axes[2 * i]) / 32768.0;
        let y = f32::from(f.axes[2 * i + 1]) / 32768.0;
        axis.vector(x, y) != [0.0; 2]
    }

    pub(crate) fn filter(&mut self, mapper: &mut Mapper, mut f: Frame, now: u64) -> (Frame, u64) {
        if let Some(initial) = self.initial.take() {
            let (modifiers, axes) = mapper.resume(&initial, now);
            self.modifiers = modifiers;
            for (i, axis) in axes.into_iter().enumerate() {
                if matches!(axis.target, Target::DPad | Target::Mouse)
                    && Self::deflected(&initial, i, axis)
                {
                    self.sticks[i] = Some(axis);
                }
            }
        }
        if self.modifiers != 0 {
            self.modifiers &= mapper.held_modifiers(&f);
        }
        self.buttons &= f.buttons;
        f.buttons &= !self.buttons;
        for i in 0..2 {
            if let Some(axis) = self.sticks[i] {
                if !Self::deflected(&f, i, axis) {
                    self.sticks[i] = None;
                }
                f.axes[i * 2..i * 2 + 2].fill(0);
            }
            if self.triggers[i] {
                self.triggers[i] = f.axes[4 + i] > 512;
                f.axes[4 + i] = 0;
            }
            if self.pads[i] {
                self.pads[i] = f.pads[i].is_some();
                f.pads[i] = None;
            }
        }
        (f, self.modifiers)
    }
}

/// Held keys are a union. Relative motion and wheel steps belong to the pad
/// generating the event and must never be replayed from another player's state.
#[derive(Default)]
struct DesktopMerge {
    held: [DesktopState; SLOTS],
    last: DesktopState,
    emitted: DesktopButtons,
    settling: [DesktopButtons; SLOTS],
    released: Option<std::time::Instant>,
}
impl DesktopMerge {
    fn update(&mut self, slot: usize, actions: Outputs) -> DesktopState {
        let next = actions.desktop();
        let wheel = next.mouse & !self.held[slot].mouse & 0x60;
        self.held[slot] = next;
        let mut merged = DesktopState::default();
        for player in &self.held {
            for (key, bits) in merged.keys.iter_mut().zip(player.keys) {
                *key |= bits;
            }
            merged.mouse |= player.mouse & 31;
        }
        merged.mouse |= wheel;
        merged
    }
    // Desktop APIs include our own synthetic key and mouse presses. Only the
    // originating mapper can use them, via its same-frame action report.
    // A release can precede the next X11 reply, or a complete tap can fall
    // between two samples of a sibling. Require a fresh up before rearming.
    fn physical(&mut self, slot: usize, down: DesktopButtons, fresh: bool) -> DesktopButtons {
        let waiting = &mut self.settling[slot];
        let physical = down.without(self.emitted.union(*waiting));
        if fresh {
            *waiting = waiting.intersection(down);
        }
        physical
    }

    fn record_keys(&mut self, merged: DesktopState) {
        let emitted = DesktopButtons::emitted(merged);
        let released = self.emitted.without(emitted);
        if !released.is_empty() {
            for waiting in &mut self.settling {
                *waiting = waiting.union(released);
            }
            self.released = Some(std::time::Instant::now());
        }
        self.emitted = emitted;
    }

    fn send(
        &mut self,
        desktop: &mut impl Devices,
        slot: usize,
        actions: Outputs,
        motion: [i32; 2],
        toggle_osk: bool,
    ) -> Result<(), String> {
        let merged = self.update(slot, actions);
        if merged != self.last || motion != [0; 2] {
            desktop.keys(merged, motion)?;
            if merged != self.last {
                self.record_keys(merged);
            }
            self.last = merged;
        }
        if merged.mouse & 0x60 != 0 {
            self.last.mouse &= 31;
            desktop.keys(self.last, [0; 2])?;
        }
        #[cfg(windows)]
        if toggle_osk {
            let mut chord = self.last;
            for vk in crate::desktop::OSK_CHORD_KEYS {
                chord = chord.with_vk(vk);
            }
            desktop.keys(chord, [0; 2])?;
            desktop.keys(self.last, [0; 2])?;
        }
        #[cfg(not(windows))]
        let _ = toggle_osk;
        Ok(())
    }
}

trait Devices {
    fn send(&mut self, slot: usize, buttons: u64, axes: [i16; 6]) -> Result<(), String>;
    fn keys(&mut self, held: DesktopState, motion: [i32; 2]) -> Result<(), String>;
    fn unplug(&mut self, slot: usize);
    fn pause(&mut self) -> Result<(), String>;
}

#[derive(Default)]
struct Player {
    block_goodbye: bool,
    editor_down: bool,
    osk_down: bool,
    big_picture_down: bool,
    mapper: Option<Mapper>,
    gyro_keys: GyroKeys,
    profile: usize,
    gate: Gate,
    layer: usize,
}

#[derive(Default)]
struct Play {
    running: bool,
    editor_attached: bool,
    xbox_only: [bool; SLOTS],
    players: [Player; SLOTS],
    merge: DesktopMerge,
}
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
struct SampleEvents {
    open_editor: bool,
    open_big_picture: bool,
    app_presses: u64,
    set: Option<usize>,
}

impl SampleEvents {
    #[cfg(test)]
    const fn is_none(self) -> bool {
        !self.open_editor && !self.open_big_picture && self.app_presses == 0 && self.set.is_none()
    }
}

// The relay may add pointer controls to a shared layout at sign-in. Resolve the
// override per slot, including when a mapper is recreated after reconnect.
fn play_profile(lib: &Library, index: usize, xbox_only: bool) -> &crate::profiles::Profile {
    static XBOX: std::sync::LazyLock<crate::profiles::Profile> =
        std::sync::LazyLock::new(Default::default);
    if xbox_only {
        &XBOX
    } else {
        lib.profile(index).expect("validated profile")
    }
}

impl Play {
    /// A saved edit to one profile must not release held controls, restart
    /// repeat timers or unlatch toggles for players using other profiles.
    fn changed_slots(&self, old: &Library, next: &Library, choices: Choices) -> [bool; SLOTS] {
        std::array::from_fn(|slot| {
            let profile = self.players[slot].profile;
            !self.running
                || choices[slot] != profile
                || next.calibration[slot] != old.calibration[slot]
                || next.profile(profile) != old.profile(profile)
        })
    }

    fn select(
        &mut self,
        devices: &mut impl Devices,
        lib: &Library,
        profiles: Choices,
        frames: &Frames,
        reset: [bool; SLOTS],
    ) -> Result<(), String> {
        if profiles.iter().any(|&n| lib.profile(n).is_none()) {
            return Err("That game’s controls no longer exist. Quit PadRelay in Settings, then open it again.".into());
        }
        for (slot, &profile) in profiles.iter().enumerate() {
            let p = &mut self.players[slot];
            if !reset[slot] && p.profile == profile {
                continue;
            }
            if self.running {
                self.merge
                    .send(devices, slot, Outputs::default(), [0; 2], false)?;
                if frames[slot].is_some() {
                    devices.send(slot, 0, [0; 6])?;
                }
            }
            let data = play_profile(lib, profile, self.xbox_only[slot]);
            self.merge.settling[slot] = DesktopButtons::default();
            *p = Player {
                block_goodbye: crate::sounds::Settings::blocked_by(&data.layout),
                editor_down: false,
                osk_down: false,
                big_picture_down: false,
                mapper: Some(Mapper::new(&data.layout, data.tuning.clone())),
                gyro_keys: GyroKeys::default(),
                profile,
                gate: frames[slot].as_ref().map_or_else(Gate::default, |f| {
                    Gate::at(&lib.calibration[slot].for_mapping(f))
                }),
                layer: 0,
            };
        }
        self.running = true;
        Ok(())
    }
    fn disconnect(&mut self, devices: &mut impl Devices, slot: usize) -> Result<(), String> {
        devices.unplug(slot);
        self.players[slot].mapper = None;
        self.players[slot].gyro_keys = GyroKeys::default();
        self.players[slot].layer = 0;
        self.players[slot].editor_down = false;
        self.players[slot].osk_down = false;
        self.players[slot].big_picture_down = false;
        self.merge
            .send(devices, slot, Outputs::default(), [0; 2], false)
    }
    fn sample(
        &mut self,
        devices: &mut impl Devices,
        lib: &Library,
        slot: usize,
        f: Frame,
        now: u64,
    ) -> Result<SampleEvents, String> {
        if !self.running {
            return Ok(SampleEvents::default());
        }
        let p = &mut self.players[slot];
        let f = lib.calibration[slot].for_mapping(&f);
        let mapper = p.mapper.get_or_insert_with(|| {
            self.merge.settling[slot] = DesktopButtons::default();
            let data = play_profile(lib, p.profile, self.xbox_only[slot]);
            p.gate = Gate::at(&f);
            Mapper::new(&data.layout, data.tuning.clone())
        });
        let (filtered, modifiers) = p.gate.filter(mapper, f, now);
        if !mapper.gyro_buttons().is_empty()
            && let Some(down) = p.gyro_keys.read_for_play(mapper.gyro_buttons())
        {
            let fresh = p.gyro_keys.sampled_after(self.merge.released);
            mapper.set_gyro_buttons(self.merge.physical(slot, down, fresh));
        }
        let Sample {
            actions,
            app_presses,
            buttons,
            axes,
            motion,
            layer,
            ..
        } = mapper.update(&filtered, modifiers, now);
        let editor = actions.contains(EDITOR);
        let request = editor && !p.editor_down;
        p.editor_down = editor;
        let osk = actions.contains(TOGGLE_OSK);
        let osk_edge = osk && !p.osk_down;
        p.osk_down = osk;
        let big_picture = actions.contains(OPEN_BIG_PICTURE);
        let big_picture_edge = big_picture && !p.big_picture_down;
        p.big_picture_down = big_picture;
        if request && !self.editor_attached {
            p.layer = layer;
            return Ok(SampleEvents {
                open_editor: true,
                ..Default::default()
            });
        }
        self.merge.send(devices, slot, actions, motion, osk_edge)?;
        devices.send(slot, buttons, axes)?;
        let set = if layer != p.layer {
            p.layer = layer;
            Some(layer)
        } else {
            None
        };
        // Showing a window can be delayed or denied by the desktop.
        // Keep every output live until the editor confirms activation.
        Ok(SampleEvents {
            open_editor: request,
            open_big_picture: big_picture_edge,
            app_presses,
            set,
        })
    }
    fn pause(&mut self, devices: &mut impl Devices) -> Result<(), String> {
        *self = Self::default();
        devices.pause()
    }
    #[cfg(windows)]
    fn reset_players_after_lock(&mut self, lib: &Library, frames: &Frames) {
        for (slot, p) in self.players.iter_mut().enumerate() {
            self.merge.settling[slot] = DesktopButtons::default();
            p.editor_down = false;
            p.osk_down = false;
            p.big_picture_down = false;
            p.layer = 0;
            p.gyro_keys = GyroKeys::default();
            if p.mapper.is_some() {
                let data = play_profile(lib, p.profile, self.xbox_only[slot]);
                p.mapper = Some(Mapper::new(&data.layout, data.tuning.clone()));
                p.gate = frames[slot].as_ref().map_or_else(Gate::default, |f| {
                    Gate::at(&lib.calibration[slot].for_mapping(f))
                });
            }
        }
    }
}

#[derive(Default)]
struct Native {
    #[cfg(test)]
    private_endpoints: bool,
    #[cfg(windows)]
    game_suspended: bool,
    now: u64,
    desktop: Desktop,
    pending: PendingDesktop,
    faults: [Fault; SLOTS],
    #[cfg(any(windows, target_os = "linux"))]
    pads: [Option<Output>; SLOTS],
}
impl Devices for Native {
    fn send(&mut self, slot: usize, buttons: u64, axes: [i16; 6]) -> Result<(), String> {
        #[cfg(any(windows, target_os = "linux"))]
        {
            // A profile switch can request neutral reports during a lock.
            // It must not create a new Xbox endpoint on the secure desktop.
            #[cfg(windows)]
            if self.game_suspended {
                return Ok(());
            }
            let fault = &mut self.faults[slot];
            if fault.waiting(self.now) {
                return Ok(());
            }
            if self.pads[slot].is_none() {
                #[cfg(test)]
                assert!(!self.private_endpoints, "a private test pad disconnected");
                match Output::new(slot) {
                    Ok(output) => self.pads[slot] = Some(output),
                    Err(e) => {
                        fault.fail(self.now, e, 2000);
                        return Ok(());
                    }
                }
            }
            if let Err(error) = self.submit_pad(slot, buttons, axes, false) {
                self.pads[slot] = None;
                self.faults[slot].fail(self.now, error, 2000);
            }
            Ok(())
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            let _ = (slot, buttons, axes);
            Err("Virtual controller output is unavailable on this platform.".into())
        }
    }
    fn keys(&mut self, held: DesktopState, motion: [i32; 2]) -> Result<(), String> {
        #[cfg(test)]
        assert!(!self.private_endpoints, "unexpected desktop action");
        self.pending.send(self.now, held, motion, |state, m| {
            self.desktop.submit(state, m[0], m[1])
        });
        Ok(())
    }
    fn unplug(&mut self, _slot: usize) {
        self.faults[_slot].clear();
        #[cfg(any(windows, target_os = "linux"))]
        {
            self.pads[_slot] = None;
        }
    }
    fn pause(&mut self) -> Result<(), String> {
        self.pending.pause(self.now, self.desktop.release());
        #[cfg(any(windows, target_os = "linux"))]
        for slot in 0..SLOTS {
            #[cfg(target_os = "linux")]
            if self.pads[slot].as_ref().is_some_and(|pad| !pad.ready()) {
                self.unplug(slot);
                continue;
            }
            if self.faults[slot].blocked() && self.pads[slot].is_none() {
                self.unplug(slot);
            } else if let Err(error) = self.submit_pad(slot, 0, [0; 6], true) {
                self.faults[slot].fail(self.now, error, 0);
                self.unplug(slot);
            }
        }
        Ok(())
    }
}

impl Native {
    #[cfg(any(windows, target_os = "linux"))]
    fn submit_pad(
        &mut self,
        slot: usize,
        buttons: u64,
        axes: [i16; 6],
        _editing: bool,
    ) -> Result<(), String> {
        let Some(pad) = &mut self.pads[slot] else {
            return Ok(());
        };
        #[cfg(all(windows, not(feature = "legacy-bridge")))]
        let waiting = pad.reconnecting();
        // Keep a healthy pad neutral, but leave repeated USB retries to Play or Try again.
        #[cfg(all(windows, not(feature = "legacy-bridge")))]
        if _editing && waiting {
            return Ok(());
        }
        pad.submit(buttons, axes)?;
        #[cfg(windows)]
        if let Some(reason) = pad.failure() {
            return Err(reason.to_owned());
        }
        let fault = &mut self.faults[slot];
        #[cfg(all(windows, not(feature = "legacy-bridge")))]
        if !waiting && pad.reconnecting() {
            // The endpoint owns the timer. Count each loss once and release the read lock.
            fault.fail(
                self.now,
                "Windows disconnected the Xbox controller.".into(),
                0,
            );
        }
        if fault.needs_recovery() && pad.ready() {
            fault.success();
        }
        Ok(())
    }

    fn ready(&self) -> [bool; SLOTS] {
        #[cfg(any(windows, target_os = "linux"))]
        let ready = self
            .pads
            .each_ref()
            .map(|p| p.as_ref().is_some_and(Output::ready));
        #[cfg(not(any(windows, target_os = "linux")))]
        let ready = [false; SLOTS];
        ready
    }
    fn protect(&mut self, input: &mut Input, enabled: bool) -> [Protection; SLOTS] {
        #[cfg(not(target_os = "linux"))]
        {
            let ready = self.ready();
            let eligible = std::array::from_fn(|i| {
                // Hold existing direct-reader leases through Win+L and the
                // asynchronous Xbox reconnect, only for the same physical pad.
                #[cfg(windows)]
                let restoring =
                    (self.game_suspended || self.pads[i].is_some()) && input.guard_active(i);
                #[cfg(not(windows))]
                let restoring = false;
                (ready[i] || restoring) && !self.faults[i].blocked()
            });
            input.protect_outputs(enabled, eligible, self.now)
        }
        #[cfg(target_os = "linux")]
        {
            // A game watching /dev/input directly can rescan every HID the
            // instant we publish the Xbox. Prepare uinput first, then wait
            // for the per-pad decision without blocking any other player.
            let eligible = self.pads.each_ref().map(Option::is_some);
            let mut status = input.protect_outputs(enabled, eligible, self.now);
            for (i, state) in status.iter_mut().enumerate() {
                let Some(pad) = self.pads[i].as_mut() else {
                    continue;
                };
                if pad.ready() || *state == Protection::Starting {
                    continue;
                }
                // Opt-out and unavailable protection still allow normal play.
                // A failed create or first write releases the lease immediately.
                if let Err(error) = pad.publish() {
                    input.release_guard(i);
                    *state = Protection::Inactive;
                    self.pads[i] = None;
                    self.faults[i].fail(self.now, error, 2000);
                } else {
                    self.faults[i].success();
                }
            }
            status
        }
    }
    fn report(&self, now: u64, ids: Ids, playing: bool) -> OutputReport {
        OutputReport {
            pads: self.faults.each_ref().map(|f| f.report(now)),
            ready: self.ready(),
            connected: ids.map(|id| id.is_some()),
            desktop: self.pending.fault.report(now),
            desktop_used: self.pending.used,
            playing,
        }
    }
    fn check(&mut self, ids: &Ids, playing: bool) -> Result<(), String> {
        // Windows retries failed attaches per slot, even when the only pad is missing.
        if !cfg!(all(windows, not(feature = "legacy-bridge")))
            && playing
            && let Some(reason) = delivery::all_unavailable(&self.faults, ids)
        {
            return Err(reason);
        }
        for (i, fault) in self.faults.iter_mut().enumerate() {
            if let Some(error) = fault.take_warning() {
                notify(Notice::Warning(format!(
                    "Pad {} Xbox output was interrupted. {error}",
                    i + 1
                )))?;
            }
        }
        self.pending
            .retry(self.now, |state, m| self.desktop.submit(state, m[0], m[1]));
        if let Some(error) = self.pending.fault.take_warning() {
            notify(Notice::Warning(format!(
                "Keyboard or mouse input blocked. {error}"
            )))?;
        }
        Ok(())
    }
    #[cfg(windows)]
    fn unplug_all(&mut self) {
        for slot in 0..SLOTS {
            self.unplug(slot);
        }
    }
}

enum Control {
    WatchUse(Option<u32>),
    SoundCues(Box<[crate::sounds::Cue; 3]>),
    BlockGoodbye(bool),
    PreviewSound(Audition),
    StopSound,
    Locate(finder::Search),
    StopLocator,
    CheckOutput(u32),
    RetryOutput(Option<usize>),
    Play(Box<Library>, Choices, Option<[bool; SLOTS]>, bool),
    Switch(Choices),
    Monitor(Option<usize>),
    Signal(Option<(usize, u32)>, bool),
    Navigate(Option<Reach>),
    Pause,
    Rumble(usize, u16, u16, u32),
    Invalid(String),
}
fn listen() -> Receiver<Control> {
    let (tx, rx) = mpsc::sync_channel(16);
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        let mut line = Vec::with_capacity(160);
        loop {
            line.clear();
            if !matches!(
                stdin.by_ref().take(1024).read_until(b'\n', &mut line),
                Ok(1..=1023)
            ) {
                break;
            }
            let cmd = match serde_json::from_slice::<Request>(&line) {
                Ok(Request::WatchUse(ticket)) => Control::WatchUse(ticket),
                Ok(Request::SoundCues(cues)) if crate::sounds::Settings::valid_cues(&cues) => {
                    Control::SoundCues(cues)
                }
                Ok(Request::BlockGoodbye(blocked)) => Control::BlockGoodbye(blocked),
                Ok(Request::PreviewSound(q)) if q.valid() => Control::PreviewSound(q),
                Ok(Request::StopSound) => Control::StopSound,
                Ok(Request::Locate(find))
                    if find.slot < SLOTS && find.id != 0 && find.sound.valid() =>
                {
                    Control::Locate(finder::Search::prepare(find))
                }
                Ok(Request::StopLocator) => Control::StopLocator,
                Ok(
                    request @ (Request::Play(choices, revision)
                    | Request::PlayWithEditor(choices, revision, _)),
                ) => {
                    let editor = match request {
                        Request::PlayWithEditor(_, _, overrides) => Some(overrides),
                        _ => None,
                    };
                    match root().and_then(|dir| {
                        let store = Store::open(&dir)?;
                        let lib = store.load_reviewed(revision)?;
                        let protect = store
                            .display_options()
                            .is_ok_and(|options| options.protect_input);
                        Ok((lib, protect))
                    }) {
                        Ok((lib, protect)) => {
                            Control::Play(Box::new(lib), choices, editor, protect)
                        }
                        Err(e) => Control::Invalid(e),
                    }
                }
                Ok(Request::Switch(choices)) => Control::Switch(choices),
                Ok(Request::Navigate(reach)) => Control::Navigate(reach),
                Ok(Request::Pause) => Control::Pause,
                Ok(Request::CheckOutput(ticket)) => Control::CheckOutput(ticket),
                Ok(Request::RetryOutput(slot)) => Control::RetryOutput(slot),
                Ok(Request::Signal(pad, reset)) if pad.is_none_or(|(i, _)| i < SLOTS) => {
                    Control::Signal(pad, reset)
                }
                Ok(Request::Monitor(slot)) if slot.is_none_or(|i| i < SLOTS) => {
                    Control::Monitor(slot)
                }
                Ok(Request::Rumble {
                    slot,
                    low,
                    high,
                    ms,
                }) if slot < SLOTS && ms <= 500 => Control::Rumble(slot, low, high, ms),
                _ => break,
            };
            if tx.send(cmd).is_err() {
                break;
            }
        }
    });
    rx
}

fn notify(n: Notice) -> Result<(), String> {
    let mut stdout = std::io::stdout().lock();
    let mut bytes = serde_json::to_vec(&n).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    stdout
        .write_all(&bytes)
        .and_then(|_| stdout.flush())
        .map_err(|_| "Editor disconnected.".into())
}

#[cfg(all(
    test,
    any(target_os = "linux", all(windows, not(feature = "legacy-bridge")))
))]
mod performance;
#[cfg(test)]
mod tests;

#[derive(Default)]
struct Haptic {
    game: (u16, u16),
    cue: (u16, u16),
    until: u64,
    sent: (u16, u16),
    refresh: u64,
    reduction: u8,
}
impl Haptic {
    fn update(&mut self, now: u64) -> Option<(u16, u16)> {
        let (low, high, _) = feedback::mix(
            self.game.0,
            self.game.1,
            self.reduction,
            self.cue.0,
            self.cue.1,
            feedback::cue_ms_left(now, self.until),
        );
        let out = (low, high);
        if out != self.sent || (out != (0, 0) && now >= self.refresh) {
            self.refresh = now.saturating_add(150);
            self.sent = out;
            Some(out)
        } else {
            None
        }
    }
}

struct Puck {
    slot: usize,
    id: u32,
    monitor: crate::signal::Monitor,
    last: Option<crate::signal::Reading>,
}

impl Puck {
    fn open(input: &Input, (slot, id): (usize, u32)) -> Option<Self> {
        let monitor = input.watch_signal(slot, id)?;
        Some(Self {
            slot,
            id,
            monitor,
            last: None,
        })
    }
    fn send_latest(&mut self) -> Result<(), String> {
        let reading = self.monitor.snapshot();
        if self.last != Some(reading) {
            notify(Notice::Signal {
                slot: self.slot,
                id: self.id,
                reading,
            })?;
            self.last = Some(reading);
        }
        Ok(())
    }
}
#[cfg(target_os = "linux")]
use crate::rendezvous;

#[derive(Default)]
struct Session {
    direct_play: Option<std::fs::File>,
    #[cfg(target_os = "linux")]
    hotplug: Option<std::os::unix::net::UnixDatagram>,
    #[cfg(windows)]
    signin: crate::signin::UserHandoff,
    protect: bool,
    protection: [Protection; SLOTS],
    watch: Option<use_notice::Watch>,
    sounds: sounds::Playback,
    finder: finder::Finder,
    signal: Option<Puck>,
    play: Play,
    pointer: pointer::Pointer,
    devices: Native,
    library: Library,
    current: Snapshot,
    haptics: [Haptic; SLOTS],
    next_stats: u64,
}

impl Session {
    fn pause(&mut self, player: Option<usize>, input: &mut Input) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        {
            self.hotplug = None;
        }
        self.pointer.stop(&mut self.devices)?;
        let profile = player.map_or(0, |slot| self.play.players[slot].profile);
        let layers = self.play.players.each_ref().map(|p| p.layer);
        let neutral = self.play.pause(&mut self.devices);
        input.release_guards();
        self.protection = Default::default();
        for h in &mut self.haptics {
            h.game = (0, 0);
            h.until = 0;
        }
        notify(Notice::Editing {
            player,
            profile,
            layers,
            state: Box::new(self.current),
        })?;
        #[cfg(windows)]
        if !self.devices.pads.iter().any(Option::is_some) {
            self.signin.release_play();
        }
        neutral
    }
    fn rescale(&mut self, choices: Choices) {
        for (h, profile) in self.haptics.iter_mut().zip(choices) {
            h.reduction = self.library.profile(profile).unwrap().layout.reduction();
        }
    }
    fn command(&mut self, command: Control, now: u64, input: &mut Input) -> Result<(), String> {
        match command {
            Control::WatchUse(ticket) => {
                self.watch = ticket.map(|t| use_notice::Watch::new(t, &self.current));
                Ok(())
            }
            Control::SoundCues(cues) => {
                self.sounds.configure(input, cues);
                Ok(())
            }
            Control::BlockGoodbye(blocked) => {
                self.sounds.editor_blocked = blocked;
                Ok(())
            }
            Control::PreviewSound(q) => {
                if self.play.running || self.finder.engaged() {
                    return notify(Notice::SoundPreview(q.ticket, FindStatus::Unavailable));
                }
                self.sounds.preview(input, &self.current, q)
            }
            Control::StopSound => {
                self.sounds.stop(input, false);
                Ok(())
            }
            Control::Locate(search) => {
                let q = &search.request;
                if self.play.running {
                    return notify(Notice::Finder(q.ticket, FindStatus::Unavailable));
                }
                self.finder.stop(input, FindStatus::Stopped)?;
                if self.sounds.busy(q.slot) {
                    input.stop_sound(q.slot, false);
                    return notify(Notice::Finder(q.ticket, FindStatus::Unavailable));
                }
                if self.current.ids[q.slot] == Some(q.id) {
                    let h = &mut self.haptics[q.slot];
                    h.until = 0;
                    if h.sent != (0, 0) {
                        input.rumble(q.slot, 0, 0, 0);
                        h.sent = (0, 0);
                    }
                }
                self.finder.begin(search, &self.current, now)
            }
            Control::StopLocator => self.finder.stop(input, FindStatus::Stopped),
            Control::Navigate(Some(reach)) if self.pointer.reposition(reach) => Ok(()),
            Control::Navigate(reach) => {
                self.pointer.stop(&mut self.devices)?;
                if let Some(reach) = reach
                    && !self.play.running
                    && input.source() == Source::Direct
                {
                    self.pointer.start(&mut self.devices, reach)?;
                }
                Ok(())
            }
            Control::Play(mut lib, choices, editor, protect) => {
                self.pointer.stop(&mut self.devices)?;
                #[cfg(windows)]
                {
                    // A controller that stays plugged in keeps the handles, and
                    // they outlive a service that was turned off meanwhile.
                    if self.signin.has_service() && !crate::signin::status().is_enabled() {
                        self.signin.release_play();
                    }
                    self.signin.prepare_play();
                    // Change the relay's private copy only. Never save over the
                    // user's profile or remap game-specific controls.
                    if self.signin.has_service() && input.source() == Source::Direct {
                        crate::transfer::enable_stock_pointer(&mut lib.default.layout);
                    }
                }
                self.protect = protect && input.source() == Source::Direct;
                #[cfg(target_os = "linux")]
                if self.protect != self.hotplug.is_some() {
                    self.hotplug = if self.protect {
                        rendezvous::mark(rendezvous::PLAY)
                    } else {
                        None
                    };
                }
                self.sounds.stop(input, true);
                self.finder.stop(input, FindStatus::Stopped)?;
                // Steam delivers already calibrated axes. Do not apply the
                // direct reader's per-slot offsets to that virtual controller.
                if input.source() == Source::Steam {
                    lib.calibration = Default::default();
                }
                let mut reset = self.play.changed_slots(&self.library, &lib, choices);
                let overrides = editor.unwrap_or_default();
                for (slot, changed) in reset.iter_mut().enumerate() {
                    *changed |= self.play.xbox_only[slot] != overrides[slot];
                }
                self.play.xbox_only = overrides;
                self.play.select(
                    &mut self.devices,
                    &lib,
                    choices,
                    &self.current.frames,
                    reset,
                )?;
                self.play.editor_attached = editor.is_some();
                self.library = *lib;
                for (h, changed) in self.haptics.iter_mut().zip(reset) {
                    if changed {
                        h.until = 0;
                        h.game = (0, 0);
                    }
                }
                self.rescale(choices);
                input.monitor(None);
                self.signal = None;
                if input.source() == Source::Direct && self.direct_play.is_none() {
                    self.direct_play = crate::game_launch::mark_playing();
                    if self.direct_play.is_none() {
                        notify(Notice::Warning(
                            "The Steam launch option can’t tell that you’re playing. Open Settings, then One press does two things, to start the game from there.".into(),
                        ))?;
                    }
                }
                notify(Notice::Started)
            }
            Control::Signal(pad, reset) => {
                let target = pad.filter(|_| !self.play.running);
                if self.signal.as_ref().map(|s| (s.slot, s.id)) != target {
                    self.signal = target.and_then(|p| Puck::open(input, p));
                }
                if reset && let Some(meter) = self.signal.as_mut() {
                    meter.monitor.reset();
                    meter.last = None;
                }
                self.next_stats = 0;
                Ok(())
            }
            Control::Monitor(slot) => {
                input.monitor(if self.play.running { None } else { slot });
                self.next_stats = 0;
                Ok(())
            }
            Control::Switch(choices) if self.play.running => {
                let prev = self.play.players.each_ref().map(|p| p.profile);
                self.play.select(
                    &mut self.devices,
                    &self.library,
                    choices,
                    &self.current.frames,
                    [false; SLOTS],
                )?;
                for i in 0..SLOTS {
                    if prev[i] != choices[i] {
                        self.haptics[i].until = 0;
                    }
                }
                self.rescale(choices);
                Ok(())
            }
            Control::Switch(_) => Ok(()),
            Control::RetryOutput(_target) => {
                #[cfg(all(windows, not(feature = "legacy-bridge")))]
                for slot in 0..SLOTS {
                    if _target.is_some_and(|i| i != slot)
                        || self.current.ids[slot].is_none()
                        || self.devices.game_suspended
                    {
                        continue;
                    }
                    match self.devices.pads[slot].as_mut() {
                        Some(pad) if pad.reconnecting() => pad.retry_now(),
                        Some(_) => continue,
                        None => self.devices.faults[slot].clear(),
                    }
                    self.devices.send(slot, 0, [0; 6])?;
                }
                Ok(())
            }
            Control::CheckOutput(ticket) => notify(Notice::Output(
                ticket,
                Box::new(
                    self.devices
                        .report(now, self.current.ids, self.play.running),
                ),
            )),
            Control::Pause => {
                self.sounds.stop(input, true);
                self.finder.stop(input, FindStatus::Stopped)?;
                self.pause(None, input)
            }
            Control::Invalid(error) => Err(error),
            Control::Rumble(i, ..) if self.finder.owns(i) => Ok(()),
            Control::Rumble(i, low, high, ms) => {
                self.haptics[i].cue = (low, high);
                self.haptics[i].until = now + u64::from(ms);
                Ok(())
            }
        }
    }
    fn step(
        &mut self,
        slot: usize,
        frame: Frame,
        ms: u64,
        input: &mut Input,
    ) -> Result<(), String> {
        let previous = self.play.players[slot].layer;
        let events = self
            .play
            .sample(&mut self.devices, &self.library, slot, frame, ms)?;
        if let Some(warning) = self.play.players[slot].gyro_keys.take_warning() {
            notify(Notice::Warning(format!("Pad {} · {warning}", slot + 1)))?;
        }
        if events.open_editor {
            if self.play.editor_attached {
                if let Some(id) = self.current.ids[slot] {
                    let pad = &self.play.players[slot];
                    notify(Notice::OpenEditor(EditorShortcut {
                        player: slot,
                        id,
                        profile: pad.profile,
                        layer: pad.layer,
                    }))?;
                }
            } else {
                return self.pause(Some(slot), input);
            }
        }
        if events.app_presses != 0 && self.play.editor_attached {
            let pad = &self.play.players[slot];
            let layout =
                &play_profile(&self.library, pad.profile, self.play.xbox_only[slot]).layout;
            let mut keys = events.app_presses;
            while keys != 0 {
                let source = keys.trailing_zeros() as usize;
                keys &= keys - 1;
                if let Some(app) = layout.app(pad.layer, source) {
                    notify(Notice::OpenApp {
                        profile: pad.profile,
                        layer: pad.layer,
                        source,
                        fingerprint: app.fingerprint,
                    })?;
                }
            }
        }
        if events.open_big_picture {
            notify(Notice::OpenBigPicture)?;
        }
        if let Some(layer) = events.set {
            let profile = self.play.players[slot].profile;
            // Apply the pulse here so it begins on the same sample as the
            // new mapping. Audio and pop-ups stay on the UI side.
            if let Some(cue) = play_profile(&self.library, profile, self.play.xbox_only[slot])
                .layout
                .cue(if layer == 0 { previous } else { layer })
            {
                let (low, high, duration) = cue.motors(layer != 0);
                self.haptics[slot].cue = (low, high);
                self.haptics[slot].until = ms + u64::from(duration);
            }
            notify(Notice::Set {
                player: slot,
                profile,
                previous,
                layer,
            })?;
        }
        Ok(())
    }
    fn poll(&mut self, input: &mut Input, edges: &mut Vec<Edge>, ms: u64) -> Result<(), String> {
        self.devices.now = ms;
        edges.clear();
        let ids = self.current.ids;
        let mut latest = [self.current.time_ms; SLOTS];
        let mut sampling = Default::default();
        if self.play.running {
            sampling = self.play.players.each_ref().map(|player| {
                player
                    .mapper
                    .as_ref()
                    .map(|mapper| mapper.sampling)
                    .unwrap_or_default()
            });
        }
        #[cfg(windows)]
        if self.signin.is_locked() {
            sampling = [crate::signin::pad::SignInPad::sampling(); SLOTS];
        }
        let mut frames = input.poll_timed_edges(sampling, |slot, frame, stamp_ns| {
            if let Some(id) = ids[slot] {
                latest[slot] = timing::edge_ms(stamp_ns, latest[slot], ms);
                edges.push(Edge {
                    slot,
                    id,
                    frame,
                    time_ms: latest[slot],
                });
            }
        });
        if !self.play.running && !input.monitoring() {
            // Prevent an idle editor from repainting on every IMU timestamp.
            for f in frames.iter_mut().flatten() {
                f.gyro_ns = Some(0);
                f.gyro = [0.0; 3];
            }
        }
        let observation = input.latest_report().and_then(|(slot, stamp)| {
            if let Some(prev) = self.current.observation
                && prev.slot == slot
                && prev.stamp == stamp
                && ids[slot] == input.slot_id(slot)
            {
                return Some(prev);
            }
            Observation::capture(slot, stamp, input.ticks_ns())
        });
        self.current = Snapshot {
            frames,
            observation,
            ids: std::array::from_fn(|i| input.slot_id(i)),
            devices: std::array::from_fn(|i| input.info(i)),
            time_ms: ms,
        };
        for (i, previous) in ids.into_iter().enumerate() {
            if previous != self.current.ids[i] {
                #[cfg(windows)]
                self.signin.disconnect_slot(i, ms);
                if self.sounds.busy(i) {
                    input.stop_sound(i, true);
                }
                if self.signal.as_ref().is_some_and(|s| s.slot == i) {
                    self.signal = None;
                }
                self.play.disconnect(&mut self.devices, i)?;
                self.pointer.disconnect(&mut self.devices, i)?;
                let reduction = self
                    .library
                    .profile(self.play.players[i].profile)
                    .map_or(0, |p| p.layout.reduction());
                self.haptics[i] = Haptic {
                    reduction,
                    ..Default::default()
                };
            }
        }
        if !self.play.running && ms >= self.next_stats {
            self.next_stats = ms + 200;
            if let Some(meter) = self.signal.as_mut() {
                meter.send_latest()?;
            }
            if let Some((slot, stats)) = input.reading()
                && let Some(id) = self.current.ids[slot]
            {
                notify(Notice::Timing {
                    slot,
                    id,
                    stats: Box::new(stats),
                })?;
            }
        }
        edges.retain(|e| self.current.ids[e.slot] == Some(e.id));
        if self.finder.engaged() {
            self.finder.poll(input, &mut self.current, edges)?;
            frames = self.current.frames;
        }
        if self.sounds.active() {
            self.sounds.observe(
                input,
                &self.current,
                edges,
                &self.play,
                &self.finder,
                &self.haptics,
            )?;
        }
        let used = self
            .watch
            .as_mut()
            .and_then(|watch| watch.observe(&self.current, edges));
        #[cfg(windows)]
        let route = {
            let wants = self.play.running
                || self.signin.is_locked()
                || self.devices.pads.iter().any(Option::is_some);
            let route = self.signin.sync(ms, wants);
            self.devices.game_suspended =
                !matches!(route, crate::signin::SessionRoute::Normal { .. });
            route
        };
        #[cfg(windows)]
        match route {
            crate::signin::SessionRoute::DisconnectedFromConsole => {
                if self.play.running || self.devices.pads.iter().any(Option::is_some) {
                    self.play.merge = Default::default();
                    let _ = self.devices.pause();
                    self.devices.unplug_all();
                    input.release_guards();
                    self.protection = Default::default();
                    for (slot, player) in self.play.players.iter_mut().enumerate() {
                        player.mapper = None;
                        player.gyro_keys = GyroKeys::default();
                        player.layer = 0;
                        player.editor_down = false;
                        self.haptics[slot].game = (0, 0);
                        self.haptics[slot].until = 0;
                    }
                }
                edges.clear();
            }
            crate::signin::SessionRoute::Locked { entered_lock } => {
                if entered_lock {
                    self.play.merge = Default::default();
                    let _ = self.devices.pause();
                    // Detach XInput so Windows doesn't switch to its gamepad
                    // PIN keypad. The first normal sample reconnects each slot.
                    self.devices.unplug_all();
                    edges.clear();
                    for h in &mut self.haptics {
                        h.game = (0, 0);
                        h.until = 0;
                    }
                }
                for e in edges.iter() {
                    let f = self.library.calibration[e.slot].for_mapping(&e.frame);
                    if let Some((low, high, dur)) = self.signin.step_locked(e.slot, f, e.time_ms) {
                        self.haptics[e.slot].cue = (low, high);
                        self.haptics[e.slot].until = ms + u64::from(dur);
                    }
                }
                for (slot, frame) in frames.iter().enumerate() {
                    if let Some(f) = frame {
                        let f = self.library.calibration[slot].for_mapping(f);
                        if let Some((low, high, dur)) = self.signin.step_locked(slot, f, ms) {
                            self.haptics[slot].cue = (low, high);
                            self.haptics[slot].until = ms + u64::from(dur);
                        }
                    }
                }
                self.signin.poll_locked_hid(ms);
                edges.clear();
            }
            crate::signin::SessionRoute::Normal { exited_lock } => {
                if exited_lock {
                    // The pending batch may still contain secure-desktop
                    // input. Resume from the held state, never replay edges.
                    edges.clear();
                    if self.play.running {
                        // The service can have started after Play, for example
                        // when enabled in a second window or after an update.
                        if input.source() == Source::Direct {
                            crate::transfer::enable_stock_pointer(&mut self.library.default.layout);
                        }
                        self.play
                            .reset_players_after_lock(&self.library, &self.current.frames);
                    }
                }
            }
        }
        #[cfg(windows)]
        let normal_route = matches!(route, crate::signin::SessionRoute::Normal { .. });
        #[cfg(not(windows))]
        let normal_route = true;
        if self.play.running && normal_route {
            for e in edges.iter() {
                self.step(e.slot, e.frame, e.time_ms, input)?;
            }
            for (slot, frame) in frames.iter().enumerate() {
                if let Some(f) = frame {
                    self.step(slot, *f, ms, input)?;
                }
            }
            edges.clear();
        }
        if !normal_route {
            self.pointer.stop(&mut self.devices)?;
        } else if self.pointer.running() {
            // The editor still receives these edges for its own picture.
            let screen = self.pointer.screen();
            let held = frames
                .iter()
                .enumerate()
                .filter_map(|(slot, f)| f.map(|f| (slot, f, ms)));
            for (slot, f, ms) in edges
                .iter()
                .map(|e| (e.slot, e.frame, e.time_ms))
                .chain(held)
            {
                self.pointer
                    .sample(&mut self.devices, slot, f, ms, &screen)?;
            }
        }
        if let Some(awake) = self.pointer.woke(ms) {
            notify(Notice::Pointing(awake))?;
        }
        if self.play.running {
            #[cfg(windows)]
            let allow_protect =
                !matches!(route, crate::signin::SessionRoute::DisconnectedFromConsole);
            #[cfg(not(windows))]
            let allow_protect = true;
            if allow_protect {
                let status = self.devices.protect(input, self.protect);
                if self.protection != status {
                    self.protection = status;
                    notify(Notice::Protection(status))?;
                }
            }
        }
        if let Some((ticket, slot)) = used {
            self.watch = None;
            let output = self.devices.report(ms, self.current.ids, self.play.running);
            notify(Notice::FirstUse(
                ticket,
                InputStatus::for_pad(&output, slot),
            ))?;
        }
        self.devices.check(&self.current.ids, self.play.running)?;
        for (slot, h) in self.haptics.iter_mut().enumerate() {
            #[cfg(any(windows, target_os = "linux"))]
            if !normal_route
                || self.devices.faults[slot].blocked()
                || self.devices.pads[slot].is_none()
            {
                // The game can no longer stop what it started.
                h.game = (0, 0);
            }
            #[cfg(any(windows, target_os = "linux"))]
            if !self.play.running
                && let Err(error) = self.devices.submit_pad(slot, 0, [0; 6], true)
            {
                self.devices.faults[slot].fail(ms, error.clone(), 0);
                self.devices.unplug(slot);
                notify(Notice::Warning(error))?;
                continue;
            }
            #[cfg(any(windows, target_os = "linux"))]
            if let Some(pad) = &mut self.devices.pads[slot]
                && let Some(motors) = pad.feedback()
                && self.play.running
                && normal_route
                && !self.devices.faults[slot].blocked()
            {
                h.game = motors;
            }
            if let Some((low, high)) = h.update(ms) {
                if (low, high) != (0, 0) && self.sounds.busy(slot) {
                    input.stop_sound(slot, false);
                }
                input.rumble(slot, low, high, 250);
            }
        }
        Ok(())
    }
}

// With no controller, only SDL hotplug detection needs polling. Wait on the
// command pipe so pause, resume and shutdown don't inherit the hotplug delay.
// A connected pad still gets a short, high resolution sleep during play.
fn wait_for_poll(
    commands: &Receiver<Control>,
    ids: Ids,
    playing: bool,
    play_wait: impl FnOnce(),
) -> Option<Control> {
    if ids.iter().all(Option::is_none) {
        // A disconnected pipe is handled by try_recv on the next pass.
        return commands.recv_timeout(Duration::from_millis(40)).ok();
    }
    if playing {
        play_wait();
    } else {
        std::thread::sleep(Duration::from_millis(8));
    }
    None
}

/// This process never handles a simulated input command. Mock input is entirely
/// local to the editor, where it cannot reach any native output device.
fn run(source: Source, limit: usize) -> Result<(), String> {
    let commands = listen();
    let mut input = Input::open_idle(&sdl_path()?, source, limit)?;
    #[cfg(windows)]
    let _bridge = crate::windows_output::RelaySession;
    let mut session = Session::default();
    let mut last: Option<Snapshot> = None;
    let mut edges = Vec::with_capacity(64);
    let mut pending = None;
    loop {
        let ms = input.ticks_ns() / 1_000_000;
        loop {
            match pending.take().map_or_else(|| commands.try_recv(), Ok) {
                Ok(cmd) => {
                    if let Err(e) = session.command(cmd, ms, &mut input) {
                        session.pause(None, &mut input)?;
                        notify(Notice::Error(e))?;
                    }
                    last = None;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    session.sounds.stop(&input, false);
                    let _ = session.finder.stop(&mut input, FindStatus::Stopped);
                    let _ = session.play.pause(&mut session.devices);
                    for (slot, h) in session.haptics.iter().enumerate() {
                        if h.sent != (0, 0) {
                            input.rumble(slot, 0, 0, 0);
                        }
                    }
                    return Ok(());
                }
            }
        }
        // Loading profiles and opening an endpoint can take several polls.
        // Sample the same clock used by SDL just before draining its events.
        let ms = input.ticks_ns() / 1_000_000;
        if let Err(e) = session.poll(&mut input, &mut edges, ms) {
            if !session.play.running {
                return Err(e);
            }
            session.pause(None, &mut input)?;
            notify(Notice::Error(e))?;
            last = None;
        }
        let snapshot = session.current;
        let changed = last.is_none_or(|s| {
            s.ids != snapshot.ids
                || ms.saturating_sub(s.time_ms) >= if input.monitoring() { 16 } else { 1000 }
                || (!session.play.running && (!edges.is_empty() || s.frames != snapshot.frames))
        });
        if changed {
            // Bound bursts across the pipe while preserving their order.
            if !session.play.running {
                for batch in edges.chunks(64) {
                    notify(Notice::Input(Box::new(snapshot), batch.to_vec()))?;
                }
            }
            if session.play.running || edges.is_empty() {
                notify(Notice::Input(Box::new(snapshot), Vec::new()))?;
            }
            last = Some(snapshot);
        }
        pending = wait_for_poll(
            &commands,
            snapshot.ids,
            session.play.running || session.finder.streaming(),
            || input.play_wait(),
        );
    }
}

fn serve_options(
    mut args: impl Iterator<Item = std::ffi::OsString>,
) -> Result<(Source, usize), String> {
    let mut source = Source::Direct;
    let mut limit = None;
    while let Some(arg) = args.next() {
        if arg == "--steam-input" && source == Source::Direct {
            source = Source::Steam;
        } else if arg == "--max-players" && limit.is_none() {
            let n = args
                .next()
                .and_then(|s| s.to_str()?.parse().ok())
                .filter(|n| (1..=SLOTS).contains(n))
                .ok_or("Choose 1 to 4 players.")?;
            limit = Some(n);
        } else {
            return Err("Unexpected controller service option.".into());
        }
    }
    Ok((source, limit.unwrap_or(SLOTS)))
}

pub fn serve_args() {
    if let Err(e) =
        serve_options(std::env::args_os().skip(2)).and_then(|(source, limit)| run(source, limit))
    {
        let _ = notify(Notice::Error(e));
    }
}
