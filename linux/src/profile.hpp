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

struct ButtonBinding {
    XboxOutput output = XboxOutput::None;
    ButtonMode mode = ButtonMode::Held;
    int rate_hz = kDefaultRapidRate;

    bool operator==(const ButtonBinding& other) const = default;
};

struct AxisConfig {
    AxisTarget target = AxisTarget::Off;
    int deadzone = 10;       // 0..50 (%)
    int sensitivity = 100;   // 25..300 (%)
    ResponseCurve curve = ResponseCurve::Linear;
    bool invert_x = false;
    bool invert_y = false;
    int threshold = 60;      // 10..95 (%) for triggers / pad directional threshold
    std::string activation;  // "", "always", or button source name (e.g. "lt", "rpad-touch", "l4")

    bool operator==(const AxisConfig& other) const = default;
};

struct ActionSet {
    std::string name;
    ButtonSource trigger = ButtonSource::L5;
    bool toggle = false;
    std::map<ButtonSource, ButtonBinding> buttons;
    std::map<AxisSource, AxisConfig> axes;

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

// File helpers
std::string default_profile_path();
ProfileParseResult load_profile_file(const std::string& path);
bool save_profile_file(const std::string& path, const Profile& profile, std::string* error_out = nullptr);

}  // namespace padrelay
