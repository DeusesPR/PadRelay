#pragma once

#include "mapping.hpp"

#include <algorithm>
#include <cctype>
#include <charconv>
#include <cmath>
#include <cstdint>
#include <filesystem>
#include <fstream>
#include <iomanip>
#include <locale>
#include <sstream>
#include <string>
#include <string_view>

namespace padrelay {

inline constexpr int kCalibrationMinPlayer = 1;
inline constexpr int kCalibrationMaxPlayer = 4;
inline constexpr std::size_t kMaxCalibrationBytes = 4096;
inline constexpr double kMaxStickCenterOffset = 0.35;
inline constexpr int kMaxTriggerRestFloor = 50;
inline constexpr int kMinTriggerCeiling = 20;
inline constexpr int kMaxTriggerCeiling = 100;
inline constexpr double kMaxGyroBiasRad = 2.0;

// Header-only per-player hardware calibration (stick resting center offsets,
// trigger travel range, and stationary gyroscope bias) with safe bounds.
class Calibration {
public:
    struct StickOffset {
        double x = 0.0;
        double y = 0.0;

        bool is_zero() const noexcept { return x == 0.0 && y == 0.0; }

        bool validate() const noexcept {
            return std::isfinite(x) && std::isfinite(y) &&
                   std::abs(x) <= kMaxStickCenterOffset &&
                   std::abs(y) <= kMaxStickCenterOffset;
        }

        bool operator==(const StickOffset& other) const = default;
    };

    struct TriggerRange {
        int min = 0;
        int max = 100;

        int effective_max() const noexcept { return max == 0 ? 100 : max; }

        bool is_zero() const noexcept { return min == 0 && (max == 0 || max == 100); }

        bool validate() const noexcept {
            if (min < 0 || min > kMaxTriggerRestFloor) {
                return false;
            }
            if (max != 0 && (max < kMinTriggerCeiling || max > kMaxTriggerCeiling)) {
                return false;
            }
            return min < effective_max();
        }

        bool operator==(const TriggerRange& other) const = default;
    };

    struct GyroBias {
        double x = 0.0;
        double y = 0.0;
        double z = 0.0;

        bool is_zero() const noexcept { return x == 0.0 && y == 0.0 && z == 0.0; }

        bool validate() const noexcept {
            return std::isfinite(x) && std::isfinite(y) && std::isfinite(z) &&
                   std::abs(x) <= kMaxGyroBiasRad &&
                   std::abs(y) <= kMaxGyroBiasRad &&
                   std::abs(z) <= kMaxGyroBiasRad;
        }

        bool operator==(const GyroBias& other) const = default;
    };

    StickOffset left_stick{};
    StickOffset right_stick{};
    TriggerRange left_trigger{};
    TriggerRange right_trigger{};
    GyroBias gyro{};

    Calibration() = default;
    bool operator==(const Calibration& other) const = default;

    void reset() noexcept { *this = Calibration{}; }

    bool is_identity() const noexcept {
        return left_stick.is_zero() && right_stick.is_zero() &&
               left_trigger.is_zero() && right_trigger.is_zero() &&
               gyro.is_zero();
    }

    bool is_zero() const noexcept { return is_identity(); }

    bool validate() const noexcept {
        return left_stick.validate() && right_stick.validate() &&
               left_trigger.validate() && right_trigger.validate() &&
               gyro.validate();
    }

    static std::filesystem::path sibling_file_path(const std::string& profile_path, int player) {
        if (profile_path.empty() || player < kCalibrationMinPlayer || player > kCalibrationMaxPlayer) {
            return {};
        }
        const std::filesystem::path base(profile_path);
        const std::string filename = "calibration" + std::to_string(player) + ".txt";
        return base.parent_path() / filename;
    }

    // Loads sibling `calibrationN.txt` (N = 1..4) next to `profile_path`.
    // If the file does not exist, resets to identity and returns true.
    // If `player` is out of range or the file is unreadable/malformed/out-of-bounds,
    // resets to identity and returns false.
    bool load(const std::string& profile_path, int player) {
        reset();
        if (profile_path.empty() || player < kCalibrationMinPlayer || player > kCalibrationMaxPlayer) {
            return false;
        }

        const std::filesystem::path target = sibling_file_path(profile_path, player);
        std::error_code ec;
        const auto sym_st = std::filesystem::symlink_status(target, ec);
        if (sym_st.type() == std::filesystem::file_type::not_found) {
            return true;
        }
        if (ec || std::filesystem::is_symlink(sym_st) || !std::filesystem::is_regular_file(sym_st)) {
            return false;
        }

        const auto sz = std::filesystem::file_size(target, ec);
        if (ec || sz > kMaxCalibrationBytes) {
            return false;
        }

        std::ifstream in(target, std::ios::binary);
        if (!in) {
            return false;
        }

        std::string content(static_cast<std::size_t>(sz) + 1, '\0');
        in.read(content.data(), static_cast<std::streamsize>(content.size()));
        if (in.bad()) {
            return false;
        }
        const auto nread = static_cast<std::size_t>(in.gcount());
        if (nread > kMaxCalibrationBytes || !in.eof()) {
            return false;
        }
        content.resize(nread);
        return parse(content);
    }

    bool parse(std::string_view text) {
        reset();
        if (text.size() > kMaxCalibrationBytes || text.find('\0') != std::string_view::npos) {
            return false;
        }

        Calibration candidate{};
        std::size_t pos = 0;
        while (pos <= text.size()) {
            const std::size_t nl = text.find('\n', pos);
            std::string_view raw_line =
                (nl == std::string_view::npos) ? text.substr(pos) : text.substr(pos, nl - pos);
            if (!raw_line.empty() && raw_line.back() == '\r') {
                raw_line.remove_suffix(1);
            }
            for (std::size_t i = 0; i < raw_line.size(); ++i) {
                if (raw_line[i] == '#' || raw_line[i] == ';') {
                    raw_line = raw_line.substr(0, i);
                    break;
                }
            }

            const std::string_view line = trim_ascii(raw_line);
            if (!line.empty()) {
                if (line.front() == '[' && line.back() == ']') {
                    const std::string hdr = normalize_key(trim_ascii(line.substr(1, line.size() - 2)));
                    if (hdr != "calibration") {
                        return false;
                    }
                } else {
                    const std::size_t eq = line.find('=');
                    if (eq == std::string_view::npos) {
                        return false;
                    }
                    const std::string key = normalize_key(trim_ascii(line.substr(0, eq)));
                    const std::string_view val = trim_ascii(line.substr(eq + 1));
                    if (key.empty() || val.empty()) {
                        return false;
                    }

                    if (key == "left_x") {
                        if (!parse_double_strict(val, &candidate.left_stick.x)) return false;
                    } else if (key == "left_y") {
                        if (!parse_double_strict(val, &candidate.left_stick.y)) return false;
                    } else if (key == "right_x") {
                        if (!parse_double_strict(val, &candidate.right_stick.x)) return false;
                    } else if (key == "right_y") {
                        if (!parse_double_strict(val, &candidate.right_stick.y)) return false;
                    } else if (key == "left_trigger_min") {
                        if (!parse_int_strict(val, &candidate.left_trigger.min)) return false;
                    } else if (key == "left_trigger_max") {
                        if (!parse_int_strict(val, &candidate.left_trigger.max)) return false;
                    } else if (key == "right_trigger_min") {
                        if (!parse_int_strict(val, &candidate.right_trigger.min)) return false;
                    } else if (key == "right_trigger_max") {
                        if (!parse_int_strict(val, &candidate.right_trigger.max)) return false;
                    } else if (key == "gyro_x") {
                        if (!parse_double_strict(val, &candidate.gyro.x)) return false;
                    } else if (key == "gyro_y") {
                        if (!parse_double_strict(val, &candidate.gyro.y)) return false;
                    } else if (key == "gyro_z") {
                        if (!parse_double_strict(val, &candidate.gyro.z)) return false;
                    } else {
                        return false;
                    }
                }
            }

            if (nl == std::string_view::npos) {
                break;
            }
            pos = nl + 1;
        }

        if (!candidate.validate()) {
            return false;
        }
        candidate.left_trigger.max = candidate.left_trigger.effective_max();
        candidate.right_trigger.max = candidate.right_trigger.effective_max();
        *this = candidate;
        return true;
    }

    std::string serialize() const {
        std::ostringstream os;
        os.imbue(std::locale::classic());
        os << std::fixed << std::setprecision(6);
        os << "# PadRelay per-player hardware calibration\n";
        os << "left_x = " << clean_zero(left_stick.x) << "\n";
        os << "left_y = " << clean_zero(left_stick.y) << "\n";
        os << "right_x = " << clean_zero(right_stick.x) << "\n";
        os << "right_y = " << clean_zero(right_stick.y) << "\n";
        os << "left_trigger_min = " << left_trigger.min << "\n";
        os << "left_trigger_max = " << left_trigger.effective_max() << "\n";
        os << "right_trigger_min = " << right_trigger.min << "\n";
        os << "right_trigger_max = " << right_trigger.effective_max() << "\n";
        os << "gyro_x = " << clean_zero(gyro.x) << "\n";
        os << "gyro_y = " << clean_zero(gyro.y) << "\n";
        os << "gyro_z = " << clean_zero(gyro.z) << "\n";
        return os.str();
    }

    void apply(RawControllerFrame& frame) const noexcept {
        frame.left_x = recalibrate_stick_i16(frame.left_x, left_stick.x);
        frame.left_y = recalibrate_stick_i16(frame.left_y, left_stick.y);
        frame.right_x = recalibrate_stick_i16(frame.right_x, right_stick.x);
        frame.right_y = recalibrate_stick_i16(frame.right_y, right_stick.y);

        frame.left_trigger = calibrate_trigger_i16(frame.left_trigger, left_trigger);
        frame.right_trigger = calibrate_trigger_i16(frame.right_trigger, right_trigger);

        frame.gyro_x = calibrate_gyro_f32(frame.gyro_x, gyro.x);
        frame.gyro_y = calibrate_gyro_f32(frame.gyro_y, gyro.y);
        frame.gyro_z = calibrate_gyro_f32(frame.gyro_z, gyro.z);
    }

private:
    static std::string_view trim_ascii(std::string_view sv) noexcept {
        while (!sv.empty() && std::isspace(static_cast<unsigned char>(sv.front()))) {
            sv.remove_prefix(1);
        }
        while (!sv.empty() && std::isspace(static_cast<unsigned char>(sv.back()))) {
            sv.remove_suffix(1);
        }
        return sv;
    }

    static std::string normalize_key(std::string_view sv) {
        std::string out;
        out.reserve(sv.size());
        for (unsigned char c : sv) {
            if (c == '-') {
                out.push_back('_');
            } else {
                out.push_back(static_cast<char>(std::tolower(c)));
            }
        }
        return out;
    }

    static double clean_zero(double v) noexcept {
        return (!std::isfinite(v) || std::abs(v) < 1e-12) ? 0.0 : v;
    }

    static bool parse_int_strict(std::string_view sv, int* out) noexcept {
        if (sv.empty()) {
            return false;
        }
        if (sv.front() == '+') {
            sv.remove_prefix(1);
            if (sv.empty() || !std::isdigit(static_cast<unsigned char>(sv.front()))) {
                return false;
            }
        }
        int val = 0;
        const char* first = sv.data();
        const char* last = sv.data() + sv.size();
        const auto [ptr, ec] = std::from_chars(first, last, val);
        if (ec != std::errc() || ptr != last) {
            return false;
        }
        *out = val;
        return true;
    }

    static bool parse_double_strict(std::string_view sv, double* out) noexcept {
        if (sv.empty()) {
            return false;
        }
        if (sv.front() == '+') {
            sv.remove_prefix(1);
            if (sv.empty() || (!std::isdigit(static_cast<unsigned char>(sv.front())) && sv.front() != '.')) {
                return false;
            }
        }
        double val = 0.0;
        const char* first = sv.data();
        const char* last = sv.data() + sv.size();
        const auto [ptr, ec] = std::from_chars(first, last, val);
        if (ec != std::errc() || ptr != last || !std::isfinite(val)) {
            return false;
        }
        *out = (val == 0.0) ? 0.0 : val;
        return true;
    }

    static int16_t recalibrate_stick_i16(int16_t raw, double center) noexcept {
        if (!std::isfinite(center) || center == 0.0) {
            return raw;
        }
        const double c = std::clamp(center, -kMaxStickCenterOffset, kMaxStickCenterOffset);
        if (c == 0.0) {
            return raw;
        }
        const double v = (raw < 0) ? (static_cast<double>(raw) / 32768.0)
                                   : (static_cast<double>(raw) / 32767.0);
        const double d = v - c;
        const double scaled = (d >= 0.0) ? std::min(1.0, d / (1.0 - c))
                                         : std::max(-1.0, d / (1.0 + c));
        if (scaled < 0.0) {
            return static_cast<int16_t>(std::clamp(std::lround(scaled * 32768.0), -32768L, 32767L));
        }
        return static_cast<int16_t>(std::clamp(std::lround(scaled * 32767.0), -32768L, 32767L));
    }

    static int16_t calibrate_trigger_i16(int16_t raw, const TriggerRange& tr) noexcept {
        if (raw <= 0) {
            return 0;
        }
        const int min_pct = std::clamp(tr.min, 0, kMaxTriggerRestFloor);
        const int max_pct = (tr.max == 0)
                                ? 100
                                : std::clamp(tr.max, kMinTriggerCeiling, kMaxTriggerCeiling);
        if (min_pct == 0 && max_pct == 100) {
            return raw;
        }
        if (max_pct <= min_pct) {
            return raw;
        }
        const int64_t lo = static_cast<int64_t>(min_pct) * 32767 / 100;
        const int64_t hi = (max_pct < 100) ? (static_cast<int64_t>(max_pct) * 32767 / 100) : 32767;
        if (hi <= lo || static_cast<int64_t>(raw) <= lo) {
            return 0;
        }
        if (static_cast<int64_t>(raw) >= hi) {
            return 32767;
        }
        return static_cast<int16_t>((static_cast<int64_t>(raw) - lo) * 32767 / (hi - lo));
    }

    static float calibrate_gyro_f32(float raw, double bias) noexcept {
        if (!std::isfinite(raw)) {
            return 0.0f;
        }
        if (!std::isfinite(bias) || bias == 0.0) {
            return raw;
        }
        const double b = std::clamp(bias, -kMaxGyroBiasRad, kMaxGyroBiasRad);
        return static_cast<float>(static_cast<double>(raw) - b);
    }
};

}  // namespace padrelay
