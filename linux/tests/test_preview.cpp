#include "controls.hpp"
#include "preview.hpp"
#include "profile.hpp"

#include <algorithm>
#include <iostream>
#include <string>
#include <vector>

namespace {

int g_failures = 0;

void check(bool cond, const char* expr, int line) {
    if (!cond) {
        std::cerr << "FAIL [test_preview.cpp:" << line << "]: " << expr << "\n";
        ++g_failures;
    }
}

#define CHECK(expr) check((expr), #expr, __LINE__)

bool contains(const std::vector<std::string>& v, const std::string& item) {
    return std::find(v.begin(), v.end(), item) != v.end();
}

void test_command_parser() {
    using namespace padrelay;

    CHECK(parse_preview_command("").kind == PreviewCommandKind::None);
    CHECK(parse_preview_command("   \r\n").kind == PreviewCommandKind::None);
    CHECK(parse_preview_command("quit").kind == PreviewCommandKind::Quit);
    CHECK(parse_preview_command("  QUIT \r").kind == PreviewCommandKind::Quit);
    CHECK(parse_preview_command("reload").kind == PreviewCommandKind::Reload);

    {
        const auto c = parse_preview_command("down a");
        CHECK(c.kind == PreviewCommandKind::Down);
        CHECK(c.target == "a");
        CHECK(!c.has_axis_xy);
    }
    {
        const auto c = parse_preview_command("up left-trigger");
        CHECK(c.kind == PreviewCommandKind::Up);
        CHECK(c.target == "left-trigger");
    }
    {
        const auto c = parse_preview_command("down left-stick 12000 -24000");
        CHECK(c.kind == PreviewCommandKind::Down);
        CHECK(c.target == "left-stick");
        CHECK(c.has_axis_xy);
        CHECK(c.axis_x == 12000);
        CHECK(c.axis_y == -24000);
    }
    {
        const auto c = parse_preview_command("player 3");
        CHECK(c.kind == PreviewCommandKind::Player);
        CHECK(c.player == 3);
    }
    CHECK(parse_preview_command("player 0").kind == PreviewCommandKind::Invalid);
    CHECK(parse_preview_command("player 5").kind == PreviewCommandKind::Invalid);
    CHECK(parse_preview_command("player abc").kind == PreviewCommandKind::Invalid);
    CHECK(parse_preview_command("down").kind == PreviewCommandKind::Invalid);
    CHECK(parse_preview_command("bogus cmd").kind == PreviewCommandKind::Invalid);
}

void test_exact_json_contract() {
    using namespace padrelay;

    PreviewSession session(Profile::defaults());
    CHECK(session.apply_control_event("a", true));
    const PreviewSnapshot snap = session.evaluate(10);
    const std::string json = format_preview_json(snap);
    const std::string expected =
        "{\"players\":0,\"player\":1,\"battery\":-1,\"pressed\":[\"a\"],"
        "\"outputs\":[\"Xbox A\"],\"set\":\"Base controls\","
        "\"axes\":[0,0,0,0,0,0],\"rapid\":0,\"count\":0}";
    CHECK(json == expected);
    if (json != expected) {
        std::cerr << "  got:      " << json << "\n  expected: " << expected << "\n";
    }
}

void test_trigger_and_stick_simulation() {
    using namespace padrelay;

    Profile p = Profile::defaults();
    p.axes[static_cast<std::size_t>(AxisSource::RightStick)].target = AxisTarget::DPad;
    PreviewSession session(p);

    // Left trigger down -> raw axis[4] = 32767, pressed = ["left-trigger"], outputs = ["Xbox LT"]
    CHECK(session.apply_control_event("left-trigger", true));
    PreviewSnapshot snap = session.evaluate(10);
    CHECK(snap.axes[4] == 32767);
    CHECK(contains(snap.pressed, "left-trigger"));
    CHECK(contains(snap.outputs, "Xbox LT"));

    CHECK(session.apply_control_event("left-trigger", false));
    snap = session.evaluate(20);
    CHECK(snap.axes[4] == 0);
    CHECK(snap.pressed.empty());
    CHECK(snap.outputs.empty());

    // Left stick down -> raw axis[0] = 32767, pressed = ["left-stick"], outputs = ["Xbox Left Stick"]
    CHECK(session.apply_control_event("left-stick", true));
    snap = session.evaluate(30);
    CHECK(snap.axes[0] == 32767);
    CHECK(contains(snap.pressed, "left-stick"));
    CHECK(contains(snap.outputs, "Xbox Left Stick"));

    CHECK(session.apply_control_event("left-stick", false));
    snap = session.evaluate(40);
    CHECK(snap.axes[0] == 0);
    CHECK(snap.outputs.empty());

    // Right stick routed to D-pad -> Xbox D-pad Right
    CHECK(session.apply_control_event("right-stick", true));
    snap = session.evaluate(50);
    CHECK(snap.axes[2] == 32767);
    CHECK(contains(snap.pressed, "right-stick"));
    CHECK(contains(snap.outputs, "Xbox D-pad Right"));
}

void test_sets_toggle_and_rapid_steady_counter() {
    using namespace padrelay;

    Profile p = Profile::defaults();
    p.buttons[static_cast<std::size_t>(ButtonSource::R4)] = ButtonBinding{XboxOutput::B, ButtonMode::Rapid, 10};
    p.buttons[static_cast<std::size_t>(ButtonSource::L4)] = ButtonBinding{XboxOutput::LB, ButtonMode::Toggle, 10};

    ActionSet shift;
    shift.name = "shift";
    shift.trigger = ButtonSource::L5;
    shift.toggle = false;
    shift.buttons[ButtonSource::A] = ButtonBinding{XboxOutput::Y, ButtonMode::Held, 10};
    p.sets.push_back(shift);

    PreviewSession session(p);

    // Rapid 10 Hz => 50ms half-period
    CHECK(session.apply_control_event("r4", true));
    PreviewSnapshot s1 = session.evaluate(1000);
    CHECK(s1.rapid == 10);
    CHECK(s1.count == 1);
    CHECK(contains(s1.outputs, "Xbox B"));
    CHECK(session.next_wakeup_ms().has_value());
    CHECK(*session.next_wakeup_ms() == 1050);

    // Off half-cycle: rapid stays steady 10, count stays 1
    PreviewSnapshot s2 = session.evaluate(1050);
    CHECK(s2.rapid == 10);
    CHECK(s2.count == 1);
    CHECK(!contains(s2.outputs, "Xbox B"));

    // Next high half-cycle: count advances to 2
    PreviewSnapshot s3 = session.evaluate(1100);
    CHECK(s3.rapid == 10);
    CHECK(s3.count == 2);
    CHECK(contains(s3.outputs, "Xbox B"));

    // Release resets rapid and count to 0
    CHECK(session.apply_control_event("r4", false));
    PreviewSnapshot s4 = session.evaluate(1120);
    CHECK(s4.rapid == 0);
    CHECK(s4.count == 0);
    CHECK(s4.outputs.empty());
    CHECK(!session.next_wakeup_ms().has_value());

    // Action set hold: L5 switches to "shift", A maps to Xbox Y
    CHECK(session.apply_control_event("l5", true));
    CHECK(session.apply_control_event("a", true));
    PreviewSnapshot s5 = session.evaluate(1200);
    CHECK(s5.set == "shift");
    CHECK(contains(s5.pressed, "l5"));
    CHECK(contains(s5.pressed, "a"));
    CHECK(contains(s5.outputs, "Xbox Y"));
    CHECK(!contains(s5.outputs, "Xbox A"));

    // Release L5 -> back to "Base controls", A maps to Xbox A
    CHECK(session.apply_control_event("l5", false));
    PreviewSnapshot s6 = session.evaluate(1210);
    CHECK(s6.set == "Base controls");
    CHECK(contains(s6.outputs, "Xbox A"));
    CHECK(!contains(s6.outputs, "Xbox Y"));
    CHECK(session.apply_control_event("a", false));

    // Toggle L4 -> Xbox LB stays latched after release
    CHECK(session.apply_control_event("l4", true));
    CHECK(contains(session.evaluate(1220).outputs, "Xbox LB"));
    CHECK(session.apply_control_event("l4", false));
    CHECK(contains(session.evaluate(1230).outputs, "Xbox LB"));
    CHECK(session.apply_control_event("l4", true));
    CHECK(!contains(session.evaluate(1240).outputs, "Xbox LB"));
}

void test_multiplayer_and_physical_merge() {
    using namespace padrelay;

    PreviewSession session(Profile::defaults());

    RawControllerFrame p1{};
    p1.buttons[static_cast<std::size_t>(ButtonSource::X)] = true;
    p1.left_x = -16384;
    session.set_slot_physical_state(0, true, 82, p1);

    RawControllerFrame p2{};
    p2.buttons[static_cast<std::size_t>(ButtonSource::Y)] = true;
    p2.right_trigger = 32767;
    session.set_slot_physical_state(1, true, 45, p2);

    // Player 1 selected
    PreviewSnapshot s1 = session.evaluate(100);
    CHECK(s1.players == 2);
    CHECK(s1.player == 1);
    CHECK(s1.battery == 82);
    CHECK(contains(s1.pressed, "x"));
    CHECK(contains(s1.pressed, "left-stick"));
    CHECK(contains(s1.outputs, "Xbox X"));
    CHECK(contains(s1.outputs, "Xbox Left Stick"));
    CHECK(s1.axes[0] == -16384);

    // Switch to Player 2
    CHECK(session.select_player(2));
    PreviewSnapshot s2 = session.evaluate(110);
    CHECK(s2.players == 2);
    CHECK(s2.player == 2);
    CHECK(s2.battery == 45);
    CHECK(contains(s2.pressed, "y"));
    CHECK(contains(s2.pressed, "right-trigger"));
    CHECK(contains(s2.outputs, "Xbox Y"));
    CHECK(contains(s2.outputs, "Xbox RT"));
    CHECK(s2.axes[5] == 32767);

    // Switch to disconnected Player 3 -> battery -1, offline sim still works
    CHECK(session.select_player(3));
    CHECK(session.apply_control_event("b", true));
    PreviewSnapshot s3 = session.evaluate(120);
    CHECK(s3.players == 2);
    CHECK(s3.player == 3);
    CHECK(s3.battery == -1);
    CHECK(contains(s3.pressed, "b"));
    CHECK(contains(s3.outputs, "Xbox B"));

    // Switching to Player 4 preserves active simulated hold so GUI toggle state stays synced
    CHECK(session.select_player(4));
    PreviewSnapshot s4 = session.evaluate(130);
    CHECK(s4.player == 4);
    CHECK(contains(s4.pressed, "b"));
    CHECK(contains(s4.outputs, "Xbox B"));
    CHECK(session.apply_control_event("b", false));
    CHECK(session.evaluate(140).pressed.empty());
}

void test_json_escaping() {
    using namespace padrelay;
    CHECK(escape_json_string("a\"b\\c\n") == "a\\\"b\\\\c\\n");
}

}  // namespace

int main() {
    test_command_parser();
    test_exact_json_contract();
    test_trigger_and_stick_simulation();
    test_sets_toggle_and_rapid_steady_counter();
    test_multiplayer_and_physical_merge();
    test_json_escaping();

    if (g_failures == 0) {
        std::cout << "PASS: all PadRelay Linux preview unit tests succeeded.\n";
        return 0;
    }
    std::cerr << "FAILED: " << g_failures << " assertion(s) failed.\n";
    return 1;
}
