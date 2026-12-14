#include "mapping.hpp"

#include <algorithm>
#include <cmath>
#include <limits>

namespace padrelay {

namespace {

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

    const double dz = std::clamp(cfg.deadzone, 0, 50) / 100.0;
    const double mag = std::hypot(raw_x, raw_y);
    if (mag <= dz || mag < 1e-9) {
        return {0.0, 0.0};
    }

    const double norm = std::clamp((mag - dz) / (1.0 - dz), 0.0, 1.0);
    const double curved = apply_curve(norm, cfg.curve);
    const double sens = std::clamp(cfg.sensitivity, 25, 300) / 100.0;
    const double scaled = std::clamp(curved * sens, 0.0, 1.0);

    const double ux = raw_x / mag;
    const double uy = raw_y / mag;
    return {ux * scaled, uy * scaled};
}

double shape_trigger(int16_t raw_val, const AxisConfig& cfg) {
    const double v = std::clamp(static_cast<double>(raw_val) / 32767.0, 0.0, 1.0);
    const double dz = std::clamp(cfg.deadzone, 0, 50) / 100.0;
    if (v <= dz) {
        return 0.0;
    }
    const double norm = std::clamp((v - dz) / (1.0 - dz), 0.0, 1.0);
    const double curved = apply_curve(norm, cfg.curve);
    const double sens = std::clamp(cfg.sensitivity, 25, 300) / 100.0;
    return std::clamp(curved * sens, 0.0, 1.0);
}

void merge_stick(double& acc_x, double& acc_y, const Vec2& v) {
    acc_x = std::clamp(acc_x + v.x, -1.0, 1.0);
    acc_y = std::clamp(acc_y + v.y, -1.0, 1.0);
}

void apply_dpad_vector(uint16_t& buttons, double x, double y, double threshold) {
    if (x <= -threshold) buttons |= kXboxBitLeft;
    if (x >= threshold)  buttons |= kXboxBitRight;
    if (y <= -threshold) buttons |= kXboxBitUp;
    if (y >= threshold)  buttons |= kXboxBitDown;
}

}  // namespace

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
    active_set_ = 0;
    runtime_.fill(ButtonRuntime{});
    prev_set_trigger_.assign(profile_.sets.size(), false);
    latched_set_.assign(profile_.sets.size(), false);
}

bool MappingEngine::uses_gyro() const {
    for (const auto& layout : layouts_) {
        if (layout.axes[static_cast<std::size_t>(AxisSource::Gyro)].target != AxisTarget::Off) {
            return true;
        }
    }
    return false;
}

void MappingEngine::compile() {
    layouts_.clear();
    layouts_.reserve(1 + profile_.sets.size());

    CompiledLayout base;
    base.buttons = profile_.buttons;
    base.axes = profile_.axes;
    layouts_.push_back(base);

    for (const auto& set : profile_.sets) {
        CompiledLayout layer = base;
        for (const auto& [src, binding] : set.buttons) {
            layer.buttons[static_cast<std::size_t>(src)] = binding;
        }
        for (const auto& [src, ax] : set.axes) {
            layer.axes[static_cast<std::size_t>(src)] = ax;
        }
        layouts_.push_back(layer);
    }
}

bool MappingEngine::is_modifier_source(ButtonSource src) const {
    for (const auto& set : profile_.sets) {
        if (set.trigger == src) {
            return true;
        }
    }
    return false;
}

int MappingEngine::resolve_active_set(const std::array<bool, kButtonSourceCount>& raw_inputs) {
    int chosen = 0;
    for (std::size_t i = 0; i < profile_.sets.size(); ++i) {
        const auto& set = profile_.sets[i];
        const bool down = raw_inputs[static_cast<std::size_t>(set.trigger)];
        if (set.toggle) {
            if (down && !prev_set_trigger_[i]) {
                const bool next = !latched_set_[i];
                std::fill(latched_set_.begin(), latched_set_.end(), false);
                latched_set_[i] = next;
            }
            if (latched_set_[i]) {
                chosen = static_cast<int>(i + 1);
            }
        } else {
            if (down) {
                chosen = static_cast<int>(i + 1);
            }
        }
        prev_set_trigger_[i] = down;
    }
    return chosen;
}

XboxReport MappingEngine::update(const RawControllerFrame& frame, uint64_t now_ms) {
    // 1. Assemble full input array including synthetic trigger/trackpad buttons
    std::array<bool, kButtonSourceCount> raw = frame.buttons;

    const auto& base_axes = layouts_[static_cast<std::size_t>(active_set_)].axes;
    const double lt_thresh = base_axes[static_cast<std::size_t>(AxisSource::LeftTrigger)].threshold / 100.0;
    const double rt_thresh = base_axes[static_cast<std::size_t>(AxisSource::RightTrigger)].threshold / 100.0;
    raw[static_cast<std::size_t>(ButtonSource::LT)] =
        (static_cast<double>(frame.left_trigger) / 32767.0) >= lt_thresh;
    raw[static_cast<std::size_t>(ButtonSource::RT)] =
        (static_cast<double>(frame.right_trigger) / 32767.0) >= rt_thresh;

    raw[static_cast<std::size_t>(ButtonSource::LPadTouch)] = frame.left_pad.touching;
    raw[static_cast<std::size_t>(ButtonSource::RPadTouch)] = frame.right_pad.touching;

    // Derive trackpad directional inputs when configured as d-pad or click-d-pad
    auto update_pad_dirs = [&](const TouchpadInput& pad, bool clicked, AxisSource axis_src,
                               ButtonSource up_s, ButtonSource down_s,
                               ButtonSource left_s, ButtonSource right_s) {
        const auto& cfg = base_axes[static_cast<std::size_t>(axis_src)];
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

    // 2. Resolve action set transitions
    const int next_set = resolve_active_set(raw);
    if (next_set != active_set_) {
        active_set_ = next_set;
        // Clear rapid/toggle runtime edges cleanly while preserving prev_raw so
        // already-held buttons don't spuriously re-trigger toggles.
        for (std::size_t i = 0; i < kButtonSourceCount; ++i) {
            runtime_[i].toggle_on = false;
            runtime_[i].rapid_high = false;
            runtime_[i].next_edge_ms = 0;
        }
    }

    const CompiledLayout& layout = layouts_[static_cast<std::size_t>(active_set_)];
    XboxReport report{};
    bool force_lt = false;
    bool force_rt = false;

    // 3. Evaluate button bindings
    for (std::size_t i = 0; i < kButtonSourceCount; ++i) {
        const ButtonSource src = static_cast<ButtonSource>(i);
        const bool is_down = raw[i];
        ButtonRuntime& rt = runtime_[i];
        const bool rising = is_down && !rt.prev_raw;
        rt.prev_raw = is_down;

        // Action set modifier buttons are consumed unless explicitly bound inside that active set
        if (is_modifier_source(src)) {
            bool overridden_here = false;
            if (active_set_ > 0) {
                const auto& set_map = profile_.sets[static_cast<std::size_t>(active_set_ - 1)].buttons;
                overridden_here = (set_map.find(src) != set_map.end());
            }
            if (!overridden_here) {
                rt.rapid_high = false;
                rt.next_edge_ms = 0;
                continue;
            }
        }

        const ButtonBinding& b = layout.buttons[i];
        if (b.output == XboxOutput::None) {
            rt.rapid_high = false;
            rt.next_edge_ms = 0;
            continue;
        }

        bool active = false;
        switch (b.mode) {
            case ButtonMode::Held:
                active = is_down;
                rt.rapid_high = false;
                rt.next_edge_ms = 0;
                break;

            case ButtonMode::Toggle:
                if (rising) {
                    rt.toggle_on = !rt.toggle_on;
                }
                active = rt.toggle_on;
                rt.rapid_high = false;
                rt.next_edge_ms = 0;
                break;

            case ButtonMode::Rapid: {
                const int hz = std::clamp(b.rate_hz, kMinRapidRate, kMaxRapidRate);
                const uint64_t half_period_ms = std::max<uint64_t>(1, 500ULL / static_cast<uint64_t>(hz));
                if (!is_down) {
                    rt.rapid_high = false;
                    rt.next_edge_ms = 0;
                    active = false;
                } else {
                    if (rising || rt.next_edge_ms == 0) {
                        rt.rapid_high = true;
                        rt.next_edge_ms = now_ms + half_period_ms;
                    } else if (now_ms >= rt.next_edge_ms) {
                        const uint64_t elapsed = now_ms - rt.next_edge_ms;
                        const uint64_t toggles = (elapsed / half_period_ms) + 1;
                        if (toggles % 2 == 1) {
                            rt.rapid_high = !rt.rapid_high;
                        }
                        rt.next_edge_ms += toggles * half_period_ms;
                    }
                    active = rt.rapid_high;
                }
                break;
            }

            default:
                active = is_down;
                break;
        }

        if (active) {
            if (b.output == XboxOutput::LT) {
                force_lt = true;
            } else if (b.output == XboxOutput::RT) {
                force_rt = true;
            } else {
                report.buttons |= xbox_output_button_bit(b.output);
            }
        }
    }

    // 4. Evaluate analog sticks, triggers, trackpads, and gyro
    double ls_x = 0.0, ls_y = 0.0;
    double rs_x = 0.0, rs_y = 0.0;
    double lt_val = 0.0, rt_val = 0.0;

    auto route_2d = [&](const Vec2& v, const AxisConfig& cfg) {
        switch (cfg.target) {
            case AxisTarget::LeftStick:
                merge_stick(ls_x, ls_y, v);
                break;
            case AxisTarget::RightStick:
                merge_stick(rs_x, rs_y, v);
                break;
            case AxisTarget::DPad:
                apply_dpad_vector(report.buttons, v.x, v.y, std::clamp(cfg.threshold, 10, 95) / 100.0);
                break;
            default:
                break;
        }
    };

    // Left stick
    {
        const auto& cfg = layout.axes[static_cast<std::size_t>(AxisSource::LeftStick)];
        if (cfg.target != AxisTarget::Off) {
            const Vec2 v = shape_stick(static_cast<double>(frame.left_x) / 32768.0,
                                       static_cast<double>(frame.left_y) / 32768.0, cfg);
            route_2d(v, cfg);
        }
    }

    // Right stick
    {
        const auto& cfg = layout.axes[static_cast<std::size_t>(AxisSource::RightStick)];
        if (cfg.target != AxisTarget::Off) {
            const Vec2 v = shape_stick(static_cast<double>(frame.right_x) / 32768.0,
                                       static_cast<double>(frame.right_y) / 32768.0, cfg);
            route_2d(v, cfg);
        }
    }

    // Triggers
    auto route_trigger = [&](int16_t raw_trig, AxisSource src) {
        const auto& cfg = layout.axes[static_cast<std::size_t>(src)];
        if (cfg.target == AxisTarget::Off) return;
        const double val = shape_trigger(raw_trig, cfg);
        if (cfg.target == AxisTarget::LeftTrigger) {
            lt_val = std::max(lt_val, val);
        } else if (cfg.target == AxisTarget::RightTrigger) {
            rt_val = std::max(rt_val, val);
        }
    };
    route_trigger(frame.left_trigger, AxisSource::LeftTrigger);
    route_trigger(frame.right_trigger, AxisSource::RightTrigger);

    // Trackpads as analog sticks (D-pad mode is already handled via synthetic buttons above)
    auto route_pad_analog = [&](const TouchpadInput& pad, AxisSource src) {
        const auto& cfg = layout.axes[static_cast<std::size_t>(src)];
        if (!pad.touching) return;
        if (cfg.target != AxisTarget::LeftStick && cfg.target != AxisTarget::RightStick) return;
        const double rx = (static_cast<double>(pad.x) - 0.5) * 2.0;
        const double ry = (static_cast<double>(pad.y) - 0.5) * 2.0;
        const Vec2 v = shape_stick(rx, ry, cfg);
        route_2d(v, cfg);
    };
    route_pad_analog(frame.left_pad, AxisSource::LeftPad);
    route_pad_analog(frame.right_pad, AxisSource::RightPad);

    // Gyro to stick
    {
        const auto& cfg = layout.axes[static_cast<std::size_t>(AxisSource::Gyro)];
        if (cfg.target == AxisTarget::LeftStick || cfg.target == AxisTarget::RightStick) {
            bool active = false;
            if (cfg.activation.empty() || cfg.activation == "always") {
                active = true;
            } else if (const auto act_src = parse_button_source(cfg.activation)) {
                active = raw[static_cast<std::size_t>(*act_src)];
            }
            if (active) {
                // Map angular velocity (rad/s) to stick deflection; ~3.5 rad/s = full stick at 100% sensitivity
                constexpr double kFullScaleRadPerSec = 3.5;
                double gx = -static_cast<double>(frame.gyro_y) / kFullScaleRadPerSec;  // yaw -> horizontal
                double gy = -static_cast<double>(frame.gyro_x) / kFullScaleRadPerSec;  // pitch -> vertical
                if (cfg.invert_x) gx = -gx;
                if (cfg.invert_y) gy = -gy;
                const double sens = std::clamp(cfg.sensitivity, 25, 300) / 100.0;
                Vec2 v{std::clamp(gx * sens, -1.0, 1.0), std::clamp(gy * sens, -1.0, 1.0)};
                route_2d(v, cfg);
            }
        }
    }

    // 5. Finalize report values
    report.left_x = clamp_i16(ls_x * 32767.0);
    report.left_y = clamp_i16(ls_y * 32767.0);
    report.right_x = clamp_i16(rs_x * 32767.0);
    report.right_y = clamp_i16(rs_y * 32767.0);

    if (force_lt) lt_val = 1.0;
    if (force_rt) rt_val = 1.0;
    report.left_trigger = clamp_u8(lt_val * 255.0);
    report.right_trigger = clamp_u8(rt_val * 255.0);

    // Derive D-pad hat axes from D-pad bits (canceling opposing directions to 0)
    int hx = 0;
    if (report.buttons & kXboxBitLeft)  hx -= 1;
    if (report.buttons & kXboxBitRight) hx += 1;
    int hy = 0;
    if (report.buttons & kXboxBitUp)    hy -= 1;
    if (report.buttons & kXboxBitDown)  hy += 1;
    report.hat_x = static_cast<int8_t>(hx);
    report.hat_y = static_cast<int8_t>(hy);

    return report;
}

std::optional<uint64_t> MappingEngine::next_wakeup_ms() const {
    uint64_t earliest = std::numeric_limits<uint64_t>::max();
    bool found = false;
    for (const auto& rt : runtime_) {
        if (rt.next_edge_ms != 0 && rt.next_edge_ms < earliest) {
            earliest = rt.next_edge_ms;
            found = true;
        }
    }
    if (!found) {
        return std::nullopt;
    }
    return earliest;
}

}  // namespace padrelay
