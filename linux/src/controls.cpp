#include "controls.hpp"

#include <cctype>

namespace padrelay {

namespace {

constexpr std::array<ButtonSourceInfo, kButtonSourceCount> kButtonSources = {{
    {ButtonSource::A,          "a",          "A",                   false},
    {ButtonSource::B,          "b",          "B",                   false},
    {ButtonSource::X,          "x",          "X",                   false},
    {ButtonSource::Y,          "y",          "Y",                   false},
    {ButtonSource::LB,         "lb",         "Left bumper",         false},
    {ButtonSource::RB,         "rb",         "Right bumper",        false},
    {ButtonSource::LS,         "ls",         "Left stick click",    false},
    {ButtonSource::RS,         "rs",         "Right stick click",   false},
    {ButtonSource::Back,       "back",       "View",                false},
    {ButtonSource::Start,      "start",      "Menu",                false},
    {ButtonSource::Guide,      "guide",      "Steam button",        false},
    {ButtonSource::Up,         "up",         "D-pad up",            false},
    {ButtonSource::Down,       "down",       "D-pad down",          false},
    {ButtonSource::Left,       "left",       "D-pad left",          false},
    {ButtonSource::Right,      "right",      "D-pad right",         false},
    {ButtonSource::R4,         "r4",         "R4 (upper right)",    false},
    {ButtonSource::L4,         "l4",         "L4 (upper left)",     false},
    {ButtonSource::R5,         "r5",         "R5 (lower right)",    false},
    {ButtonSource::L5,         "l5",         "L5 (lower left)",     false},
    {ButtonSource::Quick,      "quick",      "Quick access",        false},
    {ButtonSource::RPadClick,  "rpad-click", "Right pad click",     false},
    {ButtonSource::LPadClick,  "lpad-click", "Left pad click",      false},
    {ButtonSource::LT,         "lt",         "L2 full pull",        true},
    {ButtonSource::RT,         "rt",         "R2 full pull",        true},
    {ButtonSource::LPadTouch,  "lpad-touch", "Left pad touch",      true},
    {ButtonSource::RPadTouch,  "rpad-touch", "Right pad touch",     true},
    {ButtonSource::LPadUp,     "lpad-up",    "Left pad D-pad up",   true},
    {ButtonSource::LPadDown,   "lpad-down",  "Left pad D-pad down", true},
    {ButtonSource::LPadLeft,   "lpad-left",  "Left pad D-pad left", true},
    {ButtonSource::LPadRight,  "lpad-right", "Left pad D-pad right",true},
    {ButtonSource::RPadUp,     "rpad-up",    "Right pad D-pad up",  true},
    {ButtonSource::RPadDown,   "rpad-down",  "Right pad D-pad down",true},
    {ButtonSource::RPadLeft,   "rpad-left",  "Right pad D-pad left",true},
    {ButtonSource::RPadRight,  "rpad-right", "Right pad D-pad right",true},
}};

constexpr std::array<XboxOutputInfo, kXboxOutputCount> kXboxOutputs = {{
    {XboxOutput::None,  "none",  "Unassigned"},
    {XboxOutput::A,     "a",     "Xbox A"},
    {XboxOutput::B,     "b",     "Xbox B"},
    {XboxOutput::X,     "x",     "Xbox X"},
    {XboxOutput::Y,     "y",     "Xbox Y"},
    {XboxOutput::LB,    "lb",    "Xbox LB"},
    {XboxOutput::RB,    "rb",    "Xbox RB"},
    {XboxOutput::LS,    "ls",    "Xbox Left Stick Click"},
    {XboxOutput::RS,    "rs",    "Xbox Right Stick Click"},
    {XboxOutput::Back,  "back",  "Xbox Back"},
    {XboxOutput::Start, "start", "Xbox Start"},
    {XboxOutput::Guide, "guide", "Xbox Guide"},
    {XboxOutput::Up,    "up",    "Xbox D-pad Up"},
    {XboxOutput::Down,  "down",  "Xbox D-pad Down"},
    {XboxOutput::Left,  "left",  "Xbox D-pad Left"},
    {XboxOutput::Right, "right", "Xbox D-pad Right"},
    {XboxOutput::LT,    "lt",    "Xbox LT (full pull)"},
    {XboxOutput::RT,    "rt",    "Xbox RT (full pull)"},
}};

constexpr std::array<AxisSourceInfo, kAxisSourceCount> kAxisSources = {{
    {AxisSource::LeftStick,    "left-stick",    "Left stick"},
    {AxisSource::RightStick,   "right-stick",   "Right stick"},
    {AxisSource::LeftTrigger,  "left-trigger",  "Left trigger"},
    {AxisSource::RightTrigger, "right-trigger", "Right trigger"},
    {AxisSource::LeftPad,      "left-pad",      "Left trackpad"},
    {AxisSource::RightPad,     "right-pad",     "Right trackpad"},
    {AxisSource::Gyro,         "gyro",          "Gyro"},
}};

}  // namespace

std::string to_lower_ascii(std::string_view s) {
    std::string out;
    out.reserve(s.size());
    for (unsigned char c : s) {
        out.push_back(static_cast<char>(std::tolower(c)));
    }
    return out;
}

const std::array<ButtonSourceInfo, kButtonSourceCount>& all_button_sources() {
    return kButtonSources;
}

const std::array<XboxOutputInfo, kXboxOutputCount>& all_xbox_outputs() {
    return kXboxOutputs;
}

const std::array<AxisSourceInfo, kAxisSourceCount>& all_axis_sources() {
    return kAxisSources;
}

std::optional<ButtonSource> parse_button_source(std::string_view name) {
    const std::string lower = to_lower_ascii(name);
    for (const auto& info : kButtonSources) {
        if (lower == info.name) {
            return info.id;
        }
    }
    if (lower == "view") return ButtonSource::Back;
    if (lower == "menu") return ButtonSource::Start;
    if (lower == "steam") return ButtonSource::Guide;
    if (lower == "qam") return ButtonSource::Quick;
    return std::nullopt;
}

const char* button_source_name(ButtonSource src) {
    const auto idx = static_cast<std::size_t>(src);
    return idx < kButtonSources.size() ? kButtonSources[idx].name : "unknown";
}

const char* button_source_label(ButtonSource src) {
    const auto idx = static_cast<std::size_t>(src);
    return idx < kButtonSources.size() ? kButtonSources[idx].label : "Unknown";
}

std::optional<XboxOutput> parse_xbox_output(std::string_view name) {
    const std::string lower = to_lower_ascii(name);
    if (lower.empty() || lower == "off" || lower == "unassigned" || lower == "none") {
        return XboxOutput::None;
    }
    for (const auto& info : kXboxOutputs) {
        if (lower == info.name) {
            return info.id;
        }
    }
    if (lower == "view") return XboxOutput::Back;
    if (lower == "menu") return XboxOutput::Start;
    return std::nullopt;
}

const char* xbox_output_name(XboxOutput out) {
    const auto idx = static_cast<std::size_t>(out);
    return idx < kXboxOutputs.size() ? kXboxOutputs[idx].name : "none";
}

const char* xbox_output_label(XboxOutput out) {
    const auto idx = static_cast<std::size_t>(out);
    return idx < kXboxOutputs.size() ? kXboxOutputs[idx].label : "Unassigned";
}

uint16_t xbox_output_button_bit(XboxOutput out) {
    switch (out) {
        case XboxOutput::A:     return kXboxBitA;
        case XboxOutput::B:     return kXboxBitB;
        case XboxOutput::X:     return kXboxBitX;
        case XboxOutput::Y:     return kXboxBitY;
        case XboxOutput::LB:    return kXboxBitLB;
        case XboxOutput::RB:    return kXboxBitRB;
        case XboxOutput::Back:  return kXboxBitBack;
        case XboxOutput::Start: return kXboxBitStart;
        case XboxOutput::Guide: return kXboxBitGuide;
        case XboxOutput::LS:    return kXboxBitLS;
        case XboxOutput::RS:    return kXboxBitRS;
        case XboxOutput::Up:    return kXboxBitUp;
        case XboxOutput::Down:  return kXboxBitDown;
        case XboxOutput::Left:  return kXboxBitLeft;
        case XboxOutput::Right: return kXboxBitRight;
        default:                return 0;
    }
}

std::optional<ButtonMode> parse_button_mode(std::string_view name) {
    const std::string lower = to_lower_ascii(name);
    if (lower == "held" || lower == "hold" || lower == "normal") return ButtonMode::Held;
    if (lower == "toggle") return ButtonMode::Toggle;
    if (lower == "rapid" || lower == "rapid-held" || lower == "turbo") return ButtonMode::Rapid;
    return std::nullopt;
}

const char* button_mode_name(ButtonMode mode) {
    switch (mode) {
        case ButtonMode::Held:   return "held";
        case ButtonMode::Toggle: return "toggle";
        case ButtonMode::Rapid:  return "rapid";
        default:                 return "held";
    }
}

std::optional<AxisSource> parse_axis_source(std::string_view name) {
    const std::string lower = to_lower_ascii(name);
    for (const auto& info : kAxisSources) {
        if (lower == info.name) {
            return info.id;
        }
    }
    return std::nullopt;
}

const char* axis_source_name(AxisSource src) {
    const auto idx = static_cast<std::size_t>(src);
    return idx < kAxisSources.size() ? kAxisSources[idx].name : "unknown";
}

const char* axis_source_label(AxisSource src) {
    const auto idx = static_cast<std::size_t>(src);
    return idx < kAxisSources.size() ? kAxisSources[idx].label : "Unknown";
}

std::optional<AxisTarget> parse_axis_target(std::string_view name) {
    const std::string lower = to_lower_ascii(name);
    if (lower == "off" || lower == "none") return AxisTarget::Off;
    if (lower == "left-stick") return AxisTarget::LeftStick;
    if (lower == "right-stick") return AxisTarget::RightStick;
    if (lower == "left-trigger") return AxisTarget::LeftTrigger;
    if (lower == "right-trigger") return AxisTarget::RightTrigger;
    if (lower == "d-pad" || lower == "dpad") return AxisTarget::DPad;
    if (lower == "click-d-pad" || lower == "click-dpad") return AxisTarget::ClickDPad;
    return std::nullopt;
}

const char* axis_target_name(AxisTarget target) {
    switch (target) {
        case AxisTarget::Off:          return "off";
        case AxisTarget::LeftStick:    return "left-stick";
        case AxisTarget::RightStick:   return "right-stick";
        case AxisTarget::LeftTrigger:  return "left-trigger";
        case AxisTarget::RightTrigger: return "right-trigger";
        case AxisTarget::DPad:         return "d-pad";
        case AxisTarget::ClickDPad:    return "click-d-pad";
        default:                       return "off";
    }
}

bool axis_target_allowed(AxisSource src, AxisTarget target) {
    if (target == AxisTarget::Off) {
        return true;
    }
    switch (src) {
        case AxisSource::LeftStick:
        case AxisSource::RightStick:
            return target == AxisTarget::LeftStick ||
                   target == AxisTarget::RightStick ||
                   target == AxisTarget::DPad;
        case AxisSource::LeftTrigger:
        case AxisSource::RightTrigger:
            return target == AxisTarget::LeftTrigger ||
                   target == AxisTarget::RightTrigger;
        case AxisSource::LeftPad:
        case AxisSource::RightPad:
            return target == AxisTarget::LeftStick ||
                   target == AxisTarget::RightStick ||
                   target == AxisTarget::DPad ||
                   target == AxisTarget::ClickDPad;
        case AxisSource::Gyro:
            return target == AxisTarget::LeftStick ||
                   target == AxisTarget::RightStick;
        default:
            return false;
    }
}

std::optional<ResponseCurve> parse_response_curve(std::string_view name) {
    const std::string lower = to_lower_ascii(name);
    if (lower == "linear") return ResponseCurve::Linear;
    if (lower == "precision") return ResponseCurve::Precision;
    if (lower == "aggressive") return ResponseCurve::Aggressive;
    return std::nullopt;
}

const char* response_curve_name(ResponseCurve curve) {
    switch (curve) {
        case ResponseCurve::Linear:     return "linear";
        case ResponseCurve::Precision:  return "precision";
        case ResponseCurve::Aggressive: return "aggressive";
        default:                        return "linear";
    }
}

}  // namespace padrelay
