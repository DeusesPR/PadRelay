#pragma once

#include "controls.hpp"
#include "profile.hpp"

#include <array>
#include <cstdint>
#include <optional>
#include <string>
#include <vector>

namespace padrelay {

struct TouchpadInput {
    bool touching = false;
    float x = 0.5f;  // 0.0 (left) .. 1.0 (right)
    float y = 0.5f;  // 0.0 (top)  .. 1.0 (bottom)
};

// Raw 2026 Steam Controller frame sampled from SDL3 or simulator
struct RawControllerFrame {
    // Physical buttons indexed by ButtonSource (0..LPadClick) plus capacitive touches (LSTouch..RGTouch);
    // trigger stages and trackpad/stick directional bits are derived internally.
    std::array<bool, kButtonSourceCount> buttons{};

    // SDL3 gamepad axes: sticks [-32768..32767], triggers [0..32767]
    int16_t left_x = 0;
    int16_t left_y = 0;
    int16_t right_x = 0;
    int16_t right_y = 0;
    int16_t left_trigger = 0;
    int16_t right_trigger = 0;

    // Left (0) and Right (1) trackpads
    TouchpadInput left_pad{};
    TouchpadInput right_pad{};

    // Gyroscope angular velocity in rad/s (x=pitch, y=yaw, z=roll)
    float gyro_x = 0.0f;
    float gyro_y = 0.0f;
    float gyro_z = 0.0f;

    // Optional monotonic sensor timestamp in nanoseconds (if 0, uses update() now_ms delta)
    uint64_t gyro_timestamp_ns = 0;
};

// Output state for virtual Xbox 360 controller
struct XboxReport {
    uint16_t buttons = 0;       // XboxButtonBit mask (includes D-pad bits for convenience)
    int16_t left_x = 0;         // -32768..32767
    int16_t left_y = 0;         // -32768..32767 (negative=up, positive=down)
    int16_t right_x = 0;        // -32768..32767
    int16_t right_y = 0;        // -32768..32767
    uint8_t left_trigger = 0;   // 0..255
    uint8_t right_trigger = 0;  // 0..255
    int8_t hat_x = 0;           // -1 (left), 0, +1 (right)
    int8_t hat_y = 0;           // -1 (up), 0, +1 (down)

    bool operator==(const XboxReport& other) const = default;
};

struct MouseMotion {
    int32_t dx = 0;
    int32_t dy = 0;

    bool operator==(const MouseMotion& other) const = default;
};

// Desktop keyboard, mouse button/wheel, relative motion, and open-editor output state
struct DesktopReport {
    std::array<uint64_t, 4> keys{};  // 256-bit Windows Virtual-Key bitmap: keys[vk/64] & (1ULL << (vk%64))
    uint8_t mouse_buttons = 0;       // MouseButtonBit mask (bits 0..4 buttons, bits 5..6 wheel state)
    int32_t wheel_ticks = 0;         // Rising-edge scroll wheel notches in this update (+1 up, -1 down)
    int32_t mouse_dx = 0;            // Pending integer relative X motion (peek; drained by take_mouse_motion())
    int32_t mouse_dy = 0;            // Pending integer relative Y motion (peek; drained by take_mouse_motion())
    bool open_editor = false;        // True while an open-editor binding is held in this frame

    bool key_down(uint8_t vk) const {
        return (keys[vk / 64] & (1ULL << (vk % 64))) != 0;
    }

    void set_key(uint8_t vk, bool down = true) {
        const uint64_t bit = 1ULL << (vk % 64);
        if (down) {
            keys[vk / 64] |= bit;
        } else {
            keys[vk / 64] &= ~bit;
        }
    }

    bool has_keys() const {
        return (keys[0] | keys[1] | keys[2] | keys[3]) != 0;
    }

    std::vector<uint8_t> active_vks() const;

    bool empty() const {
        return !has_keys() &&
               mouse_buttons == 0 &&
               wheel_ticks == 0 &&
               mouse_dx == 0 &&
               mouse_dy == 0 &&
               !open_editor;
    }

    bool operator==(const DesktopReport& other) const = default;
};

struct MappingReport {
    XboxReport xbox{};
    DesktopReport desktop{};

    bool operator==(const MappingReport& other) const = default;
};

std::vector<std::string> collect_report_output_labels(const XboxReport& xbox,
                                                      const DesktopReport& desktop);

class MappingEngine {
public:
    explicit MappingEngine(Profile profile = Profile::defaults());

    void set_profile(Profile profile);
    const Profile& profile() const { return profile_; }

    // Reset all latched toggles, rapid/timed states, mouse accumulators, and action set state
    void reset_state();

    // True if base profile or any action set routes gyro to an output
    bool uses_gyro() const;

    // True if base profile or any action set maps keyboard keys, mouse buttons/wheel, or mouse movement
    bool uses_desktop_output() const;

    // Evaluate one frame at monotonic time now_ms (returns XboxReport for backward compatibility)
    XboxReport update(const RawControllerFrame& frame, uint64_t now_ms);

    // Evaluate one frame at monotonic time now_ms and return combined Xbox + Desktop report
    MappingReport update_full(const RawControllerFrame& frame, uint64_t now_ms);

    const XboxReport& last_xbox_report() const { return last_report_.xbox; }
    const DesktopReport& desktop_report() const { return last_report_.desktop; }

    // Drain accumulated integer mouse motion while preserving sub-pixel fractional remainder
    MouseMotion take_mouse_motion();

    // Drain latched rising-edge open-editor request signal
    bool take_editor_requested();

    // Returns the earliest future wakeup timestamp (ms) needed for Rapid, timed actions, switches, or stick-mouse
    std::optional<uint64_t> next_wakeup_ms() const;

    // Currently active set index: 0 = base profile, 1..N = ActionSet index + 1
    int active_set() const { return active_set_; }

    // Rapid telemetry across active Rapid / RapidToggle bindings (steady across ON and OFF half-cycles)
    uint64_t active_rapid_mask() const { return active_rapid_mask_; }
    int active_rapid_hz() const { return active_rapid_hz_; }
    int rapid_pulse_count() const { return rapid_pulse_count_; }

private:
    struct CompiledAction {
        OutputKind kind = OutputKind::None;
        uint32_t code = 0;
        XboxOutput xbox = XboxOutput::None;

        bool operator==(const CompiledAction& other) const = default;
    };

    struct CompiledButton {
        CompiledAction primary{};
        CompiledAction secondary{};
        ButtonMode mode = ButtonMode::Held;
        int rate_hz = kDefaultRapidRate;
        uint64_t half_period_ms = 0;
        uint64_t delay_ms = 0;
        bool repeats_axis = false;

        bool same_actions(const CompiledButton& other) const {
            return primary == other.primary && secondary == other.secondary;
        }

        bool operator==(const CompiledButton& other) const = default;
    };

    struct CompiledLayout {
        std::array<CompiledButton, kButtonSourceCount> buttons{};
        std::array<AxisConfig, kAxisSourceCount> axes{};
    };

    struct ButtonRuntime {
        CompiledButton cfg{};
        bool down = false;
        bool active = false;
        bool pressed = false;
        int pulse = 0;
        bool has_next = false;
        uint64_t next_ms = 0;
        bool has_started = false;
        uint64_t started_ms = 0;
    };

    struct SetSwitch {
        uint64_t mask = 0;
        uint64_t delay_ms = 0;
        bool latch = false;
        bool armed = false;
        bool has_due = false;
        uint64_t due_ms = 0;
        bool has_activated = false;
        uint64_t activated_ms = 0;
    };

    struct PadRuntime {
        bool touching = false;
        double x = 0.0;
        double y = 0.0;
    };

    static CompiledAction compile_action(std::string_view id);
    static CompiledLayout compile_single_layout(const std::array<ButtonBinding, kButtonSourceCount>& btns,
                                                const std::array<AxisConfig, kAxisSourceCount>& axes);

    void compile();
    void switch_to(int next_set, uint64_t now_ms, bool initial);
    uint64_t held_stick_directions(const CompiledLayout& next_layout) const;
    void set_button(ButtonSource src, bool down, uint64_t now_ms);
    void handle_modifier(std::size_t idx, uint64_t bit, bool down, uint64_t now_ms);
    std::optional<uint64_t> update_switches(uint64_t now_ms);
    void drive(std::size_t idx, bool down, uint64_t now_ms);
    void update_trigger(int side, int16_t raw_value, uint64_t now_ms);
    void update_pad(int side, const TouchpadInput& pad_in, uint64_t now_ms);
    bool is_gyro_active() const;
    void add_rapid_pulses(uint64_t count);

    Profile profile_;
    std::vector<CompiledLayout> layouts_;  // [0] = base, [1..] = sets
    std::vector<SetSwitch> switches_;
    uint64_t modifier_mask_ = 0;
    uint64_t consumed_ = 0;
    int latch_set_ = 0;
    int active_set_ = 0;

    uint64_t held_ = 0;
    uint64_t short_pulses_ = 0;
    std::array<uint64_t, kButtonSourceCount> pulse_end_ms_{};

    std::array<ButtonRuntime, kButtonSourceCount> buttons_{};
    std::array<AxisConfig, kAxisSourceCount> current_axes_{};

    std::array<int16_t, 6> raw_axes_{};
    std::array<bool, 2> deep_{};
    std::array<PadRuntime, 2> pads_{};

    bool restoring_ = false;
    bool editor_requested_ = false;

    double mouse_delta_x_ = 0.0;
    double mouse_delta_y_ = 0.0;
    uint8_t prev_mouse_buttons_ = 0;

    bool has_stick_time_ = false;
    uint64_t stick_time_ms_ = 0;

    bool has_prev_gyro_ = false;
    uint64_t prev_gyro_ts_ns_ = 0;

    uint64_t active_rapid_mask_ = 0;
    int active_rapid_hz_ = 0;
    int rapid_pulse_count_ = 0;

    std::optional<uint64_t> next_wakeup_ms_;
    MappingReport last_report_{};
};

}  // namespace padrelay
