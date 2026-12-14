#include "uinput_xbox.hpp"

#include <algorithm>
#include <iostream>
#include <linux/input.h>
#include <string>
#include <vector>

namespace {

int g_failures = 0;

void check(bool cond, const char* expr, int line) {
    if (!cond) {
        std::cerr << "FAIL [test_uinput.cpp:" << line << "]: " << expr << "\n";
        ++g_failures;
    }
}

#define CHECK(expr) check((expr), #expr, __LINE__)

bool contains_event(const std::vector<padrelay::EvdevEvent>& evs, uint16_t type, uint16_t code, int32_t value) {
    return std::find(evs.begin(), evs.end(), padrelay::EvdevEvent{type, code, value}) != evs.end();
}

void test_xbox360_identity_spec() {
    const auto spec = padrelay::xbox360_uinput_spec();
    CHECK(spec.bustype == BUS_USB);
    CHECK(spec.vendor == 0x045e);
    CHECK(spec.product == 0x028e);
    CHECK(spec.version == 0x0110);
    CHECK(std::string(spec.name) == "Microsoft X-Box 360 pad");
    CHECK(spec.ff_effects_max >= 16);
}

void test_evdev_xpad_encoding_and_diffs() {
    using namespace padrelay;
    XboxUInputEncoder enc;
    std::vector<EvdevEvent> evs;

    // Initial neutral frame emits full baseline + SYN_REPORT
    XboxReport neutral{};
    CHECK(enc.encode(neutral, evs));
    CHECK(!evs.empty());
    CHECK(evs.back() == (EvdevEvent{EV_SYN, SYN_REPORT, 0}));
    CHECK(contains_event(evs, EV_KEY, BTN_A, 0));
    CHECK(contains_event(evs, EV_KEY, BTN_X, 0));
    CHECK(contains_event(evs, EV_KEY, BTN_Y, 0));
    CHECK(contains_event(evs, EV_ABS, ABS_X, 0));
    CHECK(contains_event(evs, EV_ABS, ABS_Z, 0));

    // Identical frame emits zero events (diff suppression)
    evs.clear();
    CHECK(!enc.encode(neutral, evs));
    CHECK(evs.empty());

    // Press Xbox X, Y, RB, Left Stick right, Right Trigger 200, D-pad Up-Left
    XboxReport next{};
    next.buttons = kXboxBitX | kXboxBitY | kXboxBitRB;
    next.left_x = 32767;
    next.right_trigger = 200;
    next.hat_x = -1;
    next.hat_y = -1;

    evs.clear();
    CHECK(enc.encode(next, evs));
    // Verify canonical Linux xpad codes: Xbox X -> BTN_X (0x133), Xbox Y -> BTN_Y (0x134)
    CHECK(contains_event(evs, EV_KEY, BTN_X, 1));
    CHECK(contains_event(evs, EV_KEY, BTN_Y, 1));
    CHECK(contains_event(evs, EV_KEY, BTN_TR, 1));
    CHECK(contains_event(evs, EV_ABS, ABS_X, 32767));
    CHECK(contains_event(evs, EV_ABS, ABS_RZ, 200));
    CHECK(contains_event(evs, EV_ABS, ABS_HAT0X, -1));
    CHECK(contains_event(evs, EV_ABS, ABS_HAT0Y, -1));
    CHECK(evs.back() == (EvdevEvent{EV_SYN, SYN_REPORT, 0}));
    // Exactly 7 changed fields + 1 SYN_REPORT
    CHECK(evs.size() == 8);

    // Release only Xbox X
    next.buttons &= static_cast<uint16_t>(~kXboxBitX);
    evs.clear();
    CHECK(enc.encode(next, evs));
    CHECK(evs.size() == 2);
    CHECK(evs[0] == (EvdevEvent{EV_KEY, BTN_X, 0}));
    CHECK(evs[1] == (EvdevEvent{EV_SYN, SYN_REPORT, 0}));
}

void test_rumble_scaling() {
    using namespace padrelay;
    CHECK(scale_rumble_magnitude(65535, 100) == 65535);
    CHECK(scale_rumble_magnitude(65535, 0) == 0);
    CHECK(scale_rumble_magnitude(40000, 50) == 20000);
    CHECK(scale_rumble_magnitude(40000, 150) == 40000);  // clamped at 100%
    CHECK(scale_rumble_magnitude(40000, -10) == 0);      // clamped at 0%
}

}  // namespace

int main() {
    test_xbox360_identity_spec();
    test_evdev_xpad_encoding_and_diffs();
    test_rumble_scaling();

    if (g_failures == 0) {
        std::cout << "PASS: all PadRelay Linux uinput Xbox 360 tests succeeded.\n";
        return 0;
    }
    std::cerr << "FAILED: " << g_failures << " assertion(s) failed.\n";
    return 1;
}
