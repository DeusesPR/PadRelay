#include "preview.hpp"

#include <algorithm>
#include <cctype>
#include <cmath>
#include <cstdio>
#include <limits>
#include <sstream>

namespace padrelay {

namespace {

constexpr int kPhysicalStickDisplayThreshold = 4000;
constexpr int kPhysicalTriggerDisplayThreshold = 2000;
constexpr float kSimulatedGyroYawRadPerSec = -3.5f;

std::string_view trim_preview_sv(std::string_view sv) {
    while (!sv.empty() && std::isspace(static_cast<unsigned char>(sv.front()))) {
        sv.remove_prefix(1);
    }
    while (!sv.empty() && std::isspace(static_cast<unsigned char>(sv.back()))) {
        sv.remove_suffix(1);
    }
    return sv;
}

bool parse_preview_int(const std::string& token, int* out) {
    if (token.empty()) return false;
    std::size_t idx = 0;
    bool neg = false;
    if (token[0] == '-' || token[0] == '+') {
        neg = (token[0] == '-');
        idx = 1;
        if (idx == token.size()) return false;
    }
    long long val = 0;
    for (; idx < token.size(); ++idx) {
        if (!std::isdigit(static_cast<unsigned char>(token[idx]))) {
            return false;
        }
        val = val * 10 + (token[idx] - '0');
        if (val > 1000000) return false;
    }
    *out = static_cast<int>(neg ? -val : val);
    return true;
}

template <typename Arr>
void reset_rapid_trackers(const std::array<bool, kButtonSourceCount>* preserve_prev_raw,
                          Arr& rapid_rt, int& active_hz, int& count) {
    for (std::size_t i = 0; i < kButtonSourceCount; ++i) {
        const bool prev = preserve_prev_raw ? (*preserve_prev_raw)[i] : false;
        rapid_rt[i].prev_raw = prev;
        rapid_rt[i].rapid_high = false;
        rapid_rt[i].next_edge_ms = 0;
    }
    active_hz = 0;
    count = 0;
}

}  // namespace

PreviewCommand parse_preview_command(std::string_view line) {
    PreviewCommand cmd{};
    const std::string_view trimmed = trim_preview_sv(line);
    if (trimmed.empty()) {
        cmd.kind = PreviewCommandKind::None;
        return cmd;
    }

    std::istringstream iss{std::string(trimmed)};
    std::string verb;
    if (!(iss >> verb)) {
        cmd.kind = PreviewCommandKind::None;
        return cmd;
    }
    verb = to_lower_ascii(verb);

    if (verb == "quit") {
        cmd.kind = PreviewCommandKind::Quit;
        return cmd;
    }
    if (verb == "reload") {
        cmd.kind = PreviewCommandKind::Reload;
        return cmd;
    }
    if (verb == "player") {
        std::string arg;
        int n = 0;
        if (!(iss >> arg) || !parse_preview_int(arg, &n) || n < 1 || n > kPreviewMaxPlayers) {
            cmd.kind = PreviewCommandKind::Invalid;
            return cmd;
        }
        cmd.kind = PreviewCommandKind::Player;
        cmd.player = n;
        return cmd;
    }
    if (verb == "down" || verb == "up") {
        std::string target;
        if (!(iss >> target)) {
            cmd.kind = PreviewCommandKind::Invalid;
            return cmd;
        }
        cmd.kind = (verb == "down") ? PreviewCommandKind::Down : PreviewCommandKind::Up;
        cmd.target = to_lower_ascii(target);

        std::string sx, sy;
        if (iss >> sx >> sy) {
            int ix = 0, iy = 0;
            if (parse_preview_int(sx, &ix) && parse_preview_int(sy, &iy)) {
                cmd.has_axis_xy = true;
                cmd.axis_x = static_cast<int16_t>(std::clamp(ix, -32768, 32767));
                cmd.axis_y = static_cast<int16_t>(std::clamp(iy, -32768, 32767));
            }
        }
        return cmd;
    }

    cmd.kind = PreviewCommandKind::Invalid;
    return cmd;
}

std::string escape_json_string(std::string_view text) {
    std::string out;
    out.reserve(text.size() + 4);
    for (unsigned char c : text) {
        switch (c) {
            case '"':  out += "\\\""; break;
            case '\\': out += "\\\\"; break;
            case '\b': out += "\\b"; break;
            case '\f': out += "\\f"; break;
            case '\n': out += "\\n"; break;
            case '\r': out += "\\r"; break;
            case '\t': out += "\\t"; break;
            default:
                if (c < 0x20) {
                    char buf[7];
                    std::snprintf(buf, sizeof(buf), "\\u%04x", static_cast<unsigned int>(c));
                    out += buf;
                } else {
                    out.push_back(static_cast<char>(c));
                }
                break;
        }
    }
    return out;
}

std::string format_preview_json(const PreviewSnapshot& snapshot) {
    std::ostringstream os;
    os << "{\"players\":" << snapshot.players
       << ",\"player\":" << snapshot.player
       << ",\"battery\":" << snapshot.battery
       << ",\"pressed\":[";
    for (std::size_t i = 0; i < snapshot.pressed.size(); ++i) {
        if (i > 0) os << ',';
        os << '"' << escape_json_string(snapshot.pressed[i]) << '"';
    }
    os << "],\"outputs\":[";
    for (std::size_t i = 0; i < snapshot.outputs.size(); ++i) {
        if (i > 0) os << ',';
        os << '"' << escape_json_string(snapshot.outputs[i]) << '"';
    }
    os << "],\"set\":\"" << escape_json_string(snapshot.set)
       << "\",\"axes\":["
       << snapshot.axes[0] << ',' << snapshot.axes[1] << ','
       << snapshot.axes[2] << ',' << snapshot.axes[3] << ','
       << snapshot.axes[4] << ',' << snapshot.axes[5]
       << "],\"rapid\":" << snapshot.rapid
       << ",\"count\":" << snapshot.count << '}';
    return os.str();
}

PreviewSession::PreviewSession(Profile profile) {
    set_profile(std::move(profile));
}

void PreviewSession::set_profile(Profile profile) {
    profile_ = std::move(profile);
    profile_.sanitize();
    for (auto& slot : slots_) {
        slot.engine.set_profile(profile_);
        reset_rapid_trackers(nullptr, slot.rapid_rt, slot.active_rapid_hz, slot.rapid_count);
    }
}

bool PreviewSession::uses_gyro() const {
    return slots_[0].engine.uses_gyro();
}

bool PreviewSession::select_player(int player) {
    if (player < 1 || player > kPreviewMaxPlayers) {
        return false;
    }
    selected_player_ = player;
    return true;
}

bool PreviewSession::apply_control_event(std::string_view name, bool down,
                                         bool has_xy, int16_t x, int16_t y) {
    if (const auto ax = parse_axis_source(name)) {
        sim_.axes[static_cast<std::size_t>(*ax)] = down;
        if (*ax == AxisSource::LeftStick) {
            if (down) {
                sim_.left_stick_x = has_xy ? x : static_cast<int16_t>(32767);
                sim_.left_stick_y = has_xy ? y : static_cast<int16_t>(0);
            } else {
                sim_.left_stick_x = 32767;
                sim_.left_stick_y = 0;
            }
        } else if (*ax == AxisSource::RightStick) {
            if (down) {
                sim_.right_stick_x = has_xy ? x : static_cast<int16_t>(32767);
                sim_.right_stick_y = has_xy ? y : static_cast<int16_t>(0);
            } else {
                sim_.right_stick_x = 32767;
                sim_.right_stick_y = 0;
            }
        }
        return true;
    }

    if (const auto btn = parse_button_source(name)) {
        sim_.buttons[static_cast<std::size_t>(*btn)] = down;
        return true;
    }

    return false;
}

void PreviewSession::clear_simulated_inputs() {
    sim_ = SimInputState{};
}

void PreviewSession::set_slot_physical_state(int slot_idx, bool connected, int battery,
                                             const RawControllerFrame& frame) {
    if (slot_idx < 0 || slot_idx >= kPreviewMaxPlayers) {
        return;
    }
    auto& slot = slots_[static_cast<std::size_t>(slot_idx)];
    slot.connected = connected;
    slot.battery = connected ? (battery >= 0 ? std::clamp(battery, 0, 100) : -1) : -1;
    slot.physical_frame = connected ? frame : RawControllerFrame{};
}

void PreviewSession::reset_slot(int slot_idx) {
    if (slot_idx < 0 || slot_idx >= kPreviewMaxPlayers) {
        return;
    }
    auto& slot = slots_[static_cast<std::size_t>(slot_idx)];
    slot.connected = false;
    slot.battery = -1;
    slot.physical_frame = RawControllerFrame{};
    slot.engine.reset_state();
    reset_rapid_trackers(nullptr, slot.rapid_rt, slot.active_rapid_hz, slot.rapid_count);
}

RawControllerFrame PreviewSession::build_merged_frame(const SlotState& slot, bool include_sim) const {
    RawControllerFrame f = slot.connected ? slot.physical_frame : RawControllerFrame{};
    if (!include_sim) {
        return f;
    }

    // Physical digital buttons (A..LPadClick)
    const std::size_t phys_end = static_cast<std::size_t>(ButtonSource::LPadClick);
    for (std::size_t i = 0; i <= phys_end; ++i) {
        if (sim_.buttons[i]) {
            f.buttons[i] = true;
        }
    }

    // Triggers (left-trigger / lt, right-trigger / rt)
    if (sim_.axes[static_cast<std::size_t>(AxisSource::LeftTrigger)] ||
        sim_.buttons[static_cast<std::size_t>(ButtonSource::LT)]) {
        f.left_trigger = 32767;
    }
    if (sim_.axes[static_cast<std::size_t>(AxisSource::RightTrigger)] ||
        sim_.buttons[static_cast<std::size_t>(ButtonSource::RT)]) {
        f.right_trigger = 32767;
    }

    // Sticks
    if (sim_.axes[static_cast<std::size_t>(AxisSource::LeftStick)]) {
        f.left_x = sim_.left_stick_x;
        f.left_y = sim_.left_stick_y;
    }
    if (sim_.axes[static_cast<std::size_t>(AxisSource::RightStick)]) {
        f.right_x = sim_.right_stick_x;
        f.right_y = sim_.right_stick_y;
    }

    // Left trackpad
    {
        const bool up = sim_.buttons[static_cast<std::size_t>(ButtonSource::LPadUp)];
        const bool down = sim_.buttons[static_cast<std::size_t>(ButtonSource::LPadDown)];
        const bool left = sim_.buttons[static_cast<std::size_t>(ButtonSource::LPadLeft)];
        const bool right = sim_.buttons[static_cast<std::size_t>(ButtonSource::LPadRight)];
        if (up || down || left || right) {
            const float px = (right ? 0.5f : 0.0f) - (left ? 0.5f : 0.0f);
            const float py = (down ? 0.5f : 0.0f) - (up ? 0.5f : 0.0f);
            f.left_pad.touching = true;
            f.left_pad.x = std::clamp(0.5f + px, 0.0f, 1.0f);
            f.left_pad.y = std::clamp(0.5f + py, 0.0f, 1.0f);
        } else if (sim_.axes[static_cast<std::size_t>(AxisSource::LeftPad)]) {
            f.left_pad.touching = true;
            f.left_pad.x = 1.0f;
            f.left_pad.y = 0.5f;
        } else if (sim_.buttons[static_cast<std::size_t>(ButtonSource::LPadTouch)]) {
            f.left_pad.touching = true;
            f.left_pad.x = 0.5f;
            f.left_pad.y = 0.5f;
        }
    }

    // Right trackpad
    {
        const bool up = sim_.buttons[static_cast<std::size_t>(ButtonSource::RPadUp)];
        const bool down = sim_.buttons[static_cast<std::size_t>(ButtonSource::RPadDown)];
        const bool left = sim_.buttons[static_cast<std::size_t>(ButtonSource::RPadLeft)];
        const bool right = sim_.buttons[static_cast<std::size_t>(ButtonSource::RPadRight)];
        if (up || down || left || right) {
            const float px = (right ? 0.5f : 0.0f) - (left ? 0.5f : 0.0f);
            const float py = (down ? 0.5f : 0.0f) - (up ? 0.5f : 0.0f);
            f.right_pad.touching = true;
            f.right_pad.x = std::clamp(0.5f + px, 0.0f, 1.0f);
            f.right_pad.y = std::clamp(0.5f + py, 0.0f, 1.0f);
        } else if (sim_.axes[static_cast<std::size_t>(AxisSource::RightPad)]) {
            f.right_pad.touching = true;
            f.right_pad.x = 1.0f;
            f.right_pad.y = 0.5f;
        } else if (sim_.buttons[static_cast<std::size_t>(ButtonSource::RPadTouch)]) {
            f.right_pad.touching = true;
            f.right_pad.x = 0.5f;
            f.right_pad.y = 0.5f;
        }
    }

    // Gyro
    if (sim_.axes[static_cast<std::size_t>(AxisSource::Gyro)]) {
        f.gyro_y = kSimulatedGyroYawRadPerSec;
    }

    return f;
}

std::array<bool, kButtonSourceCount> PreviewSession::derive_raw_inputs(const RawControllerFrame& frame,
                                                                       int set_idx) const {
    std::array<bool, kButtonSourceCount> raw = frame.buttons;

    auto axis_cfg = [&](AxisSource src) -> AxisConfig {
        if (set_idx > 0 && static_cast<std::size_t>(set_idx - 1) < profile_.sets.size()) {
            const auto& m = profile_.sets[static_cast<std::size_t>(set_idx - 1)].axes;
            if (const auto it = m.find(src); it != m.end()) {
                return it->second;
            }
        }
        return profile_.axes[static_cast<std::size_t>(src)];
    };

    const double lt_thresh = axis_cfg(AxisSource::LeftTrigger).threshold / 100.0;
    const double rt_thresh = axis_cfg(AxisSource::RightTrigger).threshold / 100.0;
    raw[static_cast<std::size_t>(ButtonSource::LT)] =
        (static_cast<double>(frame.left_trigger) / 32767.0) >= lt_thresh;
    raw[static_cast<std::size_t>(ButtonSource::RT)] =
        (static_cast<double>(frame.right_trigger) / 32767.0) >= rt_thresh;

    raw[static_cast<std::size_t>(ButtonSource::LPadTouch)] = frame.left_pad.touching;
    raw[static_cast<std::size_t>(ButtonSource::RPadTouch)] = frame.right_pad.touching;

    auto update_pad_dirs = [&](const TouchpadInput& pad, bool clicked, AxisSource axis_src,
                               ButtonSource up_s, ButtonSource down_s,
                               ButtonSource left_s, ButtonSource right_s) {
        const AxisConfig cfg = axis_cfg(axis_src);
        const bool active =
            (cfg.target == AxisTarget::DPad && pad.touching) ||
            (cfg.target == AxisTarget::ClickDPad && pad.touching && clicked);
        if (!active) {
            raw[static_cast<std::size_t>(up_s)] = false;
            raw[static_cast<std::size_t>(down_s)] = false;
            raw[static_cast<std::size_t>(left_s)] = false;
            raw[static_cast<std::size_t>(right_s)] = false;
            return;
        }
        double px = (static_cast<double>(pad.x) - 0.5) * 2.0;
        double py = (static_cast<double>(pad.y) - 0.5) * 2.0;
        if (cfg.invert_x) px = -px;
        if (cfg.invert_y) py = -py;
        const double th = std::clamp(cfg.threshold, 10, 95) / 100.0;
        raw[static_cast<std::size_t>(left_s)]  = (px <= -th);
        raw[static_cast<std::size_t>(right_s)] = (px >= th);
        raw[static_cast<std::size_t>(up_s)]    = (py <= -th);
        raw[static_cast<std::size_t>(down_s)]  = (py >= th);
    };

    update_pad_dirs(frame.left_pad, raw[static_cast<std::size_t>(ButtonSource::LPadClick)],
                    AxisSource::LeftPad, ButtonSource::LPadUp, ButtonSource::LPadDown,
                    ButtonSource::LPadLeft, ButtonSource::LPadRight);
    update_pad_dirs(frame.right_pad, raw[static_cast<std::size_t>(ButtonSource::RPadClick)],
                    AxisSource::RightPad, ButtonSource::RPadUp, ButtonSource::RPadDown,
                    ButtonSource::RPadLeft, ButtonSource::RPadRight);

    return raw;
}

bool PreviewSession::is_modifier_source(ButtonSource src) const {
    for (const auto& set : profile_.sets) {
        if (set.trigger == src) {
            return true;
        }
    }
    return false;
}

ButtonBinding PreviewSession::effective_binding(ButtonSource src, int set_idx) const {
    if (set_idx > 0 && static_cast<std::size_t>(set_idx - 1) < profile_.sets.size()) {
        const auto& m = profile_.sets[static_cast<std::size_t>(set_idx - 1)].buttons;
        if (const auto it = m.find(src); it != m.end()) {
            return it->second;
        }
    }
    return profile_.buttons[static_cast<std::size_t>(src)];
}

XboxReport PreviewSession::step_slot(SlotState& slot, const RawControllerFrame& frame, uint64_t now_ms) {
    const int prev_set = slot.engine.active_set();
    const auto raw = derive_raw_inputs(frame, prev_set);
    const XboxReport report = slot.engine.update(frame, now_ms);
    const int cur_set = slot.engine.active_set();

    if (cur_set != prev_set) {
        std::array<bool, kButtonSourceCount> prev_raws{};
        for (std::size_t i = 0; i < kButtonSourceCount; ++i) {
            prev_raws[i] = slot.rapid_rt[i].prev_raw;
        }
        reset_rapid_trackers(&prev_raws, slot.rapid_rt, slot.active_rapid_hz, slot.rapid_count);
    }

    int max_rapid_hz = 0;
    for (std::size_t i = 0; i < kButtonSourceCount; ++i) {
        const ButtonSource src = static_cast<ButtonSource>(i);
        const bool is_down = raw[i];
        auto& rt = slot.rapid_rt[i];
        const bool rising = is_down && !rt.prev_raw;
        rt.prev_raw = is_down;

        if (is_modifier_source(src)) {
            bool overridden_here = false;
            if (cur_set > 0 && static_cast<std::size_t>(cur_set - 1) < profile_.sets.size()) {
                const auto& set_map = profile_.sets[static_cast<std::size_t>(cur_set - 1)].buttons;
                overridden_here = (set_map.find(src) != set_map.end());
            }
            if (!overridden_here) {
                rt.rapid_high = false;
                rt.next_edge_ms = 0;
                continue;
            }
        }

        const ButtonBinding b = effective_binding(src, cur_set);
        if (b.output == XboxOutput::None || b.mode != ButtonMode::Rapid) {
            rt.rapid_high = false;
            rt.next_edge_ms = 0;
            continue;
        }

        const int hz = std::clamp(b.rate_hz, kMinRapidRate, kMaxRapidRate);
        const uint64_t half_period_ms = std::max<uint64_t>(1, 500ULL / static_cast<uint64_t>(hz));
        if (!is_down) {
            rt.rapid_high = false;
            rt.next_edge_ms = 0;
            continue;
        }

        max_rapid_hz = std::max(max_rapid_hz, hz);
        if (rising || rt.next_edge_ms == 0) {
            rt.rapid_high = true;
            rt.next_edge_ms = now_ms + half_period_ms;
            if (slot.rapid_count < std::numeric_limits<int>::max()) {
                ++slot.rapid_count;
            }
        } else if (now_ms >= rt.next_edge_ms) {
            const uint64_t elapsed = now_ms - rt.next_edge_ms;
            const uint64_t toggles = (elapsed / half_period_ms) + 1;
            const uint64_t rising_edges = rt.rapid_high ? (toggles / 2) : ((toggles + 1) / 2);
            const uint64_t next_count = static_cast<uint64_t>(slot.rapid_count) + rising_edges;
            slot.rapid_count = static_cast<int>(
                std::min<uint64_t>(next_count, static_cast<uint64_t>(std::numeric_limits<int>::max())));
            if (toggles % 2 == 1) {
                rt.rapid_high = !rt.rapid_high;
            }
            rt.next_edge_ms += toggles * half_period_ms;
        }
    }

    slot.active_rapid_hz = max_rapid_hz;
    if (max_rapid_hz == 0) {
        slot.rapid_count = 0;
    }

    return report;
}

std::vector<std::string> PreviewSession::collect_pressed(const RawControllerFrame& phys,
                                                         const RawControllerFrame& merged,
                                                         bool include_sim) const {
    std::vector<std::string> pressed;
    const auto& btn_infos = all_button_sources();
    for (const auto& info : btn_infos) {
        const auto idx = static_cast<std::size_t>(info.id);
        if (!info.synthetic) {
            if (merged.buttons[idx]) {
                pressed.emplace_back(info.name);
            }
        } else if (include_sim && sim_.buttons[idx]) {
            pressed.emplace_back(info.name);
        }
    }

    auto has_axis_sim = [&](AxisSource src) -> bool {
        return include_sim && sim_.axes[static_cast<std::size_t>(src)];
    };

    if (has_axis_sim(AxisSource::LeftStick) ||
        std::abs(static_cast<int>(phys.left_x)) > kPhysicalStickDisplayThreshold ||
        std::abs(static_cast<int>(phys.left_y)) > kPhysicalStickDisplayThreshold) {
        pressed.emplace_back(axis_source_name(AxisSource::LeftStick));
    }
    if (has_axis_sim(AxisSource::RightStick) ||
        std::abs(static_cast<int>(phys.right_x)) > kPhysicalStickDisplayThreshold ||
        std::abs(static_cast<int>(phys.right_y)) > kPhysicalStickDisplayThreshold) {
        pressed.emplace_back(axis_source_name(AxisSource::RightStick));
    }
    if (has_axis_sim(AxisSource::LeftTrigger) || phys.left_trigger > kPhysicalTriggerDisplayThreshold) {
        pressed.emplace_back(axis_source_name(AxisSource::LeftTrigger));
    }
    if (has_axis_sim(AxisSource::RightTrigger) || phys.right_trigger > kPhysicalTriggerDisplayThreshold) {
        pressed.emplace_back(axis_source_name(AxisSource::RightTrigger));
    }
    if (has_axis_sim(AxisSource::LeftPad) || phys.left_pad.touching) {
        pressed.emplace_back(axis_source_name(AxisSource::LeftPad));
    }
    if (has_axis_sim(AxisSource::RightPad) || phys.right_pad.touching) {
        pressed.emplace_back(axis_source_name(AxisSource::RightPad));
    }
    if (has_axis_sim(AxisSource::Gyro)) {
        pressed.emplace_back(axis_source_name(AxisSource::Gyro));
    }

    return pressed;
}

std::vector<std::string> PreviewSession::collect_outputs(const XboxReport& report) {
    std::vector<std::string> outputs;
    for (const auto& info : all_xbox_outputs()) {
        const uint16_t bit = xbox_output_button_bit(info.id);
        if (bit != 0 && (report.buttons & bit) != 0) {
            outputs.emplace_back(info.label);
        }
    }
    if (report.left_trigger > 0) {
        outputs.emplace_back("Xbox LT");
    }
    if (report.right_trigger > 0) {
        outputs.emplace_back("Xbox RT");
    }
    if (report.left_x != 0 || report.left_y != 0) {
        outputs.emplace_back("Xbox Left Stick");
    }
    if (report.right_x != 0 || report.right_y != 0) {
        outputs.emplace_back("Xbox Right Stick");
    }
    return outputs;
}

std::string PreviewSession::active_set_name(int set_idx) const {
    if (set_idx > 0 && static_cast<std::size_t>(set_idx - 1) < profile_.sets.size()) {
        return profile_.sets[static_cast<std::size_t>(set_idx - 1)].name;
    }
    return kPreviewBaseSetLabel;
}

PreviewSnapshot PreviewSession::evaluate(uint64_t now_ms) {
    int connected_players = 0;
    for (const auto& slot : slots_) {
        if (slot.connected) {
            ++connected_players;
        }
    }

    const int sel_idx = selected_player_ - 1;
    XboxReport selected_report{};
    RawControllerFrame selected_merged{};
    RawControllerFrame selected_phys{};

    for (int i = 0; i < kPreviewMaxPlayers; ++i) {
        auto& slot = slots_[static_cast<std::size_t>(i)];
        const bool is_selected = (i == sel_idx);
        if (!is_selected && !slot.connected && !slot.had_sim) {
            continue;
        }
        const RawControllerFrame merged = build_merged_frame(slot, is_selected);
        const XboxReport report = step_slot(slot, merged, now_ms);
        slot.had_sim = is_selected;
        if (is_selected) {
            selected_report = report;
            selected_merged = merged;
            selected_phys = slot.connected ? slot.physical_frame : RawControllerFrame{};
        }
    }

    const auto& sel_slot = slots_[static_cast<std::size_t>(sel_idx)];

    PreviewSnapshot snap{};
    snap.players = connected_players;
    snap.player = selected_player_;
    snap.battery = sel_slot.connected ? sel_slot.battery : -1;
    snap.pressed = collect_pressed(selected_phys, selected_merged, true);
    snap.outputs = collect_outputs(selected_report);
    snap.set = active_set_name(sel_slot.engine.active_set());
    snap.axes = {{
        static_cast<int>(selected_merged.left_x),
        static_cast<int>(selected_merged.left_y),
        static_cast<int>(selected_merged.right_x),
        static_cast<int>(selected_merged.right_y),
        static_cast<int>(selected_merged.left_trigger),
        static_cast<int>(selected_merged.right_trigger),
    }};
    snap.rapid = sel_slot.active_rapid_hz;
    snap.count = sel_slot.rapid_count;
    return snap;
}

std::optional<uint64_t> PreviewSession::next_wakeup_ms() const {
    uint64_t earliest = std::numeric_limits<uint64_t>::max();
    bool found = false;
    const int sel_idx = selected_player_ - 1;
    for (int i = 0; i < kPreviewMaxPlayers; ++i) {
        const auto& slot = slots_[static_cast<std::size_t>(i)];
        if (i != sel_idx && !slot.connected) {
            continue;
        }
        if (const auto wake = slot.engine.next_wakeup_ms()) {
            if (*wake < earliest) {
                earliest = *wake;
                found = true;
            }
        }
    }
    if (!found) {
        return std::nullopt;
    }
    return earliest;
}

}  // namespace padrelay
