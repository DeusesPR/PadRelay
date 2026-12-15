//! Convert counters to support text only when Check setup is opened. Never
//! include native error strings, which can contain private device paths.
use super::{Health, Line, State};
use crate::{
    input::Source,
    relay::{Delivery, OutputReport},
};

#[derive(Clone, Copy, Debug)]
pub enum Session {
    Offline,
    Released,
    Reader(Source),
}

fn history(d: Delivery) -> String {
    let elapsed = match d.seconds_ago {
        0..=4 => "just now".to_owned(),
        s @ 5..=59 => format!("{s} s ago"),
        s @ 60..=3599 => format!("{} min ago", s / 60),
        s => format!("{} h ago", s / 3600),
    };
    let count = d.failures;
    let noun = if count == 1 { "attempt" } else { "attempts" };
    let state = if d.retrying {
        "Retrying"
    } else if d.recovered {
        "Recovered"
    } else {
        "Last send failed"
    };
    format!("{state}. {count} failed {noun} since connecting, most recent {elapsed}.")
}

fn report_line(title: &str, state: State, detail: impl Into<String>) -> Line {
    Line {
        title: title.to_owned(),
        state,
        detail: detail.into(),
    }
}

fn failures(title: &str, d: Delivery, help: &str) -> Line {
    if d.recovered {
        report_line(title, State::Good, history(d))
    } else {
        report_line(title, State::Warning, format!("{} {help}", history(d)))
    }
}

impl Health {
    pub fn add_session(&mut self, session: Session, report: Option<OutputReport>) {
        let mut lines = vec![];
        match session {
            Session::Released => lines.push(report_line("Controllers released", State::Info,
                "Choose Tools → Controller input to connect again. Your layouts are still available.")),
            Session::Offline => lines.push(report_line("Offline preview", State::Info,
                "This session has no controller reader. Play and desktop input are disabled.")),
            Session::Reader(source) => {
                let title = match source {
                    Source::Steam => "Steam Input",
                    Source::Direct => "PadRelay input",
                };
                if let Some(r) = report {
                    let count = r.connected.iter().filter(|&&c| c).count();
                    if count == 0 {
                        let hint = match source {
                            Source::Direct => "Connect a 2026 Steam Controller over USB-C, the puck or Bluetooth.",
                            Source::Steam => "Launch PadRelay Next from Steam with a gamepad layout. Steam must identify the physical Steam Controller.",
                        };
                        lines.push(report_line(title, State::Info, format!("Waiting for a controller. {hint}")));
                    } else {
                        let connected = if count == 1 {
                            "One pad connected.".to_owned()
                        } else {
                            format!("{count} pads connected.")
                        };
                        let ready = r.ready.iter().zip(r.pads).filter(|(up,d)| **up && !d.retrying).count();
                        let status = if !r.playing {
                            "Game input is paused while editing.".to_owned()
                        } else if ready == count {
                            "Xbox output is ready for every connected pad.".to_owned()
                        } else {
                            format!("{ready} of {count} Xbox outputs ready.")
                        };
                        lines.push(report_line(title, if r.playing && ready != count { State::Info } else {State::Good},
                            format!("{connected} {status}")));
                    }
                    for (slot, d) in r.pads.iter().enumerate() {
                        if d.failures > 0 {
                            let title = format!("Pad {} · Xbox output", slot+1);
                            let hint = if cfg!(windows) {
                                "Check the virtual controller driver below, then try Play again."
                            } else {
                                "Check uinput access below, then try Play again."
                            };
                            lines.push(failures(&title, *d, hint));
                        }
                    }
                    let desktop = "Keyboard & mouse";
                    lines.push(if r.desktop.failures > 0 {
                        let help = if cfg!(windows) {
                            "Windows may block input to an elevated window. Try running the game and PadRelay as a regular user."
                        } else {
                            "Check access to uinput. Reconnect the controller and try a mapped key again."
                        };
                        failures(desktop, r.desktop, help)
                    } else if r.desktop_used {
                        report_line(desktop, State::Good, "The system accepted mapped desktop input during this session.")
                    } else {
                        report_line(desktop, State::Info, "No desktop actions sent this session. Test only previews mappings.")
                    });
                } else {
                    lines.push(report_line(title, State::Warning,
                        "The controller service did not reply. Reconnect it in Tools → Controller input."));
                }
            }
        }
        lines.append(&mut self.lines);
        lines.sort_by_key(|l| l.state != State::Warning);
        self.lines = lines;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_offline_waiting_failed_and_delivered() {
        for (source, text) in [
            (Session::Offline, "Offline preview"),
            (Session::Released, "Controllers released"),
            (Session::Reader(Source::Direct), "service did not reply"),
        ] {
            let mut h = Health { lines: vec![] };
            h.add_session(source, None);
            assert!(h.summary().contains(text));
        }
        let view = |report| {
            let mut h = Health { lines: vec![] };
            h.add_session(Session::Reader(Source::Steam), Some(report));
            h
        };
        let mut r = OutputReport::default();
        assert!(
            view(r)
                .summary()
                .contains("Launch PadRelay Next from Steam")
        );
        r.connected[2] = true;
        r.playing = true;
        r.pads[2] = Delivery {
            failures: 2,
            seconds_ago: 90,
            retrying: true,
            recovered: false,
        };
        r.desktop = Delivery {
            failures: 1,
            ..Default::default()
        };
        let health = view(r);
        let text = health.summary();
        assert_eq!(health.lines[0].state, State::Warning);
        assert!(text.contains("Pad 3") && text.contains("Retrying") && text.contains("1 min ago"));
        assert!(text.contains("0 of 1 Xbox") && text.contains("Last send failed"));
        r.pads[2].retrying = false;
        r.pads[2].recovered = true;
        r.desktop.recovered = true;
        r.ready[2] = true;
        let health = view(r);
        assert!(health.lines.iter().all(|l| l.state == State::Good));
        assert_eq!(health.summary().matches("Recovered").count(), 2);
        r.playing = false;
        assert!(view(r).summary().contains("paused"));
    }
}
