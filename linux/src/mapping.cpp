#include "mapping.hpp"

#include <algorithm>
#include <bit>
#include <cmath>
#include <limits>

namespace padrelay {

namespace {

constexpr uint64_t kShortPulseDurationMs = 40;
constexpr uint64_t kModifierTapPulseDurationMs = 45;
constexpr uint64_t kStickMouseTickMs = 8;
constexpr uint64_t kMaxGyroDeltaNs = 50000000ULL;  // 50 ms

constexpr std::array<std::array<ButtonSource, 2>, 2> kTriggerStageSources = {{
    {{ButtonSource::LTSoft, ButtonSource::LT}},
    {{ButtonSource::RTSoft, ButtonSource::RT}},
}};

constexpr std::array<std::array<ButtonSource, 4>, 2> kStickDirSources = {{
    {{ButtonSource::LSUp, ButtonSource::LSDown, ButtonSource::LSLeft, ButtonSource::LSRight}},
    {{ButtonSource::RSUp, ButtonSource::RSDown, ButtonSource::RSLeft, ButtonSource::RSRight}},
}};

constexpr std::array<std::array<ButtonSource, 4>, 2> kPadDirSources = {{
    {{ButtonSource::LPadUp, ButtonSource::LPadDown, ButtonSource::LPadLeft, ButtonSource::LPadRight}},
    {{ButtonSource::RPadUp, ButtonSource::RPadDown, ButtonSource::RPadLeft, ButtonSource::RPadRight}},
}};

constexpr std::array<ButtonSource, 2> kPadTouchSources = {{
    ButtonSource::LPadTouch,
    ButtonSource::RPadTouch,
}};

constexpr std::array<ButtonSource, 2> kPadClickSources = {{
    ButtonSource::LPadClick,
    ButtonSource::RPadClick,
}};

constexpr std::array<ButtonSource, 4> kCapTouchSources = {{
    ButtonSource::LSTouch,
    ButtonSource::RSTouch,
    ButtonSource::LGTouch,
    ButtonSource::RGTouch,
}};

int16_t clamp_i16(double v) {
    if (v <= -32768.0) return -32768;
    if (v >= 32767.0) return 32767;
    return static_cast<int16_t>(std::lround(v));
}

uint8_t clamp_u8(double v) {
    if (v <= 0.0) return 0;
    if (v >= 255.0) return 255;
    return static_cast<uint8_t>(std::lround(v));
}

double normalize_i16(int16_t v) {
    if (v < 0) {
        return static_cast<double>(v) / 32768.0;
    }
    return static_cast<double>(v) / 32767.0;
}

double apply_curve(double mag, ResponseCurve curve) {
    mag = std::clamp(mag, 0.0, 1.0);
    switch (curve) {
        case ResponseCurve::Precision:
            return std::pow(mag, 1.8);
        case ResponseCurve::Aggressive:
            return std::pow(mag, 0.65);
        case ResponseCurve::Linear:
        default:
            return mag;
    }
}

struct Vec2 {
    double x = 0.0;
    double y = 0.0;
};

Vec2 shape_stick(double raw_x, double raw_y, const AxisConfig& cfg) {
    if (cfg.invert_x) raw_x = -raw_x;
    if (cfg.invert_y) raw_y = -raw_y;

    const double dz = std::clamp(cfg.deadzone, 0, 95) / 100.0;
    const double mag = std::hypot(raw_x, raw_y);
    if (mag <= dz || mag < 1e-9) {
        return {0.0, 0.0};
    }

    const double norm = std::clamp((mag - dz) / (1.0 - dz), 0.0, 1.0);
    const double curved = apply_curve(norm, cfg.curve);
    const double sens = std::clamp(cfg.sensitivity, 1, 300) / 100.0;
    const double scaled = std::clamp(curved * sens, 0.0, 1.0);

    const double ux = raw_x / mag;
    const double uy = raw_y / mag;
    return {ux * scaled, uy * scaled};
}

double shape_trigger(int16_t raw_val, const AxisConfig& cfg) {
    const double v = std::clamp(static_cast<double>(raw_val) / 32767.0, 0.0, 1.0);
    const double dz = std::clamp(cfg.deadzone, 0, 95) / 100.0;
    if (v <= dz || dz >= 1.0) {
        return 0.0;
    }
    const double norm = std::clamp((v - dz) / (1.0 - dz), 0.0, 1.0);
    const double curved = apply_curve(norm, cfg.curve);
    const double sens = std::clamp(cfg.sensitivity, 1, 300) / 100.0;
    return std::clamp(curved * sens, 0.0, 1.0);
}

void merge_stick(double& acc_x, double& acc_y, const Vec2& v) {
    acc_x = std::clamp(acc_x + v.x, -1.0, 1.0);
    acc_y = std::clamp(acc_y + v.y, -1.0, 1.0);
}

std::array<bool, 4> cardinal_directions(const Vec2& v) {
    return {{
        v.y < 0.0 && -v.y >= std::abs(v.x) * 0.5,
        v.y > 0.0 &&  v.y >= std::abs(v.x) * 0.5,
        v.x < 0.0 && -v.x >= std::abs(v.y) * 0.5,
        v.x > 0.0 &&  v.x >= std::abs(v.y) * 0.5,
    }};
}

std::optional<uint64_t> earlier_ms(std::optional<uint64_t> a, std::optional<uint64_t> b) {
    if (!b.has_value()) return a;
    if (!a.has_value() || *b < *a) return b;
    return a;
}

bool trigger_crossed(int16_t raw_val, int percent, bool was_down) {
    if (percent <= 0) {
        return false;
    }
    const int eff = was_down ? std::max(1, percent - 3) : percent;
    return static_cast<int64_t>(std::max<int16_t>(0, raw_val)) * 100 >=
           static_cast<int64_t>(eff) * 32767;
}

}  // namespace

std::vector<uint8_t> DesktopReport::active_vks() const {
    std::vector<uint8_t> out;
    for (std::size_t word = 0; word < keys.size(); ++word) {
        uint64_t bits = keys[word];
        while (bits != 0) {
            const int bit = std::countr_zero(bits);
            out.push_back(static_cast<uint8_t>(word * 64 + static_cast<std::size_t>(bit)));
            bits &= (bits - 1);
        }
    }
    return out;
}

std::vector<std::string> collect_report_output_labels(const XboxReport& xbox,
                                                      const DesktopReport& desktop) {
    std::vector<std::string> outputs;
    for (const auto& info : all_xbox_outputs()) {
        const uint16_t bit = xbox_output_button_bit(info.id);
        if (bit != 0 && (xbox.buttons & bit) != 0) {
            outputs.emplace_back(info.label);
        }
    }
    if (xbox.left_trigger > 0) {
        outputs.emplace_back("Xbox LT");
    }
    if (xbox.right_trigger > 0) {
        outputs.emplace_back("Xbox RT");
    }
    if (xbox.left_x != 0 || xbox.left_y != 0) {
        outputs.emplace_back("Xbox Left Stick");
    }
    if (xbox.right_x != 0 || xbox.right_y != 0) {
        outputs.emplace_back("Xbox Right Stick");
    }
    for (const uint8_t vk : desktop.active_vks()) {
        const std::string id = "key-" + std::to_string(static_cast<unsigned int>(vk));
        outputs.emplace_back(output_action_label(id));
    }
    struct MouseLabel {
        uint8_t bit;
        const char* id;
    };
    constexpr MouseLabel kMouseLabels[] = {
        {kMouseBitLeft, "mouse-left"},
        {kMouseBitRight, "mouse-right"},
        {kMouseBitMiddle, "mouse-middle"},
        {kMouseBitBack, "mouse-back"},
        {kMouseBitForward, "mouse-forward"},
        {kMouseBitWheelUp, "wheel-up"},
        {kMouseBitWheelDown, "wheel-down"},
    };
    for (const auto& m : kMouseLabels) {
        if ((desktop.mouse_buttons & m.bit) != 0) {
            outputs.emplace_back(output_action_label(m.id));
        }
    }
    if (desktop.mouse_dx != 0 || desktop.mouse_dy != 0) {
        outputs.emplace_back("Mouse movement");
    }
    if (desktop.open_editor) {
        outputs.emplace_back("Open PadRelay editor");
    }
    return outputs;
}

MappingEngine::MappingEngine(Profile profile) : profile_(std::move(profile)) {
    profile_.sanitize();
    compile();
    reset_state();
}

void MappingEngine::set_profile(Profile profile) {
    profile_ = std::move(profile);
    profile_.sanitize();
    compile();
    reset_state();
}

void MappingEngine::reset_state() {
    for (auto& sw : switches_) {
        sw.armed = false;
        sw.has_due = false;
        sw.due_ms = 0;
        sw.has_activated = false;
        sw.activated_ms = 0;
    }
    consumed_ = 0;
    latch_set_ = 0;
    active_set_ = 0;
    held_ = 0;
    short_pulses_ = 0;
    pulse_end_ms_.fill(0);
    raw_axes_.fill(0);
    deep_.fill(false);
    pads_.fill(PadRuntime{});
    restoring_ = false;
    editor_requested_ = false;
    mouse_delta_x_ = 0.0;
    mouse_delta_y_ = 0.0;
    prev_mouse_buttons_ = 0;
    has_stick_time_ = false;
    stick_time_ms_ = 0;
    has_prev_gyro_ = false;
    prev_gyro_ts_ns_ = 0;
    active_rapid_mask_ = 0;
    active_rapid_hz_ = 0;
    rapid_pulse_count_ = 0;
    next_wakeup_ms_ = std::nullopt;
    last_report_ = MappingReport{};

    switch_to(0, 0, true);
}

bool MappingEngine::uses_gyro() const {
    for (const auto& layout : layouts_) {
        if (layout.axes[static_cast<std::size_t>(AxisSource::Gyro)].target != AxisTarget::Off) {
            return true;
        }
    }
    return false;
}

bool MappingEngine::uses_desktop_output() const {
    auto is_desktop_action = [](const CompiledAction& a) {
        return a.kind == OutputKind::Key || a.kind == OutputKind::MouseButton;
    };
    for (const auto& layout : layouts_) {
        for (const auto& b : layout.buttons) {
            if (is_desktop_action(b.primary) || is_desktop_action(b.secondary)) {
                return true;
            }
        }
        for (const auto& ax : layout.axes) {
            if (ax.target == AxisTarget::Mouse) {
                return true;
            }
        }
    }
    return false;
}

MappingEngine::CompiledAction MappingEngine::compile_action(std::string_view id) {
    CompiledAction act{};
    if (const auto info = parse_output_action(id)) {
        act.kind = info->kind;
        act.code = info->code;
        act.xbox = info->xbox;
    }
    return act;
}

MappingEngine::CompiledLayout MappingEngine::compile_single_layout(
    const std::array<ButtonBinding, kButtonSourceCount>& btns,
    const std::array<AxisConfig, kAxisSourceCount>& axes) {
    CompiledLayout out{};
    out.axes = axes;

    for (std::size_t i = 0; i < kButtonSourceCount; ++i) {
        const ButtonBinding& src_b = btns[i];
        CompiledButton cb{};
        cb.primary = compile_action(src_b.output_id());
        const std::string sec_id = src_b.also_id();
        if (!sec_id.empty()) {
            cb.secondary = compile_action(sec_id);
        }
        cb.mode = src_b.mode;
        cb.rate_hz = std::clamp(src_b.rate_hz, kMinRapidRate, kMaxRapidRate);
        if (button_mode_is_rapid(cb.mode)) {
            cb.half_period_ms = std::max<uint64_t>(1, 500ULL / static_cast<uint64_t>(cb.rate_hz));
        }
        if (button_mode_uses_delay(cb.mode)) {
            cb.delay_ms = static_cast<uint64_t>(src_b.effective_delay_ms());
        }
        out.buttons[i] = cb;
    }

    auto sends_trigger = [](const CompiledAction& a, AxisTarget target) {
        return a.kind == OutputKind::XboxTrigger &&
               ((target == AxisTarget::LeftTrigger && a.code == 0) ||
                (target == AxisTarget::RightTrigger && a.code == 1));
    };
    for (int side = 0; side < 2; ++side) {
        const AxisTarget target =
            out.axes[static_cast<std::size_t>(AxisSource::LeftTrigger) + static_cast<std::size_t>(side)].target;
        for (ButtonSource stage_src : kTriggerStageSources[static_cast<std::size_t>(side)]) {
            auto& cb = out.buttons[static_cast<std::size_t>(stage_src)];
            cb.repeats_axis = cb.half_period_ms > 0 &&
                              (sends_trigger(cb.primary, target) || sends_trigger(cb.secondary, target));
        }
    }
    return out;
}

void MappingEngine::compile() {
    layouts_.clear();
    layouts_.reserve(1 + profile_.sets.size());

    layouts_.push_back(compile_single_layout(profile_.buttons, profile_.axes));

    switches_.clear();
    switches_.reserve(profile_.sets.size());
    modifier_mask_ = 0;

    for (const auto& set : profile_.sets) {
        auto layer_btns = profile_.buttons;
        auto layer_axes = profile_.axes;
        for (const auto& [src, binding] : set.buttons) {
            layer_btns[static_cast<std::size_t>(src)] = binding;
        }
        for (const auto& [src, ax] : set.axes) {
            layer_axes[static_cast<std::size_t>(src)] = ax;
        }
        layouts_.push_back(compile_single_layout(layer_btns, layer_axes));

        SetSwitch sw{};
        sw.mask = 1ULL << static_cast<std::size_t>(set.trigger);
        if (set.second.has_value()) {
            sw.mask |= (1ULL << static_cast<std::size_t>(*set.second));
        }
        sw.delay_ms = static_cast<uint64_t>(std::clamp(set.hold_ms, 0, kMaxHoldMs));
        sw.latch = set.toggle;
        modifier_mask_ |= sw.mask;
        switches_.push_back(sw);
    }
}

uint64_t MappingEngine::held_stick_directions(const CompiledLayout& next_layout) const {
    uint64_t mask = 0;
    for (int side = 0; side < 2; ++side) {
        const auto ax_idx = static_cast<std::size_t>(AxisSource::LeftStick) + static_cast<std::size_t>(side);
        if (current_axes_[ax_idx].target != AxisTarget::DPad ||
            next_layout.axes[ax_idx].target != AxisTarget::DPad) {
            continue;
        }
        const Vec2 v = shape_stick(normalize_i16(raw_axes_[static_cast<std::size_t>(side * 2)]),
                                   normalize_i16(raw_axes_[static_cast<std::size_t>(side * 2 + 1)]),
                                   next_layout.axes[ax_idx]);
        const auto dirs = cardinal_directions(v);
        for (std::size_t d = 0; d < 4; ++d) {
            const auto btn_idx = static_cast<std::size_t>(kStickDirSources[static_cast<std::size_t>(side)][d]);
            if (dirs[d] && buttons_[btn_idx].down) {
                mask |= (1ULL << btn_idx);
            }
        }
    }
    return mask;
}

void MappingEngine::switch_to(int next_set, uint64_t now_ms, bool initial) {
    const CompiledLayout& prev_layout = layouts_[static_cast<std::size_t>(active_set_)];
    const CompiledLayout& next_layout = layouts_[static_cast<std::size_t>(next_set)];
    const uint64_t carry_held = initial ? 0ULL : ((held_ & ~modifier_mask_) | held_stick_directions(next_layout));

    active_set_ = next_set;
    short_pulses_ = 0;

    for (std::size_t i = 0; i < kButtonSourceCount; ++i) {
        buttons_[i] = ButtonRuntime{};
        buttons_[i].cfg = next_layout.buttons[i];
    }
    current_axes_ = next_layout.axes;

    has_stick_time_ = false;
    has_prev_gyro_ = false;
    active_rapid_mask_ = 0;
    active_rapid_hz_ = 0;
    rapid_pulse_count_ = 0;

    if (initial) {
        return;
    }

    restoring_ = true;
    for (std::size_t i = 0; i < kButtonSourceCount; ++i) {
        if ((carry_held & (1ULL << i)) != 0) {
            drive(i, true, now_ms);
        }
    }
    for (int side = 0; side < 2; ++side) {
        const auto sidx = static_cast<std::size_t>(side);
        const auto soft = static_cast<std::size_t>(kTriggerStageSources[sidx][0]);
        const auto full = static_cast<std::size_t>(kTriggerStageSources[sidx][1]);
        const auto trig_ax = static_cast<std::size_t>(AxisSource::LeftTrigger) + sidx;
        const AxisConfig& old_ax = prev_layout.axes[trig_ax];
        const AxisConfig& new_ax = next_layout.axes[trig_ax];
        if (old_ax.threshold != new_ax.threshold ||
            old_ax.effective_soft_threshold() != new_ax.effective_soft_threshold() ||
            !(prev_layout.buttons[soft] == next_layout.buttons[soft]) ||
            !(prev_layout.buttons[full] == next_layout.buttons[full])) {
            deep_[sidx] = false;
        }
        update_trigger(side, raw_axes_[4 + sidx], now_ms);

        TouchpadInput pad_in{};
        pad_in.touching = pads_[sidx].touching;
        pad_in.x = static_cast<float>(pads_[sidx].x * 0.5 + 0.5);
        pad_in.y = static_cast<float>(pads_[sidx].y * 0.5 + 0.5);
        update_pad(side, pad_in, now_ms);
    }
    restoring_ = false;
}

void MappingEngine::add_rapid_pulses(uint64_t count) {
    if (count == 0) return;
    const uint64_t max_int = static_cast<uint64_t>(std::numeric_limits<int>::max());
    const uint64_t next = static_cast<uint64_t>(rapid_pulse_count_) + count;
    rapid_pulse_count_ = static_cast<int>(std::min(next, max_int));
}

void MappingEngine::drive(std::size_t idx, bool down, uint64_t now_ms) {
    ButtonRuntime& b = buttons_[idx];
    if (down == b.down) {
        return;
    }
    b.down = down;
    if (b.cfg.primary.kind == OutputKind::None) {
        return;
    }

    if (b.cfg.primary.kind == OutputKind::Editor) {
        if (restoring_) {
            return;
        }
        if (down) {
            editor_requested_ = true;
        }
    }

    if (restoring_ && b.cfg.mode != ButtonMode::Held && b.cfg.mode != ButtonMode::Rapid) {
        return;
    }

    switch (b.cfg.mode) {
        case ButtonMode::Press:
        case ButtonMode::Release:
        case ButtonMode::PressRelease:
            if (b.cfg.mode == ButtonMode::PressRelease ||
                (b.cfg.mode == ButtonMode::Press) == down) {
                b.pressed = true;
                b.has_next = true;
                b.next_ms = now_ms + kShortPulseDurationMs;
            }
            return;

        case ButtonMode::Double:
            if (down) {
                const uint64_t width =
                    std::min<uint64_t>(kShortPulseDurationMs, std::max<uint64_t>(1, b.cfg.delay_ms / 2));
                b.pulse = 1;
                b.pressed = true;
                b.has_next = true;
                b.next_ms = now_ms + width;
            }
            return;

        case ButtonMode::Tap:
            if (down) {
                b.has_started = true;
                b.started_ms = now_ms;
                return;
            }
            if (b.has_started && (now_ms - b.started_ms) <= b.cfg.delay_ms) {
                b.pressed = true;
                b.has_next = true;
                b.next_ms = now_ms + kShortPulseDurationMs;
            }
            b.has_started = false;
            return;

        case ButtonMode::Long:
            b.pressed = false;
            b.has_next = false;
            if (down) {
                b.has_next = true;
                b.next_ms = now_ms + b.cfg.delay_ms;
            }
            return;

        case ButtonMode::Held:
        case ButtonMode::Rapid:
            b.active = down;
            break;

        case ButtonMode::Toggle:
        case ButtonMode::RapidToggle:
            if (!down) {
                return;
            }
            b.active = !b.active;
            break;

        default:
            b.active = down;
            break;
    }

    b.pressed = b.active;
    b.has_next = false;
    if (b.active && b.cfg.half_period_ms > 0) {
        b.has_next = true;
        b.next_ms = now_ms + b.cfg.half_period_ms;
        add_rapid_pulses(1);
    }
}

void MappingEngine::handle_modifier(std::size_t idx, uint64_t bit, bool down, uint64_t now_ms) {
    // Process any timer expiration that arrived on or before this edge
    update_switches(now_ms);

    if (down) {
        held_ |= bit;
        consumed_ &= ~bit;
        if ((short_pulses_ & bit) != 0) {
            drive(idx, false, now_ms);
            short_pulses_ &= ~bit;
        }
    } else {
        held_ &= ~bit;
    }

    for (auto& s : switches_) {
        if ((s.mask & bit) == 0) {
            continue;
        }
        if (!down) {
            s.armed = false;
            s.has_due = false;
            s.has_activated = false;
        } else if ((held_ & s.mask) == s.mask) {
            s.armed = true;
            s.has_due = true;
            s.due_ms = now_ms + s.delay_ms;
        }
    }

    update_switches(now_ms);

    if (!down && (consumed_ & bit) == 0) {
        // Short press that did not activate any action set acts as a 45ms tap of its binding
        drive(idx, true, now_ms);
        short_pulses_ |= bit;
        pulse_end_ms_[idx] = now_ms + kModifierTapPulseDurationMs;
    }
}

std::optional<uint64_t> MappingEngine::update_switches(uint64_t now_ms) {
    if (switches_.empty()) {
        return std::nullopt;
    }

    std::optional<uint64_t> next;
    uint64_t latest_activated = 0;
    bool has_held_set = false;
    int chosen_set = 0;

    for (std::size_t j = 0; j < switches_.size(); ++j) {
        SetSwitch& s = switches_[j];
        if (!s.armed) {
            continue;
        }
        if (s.has_due) {
            if (now_ms < s.due_ms) {
                next = earlier_ms(next, s.due_ms);
                continue;
            }
            // An overlapping two-button chord supersedes a pending delayed/latching single hold
            if (std::popcount(s.mask) == 1 && (s.latch || s.delay_ms > 0)) {
                bool superseded = false;
                for (std::size_t k = 0; k < switches_.size(); ++k) {
                    const SetSwitch& other = switches_[k];
                    if (other.armed && other.mask != s.mask && (other.mask & s.mask) != 0) {
                        superseded = true;
                        break;
                    }
                }
                if (superseded) {
                    s.armed = false;
                    s.has_due = false;
                    continue;
                }
            }
            s.has_activated = true;
            s.activated_ms = s.due_ms;
            s.has_due = false;
            consumed_ |= s.mask;
            if (s.latch) {
                const int target = static_cast<int>(j + 1);
                latch_set_ = (latch_set_ == target) ? 0 : target;
            }
        }
        if (!s.latch && s.has_activated) {
            const bool wins = !has_held_set ||
                              s.activated_ms > latest_activated ||
                              (s.activated_ms == latest_activated &&
                               std::popcount(s.mask) >=
                                   std::popcount(switches_[static_cast<std::size_t>(chosen_set - 1)].mask));
            if (wins) {
                has_held_set = true;
                chosen_set = static_cast<int>(j + 1);
                latest_activated = s.activated_ms;
            }
        }
    }

    if (!has_held_set) {
        chosen_set = latch_set_;
    }
    if (chosen_set != active_set_) {
        switch_to(chosen_set, now_ms, false);
    }

    uint64_t pulses = short_pulses_;
    while (pulses != 0) {
        const auto idx = static_cast<std::size_t>(std::countr_zero(pulses));
        pulses &= (pulses - 1);
        if (now_ms < pulse_end_ms_[idx]) {
            next = earlier_ms(next, pulse_end_ms_[idx]);
            continue;
        }
        drive(idx, false, now_ms);
        short_pulses_ &= ~(1ULL << idx);
    }

    return next;
}

void MappingEngine::set_button(ButtonSource src, bool down, uint64_t now_ms) {
    const auto idx = static_cast<std::size_t>(src);
    const uint64_t bit = 1ULL << idx;
    if (((held_ & bit) != 0) == down) {
        return;
    }
    if ((modifier_mask_ & bit) != 0) {
        handle_modifier(idx, bit, down, now_ms);
        return;
    }
    if (down) {
        held_ |= bit;
    } else {
        held_ &= ~bit;
    }
    drive(idx, down, now_ms);

    // Re-evaluate click-d-pad directions immediately when a trackpad click changes
    for (int side = 0; side < 2; ++side) {
        if (src == kPadClickSources[static_cast<std::size_t>(side)]) {
            const auto ax_idx = static_cast<std::size_t>(AxisSource::LeftPad) + static_cast<std::size_t>(side);
            if (current_axes_[ax_idx].target == AxisTarget::ClickDPad) {
                const auto sidx = static_cast<std::size_t>(side);
                TouchpadInput pad_in{};
                pad_in.touching = pads_[sidx].touching;
                pad_in.x = static_cast<float>(pads_[sidx].x * 0.5 + 0.5);
                pad_in.y = static_cast<float>(pads_[sidx].y * 0.5 + 0.5);
                update_pad(side, pad_in, now_ms);
            }
        }
    }
}

void MappingEngine::update_trigger(int side, int16_t raw_value, uint64_t now_ms) {
    const auto sidx = static_cast<std::size_t>(side);
    raw_axes_[4 + sidx] = raw_value;
    const auto soft_src = kTriggerStageSources[sidx][0];
    const auto full_src = kTriggerStageSources[sidx][1];
    const auto soft = static_cast<std::size_t>(soft_src);
    const auto full = static_cast<std::size_t>(full_src);
    const auto trig_ax = static_cast<std::size_t>(AxisSource::LeftTrigger) + sidx;

    if (!restoring_ && (modifier_mask_ & ((1ULL << soft) | (1ULL << full))) != 0) {
        // Modifier triggers always use base thresholds to prevent oscillation on set entry
        const AxisConfig& base_ax = layouts_[0].axes[trig_ax];
        if ((modifier_mask_ & (1ULL << soft)) != 0) {
            const bool was = (held_ & (1ULL << soft)) != 0;
            set_button(soft_src, trigger_crossed(raw_value, base_ax.effective_soft_threshold(), was), now_ms);
        }
        if ((modifier_mask_ & (1ULL << full)) != 0) {
            const bool was = (held_ & (1ULL << full)) != 0;
            set_button(full_src, trigger_crossed(raw_value, base_ax.threshold, was), now_ms);
        }
    }

    const AxisConfig& a = current_axes_[trig_ax];
    const bool high = trigger_crossed(raw_value, a.threshold, buttons_[full].down);
    ButtonRuntime& lo = buttons_[soft];
    ButtonRuntime& hi = buttons_[full];

    if (lo.cfg.mode == ButtonMode::Held &&
        hi.cfg.mode == ButtonMode::Held &&
        lo.cfg.primary.kind != OutputKind::None &&
        lo.cfg.same_actions(hi.cfg) &&
        (modifier_mask_ & ((1ULL << soft) | (1ULL << full))) == 0) {
        deep_[sidx] = false;
        drive(soft, trigger_crossed(raw_value, a.effective_soft_threshold(), lo.down), now_ms);
        drive(full, high, now_ms);
        return;
    }

    const bool low = trigger_crossed(raw_value, a.effective_soft_threshold(), lo.down || deep_[sidx]);
    if (high) {
        if (!deep_[sidx]) {
            // Cancel a pending soft tap or long press without treating it as a release
            lo = ButtonRuntime{};
            lo.cfg = layouts_[static_cast<std::size_t>(active_set_)].buttons[soft];
        }
        deep_[sidx] = true;
    } else if (!low) {
        deep_[sidx] = false;
    }

    if ((modifier_mask_ & (1ULL << soft)) == 0) {
        drive(soft, low && !deep_[sidx], now_ms);
    }
    if ((modifier_mask_ & (1ULL << full)) == 0) {
        drive(full, high, now_ms);
    }
}

void MappingEngine::update_pad(int side, const TouchpadInput& pad_in, uint64_t now_ms) {
    const auto sidx = static_cast<std::size_t>(side);
    const auto touch_src = kPadTouchSources[sidx];
    const auto touch_idx = static_cast<std::size_t>(touch_src);
    const auto ax_idx = static_cast<std::size_t>(AxisSource::LeftPad) + sidx;

    if ((modifier_mask_ & (1ULL << touch_idx)) != 0) {
        if (!restoring_) {
            set_button(touch_src, pad_in.touching, now_ms);
        }
    } else {
        drive(touch_idx, pad_in.touching, now_ms);
    }

    const AxisConfig& cfg = current_axes_[ax_idx];
    const double pos_x = (static_cast<double>(pad_in.x) - 0.5) * 2.0;
    const double pos_y = (static_cast<double>(pad_in.y) - 0.5) * 2.0;

    if (cfg.target == AxisTarget::DPad || cfg.target == AxisTarget::ClickDPad) {
        const auto click_idx = static_cast<std::size_t>(kPadClickSources[sidx]);
        const bool clicked = (held_ & (1ULL << click_idx)) != 0;
        const bool active = pad_in.touching && (cfg.target == AxisTarget::DPad || clicked);

        double px = pos_x;
        double py = pos_y;
        if (cfg.invert_x) px = -px;
        if (cfg.invert_y) py = -py;
        const double th = std::clamp(cfg.threshold, 1, 100) / 100.0;
        const double dz = std::clamp(cfg.deadzone, 0, 95) / 100.0;
        const double min_mag = std::max(dz, th);
        const bool beyond = active && std::hypot(px, py) >= min_mag;
        const auto dirs = beyond ? cardinal_directions(Vec2{px, py}) : std::array<bool, 4>{{false, false, false, false}};
        for (std::size_t d = 0; d < 4; ++d) {
            drive(static_cast<std::size_t>(kPadDirSources[sidx][d]), dirs[d], now_ms);
        }
    } else {
        for (std::size_t d = 0; d < 4; ++d) {
            drive(static_cast<std::size_t>(kPadDirSources[sidx][d]), false, now_ms);
        }
    }

    if (cfg.target == AxisTarget::Mouse && pad_in.touching && pads_[sidx].touching && !restoring_) {
        const Vec2 before = shape_stick(pads_[sidx].x, pads_[sidx].y, cfg);
        const Vec2 after = shape_stick(pos_x, pos_y, cfg);
        mouse_delta_x_ += (after.x - before.x) * 400.0;
        mouse_delta_y_ += (after.y - before.y) * 400.0;
    }

    pads_[sidx].touching = pad_in.touching;
    pads_[sidx].x = pos_x;
    pads_[sidx].y = pos_y;
}

bool MappingEngine::is_gyro_active() const {
    const AxisConfig& cfg = current_axes_[static_cast<std::size_t>(AxisSource::Gyro)];
    if (cfg.target == AxisTarget::Off) {
        return false;
    }
    if (cfg.activation.empty() || cfg.activation == "always") {
        return true;
    }
    if (const auto act_src = parse_button_source(cfg.activation)) {
        const auto idx = static_cast<std::size_t>(*act_src);
        const uint64_t bit = 1ULL << idx;
        if ((modifier_mask_ & bit) != 0) {
            return (held_ & bit) != 0;
        }
        return buttons_[idx].down;
    }
    return false;
}

XboxReport MappingEngine::update(const RawControllerFrame& frame, uint64_t now_ms) {
    return update_full(frame, now_ms).xbox;
}

MappingReport MappingEngine::update_full(const RawControllerFrame& frame, uint64_t now_ms) {
    // 1. Advance any pending switch delays / short pulses due at now_ms before processing new edges
    update_switches(now_ms);

    // 2. Store raw stick axes before any layer switch restoration reads them
    raw_axes_[0] = frame.left_x;
    raw_axes_[1] = frame.left_y;
    raw_axes_[2] = frame.right_x;
    raw_axes_[3] = frame.right_y;

    // 3. Batch-handle simultaneous newly-pressed modifier buttons so two-button chords
    //    pressed in the exact same frame arm together without premature single-latch toggles
    const std::size_t phys_end = static_cast<std::size_t>(ButtonSource::LPadClick);
    auto desired_direct_button = [&](ButtonSource src) -> bool {
        return frame.buttons[static_cast<std::size_t>(src)];
    };

    std::vector<ButtonSource> direct_sources;
    direct_sources.reserve(phys_end + 1 + kCapTouchSources.size());
    for (std::size_t i = 0; i <= phys_end; ++i) {
        direct_sources.push_back(static_cast<ButtonSource>(i));
    }
    for (ButtonSource cap : kCapTouchSources) {
        direct_sources.push_back(cap);
    }

    // First process modifier releases and non-modifier changes, collecting simultaneous modifier presses
    std::vector<ButtonSource> rising_modifiers;
    for (ButtonSource src : direct_sources) {
        const auto idx = static_cast<std::size_t>(src);
        const uint64_t bit = 1ULL << idx;
        const bool down = desired_direct_button(src);
        const bool was_down = (held_ & bit) != 0;
        if (down == was_down) {
            continue;
        }
        if ((modifier_mask_ & bit) != 0 && down) {
            rising_modifiers.push_back(src);
        } else {
            set_button(src, down, now_ms);
        }
    }

    if (!rising_modifiers.empty()) {
        for (ButtonSource src : rising_modifiers) {
            const auto idx = static_cast<std::size_t>(src);
            const uint64_t bit = 1ULL << idx;
            held_ |= bit;
            consumed_ &= ~bit;
            if ((short_pulses_ & bit) != 0) {
                drive(idx, false, now_ms);
                short_pulses_ &= ~bit;
            }
        }
        for (ButtonSource src : rising_modifiers) {
            const uint64_t bit = 1ULL << static_cast<std::size_t>(src);
            for (auto& s : switches_) {
                if ((s.mask & bit) != 0 && (held_ & s.mask) == s.mask && !s.armed) {
                    s.armed = true;
                    s.has_due = true;
                    s.due_ms = now_ms + s.delay_ms;
                }
            }
        }
    }

    // 4. Update triggers and trackpads (may also update trigger/touch modifiers)
    update_trigger(0, frame.left_trigger, now_ms);
    update_trigger(1, frame.right_trigger, now_ms);
    update_pad(0, frame.left_pad, now_ms);
    update_pad(1, frame.right_pad, now_ms);

    std::optional<uint64_t> next = update_switches(now_ms);

    // 5. Evaluate sticks (routing to sticks, directional D-pad buttons, or mouse motion)
    double ls_x = 0.0, ls_y = 0.0;
    double rs_x = 0.0, rs_y = 0.0;
    bool stick_moving = false;

    auto add_stick = [&](AxisTarget target, const Vec2& v) {
        if (target == AxisTarget::LeftStick) {
            merge_stick(ls_x, ls_y, v);
        } else if (target == AxisTarget::RightStick) {
            merge_stick(rs_x, rs_y, v);
        }
    };

    for (int side = 0; side < 2; ++side) {
        const auto sidx = static_cast<std::size_t>(side);
        const AxisConfig& cfg = current_axes_[static_cast<std::size_t>(AxisSource::LeftStick) + sidx];
        if (cfg.target == AxisTarget::Off) {
            for (std::size_t d = 0; d < 4; ++d) {
                drive(static_cast<std::size_t>(kStickDirSources[sidx][d]), false, now_ms);
            }
            continue;
        }
        const Vec2 v = shape_stick(normalize_i16(raw_axes_[sidx * 2]),
                                   normalize_i16(raw_axes_[sidx * 2 + 1]),
                                   cfg);
        if (cfg.target == AxisTarget::DPad) {
            const auto dirs = cardinal_directions(v);
            for (std::size_t d = 0; d < 4; ++d) {
                drive(static_cast<std::size_t>(kStickDirSources[sidx][d]), dirs[d], now_ms);
            }
        } else {
            for (std::size_t d = 0; d < 4; ++d) {
                drive(static_cast<std::size_t>(kStickDirSources[sidx][d]), false, now_ms);
            }
            if (cfg.target == AxisTarget::Mouse) {
                if (v.x != 0.0 || v.y != 0.0) {
                    stick_moving = true;
                    if (has_stick_time_ && now_ms > stick_time_ms_) {
                        const double dt_sec =
                            std::min(static_cast<double>(now_ms - stick_time_ms_) / 1000.0, 0.04);
                        mouse_delta_x_ += v.x * (dt_sec * 1000.0);
                        mouse_delta_y_ += v.y * (dt_sec * 1000.0);
                    }
                }
            } else {
                add_stick(cfg.target, v);
            }
        }
    }

    if (stick_moving) {
        has_stick_time_ = true;
        stick_time_ms_ = now_ms;
        next = earlier_ms(next, now_ms + kStickMouseTickMs);
    } else {
        has_stick_time_ = false;
    }

    // 6. Advance button timers, update rapid telemetry, and accumulate digital/desktop outputs
    MappingReport report{};
    bool force_lt = false;
    bool force_rt = false;

    auto apply_action = [&](const CompiledAction& act) {
        switch (act.kind) {
            case OutputKind::XboxButton:
                report.xbox.buttons |= static_cast<uint16_t>(act.code);
                break;
            case OutputKind::XboxTrigger:
                if (act.code == 0) {
                    force_lt = true;
                } else {
                    force_rt = true;
                }
                break;
            case OutputKind::Key:
                if (act.code < 256) {
                    report.desktop.set_key(static_cast<uint8_t>(act.code), true);
                }
                break;
            case OutputKind::MouseButton:
                if (act.code < 8) {
                    report.desktop.mouse_buttons |= static_cast<uint8_t>(1u << act.code);
                }
                break;
            case OutputKind::Editor:
                report.desktop.open_editor = true;
                break;
            case OutputKind::None:
            default:
                break;
        }
    };

    uint64_t rapid_mask = 0;
    int max_rapid_hz = 0;

    for (std::size_t i = 0; i < kButtonSourceCount; ++i) {
        ButtonRuntime& b = buttons_[i];
        while (b.has_next && now_ms >= b.next_ms) {
            switch (b.cfg.mode) {
                case ButtonMode::Double: {
                    const uint64_t width =
                        std::min<uint64_t>(kShortPulseDurationMs, std::max<uint64_t>(1, b.cfg.delay_ms / 2));
                    if (b.pulse == 1) {
                        b.pressed = false;
                        const uint64_t gap = (b.cfg.delay_ms > width) ? (b.cfg.delay_ms - width) : 1;
                        b.next_ms += gap;
                        b.pulse = 2;
                    } else if (b.pulse == 2) {
                        b.pressed = true;
                        b.next_ms += width;
                        b.pulse = 3;
                    } else {
                        b.pressed = false;
                        b.has_next = false;
                        b.pulse = 4;
                    }
                    break;
                }

                case ButtonMode::Tap:
                case ButtonMode::Press:
                case ButtonMode::Release:
                case ButtonMode::PressRelease:
                    b.pressed = false;
                    b.has_next = false;
                    break;

                case ButtonMode::Long:
                    b.pressed = b.down;
                    b.has_next = false;
                    break;

                case ButtonMode::Rapid:
                case ButtonMode::RapidToggle: {
                    const uint64_t hp = std::max<uint64_t>(1, b.cfg.half_period_ms);
                    const uint64_t steps = ((now_ms - b.next_ms) / hp) + 1;
                    const uint64_t rising_edges = b.pressed ? (steps / 2) : ((steps + 1) / 2);
                    add_rapid_pulses(rising_edges);
                    if (steps % 2 != 0) {
                        b.pressed = !b.pressed;
                    }
                    b.next_ms += steps * hp;
                    break;
                }

                default:
                    b.has_next = false;
                    break;
            }
        }

        if (b.has_next) {
            next = earlier_ms(next, b.next_ms);
        }

        if (b.cfg.half_period_ms > 0 && b.active && b.cfg.primary.kind != OutputKind::None) {
            rapid_mask |= (1ULL << i);
            max_rapid_hz = std::max(max_rapid_hz, b.cfg.rate_hz);
        }

        if (b.pressed) {
            apply_action(b.cfg.primary);
            if (b.cfg.secondary.kind != OutputKind::None) {
                apply_action(b.cfg.secondary);
            }
        }
    }

    active_rapid_mask_ = rapid_mask;
    active_rapid_hz_ = max_rapid_hz;
    if (rapid_mask == 0) {
        rapid_pulse_count_ = 0;
    }

    // 7. Trackpads routed to analog sticks
    for (std::size_t side = 0; side < 2; ++side) {
        if (!pads_[side].touching) continue;
        const AxisConfig& cfg = current_axes_[static_cast<std::size_t>(AxisSource::LeftPad) + side];
        if (cfg.target == AxisTarget::LeftStick || cfg.target == AxisTarget::RightStick) {
            add_stick(cfg.target, shape_stick(pads_[side].x, pads_[side].y, cfg));
        }
    }

    // 8. Gyroscope routed to analog stick or mouse
    {
        const AxisConfig& cfg = current_axes_[static_cast<std::size_t>(AxisSource::Gyro)];
        if (is_gyro_active()) {
            constexpr double kFullScaleRadPerSec = 3.5;
            const double gx = -static_cast<double>(frame.gyro_y) / kFullScaleRadPerSec;  // yaw -> horizontal
            const double gy = -static_cast<double>(frame.gyro_x) / kFullScaleRadPerSec;  // pitch -> vertical
            const Vec2 motion = shape_stick(gx, gy, cfg);
            if (cfg.target == AxisTarget::Mouse) {
                const uint64_t ts_ns = (frame.gyro_timestamp_ns != 0)
                                           ? frame.gyro_timestamp_ns
                                           : (now_ms * 1000000ULL);
                if (has_prev_gyro_ && ts_ns > prev_gyro_ts_ns_) {
                    const uint64_t delta_ns = ts_ns - prev_gyro_ts_ns_;
                    if (delta_ns <= kMaxGyroDeltaNs) {
                        const double scale = 700.0 * (static_cast<double>(delta_ns) / 1e9);
                        mouse_delta_x_ += motion.x * scale;
                        mouse_delta_y_ += motion.y * scale;
                    }
                }
                has_prev_gyro_ = true;
                prev_gyro_ts_ns_ = ts_ns;
            } else {
                add_stick(cfg.target, motion);
                has_prev_gyro_ = false;
            }
        } else {
            has_prev_gyro_ = false;
        }
    }

    // 9. Analog triggers (suppressed when repeating own axis or consumed as active modifier)
    double lt_val = 0.0;
    double rt_val = 0.0;
    for (std::size_t side = 0; side < 2; ++side) {
        const AxisConfig& cfg = current_axes_[static_cast<std::size_t>(AxisSource::LeftTrigger) + side];
        const int16_t raw_trig = raw_axes_[4 + side];
        if (raw_trig <= 0 || cfg.target == AxisTarget::Off) {
            continue;
        }
        const auto soft = static_cast<std::size_t>(kTriggerStageSources[side][0]);
        const auto full = static_cast<std::size_t>(kTriggerStageSources[side][1]);
        if ((buttons_[soft].cfg.repeats_axis && buttons_[soft].active) ||
            (buttons_[full].cfg.repeats_axis && buttons_[full].active) ||
            ((held_ & consumed_ & ((1ULL << soft) | (1ULL << full))) != 0)) {
            continue;
        }
        const double val = shape_trigger(raw_trig, cfg);
        if (cfg.target == AxisTarget::LeftTrigger) {
            lt_val = std::max(lt_val, val);
        } else if (cfg.target == AxisTarget::RightTrigger) {
            rt_val = std::max(rt_val, val);
        }
    }

    // 10. Finalize Xbox and Desktop reports
    report.xbox.left_x = clamp_i16(ls_x * 32767.0);
    report.xbox.left_y = clamp_i16(ls_y * 32767.0);
    report.xbox.right_x = clamp_i16(rs_x * 32767.0);
    report.xbox.right_y = clamp_i16(rs_y * 32767.0);

    if (force_lt) lt_val = 1.0;
    if (force_rt) rt_val = 1.0;
    report.xbox.left_trigger = clamp_u8(lt_val * 255.0);
    report.xbox.right_trigger = clamp_u8(rt_val * 255.0);

    int hx = 0;
    if (report.xbox.buttons & kXboxBitLeft)  hx -= 1;
    if (report.xbox.buttons & kXboxBitRight) hx += 1;
    int hy = 0;
    if (report.xbox.buttons & kXboxBitUp)    hy -= 1;
    if (report.xbox.buttons & kXboxBitDown)  hy += 1;
    report.xbox.hat_x = static_cast<int8_t>(hx);
    report.xbox.hat_y = static_cast<int8_t>(hy);

    const uint8_t rising_mouse = static_cast<uint8_t>(report.desktop.mouse_buttons & ~prev_mouse_buttons_);
    int32_t wheel = 0;
    if (rising_mouse & kMouseBitWheelUp)   wheel += 1;
    if (rising_mouse & kMouseBitWheelDown) wheel -= 1;
    report.desktop.wheel_ticks = wheel;
    prev_mouse_buttons_ = report.desktop.mouse_buttons;

    report.desktop.mouse_dx = static_cast<int32_t>(mouse_delta_x_);
    report.desktop.mouse_dy = static_cast<int32_t>(mouse_delta_y_);

    next_wakeup_ms_ = next;
    last_report_ = report;
    return report;
}

MouseMotion MappingEngine::take_mouse_motion() {
    const auto dx = static_cast<int32_t>(mouse_delta_x_);
    const auto dy = static_cast<int32_t>(mouse_delta_y_);
    mouse_delta_x_ -= static_cast<double>(dx);
    mouse_delta_y_ -= static_cast<double>(dy);
    last_report_.desktop.mouse_dx = 0;
    last_report_.desktop.mouse_dy = 0;
    return MouseMotion{dx, dy};
}

bool MappingEngine::take_editor_requested() {
    const bool req = editor_requested_;
    editor_requested_ = false;
    return req;
}

std::optional<uint64_t> MappingEngine::next_wakeup_ms() const {
    return next_wakeup_ms_;
}

}  // namespace padrelay
