#include "uinput_desktop.hpp"

#include <algorithm>
#include <cctype>
#include <cerrno>
#include <cstring>
#include <fcntl.h>
#include <limits>
#include <linux/input.h>
#include <linux/uinput.h>
#include <sstream>
#include <sys/ioctl.h>
#include <unistd.h>

namespace padrelay {

namespace {

int32_t clamp_add_i32(int32_t a, int32_t b) {
    const int64_t sum = static_cast<int64_t>(a) + static_cast<int64_t>(b);
    if (sum > static_cast<int64_t>(std::numeric_limits<int32_t>::max())) {
        return std::numeric_limits<int32_t>::max();
    }
    if (sum < static_cast<int64_t>(std::numeric_limits<int32_t>::min())) {
        return std::numeric_limits<int32_t>::min();
    }
    return static_cast<int32_t>(sum);
}

std::string errno_text(const char* prefix) {
    return std::string(prefix) + ": " + std::strerror(errno);
}

std::string_view trim_ascii(std::string_view sv) {
    while (!sv.empty() && std::isspace(static_cast<unsigned char>(sv.front()))) {
        sv.remove_prefix(1);
    }
    while (!sv.empty() && std::isspace(static_cast<unsigned char>(sv.back()))) {
        sv.remove_suffix(1);
    }
    return sv;
}

std::optional<long long> parse_nonneg_int(std::string_view sv) {
    sv = trim_ascii(sv);
    if (sv.empty()) {
        return std::nullopt;
    }
    std::size_t idx = 0;
    if (sv[0] == '+') {
        idx = 1;
        if (idx == sv.size()) {
            return std::nullopt;
        }
    }
    long long val = 0;
    for (; idx < sv.size(); ++idx) {
        const unsigned char c = static_cast<unsigned char>(sv[idx]);
        if (!std::isdigit(c)) {
            return std::nullopt;
        }
        val = val * 10 + (c - '0');
        if (val > 100000000LL) {
            return std::nullopt;
        }
    }
    return val;
}

constexpr std::array<uint16_t, 5> kMouseEvdevButtons = {{
    BTN_LEFT,
    BTN_RIGHT,
    BTN_MIDDLE,
    BTN_SIDE,
    BTN_EXTRA,
}};

constexpr std::array<uint16_t, 26> kLetterEvdevKeys = {{
    KEY_A, KEY_B, KEY_C, KEY_D, KEY_E, KEY_F, KEY_G, KEY_H, KEY_I,
    KEY_J, KEY_K, KEY_L, KEY_M, KEY_N, KEY_O, KEY_P, KEY_Q, KEY_R,
    KEY_S, KEY_T, KEY_U, KEY_V, KEY_W, KEY_X, KEY_Y, KEY_Z,
}};

constexpr std::array<uint16_t, 10> kDigitEvdevKeys = {{
    KEY_0, KEY_1, KEY_2, KEY_3, KEY_4, KEY_5, KEY_6, KEY_7, KEY_8, KEY_9,
}};

constexpr std::array<uint16_t, 10> kNumpadDigitEvdevKeys = {{
    KEY_KP0, KEY_KP1, KEY_KP2, KEY_KP3, KEY_KP4,
    KEY_KP5, KEY_KP6, KEY_KP7, KEY_KP8, KEY_KP9,
}};

constexpr std::array<uint16_t, 24> kFunctionEvdevKeys = {{
    KEY_F1,  KEY_F2,  KEY_F3,  KEY_F4,  KEY_F5,  KEY_F6,
    KEY_F7,  KEY_F8,  KEY_F9,  KEY_F10, KEY_F11, KEY_F12,
    KEY_F13, KEY_F14, KEY_F15, KEY_F16, KEY_F17, KEY_F18,
    KEY_F19, KEY_F20, KEY_F21, KEY_F22, KEY_F23, KEY_F24,
}};

void set_evdev_bit(std::array<uint64_t, 12>& bitmap, uint16_t code) {
    const std::size_t word = static_cast<std::size_t>(code) / 64u;
    if (word < bitmap.size()) {
        bitmap[word] |= (1ULL << (static_cast<unsigned>(code) % 64u));
    }
}

bool is_fatal_write_errno(int err) {
    return err == EIO || err == ENODEV || err == EBADF || err == EPIPE || err == ENXIO;
}

}  // namespace

DesktopUInputDeviceSpec desktop_uinput_spec() {
    DesktopUInputDeviceSpec spec;
    spec.bustype = BUS_USB;
    spec.vendor = 0x1209;
    spec.product = 0x5052;
    spec.version = 0x0100;
    spec.name = "PadRelay Desktop";
    return spec;
}

uint16_t desktop_vk_to_evdev(uint16_t vk) {
    if (vk >= 'A' && vk <= 'Z') {
        return kLetterEvdevKeys[static_cast<std::size_t>(vk - 'A')];
    }
    if (vk >= '0' && vk <= '9') {
        return kDigitEvdevKeys[static_cast<std::size_t>(vk - '0')];
    }
    if (vk >= 96 && vk <= 105) {
        return kNumpadDigitEvdevKeys[static_cast<std::size_t>(vk - 96)];
    }
    if (vk >= 0x70 && vk <= 0x87) {
        return kFunctionEvdevKeys[static_cast<std::size_t>(vk - 0x70)];
    }

    switch (vk) {
        case 0x08: return KEY_BACKSPACE;
        case 0x09: return KEY_TAB;
        case 0x0D: return KEY_ENTER;
        case 0x10: return KEY_LEFTSHIFT;
        case 0x11: return KEY_LEFTCTRL;
        case 0x12: return KEY_LEFTALT;
        case 0x13: return KEY_PAUSE;
        case 0x14: return KEY_CAPSLOCK;
        case 0x1B: return KEY_ESC;
        case 0x20: return KEY_SPACE;
        case 0x21: return KEY_PAGEUP;
        case 0x22: return KEY_PAGEDOWN;
        case 0x23: return KEY_END;
        case 0x24: return KEY_HOME;
        case 0x25: return KEY_LEFT;
        case 0x26: return KEY_UP;
        case 0x27: return KEY_RIGHT;
        case 0x28: return KEY_DOWN;
        case 0x2C: return KEY_SYSRQ;
        case 0x2D: return KEY_INSERT;
        case 0x2E: return KEY_DELETE;

        case 0x5B: return KEY_LEFTMETA;
        case 0x5C: return KEY_RIGHTMETA;
        case 0x5D: return KEY_COMPOSE;

        case 106:  return KEY_KPASTERISK;
        case 107:  return KEY_KPPLUS;
        case 108:  return KEY_KPCOMMA;
        case 109:  return KEY_KPMINUS;
        case 110:  return KEY_KPDOT;
        case 111:  return KEY_KPSLASH;

        case 144:  return KEY_NUMLOCK;
        case 145:  return KEY_SCROLLLOCK;

        case 0xA0: return KEY_LEFTSHIFT;
        case 0xA1: return KEY_RIGHTSHIFT;
        case 0xA2: return KEY_LEFTCTRL;
        case 0xA3: return KEY_RIGHTCTRL;
        case 0xA4: return KEY_LEFTALT;
        case 0xA5: return KEY_RIGHTALT;

        case 0xAD: return KEY_MUTE;
        case 0xAE: return KEY_VOLUMEDOWN;
        case 0xAF: return KEY_VOLUMEUP;
        case 0xB0: return KEY_NEXTSONG;
        case 0xB1: return KEY_PREVIOUSSONG;
        case 0xB2: return KEY_STOPCD;
        case 0xB3: return KEY_PLAYPAUSE;

        case 186:  return KEY_SEMICOLON;
        case 187:  return KEY_EQUAL;
        case 188:  return KEY_COMMA;
        case 189:  return KEY_MINUS;
        case 190:  return KEY_DOT;
        case 191:  return KEY_SLASH;
        case 192:  return KEY_GRAVE;
        case 219:  return KEY_LEFTBRACE;
        case 220:  return KEY_BACKSLASH;
        case 221:  return KEY_RIGHTBRACE;
        case 222:  return KEY_APOSTROPHE;
        case 226:  return KEY_102ND;
        default:   return 0;
    }
}

bool is_modifier_evdev_key(uint16_t evdev_code) {
    switch (evdev_code) {
        case KEY_LEFTSHIFT:
        case KEY_RIGHTSHIFT:
        case KEY_LEFTCTRL:
        case KEY_RIGHTCTRL:
        case KEY_LEFTALT:
        case KEY_RIGHTALT:
        case KEY_LEFTMETA:
        case KEY_RIGHTMETA:
            return true;
        default:
            return false;
    }
}

uint16_t mouse_button_bit_to_evdev(int bit_index) {
    if (bit_index < 0 || static_cast<std::size_t>(bit_index) >= kMouseEvdevButtons.size()) {
        return 0;
    }
    return kMouseEvdevButtons[static_cast<std::size_t>(bit_index)];
}

const std::vector<uint16_t>& all_desktop_evdev_keys() {
    static const std::vector<uint16_t> kKeys = [] {
        std::vector<uint16_t> codes;
        codes.reserve(128);
        for (uint16_t vk = 1; vk <= 255; ++vk) {
            const uint16_t code = desktop_vk_to_evdev(vk);
            if (code != 0) {
                codes.push_back(code);
            }
        }
        for (uint16_t btn : kMouseEvdevButtons) {
            codes.push_back(btn);
        }
        std::sort(codes.begin(), codes.end());
        codes.erase(std::unique(codes.begin(), codes.end()), codes.end());
        return codes;
    }();
    return kKeys;
}

std::optional<uint8_t> parse_desktop_key_action(std::string_view action_id) {
    const std::string lower = to_lower_ascii(trim_ascii(action_id));
    if (lower.rfind("key-", 0) != 0 || lower.size() <= 4) {
        return std::nullopt;
    }
    const std::string_view num_sv(lower.data() + 4, lower.size() - 4);
    if (num_sv.front() == '+') {
        return std::nullopt;
    }
    const auto parsed = parse_nonneg_int(num_sv);
    if (!parsed || *parsed < 1 || *parsed > 255) {
        return std::nullopt;
    }
    const uint8_t vk = static_cast<uint8_t>(*parsed);
    if (desktop_vk_to_evdev(vk) == 0) {
        return std::nullopt;
    }
    return vk;
}

std::optional<uint8_t> parse_desktop_mouse_action(std::string_view action_id) {
    const std::string lower = to_lower_ascii(trim_ascii(action_id));
    if (lower == "mouse-left")    return kDesktopMouseLeft;
    if (lower == "mouse-right")   return kDesktopMouseRight;
    if (lower == "mouse-middle")  return kDesktopMouseMiddle;
    if (lower == "mouse-back")    return kDesktopMouseBack;
    if (lower == "mouse-forward") return kDesktopMouseForward;
    if (lower == "wheel-up")      return kDesktopWheelUp;
    if (lower == "wheel-down")    return kDesktopWheelDown;
    return std::nullopt;
}

bool is_desktop_action_id(std::string_view action_id) {
    return parse_desktop_key_action(action_id).has_value() ||
           parse_desktop_mouse_action(action_id).has_value();
}

bool apply_desktop_action(DesktopState& state, std::string_view action_id, bool active) {
    if (const auto vk = parse_desktop_key_action(action_id)) {
        state.set_vk(*vk, active);
        return true;
    }
    if (const auto mb = parse_desktop_mouse_action(action_id)) {
        state.set_mouse(*mb, active);
        return true;
    }
    return false;
}

void DesktopStateMerger::update_slot(int slot_idx, const DesktopState& next) {
    if (slot_idx < 0 || slot_idx >= kDesktopMaxPlayers) {
        return;
    }
    DesktopState& cur = slots_[static_cast<std::size_t>(slot_idx)];

    pending_dx_ = clamp_add_i32(pending_dx_, next.dx);
    pending_dy_ = clamp_add_i32(pending_dy_, next.dy);

    int32_t step_wheel = next.wheel;
    if (step_wheel == 0) {
        const bool rising_up =
            ((next.mouse_buttons & kDesktopWheelUp) != 0) &&
            ((cur.mouse_buttons & kDesktopWheelUp) == 0);
        const bool rising_down =
            ((next.mouse_buttons & kDesktopWheelDown) != 0) &&
            ((cur.mouse_buttons & kDesktopWheelDown) == 0);
        if (rising_up) ++step_wheel;
        if (rising_down) --step_wheel;
    }
    pending_wheel_ = clamp_add_i32(pending_wheel_, step_wheel);

    cur.keys = next.keys;
    cur.mouse_buttons = next.mouse_buttons;
    cur.dx = 0;
    cur.dy = 0;
    cur.wheel = 0;
}

void DesktopStateMerger::clear_slot(int slot_idx) {
    if (slot_idx < 0 || slot_idx >= kDesktopMaxPlayers) {
        return;
    }
    slots_[static_cast<std::size_t>(slot_idx)] = DesktopState{};
}

void DesktopStateMerger::clear_all() {
    slots_.fill(DesktopState{});
    pending_dx_ = 0;
    pending_dy_ = 0;
    pending_wheel_ = 0;
}

const DesktopState& DesktopStateMerger::slot_state(int slot_idx) const {
    static const DesktopState kEmpty{};
    if (slot_idx < 0 || slot_idx >= kDesktopMaxPlayers) {
        return kEmpty;
    }
    return slots_[static_cast<std::size_t>(slot_idx)];
}

bool DesktopStateMerger::any_held() const {
    for (const auto& s : slots_) {
        if (s.any_held()) {
            return true;
        }
    }
    return false;
}

DesktopState DesktopStateMerger::peek_merged() const {
    DesktopState out{};
    for (const auto& s : slots_) {
        for (std::size_t w = 0; w < out.keys.size(); ++w) {
            out.keys[w] |= s.keys[w];
        }
        out.mouse_buttons = static_cast<uint8_t>(
            out.mouse_buttons | (s.mouse_buttons & kDesktopHeldMouseMask));
    }
    out.dx = pending_dx_;
    out.dy = pending_dy_;
    out.wheel = pending_wheel_;
    return out;
}

DesktopState DesktopStateMerger::take_merged() {
    DesktopState out = peek_merged();
    pending_dx_ = 0;
    pending_dy_ = 0;
    pending_wheel_ = 0;
    return out;
}

void DesktopUInputEncoder::reset() {
    last_ = Snapshot{};
}

bool DesktopUInputEncoder::has_active_outputs() const {
    for (uint64_t w : last_.evdev_keys) {
        if (w != 0) return true;
    }
    return (last_.mouse_buttons & kDesktopHeldMouseMask) != 0;
}

bool DesktopUInputEncoder::encode(const DesktopState& next, std::vector<EvdevEvent>& out) {
    const std::size_t start_size = out.size();

    std::array<uint64_t, 12> next_evdev{};
    for (std::size_t w = 0; w < next.keys.size(); ++w) {
        uint64_t word = next.keys[w];
        while (word != 0) {
            const unsigned bit = static_cast<unsigned>(__builtin_ctzll(word));
            const uint16_t vk = static_cast<uint16_t>(w * 64u + bit);
            const uint16_t evdev_code = desktop_vk_to_evdev(vk);
            if (evdev_code != 0) {
                set_evdev_bit(next_evdev, evdev_code);
            }
            word &= (word - 1ULL);
        }
    }

    auto emit_key_diffs = [&](bool want_down, bool want_modifiers) {
        for (std::size_t w = 0; w < next_evdev.size(); ++w) {
            uint64_t diff = want_down
                                ? (next_evdev[w] & ~last_.evdev_keys[w])
                                : (last_.evdev_keys[w] & ~next_evdev[w]);
            while (diff != 0) {
                const unsigned bit = static_cast<unsigned>(__builtin_ctzll(diff));
                const uint16_t code = static_cast<uint16_t>(w * 64u + bit);
                if (is_modifier_evdev_key(code) == want_modifiers) {
                    out.push_back(EvdevEvent{EV_KEY, code, want_down ? 1 : 0});
                }
                diff &= (diff - 1ULL);
            }
        }
    };

    auto emit_mouse_button_diffs = [&](bool want_down) {
        const uint8_t cur_held = static_cast<uint8_t>(next.mouse_buttons & kDesktopHeldMouseMask);
        const uint8_t prev_held = static_cast<uint8_t>(last_.mouse_buttons & kDesktopHeldMouseMask);
        uint8_t diff = want_down
                           ? static_cast<uint8_t>(cur_held & ~prev_held)
                           : static_cast<uint8_t>(prev_held & ~cur_held);
        for (int b = 0; b < 5; ++b) {
            if ((diff & (1u << b)) != 0) {
                const uint16_t code = mouse_button_bit_to_evdev(b);
                if (code != 0) {
                    out.push_back(EvdevEvent{EV_KEY, code, want_down ? 1 : 0});
                }
            }
        }
    };

    // 1. Release old outputs first: non-modifier keys -> modifier keys -> mouse buttons
    emit_key_diffs(false, false);
    emit_key_diffs(false, true);
    emit_mouse_button_diffs(false);

    // 2. Press new outputs second: modifier keys -> non-modifier keys -> mouse buttons
    emit_key_diffs(true, true);
    emit_key_diffs(true, false);
    emit_mouse_button_diffs(true);

    // 3. Relative mouse movement and scroll wheel
    if (next.dx != 0) {
        out.push_back(EvdevEvent{EV_REL, REL_X, next.dx});
    }
    if (next.dy != 0) {
        out.push_back(EvdevEvent{EV_REL, REL_Y, next.dy});
    }

    int32_t wheel_ticks = next.wheel;
    if (wheel_ticks == 0) {
        if ((next.mouse_buttons & kDesktopWheelUp) != 0 &&
            (last_.mouse_buttons & kDesktopWheelUp) == 0) {
            ++wheel_ticks;
        }
        if ((next.mouse_buttons & kDesktopWheelDown) != 0 &&
            (last_.mouse_buttons & kDesktopWheelDown) == 0) {
            --wheel_ticks;
        }
    }
    if (wheel_ticks != 0) {
        out.push_back(EvdevEvent{EV_REL, REL_WHEEL, wheel_ticks});
    }

    last_.evdev_keys = next_evdev;
    last_.mouse_buttons = next.mouse_buttons;

    if (out.size() > start_size) {
        out.push_back(EvdevEvent{EV_SYN, SYN_REPORT, 0});
        return true;
    }
    return false;
}

UInputDesktop::~UInputDesktop() {
    close();
}

void UInputDesktop::set_device_paths_for_testing(std::vector<std::string> paths) {
    custom_paths_ = std::move(paths);
}

void UInputDesktop::attach_fd_for_testing(int fd, bool owns_fd) {
    close();
    fd_ = fd;
    is_test_fd_ = true;
    owns_fd_ = owns_fd;
    sysname_ = (fd >= 0) ? "test-uinput-desktop" : "";
    encoder_.reset();
    next_open_retry_ms_ = 0;
}

void UInputDesktop::close_fd_raw(bool send_release) {
    if (fd_ >= 0) {
        if (send_release && encoder_.has_active_outputs()) {
            (void)release_all(nullptr);
        }
        if (!is_test_fd_) {
            (void)ioctl(fd_, UI_DEV_DESTROY);
        }
        if (owns_fd_) {
            ::close(fd_);
        }
        fd_ = -1;
    }
    is_test_fd_ = false;
    owns_fd_ = true;
    sysname_.clear();
    encoder_.reset();
}

void UInputDesktop::close() {
    close_fd_raw(true);
    next_open_retry_ms_ = 0;
}

bool UInputDesktop::open(std::string* error_out) {
    close_fd_raw(true);

    std::vector<std::string> paths = custom_paths_;
    if (paths.empty()) {
        paths = {"/dev/uinput", "/dev/input/uinput"};
    }

    int fd = -1;
    int last_err = ENOENT;
    for (const auto& path : paths) {
        fd = ::open(path.c_str(), O_WRONLY | O_NONBLOCK | O_CLOEXEC);
        if (fd < 0) {
            fd = ::open(path.c_str(), O_RDWR | O_NONBLOCK | O_CLOEXEC);
        }
        if (fd >= 0) {
            break;
        }
        last_err = errno;
    }

    if (fd < 0) {
        errno = last_err;
        const std::string msg = errno_text("could not open /dev/uinput for desktop output");
        if (error_out) *error_out = msg;
        return false;
    }

    auto fail = [&](const char* step) -> bool {
        const std::string msg = errno_text(step);
        if (error_out) *error_out = msg;
        ::close(fd);
        return false;
    };

    if (ioctl(fd, UI_SET_EVBIT, EV_KEY) < 0) return fail("UI_SET_EVBIT(EV_KEY)");
    if (ioctl(fd, UI_SET_EVBIT, EV_REL) < 0) return fail("UI_SET_EVBIT(EV_REL)");
    if (ioctl(fd, UI_SET_EVBIT, EV_SYN) < 0) return fail("UI_SET_EVBIT(EV_SYN)");

    for (uint16_t key_code : all_desktop_evdev_keys()) {
        if (ioctl(fd, UI_SET_KEYBIT, key_code) < 0) {
            return fail("UI_SET_KEYBIT");
        }
    }

    if (ioctl(fd, UI_SET_RELBIT, REL_X) < 0) return fail("UI_SET_RELBIT(REL_X)");
    if (ioctl(fd, UI_SET_RELBIT, REL_Y) < 0) return fail("UI_SET_RELBIT(REL_Y)");
    if (ioctl(fd, UI_SET_RELBIT, REL_WHEEL) < 0) return fail("UI_SET_RELBIT(REL_WHEEL)");

    const DesktopUInputDeviceSpec spec = desktop_uinput_spec();
    struct uinput_setup setup{};
    setup.id.bustype = spec.bustype;
    setup.id.vendor = spec.vendor;
    setup.id.product = spec.product;
    setup.id.version = spec.version;
    std::strncpy(setup.name, spec.name, UINPUT_MAX_NAME_SIZE - 1);
    setup.name[UINPUT_MAX_NAME_SIZE - 1] = '\0';

    if (ioctl(fd, UI_DEV_SETUP, &setup) < 0) return fail("UI_DEV_SETUP");
    if (ioctl(fd, UI_DEV_CREATE) < 0) return fail("UI_DEV_CREATE");

    fd_ = fd;
    is_test_fd_ = false;
    owns_fd_ = true;

    char sysbuf[64] = {};
    if (ioctl(fd_, UI_GET_SYSNAME(sizeof(sysbuf)), sysbuf) >= 0) {
        sysname_ = sysbuf;
    } else {
        sysname_.clear();
    }

    encoder_.reset();
    next_open_retry_ms_ = 0;
    return true;
}

void UInputDesktop::record_failure(std::string msg) {
    degraded_ = true;
    ++failure_count_;
    last_error_ = std::move(msg);
}

void UInputDesktop::record_success() {
    if (degraded_) {
        degraded_ = false;
        recovered_pending_ = true;
        recovered_suppressed_ = suppressed_logs_;
        suppressed_logs_ = 0;
        next_log_ms_ = 0;
    }
}

bool UInputDesktop::should_log_failure(uint64_t now_ms) {
    if (!degraded_) {
        return false;
    }
    if (next_log_ms_ == 0 || (now_ms > 0 && now_ms >= next_log_ms_)) {
        next_log_ms_ = (now_ms > 0) ? (now_ms + kLogCooldownMs) : 1;
        return true;
    }
    ++suppressed_logs_;
    return false;
}

bool UInputDesktop::take_recovery_notice(uint64_t* suppressed_out) {
    if (!recovered_pending_) {
        return false;
    }
    recovered_pending_ = false;
    if (suppressed_out) {
        *suppressed_out = recovered_suppressed_;
    }
    recovered_suppressed_ = 0;
    return true;
}

bool UInputDesktop::release_all(std::string* error_out) {
    if (fd_ < 0) {
        encoder_.reset();
        return true;
    }
    if (!encoder_.has_active_outputs()) {
        return true;
    }
    return submit(DesktopState{}, 0, false, error_out);
}

bool UInputDesktop::submit(const DesktopState& state, uint64_t now_ms, bool opted_in, std::string* error_out) {
    if (fd_ < 0) {
        if (!opted_in && state.empty()) {
            return true;
        }
        if (now_ms > 0 && next_open_retry_ms_ > now_ms) {
            if (error_out) *error_out = last_error_;
            return false;
        }
        std::string open_err;
        if (!open(&open_err)) {
            next_open_retry_ms_ = (now_ms > 0) ? (now_ms + kRetryCooldownMs) : 0;
            record_failure(open_err);
            if (error_out) *error_out = last_error_;
            return false;
        }
    }

    const auto prev_snap = encoder_.snapshot();
    scratch_events_.clear();
    if (!encoder_.encode(state, scratch_events_)) {
        record_success();
        return true;
    }

    std::vector<struct input_event> batch;
    batch.reserve(scratch_events_.size());
    for (const auto& ev : scratch_events_) {
        struct input_event ie{};
        ie.type = ev.type;
        ie.code = ev.code;
        ie.value = ev.value;
        batch.push_back(ie);
    }

    const std::size_t total_bytes = batch.size() * sizeof(struct input_event);
    const char* ptr = reinterpret_cast<const char*>(batch.data());
    std::size_t written = 0;
    while (written < total_bytes) {
        const ssize_t rc = ::write(fd_, ptr + written, total_bytes - written);
        if (rc < 0) {
            if (errno == EINTR) {
                continue;
            }
            const int err = errno;
            const std::string msg = errno_text("write(/dev/uinput desktop)");
            if (written == 0 && (err == EAGAIN || err == EWOULDBLOCK)) {
                // Roll back encoder snapshot so missed presses/releases are retried next frame.
                encoder_.restore(prev_snap);
            } else if (is_fatal_write_errno(err) || written > 0) {
                close_fd_raw(false);
                next_open_retry_ms_ = (now_ms > 0) ? (now_ms + kRetryCooldownMs) : 0;
            } else {
                encoder_.restore(prev_snap);
            }
            record_failure(msg);
            if (error_out) *error_out = last_error_;
            return false;
        }
        if (rc == 0) {
            encoder_.restore(prev_snap);
            record_failure("desktop uinput write returned zero");
            if (error_out) *error_out = last_error_;
            return false;
        }
        written += static_cast<std::size_t>(rc);
    }

    record_success();
    return true;
}

bool is_runtime_profile_path(const std::string& profile_path) {
    if (profile_path.empty()) {
        return false;
    }
    return std::filesystem::path(profile_path).filename() == kRuntimeProfileFilename;
}

std::string sibling_player_profile_path(const std::string& runtime_profile_path, int slot_idx) {
    const int player = std::clamp(slot_idx + 1, 1, kDesktopMaxPlayers);
    const std::filesystem::path p(runtime_profile_path);
    const std::string fname = "player" + std::to_string(player) + ".conf";
    if (p.has_parent_path()) {
        return (p.parent_path() / fname).string();
    }
    return fname;
}

SlotProfileManager::FileStamp SlotProfileManager::stat_file(const std::string& path) {
    FileStamp st{};
    if (path.empty()) {
        return st;
    }
    std::error_code ec;
    if (!std::filesystem::exists(path, ec) || ec) {
        return st;
    }
    st.exists = true;
    const auto t = std::filesystem::last_write_time(path, ec);
    if (!ec) {
        st.mtime = t;
    }
    return st;
}

bool SlotProfileManager::init(const std::string& profile_path, int max_players, std::string* error_out) {
    base_path_ = profile_path;
    max_players_ = std::clamp(max_players, 1, kDesktopMaxPlayers);
    runtime_mode_ = is_runtime_profile_path(base_path_);

    const auto loaded = load_profile_file(base_path_);
    if (!loaded.ok) {
        if (error_out) *error_out = loaded.error;
        return false;
    }
    base_profile_ = loaded.profile;
    base_stamp_ = stat_file(base_path_);

    has_override_.fill(false);
    player_stamps_.fill(FileStamp{});
    for (int i = 0; i < kDesktopMaxPlayers; ++i) {
        slot_profiles_[static_cast<std::size_t>(i)] = base_profile_;
        player_paths_[static_cast<std::size_t>(i)] =
            runtime_mode_ ? sibling_player_profile_path(base_path_, i) : std::string{};
    }

    if (runtime_mode_) {
        for (int i = 0; i < max_players_; ++i) {
            const auto idx = static_cast<std::size_t>(i);
            player_stamps_[idx] = stat_file(player_paths_[idx]);
            if (player_stamps_[idx].exists) {
                const auto pl = load_profile_file(player_paths_[idx]);
                if (pl.ok) {
                    has_override_[idx] = true;
                    slot_profiles_[idx] = pl.profile;
                }
            }
        }
    }
    return true;
}

std::vector<int> SlotProfileManager::poll_reload(bool force_reload, std::vector<std::string>* errors_out) {
    std::vector<int> changed_slots;

    const FileStamp cur_base = stat_file(base_path_);
    const bool base_stamp_changed =
        (cur_base.exists != base_stamp_.exists) ||
        (cur_base.exists && cur_base.mtime != base_stamp_.mtime);

    bool base_updated = false;
    if (force_reload || base_stamp_changed) {
        base_stamp_ = cur_base;
        const auto loaded = load_profile_file(base_path_);
        if (!loaded.ok) {
            if (errors_out) {
                errors_out->push_back("keeping previous profile (" + base_path_ + "); reload failed: " + loaded.error);
            }
        } else {
            const bool content_diff = (loaded.profile != base_profile_);
            base_profile_ = loaded.profile;
            base_updated = base_stamp_changed || content_diff || (!runtime_mode_ && force_reload);
        }
    }

    if (!runtime_mode_) {
        if (base_updated) {
            for (int i = 0; i < max_players_; ++i) {
                slot_profiles_[static_cast<std::size_t>(i)] = base_profile_;
                changed_slots.push_back(i);
            }
        }
        return changed_slots;
    }

    for (int i = 0; i < max_players_; ++i) {
        const auto idx = static_cast<std::size_t>(i);
        const FileStamp cur_p = stat_file(player_paths_[idx]);
        const bool p_stamp_changed =
            (cur_p.exists != player_stamps_[idx].exists) ||
            (cur_p.exists && cur_p.mtime != player_stamps_[idx].mtime);

        bool slot_reloaded = false;
        if (p_stamp_changed) {
            player_stamps_[idx] = cur_p;
            if (cur_p.exists) {
                const auto pl = load_profile_file(player_paths_[idx]);
                if (pl.ok) {
                    has_override_[idx] = true;
                    slot_profiles_[idx] = pl.profile;
                    slot_reloaded = true;
                } else if (errors_out) {
                    errors_out->push_back("keeping previous player " + std::to_string(i + 1) +
                                          " profile (" + player_paths_[idx] + "); reload failed: " + pl.error);
                }
            } else {
                // Optional playerN.conf removed -> fall back to base runtime.conf for this slot only.
                has_override_[idx] = false;
                slot_profiles_[idx] = base_profile_;
                slot_reloaded = true;
            }
        } else if (force_reload && cur_p.exists) {
            const auto pl = load_profile_file(player_paths_[idx]);
            if (pl.ok) {
                if (!has_override_[idx] || pl.profile != slot_profiles_[idx]) {
                    has_override_[idx] = true;
                    slot_profiles_[idx] = pl.profile;
                    slot_reloaded = true;
                }
            } else if (errors_out) {
                errors_out->push_back("keeping previous player " + std::to_string(i + 1) +
                                      " profile (" + player_paths_[idx] + "); reload failed: " + pl.error);
            }
        }

        if (!slot_reloaded && !has_override_[idx] && base_updated) {
            slot_profiles_[idx] = base_profile_;
            slot_reloaded = true;
        }

        if (slot_reloaded) {
            changed_slots.push_back(i);
        }
    }

    return changed_slots;
}

const Profile& SlotProfileManager::slot_profile(int slot_idx) const {
    if (slot_idx < 0 || slot_idx >= kDesktopMaxPlayers) {
        return base_profile_;
    }
    return slot_profiles_[static_cast<std::size_t>(slot_idx)];
}

bool SlotProfileManager::slot_has_override(int slot_idx) const {
    if (slot_idx < 0 || slot_idx >= kDesktopMaxPlayers) {
        return false;
    }
    return has_override_[static_cast<std::size_t>(slot_idx)];
}

std::string format_runtime_status_json(const RuntimePlayerStatus& status) {
    const std::string_view set_label =
        status.set.empty() ? std::string_view(kRuntimeBaseSetLabel) : std::string_view(status.set);
    std::ostringstream os;
    os << "{\"player\":" << status.player
       << ",\"set\":\"" << escape_json_string(set_label)
       << "\",\"battery\":" << status.battery
       << ",\"open\":" << (status.open ? "true" : "false") << '}';
    return os.str();
}

std::optional<RuntimeRumbleCommand> parse_runtime_rumble_command(std::string_view line) {
    const std::string_view trimmed = trim_ascii(line);
    if (trimmed.empty()) {
        return std::nullopt;
    }

    std::istringstream iss{std::string(trimmed)};
    std::string verb, s_player, s_low, s_high, s_ms, extra;
    if (!(iss >> verb >> s_player >> s_low >> s_high >> s_ms)) {
        return std::nullopt;
    }
    if (iss >> extra) {
        return std::nullopt;
    }
    if (to_lower_ascii(verb) != "rumble") {
        return std::nullopt;
    }

    const auto player = parse_nonneg_int(s_player);
    const auto low = parse_nonneg_int(s_low);
    const auto high = parse_nonneg_int(s_high);
    const auto ms = parse_nonneg_int(s_ms);
    if (!player || !low || !high || !ms) {
        return std::nullopt;
    }
    if (*player < 1 || *player > kDesktopMaxPlayers) {
        return std::nullopt;
    }

    RuntimeRumbleCommand cmd;
    cmd.player = static_cast<int>(*player);
    cmd.low_frequency = static_cast<uint16_t>(std::min<long long>(*low, 65535LL));
    cmd.high_frequency = static_cast<uint16_t>(std::min<long long>(*high, 65535LL));
    cmd.duration_ms = static_cast<uint32_t>(std::min<long long>(*ms, 60000LL));
    return cmd;
}

void VibrationMixer::reset() {
    game_low_ = 0;
    game_high_ = 0;
    game_dur_ms_ = 0;
    cue_low_ = 0;
    cue_high_ = 0;
    cue_until_ms_ = 0;
    sent_low_ = 0;
    sent_high_ = 0;
}

RumbleState VibrationMixer::update_game(const RumbleState& game_delta, uint64_t now_ms) {
    if (game_delta.changed) {
        game_low_ = game_delta.low_frequency;
        game_high_ = game_delta.high_frequency;
        game_dur_ms_ = game_delta.duration_ms;
    }
    return apply(now_ms, false);
}

RumbleState VibrationMixer::trigger_cue(uint16_t low, uint16_t high, uint32_t duration_ms, uint64_t now_ms) {
    if (duration_ms == 0 || (low == 0 && high == 0)) {
        cue_low_ = 0;
        cue_high_ = 0;
        cue_until_ms_ = 0;
        return apply(now_ms, true);
    }
    cue_low_ = low;
    cue_high_ = high;
    cue_until_ms_ = now_ms + duration_ms;
    return apply(now_ms, true);
}

RumbleState VibrationMixer::tick(uint64_t now_ms) {
    return apply(now_ms, false);
}

std::optional<uint64_t> VibrationMixer::next_wakeup_ms() const {
    if (cue_until_ms_ == 0) {
        return std::nullopt;
    }
    return cue_until_ms_;
}

RumbleState VibrationMixer::apply(uint64_t now_ms, bool force) {
    if (cue_until_ms_ != 0 && now_ms >= cue_until_ms_) {
        cue_low_ = 0;
        cue_high_ = 0;
        cue_until_ms_ = 0;
    }

    uint16_t mix_low = game_low_;
    uint16_t mix_high = game_high_;
    uint32_t mix_dur = (game_low_ != 0 || game_high_ != 0) ? (game_dur_ms_ > 0 ? game_dur_ms_ : 2000u) : 0u;

    if (cue_until_ms_ > now_ms) {
        mix_low = std::max(mix_low, cue_low_);
        mix_high = std::max(mix_high, cue_high_);
        const uint64_t rem = cue_until_ms_ - now_ms;
        mix_dur = static_cast<uint32_t>(std::min<uint64_t>(rem, 60000ULL));
    }

    RumbleState out{};
    if (force || mix_low != sent_low_ || mix_high != sent_high_) {
        sent_low_ = mix_low;
        sent_high_ = mix_high;
        out.low_frequency = mix_low;
        out.high_frequency = mix_high;
        out.duration_ms = mix_dur;
        out.changed = true;
    }
    return out;
}

}  // namespace padrelay
