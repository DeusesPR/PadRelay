#include "uinput_desktop.hpp"

#include <algorithm>
#include <array>
#include <cerrno>
#include <chrono>
#include <csignal>
#include <cstring>
#include <fcntl.h>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <linux/input.h>
#include <string>
#include <unistd.h>
#include <vector>

namespace {

int g_failures = 0;

void check(bool cond, const char* expr, int line) {
    if (!cond) {
        std::cerr << "FAIL [test_desktop_output.cpp:" << line << "]: " << expr << "\n";
        ++g_failures;
    }
}

#define CHECK(expr) check((expr), #expr, __LINE__)

bool contains_event(const std::vector<padrelay::EvdevEvent>& evs,
                    uint16_t type, uint16_t code, int32_t value) {
    return std::find(evs.begin(), evs.end(), padrelay::EvdevEvent{type, code, value}) != evs.end();
}

std::size_t event_index(const std::vector<padrelay::EvdevEvent>& evs,
                        uint16_t type, uint16_t code, int32_t value) {
    const auto it = std::find(evs.begin(), evs.end(), padrelay::EvdevEvent{type, code, value});
    return static_cast<std::size_t>(std::distance(evs.begin(), it));
}

std::vector<padrelay::EvdevEvent> drain_pipe_events(int read_fd) {
    std::vector<padrelay::EvdevEvent> out;
    struct input_event ie{};
    for (;;) {
        const ssize_t rc = ::read(read_fd, &ie, sizeof(ie));
        if (rc == static_cast<ssize_t>(sizeof(ie))) {
            out.push_back(padrelay::EvdevEvent{ie.type, ie.code, ie.value});
            continue;
        }
        break;
    }
    return out;
}

void write_text_file(const std::filesystem::path& p, const std::string& content, int bump_seconds) {
    {
        std::ofstream out(p, std::ios::binary | std::ios::trunc);
        out.write(content.data(), static_cast<std::streamsize>(content.size()));
    }
    std::error_code ec;
    const auto base_t = std::filesystem::file_time_type::clock::now() + std::chrono::seconds(bump_seconds);
    std::filesystem::last_write_time(p, base_t, ec);
}

void test_desktop_identity_and_vk_mapping() {
    using namespace padrelay;

    const auto spec = desktop_uinput_spec();
    CHECK(spec.vendor != 0x28de);  // Must never match Valve Steam Controller filter
    CHECK(spec.vendor != 0x045e);  // Must never impersonate Microsoft Xbox 360 pad
    CHECK(std::string(spec.name).find("PadRelay") != std::string::npos);

    // udev input_id requires KEY_ESC..KEY_S (1..31) for ID_INPUT_KEYBOARD=1
    // plus BTN_LEFT for ID_INPUT_MOUSE=1.
    const auto& all_keys = all_desktop_evdev_keys();
    for (uint16_t code = KEY_ESC; code <= KEY_S; ++code) {
        CHECK(std::binary_search(all_keys.begin(), all_keys.end(), code));
    }
    CHECK(std::binary_search(all_keys.begin(), all_keys.end(), static_cast<uint16_t>(BTN_LEFT)));
    CHECK(std::binary_search(all_keys.begin(), all_keys.end(), static_cast<uint16_t>(BTN_RIGHT)));
    CHECK(std::binary_search(all_keys.begin(), all_keys.end(), static_cast<uint16_t>(BTN_MIDDLE)));
    CHECK(std::binary_search(all_keys.begin(), all_keys.end(), static_cast<uint16_t>(BTN_SIDE)));
    CHECK(std::binary_search(all_keys.begin(), all_keys.end(), static_cast<uint16_t>(BTN_EXTRA)));

    // Standard Windows VK IDs (key-65 = 'A', etc.)
    CHECK(desktop_vk_to_evdev(65) == KEY_A);
    CHECK(desktop_vk_to_evdev(90) == KEY_Z);
    CHECK(desktop_vk_to_evdev(48) == KEY_0);
    CHECK(desktop_vk_to_evdev(49) == KEY_1);
    CHECK(desktop_vk_to_evdev(57) == KEY_9);
    CHECK(desktop_vk_to_evdev(0x20) == KEY_SPACE);
    CHECK(desktop_vk_to_evdev(0x0D) == KEY_ENTER);
    CHECK(desktop_vk_to_evdev(0x1B) == KEY_ESC);
    CHECK(desktop_vk_to_evdev(0x09) == KEY_TAB);
    CHECK(desktop_vk_to_evdev(0x08) == KEY_BACKSPACE);
    CHECK(desktop_vk_to_evdev(0xA0) == KEY_LEFTSHIFT);
    CHECK(desktop_vk_to_evdev(0xA1) == KEY_RIGHTSHIFT);
    CHECK(desktop_vk_to_evdev(0xA2) == KEY_LEFTCTRL);
    CHECK(desktop_vk_to_evdev(0xA3) == KEY_RIGHTCTRL);
    CHECK(desktop_vk_to_evdev(0xA4) == KEY_LEFTALT);
    CHECK(desktop_vk_to_evdev(0xA5) == KEY_RIGHTALT);
    CHECK(desktop_vk_to_evdev(96) == KEY_KP0);
    CHECK(desktop_vk_to_evdev(111) == KEY_KPSLASH);
    CHECK(desktop_vk_to_evdev(112) == KEY_F1);
    CHECK(desktop_vk_to_evdev(123) == KEY_F12);
    CHECK(desktop_vk_to_evdev(135) == KEY_F24);
    CHECK(desktop_vk_to_evdev(186) == KEY_SEMICOLON);
    CHECK(desktop_vk_to_evdev(192) == KEY_GRAVE);
    CHECK(desktop_vk_to_evdev(222) == KEY_APOSTROPHE);
    CHECK(desktop_vk_to_evdev(0) == 0);
    CHECK(desktop_vk_to_evdev(7) == 0);

    CHECK(parse_desktop_key_action("key-65") == uint8_t{65});
    CHECK(parse_desktop_key_action("KEY-160") == uint8_t{160});
    CHECK(!parse_desktop_key_action("key-0").has_value());
    CHECK(!parse_desktop_key_action("key-7").has_value());
    CHECK(!parse_desktop_key_action("key-300").has_value());
    CHECK(!parse_desktop_key_action("a").has_value());

    DesktopState st{};
    CHECK(apply_desktop_action(st, "key-65", true));
    CHECK(apply_desktop_action(st, "mouse-left", true));
    CHECK(apply_desktop_action(st, "wheel-up", true));
    CHECK(st.test_vk(65));
    CHECK((st.mouse_buttons & kDesktopMouseLeft) != 0);
    CHECK((st.mouse_buttons & kDesktopWheelUp) != 0);
}

void test_modifier_ordering_and_alias_vks() {
    using namespace padrelay;

    DesktopUInputEncoder enc;
    std::vector<EvdevEvent> evs;

    // Press Ctrl (VK 162) + C (VK 67) simultaneously: modifier must press first.
    DesktopState chord{};
    chord.set_vk(162, true);
    chord.set_vk(67, true);
    CHECK(enc.encode(chord, evs));
    CHECK(evs.size() == 3);
    CHECK(event_index(evs, EV_KEY, KEY_LEFTCTRL, 1) < event_index(evs, EV_KEY, KEY_C, 1));
    CHECK(evs.back() == (EvdevEvent{EV_SYN, SYN_REPORT, 0}));

    // Transition directly from Ctrl+C to V (VK 86):
    // C must release before LeftCtrl releases, and both must release before V presses.
    DesktopState next{};
    next.set_vk(86, true);
    evs.clear();
    CHECK(enc.encode(next, evs));
    CHECK(evs.size() == 4);
    const auto idx_rel_c = event_index(evs, EV_KEY, KEY_C, 0);
    const auto idx_rel_ctrl = event_index(evs, EV_KEY, KEY_LEFTCTRL, 0);
    const auto idx_press_v = event_index(evs, EV_KEY, KEY_V, 1);
    CHECK(idx_rel_c < idx_rel_ctrl);
    CHECK(idx_rel_ctrl < idx_press_v);
    CHECK(evs.back() == (EvdevEvent{EV_SYN, SYN_REPORT, 0}));

    // Alias VKs (VK_SHIFT=16 and VK_LSHIFT=160 both map to KEY_LEFTSHIFT):
    // releasing one while the other remains held must not release KEY_LEFTSHIFT.
    enc.reset();
    evs.clear();
    DesktopState both_shifts{};
    both_shifts.set_vk(16, true);
    both_shifts.set_vk(160, true);
    CHECK(enc.encode(both_shifts, evs));
    CHECK(evs.size() == 2);
    CHECK(evs[0] == (EvdevEvent{EV_KEY, KEY_LEFTSHIFT, 1}));

    both_shifts.set_vk(16, false);
    evs.clear();
    CHECK(!enc.encode(both_shifts, evs));
    CHECK(evs.empty());

    both_shifts.set_vk(160, false);
    evs.clear();
    CHECK(enc.encode(both_shifts, evs));
    CHECK(evs.size() == 2);
    CHECK(evs[0] == (EvdevEvent{EV_KEY, KEY_LEFTSHIFT, 0}));
}

void test_merged_4player_states_and_release_on_reconnect() {
    using namespace padrelay;

    DesktopStateMerger merger;
    DesktopUInputEncoder enc;
    std::vector<EvdevEvent> evs;

    // Player 1 & Player 2 both hold 'A' (key-65) and mouse-left;
    // Player 3 holds 'W' (key-87); Player 4 moves mouse (12, -5) and scrolls wheel-up.
    DesktopState p1{};
    apply_desktop_action(p1, "key-65", true);
    apply_desktop_action(p1, "mouse-left", true);
    p1.dx = 4;

    DesktopState p2{};
    apply_desktop_action(p2, "key-65", true);
    apply_desktop_action(p2, "mouse-left", true);

    DesktopState p3{};
    apply_desktop_action(p3, "key-87", true);

    DesktopState p4{};
    apply_desktop_action(p4, "wheel-up", true);
    p4.dx = 8;
    p4.dy = -5;

    merger.update_slot(0, p1);
    merger.update_slot(1, p2);
    merger.update_slot(2, p3);
    merger.update_slot(3, p4);

    CHECK(enc.encode(merger.take_merged(), evs));
    CHECK(contains_event(evs, EV_KEY, KEY_A, 1));
    CHECK(contains_event(evs, EV_KEY, KEY_W, 1));
    CHECK(contains_event(evs, EV_KEY, BTN_LEFT, 1));
    CHECK(contains_event(evs, EV_REL, REL_X, 12));
    CHECK(contains_event(evs, EV_REL, REL_Y, -5));
    CHECK(contains_event(evs, EV_REL, REL_WHEEL, 1));

    // Player 1 releases key-65 (while Player 2 still holds key-65) and taps wheel-up
    // while Player 4 still has wheel-up held.
    p1.dx = 0;
    apply_desktop_action(p1, "key-65", false);
    apply_desktop_action(p1, "mouse-left", false);
    apply_desktop_action(p1, "wheel-up", true);
    merger.update_slot(0, p1);

    evs.clear();
    CHECK(enc.encode(merger.take_merged(), evs));
    // Neither KEY_A nor BTN_LEFT may release because Player 2 still holds both!
    CHECK(!contains_event(evs, EV_KEY, KEY_A, 0));
    CHECK(!contains_event(evs, EV_KEY, BTN_LEFT, 0));
    // Player 1's independent wheel-up rising edge still emits +1 wheel tick!
    CHECK(contains_event(evs, EV_REL, REL_WHEEL, 1));

    // Player 2 disconnects / reconnects -> clear_slot(1) releases KEY_A and BTN_LEFT,
    // while leaving Player 3's KEY_W undisturbed.
    merger.clear_slot(1);
    evs.clear();
    CHECK(enc.encode(merger.take_merged(), evs));
    CHECK(contains_event(evs, EV_KEY, KEY_A, 0));
    CHECK(contains_event(evs, EV_KEY, BTN_LEFT, 0));
    CHECK(!contains_event(evs, EV_KEY, KEY_W, 0));

    // Player 3 reconnects -> clear_slot(2) releases KEY_W.
    merger.clear_slot(2);
    evs.clear();
    CHECK(enc.encode(merger.take_merged(), evs));
    CHECK(contains_event(evs, EV_KEY, KEY_W, 0));
    CHECK(!enc.has_active_outputs());
}

void test_opted_in_lazy_open_and_output_failures() {
    using namespace padrelay;

    std::signal(SIGPIPE, SIG_IGN);

    UInputDesktop desktop;
    desktop.set_device_paths_for_testing({"/tmp/padrelay-nonexistent-uinput-device-test"});

    // 1. Not opted in + empty state -> never opens device and never records failure.
    std::string err;
    CHECK(desktop.submit(DesktopState{}, 100, false, &err));
    CHECK(!desktop.is_open());
    CHECK(!desktop.degraded());
    CHECK(desktop.failure_count() == 0);

    // 2. Opted in with unavailable uinput -> fails cleanly, rate-limits logs, backs off retries.
    DesktopState press_a{};
    press_a.set_vk(65, true);
    CHECK(!desktop.submit(press_a, 1000, true, &err));
    CHECK(!err.empty());
    CHECK(desktop.degraded());
    CHECK(desktop.failure_count() == 1);
    CHECK(desktop.should_log_failure(1000));
    CHECK(!desktop.should_log_failure(2000));  // suppressed within cooldown

    // Within 3000ms retry backoff -> fails fast without re-hammering open()
    CHECK(!desktop.submit(press_a, 2500, true, &err));
    CHECK(!desktop.should_log_failure(2500));

    // 3. Attach isolated non-blocking pipe to test real kernel write(), EAGAIN rollback, and EPIPE recovery.
    int fds[2] = {-1, -1};
    CHECK(::pipe(fds) == 0);
    const int rfd = fds[0];
    const int wfd = fds[1];
    (void)fcntl(rfd, F_SETFL, fcntl(rfd, F_GETFL, 0) | O_NONBLOCK);
    (void)fcntl(wfd, F_SETFL, fcntl(wfd, F_GETFL, 0) | O_NONBLOCK);

    desktop.attach_fd_for_testing(wfd, true);
    CHECK(desktop.is_open());

    DesktopState active{};
    active.set_vk(65, true);
    active.set_mouse(kDesktopMouseRight, true);
    active.dx = 15;
    active.dy = -9;
    CHECK(desktop.submit(active, 5000, true, &err));
    CHECK(!desktop.degraded());

    uint64_t suppressed = 0;
    CHECK(desktop.take_recovery_notice(&suppressed));
    CHECK(suppressed >= 1);

    const auto received1 = drain_pipe_events(rfd);
    CHECK(contains_event(received1, EV_KEY, KEY_A, 1));
    CHECK(contains_event(received1, EV_KEY, BTN_RIGHT, 1));
    CHECK(contains_event(received1, EV_REL, REL_X, 15));
    CHECK(contains_event(received1, EV_REL, REL_Y, -9));
    CHECK(!received1.empty() && received1.back() == (EvdevEvent{EV_SYN, SYN_REPORT, 0}));

    // Fill pipe buffer completely to induce real EAGAIN on key release!
    std::array<char, 4096> filler{};
    while (::write(wfd, filler.data(), filler.size()) > 0) {
    }
    CHECK(!desktop.submit(DesktopState{}, 5100, true, &err));
    CHECK(desktop.degraded());
    CHECK(desktop.is_open());  // Transient EAGAIN keeps fd alive and rolls back encoder snapshot

    // Drain filler bytes, then retry neutral submit: KEY_A=0 and BTN_RIGHT=0 MUST be delivered!
    while (::read(rfd, filler.data(), filler.size()) > 0) {
    }
    CHECK(desktop.submit(DesktopState{}, 5110, true, &err));
    CHECK(!desktop.degraded());
    const auto received_release = drain_pipe_events(rfd);
    CHECK(contains_event(received_release, EV_KEY, KEY_A, 0));
    CHECK(contains_event(received_release, EV_KEY, BTN_RIGHT, 0));

    // Close read end of pipe -> induces fatal EPIPE write error, closing broken fd cleanly.
    ::close(rfd);
    CHECK(!desktop.submit(press_a, 6000, true, &err));
    CHECK(desktop.degraded());
    CHECK(!desktop.is_open());
}

void test_per_player_runtime_profiles_undisturbed() {
    using namespace padrelay;

    char tmpl[] = "/tmp/padrelay-desktop-test-XXXXXX";
    char* dir_ptr = ::mkdtemp(tmpl);
    CHECK(dir_ptr != nullptr);
    if (!dir_ptr) return;
    const std::filesystem::path dir(dir_ptr);

    struct Cleanup {
        std::filesystem::path p;
        ~Cleanup() {
            std::error_code ec;
            std::filesystem::remove_all(p, ec);
        }
    } cleanup{dir};

    const auto make_conf = [](const std::string& name, int rumble) {
        return "[general]\nname = " + name + "\nrumble_scale = " + std::to_string(rumble) + "\n";
    };

    // 1. Non-runtime.conf filename must ignore sibling player1.conf.
    const auto normal_path = dir / "profile.conf";
    const auto p1_path = dir / "player1.conf";
    const auto p2_path = dir / "player2.conf";
    const auto p3_path = dir / "player3.conf";
    write_text_file(normal_path, make_conf("main-prof", 80), 1);
    write_text_file(p1_path, make_conf("p1-override", 40), 1);

    SlotProfileManager normal_mgr;
    std::string err;
    CHECK(normal_mgr.init(normal_path.string(), 4, &err));
    CHECK(!normal_mgr.is_runtime_mode());
    CHECK(normal_mgr.slot_profile(0).name == "main-prof");
    CHECK(!normal_mgr.slot_has_override(0));

    // 2. runtime.conf loads optional sibling player1.conf..player4.conf independently.
    const auto runtime_path = dir / "runtime.conf";
    write_text_file(runtime_path, make_conf("auto-base", 100), 2);
    write_text_file(p1_path, make_conf("p1-custom", 25), 2);
    write_text_file(p3_path, make_conf("p3-custom", 75), 2);

    SlotProfileManager rt_mgr;
    CHECK(rt_mgr.init(runtime_path.string(), 4, &err));
    CHECK(rt_mgr.is_runtime_mode());
    CHECK(rt_mgr.slot_profile(0).name == "p1-custom");
    CHECK(rt_mgr.slot_profile(1).name == "auto-base");
    CHECK(rt_mgr.slot_profile(2).name == "p3-custom");
    CHECK(rt_mgr.slot_profile(3).name == "auto-base");

    // No mtime change -> zero slots disturbed.
    std::vector<std::string> errs;
    CHECK(rt_mgr.poll_reload(false, &errs).empty());

    // Modify ONLY player1.conf -> ONLY slot 0 reloads; slots 1, 2, 3 undisturbed!
    write_text_file(p1_path, make_conf("p1-v2", 30), 10);
    auto changed = rt_mgr.poll_reload(false, &errs);
    CHECK(changed == std::vector<int>{0});
    CHECK(rt_mgr.slot_profile(0).name == "p1-v2");
    CHECK(rt_mgr.slot_profile(2).name == "p3-custom");

    // Modify runtime.conf -> ONLY non-overridden slots {1, 3} reload; slots 0 and 2 undisturbed!
    write_text_file(runtime_path, make_conf("auto-game2", 90), 20);
    changed = rt_mgr.poll_reload(false, &errs);
    CHECK((changed == std::vector<int>{1, 3}));
    CHECK(rt_mgr.slot_profile(0).name == "p1-v2");
    CHECK(rt_mgr.slot_profile(1).name == "auto-game2");
    CHECK(rt_mgr.slot_profile(2).name == "p3-custom");
    CHECK(rt_mgr.slot_profile(3).name == "auto-game2");

    // Create player2.conf -> ONLY slot 1 reloads!
    write_text_file(p2_path, make_conf("p2-pinned", 50), 30);
    changed = rt_mgr.poll_reload(false, &errs);
    CHECK(changed == std::vector<int>{1});
    CHECK(rt_mgr.slot_profile(1).name == "p2-pinned");

    // Remove player1.conf -> ONLY slot 0 reverts to runtime.conf ("auto-game2")!
    std::filesystem::remove(p1_path);
    changed = rt_mgr.poll_reload(false, &errs);
    CHECK(changed == std::vector<int>{0});
    CHECK(!rt_mgr.slot_has_override(0));
    CHECK(rt_mgr.slot_profile(0).name == "auto-game2");

    // Corrupt player3.conf -> error reported, slot 2 keeps "p3-custom", zero slots disturbed.
    errs.clear();
    write_text_file(p3_path, "[buttons]\ninvalid_btn_xyz = a\n", 40);
    changed = rt_mgr.poll_reload(false, &errs);
    CHECK(changed.empty());
    CHECK(!errs.empty());
    CHECK(rt_mgr.slot_profile(2).name == "p3-custom");
}

struct MockDesktopReport {
    std::array<uint64_t, 4> keys{};
    uint8_t mouse_buttons = 0;
    int32_t wheel_ticks = 0;
};

struct MockMouseMotion {
    int32_t dx = 0;
    int32_t dy = 0;
};

struct MockMappingEngine {
    MockDesktopReport rep{};
    MockMouseMotion motion{};
    bool editor_req = false;
    bool uses_desktop = true;

    const MockDesktopReport& desktop_report() const { return rep; }
    MockMouseMotion take_mouse_motion() {
        const auto m = motion;
        motion = {};
        return m;
    }
    bool take_editor_requested() {
        const bool r = editor_req;
        editor_req = false;
        return r;
    }
    bool uses_desktop_output() const { return uses_desktop; }
};

void test_runtime_json_rumble_and_engine_adapters() {
    using namespace padrelay;

    // 1. Exact GUI play runtime.conf JSON contract
    RuntimePlayerStatus st{1, "Base controls", -1, false};
    CHECK(format_runtime_status_json(st) ==
          "{\"player\":1,\"set\":\"Base controls\",\"battery\":-1,\"open\":false}");

    RuntimePlayerStatus st2{3, "Aim \"Fine\"", 85, true};
    CHECK(format_runtime_status_json(st2) ==
          "{\"player\":3,\"set\":\"Aim \\\"Fine\\\"\",\"battery\":85,\"open\":true}");

    // 2. Stdin 'rumble 1 low high ms' parser
    const auto r1 = parse_runtime_rumble_command("rumble 1 16000 32000 120\r\n");
    CHECK(r1.has_value());
    CHECK(r1->player == 1);
    CHECK(r1->low_frequency == 16000);
    CHECK(r1->high_frequency == 32000);
    CHECK(r1->duration_ms == 120);

    const auto r4 = parse_runtime_rumble_command("  RUMBLE 4 90000 0 220 ");
    CHECK(r4.has_value());
    CHECK(r4->player == 4);
    CHECK(r4->low_frequency == 65535);
    CHECK(r4->high_frequency == 0);
    CHECK(r4->duration_ms == 220);

    CHECK(!parse_runtime_rumble_command("").has_value());
    CHECK(!parse_runtime_rumble_command("rumble 0 100 100 60").has_value());
    CHECK(!parse_runtime_rumble_command("rumble 5 100 100 60").has_value());
    CHECK(!parse_runtime_rumble_command("rumble 1 -10 100 60").has_value());
    CHECK(!parse_runtime_rumble_command("rumble 1 100 100").has_value());
    CHECK(!parse_runtime_rumble_command("rumble 1 100 100 60 extra").has_value());
    CHECK(!parse_runtime_rumble_command("reload").has_value());

    // 3. VibrationMixer: cues play even when game rumble is muted and restore ongoing game rumble
    VibrationMixer mixer;
    RumbleState cue = mixer.trigger_cue(20000, 40000, 120, 1000);
    CHECK(cue.changed);
    CHECK(cue.low_frequency == 20000);
    CHECK(cue.high_frequency == 40000);
    CHECK(cue.duration_ms == 120);
    CHECK(mixer.next_wakeup_ms() == uint64_t{1120});

    // Ongoing game rumble arrives during cue -> takes max of each motor
    RumbleState game_on{35000, 10000, 2000, true};
    RumbleState during = mixer.update_game(game_on, 1050);
    CHECK(during.changed);
    CHECK(during.low_frequency == 35000);
    CHECK(during.high_frequency == 40000);

    // Cue expires at 1120 -> restores ongoing game rumble (35000, 10000)
    RumbleState restored = mixer.tick(1120);
    CHECK(restored.changed);
    CHECK(restored.low_frequency == 35000);
    CHECK(restored.high_frequency == 10000);
    CHECK(!mixer.next_wakeup_ms().has_value());

    // 4. C++20 MappingEngine integration adapters (including wheel_ticks + mouse_buttons no double-count)
    MockMappingEngine mock;
    mock.rep.keys[1] = (1ULL << (65 - 64));  // VK 65 = 'A'
    mock.rep.mouse_buttons = kDesktopMouseLeft | kDesktopWheelUp;
    mock.rep.wheel_ticks = 1;
    mock.motion = {7, -3};
    mock.editor_req = true;

    CHECK(engine_uses_desktop_output(mock));
    const DesktopState extracted = extract_engine_desktop_state(mock);
    CHECK(extracted.test_vk(65));
    CHECK(extracted.dx == 7);
    CHECK(extracted.dy == -3);
    CHECK(extracted.wheel == 1);
    CHECK(extract_engine_editor_requested(mock));
    CHECK(!extract_engine_editor_requested(mock));  // drained

    DesktopStateMerger merger;
    DesktopUInputEncoder enc;
    std::vector<EvdevEvent> evs;
    merger.update_slot(0, extracted);
    CHECK(enc.encode(merger.take_merged(), evs));
    // Must emit exactly +1 wheel tick, never +2!
    CHECK(contains_event(evs, EV_REL, REL_WHEEL, 1));
    CHECK(!contains_event(evs, EV_REL, REL_WHEEL, 2));
}

void test_real_mapping_engine_end_to_end() {
    using namespace padrelay;

    // Cross-check every OutputKind::Key action in controls.cpp against desktop_vk_to_evdev
    for (const auto& act : all_output_actions()) {
        if (act.kind == OutputKind::Key) {
            const uint16_t vk = static_cast<uint16_t>(act.code);
            const uint16_t expected = windows_vk_to_linux_key(vk);
            CHECK(expected != 0);
            CHECK(desktop_vk_to_evdev(vk) == expected);
        }
    }

    const auto parsed = parse_profile_text(
        "[general]\n"
        "name = desktop-e2e\n"
        "[buttons]\n"
        "a = key-65\n"
        "b = mouse-left\n"
        "x = wheel-up,rapid,10\n"
        "ls-touch = key-32\n"
        "quick = open-editor\n"
        "[axis.right-pad]\n"
        "target = mouse\n"
        "deadzone = 0\n"
        "sensitivity = 100\n"
    );
    CHECK(parsed.ok);
    if (!parsed.ok) return;

    MappingEngine p1_engine(parsed.profile);
    MappingEngine p2_engine(parsed.profile);
    CHECK(engine_uses_desktop_output(p1_engine));
    CHECK(!engine_uses_desktop_output(MappingEngine(Profile::defaults())));

    DesktopStateMerger merger;
    DesktopUInputEncoder enc;
    std::vector<EvdevEvent> evs;

    // Frame 1: P1 presses A (key-65), touches LS (key-32), presses Quick (open-editor), touches right-pad center
    RawControllerFrame f1{};
    f1.buttons[static_cast<std::size_t>(ButtonSource::A)] = true;
    f1.buttons[static_cast<std::size_t>(ButtonSource::LSTouch)] = true;
    f1.buttons[static_cast<std::size_t>(ButtonSource::Quick)] = true;
    f1.right_pad = TouchpadInput{true, 0.5f, 0.5f};

    (void)p1_engine.update(f1, 1000);
    CHECK(extract_engine_editor_requested(p1_engine));
    CHECK(!extract_engine_editor_requested(p1_engine));  // rising edge only

    // P2 also presses A (key-65) and X (wheel-up rapid)
    RawControllerFrame f2{};
    f2.buttons[static_cast<std::size_t>(ButtonSource::A)] = true;
    f2.buttons[static_cast<std::size_t>(ButtonSource::X)] = true;
    (void)p2_engine.update(f2, 1000);

    merger.update_slot(0, extract_engine_desktop_state(p1_engine));
    merger.update_slot(1, extract_engine_desktop_state(p2_engine));
    CHECK(enc.encode(merger.take_merged(), evs));
    CHECK(contains_event(evs, EV_KEY, KEY_A, 1));
    CHECK(contains_event(evs, EV_KEY, KEY_SPACE, 1));
    CHECK(contains_event(evs, EV_REL, REL_WHEEL, 1));

    // Frame 2: P1 drags right-pad to the right and releases A, while P2 keeps holding A
    f1.buttons[static_cast<std::size_t>(ButtonSource::A)] = false;
    f1.right_pad = TouchpadInput{true, 0.75f, 0.5f};
    (void)p1_engine.update(f1, 1016);
    (void)p2_engine.update(f2, 1016);

    evs.clear();
    merger.update_slot(0, extract_engine_desktop_state(p1_engine));
    merger.update_slot(1, extract_engine_desktop_state(p2_engine));
    CHECK(enc.encode(merger.take_merged(), evs));
    CHECK(!contains_event(evs, EV_KEY, KEY_A, 0));  // still held by P2
    bool saw_positive_rel_x = false;
    for (const auto& e : evs) {
        if (e.type == EV_REL && e.code == REL_X && e.value > 0) {
            saw_positive_rel_x = true;
        }
    }
    CHECK(saw_positive_rel_x);
}

}  // namespace

int main() {
    test_desktop_identity_and_vk_mapping();
    test_modifier_ordering_and_alias_vks();
    test_merged_4player_states_and_release_on_reconnect();
    test_opted_in_lazy_open_and_output_failures();
    test_per_player_runtime_profiles_undisturbed();
    test_runtime_json_rumble_and_engine_adapters();
    test_real_mapping_engine_end_to_end();

    if (g_failures == 0) {
        std::cout << "PASS: all PadRelay Linux desktop output and runtime relay tests succeeded.\n";
        return 0;
    }
    std::cerr << "FAILED: " << g_failures << " assertion(s) failed.\n";
    return 1;
}
