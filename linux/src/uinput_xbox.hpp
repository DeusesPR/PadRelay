#pragma once

#include "mapping.hpp"

#include <array>
#include <cstdint>
#include <string>
#include <vector>

namespace padrelay {

struct EvdevEvent {
    uint16_t type = 0;
    uint16_t code = 0;
    int32_t value = 0;

    bool operator==(const EvdevEvent& other) const = default;
};

struct XboxUInputDeviceSpec {
    uint16_t bustype = 0;
    uint16_t vendor = 0;
    uint16_t product = 0;
    uint16_t version = 0;
    const char* name = "";
    uint32_t ff_effects_max = 0;
};

XboxUInputDeviceSpec xbox360_uinput_spec();
uint16_t scale_rumble_magnitude(uint16_t magnitude, int scale_percent);

// Pure diff-based XboxReport -> Linux evdev event encoder (unit-testable without /dev/uinput)
class XboxUInputEncoder {
public:
    XboxUInputEncoder() = default;

    // Appends only changed EV_KEY / EV_ABS events followed by EV_SYN/SYN_REPORT when dirty.
    // Returns true if any events were emitted.
    bool encode(const XboxReport& next, std::vector<EvdevEvent>& out, bool force_all = false);

    void reset();
    const XboxReport& last() const { return last_; }

private:
    XboxReport last_{};
    bool initialized_ = false;
};

struct RumbleState {
    uint16_t low_frequency = 0;
    uint16_t high_frequency = 0;
    uint32_t duration_ms = 0;
    bool changed = false;
};

// Linux kernel /dev/uinput Xbox 360 compatible virtual controller
class UInputXboxPad {
public:
    UInputXboxPad() = default;
    ~UInputXboxPad();

    UInputXboxPad(const UInputXboxPad&) = delete;
    UInputXboxPad& operator=(const UInputXboxPad&) = delete;

    // Creates the virtual Xbox 360 controller. Requires rw access to /dev/uinput (no root with udev rule).
    bool open(std::string* error_out = nullptr);
    void close();
    bool is_open() const { return fd_ >= 0; }
    const std::string& sysname() const { return sysname_; }

    // Emits report differences to kernel uinput
    bool submit(const XboxReport& report, std::string* error_out = nullptr);

    // Non-blocking poll for kernel FF_RUMBLE upload/erase/play/stop requests
    RumbleState poll_rumble(uint64_t now_ms, int rumble_scale_percent = 100);

private:
    struct StoredEffect {
        bool valid = false;
        uint16_t strong_mag = 0;
        uint16_t weak_mag = 0;
        uint32_t length_ms = 0;
    };

    static constexpr std::size_t kMaxEffects = 16;

    int fd_ = -1;
    std::string sysname_;
    XboxUInputEncoder encoder_;
    std::vector<EvdevEvent> scratch_events_;
    std::array<StoredEffect, kMaxEffects> effects_{};
    int active_effect_id_ = -1;
    uint64_t active_until_ms_ = 0;
    uint16_t last_sent_low_ = 0;
    uint16_t last_sent_high_ = 0;
};

}  // namespace padrelay
