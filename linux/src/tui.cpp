#include "tui.hpp"

#include "controls.hpp"
#include "profile.hpp"
#include "version.hpp"

#include <algorithm>
#include <array>
#include <cstdio>
#include <iomanip>
#include <iostream>
#include <sstream>
#include <termios.h>
#include <unistd.h>
#include <vector>

namespace padrelay {

namespace {

class TerminalRawGuard {
public:
    TerminalRawGuard() {
        if (tcgetattr(STDIN_FILENO, &orig_) == 0) {
            struct termios raw = orig_;
            raw.c_lflag &= static_cast<tcflag_t>(~(ECHO | ICANON));
            raw.c_cc[VMIN] = 1;
            raw.c_cc[VTIME] = 0;
            if (tcsetattr(STDIN_FILENO, TCSAFLUSH, &raw) == 0) {
                active_ = true;
                std::cout << "\x1b[?25l" << std::flush;  // hide cursor
            }
        }
    }

    ~TerminalRawGuard() {
        if (active_) {
            std::cout << "\x1b[0m\x1b[?25h\x1b[2J\x1b[H" << std::flush;
            tcsetattr(STDIN_FILENO, TCSAFLUSH, &orig_);
        }
    }

    bool active() const { return active_; }

private:
    struct termios orig_{};
    bool active_ = false;
};

enum class Key {
    None,
    Up,
    Down,
    Left,
    Right,
    Enter,
    Tab,
    Esc,
    Char,
};

struct KeyEvent {
    Key key = Key::None;
    char ch = 0;
};

KeyEvent read_key() {
    unsigned char c = 0;
    if (::read(STDIN_FILENO, &c, 1) != 1) {
        return {Key::Esc, 0};
    }
    if (c == '\x1b') {
        // Check if an ANSI escape sequence follows with short timeout
        struct termios cur{};
        if (tcgetattr(STDIN_FILENO, &cur) == 0) {
            struct termios tmp = cur;
            tmp.c_cc[VMIN] = 0;
            tmp.c_cc[VTIME] = 1;  // 100ms
            tcsetattr(STDIN_FILENO, TCSANOW, &tmp);
            unsigned char seq[2] = {0, 0};
            const ssize_t n1 = ::read(STDIN_FILENO, &seq[0], 1);
            ssize_t n2 = 0;
            if (n1 == 1 && seq[0] == '[') {
                n2 = ::read(STDIN_FILENO, &seq[1], 1);
            }
            tcsetattr(STDIN_FILENO, TCSANOW, &cur);
            if (n1 == 1 && n2 == 1 && seq[0] == '[') {
                switch (seq[1]) {
                    case 'A': return {Key::Up, 0};
                    case 'B': return {Key::Down, 0};
                    case 'C': return {Key::Right, 0};
                    case 'D': return {Key::Left, 0};
                    default:  return {Key::None, 0};
                }
            }
        }
        return {Key::Esc, 0};
    }
    if (c == '\r' || c == '\n') return {Key::Enter, 0};
    if (c == '\t') return {Key::Tab, 0};
    return {Key::Char, static_cast<char>(c)};
}

std::vector<AxisTarget> allowed_targets_for(AxisSource src) {
    std::vector<AxisTarget> out;
    for (int i = 0; i < static_cast<int>(AxisTarget::Count); ++i) {
        const auto t = static_cast<AxisTarget>(i);
        if (axis_target_allowed(src, t)) {
            out.push_back(t);
        }
    }
    return out;
}

constexpr std::array<ButtonSource, 24> kEditableButtons = {{
    ButtonSource::A,
    ButtonSource::B,
    ButtonSource::X,
    ButtonSource::Y,
    ButtonSource::LB,
    ButtonSource::RB,
    ButtonSource::LS,
    ButtonSource::RS,
    ButtonSource::Back,
    ButtonSource::Start,
    ButtonSource::Guide,
    ButtonSource::Up,
    ButtonSource::Down,
    ButtonSource::Left,
    ButtonSource::Right,
    ButtonSource::L4,
    ButtonSource::R4,
    ButtonSource::L5,
    ButtonSource::R5,
    ButtonSource::Quick,
    ButtonSource::LPadClick,
    ButtonSource::RPadClick,
    ButtonSource::LT,
    ButtonSource::RT,
}};

constexpr std::array<const char*, 7> kGyroActivations = {{
    "lt", "rpad-touch", "lpad-touch", "l4", "r4", "quick", "always",
}};

}  // namespace

int run_configure_tui(const std::string& profile_path) {
    const std::string path = profile_path.empty() ? default_profile_path() : profile_path;

    if (!isatty(STDIN_FILENO) || !isatty(STDOUT_FILENO)) {
        std::cerr << "Interactive configuration UI requires a terminal (TTY).\n"
                  << "Use CLI commands instead:\n"
                  << "  padrelay show\n"
                  << "  padrelay map l4 a\n"
                  << "  padrelay axis left-stick --deadzone 12 --curve precision\n";
        return 1;
    }

    const auto loaded = load_profile_file(path);
    if (!loaded.ok) {
        std::cerr << "Failed to load profile (" << path << "): " << loaded.error << "\n";
        return 1;
    }

    Profile defaults = Profile::defaults();
    Profile current = loaded.profile;
    bool dirty = false;
    bool confirm_quit = false;
    int tab = 0;  // 0 = Buttons, 1 = Axes & Rumble
    int sel_btn = 0;
    int sel_axis = 0;  // 0..kAxisSourceCount-1, plus kAxisSourceCount = rumble_scale
    std::string status = "Ready. Press [s] to save changes (live-reloaded by running relay).";

    TerminalRawGuard raw_guard;
    if (!raw_guard.active()) {
        std::cerr << "Failed to initialize terminal raw mode.\n";
        return 1;
    }

    auto render = [&]() {
        std::ostringstream os;
        os << "\x1b[2J\x1b[H";
        os << "\x1b[1;36m" << kAppName << " " << PADRELAY_LINUX_VERSION
           << " — Configuration UI\x1b[0m"
           << (dirty ? " \x1b[1;33m[modified]\x1b[0m" : " \x1b[32m[saved]\x1b[0m") << "\n";
        os << "Profile: " << path << "\n";

        // Tabs
        if (tab == 0) {
            os << "  \x1b[7m 1. Buttons \x1b[0m   2. Axes & Rumble\n";
        } else {
            os << "   1. Buttons   \x1b[7m 2. Axes & Rumble \x1b[0m\n";
        }
        os << "------------------------------------------------------------------------\n";

        if (tab == 0) {
            // Scroll window of 16 rows
            constexpr int kWindow = 16;
            const int total = static_cast<int>(kEditableButtons.size());
            int start = std::max(0, sel_btn - kWindow / 2);
            if (start + kWindow > total) {
                start = std::max(0, total - kWindow);
            }
            const int end = std::min(total, start + kWindow);

            os << "  Input        Label                -> Xbox Output       Mode\n";
            for (int i = start; i < end; ++i) {
                const ButtonSource src = kEditableButtons[static_cast<std::size_t>(i)];
                const auto idx = static_cast<std::size_t>(src);
                const ButtonBinding& b = current.buttons[idx];
                const bool changed = !(b == defaults.buttons[idx]);

                if (i == sel_btn) os << "\x1b[7m";
                os << (changed ? "* " : "  ")
                   << std::left << std::setw(12) << button_source_name(src) << " "
                   << std::setw(20) << button_source_label(src) << " -> "
                   << std::setw(17) << xbox_output_name(b.output) << " "
                   << button_mode_name(b.mode);
                if (b.mode == ButtonMode::Rapid) {
                    os << " (" << b.rate_hz << " Hz)";
                }
                if (i == sel_btn) os << "\x1b[0m";
                os << "\n";
            }
            os << "------------------------------------------------------------------------\n";
            os << "Keys: Up/Down select | Left/Right/Enter output | m mode | +/- rapid Hz\n"
               << "      u unassign | Tab switch tab | s save | r reset defaults | q quit\n";
        } else {
            const int total = static_cast<int>(kAxisSourceCount) + 1;
            os << "  Control        Target        DZ   Sens  Curve       Invert   Extra\n";
            for (int i = 0; i < total; ++i) {
                if (i < static_cast<int>(kAxisSourceCount)) {
                    const AxisSource src = static_cast<AxisSource>(i);
                    const auto& ax = current.axes[static_cast<std::size_t>(i)];
                    const bool changed = !(ax == defaults.axes[static_cast<std::size_t>(i)]);
                    if (i == sel_axis) os << "\x1b[7m";
                    os << (changed ? "* " : "  ")
                       << std::left << std::setw(14) << axis_source_name(src) << " "
                       << std::setw(13) << axis_target_name(ax.target) << " "
                       << std::setw(4) << (std::to_string(ax.deadzone) + "%") << " "
                       << std::setw(5) << (std::to_string(ax.sensitivity) + "%") << " "
                       << std::setw(11) << response_curve_name(ax.curve) << " "
                       << (ax.invert_x ? "X" : "-") << (ax.invert_y ? "Y" : "-") << "      ";
                    if (src == AxisSource::Gyro) {
                        os << "act=" << (ax.activation.empty() ? "always" : ax.activation);
                    } else if (src == AxisSource::LeftTrigger || src == AxisSource::RightTrigger ||
                               src == AxisSource::LeftPad || src == AxisSource::RightPad) {
                        os << "th=" << ax.threshold << "%";
                    }
                    if (i == sel_axis) os << "\x1b[0m";
                    os << "\n";
                } else {
                    const bool changed = current.rumble_scale != defaults.rumble_scale;
                    if (i == sel_axis) os << "\x1b[7m";
                    os << (changed ? "* " : "  ")
                       << std::left << std::setw(14) << "rumble_scale" << " "
                       << current.rumble_scale << "% (Left/Right or +/- to adjust)";
                    if (i == sel_axis) os << "\x1b[0m";
                    os << "\n";
                }
            }
            os << "------------------------------------------------------------------------\n";
            os << "Keys: Up/Down select | Left/Right/Enter target | d/D deadzone | v/V sens\n"
               << "      c curve | x/y invert | a gyro activation | Tab tab | s save | q quit\n";
        }

        os << "\n\x1b[36mStatus:\x1b[0m " << status << "\n";
        std::cout << os.str() << std::flush;
    };

    for (;;) {
        render();
        const KeyEvent ke = read_key();

        if (ke.key == Key::Tab) {
            tab = 1 - tab;
            confirm_quit = false;
            continue;
        }
        if (ke.key == Key::Esc || (ke.key == Key::Char && (ke.ch == 'q' || ke.ch == 'Q'))) {
            if (dirty && !confirm_quit) {
                confirm_quit = true;
                status = "Unsaved changes! Press [s] to save, or press [q] again to discard and quit.";
                continue;
            }
            break;
        }
        confirm_quit = false;

        if (ke.key == Key::Char && (ke.ch == 's' || ke.ch == 'S')) {
            std::string err;
            if (save_profile_file(path, current, &err)) {
                dirty = false;
                status = "Saved profile to " + path;
            } else {
                status = "Save failed: " + err;
            }
            continue;
        }
        if (ke.key == Key::Char && (ke.ch == 'r' || ke.ch == 'R')) {
            current = Profile::defaults();
            dirty = true;
            status = "Reset profile to Xbox 360 defaults (press [s] to save).";
            continue;
        }

        if (tab == 0) {
            const int total = static_cast<int>(kEditableButtons.size());
            const ButtonSource src = kEditableButtons[static_cast<std::size_t>(sel_btn)];
            ButtonBinding& b = current.buttons[static_cast<std::size_t>(src)];

            if (ke.key == Key::Up || (ke.key == Key::Char && ke.ch == 'k')) {
                sel_btn = (sel_btn - 1 + total) % total;
            } else if (ke.key == Key::Down || (ke.key == Key::Char && ke.ch == 'j')) {
                sel_btn = (sel_btn + 1) % total;
            } else if (ke.key == Key::Right || ke.key == Key::Enter) {
                const int next = (static_cast<int>(b.output) + 1) % static_cast<int>(XboxOutput::Count);
                b.output = static_cast<XboxOutput>(next);
                dirty = true;
                status = std::string(button_source_name(src)) + " -> " + xbox_output_name(b.output);
            } else if (ke.key == Key::Left) {
                const int prev = (static_cast<int>(b.output) - 1 + static_cast<int>(XboxOutput::Count)) %
                                 static_cast<int>(XboxOutput::Count);
                b.output = static_cast<XboxOutput>(prev);
                dirty = true;
                status = std::string(button_source_name(src)) + " -> " + xbox_output_name(b.output);
            } else if (ke.key == Key::Char && (ke.ch == 'u' || ke.ch == 'U')) {
                b.output = XboxOutput::None;
                b.mode = ButtonMode::Held;
                dirty = true;
                status = std::string(button_source_name(src)) + " unassigned.";
            } else if (ke.key == Key::Char && (ke.ch == 'm' || ke.ch == 'M')) {
                const int next = (static_cast<int>(b.mode) + 1) % static_cast<int>(ButtonMode::Count);
                b.mode = static_cast<ButtonMode>(next);
                dirty = true;
                status = std::string(button_source_name(src)) + " mode -> " + button_mode_name(b.mode);
            } else if (ke.key == Key::Char && (ke.ch == '+' || ke.ch == '=')) {
                b.rate_hz = std::clamp(b.rate_hz + 1, kMinRapidRate, kMaxRapidRate);
                dirty = true;
                status = std::string(button_source_name(src)) + " rapid rate -> " + std::to_string(b.rate_hz) + " Hz";
            } else if (ke.key == Key::Char && ke.ch == '-') {
                b.rate_hz = std::clamp(b.rate_hz - 1, kMinRapidRate, kMaxRapidRate);
                dirty = true;
                status = std::string(button_source_name(src)) + " rapid rate -> " + std::to_string(b.rate_hz) + " Hz";
            }
        } else {
            const int total = static_cast<int>(kAxisSourceCount) + 1;
            if (ke.key == Key::Up || (ke.key == Key::Char && ke.ch == 'k')) {
                sel_axis = (sel_axis - 1 + total) % total;
            } else if (ke.key == Key::Down || (ke.key == Key::Char && ke.ch == 'j')) {
                sel_axis = (sel_axis + 1) % total;
            } else if (sel_axis == static_cast<int>(kAxisSourceCount)) {
                if (ke.key == Key::Right || (ke.key == Key::Char && (ke.ch == '+' || ke.ch == '='))) {
                    current.rumble_scale = std::clamp(current.rumble_scale + 10, 0, 100);
                    dirty = true;
                    status = "Rumble scale -> " + std::to_string(current.rumble_scale) + "%";
                } else if (ke.key == Key::Left || (ke.key == Key::Char && ke.ch == '-')) {
                    current.rumble_scale = std::clamp(current.rumble_scale - 10, 0, 100);
                    dirty = true;
                    status = "Rumble scale -> " + std::to_string(current.rumble_scale) + "%";
                }
            } else {
                const AxisSource src = static_cast<AxisSource>(sel_axis);
                AxisConfig& ax = current.axes[static_cast<std::size_t>(sel_axis)];
                const auto allowed = allowed_targets_for(src);
                auto it = std::find(allowed.begin(), allowed.end(), ax.target);
                int idx = (it != allowed.end()) ? static_cast<int>(std::distance(allowed.begin(), it)) : 0;

                if (ke.key == Key::Right || ke.key == Key::Enter) {
                    ax.target = allowed[static_cast<std::size_t>((idx + 1) % static_cast<int>(allowed.size()))];
                    dirty = true;
                    status = std::string(axis_source_name(src)) + " target -> " + axis_target_name(ax.target);
                } else if (ke.key == Key::Left) {
                    ax.target = allowed[static_cast<std::size_t>((idx - 1 + static_cast<int>(allowed.size())) %
                                                                 static_cast<int>(allowed.size()))];
                    dirty = true;
                    status = std::string(axis_source_name(src)) + " target -> " + axis_target_name(ax.target);
                } else if (ke.key == Key::Char && ke.ch == 'd') {
                    ax.deadzone = std::clamp(ax.deadzone - 5, 0, 50);
                    dirty = true;
                    status = std::string(axis_source_name(src)) + " deadzone -> " + std::to_string(ax.deadzone) + "%";
                } else if (ke.key == Key::Char && ke.ch == 'D') {
                    ax.deadzone = std::clamp(ax.deadzone + 5, 0, 50);
                    dirty = true;
                    status = std::string(axis_source_name(src)) + " deadzone -> " + std::to_string(ax.deadzone) + "%";
                } else if (ke.key == Key::Char && ke.ch == 'v') {
                    ax.sensitivity = std::clamp(ax.sensitivity - 10, 25, 300);
                    dirty = true;
                    status = std::string(axis_source_name(src)) + " sensitivity -> " + std::to_string(ax.sensitivity) + "%";
                } else if (ke.key == Key::Char && ke.ch == 'V') {
                    ax.sensitivity = std::clamp(ax.sensitivity + 10, 25, 300);
                    dirty = true;
                    status = std::string(axis_source_name(src)) + " sensitivity -> " + std::to_string(ax.sensitivity) + "%";
                } else if (ke.key == Key::Char && (ke.ch == 'c' || ke.ch == 'C')) {
                    const int next = (static_cast<int>(ax.curve) + 1) % static_cast<int>(ResponseCurve::Count);
                    ax.curve = static_cast<ResponseCurve>(next);
                    dirty = true;
                    status = std::string(axis_source_name(src)) + " curve -> " + response_curve_name(ax.curve);
                } else if (ke.key == Key::Char && (ke.ch == 'x' || ke.ch == 'X')) {
                    ax.invert_x = !ax.invert_x;
                    dirty = true;
                    status = std::string(axis_source_name(src)) + " invert_x -> " + (ax.invert_x ? "true" : "false");
                } else if (ke.key == Key::Char && (ke.ch == 'y' || ke.ch == 'Y')) {
                    ax.invert_y = !ax.invert_y;
                    dirty = true;
                    status = std::string(axis_source_name(src)) + " invert_y -> " + (ax.invert_y ? "true" : "false");
                } else if (ke.key == Key::Char && (ke.ch == 'a' || ke.ch == 'A') && src == AxisSource::Gyro) {
                    int cur_a = 0;
                    for (int k = 0; k < static_cast<int>(kGyroActivations.size()); ++k) {
                        if (ax.activation == kGyroActivations[static_cast<std::size_t>(k)]) {
                            cur_a = k;
                            break;
                        }
                    }
                    ax.activation = kGyroActivations[static_cast<std::size_t>((cur_a + 1) %
                                                                              static_cast<int>(kGyroActivations.size()))];
                    dirty = true;
                    status = "Gyro activation -> " + ax.activation;
                }
            }
        }
    }

    return 0;
}

}  // namespace padrelay
