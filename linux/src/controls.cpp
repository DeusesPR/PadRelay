#include "controls.hpp"

#include <cctype>
#include <unordered_map>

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
    {ButtonSource::LTSoft,     "lt-soft",    "L2 soft pull",        true},
    {ButtonSource::RTSoft,     "rt-soft",    "R2 soft pull",        true},
    {ButtonSource::LSTouch,    "ls-touch",   "Left stick touch",    true},
    {ButtonSource::RSTouch,    "rs-touch",   "Right stick touch",   true},
    {ButtonSource::LGTouch,    "lg-touch",   "Left grip touch",     true},
    {ButtonSource::RGTouch,    "rg-touch",   "Right grip touch",    true},
    {ButtonSource::LSUp,       "ls-up",      "Left stick up",       true},
    {ButtonSource::LSDown,     "ls-down",    "Left stick down",     true},
    {ButtonSource::LSLeft,     "ls-left",    "Left stick left",     true},
    {ButtonSource::LSRight,    "ls-right",   "Left stick right",    true},
    {ButtonSource::RSUp,       "rs-up",      "Right stick up",      true},
    {ButtonSource::RSDown,     "rs-down",    "Right stick down",    true},
    {ButtonSource::RSLeft,     "rs-left",    "Right stick left",    true},
    {ButtonSource::RSRight,    "rs-right",   "Right stick right",   true},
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

struct StoredOutputAction {
    std::string id;
    std::string label;
    OutputKind kind = OutputKind::None;
    uint32_t code = 0;
    XboxOutput xbox = XboxOutput::None;
};

struct OutputCatalog {
    std::vector<StoredOutputAction> storage;
    std::vector<OutputActionInfo> views;
    std::unordered_map<std::string_view, std::size_t> by_id;
};

const OutputCatalog& output_catalog() {
    static const OutputCatalog cat = []() {
        OutputCatalog c;
        c.storage.reserve(140);

        auto add = [&](std::string id, std::string label, OutputKind kind, uint32_t code,
                       XboxOutput xbox = XboxOutput::None) {
            c.storage.push_back(StoredOutputAction{std::move(id), std::move(label), kind, code, xbox});
        };

        add("none", "Unassigned", OutputKind::None, 0, XboxOutput::None);
        add("a", "Xbox A", OutputKind::XboxButton, kXboxBitA, XboxOutput::A);
        add("b", "Xbox B", OutputKind::XboxButton, kXboxBitB, XboxOutput::B);
        add("x", "Xbox X", OutputKind::XboxButton, kXboxBitX, XboxOutput::X);
        add("y", "Xbox Y", OutputKind::XboxButton, kXboxBitY, XboxOutput::Y);
        add("lb", "Xbox LB", OutputKind::XboxButton, kXboxBitLB, XboxOutput::LB);
        add("rb", "Xbox RB", OutputKind::XboxButton, kXboxBitRB, XboxOutput::RB);
        add("ls", "Xbox Left Stick Click", OutputKind::XboxButton, kXboxBitLS, XboxOutput::LS);
        add("rs", "Xbox Right Stick Click", OutputKind::XboxButton, kXboxBitRS, XboxOutput::RS);
        add("back", "Xbox Back", OutputKind::XboxButton, kXboxBitBack, XboxOutput::Back);
        add("start", "Xbox Start", OutputKind::XboxButton, kXboxBitStart, XboxOutput::Start);
        add("guide", "Xbox Guide", OutputKind::XboxButton, kXboxBitGuide, XboxOutput::Guide);
        add("up", "Xbox D-pad Up", OutputKind::XboxButton, kXboxBitUp, XboxOutput::Up);
        add("down", "Xbox D-pad Down", OutputKind::XboxButton, kXboxBitDown, XboxOutput::Down);
        add("left", "Xbox D-pad Left", OutputKind::XboxButton, kXboxBitLeft, XboxOutput::Left);
        add("right", "Xbox D-pad Right", OutputKind::XboxButton, kXboxBitRight, XboxOutput::Right);
        add("lt", "Xbox LT (full pull)", OutputKind::XboxTrigger, 0, XboxOutput::LT);
        add("rt", "Xbox RT (full pull)", OutputKind::XboxTrigger, 1, XboxOutput::RT);

        add("mouse-left", "Mouse left button", OutputKind::MouseButton, 0);
        add("mouse-right", "Mouse right button", OutputKind::MouseButton, 1);
        add("mouse-middle", "Mouse middle button", OutputKind::MouseButton, 2);
        add("mouse-back", "Mouse back button", OutputKind::MouseButton, 3);
        add("wheel-up", "Mouse wheel up", OutputKind::MouseButton, 5);
        add("wheel-down", "Mouse wheel down", OutputKind::MouseButton, 6);
        add("mouse-forward", "Mouse forward button", OutputKind::MouseButton, 4);

        // Numpad keys (VK 96..111) matching standalone/controls.go order
        constexpr const char* kNumpadNames[16] = {
            "0", "1", "2", "3", "4", "5", "6", "7", "8", "9",
            "*", "+", "Separator", "-", ".", "/"
        };
        for (int i = 0; i < 16; ++i) {
            const uint32_t vk = static_cast<uint32_t>(96 + i);
            add("key-" + std::to_string(vk),
                std::string("Keyboard Numpad ") + kNumpadNames[i],
                OutputKind::Key, vk);
        }

        struct NamedVk {
            const char* name;
            uint32_t vk;
        };
        constexpr NamedVk kPrimaryKeys[] = {
            {"Space", 0x20}, {"Enter", 0x0d}, {"Escape", 0x1b}, {"Tab", 0x09}, {"Backspace", 0x08},
            {"Left Shift", 0xa0}, {"Right Shift", 0xa1}, {"Left Ctrl", 0xa2}, {"Right Ctrl", 0xa3},
            {"Left Alt", 0xa4}, {"Right Alt", 0xa5}, {"Up", 0x26}, {"Down", 0x28}, {"Left", 0x25},
            {"Right", 0x27}, {"Insert", 0x2d}, {"Delete", 0x2e}, {"Home", 0x24}, {"End", 0x23},
            {"Page Up", 0x21}, {"Page Down", 0x22},
        };
        for (const auto& k : kPrimaryKeys) {
            add("key-" + std::to_string(k.vk), std::string("Keyboard ") + k.name, OutputKind::Key, k.vk);
        }
        for (char ch = 'A'; ch <= 'Z'; ++ch) {
            const uint32_t vk = static_cast<uint32_t>(static_cast<unsigned char>(ch));
            add("key-" + std::to_string(vk), std::string("Keyboard ") + ch, OutputKind::Key, vk);
        }
        for (char ch = '0'; ch <= '9'; ++ch) {
            const uint32_t vk = static_cast<uint32_t>(static_cast<unsigned char>(ch));
            add("key-" + std::to_string(vk), std::string("Keyboard ") + ch, OutputKind::Key, vk);
        }
        for (int i = 1; i <= 24; ++i) {
            const uint32_t vk = static_cast<uint32_t>(0x6f + i);
            add("key-" + std::to_string(vk), "Keyboard F" + std::to_string(i), OutputKind::Key, vk);
        }
        constexpr NamedVk kExtraKeys[] = {
            {"Caps Lock", 20}, {"Pause", 19}, {"Num Lock", 144}, {"Scroll Lock", 145}, {"Menu", 93},
            {";", 186}, {"=", 187}, {",", 188}, {"-", 189}, {".", 190}, {"/", 191}, {"Grave", 192},
            {"[", 219}, {"\\", 220}, {"]", 221}, {"'", 222},
        };
        for (const auto& k : kExtraKeys) {
            add("key-" + std::to_string(k.vk), std::string("Keyboard ") + k.name, OutputKind::Key, k.vk);
        }

        add("open-editor", "Open PadRelay editor", OutputKind::Editor, 0);

        c.views.reserve(c.storage.size());
        c.by_id.reserve(c.storage.size());
        for (std::size_t i = 0; i < c.storage.size(); ++i) {
            const auto& s = c.storage[i];
            c.views.push_back(OutputActionInfo{s.id.c_str(), s.label.c_str(), s.kind, s.code, s.xbox});
            c.by_id.emplace(s.id, i);
        }
        return c;
    }();
    return cat;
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

const std::vector<OutputActionInfo>& all_output_actions() {
    return output_catalog().views;
}

const std::array<AxisSourceInfo, kAxisSourceCount>& all_axis_sources() {
    return kAxisSources;
}

std::optional<ButtonSource> parse_button_source(std::string_view name) {
    const std::string lower = to_lower_ascii(trim_ascii(name));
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

bool can_activate_set(ButtonSource src) {
    const auto idx = static_cast<std::size_t>(src);
    if (idx >= kButtonSources.size()) {
        return false;
    }
    if (!kButtonSources[idx].synthetic) {
        return true;
    }
    switch (src) {
        case ButtonSource::LT:
        case ButtonSource::RT:
        case ButtonSource::LTSoft:
        case ButtonSource::RTSoft:
        case ButtonSource::LPadTouch:
        case ButtonSource::RPadTouch:
        case ButtonSource::LSTouch:
        case ButtonSource::RSTouch:
        case ButtonSource::LGTouch:
        case ButtonSource::RGTouch:
            return true;
        default:
            return false;
    }
}

std::optional<XboxOutput> parse_xbox_output(std::string_view name) {
    const std::string lower = to_lower_ascii(trim_ascii(name));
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

std::optional<OutputActionInfo> parse_output_action(std::string_view id) {
    std::string lower = to_lower_ascii(trim_ascii(id));
    if (lower.empty() || lower == "off" || lower == "unassigned" || lower == "none") {
        lower = "none";
    } else if (lower == "view") {
        lower = "back";
    } else if (lower == "menu") {
        lower = "start";
    }
    const auto& cat = output_catalog();
    if (const auto it = cat.by_id.find(lower); it != cat.by_id.end()) {
        return cat.views[it->second];
    }
    return std::nullopt;
}

const char* output_action_label(std::string_view id) {
    if (const auto info = parse_output_action(id)) {
        return info->label;
    }
    return "Unassigned";
}

uint16_t windows_vk_to_linux_key(uint16_t vk) {
    // Portable Linux evdev KEY_* integer values (from <linux/input-event-codes.h>)
    switch (vk) {
        case 0x08: return 14;   // KEY_BACKSPACE
        case 0x09: return 15;   // KEY_TAB
        case 0x0d: return 28;   // KEY_ENTER
        case 19:   return 119;  // KEY_PAUSE
        case 20:   return 58;   // KEY_CAPSLOCK
        case 0x1b: return 1;    // KEY_ESC
        case 0x20: return 57;   // KEY_SPACE
        case 0x21: return 104;  // KEY_PAGEUP
        case 0x22: return 109;  // KEY_PAGEDOWN
        case 0x23: return 107;  // KEY_END
        case 0x24: return 102;  // KEY_HOME
        case 0x25: return 105;  // KEY_LEFT
        case 0x26: return 103;  // KEY_UP
        case 0x27: return 106;  // KEY_RIGHT
        case 0x28: return 108;  // KEY_DOWN
        case 0x2d: return 110;  // KEY_INSERT
        case 0x2e: return 111;  // KEY_DELETE
        case '0':  return 11;   // KEY_0
        case '1':  return 2;    // KEY_1
        case '2':  return 3;    // KEY_2
        case '3':  return 4;    // KEY_3
        case '4':  return 5;    // KEY_4
        case '5':  return 6;    // KEY_5
        case '6':  return 7;    // KEY_6
        case '7':  return 8;    // KEY_7
        case '8':  return 9;    // KEY_8
        case '9':  return 10;   // KEY_9
        case 'A':  return 30;   // KEY_A
        case 'B':  return 48;   // KEY_B
        case 'C':  return 46;   // KEY_C
        case 'D':  return 32;   // KEY_D
        case 'E':  return 18;   // KEY_E
        case 'F':  return 33;   // KEY_F
        case 'G':  return 34;   // KEY_G
        case 'H':  return 35;   // KEY_H
        case 'I':  return 23;   // KEY_I
        case 'J':  return 36;   // KEY_J
        case 'K':  return 37;   // KEY_K
        case 'L':  return 38;   // KEY_L
        case 'M':  return 50;   // KEY_M
        case 'N':  return 49;   // KEY_N
        case 'O':  return 24;   // KEY_O
        case 'P':  return 25;   // KEY_P
        case 'Q':  return 16;   // KEY_Q
        case 'R':  return 19;   // KEY_R
        case 'S':  return 31;   // KEY_S
        case 'T':  return 20;   // KEY_T
        case 'U':  return 22;   // KEY_U
        case 'V':  return 47;   // KEY_V
        case 'W':  return 17;   // KEY_W
        case 'X':  return 45;   // KEY_X
        case 'Y':  return 21;   // KEY_Y
        case 'Z':  return 44;   // KEY_Z
        case 93:   return 127;  // KEY_COMPOSE (Menu)
        case 96:   return 82;   // KEY_KP0
        case 97:   return 79;   // KEY_KP1
        case 98:   return 80;   // KEY_KP2
        case 99:   return 81;   // KEY_KP3
        case 100:  return 75;   // KEY_KP4
        case 101:  return 76;   // KEY_KP5
        case 102:  return 77;   // KEY_KP6
        case 103:  return 71;   // KEY_KP7
        case 104:  return 72;   // KEY_KP8
        case 105:  return 73;   // KEY_KP9
        case 106:  return 55;   // KEY_KPASTERISK
        case 107:  return 78;   // KEY_KPPLUS
        case 108:  return 121;  // KEY_KPCOMMA (Separator)
        case 109:  return 74;   // KEY_KPMINUS
        case 110:  return 83;   // KEY_KPDOT
        case 111:  return 98;   // KEY_KPSLASH
        case 112:  return 59;   // KEY_F1
        case 113:  return 60;   // KEY_F2
        case 114:  return 61;   // KEY_F3
        case 115:  return 62;   // KEY_F4
        case 116:  return 63;   // KEY_F5
        case 117:  return 64;   // KEY_F6
        case 118:  return 65;   // KEY_F7
        case 119:  return 66;   // KEY_F8
        case 120:  return 67;   // KEY_F9
        case 121:  return 68;   // KEY_F10
        case 122:  return 87;   // KEY_F11
        case 123:  return 88;   // KEY_F12
        case 124:  return 183;  // KEY_F13
        case 125:  return 184;  // KEY_F14
        case 126:  return 185;  // KEY_F15
        case 127:  return 186;  // KEY_F16
        case 128:  return 187;  // KEY_F17
        case 129:  return 188;  // KEY_F18
        case 130:  return 189;  // KEY_F19
        case 131:  return 190;  // KEY_F20
        case 132:  return 191;  // KEY_F21
        case 133:  return 192;  // KEY_F22
        case 134:  return 193;  // KEY_F23
        case 135:  return 194;  // KEY_F24
        case 144:  return 69;   // KEY_NUMLOCK
        case 145:  return 70;   // KEY_SCROLLLOCK
        case 0xa0: return 42;   // KEY_LEFTSHIFT
        case 0xa1: return 54;   // KEY_RIGHTSHIFT
        case 0xa2: return 29;   // KEY_LEFTCTRL
        case 0xa3: return 97;   // KEY_RIGHTCTRL
        case 0xa4: return 56;   // KEY_LEFTALT
        case 0xa5: return 100;  // KEY_RIGHTALT
        case 186:  return 39;   // KEY_SEMICOLON
        case 187:  return 13;   // KEY_EQUAL
        case 188:  return 51;   // KEY_COMMA
        case 189:  return 12;   // KEY_MINUS
        case 190:  return 52;   // KEY_DOT
        case 191:  return 53;   // KEY_SLASH
        case 192:  return 41;   // KEY_GRAVE
        case 219:  return 26;   // KEY_LEFTBRACE
        case 220:  return 43;   // KEY_BACKSLASH
        case 221:  return 27;   // KEY_RIGHTBRACE
        case 222:  return 40;   // KEY_APOSTROPHE
        default:   return 0;
    }
}

std::optional<ButtonMode> parse_button_mode(std::string_view name) {
    const std::string lower = to_lower_ascii(trim_ascii(name));
    if (lower == "held" || lower == "hold" || lower == "normal") return ButtonMode::Held;
    if (lower == "toggle") return ButtonMode::Toggle;
    if (lower == "rapid" || lower == "rapid-held" || lower == "turbo") return ButtonMode::Rapid;
    if (lower == "rapid-toggle") return ButtonMode::RapidToggle;
    if (lower == "tap") return ButtonMode::Tap;
    if (lower == "long" || lower == "long-press") return ButtonMode::Long;
    if (lower == "double" || lower == "double-press") return ButtonMode::Double;
    if (lower == "press" || lower == "start") return ButtonMode::Press;
    if (lower == "release") return ButtonMode::Release;
    if (lower == "press-release" || lower == "edges") return ButtonMode::PressRelease;
    return std::nullopt;
}

const char* button_mode_name(ButtonMode mode) {
    switch (mode) {
        case ButtonMode::Held:         return "held";
        case ButtonMode::Toggle:       return "toggle";
        case ButtonMode::Rapid:        return "rapid";
        case ButtonMode::RapidToggle:  return "rapid-toggle";
        case ButtonMode::Tap:          return "tap";
        case ButtonMode::Long:         return "long";
        case ButtonMode::Double:       return "double";
        case ButtonMode::Press:        return "press";
        case ButtonMode::Release:      return "release";
        case ButtonMode::PressRelease: return "press-release";
        default:                       return "held";
    }
}

bool button_mode_is_rapid(ButtonMode mode) {
    return mode == ButtonMode::Rapid || mode == ButtonMode::RapidToggle;
}

bool button_mode_uses_delay(ButtonMode mode) {
    return mode == ButtonMode::Tap || mode == ButtonMode::Long || mode == ButtonMode::Double;
}

std::optional<AxisSource> parse_axis_source(std::string_view name) {
    const std::string lower = to_lower_ascii(trim_ascii(name));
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
    const std::string lower = to_lower_ascii(trim_ascii(name));
    if (lower == "off" || lower == "none") return AxisTarget::Off;
    if (lower == "left-stick") return AxisTarget::LeftStick;
    if (lower == "right-stick") return AxisTarget::RightStick;
    if (lower == "left-trigger") return AxisTarget::LeftTrigger;
    if (lower == "right-trigger") return AxisTarget::RightTrigger;
    if (lower == "d-pad" || lower == "dpad") return AxisTarget::DPad;
    if (lower == "click-d-pad" || lower == "click-dpad") return AxisTarget::ClickDPad;
    if (lower == "mouse") return AxisTarget::Mouse;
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
        case AxisTarget::Mouse:        return "mouse";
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
                   target == AxisTarget::DPad ||
                   target == AxisTarget::Mouse;
        case AxisSource::LeftTrigger:
        case AxisSource::RightTrigger:
            return target == AxisTarget::LeftTrigger ||
                   target == AxisTarget::RightTrigger;
        case AxisSource::LeftPad:
        case AxisSource::RightPad:
            return target == AxisTarget::LeftStick ||
                   target == AxisTarget::RightStick ||
                   target == AxisTarget::DPad ||
                   target == AxisTarget::ClickDPad ||
                   target == AxisTarget::Mouse;
        case AxisSource::Gyro:
            return target == AxisTarget::LeftStick ||
                   target == AxisTarget::RightStick ||
                   target == AxisTarget::Mouse;
        default:
            return false;
    }
}

std::optional<ResponseCurve> parse_response_curve(std::string_view name) {
    const std::string lower = to_lower_ascii(trim_ascii(name));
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
