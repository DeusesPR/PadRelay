#include "profile.hpp"

#include <algorithm>
#include <cctype>
#include <cstdlib>
#include <filesystem>
#include <fstream>
#include <sstream>

namespace padrelay {

namespace {

constexpr std::size_t kMaxProfileBytes = 512 * 1024;
constexpr std::size_t kMaxActionSets = 8;

std::string_view trim_sv(std::string_view sv) {
    while (!sv.empty() && std::isspace(static_cast<unsigned char>(sv.front()))) {
        sv.remove_prefix(1);
    }
    while (!sv.empty() && std::isspace(static_cast<unsigned char>(sv.back()))) {
        sv.remove_suffix(1);
    }
    return sv;
}

std::optional<int> parse_int_strict(std::string_view sv) {
    sv = trim_sv(sv);
    if (sv.empty()) {
        return std::nullopt;
    }
    std::size_t idx = 0;
    bool neg = false;
    if (sv[0] == '-' || sv[0] == '+') {
        neg = (sv[0] == '-');
        idx = 1;
        if (idx == sv.size()) {
            return std::nullopt;
        }
    }
    long long val = 0;
    for (; idx < sv.size(); ++idx) {
        if (!std::isdigit(static_cast<unsigned char>(sv[idx]))) {
            return std::nullopt;
        }
        val = val * 10 + (sv[idx] - '0');
        if (val > 1000000) {
            return std::nullopt;
        }
    }
    return static_cast<int>(neg ? -val : val);
}

std::optional<bool> parse_bool_strict(std::string_view sv) {
    const std::string lower = to_lower_ascii(trim_sv(sv));
    if (lower == "true" || lower == "1" || lower == "on" || lower == "yes") {
        return true;
    }
    if (lower == "false" || lower == "0" || lower == "off" || lower == "no") {
        return false;
    }
    return std::nullopt;
}

void sanitize_binding(ButtonBinding& b) {
    const std::string prim = b.output_id();
    const std::string sec = b.also;
    b.set_output(prim);
    b.set_also(sec);
    b.rate_hz = std::clamp(b.rate_hz, kMinRapidRate, kMaxRapidRate);

    if (!b.is_assigned()) {
        b.mode = ButtonMode::Held;
        b.delay_ms = 0;
        return;
    }
    if (b.output_id() == "open-editor") {
        b.mode = ButtonMode::Held;
        b.also.clear();
        b.delay_ms = 0;
        return;
    }
    if (static_cast<std::size_t>(b.mode) >= static_cast<std::size_t>(ButtonMode::Count)) {
        b.mode = ButtonMode::Held;
    }
    if (button_mode_uses_delay(b.mode)) {
        if (b.delay_ms != 0) {
            b.delay_ms = std::clamp(b.delay_ms, kMinDelayMs, kMaxDelayMs);
        }
    } else {
        b.delay_ms = 0;
    }
}

AxisConfig default_axis_for(AxisSource src) {
    AxisConfig cfg;
    cfg.deadzone = 10;
    cfg.sensitivity = 100;
    cfg.curve = ResponseCurve::Linear;
    cfg.threshold = 60;
    cfg.soft_threshold = 0;
    switch (src) {
        case AxisSource::LeftStick:
            cfg.target = AxisTarget::LeftStick;
            break;
        case AxisSource::RightStick:
            cfg.target = AxisTarget::RightStick;
            break;
        case AxisSource::LeftTrigger:
            cfg.target = AxisTarget::LeftTrigger;
            cfg.deadzone = 5;
            cfg.threshold = 65;
            break;
        case AxisSource::RightTrigger:
            cfg.target = AxisTarget::RightTrigger;
            cfg.deadzone = 5;
            cfg.threshold = 65;
            break;
        case AxisSource::LeftPad:
            cfg.target = AxisTarget::Off;
            cfg.deadzone = 20;
            cfg.threshold = 35;
            break;
        case AxisSource::RightPad:
            cfg.target = AxisTarget::Off;
            cfg.deadzone = 20;
            cfg.threshold = 35;
            break;
        case AxisSource::Gyro:
            cfg.target = AxisTarget::Off;
            cfg.deadzone = 0;
            cfg.sensitivity = 100;
            cfg.activation = "lt";
            break;
        default:
            cfg.target = AxisTarget::Off;
            break;
    }
    return cfg;
}

void sanitize_axis(AxisSource src, AxisConfig& cfg) {
    if (!axis_target_allowed(src, cfg.target)) {
        cfg.target = AxisTarget::Off;
    }
    cfg.deadzone = std::clamp(cfg.deadzone, 0, 95);
    cfg.sensitivity = std::clamp(cfg.sensitivity, 1, 300);
    cfg.threshold = std::clamp(cfg.threshold, 1, 100);
    if (cfg.soft_threshold <= 0 || cfg.threshold <= 1) {
        cfg.soft_threshold = 0;
    } else {
        cfg.soft_threshold = std::clamp(cfg.soft_threshold, 1, cfg.threshold - 1);
    }
    if (!cfg.activation.empty()) {
        const std::string lower = to_lower_ascii(trim_sv(cfg.activation));
        if (lower == "always") {
            cfg.activation = lower;
        } else if (const auto parsed = parse_button_source(lower)) {
            cfg.activation = button_source_name(*parsed);
        } else {
            cfg.activation.clear();
        }
    }
}

bool apply_axis_kv(AxisSource src, AxisConfig& cfg, std::string_view key, std::string_view val, std::string* err) {
    const std::string k = to_lower_ascii(key);
    if (k == "target") {
        const auto t = parse_axis_target(val);
        if (!t || !axis_target_allowed(src, *t)) {
            *err = "unsupported axis target '" + std::string(val) + "' for " + axis_source_name(src);
            return false;
        }
        cfg.target = *t;
        return true;
    }
    if (k == "deadzone") {
        const auto v = parse_int_strict(val);
        if (!v) {
            *err = "invalid deadzone '" + std::string(val) + "'";
            return false;
        }
        cfg.deadzone = std::clamp(*v, 0, 95);
        return true;
    }
    if (k == "sensitivity") {
        const auto v = parse_int_strict(val);
        if (!v) {
            *err = "invalid sensitivity '" + std::string(val) + "'";
            return false;
        }
        cfg.sensitivity = std::clamp(*v, 1, 300);
        return true;
    }
    if (k == "curve") {
        const auto c = parse_response_curve(val);
        if (!c) {
            *err = "invalid curve '" + std::string(val) + "'";
            return false;
        }
        cfg.curve = *c;
        return true;
    }
    if (k == "invert_x" || k == "invert-x") {
        const auto b = parse_bool_strict(val);
        if (!b) {
            *err = "invalid invert_x '" + std::string(val) + "'";
            return false;
        }
        cfg.invert_x = *b;
        return true;
    }
    if (k == "invert_y" || k == "invert-y") {
        const auto b = parse_bool_strict(val);
        if (!b) {
            *err = "invalid invert_y '" + std::string(val) + "'";
            return false;
        }
        cfg.invert_y = *b;
        return true;
    }
    if (k == "threshold") {
        const auto v = parse_int_strict(val);
        if (!v) {
            *err = "invalid threshold '" + std::string(val) + "'";
            return false;
        }
        cfg.threshold = std::clamp(*v, 1, 100);
        return true;
    }
    if (k == "soft_threshold" || k == "soft-threshold" || k == "soft") {
        const auto v = parse_int_strict(val);
        if (!v || *v < 0) {
            *err = "invalid soft_threshold '" + std::string(val) + "'";
            return false;
        }
        cfg.soft_threshold = (*v == 0) ? 0 : std::clamp(*v, 1, 99);
        return true;
    }
    if (k == "activation") {
        const std::string lower = to_lower_ascii(trim_sv(val));
        if (lower.empty() || lower == "always") {
            cfg.activation = lower;
            return true;
        }
        if (const auto parsed = parse_button_source(lower)) {
            cfg.activation = button_source_name(*parsed);
            return true;
        }
        *err = "unknown activation source '" + std::string(val) + "'";
        return false;
    }
    *err = "unknown axis option '" + std::string(key) + "'";
    return false;
}

}  // namespace

std::string ButtonBinding::output_id() const {
    if (!action.empty()) {
        if (const auto info = parse_output_action(action)) {
            return info->id;
        }
        return "none";
    }
    return xbox_output_name(output);
}

std::string ButtonBinding::also_id() const {
    if (also.empty()) {
        return "";
    }
    const std::string prim = output_id();
    if (prim == "none" || prim == "open-editor") {
        return "";
    }
    if (const auto info = parse_output_action(also)) {
        if (info->kind != OutputKind::None &&
            info->kind != OutputKind::Editor &&
            prim != info->id) {
            return info->id;
        }
    }
    return "";
}

bool ButtonBinding::is_assigned() const {
    return output_id() != "none";
}

int ButtonBinding::effective_delay_ms() const {
    if (delay_ms <= 0) {
        return kDefaultDelayMs;
    }
    return std::clamp(delay_ms, kMinDelayMs, kMaxDelayMs);
}

void ButtonBinding::set_output(std::string_view id) {
    const auto info = parse_output_action(id);
    if (!info || info->kind == OutputKind::None) {
        output = XboxOutput::None;
        action.clear();
        also.clear();
        return;
    }
    if (info->kind == OutputKind::XboxButton || info->kind == OutputKind::XboxTrigger) {
        output = info->xbox;
        action.clear();
    } else {
        output = XboxOutput::None;
        action = info->id;
    }
    if (info->kind == OutputKind::Editor) {
        also.clear();
        mode = ButtonMode::Held;
        delay_ms = 0;
    } else if (!also.empty() && also_id().empty()) {
        also.clear();
    }
}

void ButtonBinding::set_also(std::string_view id) {
    const auto info = parse_output_action(id);
    const std::string prim = output_id();
    if (!info ||
        info->kind == OutputKind::None ||
        info->kind == OutputKind::Editor ||
        prim == "none" ||
        prim == "open-editor" ||
        prim == info->id) {
        also.clear();
        return;
    }
    also = info->id;
}

ButtonBinding ButtonBinding::from_id(std::string_view out_id,
                                     ButtonMode mode,
                                     int rate_hz,
                                     int delay_ms,
                                     std::string_view also_id) {
    ButtonBinding b;
    b.mode = mode;
    b.rate_hz = rate_hz;
    b.delay_ms = delay_ms;
    b.set_output(out_id);
    b.set_also(also_id);
    sanitize_binding(b);
    return b;
}

bool ButtonBinding::operator==(const ButtonBinding& other) const {
    if (output_id() != other.output_id() ||
        also_id() != other.also_id() ||
        mode != other.mode ||
        rate_hz != other.rate_hz) {
        return false;
    }
    if (button_mode_uses_delay(mode)) {
        return effective_delay_ms() == other.effective_delay_ms();
    }
    return delay_ms == other.delay_ms;
}

int AxisConfig::effective_soft_threshold() const {
    if (soft_threshold > 0) {
        return std::min(soft_threshold, std::max(0, threshold - 1));
    }
    return std::max(0, std::min(15, threshold - 1));
}

bool parse_binding_text(std::string_view value, ButtonBinding* out, std::string* error_out) {
    std::string local_err;
    std::string* err = error_out ? error_out : &local_err;

    // Syntax: <output>[+<also>][,<mode>[,<rate_or_delay>]]
    // Also accepts optional key=value tokens: also=<id>, mode=<mode>, rate=<hz>, delay=<ms>
    std::vector<std::string_view> parts;
    std::size_t start = 0;
    while (start <= value.size()) {
        const std::size_t comma = value.find(',', start);
        if (comma == std::string_view::npos) {
            parts.push_back(trim_sv(value.substr(start)));
            break;
        }
        parts.push_back(trim_sv(value.substr(start, comma - start)));
        start = comma + 1;
    }
    if (parts.empty()) {
        *err = "empty button binding";
        return false;
    }

    ButtonBinding b;
    b.mode = ButtonMode::Held;
    b.rate_hz = kDefaultRapidRate;
    b.delay_ms = 0;

    const std::string_view head = parts[0];
    const std::size_t plus = head.find('+');
    bool has_secondary = false;
    std::string secondary_id;

    if (plus != std::string_view::npos) {
        const std::string_view prim_sv = trim_sv(head.substr(0, plus));
        const std::string_view sec_sv = trim_sv(head.substr(plus + 1));
        if (prim_sv.empty() || sec_sv.empty() || sec_sv.find('+') != std::string_view::npos) {
            *err = "invalid combined output '" + std::string(head) + "'";
            return false;
        }
        const auto prim = parse_output_action(prim_sv);
        if (!prim) {
            *err = "unknown output '" + std::string(prim_sv) + "'";
            return false;
        }
        const auto sec = parse_output_action(sec_sv);
        if (!sec || sec->kind == OutputKind::None) {
            *err = "unknown secondary output '" + std::string(sec_sv) + "'";
            return false;
        }
        if (prim->kind == OutputKind::None) {
            *err = "secondary output requires a primary output";
            return false;
        }
        if (prim->kind == OutputKind::Editor || sec->kind == OutputKind::Editor) {
            *err = "open-editor cannot be combined with a secondary output";
            return false;
        }
        if (std::string_view(prim->id) == std::string_view(sec->id)) {
            *err = "secondary output must differ from primary output";
            return false;
        }
        b.set_output(prim->id);
        has_secondary = true;
        secondary_id = sec->id;
    } else {
        const auto prim = parse_output_action(head);
        if (!prim) {
            *err = "unknown output '" + std::string(head) + "'";
            return false;
        }
        b.set_output(prim->id);
    }

    bool saw_mode = false;
    bool saw_positional_param = false;
    std::optional<int> explicit_rate;
    std::optional<int> explicit_delay;

    for (std::size_t i = 1; i < parts.size(); ++i) {
        const std::string_view tok = parts[i];
        if (tok.empty()) {
            continue;
        }
        const std::size_t eq = tok.find('=');
        if (eq != std::string_view::npos) {
            const std::string k = to_lower_ascii(trim_sv(tok.substr(0, eq)));
            const std::string_view v = trim_sv(tok.substr(eq + 1));
            if (k == "also") {
                const auto sec = parse_output_action(v);
                if (!sec) {
                    *err = "unknown secondary output '" + std::string(v) + "'";
                    return false;
                }
                if (sec->kind == OutputKind::None) {
                    has_secondary = false;
                    secondary_id.clear();
                } else {
                    if (sec->kind == OutputKind::Editor || b.output_id() == "open-editor") {
                        *err = "open-editor cannot be combined with a secondary output";
                        return false;
                    }
                    if (!b.is_assigned()) {
                        *err = "secondary output requires a primary output";
                        return false;
                    }
                    if (b.output_id() == sec->id) {
                        *err = "secondary output must differ from primary output";
                        return false;
                    }
                    has_secondary = true;
                    secondary_id = sec->id;
                }
            } else if (k == "mode") {
                const auto pm = parse_button_mode(v);
                if (!pm) {
                    *err = "unknown button mode '" + std::string(v) + "'";
                    return false;
                }
                b.mode = *pm;
                saw_mode = true;
            } else if (k == "rate") {
                const auto pr = parse_int_strict(v);
                if (!pr) {
                    *err = "invalid rapid rate '" + std::string(v) + "'";
                    return false;
                }
                explicit_rate = std::clamp(*pr, kMinRapidRate, kMaxRapidRate);
            } else if (k == "delay" || k == "delay_ms") {
                const auto pd = parse_int_strict(v);
                if (!pd) {
                    *err = "invalid delay '" + std::string(v) + "'";
                    return false;
                }
                explicit_delay = (*pd == 0) ? 0 : std::clamp(*pd, kMinDelayMs, kMaxDelayMs);
            } else {
                *err = "unknown binding attribute '" + std::string(k) + "'";
                return false;
            }
            continue;
        }

        if (!saw_mode) {
            const auto parsed_mode = parse_button_mode(tok);
            if (!parsed_mode) {
                *err = "unknown button mode '" + std::string(tok) + "'";
                return false;
            }
            b.mode = *parsed_mode;
            saw_mode = true;
        } else if (!saw_positional_param) {
            const auto parsed_num = parse_int_strict(tok);
            if (!parsed_num) {
                *err = "invalid numeric parameter '" + std::string(tok) + "'";
                return false;
            }
            saw_positional_param = true;
            if (button_mode_uses_delay(b.mode)) {
                explicit_delay = (*parsed_num == 0) ? 0 : std::clamp(*parsed_num, kMinDelayMs, kMaxDelayMs);
            } else {
                explicit_rate = std::clamp(*parsed_num, kMinRapidRate, kMaxRapidRate);
            }
        } else {
            *err = "too many fields in button binding";
            return false;
        }
    }

    if (b.output_id() == "open-editor" && (b.mode != ButtonMode::Held || has_secondary)) {
        *err = "open-editor only supports held mode without a secondary output";
        return false;
    }

    if (has_secondary) {
        b.set_also(secondary_id);
    }
    if (explicit_rate) {
        b.rate_hz = *explicit_rate;
    }
    if (explicit_delay) {
        b.delay_ms = *explicit_delay;
    }

    sanitize_binding(b);
    if (out) {
        *out = std::move(b);
    }
    return true;
}

std::string format_binding_text(const ButtonBinding& binding) {
    const std::string prim = binding.output_id();
    if (prim == "none") {
        return "none";
    }
    std::string out = prim;
    const std::string sec = binding.also_id();
    if (!sec.empty()) {
        out += "+";
        out += sec;
    }
    if (prim == "open-editor" || binding.mode == ButtonMode::Held) {
        return out;
    }
    out += ",";
    out += button_mode_name(binding.mode);
    if (button_mode_is_rapid(binding.mode)) {
        out += ",";
        out += std::to_string(std::clamp(binding.rate_hz, kMinRapidRate, kMaxRapidRate));
    } else if (button_mode_uses_delay(binding.mode) && binding.delay_ms > 0) {
        out += ",";
        out += std::to_string(std::clamp(binding.delay_ms, kMinDelayMs, kMaxDelayMs));
    }
    return out;
}

Profile Profile::defaults() {
    Profile p;
    p.name = "default";
    p.rumble_scale = 100;

    auto set_btn = [&](ButtonSource src, XboxOutput out) {
        p.buttons[static_cast<std::size_t>(src)] = ButtonBinding{out, ButtonMode::Held, kDefaultRapidRate};
    };

    set_btn(ButtonSource::A, XboxOutput::A);
    set_btn(ButtonSource::B, XboxOutput::B);
    set_btn(ButtonSource::X, XboxOutput::X);
    set_btn(ButtonSource::Y, XboxOutput::Y);
    set_btn(ButtonSource::LB, XboxOutput::LB);
    set_btn(ButtonSource::RB, XboxOutput::RB);
    set_btn(ButtonSource::LS, XboxOutput::LS);
    set_btn(ButtonSource::RS, XboxOutput::RS);
    set_btn(ButtonSource::Back, XboxOutput::Back);
    set_btn(ButtonSource::Start, XboxOutput::Start);
    set_btn(ButtonSource::Guide, XboxOutput::Guide);
    set_btn(ButtonSource::Up, XboxOutput::Up);
    set_btn(ButtonSource::Down, XboxOutput::Down);
    set_btn(ButtonSource::Left, XboxOutput::Left);
    set_btn(ButtonSource::Right, XboxOutput::Right);

    // Trackpad directional defaults (active when trackpad target is d-pad / click-d-pad)
    set_btn(ButtonSource::LPadUp, XboxOutput::Up);
    set_btn(ButtonSource::LPadDown, XboxOutput::Down);
    set_btn(ButtonSource::LPadLeft, XboxOutput::Left);
    set_btn(ButtonSource::LPadRight, XboxOutput::Right);
    set_btn(ButtonSource::RPadUp, XboxOutput::Up);
    set_btn(ButtonSource::RPadDown, XboxOutput::Down);
    set_btn(ButtonSource::RPadLeft, XboxOutput::Left);
    set_btn(ButtonSource::RPadRight, XboxOutput::Right);

    // Stick directional defaults (active when stick target is d-pad)
    set_btn(ButtonSource::LSUp, XboxOutput::Up);
    set_btn(ButtonSource::LSDown, XboxOutput::Down);
    set_btn(ButtonSource::LSLeft, XboxOutput::Left);
    set_btn(ButtonSource::LSRight, XboxOutput::Right);
    set_btn(ButtonSource::RSUp, XboxOutput::Up);
    set_btn(ButtonSource::RSDown, XboxOutput::Down);
    set_btn(ButtonSource::RSLeft, XboxOutput::Left);
    set_btn(ButtonSource::RSRight, XboxOutput::Right);

    // Extra 2026 Steam Controller controls (paddles, quick, pad clicks, soft pulls, capacitive touch)
    // default to unassigned so standard Xbox behavior is predictable until remapped.

    for (std::size_t i = 0; i < kAxisSourceCount; ++i) {
        p.axes[i] = default_axis_for(static_cast<AxisSource>(i));
    }

    return p;
}

void Profile::sanitize() {
    if (name.empty()) {
        name = "default";
    }
    name.erase(std::remove_if(name.begin(), name.end(), [](unsigned char c) {
        return c < 0x20 || c == 0x7f;
    }), name.end());
    if (name.empty()) {
        name = "default";
    }
    rumble_scale = std::clamp(rumble_scale, 0, 100);
    for (auto& b : buttons) {
        sanitize_binding(b);
    }
    for (std::size_t i = 0; i < kAxisSourceCount; ++i) {
        sanitize_axis(static_cast<AxisSource>(i), axes[i]);
    }
    if (sets.size() > kMaxActionSets) {
        sets.resize(kMaxActionSets);
    }
    for (auto& s : sets) {
        if (s.name.empty()) {
            s.name = "shift";
        }
        if (!can_activate_set(s.trigger)) {
            s.trigger = ButtonSource::L5;
        }
        if (s.second.has_value() && (!can_activate_set(*s.second) || *s.second == s.trigger)) {
            s.second = std::nullopt;
        }
        s.hold_ms = std::clamp(s.hold_ms, 0, kMaxHoldMs);
        for (auto& [src, b] : s.buttons) {
            (void)src;
            sanitize_binding(b);
        }
        for (auto& [src, a] : s.axes) {
            sanitize_axis(src, a);
        }
    }
}

ProfileParseResult parse_profile_text(std::string_view text) {
    ProfileParseResult result;
    if (text.size() > kMaxProfileBytes) {
        result.error = "profile exceeds maximum size limit (512 KiB)";
        return result;
    }

    Profile p = Profile::defaults();

    enum class SectionKind { None, General, Buttons, Axis, Set, SetAxis };
    SectionKind section = SectionKind::None;
    AxisSource current_axis = AxisSource::LeftStick;
    std::size_t current_set_idx = 0;

    auto find_or_create_set = [&](const std::string& set_name) -> std::optional<std::size_t> {
        for (std::size_t i = 0; i < p.sets.size(); ++i) {
            if (p.sets[i].name == set_name) {
                return i;
            }
        }
        if (p.sets.size() >= kMaxActionSets) {
            return std::nullopt;
        }
        ActionSet s;
        s.name = set_name;
        p.sets.push_back(std::move(s));
        return p.sets.size() - 1;
    };

    std::size_t pos = 0;
    int line_no = 0;
    while (pos <= text.size()) {
        const std::size_t nl = text.find('\n', pos);
        std::string_view raw_line = (nl == std::string_view::npos)
                                        ? text.substr(pos)
                                        : text.substr(pos, nl - pos);
        ++line_no;
        if (!raw_line.empty() && raw_line.back() == '\r') {
            raw_line.remove_suffix(1);
        }
        for (std::size_t i = 0; i < raw_line.size(); ++i) {
            if (raw_line[i] == '#' || raw_line[i] == ';') {
                raw_line = raw_line.substr(0, i);
                break;
            }
        }
        const std::string_view line = trim_sv(raw_line);
        if (!line.empty()) {
            if (line.front() == '[' && line.back() == ']') {
                const std::string_view hdr = trim_sv(line.substr(1, line.size() - 2));
                const std::string hdr_lower = to_lower_ascii(hdr);
                if (hdr_lower == "general") {
                    section = SectionKind::General;
                } else if (hdr_lower == "buttons") {
                    section = SectionKind::Buttons;
                } else if (hdr_lower.rfind("axis.", 0) == 0) {
                    const auto ax = parse_axis_source(hdr_lower.substr(5));
                    if (!ax) {
                        result.error = "line " + std::to_string(line_no) + ": unknown axis section [" + std::string(hdr) + "]";
                        return result;
                    }
                    section = SectionKind::Axis;
                    current_axis = *ax;
                } else if (hdr_lower.rfind("set.", 0) == 0) {
                    const std::string rest = hdr_lower.substr(4);
                    const std::size_t axis_dot = rest.find(".axis.");
                    if (axis_dot != std::string::npos) {
                        const std::string set_name = rest.substr(0, axis_dot);
                        const std::string ax_name = rest.substr(axis_dot + 6);
                        const auto ax = parse_axis_source(ax_name);
                        if (set_name.empty() || !ax) {
                            result.error = "line " + std::to_string(line_no) + ": invalid set axis section [" + std::string(hdr) + "]";
                            return result;
                        }
                        const auto idx = find_or_create_set(set_name);
                        if (!idx) {
                            result.error = "line " + std::to_string(line_no) + ": too many action sets (max 8)";
                            return result;
                        }
                        section = SectionKind::SetAxis;
                        current_set_idx = *idx;
                        current_axis = *ax;
                        if (p.sets[*idx].axes.find(*ax) == p.sets[*idx].axes.end()) {
                            p.sets[*idx].axes[*ax] = p.axes[static_cast<std::size_t>(*ax)];
                        }
                    } else {
                        if (rest.empty()) {
                            result.error = "line " + std::to_string(line_no) + ": empty action set name";
                            return result;
                        }
                        const auto idx = find_or_create_set(rest);
                        if (!idx) {
                            result.error = "line " + std::to_string(line_no) + ": too many action sets (max 8)";
                            return result;
                        }
                        section = SectionKind::Set;
                        current_set_idx = *idx;
                    }
                } else {
                    result.error = "line " + std::to_string(line_no) + ": unknown section [" + std::string(hdr) + "]";
                    return result;
                }
            } else {
                const std::size_t eq = line.find('=');
                if (eq == std::string_view::npos) {
                    result.error = "line " + std::to_string(line_no) + ": expected key = value";
                    return result;
                }
                const std::string_view key = trim_sv(line.substr(0, eq));
                const std::string_view val = trim_sv(line.substr(eq + 1));
                const std::string klower = to_lower_ascii(key);
                std::string err;

                switch (section) {
                    case SectionKind::General:
                        if (klower == "name") {
                            p.name = std::string(val);
                        } else if (klower == "rumble_scale" || klower == "rumble-scale") {
                            const auto v = parse_int_strict(val);
                            if (!v) {
                                result.error = "line " + std::to_string(line_no) + ": invalid rumble_scale";
                                return result;
                            }
                            p.rumble_scale = std::clamp(*v, 0, 100);
                        } else {
                            result.error = "line " + std::to_string(line_no) + ": unknown general option '" + std::string(key) + "'";
                            return result;
                        }
                        break;

                    case SectionKind::Buttons: {
                        const auto src = parse_button_source(key);
                        if (!src) {
                            result.error = "line " + std::to_string(line_no) + ": unknown button source '" + std::string(key) + "'";
                            return result;
                        }
                        ButtonBinding b;
                        if (!parse_binding_text(val, &b, &err)) {
                            result.error = "line " + std::to_string(line_no) + ": " + err;
                            return result;
                        }
                        p.buttons[static_cast<std::size_t>(*src)] = std::move(b);
                        break;
                    }

                    case SectionKind::Axis:
                        if (!apply_axis_kv(current_axis, p.axes[static_cast<std::size_t>(current_axis)], key, val, &err)) {
                            result.error = "line " + std::to_string(line_no) + ": " + err;
                            return result;
                        }
                        break;

                    case SectionKind::Set: {
                        ActionSet& set = p.sets[current_set_idx];
                        if (klower == "trigger" || klower == "hold") {
                            const auto trig = parse_button_source(val);
                            if (!trig || !can_activate_set(*trig)) {
                                result.error = "line " + std::to_string(line_no) + ": invalid trigger source '" + std::string(val) + "'";
                                return result;
                            }
                            set.trigger = *trig;
                        } else if (klower == "second") {
                            const std::string lower_val = to_lower_ascii(val);
                            if (lower_val.empty() || lower_val == "none" || lower_val == "off") {
                                set.second = std::nullopt;
                            } else {
                                const auto sec = parse_button_source(val);
                                if (!sec || !can_activate_set(*sec)) {
                                    result.error = "line " + std::to_string(line_no) + ": invalid second source '" + std::string(val) + "'";
                                    return result;
                                }
                                set.second = *sec;
                            }
                        } else if (klower == "toggle") {
                            const auto b = parse_bool_strict(val);
                            if (!b) {
                                result.error = "line " + std::to_string(line_no) + ": invalid toggle value";
                                return result;
                            }
                            set.toggle = *b;
                        } else if (klower == "hold_ms" || klower == "hold-ms") {
                            const auto v = parse_int_strict(val);
                            if (!v || *v < 0) {
                                result.error = "line " + std::to_string(line_no) + ": invalid hold_ms value";
                                return result;
                            }
                            set.hold_ms = std::clamp(*v, 0, kMaxHoldMs);
                        } else {
                            const auto src = parse_button_source(key);
                            if (!src) {
                                result.error = "line " + std::to_string(line_no) + ": unknown button source '" + std::string(key) + "' in set";
                                return result;
                            }
                            ButtonBinding b;
                            if (!parse_binding_text(val, &b, &err)) {
                                result.error = "line " + std::to_string(line_no) + ": " + err;
                                return result;
                            }
                            set.buttons[*src] = std::move(b);
                        }
                        break;
                    }

                    case SectionKind::SetAxis: {
                        ActionSet& set = p.sets[current_set_idx];
                        if (!apply_axis_kv(current_axis, set.axes[current_axis], key, val, &err)) {
                            result.error = "line " + std::to_string(line_no) + ": " + err;
                            return result;
                        }
                        break;
                    }

                    case SectionKind::None:
                        result.error = "line " + std::to_string(line_no) + ": key outside section";
                        return result;
                }
            }
        }
        if (nl == std::string_view::npos) {
            break;
        }
        pos = nl + 1;
    }

    for (const auto& s : p.sets) {
        if (s.second.has_value() && *s.second == s.trigger) {
            result.error = "action set '" + s.name + "' requires two distinct chord buttons";
            return result;
        }
    }

    p.sanitize();
    result.ok = true;
    result.profile = std::move(p);
    return result;
}

std::string serialize_profile_text(const Profile& profile) {
    Profile clean = profile;
    clean.sanitize();

    std::ostringstream os;
    os << "# PadRelay for Linux profile\n";
    os << "# Edit manually, with 'padrelay configure', or with 'padrelay map' / 'padrelay axis'.\n\n";

    os << "[general]\n";
    os << "name = " << clean.name << "\n";
    os << "rumble_scale = " << clean.rumble_scale << "\n\n";

    os << "[buttons]\n";
    for (const auto& info : all_button_sources()) {
        const auto idx = static_cast<std::size_t>(info.id);
        os << info.name << " = " << format_binding_text(clean.buttons[idx]) << "\n";
    }
    os << "\n";

    auto write_axis_fields = [&](const AxisConfig& ax) {
        os << "target = " << axis_target_name(ax.target) << "\n";
        os << "deadzone = " << ax.deadzone << "\n";
        os << "sensitivity = " << ax.sensitivity << "\n";
        os << "curve = " << response_curve_name(ax.curve) << "\n";
        os << "invert_x = " << (ax.invert_x ? "true" : "false") << "\n";
        os << "invert_y = " << (ax.invert_y ? "true" : "false") << "\n";
        os << "threshold = " << ax.threshold << "\n";
        if (ax.soft_threshold > 0) {
            os << "soft_threshold = " << ax.soft_threshold << "\n";
        }
        if (!ax.activation.empty()) {
            os << "activation = " << ax.activation << "\n";
        }
    };

    for (const auto& info : all_axis_sources()) {
        const auto& ax = clean.axes[static_cast<std::size_t>(info.id)];
        os << "[axis." << info.name << "]\n";
        write_axis_fields(ax);
        os << "\n";
    }

    for (const auto& set : clean.sets) {
        os << "[set." << set.name << "]\n";
        os << "trigger = " << button_source_name(set.trigger) << "\n";
        if (set.second.has_value()) {
            os << "second = " << button_source_name(*set.second) << "\n";
        }
        os << "toggle = " << (set.toggle ? "true" : "false") << "\n";
        if (set.hold_ms > 0) {
            os << "hold_ms = " << set.hold_ms << "\n";
        }
        for (const auto& [src, b] : set.buttons) {
            os << button_source_name(src) << " = " << format_binding_text(b) << "\n";
        }
        os << "\n";
        for (const auto& [src, ax] : set.axes) {
            os << "[set." << set.name << ".axis." << axis_source_name(src) << "]\n";
            write_axis_fields(ax);
            os << "\n";
        }
    }

    return os.str();
}

std::string default_profile_path() {
    auto read_env = [](const char* key) -> std::string {
#ifdef _WIN32
        char* buf = nullptr;
        std::size_t len = 0;
        if (_dupenv_s(&buf, &len, key) == 0 && buf != nullptr) {
            std::string val(buf);
            std::free(buf);
            return val;
        }
        return {};
#else
        const char* val = std::getenv(key);
        return val ? std::string(val) : std::string{};
#endif
    };

    const std::string xdg = read_env("XDG_CONFIG_HOME");
    if (!xdg.empty()) {
        return (std::filesystem::path(xdg) / "padrelay" / "profile.conf").string();
    }
    const std::string home = read_env("HOME");
    if (!home.empty()) {
        return (std::filesystem::path(home) / ".config" / "padrelay" / "profile.conf").string();
    }
    return "padrelay-profile.conf";
}

ProfileParseResult load_profile_file(const std::string& path) {
    ProfileParseResult res;
    std::error_code ec;
    if (!std::filesystem::exists(path, ec)) {
        res.ok = true;
        res.profile = Profile::defaults();
        return res;
    }
    const auto sz = std::filesystem::file_size(path, ec);
    if (!ec && sz > kMaxProfileBytes) {
        res.error = "profile file is too large: " + path;
        return res;
    }
    std::ifstream in(path, std::ios::binary);
    if (!in) {
        res.error = "could not open profile file: " + path;
        return res;
    }
    std::ostringstream ss;
    ss << in.rdbuf();
    return parse_profile_text(ss.str());
}

bool save_profile_file(const std::string& path, const Profile& profile, std::string* error_out) {
    const std::filesystem::path target(path);
    std::error_code ec;
    if (target.has_parent_path()) {
        std::filesystem::create_directories(target.parent_path(), ec);
        if (ec) {
            if (error_out) *error_out = "could not create directory: " + ec.message();
            return false;
        }
    }
    const std::string content = serialize_profile_text(profile);
    const std::filesystem::path tmp = target.string() + ".tmp";
    {
        std::ofstream out(tmp, std::ios::binary | std::ios::trunc);
        if (!out) {
            if (error_out) *error_out = "could not write temporary profile file: " + tmp.string();
            return false;
        }
        out.write(content.data(), static_cast<std::streamsize>(content.size()));
        out.flush();
        if (!out) {
            if (error_out) *error_out = "write failed for: " + tmp.string();
            return false;
        }
    }
    std::filesystem::rename(tmp, target, ec);
    if (ec) {
        std::error_code rm_ec;
        std::filesystem::remove(target, rm_ec);
        ec.clear();
        std::filesystem::rename(tmp, target, ec);
    }
    if (ec) {
        std::filesystem::remove(tmp, ec);
        if (error_out) *error_out = "could not atomically save profile: " + path;
        return false;
    }
    return true;
}

}  // namespace padrelay
