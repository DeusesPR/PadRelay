#include "controls.hpp"
#include "mapping.hpp"
#include "profile.hpp"
#include "simulate.hpp"

#include <algorithm>
#include <cmath>
#include <cstdlib>
#include <iostream>
#include <sstream>
#include <string>
#include <vector>

namespace {

int g_failures = 0;

void check(bool cond, const char* expr, int line) {
    if (!cond) {
        std::cerr << "FAIL [test_mapping.cpp:" << line << "]: " << expr << "\n";
        ++g_failures;
    }
}

#define CHECK(expr) check((expr), #expr, __LINE__)

void test_default_button_mapping() {
    using namespace padrelay;
    MappingEngine engine(Profile::defaults());
    CHECK(!engine.uses_desktop_output());

    RawControllerFrame f{};
    f.buttons[static_cast<std::size_t>(ButtonSource::A)] = true;
    f.buttons[static_cast<std::size_t>(ButtonSource::X)] = true;
    f.buttons[static_cast<std::size_t>(ButtonSource::Up)] = true;
    f.buttons[static_cast<std::size_t>(ButtonSource::Right)] = true;
    f.buttons[static_cast<std::size_t>(ButtonSource::L4)] = true;  // unassigned by default

    const XboxReport r = engine.update(f, 10);
    CHECK((r.buttons & kXboxBitA) != 0);
    CHECK((r.buttons & kXboxBitX) != 0);
    CHECK((r.buttons & kXboxBitB) == 0);
    CHECK((r.buttons & kXboxBitY) == 0);
    CHECK(r.hat_x == 1);
    CHECK(r.hat_y == -1);
    CHECK(engine.desktop_report().empty());
}

void test_canonical_windows_outputs_and_vk_table() {
    using namespace padrelay;
    const auto& actions = all_output_actions();
    // 1 none + 15 xbox btns + 2 xbox trigs + 7 mouse/wheel + 113 keys + 1 open-editor = 139
    CHECK(actions.size() == 139);

    const auto key_a = parse_output_action("key-65");
    CHECK(key_a.has_value());
    CHECK(key_a->kind == OutputKind::Key);
    CHECK(key_a->code == 65);
    CHECK(std::string(key_a->label) == "Keyboard A");
    CHECK(windows_vk_to_linux_key(65) == 30);  // KEY_A

    const auto key_space = parse_output_action("key-32");
    CHECK(key_space.has_value());
    CHECK(key_space->kind == OutputKind::Key);
    CHECK(key_space->code == 32);
    CHECK(windows_vk_to_linux_key(32) == 57);  // KEY_SPACE

    for (const auto& act : actions) {
        if (act.kind == OutputKind::Key) {
            CHECK(windows_vk_to_linux_key(static_cast<uint16_t>(act.code)) != 0);
        }
    }

    CHECK(parse_output_action("mouse-left")->kind == OutputKind::MouseButton);
    CHECK(parse_output_action("mouse-left")->code == 0);
    CHECK(parse_output_action("mouse-forward")->code == 4);
    CHECK(parse_output_action("wheel-up")->code == 5);
    CHECK(parse_output_action("wheel-down")->code == 6);
    CHECK(parse_output_action("open-editor")->kind == OutputKind::Editor);
    CHECK(parse_output_action("")->kind == OutputKind::None);
    CHECK(parse_output_action("none")->kind == OutputKind::None);
    CHECK(!parse_output_action("key-999").has_value());
}

void test_paddle_remapping_and_toggle_mode() {
    using namespace padrelay;
    Profile p = Profile::defaults();
    p.buttons[static_cast<std::size_t>(ButtonSource::L4)] = ButtonBinding{XboxOutput::A, ButtonMode::Held, 10};
    p.buttons[static_cast<std::size_t>(ButtonSource::R4)] = ButtonBinding{XboxOutput::LB, ButtonMode::Toggle, 10};
    p.buttons[static_cast<std::size_t>(ButtonSource::R5)] = ButtonBinding{XboxOutput::RT, ButtonMode::Held, 10};

    MappingEngine engine(p);

    RawControllerFrame f{};
    f.buttons[static_cast<std::size_t>(ButtonSource::L4)] = true;
    f.buttons[static_cast<std::size_t>(ButtonSource::R4)] = true;
    f.buttons[static_cast<std::size_t>(ButtonSource::R5)] = true;
    XboxReport r = engine.update(f, 100);
    CHECK((r.buttons & kXboxBitA) != 0);
    CHECK((r.buttons & kXboxBitLB) != 0);
    CHECK(r.right_trigger == 255);

    f = RawControllerFrame{};
    r = engine.update(f, 150);
    CHECK((r.buttons & kXboxBitA) == 0);
    CHECK((r.buttons & kXboxBitLB) != 0);
    CHECK(r.right_trigger == 0);

    f.buttons[static_cast<std::size_t>(ButtonSource::R4)] = true;
    r = engine.update(f, 200);
    CHECK((r.buttons & kXboxBitLB) == 0);
}

void test_rapid_and_rapid_toggle_telemetry() {
    using namespace padrelay;
    Profile p = Profile::defaults();
    // 10 Hz => 50ms high, 50ms low
    p.buttons[static_cast<std::size_t>(ButtonSource::A)] = ButtonBinding{XboxOutput::A, ButtonMode::Rapid, 10};
    p.buttons[static_cast<std::size_t>(ButtonSource::R4)] =
        ButtonBinding::from_id("key-65", ButtonMode::RapidToggle, 20);
    MappingEngine engine(p);
    CHECK(engine.uses_desktop_output());

    RawControllerFrame f{};
    f.buttons[static_cast<std::size_t>(ButtonSource::A)] = true;

    CHECK((engine.update(f, 1000).buttons & kXboxBitA) != 0);
    CHECK(engine.active_rapid_hz() == 10);
    CHECK(engine.rapid_pulse_count() == 1);
    CHECK((engine.active_rapid_mask() & (1ULL << static_cast<std::size_t>(ButtonSource::A))) != 0);
    CHECK(engine.next_wakeup_ms().has_value());
    CHECK(*engine.next_wakeup_ms() == 1050);

    CHECK((engine.update(f, 1049).buttons & kXboxBitA) != 0);
    // Off half-cycle: rapid mask and Hz remain steady
    CHECK((engine.update(f, 1050).buttons & kXboxBitA) == 0);
    CHECK(engine.active_rapid_hz() == 10);
    CHECK(engine.rapid_pulse_count() == 1);

    CHECK((engine.update(f, 1100).buttons & kXboxBitA) != 0);
    CHECK(engine.rapid_pulse_count() == 2);

    // Release clears held rapid timer and resets count
    f.buttons[static_cast<std::size_t>(ButtonSource::A)] = false;
    CHECK((engine.update(f, 1110).buttons & kXboxBitA) == 0);
    CHECK(engine.active_rapid_mask() == 0);
    CHECK(engine.active_rapid_hz() == 0);
    CHECK(engine.rapid_pulse_count() == 0);
    CHECK(!engine.next_wakeup_ms().has_value());

    // RapidToggle on R4 (20 Hz => 25ms half-period) persists after button release
    f.buttons[static_cast<std::size_t>(ButtonSource::R4)] = true;
    auto rep = engine.update_full(f, 2000);
    CHECK(rep.desktop.key_down(65));
    CHECK(engine.active_rapid_hz() == 20);
    CHECK(engine.rapid_pulse_count() == 1);
    CHECK(*engine.next_wakeup_ms() == 2025);

    f.buttons[static_cast<std::size_t>(ButtonSource::R4)] = false;
    rep = engine.update_full(f, 2005);
    CHECK(rep.desktop.key_down(65));

    rep = engine.update_full(f, 2025);
    CHECK(!rep.desktop.key_down(65));
    CHECK(engine.active_rapid_hz() == 20);
    CHECK(engine.rapid_pulse_count() == 1);

    rep = engine.update_full(f, 2050);
    CHECK(rep.desktop.key_down(65));
    CHECK(engine.rapid_pulse_count() == 2);

    // Second click of R4 turns RapidToggle off
    f.buttons[static_cast<std::size_t>(ButtonSource::R4)] = true;
    rep = engine.update_full(f, 2060);
    CHECK(!rep.desktop.key_down(65));
    CHECK(engine.active_rapid_mask() == 0);
    CHECK(engine.rapid_pulse_count() == 0);
    CHECK(!engine.next_wakeup_ms().has_value());
}

void test_timed_modes_and_secondary_actions() {
    using namespace padrelay;
    Profile p = Profile::defaults();
    p.buttons[static_cast<std::size_t>(ButtonSource::L4)] =
        ButtonBinding::from_id("key-32", ButtonMode::Tap, 10, 200, "mouse-left");
    p.buttons[static_cast<std::size_t>(ButtonSource::R4)] =
        ButtonBinding::from_id("key-65", ButtonMode::Long, 10, 300, "a");
    p.buttons[static_cast<std::size_t>(ButtonSource::L5)] =
        ButtonBinding::from_id("key-32", ButtonMode::Double, 10, 120, "mouse-right");
    p.buttons[static_cast<std::size_t>(ButtonSource::R5)] =
        ButtonBinding::from_id("b", ButtonMode::Release);
    p.buttons[static_cast<std::size_t>(ButtonSource::Quick)] =
        ButtonBinding::from_id("x", ButtonMode::PressRelease);

    MappingEngine engine(p);
    RawControllerFrame f{};

    // 1. Tap within 200ms -> 40ms pulse of Space + mouse-left on release
    f.buttons[static_cast<std::size_t>(ButtonSource::L4)] = true;
    auto r = engine.update_full(f, 0);
    CHECK(!r.desktop.key_down(32));
    CHECK(r.desktop.mouse_buttons == 0);

    f.buttons[static_cast<std::size_t>(ButtonSource::L4)] = false;
    r = engine.update_full(f, 120);
    CHECK(r.desktop.key_down(32));
    CHECK((r.desktop.mouse_buttons & kMouseBitLeft) != 0);
    CHECK(*engine.next_wakeup_ms() == 160);

    r = engine.update_full(f, 160);
    CHECK(!r.desktop.key_down(32));
    CHECK(r.desktop.mouse_buttons == 0);

    // Tap held too long (250ms > 200ms) -> suppressed
    f.buttons[static_cast<std::size_t>(ButtonSource::L4)] = true;
    engine.update_full(f, 200);
    f.buttons[static_cast<std::size_t>(ButtonSource::L4)] = false;
    r = engine.update_full(f, 450);
    CHECK(!r.desktop.key_down(32));

    // 2. Long press (300ms): early release cancels; 300ms hold activates key-65 + Xbox A until release
    f.buttons[static_cast<std::size_t>(ButtonSource::R4)] = true;
    r = engine.update_full(f, 500);
    CHECK(!r.desktop.key_down(65));
    CHECK(*engine.next_wakeup_ms() == 800);
    f.buttons[static_cast<std::size_t>(ButtonSource::R4)] = false;
    r = engine.update_full(f, 650);
    CHECK(!r.desktop.key_down(65));
    CHECK(!engine.next_wakeup_ms().has_value());

    f.buttons[static_cast<std::size_t>(ButtonSource::R4)] = true;
    engine.update_full(f, 1000);
    CHECK(!engine.update_full(f, 1299).desktop.key_down(65));
    r = engine.update_full(f, 1300);
    CHECK(r.desktop.key_down(65));
    CHECK((r.xbox.buttons & kXboxBitA) != 0);
    r = engine.update_full(f, 1500);
    CHECK(r.desktop.key_down(65));
    f.buttons[static_cast<std::size_t>(ButtonSource::R4)] = false;
    r = engine.update_full(f, 1510);
    CHECK(!r.desktop.key_down(65));
    CHECK((r.xbox.buttons & kXboxBitA) == 0);

    // 3. Double press (120ms apart, width 40ms): [0..40) ON, [40..120) OFF, [120..160) ON, 160+ OFF
    f.buttons[static_cast<std::size_t>(ButtonSource::L5)] = true;
    r = engine.update_full(f, 2000);
    CHECK(r.desktop.key_down(32) && (r.desktop.mouse_buttons & kMouseBitRight) != 0);
    r = engine.update_full(f, 2040);
    CHECK(!r.desktop.key_down(32) && r.desktop.mouse_buttons == 0);
    r = engine.update_full(f, 2120);
    CHECK(r.desktop.key_down(32) && (r.desktop.mouse_buttons & kMouseBitRight) != 0);
    r = engine.update_full(f, 2160);
    CHECK(!r.desktop.key_down(32) && r.desktop.mouse_buttons == 0);
    f.buttons[static_cast<std::size_t>(ButtonSource::L5)] = false;
    engine.update_full(f, 2200);

    // 4. Release & PressRelease 40ms pulses
    f.buttons[static_cast<std::size_t>(ButtonSource::R5)] = true;
    f.buttons[static_cast<std::size_t>(ButtonSource::Quick)] = true;
    r = engine.update_full(f, 3000);
    CHECK((r.xbox.buttons & kXboxBitB) == 0);
    CHECK((r.xbox.buttons & kXboxBitX) != 0);
    r = engine.update_full(f, 3040);
    CHECK((r.xbox.buttons & kXboxBitX) == 0);

    f.buttons[static_cast<std::size_t>(ButtonSource::R5)] = false;
    f.buttons[static_cast<std::size_t>(ButtonSource::Quick)] = false;
    r = engine.update_full(f, 3100);
    CHECK((r.xbox.buttons & kXboxBitB) != 0);
    CHECK((r.xbox.buttons & kXboxBitX) != 0);
    r = engine.update_full(f, 3140);
    CHECK((r.xbox.buttons & kXboxBitB) == 0);
    CHECK((r.xbox.buttons & kXboxBitX) == 0);
}

void test_delayed_and_chord_set_switches() {
    using namespace padrelay;

    // 1. Delayed hold (hold_ms = 200) on LB: short press sends 45ms LB tap; 200ms hold switches set
    {
        Profile p = Profile::defaults();
        ActionSet s;
        s.name = "rapid";
        s.trigger = ButtonSource::LB;
        s.toggle = false;
        s.hold_ms = 200;
        s.buttons[ButtonSource::Up] = ButtonBinding{XboxOutput::A, ButtonMode::Rapid, 10};
        p.sets.push_back(s);

        MappingEngine engine(p);
        RawControllerFrame f{};
        f.buttons[static_cast<std::size_t>(ButtonSource::Up)] = true;
        CHECK((engine.update(f, 0).buttons & kXboxBitUp) != 0);

        // Press LB at t=0, release early at t=100 -> 45ms LB pulse alongside Up
        f.buttons[static_cast<std::size_t>(ButtonSource::LB)] = true;
        XboxReport r = engine.update(f, 0);
        CHECK(engine.active_set() == 0);
        CHECK((r.buttons & kXboxBitLB) == 0);
        CHECK(*engine.next_wakeup_ms() == 200);

        f.buttons[static_cast<std::size_t>(ButtonSource::LB)] = false;
        r = engine.update(f, 100);
        CHECK(engine.active_set() == 0);
        CHECK((r.buttons & (kXboxBitUp | kXboxBitLB)) == (kXboxBitUp | kXboxBitLB));
        CHECK(*engine.next_wakeup_ms() == 145);

        // Re-press LB at t=120 during short pulse -> cancels LB pulse and arms fresh 200ms hold
        f.buttons[static_cast<std::size_t>(ButtonSource::LB)] = true;
        r = engine.update(f, 120);
        CHECK((r.buttons & kXboxBitLB) == 0);
        CHECK(*engine.next_wakeup_ms() == 320);

        // At t=319 still Base; at t=320 switches to set 1 and starts Rapid A
        CHECK(engine.update(f, 319).buttons == kXboxBitUp);
        r = engine.update(f, 320);
        CHECK(engine.active_set() == 1);
        CHECK(r.buttons == kXboxBitA);

        // Release LB at t=360 -> returns cleanly to Base with zero LB tap
        f.buttons[static_cast<std::size_t>(ButtonSource::LB)] = false;
        r = engine.update(f, 360);
        CHECK(engine.active_set() == 0);
        CHECK(r.buttons == kXboxBitUp);
        CHECK(!engine.next_wakeup_ms().has_value());

        // Exact boundary release at t + 200ms consumes LB without tap
        f.buttons[static_cast<std::size_t>(ButtonSource::LB)] = true;
        engine.update(f, 400);
        f.buttons[static_cast<std::size_t>(ButtonSource::LB)] = false;
        r = engine.update(f, 600);
        CHECK(engine.active_set() == 0);
        CHECK(r.buttons == kXboxBitUp);
        CHECK(!engine.next_wakeup_ms().has_value());
    }

    // 2. Chord beats single hold regardless of set order (including same-frame press) and falls back cleanly
    for (bool chord_first : {true, false}) {
        Profile p = Profile::defaults();
        ActionSet chord;
        chord.name = "chord";
        chord.trigger = ButtonSource::LB;
        chord.second = ButtonSource::RB;
        chord.buttons[ButtonSource::Up] = ButtonBinding{XboxOutput::B, ButtonMode::Held, 10};

        ActionSet single;
        single.name = "single";
        single.trigger = ButtonSource::LB;
        single.buttons[ButtonSource::Up] = ButtonBinding{XboxOutput::A, ButtonMode::Held, 10};

        const int want_chord = chord_first ? 1 : 2;
        const int want_single = chord_first ? 2 : 1;
        if (chord_first) {
            p.sets = {chord, single};
        } else {
            p.sets = {single, chord};
        }

        MappingEngine engine(p);
        RawControllerFrame f{};
        f.buttons[static_cast<std::size_t>(ButtonSource::Up)] = true;
        f.buttons[static_cast<std::size_t>(ButtonSource::LB)] = true;
        f.buttons[static_cast<std::size_t>(ButtonSource::RB)] = true;

        XboxReport r = engine.update(f, 100);
        CHECK(engine.active_set() == want_chord);
        CHECK(r.buttons == kXboxBitB);

        // Release RB while holding LB -> falls back to single hold without RB tap
        f.buttons[static_cast<std::size_t>(ButtonSource::RB)] = false;
        r = engine.update(f, 120);
        CHECK(engine.active_set() == want_single);
        CHECK(r.buttons == kXboxBitA);

        // Release LB -> returns to Base without LB tap
        f.buttons[static_cast<std::size_t>(ButtonSource::LB)] = false;
        r = engine.update(f, 140);
        CHECK(engine.active_set() == 0);
        CHECK(r.buttons == kXboxBitUp);
    }
}

void test_two_stage_triggers_and_own_axis_repeat() {
    using namespace padrelay;
    Profile p = Profile::defaults();
    auto& lt_ax = p.axes[static_cast<std::size_t>(AxisSource::LeftTrigger)];
    lt_ax.soft_threshold = 20;
    lt_ax.threshold = 75;
    lt_ax.target = AxisTarget::LeftTrigger;

    p.buttons[static_cast<std::size_t>(ButtonSource::LTSoft)] =
        ButtonBinding::from_id("key-32", ButtonMode::Tap, 10, 250);
    p.buttons[static_cast<std::size_t>(ButtonSource::LT)] =
        ButtonBinding{XboxOutput::LT, ButtonMode::Rapid, 20};

    MappingEngine engine(p);
    RawControllerFrame f{};

    // Quick soft pull + release -> fires 40ms Space tap
    f.left_trigger = 12000;  // ~36% (in soft band)
    auto r = engine.update_full(f, 0);
    CHECK(!r.desktop.key_down(32));
    CHECK(r.xbox.left_trigger > 70);

    f.left_trigger = 0;
    r = engine.update_full(f, 100);
    CHECK(r.desktop.key_down(32));
    r = engine.update_full(f, 140);
    CHECK(!r.desktop.key_down(32));

    // Soft pull followed by full pull cancels soft Tap and starts 20 Hz Rapid LT (suppressing analog during OFF-phase)
    f.left_trigger = 12000;
    engine.update_full(f, 200);
    f.left_trigger = 30000;  // ~91% (full pull)
    r = engine.update_full(f, 250);
    CHECK(!r.desktop.key_down(32));
    CHECK(r.xbox.left_trigger == 255);

    // At +25ms (OFF-phase of 20 Hz rapid): analog trigger is suppressed so LT drops cleanly to 0
    r = engine.update_full(f, 275);
    CHECK(r.xbox.left_trigger == 0);
    r = engine.update_full(f, 300);
    CHECK(r.xbox.left_trigger == 255);

    // Easing back into soft band from full pull suppresses lt-soft until returning below soft threshold
    f.left_trigger = 14000;
    r = engine.update_full(f, 310);
    f.left_trigger = 0;
    r = engine.update_full(f, 350);
    CHECK(!r.desktop.key_down(32));
}

void test_sticks_deadzone_curve_invert_and_dpad_bindings() {
    using namespace padrelay;
    Profile p = Profile::defaults();
    auto& ls = p.axes[static_cast<std::size_t>(AxisSource::LeftStick)];
    ls.deadzone = 20;
    ls.curve = ResponseCurve::Precision;
    ls.invert_y = true;

    auto& rs = p.axes[static_cast<std::size_t>(AxisSource::RightStick)];
    rs.target = AxisTarget::DPad;
    p.buttons[static_cast<std::size_t>(ButtonSource::RSUp)] = ButtonBinding::from_id("key-87");     // W
    p.buttons[static_cast<std::size_t>(ButtonSource::RSLeft)] = ButtonBinding::from_id("key-65");   // A
    p.buttons[static_cast<std::size_t>(ButtonSource::RSDown)] = ButtonBinding::from_id("key-83");   // S
    p.buttons[static_cast<std::size_t>(ButtonSource::RSRight)] = ButtonBinding::from_id("key-68");  // D

    MappingEngine engine(p);

    RawControllerFrame f{};
    f.left_x = 5000;
    XboxReport r = engine.update(f, 10);
    CHECK(r.left_x == 0);
    CHECK(r.left_y == 0);

    f.left_x = 19660;
    f.left_y = 0;
    r = engine.update(f, 20);
    CHECK(r.left_x > 8000 && r.left_x < 11000);

    f.left_x = 0;
    f.left_y = 32767;
    f.right_x = 32767;
    f.right_y = -32768;  // diagonal up-right -> W + D
    const auto full = engine.update_full(f, 30);
    CHECK(full.xbox.left_y < -32000);
    CHECK(full.desktop.key_down(87));
    CHECK(full.desktop.key_down(68));
    CHECK(!full.desktop.key_down(65));
    CHECK(!full.desktop.key_down(83));
}

void test_stick_pad_gyro_to_mouse_wheel_capsense_and_editor() {
    using namespace padrelay;
    Profile p = Profile::defaults();
    p.axes[static_cast<std::size_t>(AxisSource::RightStick)].target = AxisTarget::Mouse;
    p.axes[static_cast<std::size_t>(AxisSource::RightStick)].deadzone = 0;
    p.axes[static_cast<std::size_t>(AxisSource::LeftPad)].target = AxisTarget::Mouse;
    p.axes[static_cast<std::size_t>(AxisSource::LeftPad)].deadzone = 0;
    p.axes[static_cast<std::size_t>(AxisSource::Gyro)].target = AxisTarget::Mouse;
    p.axes[static_cast<std::size_t>(AxisSource::Gyro)].activation = "lt";

    p.buttons[static_cast<std::size_t>(ButtonSource::L4)] =
        ButtonBinding::from_id("wheel-up", ButtonMode::Rapid, 10);
    p.buttons[static_cast<std::size_t>(ButtonSource::LSTouch)] =
        ButtonBinding::from_id("mouse-middle");
    p.buttons[static_cast<std::size_t>(ButtonSource::Quick)] =
        ButtonBinding::from_id("open-editor");

    MappingEngine engine(p);
    CHECK(engine.uses_gyro());
    CHECK(engine.uses_desktop_output());

    // 1. Stick-to-mouse schedules 8ms wakeup and accumulates delta across frames
    RawControllerFrame f{};
    f.right_x = 32767;
    engine.update_full(f, 100);
    CHECK(*engine.next_wakeup_ms() == 108);
    auto r = engine.update_full(f, 116);  // 16ms at full X -> +16 px
    CHECK(r.desktop.mouse_dx == 16);
    CHECK(r.desktop.mouse_dy == 0);
    MouseMotion m = engine.take_mouse_motion();
    CHECK(m.dx == 16 && m.dy == 0);
    CHECK(engine.take_mouse_motion() == (MouseMotion{0, 0}));
    f.right_x = 0;
    engine.update_full(f, 120);

    // 2. Trackpad-to-mouse: initial touch produces 0 jump; swipe right produces positive dx
    f.left_pad = TouchpadInput{true, 0.25f, 0.5f};
    engine.update_full(f, 200);
    CHECK(engine.take_mouse_motion() == (MouseMotion{0, 0}));
    f.left_pad = TouchpadInput{true, 0.75f, 0.25f};  // dx = (+0.5 - -0.5)*400 = +400, dy = (-0.5 - 0)*400 = -200
    engine.update_full(f, 210);
    m = engine.take_mouse_motion();
    CHECK(m.dx == 400 && m.dy == -200);
    f.left_pad = TouchpadInput{false, 0.5f, 0.5f};
    engine.update_full(f, 220);

    // 3. Gyro-to-mouse active when LT held
    f.left_trigger = 32767;
    f.gyro_y = -3.5f;  // +1.0 yaw right
    f.gyro_timestamp_ns = 100000000ULL;
    engine.update_full(f, 300);
    f.gyro_timestamp_ns = 120000000ULL;  // +20ms -> 1.0 * 700 * 0.02 = +14 px
    engine.update_full(f, 320);
    m = engine.take_mouse_motion();
    CHECK(m.dx == 14 && m.dy == 0);
    f.left_trigger = 0;
    f.gyro_y = 0.0f;
    f.gyro_timestamp_ns = 0;
    engine.update_full(f, 330);

    // 4. Wheel-up Rapid ticks on each rising edge, capacitive touch, and open-editor latch
    f.buttons[static_cast<std::size_t>(ButtonSource::L4)] = true;
    f.buttons[static_cast<std::size_t>(ButtonSource::LSTouch)] = true;
    f.buttons[static_cast<std::size_t>(ButtonSource::Quick)] = true;
    r = engine.update_full(f, 400);
    CHECK(r.desktop.wheel_ticks == 1);
    CHECK((r.desktop.mouse_buttons & kMouseBitMiddle) != 0);
    CHECK(r.desktop.open_editor);
    CHECK(engine.take_editor_requested());
    CHECK(!engine.take_editor_requested());  // drained until next press edge

    // Held frame before next rapid edge -> wheel_ticks is 0
    r = engine.update_full(f, 410);
    CHECK(r.desktop.wheel_ticks == 0);
    // Off-phase at +50ms -> 0, next rising edge at +100ms -> +1 wheel tick
    CHECK(engine.update_full(f, 450).desktop.wheel_ticks == 0);
    CHECK(engine.update_full(f, 500).desktop.wheel_ticks == 1);
}

void test_trackpad_and_gyro_to_stick() {
    using namespace padrelay;
    Profile p = Profile::defaults();
    p.axes[static_cast<std::size_t>(AxisSource::LeftPad)].target = AxisTarget::DPad;
    p.axes[static_cast<std::size_t>(AxisSource::Gyro)].target = AxisTarget::RightStick;
    p.axes[static_cast<std::size_t>(AxisSource::Gyro)].activation = "lt";
    p.axes[static_cast<std::size_t>(AxisSource::Gyro)].sensitivity = 100;

    MappingEngine engine(p);
    CHECK(engine.uses_gyro());

    RawControllerFrame f{};
    f.left_pad = TouchpadInput{true, 0.1f, 0.5f};
    f.gyro_y = -1.75f;
    f.left_trigger = 0;
    XboxReport r = engine.update(f, 10);
    CHECK(r.hat_x == -1);
    CHECK(r.right_x == 0);

    f.left_trigger = 30000;
    r = engine.update(f, 20);
    CHECK(r.right_x > 14000 && r.right_x < 18000);
    CHECK(r.left_trigger > 200);
}

void test_profile_parse_serialize_roundtrip() {
    using namespace padrelay;
    Profile orig = Profile::defaults();
    orig.name = "hybrid-shooter";
    orig.rumble_scale = 75;
    orig.buttons[static_cast<std::size_t>(ButtonSource::L4)] =
        ButtonBinding::from_id("key-65", ButtonMode::Held, 10, 0, "mouse-left");
    orig.buttons[static_cast<std::size_t>(ButtonSource::R4)] =
        ButtonBinding::from_id("mouse-right", ButtonMode::RapidToggle, 15);
    orig.buttons[static_cast<std::size_t>(ButtonSource::LTSoft)] =
        ButtonBinding::from_id("key-32", ButtonMode::Tap, 10, 220);
    orig.buttons[static_cast<std::size_t>(ButtonSource::LSTouch)] =
        ButtonBinding::from_id("wheel-up", ButtonMode::Release);
    orig.buttons[static_cast<std::size_t>(ButtonSource::Quick)] =
        ButtonBinding::from_id("open-editor");

    orig.axes[static_cast<std::size_t>(AxisSource::LeftStick)].deadzone = 15;
    orig.axes[static_cast<std::size_t>(AxisSource::LeftTrigger)].soft_threshold = 25;
    orig.axes[static_cast<std::size_t>(AxisSource::LeftTrigger)].threshold = 80;
    orig.axes[static_cast<std::size_t>(AxisSource::RightPad)].target = AxisTarget::Mouse;
    orig.axes[static_cast<std::size_t>(AxisSource::Gyro)].target = AxisTarget::Mouse;
    orig.axes[static_cast<std::size_t>(AxisSource::Gyro)].activation = "rpad-touch";

    ActionSet s;
    s.name = "aim";
    s.trigger = ButtonSource::L5;
    s.second = ButtonSource::R5;
    s.toggle = true;
    s.hold_ms = 250;
    s.buttons[ButtonSource::B] = ButtonBinding::from_id("key-82", ButtonMode::Double, 10, 140, "rs");
    s.axes[AxisSource::Gyro] = orig.axes[static_cast<std::size_t>(AxisSource::Gyro)];
    s.axes[AxisSource::Gyro].sensitivity = 180;
    orig.sets.push_back(s);

    const std::string text = serialize_profile_text(orig);
    const auto parsed = parse_profile_text(text);
    CHECK(parsed.ok);
    if (!parsed.ok) {
        std::cerr << "Parse error: " << parsed.error << "\n";
    }
    CHECK(parsed.profile == orig);

    // Legacy .conf compatibility
    const auto legacy = parse_profile_text(
        "[general]\nname = legacy\nrumble_scale = 80\n"
        "[buttons]\nl4 = a\nr4 = b,rapid,12\nl5 = lb,toggle\n"
        "[set.shift]\ntrigger = r5\ntoggle = false\na = y\n");
    CHECK(legacy.ok);
    CHECK(legacy.profile.buttons[static_cast<std::size_t>(ButtonSource::R4)].mode == ButtonMode::Rapid);

    // Invalid syntax should fail gracefully
    CHECK(!parse_profile_text("[buttons]\nnotabutton = a\n").ok);
    CHECK(!parse_profile_text("[buttons]\nl4 = open-editor,toggle\n").ok);
    CHECK(!parse_profile_text("[buttons]\nl4 = a+open-editor\n").ok);
    CHECK(!parse_profile_text("[set.bad]\ntrigger = l4\nsecond = l4\n").ok);
}

void test_simulation_script_runner() {
    using namespace padrelay;
    Profile p = Profile::defaults();
    p.buttons[static_cast<std::size_t>(ButtonSource::L4)] = ButtonBinding{XboxOutput::A, ButtonMode::Held, 10};
    p.buttons[static_cast<std::size_t>(ButtonSource::R4)] = ButtonBinding{XboxOutput::B, ButtonMode::Rapid, 10};

    std::istringstream script(
        "# Simulated mapping script\n"
        "press l4\n"
        "expect_btn a 1\n"
        "release l4\n"
        "expect_btn a 0\n"
        "press r4\n"
        "expect_btn b 1\n"
        "advance 50\n"
        "expect_btn b 0\n"
        "advance 50\n"
        "expect_btn b 1\n"
        "axis lt 32767\n"
        "expect_axis lt 250 255\n"
    );
    std::ostringstream out, err;
    const int rc = run_simulation_script(p, script, out, err);
    CHECK(rc == 0);
    if (rc != 0) {
        std::cerr << "Simulation error: " << err.str() << "\n";
    }
}

}  // namespace

int main() {
    test_default_button_mapping();
    test_canonical_windows_outputs_and_vk_table();
    test_paddle_remapping_and_toggle_mode();
    test_rapid_and_rapid_toggle_telemetry();
    test_timed_modes_and_secondary_actions();
    test_delayed_and_chord_set_switches();
    test_two_stage_triggers_and_own_axis_repeat();
    test_sticks_deadzone_curve_invert_and_dpad_bindings();
    test_stick_pad_gyro_to_mouse_wheel_capsense_and_editor();
    test_trackpad_and_gyro_to_stick();
    test_profile_parse_serialize_roundtrip();
    test_simulation_script_runner();

    if (g_failures == 0) {
        std::cout << "PASS: all PadRelay Linux mapping and profile tests succeeded.\n";
        return 0;
    }
    std::cerr << "FAILED: " << g_failures << " assertion(s) failed.\n";
    return 1;
}
