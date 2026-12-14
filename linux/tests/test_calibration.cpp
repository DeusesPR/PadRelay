#include "calibration.hpp"

#include "controls.hpp"
#include "mapping.hpp"
#include "profile.hpp"

#include <cmath>
#include <cstdint>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <limits>
#include <string>
#include <unistd.h>

namespace {

int g_failures = 0;

void check(bool cond, const char* expr, int line) {
    if (!cond) {
        std::cerr << "FAIL [test_calibration.cpp:" << line << "]: " << expr << "\n";
        ++g_failures;
    }
}

#define CHECK(expr) check((expr), #expr, __LINE__)

struct ScopedTempDir {
    std::filesystem::path path;

    ScopedTempDir() {
        const auto base = std::filesystem::temp_directory_path();
        path = base / ("padrelay-cal-test-" + std::to_string(::getpid()));
        std::error_code ec;
        std::filesystem::remove_all(path, ec);
        std::filesystem::create_directories(path, ec);
    }

    ~ScopedTempDir() {
        std::error_code ec;
        std::filesystem::remove_all(path, ec);
    }
};

void write_text(const std::filesystem::path& p, const std::string& content) {
    std::ofstream out(p, std::ios::binary | std::ios::trunc);
    out.write(content.data(), static_cast<std::streamsize>(content.size()));
}

void test_identity_and_roundtrip() {
    using namespace padrelay;

    Calibration cal;
    CHECK(cal.is_identity());
    CHECK(cal.validate());

    RawControllerFrame orig{};
    orig.buttons[static_cast<std::size_t>(ButtonSource::A)] = true;
    orig.left_x = -32768;
    orig.left_y = 12345;
    orig.right_x = 32767;
    orig.right_y = -5432;
    orig.left_trigger = 0;
    orig.right_trigger = 20000;
    orig.left_pad = TouchpadInput{true, 0.25f, 0.75f};
    orig.gyro_x = 0.15f;
    orig.gyro_y = -0.25f;
    orig.gyro_z = 0.05f;

    RawControllerFrame copy = orig;
    cal.apply(copy);
    CHECK(copy.buttons == orig.buttons);
    CHECK(copy.left_x == orig.left_x);
    CHECK(copy.left_y == orig.left_y);
    CHECK(copy.right_x == orig.right_x);
    CHECK(copy.right_y == orig.right_y);
    CHECK(copy.left_trigger == orig.left_trigger);
    CHECK(copy.right_trigger == orig.right_trigger);
    CHECK(copy.left_pad.touching == orig.left_pad.touching);
    CHECK(copy.gyro_x == orig.gyro_x);
    CHECK(copy.gyro_y == orig.gyro_y);
    CHECK(copy.gyro_z == orig.gyro_z);

    cal.left_stick = {0.08, -0.05};
    cal.right_stick = {-0.03, 0.04};
    cal.left_trigger = {6, 88};
    cal.right_trigger = {2, 95};
    cal.gyro = {0.06, -0.09, 0.02};
    CHECK(!cal.is_identity());
    CHECK(cal.validate());

    const std::string text = cal.serialize();
    Calibration parsed;
    CHECK(parsed.parse(text));
    CHECK(parsed == cal);
}

void test_sibling_file_load_per_player_and_reload_reset() {
    using namespace padrelay;

    ScopedTempDir dir;
    const std::string profile_path = (dir.path / "controls.conf").string();
    write_text(dir.path / "controls.conf", "[general]\nname = test\n");

    // Missing sibling calibration file resets to identity and succeeds
    Calibration cal;
    cal.left_stick.x = 0.12;
    CHECK(cal.load(profile_path, 1));
    CHECK(cal.is_identity());

    // Distinct calibrations for players 1..4
    for (int player = 1; player <= 4; ++player) {
        Calibration slot_cal;
        slot_cal.left_stick = {0.02 * player, -0.01 * player};
        slot_cal.right_stick = {-0.015 * player, 0.025 * player};
        slot_cal.left_trigger = {player * 3, 100 - player * 2};
        slot_cal.right_trigger = {player * 2, 98 - player};
        slot_cal.gyro = {0.01 * player, -0.02 * player, 0.005 * player};
        write_text(dir.path / ("calibration" + std::to_string(player) + ".txt"), slot_cal.serialize());
    }

    for (int player = 1; player <= 4; ++player) {
        Calibration loaded;
        CHECK(loaded.load(profile_path, player));
        CHECK(std::abs(loaded.left_stick.x - 0.02 * player) < 1e-6);
        CHECK(std::abs(loaded.left_stick.y - (-0.01 * player)) < 1e-6);
        CHECK(loaded.left_trigger.min == player * 3);
        CHECK(loaded.left_trigger.max == 100 - player * 2);
        CHECK(std::abs(loaded.gyro.y - (-0.02 * player)) < 1e-6);
    }

    // Comments, CRLF, leading '+' signs, and optional [calibration] header
    write_text(
        dir.path / "calibration2.txt",
        "# header comment\r\n"
        "[calibration] ; inline comment\r\n"
        "left_x = +0.125\r\n"
        "left_y = -0.250\r\n"
        "left_trigger_min = +5\r\n"
        "left_trigger_max = +90\r\n"
        "gyro_x = +0.15\r\n"
    );
    Calibration c2;
    CHECK(c2.load(profile_path, 2));
    CHECK(std::abs(c2.left_stick.x - 0.125) < 1e-6);
    CHECK(std::abs(c2.left_stick.y - (-0.250)) < 1e-6);
    CHECK(c2.left_trigger.min == 5);
    CHECK(c2.left_trigger.max == 90);
    CHECK(std::abs(c2.gyro.x - 0.15) < 1e-6);

    // Deleting sibling file resets previously loaded instance to identity on reload
    std::filesystem::remove(dir.path / "calibration2.txt");
    CHECK(c2.load(profile_path, 2));
    CHECK(c2.is_identity());

    // Out-of-range player numbers and empty profile path fail cleanly and reset
    c2.left_stick.x = 0.1;
    CHECK(!c2.load(profile_path, 0));
    CHECK(c2.is_identity());
    c2.left_stick.x = 0.1;
    CHECK(!c2.load(profile_path, 5));
    CHECK(c2.is_identity());
    c2.left_stick.x = 0.1;
    CHECK(!c2.load("", 1));
    CHECK(c2.is_identity());
}

void test_safe_bounds_and_malformed_rejection() {
    using namespace padrelay;

    const char* bad_texts[] = {
        "left_x = 0.36\n",
        "left_y = -0.36\n",
        "right_x = 1.0\n",
        "right_y = nan\n",
        "left_x = inf\n",
        "left_trigger_min = -1\n",
        "left_trigger_min = 51\n",
        "left_trigger_max = 19\n",
        "left_trigger_max = 101\n",
        "left_trigger_min = 30\nleft_trigger_max = 30\n",
        "right_trigger_min = 40\nright_trigger_max = 25\n",
        "gyro_x = 2.01\n",
        "gyro_y = -2.5\n",
        "gyro_z = -inf\n",
        "unknown_key = 0.1\n",
        "[other_section]\nleft_x = 0.1\n",
        "not_a_kv_line\n",
        "left_x = 0.1abc\n",
        "left_trigger_min = 10px\n",
        "left_x = \n",
    };

    for (const char* bad : bad_texts) {
        Calibration c;
        c.left_stick.x = 0.1;
        CHECK(!c.parse(bad));
        CHECK(c.is_identity());
    }

    // Embedded NUL byte rejected
    std::string with_nul("left_x = 0.1\n\0left_y = 0.1\n", 26);
    Calibration c;
    CHECK(!c.parse(with_nul));

    // File safety checks: symlink, directory, oversized file
    ScopedTempDir dir;
    const std::string profile_path = (dir.path / "controls.conf").string();

    // Directory named calibration1.txt
    std::filesystem::create_directory(dir.path / "calibration1.txt");
    CHECK(!c.load(profile_path, 1));
    std::filesystem::remove_all(dir.path / "calibration1.txt");

    // Symlink named calibration1.txt
    write_text(dir.path / "real.txt", "left_x = 0.1\n");
    std::filesystem::create_symlink(dir.path / "real.txt", dir.path / "calibration1.txt");
    CHECK(!c.load(profile_path, 1));
    std::filesystem::remove(dir.path / "calibration1.txt");

    // Oversized file (> 64 KiB)
    std::string huge(kMaxCalibrationBytes + 128, '#');
    write_text(dir.path / "calibration1.txt", huge);
    CHECK(!c.load(profile_path, 1));
}

void test_apply_and_mapping_engine_compensation() {
    using namespace padrelay;

    // 1. Stick offset compensation + full throw saturation
    Profile p = Profile::defaults();
    p.axes[static_cast<std::size_t>(AxisSource::LeftStick)].deadzone = 4;
    p.axes[static_cast<std::size_t>(AxisSource::Gyro)].target = AxisTarget::RightStick;
    p.axes[static_cast<std::size_t>(AxisSource::Gyro)].activation = "always";
    p.axes[static_cast<std::size_t>(AxisSource::Gyro)].sensitivity = 100;
    auto& lt_btn = p.buttons[static_cast<std::size_t>(ButtonSource::LT)];
    lt_btn.output = XboxOutput::B;
    lt_btn.mode = ButtonMode::Held;
    lt_btn.rate_hz = 10;

    Calibration cal;
    cal.left_stick = {0.08, -0.05};
    cal.left_trigger = {6, 88};
    cal.gyro = {0.06, -0.09, 0.02};
    CHECK(cal.validate());

    MappingEngine engine(p);

    // Resting frame with stick drift (+0.08, -0.05), 5% trigger noise (1640), and gyro bias
    RawControllerFrame rest{};
    rest.left_x = 2621;
    rest.left_y = -1638;
    rest.left_trigger = 1640;
    rest.gyro_x = 0.06f;
    rest.gyro_y = -0.09f;
    rest.gyro_z = 0.02f;

    cal.apply(rest);
    CHECK(std::abs(rest.left_x) <= 2);
    CHECK(std::abs(rest.left_y) <= 2);
    CHECK(rest.left_trigger == 0);
    CHECK(std::abs(rest.gyro_x) < 1e-6f);
    CHECK(std::abs(rest.gyro_y) < 1e-6f);
    CHECK(std::abs(rest.gyro_z) < 1e-6f);

    XboxReport rep = engine.update(rest, 10);
    CHECK(rep.left_x == 0);
    CHECK(rep.left_y == 0);
    CHECK(rep.right_x == 0);
    CHECK(rep.right_y == 0);
    CHECK(rep.left_trigger == 0);
    CHECK((rep.buttons & kXboxBitB) == 0);

    // Full positive & negative physical stick deflection still saturates
    RawControllerFrame full_pos{};
    full_pos.left_x = 32767;
    full_pos.left_y = -1638;  // resting Y center (-0.05) -> calibrated Y = 0
    full_pos.left_trigger = 29160;  // ~89% worn full squeeze >= 88% calibrated ceiling
    full_pos.gyro_x = 0.06f;
    full_pos.gyro_y = -0.09f - 1.75f;  // 1.75 rad/s yaw right above resting bias
    cal.apply(full_pos);
    CHECK(full_pos.left_x == 32767);
    CHECK(full_pos.left_trigger == 32767);

    rep = engine.update(full_pos, 20);
    CHECK(rep.left_x >= 32760);
    CHECK(rep.left_trigger == 255);
    CHECK((rep.buttons & kXboxBitB) != 0);
    CHECK(rep.right_x > 14000 && rep.right_x < 18000);

    RawControllerFrame full_up{};
    full_up.left_x = static_cast<int16_t>(std::lround(0.08 * 32767.0));
    full_up.left_y = -32768;
    cal.apply(full_up);
    CHECK(full_up.left_y == -32768);
    rep = engine.update(full_up, 25);
    CHECK(rep.left_y <= -32760);

    RawControllerFrame full_neg{};
    full_neg.left_x = -32768;
    full_neg.left_y = 32767;
    cal.apply(full_neg);
    CHECK(full_neg.left_x == -32768);
    CHECK(full_neg.left_y == 32767);

    // Direct struct mutation with unsafe values must still be safe (no NaN / div-by-zero) in apply()
    Calibration unsafe_mut;
    unsafe_mut.left_stick.x = 1.0;
    unsafe_mut.left_stick.y = std::numeric_limits<double>::quiet_NaN();
    unsafe_mut.left_trigger = {80, 10};
    unsafe_mut.gyro.x = std::numeric_limits<double>::infinity();
    CHECK(!unsafe_mut.validate());
    RawControllerFrame probe{};
    probe.left_x = 32767;
    probe.left_y = 1000;
    probe.left_trigger = 16000;
    probe.gyro_x = 0.25f;
    unsafe_mut.apply(probe);
    CHECK(probe.left_x == 32767);
    CHECK(probe.left_y == 1000);
    CHECK(std::isfinite(probe.gyro_x));
}

}  // namespace

int main() {
    test_identity_and_roundtrip();
    test_sibling_file_load_per_player_and_reload_reset();
    test_safe_bounds_and_malformed_rejection();
    test_apply_and_mapping_engine_compensation();

    if (g_failures == 0) {
        std::cout << "PASS: all PadRelay Linux calibration C++ unit tests succeeded.\n";
        return 0;
    }
    std::cerr << "FAILED: " << g_failures << " assertion(s) failed.\n";
    return 1;
}
