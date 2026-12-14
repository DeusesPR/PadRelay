#include "uinput_xbox.hpp"

#include <algorithm>
#include <cerrno>
#include <cstring>
#include <fcntl.h>
#include <linux/input.h>
#include <linux/uinput.h>
#include <sys/ioctl.h>
#include <unistd.h>

namespace padrelay {

namespace {

struct ButtonMappingEntry {
    uint16_t bit;
    uint16_t evdev_code;
};

// Canonical Linux xpad (Microsoft X-Box 360 pad) button layout.
// Note: Linux xpad maps Xbox X -> BTN_X (0x133) and Xbox Y -> BTN_Y (0x134).
constexpr std::array<ButtonMappingEntry, 11> kXboxEvdevButtons = {{
    {kXboxBitA,     BTN_A},
    {kXboxBitB,     BTN_B},
    {kXboxBitX,     BTN_X},
    {kXboxBitY,     BTN_Y},
    {kXboxBitLB,    BTN_TL},
    {kXboxBitRB,    BTN_TR},
    {kXboxBitBack,  BTN_SELECT},
    {kXboxBitStart, BTN_START},
    {kXboxBitGuide, BTN_MODE},
    {kXboxBitLS,    BTN_THUMBL},
    {kXboxBitRS,    BTN_THUMBR},
}};

struct AxisSetupEntry {
    uint16_t code;
    int32_t min_val;
    int32_t max_val;
    int32_t fuzz;
    int32_t flat;
};

constexpr std::array<AxisSetupEntry, 8> kXboxEvdevAxes = {{
    {ABS_X,     -32768, 32767, 0, 0},
    {ABS_Y,     -32768, 32767, 0, 0},
    {ABS_Z,          0,   255, 0, 0},
    {ABS_RX,    -32768, 32767, 0, 0},
    {ABS_RY,    -32768, 32767, 0, 0},
    {ABS_RZ,         0,   255, 0, 0},
    {ABS_HAT0X,     -1,     1, 0, 0},
    {ABS_HAT0Y,     -1,     1, 0, 0},
}};

bool set_abs_axis(int fd, const AxisSetupEntry& ax) {
    if (ioctl(fd, UI_SET_ABSBIT, ax.code) < 0) {
        return false;
    }
    struct uinput_abs_setup abs_setup{};
    abs_setup.code = ax.code;
    abs_setup.absinfo.minimum = ax.min_val;
    abs_setup.absinfo.maximum = ax.max_val;
    abs_setup.absinfo.fuzz = ax.fuzz;
    abs_setup.absinfo.flat = ax.flat;
    abs_setup.absinfo.resolution = 0;
    return ioctl(fd, UI_ABS_SETUP, &abs_setup) >= 0;
}

std::string errno_message(const char* prefix) {
    return std::string(prefix) + ": " + std::strerror(errno);
}

}  // namespace

XboxUInputDeviceSpec xbox360_uinput_spec() {
    XboxUInputDeviceSpec spec;
    spec.bustype = BUS_USB;
    spec.vendor = 0x045e;   // Microsoft
    spec.product = 0x028e;  // Xbox 360 Controller
    spec.version = 0x0110;  // Standard Linux xpad revision
    spec.name = "Microsoft X-Box 360 pad";
    spec.ff_effects_max = 16;
    return spec;
}

uint16_t scale_rumble_magnitude(uint16_t magnitude, int scale_percent) {
    const int clamped = std::clamp(scale_percent, 0, 100);
    if (clamped == 0 || magnitude == 0) {
        return 0;
    }
    const uint32_t scaled = (static_cast<uint32_t>(magnitude) * static_cast<uint32_t>(clamped) + 50u) / 100u;
    return static_cast<uint16_t>(std::min<uint32_t>(scaled, 65535u));
}

void XboxUInputEncoder::reset() {
    last_ = XboxReport{};
    initialized_ = false;
}

bool XboxUInputEncoder::encode(const XboxReport& next, std::vector<EvdevEvent>& out, bool force_all) {
    const std::size_t start_size = out.size();
    const bool send_all = force_all || !initialized_;

    for (const auto& entry : kXboxEvdevButtons) {
        const bool cur = (next.buttons & entry.bit) != 0;
        const bool prev = (last_.buttons & entry.bit) != 0;
        if (send_all || cur != prev) {
            out.push_back(EvdevEvent{EV_KEY, entry.evdev_code, cur ? 1 : 0});
        }
    }

    auto emit_axis = [&](uint16_t code, int32_t cur, int32_t prev) {
        if (send_all || cur != prev) {
            out.push_back(EvdevEvent{EV_ABS, code, cur});
        }
    };

    emit_axis(ABS_X,     next.left_x,        last_.left_x);
    emit_axis(ABS_Y,     next.left_y,        last_.left_y);
    emit_axis(ABS_Z,     next.left_trigger,  last_.left_trigger);
    emit_axis(ABS_RX,    next.right_x,       last_.right_x);
    emit_axis(ABS_RY,    next.right_y,       last_.right_y);
    emit_axis(ABS_RZ,    next.right_trigger, last_.right_trigger);
    emit_axis(ABS_HAT0X, next.hat_x,         last_.hat_x);
    emit_axis(ABS_HAT0Y, next.hat_y,         last_.hat_y);

    if (out.size() > start_size) {
        out.push_back(EvdevEvent{EV_SYN, SYN_REPORT, 0});
        last_ = next;
        initialized_ = true;
        return true;
    }

    last_ = next;
    initialized_ = true;
    return false;
}

UInputXboxPad::~UInputXboxPad() {
    close();
}

bool UInputXboxPad::open(std::string* error_out) {
    close();

    const char* paths[] = {"/dev/uinput", "/dev/input/uinput"};
    int fd = -1;
    int last_err = 0;
    for (const char* path : paths) {
        fd = ::open(path, O_RDWR | O_NONBLOCK | O_CLOEXEC);
        if (fd >= 0) {
            break;
        }
        last_err = errno;
    }
    if (fd < 0) {
        errno = last_err;
        if (error_out) {
            *error_out = errno_message("could not open /dev/uinput (run 'sudo ./setup-udev.sh' once)");
        }
        return false;
    }

    auto fail = [&](const char* step) -> bool {
        if (error_out) {
            *error_out = errno_message(step);
        }
        ::close(fd);
        return false;
    };

    if (ioctl(fd, UI_SET_EVBIT, EV_KEY) < 0) return fail("UI_SET_EVBIT(EV_KEY)");
    if (ioctl(fd, UI_SET_EVBIT, EV_ABS) < 0) return fail("UI_SET_EVBIT(EV_ABS)");
    if (ioctl(fd, UI_SET_EVBIT, EV_SYN) < 0) return fail("UI_SET_EVBIT(EV_SYN)");
    if (ioctl(fd, UI_SET_EVBIT, EV_FF) < 0)  return fail("UI_SET_EVBIT(EV_FF)");
    if (ioctl(fd, UI_SET_FFBIT, FF_RUMBLE) < 0) return fail("UI_SET_FFBIT(FF_RUMBLE)");

    for (const auto& btn : kXboxEvdevButtons) {
        if (ioctl(fd, UI_SET_KEYBIT, btn.evdev_code) < 0) {
            return fail("UI_SET_KEYBIT");
        }
    }

    for (const auto& ax : kXboxEvdevAxes) {
        if (!set_abs_axis(fd, ax)) {
            return fail("UI_ABS_SETUP");
        }
    }

    const XboxUInputDeviceSpec spec = xbox360_uinput_spec();
    struct uinput_setup setup{};
    setup.id.bustype = spec.bustype;
    setup.id.vendor = spec.vendor;
    setup.id.product = spec.product;
    setup.id.version = spec.version;
    std::strncpy(setup.name, spec.name, UINPUT_MAX_NAME_SIZE - 1);
    setup.name[UINPUT_MAX_NAME_SIZE - 1] = '\0';
    setup.ff_effects_max = spec.ff_effects_max;

    if (ioctl(fd, UI_DEV_SETUP, &setup) < 0) return fail("UI_DEV_SETUP");
    if (ioctl(fd, UI_DEV_CREATE) < 0) return fail("UI_DEV_CREATE");

    fd_ = fd;
    char sysbuf[64] = {};
    if (ioctl(fd_, UI_GET_SYSNAME(sizeof(sysbuf)), sysbuf) >= 0) {
        sysname_ = sysbuf;
    } else {
        sysname_.clear();
    }

    encoder_.reset();
    effects_.fill(StoredEffect{});
    active_effect_id_ = -1;
    active_until_ms_ = 0;
    last_sent_low_ = 0;
    last_sent_high_ = 0;

    // Emit initial neutral state
    submit(XboxReport{}, nullptr);
    return true;
}

void UInputXboxPad::close() {
    if (fd_ >= 0) {
        // Return controls to neutral before destroying the device
        submit(XboxReport{}, nullptr);
        ioctl(fd_, UI_DEV_DESTROY);
        ::close(fd_);
        fd_ = -1;
    }
    sysname_.clear();
    encoder_.reset();
    effects_.fill(StoredEffect{});
    active_effect_id_ = -1;
    active_until_ms_ = 0;
    last_sent_low_ = 0;
    last_sent_high_ = 0;
}

bool UInputXboxPad::submit(const XboxReport& report, std::string* error_out) {
    if (fd_ < 0) {
        if (error_out) *error_out = "uinput device is not open";
        return false;
    }
    scratch_events_.clear();
    if (!encoder_.encode(report, scratch_events_, false)) {
        return true;
    }

    // At most one change per button/axis followed by SYN_REPORT.
    std::array<input_event, kXboxEvdevButtons.size() + kXboxEvdevAxes.size() + 1> batch;
    std::size_t count = 0;
    for (const auto& ev : scratch_events_) {
        struct input_event ie{};
        ie.type = ev.type;
        ie.code = ev.code;
        ie.value = ev.value;
        batch.at(count++) = ie;
    }

    const std::size_t total_bytes = count * sizeof(struct input_event);
    const char* ptr = reinterpret_cast<const char*>(batch.data());
    std::size_t written = 0;
    while (written < total_bytes) {
        const ssize_t rc = ::write(fd_, ptr + written, total_bytes - written);
        if (rc <= 0) {
            if (rc < 0 && errno == EINTR) continue;
            // The encoder advanced before the write. Resend a complete state next time.
            encoder_.reset();
            if (error_out) *error_out = rc ? errno_message("write(/dev/uinput)") : "uinput write returned zero";
            return false;
        }
        written += static_cast<std::size_t>(rc);
    }
    return true;
}

RumbleState UInputXboxPad::poll_rumble(uint64_t now_ms, int rumble_scale_percent) {
    RumbleState result{};
    if (fd_ < 0) {
        return result;
    }

    struct input_event ev{};
    for (;;) {
        const ssize_t rc = ::read(fd_, &ev, sizeof(ev));
        if (rc < 0) {
            if (errno == EAGAIN || errno == EWOULDBLOCK) {
                break;
            }
            if (errno == EINTR) {
                continue;
            }
            break;
        }
        if (rc != static_cast<ssize_t>(sizeof(ev))) {
            break;
        }

        if (ev.type == EV_UINPUT) {
            if (ev.code == UI_FF_UPLOAD) {
                struct uinput_ff_upload upload{};
                upload.request_id = static_cast<uint32_t>(ev.value);
                if (ioctl(fd_, UI_BEGIN_FF_UPLOAD, &upload) == 0) {
                    upload.retval = 0;
                    const int id = upload.effect.id;
                    if (id >= 0 && static_cast<std::size_t>(id) < kMaxEffects &&
                        upload.effect.type == FF_RUMBLE) {
                        effects_[static_cast<std::size_t>(id)] = StoredEffect{
                            true,
                            upload.effect.u.rumble.strong_magnitude,
                            upload.effect.u.rumble.weak_magnitude,
                            upload.effect.replay.length,
                        };
                    }
                    ioctl(fd_, UI_END_FF_UPLOAD, &upload);
                }
            } else if (ev.code == UI_FF_ERASE) {
                struct uinput_ff_erase erase{};
                erase.request_id = static_cast<uint32_t>(ev.value);
                if (ioctl(fd_, UI_BEGIN_FF_ERASE, &erase) == 0) {
                    erase.retval = 0;
                    const uint32_t id = erase.effect_id;
                    if (id < kMaxEffects) {
                        effects_[id] = StoredEffect{};
                        if (active_effect_id_ == static_cast<int>(id)) {
                            active_effect_id_ = -1;
                            active_until_ms_ = 0;
                        }
                    }
                    ioctl(fd_, UI_END_FF_ERASE, &erase);
                }
            }
        } else if (ev.type == EV_FF) {
            const int id = static_cast<int>(ev.code);
            if (id >= 0 && static_cast<std::size_t>(id) < kMaxEffects) {
                if (ev.value > 0 && effects_[static_cast<std::size_t>(id)].valid) {
                    active_effect_id_ = id;
                    const uint32_t len = effects_[static_cast<std::size_t>(id)].length_ms;
                    active_until_ms_ = (len > 0) ? (now_ms + len) : 0;
                } else if (ev.value == 0 && active_effect_id_ == id) {
                    active_effect_id_ = -1;
                    active_until_ms_ = 0;
                }
            }
        }
    }

    if (active_effect_id_ >= 0 && active_until_ms_ != 0 && now_ms >= active_until_ms_) {
        active_effect_id_ = -1;
        active_until_ms_ = 0;
    }

    uint16_t low = 0;
    uint16_t high = 0;
    uint32_t dur = 0;
    if (active_effect_id_ >= 0 && static_cast<std::size_t>(active_effect_id_) < kMaxEffects) {
        const auto& eff = effects_[static_cast<std::size_t>(active_effect_id_)];
        if (eff.valid) {
            low = scale_rumble_magnitude(eff.strong_mag, rumble_scale_percent);
            high = scale_rumble_magnitude(eff.weak_mag, rumble_scale_percent);
            dur = (eff.length_ms > 0) ? eff.length_ms : 2000;
        }
    }

    if (low != last_sent_low_ || high != last_sent_high_) {
        last_sent_low_ = low;
        last_sent_high_ = high;
        result.low_frequency = low;
        result.high_frequency = high;
        result.duration_ms = dur;
        result.changed = true;
    }

    return result;
}

}  // namespace padrelay
