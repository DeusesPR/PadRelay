#pragma once

#include "controls.hpp"

#include <array>
#include <cstdint>
#include <map>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

namespace padrelay {

inline constexpr int kDefaultRapidRate = 10;
inline constexpr int kMinRapidRate = 1;
inline constexpr int kMaxRapidRate = 25;

inline constexpr int kDefaultDelayMs = 250;
inline constexpr int kMinDelayMs = 50;
inline constexpr int kMaxDelayMs = 3000;
inline constexpr int kMaxHoldMs = 3000;

struct ButtonBinding {
    XboxOutput output = XboxOutput::None;
    ButtonMode mode = ButtonMode::Held;
    int rate_hz = kDefaultRapidRate;
    std::string action{}; // Canonical non-Xbox primary output ID (e.g. "key-65", "mouse-left", "open-editor")
    std::string also{};   // Optional secondary canonical output ID ("" when unset)
    int delay_ms = 0;     // 0 (= kDefaultDelayMs) or kMinDelayMs..kMaxDelayMs for tap/long/double

    std::string output_id() const;
    std::string also_id() const;
    bool is_assigned() const;
    int effective_delay_ms() const;

    void set_output(std::string_view id);
    void set_also(std::string_view id);

    static ButtonBinding from_id(std::string_view out_id,
                                 ButtonMode mode = ButtonMode::Held,
                                 int rate_hz = kDefaultRapidRate,
                                 int delay_ms = 0,
                                 std::string_view also_id = "");

    bool operator==(const ButtonBinding& other) const;
};

struct AxisConfig {
    AxisTarget target = AxisTarget::Off;
    int deadzone = 10;        // 0..95 (%)
    int sensitivity = 100;    // 1..300 (%)
    ResponseCurve curve = ResponseCurve::Linear;
    bool invert_x = false;
    bool invert_y = false;
    int threshold = 60;       // 1..100 (%) for triggers / pad & stick directional threshold
    std::string activation;   // "", "always", or button source name (e.g. "lt", "rpad-touch", "l4")
    int soft_threshold = 0;   // 0 (auto = max(0, min(15, threshold - 1))) or 1..(threshold - 1)

    int effective_soft_threshold() const;

    bool operator==(const AxisConfig& other) const = default;
};

struct ActionSet {
    std::string name;
    ButtonSource trigger = ButtonSource::L5;
    bool toggle = false;
    std::map<ButtonSource, ButtonBinding> buttons;
    std::map<AxisSource, AxisConfig> axes;
    std::optional<ButtonSource> second = std::nullopt;
    int hold_ms = 0;          // 0..3000 ms

    bool operator==(const ActionSet& other) const = default;
};

struct Profile {
    std::string name = "default";
    int rumble_scale = 100;  // 0..100 (%)
    std::array<ButtonBinding, kButtonSourceCount> buttons{};
    std::array<AxisConfig, kAxisSourceCount> axes{};
    std::vector<ActionSet> sets;

    static Profile defaults();
    void sanitize();

    bool operator==(const Profile& other) const = default;
};

struct ProfileParseResult {
    bool ok = false;
    Profile profile;
    std::string error;
};

// Parse/serialize human-readable INI-style profile (.conf)
ProfileParseResult parse_profile_text(std::string_view text);
std::string serialize_profile_text(const Profile& profile);

// Binding value helpers ("<output>[+<also>][,<mode>[,<rate_or_delay>]]")
bool parse_binding_text(std::string_view value, ButtonBinding* out, std::string* error_out = nullptr);
std::string format_binding_text(const ButtonBinding& binding);

// File helpers
std::string default_profile_path();
ProfileParseResult load_profile_file(const std::string& path);
bool save_profile_file(const std::string& path, const Profile& profile, std::string* error_out = nullptr);

}  // namespace padrelay
