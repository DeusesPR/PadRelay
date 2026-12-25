//! Control traces checked against both legacy mappers before being pinned here.
//! No GUI, hardware, system output or legacy compiler is required to run them.
use padrelay::{
    actions::{self, Outputs},
    input::Frame,
    layout::{INPUTS, Layout},
    migrate,
    runtime::Mapper,
};
use serde_json::json;
use std::{ops::Range, slice::from_ref};

fn from_windows(profile: serde_json::Value) -> Layout {
    let doc = json!({"format":"padrelay-layout-1","Title":"Example","Profile":profile});
    Layout::decode(&serde_json::to_vec(&doc).unwrap()).unwrap()
}

fn from_linux(conf: &str) -> Layout {
    let imported = migrate::linux(conf.as_bytes()).unwrap();
    assert!(imported.warnings.is_empty(), "{:?}", imported.warnings);
    Layout::decode(&imported.json).unwrap()
}

fn shared(layout: &Layout) -> Layout {
    let copy = layout
        .portable_json("Shared".into(), Default::default())
        .unwrap();
    Layout::decode(copy.as_bytes()).unwrap()
}

// A 60 ms tap starting at 10 ms, then a 190 ms hold starting at 230 ms.
// Half-open intervals are the actual outputs on both legacy versions.
// Keep these independent of the engine's mode and timer implementations.
const ACTIVE: &[(&str, &[Range<u64>])] = &[
    ("held", &[10..70, 230..420]),
    ("toggle", from_ref(&(10..230))),
    ("tap", from_ref(&(70..110))),
    ("long", from_ref(&(350..420))),
    ("double", &[10..50, 130..170, 230..270, 350..390]),
    ("press", &[10..50, 230..270]),
    ("release", &[70..110, 420..460]),
    ("press-release", &[10..50, 70..110, 230..270, 420..460]),
    ("rapid-held", &[10..60, 230..280, 330..380]),
    ("rapid-toggle", &[10..60, 110..160, 210..230]),
];

#[test]
fn exported_tap_and_hold_match_each_original_action() {
    let mut cases = 0;
    for (id, &name) in actions::IDS[..actions::LEGACY_END as usize]
        .iter()
        .enumerate()
    {
        for &(mode, active) in ACTIVE {
            if matches!(name, "" | "open-editor") && mode != "held" {
                continue;
            }
            let mut binding = json!({"output":name, "mode":mode});
            let action = if name.is_empty() { "none" } else { name };
            let setting = match mode {
                "rapid-held" | "rapid-toggle" => {
                    binding["rate"] = json!(10);
                    format!(
                        "{action},{},10",
                        if mode == "rapid-held" { "rapid" } else { mode }
                    )
                }
                "long" | "tap" | "double" => {
                    binding["delayMs"] = json!(120);
                    format!("{action},{mode},120")
                }
                _ => format!("{action},{mode}"),
            };
            let old_win = from_windows(json!({"bindings":{"l4":binding}}));
            let old_linux = from_linux(&format!("[buttons]\nl4 = {setting}\n"));
            for (origin, original) in [("Windows", old_win), ("Linux", old_linux)] {
                let layout = shared(&original);
                let mut mapper = Mapper::from_layout(&layout);
                for t in (0..=500).step_by(10) {
                    let held = (10..70).contains(&t) || (230..420).contains(&t);
                    let frame = Frame {
                        buttons: u64::from(held) << 16,
                        ..Frame::default()
                    };
                    let sample = mapper.update(&frame, 0, t + 100);
                    let output = if active.iter().any(|period| period.contains(&t)) {
                        id as u8
                    } else {
                        0
                    };
                    assert_eq!(
                        sample.actions,
                        Outputs::pair(output, 0),
                        "{origin} action {name:?} in mode {mode} at {t} ms"
                    );
                    for side in 0..2 {
                        let expected = if output as usize == 16 + side {
                            i16::MAX
                        } else {
                            0
                        };
                        assert_eq!(sample.axes[4 + side], expected);
                    }
                }
            }
            cases += 1;
        }
    }
    assert_eq!(cases, 1372);
}

#[test]
fn every_button_source_keeps_both_actions_in_a_shared_file() {
    for (index, &source) in INPUTS.iter().enumerate() {
        let mut frame = Frame::default();
        let mut profile = json!({"bindings":{source:{"output":"y","mode":"held","also":"key-66"}}});
        let mut conf = format!("[buttons]\n{source} = y+key-66\n");
        match index {
            22..=25 => frame.axes[4 + index % 2] = if index < 24 { 32767 } else { 16000 },
            30..=31 => frame.pads[index - 30] = Some((0.5, 0.5)),
            32..=47 => {
                let axis = ["left-pad", "right-pad", "left-stick", "right-stick"][(index - 32) / 4];
                profile["axes"] = json!({axis:{"target":"d-pad","deadzone":8,"sensitivity":100,"curve":"linear"}});
                conf.push_str(&format!("[axis.{axis}]\ntarget = d-pad\ndeadzone = 8\n"));
                let (x, y) = [(0, -1), (0, 1), (-1, 0), (1, 0)][index % 4];
                if index < 40 {
                    frame.pads[(index - 32) / 4] = Some(((x + 1) as f32 / 2., (y + 1) as f32 / 2.));
                } else {
                    let side = (index - 40) / 4;
                    frame.axes[side * 2] = x * 32767;
                    frame.axes[side * 2 + 1] = y * 32767;
                }
            }
            _ => frame.buttons = 1 << index,
        }
        for layout in [from_windows(profile), from_linux(&conf)] {
            let mut mapper = Mapper::from_layout(&shared(&layout));
            let pair = Outputs::pair(4, actions::index("key-66").unwrap());
            assert_eq!(mapper.update(&frame, 0, 100).actions, pair, "{source}");
            assert_eq!(
                mapper.update(&Frame::default(), 0, 110).actions,
                Outputs::default(),
                "{source}"
            );
        }
    }
}

#[test]
fn v2_shares_portable_actions_and_legacy_strips_new_actions() {
    let l4 = INPUTS.iter().position(|&s| s == "l4").unwrap();
    for id in actions::LEGACY_END as usize..actions::IDS.len() {
        let name = actions::IDS[id];
        let mut layout = Layout::default();
        layout.assign_action(
            0,
            l4,
            padrelay::engine::Binding {
                output: id as u8,
                ..Default::default()
            },
        );
        let wire = layout
            .portable_json("Couch".into(), Default::default())
            .unwrap();
        let round = Layout::decode_exchange(wire.as_bytes()).unwrap().layout;
        if id == actions::OPEN_APP as usize {
            assert!(wire.contains(padrelay::layout::FORMAT));
            assert!(!wire.contains(name));
            assert_eq!(round.digital(0, l4).output, 0);
            assert!(layout.earlier_changes().is_empty());
        } else {
            assert!(wire.contains(padrelay::layout::EXTENDED_FORMAT), "{name}");
            assert_eq!(round, layout, "{name}");
            assert!(!layout.earlier_changes().is_empty(), "{name}");
        }

        let legacy_envelope = json!({
            "format": "padrelay-layout-1",
            "Title": "Legacy",
            "Profile": {"bindings": {"l4": {"output": name, "mode": "held"}}}
        });
        assert!(
            Layout::decode(&serde_json::to_vec(&legacy_envelope).unwrap()).is_err(),
            "{name} should be rejected in padrelay-layout-1"
        );

        let downgraded = layout.for_earlier_versions();
        assert!(!downgraded.has_v2_actions(), "{name}");
        let legacy_wire = downgraded
            .portable_json("Legacy".into(), Default::default())
            .unwrap();
        assert!(legacy_wire.contains("padrelay-layout-1"), "{name}");
        assert!(Layout::decode(legacy_wire.as_bytes()).is_ok(), "{name}");
    }
}
