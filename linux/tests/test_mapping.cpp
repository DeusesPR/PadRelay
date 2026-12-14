#include "controls.hpp"
#include "mapping.hpp"
#include "profile.hpp"
#include "simulate.hpp"

#include <cmath>
#include <cstdlib>
#include <iostream>
#include <sstream>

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
}

void test_paddle_remapping_and_toggle_mode() {
    using namespace padrelay;
    Profile p = Profile::defaults();
    p.buttons[static_cast<std::size_t>(ButtonSource::L4)] = ButtonBinding{XboxOutput::A, ButtonMode::Held, 10};
    p.buttons[static_cast<std::size_t>(ButtonSource::R4)] = ButtonBinding{XboxOutput::LB, ButtonMode::Toggle, 10};
    p.buttons[static_cast<std::size_t>(ButtonSource::R5)] = ButtonBinding{XboxOutput::RT, ButtonMode::Held, 10};

    MappingEngine engine(p);

    // Press L4 + R4 + R5
    RawControllerFrame f{};
    f.buttons[static_cast<std::size_t>(ButtonSource::L4)] = true;
    f.buttons[static_cast<std::size_t>(ButtonSource::R4)] = true;
    f.buttons[static_cast<std::size_t>(ButtonSource::R5)] = true;
    XboxReport r = engine.update(f, 100);
    CHECK((r.buttons & kXboxBitA) != 0);
    CHECK((r.buttons & kXboxBitLB) != 0);
    CHECK(r.right_trigger == 255);

    // Release all: L4 & R5 release, R4 stays latched ON because of toggle mode
    f = RawControllerFrame{};
    r = engine.update(f, 150);
    CHECK((r.buttons & kXboxBitA) == 0);
    CHECK((r.buttons & kXboxBitLB) != 0);
    CHECK(r.right_trigger == 0);

    // Press R4 again -> toggles LB OFF
    f.buttons[static_cast<std::size_t>(ButtonSource::R4)] = true;
    r = engine.update(f, 200);
    CHECK((r.buttons & kXboxBitLB) == 0);
}

void test_rapid_timing() {
    using namespace padrelay;
    Profile p = Profile::defaults();
    // 10 Hz => 50ms high, 50ms low
    p.buttons[static_cast<std::size_t>(ButtonSource::A)] = ButtonBinding{XboxOutput::A, ButtonMode::Rapid, 10};
    MappingEngine engine(p);

    RawControllerFrame f{};
    f.buttons[static_cast<std::size_t>(ButtonSource::A)] = true;

    CHECK((engine.update(f, 1000).buttons & kXboxBitA) != 0);
    CHECK(engine.next_wakeup_ms().has_value());
    CHECK(*engine.next_wakeup_ms() == 1050);

    CHECK((engine.update(f, 1049).buttons & kXboxBitA) != 0);
    CHECK((engine.update(f, 1050).buttons & kXboxBitA) == 0);
    CHECK((engine.update(f, 1100).buttons & kXboxBitA) != 0);

    // Release clears rapid timer
    f.buttons[static_cast<std::size_t>(ButtonSource::A)] = false;
    CHECK((engine.update(f, 1110).buttons & kXboxBitA) == 0);
    CHECK(!engine.next_wakeup_ms().has_value());
}

void test_action_set_hold_and_toggle() {
    using namespace padrelay;
    Profile p = Profile::defaults();
    ActionSet shift;
    shift.name = "shift";
    shift.trigger = ButtonSource::L5;
    shift.toggle = false;
    shift.buttons[ButtonSource::A] = ButtonBinding{XboxOutput::Y, ButtonMode::Held, 10};
    p.sets.push_back(shift);

    MappingEngine engine(p);

    RawControllerFrame f{};
    f.buttons[static_cast<std::size_t>(ButtonSource::A)] = true;
    XboxReport r = engine.update(f, 10);
    CHECK(engine.active_set() == 0);
    CHECK((r.buttons & kXboxBitA) != 0);
    CHECK((r.buttons & kXboxBitY) == 0);

    // Hold L5 + A -> switches to shift set, A maps to Y
    f.buttons[static_cast<std::size_t>(ButtonSource::L5)] = true;
    r = engine.update(f, 20);
    CHECK(engine.active_set() == 1);
    CHECK((r.buttons & kXboxBitA) == 0);
    CHECK((r.buttons & kXboxBitY) != 0);

    // Release L5 -> returns cleanly to base set
    f.buttons[static_cast<std::size_t>(ButtonSource::L5)] = false;
    r = engine.update(f, 30);
    CHECK(engine.active_set() == 0);
    CHECK((r.buttons & kXboxBitA) != 0);
    CHECK((r.buttons & kXboxBitY) == 0);
}

void test_sticks_deadzone_curve_and_invert() {
    using namespace padrelay;
    Profile p = Profile::defaults();
    auto& ls = p.axes[static_cast<std::size_t>(AxisSource::LeftStick)];
    ls.deadzone = 20;
    ls.curve = ResponseCurve::Precision;
    ls.invert_y = true;

    MappingEngine engine(p);

    // Inside 20% deadzone -> zero
    RawControllerFrame f{};
    f.left_x = 5000;  // ~15%
    XboxReport r = engine.update(f, 10);
    CHECK(r.left_x == 0);
    CHECK(r.left_y == 0);

    // Halfway past deadzone (60% raw -> norm 0.5 -> precision 0.5^1.8 ~= 0.287)
    f.left_x = 19660;
    f.left_y = 0;
    r = engine.update(f, 20);
    CHECK(r.left_x > 8000 && r.left_x < 11000);

    // Full deflection + invert_y
    f.left_x = 0;
    f.left_y = 32767;
    r = engine.update(f, 30);
    CHECK(r.left_y < -32000);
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

    // Left trackpad touched on left edge -> D-pad Left
    RawControllerFrame f{};
    f.left_pad = TouchpadInput{true, 0.1f, 0.5f};
    // Gyro active only when LT pulled past threshold
    f.gyro_y = -1.75f;  // yaw right (+RX)
    f.left_trigger = 0;
    XboxReport r = engine.update(f, 10);
    CHECK(r.hat_x == -1);
    CHECK(r.right_x == 0);

    // Pull LT past 65% threshold -> gyro drives right stick X positive
    f.left_trigger = 30000;
    r = engine.update(f, 20);
    CHECK(r.right_x > 14000 && r.right_x < 18000);
    CHECK(r.left_trigger > 200);
}

void test_profile_parse_serialize_roundtrip() {
    using namespace padrelay;
    Profile orig = Profile::defaults();
    orig.name = "shooter";
    orig.rumble_scale = 75;
    orig.buttons[static_cast<std::size_t>(ButtonSource::L4)] = ButtonBinding{XboxOutput::A, ButtonMode::Held, 10};
    orig.buttons[static_cast<std::size_t>(ButtonSource::R4)] = ButtonBinding{XboxOutput::X, ButtonMode::Rapid, 15};
    orig.axes[static_cast<std::size_t>(AxisSource::LeftStick)].deadzone = 15;
    orig.axes[static_cast<std::size_t>(AxisSource::Gyro)].target = AxisTarget::RightStick;
    orig.axes[static_cast<std::size_t>(AxisSource::Gyro)].activation = "rpad-touch";

    ActionSet s;
    s.name = "aim";
    s.trigger = ButtonSource::L5;
    s.toggle = true;
    s.buttons[ButtonSource::B] = ButtonBinding{XboxOutput::RS, ButtonMode::Held, 10};
    orig.sets.push_back(s);

    const std::string text = serialize_profile_text(orig);
    const auto parsed = parse_profile_text(text);
    CHECK(parsed.ok);
    if (!parsed.ok) {
        std::cerr << "Parse error: " << parsed.error << "\n";
    }
    CHECK(parsed.profile == orig);

    // Invalid syntax should fail gracefully
    const auto bad = parse_profile_text("[buttons]\nnotabutton = a\n");
    CHECK(!bad.ok);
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
    test_paddle_remapping_and_toggle_mode();
    test_rapid_timing();
    test_action_set_hold_and_toggle();
    test_sticks_deadzone_curve_and_invert();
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
