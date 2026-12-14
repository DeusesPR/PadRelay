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

bool parse_binding_value(std::string_view value, ButtonBinding* out, std::string* err) {
    // Syntax: <output>[,<mode>[,<rate_hz>]]  e.g. "a", "b,toggle", "a,rapid,12", "none"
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
    const auto parsed_out = parse_xbox_output(parts[0]);
    if (!parsed_out) {
        *err = "unknown Xbox output '" + std::string(parts[0]) + "'";
        return false;
    }
    ButtonBinding b;
    b.output = *parsed_out;
    b.mode = ButtonMode::Held;
    b.rate_hz = kDefaultRapidRate;
    if (parts.size() >= 2 && !parts[1].empty()) {
        const auto parsed_mode = parse_button_mode(parts[1]);
        if (!parsed_mode) {
            *err = "unknown button mode '" + std::string(parts[1]) + "'";
            return false;
        }
        b.mode = *parsed_mode;
    }
    if (parts.size() >= 3 && !parts[2].empty()) {
        const auto parsed_rate = parse_int_strict(parts[2]);
        if (!parsed_rate) {
            *err = "invalid rapid rate '" + std::string(parts[2]) + "'";
            return false;
        }
        b.rate_hz = std::clamp(*parsed_rate, kMinRapidRate, kMaxRapidRate);
    }
    if (parts.size() > 3) {
        *err = "too many fields in button binding";
        return false;
    }
    *out = b;
    return true;
}

std::string format_binding_value(const ButtonBinding& b) {
    std::string out = xbox_output_name(b.output);
    if (b.output == XboxOutput::None) {
        return out;
    }
    if (b.mode != ButtonMode::Held) {
        out += ",";
        out += button_mode_name(b.mode);
        if (b.mode == ButtonMode::Rapid) {
            out += ",";
            out += std::to_string(b.rate_hz);
        }
    }
    return out;
}

AxisConfig default_axis_for(AxisSource src) {
    AxisConfig cfg;
    cfg.deadzone = 10;
    cfg.sensitivity = 100;
    cfg.curve = ResponseCurve::Linear;
    cfg.threshold = 60;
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
    cfg.deadzone = std::clamp(cfg.deadzone, 0, 50);
    cfg.sensitivity = std::clamp(cfg.sensitivity, 25, 300);
    cfg.threshold = std::clamp(cfg.threshold, 10, 95);
    if (!cfg.activation.empty()) {
        const std::string lower = to_lower_ascii(cfg.activation);
        if (lower == "always" || parse_button_source(lower).has_value()) {
            cfg.activation = lower;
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
        cfg.deadzone = std::clamp(*v, 0, 50);
        return true;
    }
    if (k == "sensitivity") {
        const auto v = parse_int_strict(val);
        if (!v) {
            *err = "invalid sensitivity '" + std::string(val) + "'";
            return false;
        }
        cfg.sensitivity = std::clamp(*v, 25, 300);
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
        cfg.threshold = std::clamp(*v, 10, 95);
        return true;
    }
    if (k == "activation") {
        const std::string lower = to_lower_ascii(trim_sv(val));
        if (lower.empty() || lower == "always" || parse_button_source(lower).has_value()) {
            cfg.activation = lower;
            return true;
        }
        *err = "unknown activation source '" + std::string(val) + "'";
        return false;
    }
    *err = "unknown axis option '" + std::string(key) + "'";
    return false;
}

}  // namespace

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

    // Extra 2026 Steam Controller controls (L4, R4, L5, R5, Quick, pad clicks)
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
    // Strip control characters from name
    name.erase(std::remove_if(name.begin(), name.end(), [](unsigned char c) {
        return c < 0x20 || c == 0x7f;
    }), name.end());
    if (name.empty()) {
        name = "default";
    }
    rumble_scale = std::clamp(rumble_scale, 0, 100);
    for (auto& b : buttons) {
        b.rate_hz = std::clamp(b.rate_hz, kMinRapidRate, kMaxRapidRate);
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
        for (auto& [src, b] : s.buttons) {
            (void)src;
            b.rate_hz = std::clamp(b.rate_hz, kMinRapidRate, kMaxRapidRate);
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
        // Strip comments (# or ;)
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
                        if (!parse_binding_value(val, &b, &err)) {
                            result.error = "line " + std::to_string(line_no) + ": " + err;
                            return result;
                        }
                        p.buttons[static_cast<std::size_t>(*src)] = b;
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
                        if (klower == "trigger") {
                            const auto trig = parse_button_source(val);
                            if (!trig) {
                                result.error = "line " + std::to_string(line_no) + ": unknown trigger source '" + std::string(val) + "'";
                                return result;
                            }
                            set.trigger = *trig;
                        } else if (klower == "toggle") {
                            const auto b = parse_bool_strict(val);
                            if (!b) {
                                result.error = "line " + std::to_string(line_no) + ": invalid toggle value";
                                return result;
                            }
                            set.toggle = *b;
                        } else {
                            const auto src = parse_button_source(key);
                            if (!src) {
                                result.error = "line " + std::to_string(line_no) + ": unknown button source '" + std::string(key) + "' in set";
                                return result;
                            }
                            ButtonBinding b;
                            if (!parse_binding_value(val, &b, &err)) {
                                result.error = "line " + std::to_string(line_no) + ": " + err;
                                return result;
                            }
                            set.buttons[*src] = b;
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
        os << info.name << " = " << format_binding_value(clean.buttons[idx]) << "\n";
    }
    os << "\n";

    for (const auto& info : all_axis_sources()) {
        const auto& ax = clean.axes[static_cast<std::size_t>(info.id)];
        os << "[axis." << info.name << "]\n";
        os << "target = " << axis_target_name(ax.target) << "\n";
        os << "deadzone = " << ax.deadzone << "\n";
        os << "sensitivity = " << ax.sensitivity << "\n";
        os << "curve = " << response_curve_name(ax.curve) << "\n";
        os << "invert_x = " << (ax.invert_x ? "true" : "false") << "\n";
        os << "invert_y = " << (ax.invert_y ? "true" : "false") << "\n";
        os << "threshold = " << ax.threshold << "\n";
        if (!ax.activation.empty()) {
            os << "activation = " << ax.activation << "\n";
        }
        os << "\n";
    }

    for (const auto& set : clean.sets) {
        os << "[set." << set.name << "]\n";
        os << "trigger = " << button_source_name(set.trigger) << "\n";
        os << "toggle = " << (set.toggle ? "true" : "false") << "\n";
        for (const auto& [src, b] : set.buttons) {
            os << button_source_name(src) << " = " << format_binding_value(b) << "\n";
        }
        os << "\n";
        for (const auto& [src, ax] : set.axes) {
            os << "[set." << set.name << ".axis." << axis_source_name(src) << "]\n";
            os << "target = " << axis_target_name(ax.target) << "\n";
            os << "deadzone = " << ax.deadzone << "\n";
            os << "sensitivity = " << ax.sensitivity << "\n";
            os << "curve = " << response_curve_name(ax.curve) << "\n";
            os << "invert_x = " << (ax.invert_x ? "true" : "false") << "\n";
            os << "invert_y = " << (ax.invert_y ? "true" : "false") << "\n";
            os << "threshold = " << ax.threshold << "\n";
            if (!ax.activation.empty()) {
                os << "activation = " << ax.activation << "\n";
            }
            os << "\n";
        }
    }

    return os.str();
}

std::string default_profile_path() {
    const char* xdg = std::getenv("XDG_CONFIG_HOME");
    if (xdg && *xdg) {
        return (std::filesystem::path(xdg) / "padrelay" / "profile.conf").string();
    }
    const char* home = std::getenv("HOME");
    if (home && *home) {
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
        std::filesystem::remove(tmp, ec);
        if (error_out) *error_out = "could not atomically save profile: " + path;
        return false;
    }
    return true;
}

}  // namespace padrelay
