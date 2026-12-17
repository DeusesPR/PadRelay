use super::*;
use serde_json::Value;

const STEAM_SAMPLE: &str = r#"// sample
controller_mappings {
 title "Offline test"
 actions { Alternate { title "Alternate" } }
 group { id 1 mode switches inputs {
 button_escape { activators {
 Full_Press {bindings {binding "xinput_button start, , "}}
 Long_Press {bindings {binding "controller_action CHANGE_PRESET 2 1 1, , "}}
 }}
 }}
 group { id 2 mode switches inputs {
 button_escape {activators { Long_Press {bindings {binding "controller_action CHANGE_PRESET 1 1 1, , "}} }}
 }}
 group {id 3 mode trigger inputs {
 click {activators {Full_Press { bindings {binding "xinput_button TRIGGER_LEFT"} settings {hold_repeats 1 repeat_rate 32}}}}
 edge {activators {Long_Press { bindings {binding "xinput_button TRIGGER_LEFT"} settings {long_press_time 0}}}}
 }}
 group {id 4 mode four_buttons inputs {
 button_a {activators {Full_Press {bindings {binding "key_press space" binding "mouse_button left"}}}}
 button_b {activators {Full_Press {bindings {binding "game_action foo jump"}}}}
 }}
 preset {id 0 name Default group_source_bindings {1 "switch active" 3 "left_trigger inactive" 4 "button_diamond active"}}
 preset {id 1 name Alternate group_source_bindings {2 "switch active" 3 "left_trigger active"}}
}"#;

fn parse_import_json(imp: &Import) -> LayoutFile {
    crate::layout::Layout::decode_exchange(&imp.json).expect("output must open in the Rust editor");
    serde_json::from_slice(&imp.json).expect("output JSON must deserialize as LayoutFile")
}

#[test]
fn steam_sample_parity_and_portability() {
    let imp = convert(STEAM_SAMPLE.as_bytes()).expect("valid sample must convert");
    let raw_val: Value = serde_json::from_slice(&imp.json).expect("valid JSON");
    let obj = raw_val.as_object().expect("top-level object");

    // No raw VDF, notes, sounds, or private profile fields.
    assert!(!obj.contains_key("SteamVDF"));
    assert!(!obj.contains_key("Notes"));
    assert!(!obj.contains_key("sounds"));
    let prof_obj = obj["Profile"].as_object().expect("Profile object");
    assert!(!prof_obj.contains_key("executable"));
    assert!(!prof_obj.contains_key("aliases"));
    assert!(!prof_obj.contains_key("title"));

    let doc = parse_import_json(&imp);
    assert_eq!(doc.format, "padrelay-layout-1");
    assert_eq!(doc.title, "Offline test");

    let base_bindings = doc.profile.bindings.as_ref().expect("base bindings");
    // Unassigned controls are explicitly silent.
    assert_eq!(base_bindings["lt"].output, "");
    assert_eq!(base_bindings["b"].output, "");
    // Chord binding on A: Space + Mouse left.
    assert_eq!(base_bindings["a"].output, "key-32");
    assert_eq!(base_bindings["a"].also.as_deref(), Some("mouse-left"));
    assert_eq!(base_bindings["start"].output, "start");

    // Paired Alternate set on long-press Start (500 ms, toggle).
    let sets = doc.profile.sets.as_ref().expect("action sets");
    assert_eq!(sets.len(), 1);
    let alt = &sets[0];
    assert_eq!(alt.name, "Alternate");
    assert_eq!(alt.hold, "start");
    assert_eq!(alt.toggle, Some(true));
    assert_eq!(alt.hold_ms, Some(500));

    let alt_bindings = alt.bindings.as_ref().expect("alt bindings");
    assert_eq!(alt_bindings["lt"].output, "lt");
    assert_eq!(alt_bindings["lt"].mode, "rapid-held");
    assert_eq!(alt_bindings["lt"].rate, Some(10));
    assert_eq!(alt_bindings["lt-soft"].output, "lt");
    assert_eq!(alt_bindings["lt-soft"].mode, "held");
    // Base bindings removed in Alternate become silent overrides.
    assert_eq!(alt_bindings["a"].output, "");

    let alt_axes = alt.axes.as_ref().expect("alt axes");
    assert_eq!(alt_axes["left-trigger"].target, "off");
    assert_eq!(alt_axes["left-trigger"].threshold, Some(85));
    assert_eq!(alt_axes["left-trigger"].soft, Some(15));

    // Warnings must explicitly mention game_action, rapid speed, hold time, and haptics.
    assert!(imp.warnings.iter().any(|w| w.contains("game_action")));
    assert!(imp.warnings.iter().any(|w| w.contains("repeats 10 times")));
    assert!(imp.warnings.iter().any(|w| w.contains("short tap")));
    assert!(imp.warnings.iter().any(|w| w.contains("Steam haptics")));
}

#[test]
fn sanitizes_long_and_unsafe_display_names() {
    let long_title = "🚙".repeat(135);
    let raw = STEAM_SAMPLE
        .replace("Offline test", &long_title)
        .replace("title \"Alternate\"", "title \"Next\u{202e}set\tname\"");
    let imp = convert(raw.as_bytes()).expect("should sanitize display names");
    let doc = parse_import_json(&imp);
    assert_eq!(doc.title, "🚙".repeat(128));
    let sets = doc.profile.sets.as_ref().expect("sets");
    assert_eq!(sets.len(), 1);
    assert_eq!(sets[0].name, "Next set name");
}

#[test]
fn title_falls_back_to_english_localization_and_default() {
    let localized = r##"
    controller_mappings {
        title "#Title_Token"
        localization { english { title "Localized Game" } }
        preset { id 0 name Base group_source_bindings {} }
    }"##;
    let imp = convert(localized.as_bytes()).expect("localized title");
    assert_eq!(parse_import_json(&imp).title, "Localized Game");

    let empty_title = r#"
    controller_mappings {
        title "\u0007"
        preset { id 0 name Default group_source_bindings {} }
    }"#;
    let imp2 = convert(empty_title.as_bytes()).expect("control-only title");
    // Note: \u0007 is literal in VDF, test actual ASCII control byte 0x07.
    assert!(!parse_import_json(&imp2).title.is_empty());

    let ctrl_title = "controller_mappings { title \"\x07\x1b\u{202e}\" preset { id 0 name Default group_source_bindings {} } }";
    let imp3 = convert(ctrl_title.as_bytes()).expect("control-only title fallback");
    assert_eq!(parse_import_json(&imp3).title, "Steam controller layout");
}

#[test]
fn gyro_mouse_import_uses_the_gyro_noise_threshold() {
    let imp = convert(
        br#"controller_mappings {
        title "Gyro aim"
        group { id 1 mode joystick_mouse inputs {} }
        preset { id 0 name Default group_source_bindings { 1 "gyro active" } }
    }"#,
    )
    .unwrap();
    let doc = parse_import_json(&imp);
    let gyro = &doc.profile.axes.as_ref().unwrap()["gyro"];
    assert_eq!(gyro.target, "mouse");
    assert_eq!(gyro.deadzone, 4);
}

#[test]
fn nondefault_axes_and_confirmable_approximations() {
    let vdf = r#"
    controller_mappings {
        title "Axes Test"
        group { id 1 mode dpad inputs {
            dpad_north { activators { Full_Press { bindings { binding "key_press w" } } } }
            click { activators { Full_Press { bindings { binding "xinput_button joystick_left" } } } }
            touch { activators { Full_Press { bindings { binding "key_press left_shift" } } } }
        }}
        group { id 2 mode joystick_mouse inputs {
            click { activators { Full_Press { bindings { binding "mouse_button middle" } } } }
        }}
        group { id 3 mode dpad settings { requires_click 1 } inputs {
            dpad_east { activators { Full_Press { bindings { binding "xinput_button dpad_right" } } } }
            click { activators { Full_Press { bindings { binding "mouse_button right" } } } }
        }}
        group { id 4 mode absolute_mouse inputs {
            touch { activators { Full_Press { bindings { binding "key_press left_control" } } } }
        }}
        group { id 5 mode mouse_joystick settings { output_joystick 1 } inputs {} }
        group { id 6 mode trigger settings { output_trigger 2 } inputs {
            edge { activators { Full_Press { bindings { binding "xinput_button trigger_right" } } } }
        }}
        group { id 7 mode trigger settings { output_trigger 1 } inputs {
            edge { activators { Full_Press { bindings { binding "key_press e" } } } }
        }}
        group { id 8 mode unknown_mode inputs {} }
        preset {
            id 0
            name Default
            group_source_bindings {
                1 "joystick active"
                2 "right_joystick active"
                3 "left_trackpad active"
                4 "right_trackpad active"
                5 "gyro active"
                6 "right_trigger active"
                7 "left_trigger active"
                8 "unknown_src active"
            }
        }
    }"#;

    let imp = convert(vdf.as_bytes()).expect("axes conversion");
    let doc = parse_import_json(&imp);
    let axes = doc.profile.axes.as_ref().expect("axes");
    let bindings = doc.profile.bindings.as_ref().expect("bindings");

    // Left stick dpad -> deadzone 24, ls-up = key-87 (W), ls = ls, ls-touch = key-160.
    assert_eq!(axes["left-stick"].target, "d-pad");
    assert_eq!(axes["left-stick"].deadzone, 24);
    assert_eq!(bindings["ls-up"].output, "key-87");
    assert_eq!(bindings["ls"].output, "ls");
    assert_eq!(bindings["ls-touch"].output, "key-160");

    // Right stick joystick_mouse -> target mouse, deadzone 18, rs = mouse-middle.
    assert_eq!(axes["right-stick"].target, "mouse");
    assert_eq!(axes["right-stick"].deadzone, 18);
    assert_eq!(bindings["rs"].output, "mouse-middle");

    // Left pad dpad with requires_click=1 -> click-d-pad, lpad-right = right, lpad-click = mouse-right.
    assert_eq!(axes["left-pad"].target, "click-d-pad");
    assert_eq!(bindings["lpad-right"].output, "right");
    assert_eq!(bindings["lpad-click"].output, "mouse-right");

    // Right pad absolute_mouse -> target mouse, rpad-touch = key-162 (Left Ctrl).
    assert_eq!(axes["right-pad"].target, "mouse");
    assert_eq!(bindings["rpad-touch"].output, "key-162");

    // Gyro mouse_joystick with output_joystick=1 -> left-stick, activation None (always).
    assert_eq!(axes["gyro"].target, "left-stick");
    assert_eq!(axes["gyro"].activation, None);

    // Right trigger analog output_trigger=2, normal held rt suppressed (analog handles it).
    assert_eq!(axes["right-trigger"].target, "right-trigger");
    assert_eq!(axes["right-trigger"].threshold, Some(85));
    assert_eq!(axes["right-trigger"].soft, Some(15));
    assert_eq!(bindings["rt-soft"].output, "");

    // Left trigger analog output_trigger=1, edge bound to E, no click -> copied to lt too.
    assert_eq!(axes["left-trigger"].target, "left-trigger");
    assert_eq!(bindings["lt-soft"].output, "key-69");
    assert_eq!(bindings["lt"].output, "key-69");

    // Approximations reported explicitly.
    assert!(
        imp.warnings
            .iter()
            .any(|w| w.contains("right_joystick uses PadRelay mouse speed."))
    );
    assert!(
        imp.warnings
            .iter()
            .any(|w| w.contains("right_trackpad uses relative mouse movement"))
    );
    assert!(
        imp.warnings
            .iter()
            .any(|w| w.contains("gyro uses stick movement without Steam trackball physics."))
    );
    assert!(
        imp.warnings
            .iter()
            .any(|w| w.contains("Source skipped: unknown_src"))
    );
}

#[test]
fn keys_mouse_and_activators_parity() {
    let vdf = r#"
    controller_mappings {
        title "Keys & Activators"
        group { id 1 mode four_buttons inputs {
            button_a { activators {
                Start_Press { bindings { binding "mouse_wheel scroll_up" } }
                Release { bindings { binding "mouse_wheel scroll_up" } }
            }}
            button_b { activators {
                Double_Press { bindings { binding "key_press return" } }
            }}
            button_x { activators {
                Soft_Press { bindings { binding "key_press up_arrow" } settings { toggle 1 hold_repeats 1 repeat_rate 15 } }
            }}
            button_y { activators {
                Full_Press { bindings {
                    binding "key_press right_control"
                    binding "key_press forward_slash"
                    binding "key_press f24"
                }}
            }}
        }}
        group { id 2 mode switches inputs {
            left_bumper { activators { Full_Press { bindings { binding "mouse_button back" } } } }
            right_bumper { activators { Full_Press { bindings { binding "mouse_button forward" } } } }
            button_back_left_lower { activators { Full_Press { bindings { binding "key_press capslock" } } } }
            button_back_right_lower { activators { Full_Press { bindings { binding "key_press numpad_0" } } } }
            button_menu { activators { Full_Press { bindings { binding "mouse_wheel scroll_down" } } } }
        }}
        preset { id 0 name Default group_source_bindings { 1 "button_diamond active" 2 "switch active" } }
    }"#;

    let imp = convert(vdf.as_bytes()).expect("keys & activators");
    let doc = parse_import_json(&imp);
    let b = doc.profile.bindings.as_ref().expect("bindings");

    assert_eq!(b["a"].output, "wheel-up");
    assert_eq!(b["a"].mode, "press-release");
    assert_eq!(b["b"].output, "key-13");
    assert_eq!(b["b"].mode, "double");
    assert_eq!(b["b"].delay_ms, Some(250));
    assert_eq!(b["x"].output, "key-38");
    assert_eq!(b["x"].mode, "rapid-toggle");
    assert_eq!(b["x"].rate, Some(10));
    assert_eq!(b["y"].output, "key-163");
    assert_eq!(b["y"].also.as_deref(), Some("key-191"));
    assert_eq!(b["lb"].output, "mouse-back");
    assert_eq!(b["rb"].output, "mouse-forward");
    assert_eq!(b["l5"].output, "key-20");
    assert_eq!(b["r5"].output, "key-96");
    assert_eq!(b["back"].output, "wheel-down");

    assert!(
        imp.warnings
            .iter()
            .any(|w| w.contains("x uses a physical press"))
    );
    assert!(
        imp.warnings
            .iter()
            .any(|w| w.contains("y skipped extra output"))
    );
}

#[test]
fn rejects_invalid_and_unbounded_inputs() {
    let cases: Vec<Vec<u8>> = vec![
        b"".to_vec(),
        STEAM_SAMPLE.as_bytes()[..STEAM_SAMPLE.len() - 1].to_vec(),
        b"controller_mappings { title \"oops }".to_vec(),
        "a {".repeat(90).into_bytes(),
        b"controller_mappings { }".to_vec(),
        b"other_root { preset { id 0 name Default } }".to_vec(),
        b"controller_mappings { title \"nul\0byte\" preset { id 0 name Default } }".to_vec(),
        vec![0xFF, 0xFE, 0xFD],
        b"controller_mappings { preset { id -1 name Bad } }".to_vec(),
        b"controller_mappings { preset { id 0 name A } preset { id 0 name B } }".to_vec(),
    ];

    for (idx, case) in cases.iter().enumerate() {
        assert!(
            convert(case).is_err(),
            "invalid case #{idx} unexpectedly succeeded"
        );
    }

    // UTF-8 BOM is accepted.
    let mut with_bom = b"\xEF\xBB\xBF".to_vec();
    with_bom.extend_from_slice(STEAM_SAMPLE.as_bytes());
    assert!(convert(&with_bom).is_ok());

    // Size > 4 MiB rejected.
    let oversized = vec![b' '; MAX_VDF_BYTES + 1];
    let err = convert(&oversized).expect_err("oversized must fail");
    assert!(err.contains("maximum size"));

    // Depth > 48 rejected cleanly without stack overflow.
    let deep = format!("{} {} {}", "a {".repeat(60), "k v", "}".repeat(60));
    let err = convert(deep.as_bytes()).expect_err("deep nesting must fail");
    assert!(err.contains("nesting depth"));

    // Token limit > 160,000 rejected.
    let mut many_tokens = String::from("controller_mappings { ");
    for _ in 0..85_000 {
        many_tokens.push_str("a b ");
    }
    many_tokens.push('}');
    let err = convert(many_tokens.as_bytes()).expect_err("token flood must fail");
    assert!(err.contains("token count"));
}

#[test]
fn rejects_too_many_presets_and_inputs() {
    let mut many_presets = String::from("controller_mappings {");
    for i in 0..65 {
        many_presets.push_str(&format!(
            " preset {{ id {i} name P{i} group_source_bindings {{}} }}"
        ));
    }
    many_presets.push('}');
    assert!(convert(many_presets.as_bytes()).is_err());

    let mut many_inputs = String::from("controller_mappings { group { id 1 mode switches inputs {");
    for i in 0..5005 {
        many_inputs.push_str(&format!(" unknown_{i} {{}}"));
    }
    many_inputs.push_str(
        "} } preset { id 0 name Default group_source_bindings { 1 \"switch active\" } } }",
    );
    let err = convert(many_inputs.as_bytes()).expect_err("input flood must fail");
    assert!(err.contains("too many Steam inputs"));
}

#[test]
fn warnings_are_deduplicated_sanitized_truncated_and_capped() {
    let mut groups = String::from("controller_mappings { title \"Warn Test\"");
    let mut bindings = String::new();
    for i in 0..95 {
        let long_src = format!("src_{i}_{}", "x".repeat(230));
        groups.push_str(&format!(" group {{ id {i} mode switches inputs {{}} }}"));
        bindings.push_str(&format!(" {i} \"{long_src} active\""));
    }
    groups.push_str(&format!(
        " preset {{ id 0 name Default group_source_bindings {{ {bindings} }} }} }}"
    ));

    let imp = convert(groups.as_bytes()).expect("should succeed with capped warnings");
    assert_eq!(imp.warnings.len(), MAX_WARNINGS + 1);
    assert_eq!(
        imp.warnings.last().map(String::as_str),
        Some("Additional unsupported settings omitted.")
    );
    for w in &imp.warnings {
        assert!(w.chars().count() <= MAX_WARNING_CHARS);
        assert!(!w.chars().any(is_forbidden_label_char));
    }
}

#[test]
fn handles_unpaired_sets_shifted_groups_analog_masking_and_escapes() {
    let vdf = r#"
    controller_mappings {
        title "Quoted \"Title\" \\ Path"
        group { id 1 mode trigger settings { output_trigger 1 } inputs {
            click { activators { Full_Press { bindings { binding "xinput_button trigger_left" } settings { hold_repeats 1 repeat_rate 20 } } } }
        }}
        group { id 2 mode absolute_mouse inputs {} }
        group { id 3 mode switches inputs {
            button_a { activators { Full_Press { bindings { binding "controller_action change_preset 2 1 1" } } } }
            button_b { activators { Start_Press { bindings { binding "controller_action change_preset 3 1 1" } } } }
        }}
        group { id 4 mode switches inputs {
            button_a { activators { Full_Press { bindings { binding "controller_action change_preset 1 1 1" } } } }
            button_x { activators { Full_Press { bindings { binding "controller_action change_preset 3 1 1" } } } }
        }}
        preset {
            id 0
            name Default
            group_source_bindings {
                1 "left_trigger active"
                2 "right_trigger active"
                3 "switch active"
                99 "button_diamond active"
                4 "joystick active modeshift"
            }
        }
        preset {
            id 1
            name Base
            group_source_bindings {
                4 "switch active"
            }
        }
        preset {
            id 2
            name Orphan
            group_source_bindings {}
        }
    }"#;

    let imp = convert(vdf.as_bytes()).expect("conversion should succeed with warnings");
    let doc = parse_import_json(&imp);

    assert_eq!(doc.title, "Quoted \"Title\" \\ Path");

    // Preset 1 named "Base" must be renamed to "Set 2" and paired on button "a".
    let sets = doc.profile.sets.as_ref().expect("sets");
    assert_eq!(sets.len(), 1);
    assert_eq!(sets[0].name, "Set 2");
    assert_eq!(sets[0].hold, "a");
    assert_eq!(sets[0].hold_ms, None);

    // Unsupported movement on right_trigger (absolute_mouse -> mouse not allowed for triggers) falls back to off.
    let axes = doc.profile.axes.as_ref().expect("axes");
    assert_eq!(axes["right-trigger"].target, "off");

    assert!(
        imp.warnings
            .iter()
            .any(|w| w.contains("analog travel may mask digital presses"))
    );
    assert!(
        imp.warnings
            .iter()
            .any(|w| w.contains("Unsupported movement: right_trigger / absolute_mouse"))
    );
    assert!(
        imp.warnings
            .iter()
            .any(|w| w.contains("Skipped missing or shifted group"))
    );
    assert!(
        imp.warnings
            .iter()
            .any(|w| w.contains("Skipped set change on start_press"))
    );
    assert!(
        imp.warnings
            .iter()
            .any(|w| w.contains("Additional switches in Set 2 were skipped."))
    );
    assert!(
        imp.warnings
            .iter()
            .any(|w| w.contains("Skipped set Orphan"))
    );
}
