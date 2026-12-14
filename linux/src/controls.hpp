#pragma once

#include <array>
#include <cstddef>
#include <cstdint>
#include <optional>
#include <string>
#include <string_view>

namespace padrelay {

enum class ButtonSource : uint8_t {
    A = 0,
    B,
    X,
    Y,
    LB,
    RB,
    LS,
    RS,
    Back,
    Start,
    Guide,
    Up,
    Down,
    Left,
    Right,
    R4,
    L4,
    R5,
    L5,
    Quick,
    RPadClick,
    LPadClick,
    // Synthetic inputs derived from analog triggers and trackpads
    LT,
    RT,
    LPadTouch,
    RPadTouch,
    LPadUp,
    LPadDown,
    LPadLeft,
    LPadRight,
    RPadUp,
    RPadDown,
    RPadLeft,
    RPadRight,
    Count
};

inline constexpr std::size_t kButtonSourceCount = static_cast<std::size_t>(ButtonSource::Count);

enum class XboxOutput : uint8_t {
    None = 0,
    A,
    B,
    X,
    Y,
    LB,
    RB,
    LS,
    RS,
    Back,
    Start,
    Guide,
    Up,
    Down,
    Left,
    Right,
    LT,
    RT,
    Count
};

inline constexpr std::size_t kXboxOutputCount = static_cast<std::size_t>(XboxOutput::Count);

enum class ButtonMode : uint8_t {
    Held = 0,
    Toggle,
    Rapid,
    Count
};

enum class AxisSource : uint8_t {
    LeftStick = 0,
    RightStick,
    LeftTrigger,
    RightTrigger,
    LeftPad,
    RightPad,
    Gyro,
    Count
};

inline constexpr std::size_t kAxisSourceCount = static_cast<std::size_t>(AxisSource::Count);

enum class AxisTarget : uint8_t {
    Off = 0,
    LeftStick,
    RightStick,
    LeftTrigger,
    RightTrigger,
    DPad,
    ClickDPad,
    Count
};

enum class ResponseCurve : uint8_t {
    Linear = 0,
    Precision,
    Aggressive,
    Count
};

struct ButtonSourceInfo {
    ButtonSource id;
    const char* name;
    const char* label;
    bool synthetic;
};

struct XboxOutputInfo {
    XboxOutput id;
    const char* name;
    const char* label;
};

struct AxisSourceInfo {
    AxisSource id;
    const char* name;
    const char* label;
};

// Bitmask helpers for Xbox 360 digital buttons (excluding analog triggers)
enum XboxButtonBit : uint16_t {
    kXboxBitA      = 1u << 0,
    kXboxBitB      = 1u << 1,
    kXboxBitX      = 1u << 2,
    kXboxBitY      = 1u << 3,
    kXboxBitLB     = 1u << 4,
    kXboxBitRB     = 1u << 5,
    kXboxBitBack   = 1u << 6,
    kXboxBitStart  = 1u << 7,
    kXboxBitGuide  = 1u << 8,
    kXboxBitLS     = 1u << 9,
    kXboxBitRS     = 1u << 10,
    kXboxBitUp     = 1u << 11,
    kXboxBitDown   = 1u << 12,
    kXboxBitLeft   = 1u << 13,
    kXboxBitRight  = 1u << 14,
};

const std::array<ButtonSourceInfo, kButtonSourceCount>& all_button_sources();
const std::array<XboxOutputInfo, kXboxOutputCount>& all_xbox_outputs();
const std::array<AxisSourceInfo, kAxisSourceCount>& all_axis_sources();

std::optional<ButtonSource> parse_button_source(std::string_view name);
const char* button_source_name(ButtonSource src);
const char* button_source_label(ButtonSource src);

std::optional<XboxOutput> parse_xbox_output(std::string_view name);
const char* xbox_output_name(XboxOutput out);
const char* xbox_output_label(XboxOutput out);
uint16_t xbox_output_button_bit(XboxOutput out);

std::optional<ButtonMode> parse_button_mode(std::string_view name);
const char* button_mode_name(ButtonMode mode);

std::optional<AxisSource> parse_axis_source(std::string_view name);
const char* axis_source_name(AxisSource src);
const char* axis_source_label(AxisSource src);

std::optional<AxisTarget> parse_axis_target(std::string_view name);
const char* axis_target_name(AxisTarget target);
bool axis_target_allowed(AxisSource src, AxisTarget target);

std::optional<ResponseCurve> parse_response_curve(std::string_view name);
const char* response_curve_name(ResponseCurve curve);

std::string to_lower_ascii(std::string_view s);

}  // namespace padrelay
