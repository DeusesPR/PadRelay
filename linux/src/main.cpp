#include "controls.hpp"
#include "preview.hpp"
#include "profile.hpp"
#include "sdl_relay.hpp"
#include "simulate.hpp"
#include "tui.hpp"
#include "version.hpp"

#include <algorithm>
#include <cstdlib>
#include <fstream>
#include <iomanip>
#include <iostream>
#include <string>
#include <string_view>
#include <vector>

namespace padrelay {

namespace {

void print_usage(std::ostream& os) {
    os << "PadRelay for Linux (" << PADRELAY_LINUX_VERSION << ") — 2026 Steam Controller to Xbox 360 relay\n\n"
       << "Usage:\n"
       << "  padrelay [run] [--profile PATH] [--max-players 1..4] [--verbose] [--no-watch]\n"
       << "  padrelay configure [--profile PATH]\n"
       << "  padrelay map <input> <output> [--mode held|toggle|rapid] [--rate 1..25] [--profile PATH]\n"
       << "  padrelay axis <source> [--target TARGET] [--deadzone 0..50] [--sensitivity 25..300]\n"
       << "                         [--curve linear|precision|aggressive] [--invert-x on|off]\n"
       << "                         [--invert-y on|off] [--threshold 10..95] [--activation SRC]\n"
       << "                         [--profile PATH]\n"
       << "  padrelay rumble <0..100> [--profile PATH]\n"
       << "  padrelay show [--profile PATH]\n"
       << "  padrelay reset [--profile PATH]\n"
       << "  padrelay devices\n"
       << "  padrelay doctor [--profile PATH]\n"
       << "  padrelay simulate [--profile PATH] [--script PATH|-]\n"
       << "  padrelay preview [--profile PATH]\n"
       << "  padrelay version\n"
       << "  padrelay help\n\n"
       << "Examples:\n"
       << "  padrelay doctor                     Check /dev/uinput and hidraw permissions\n"
       << "  padrelay run                        Start relaying USB/puck/BLE controllers\n"
       << "  padrelay configure                  Open interactive terminal configuration UI\n"
       << "  padrelay map l4 a                   Bind rear paddle L4 to Xbox A\n"
       << "  padrelay map r4 b --mode rapid --rate 12\n"
       << "  padrelay axis gyro --target right-stick --activation lt --sensitivity 120\n";
}

bool parse_bool_flag(std::string_view v, bool* out) {
    const std::string lower = to_lower_ascii(v);
    if (lower == "1" || lower == "on" || lower == "true" || lower == "yes") {
        *out = true;
        return true;
    }
    if (lower == "0" || lower == "off" || lower == "false" || lower == "no") {
        *out = false;
        return true;
    }
    return false;
}

bool parse_int_arg(const std::string& s, int* out) {
    try {
        std::size_t pos = 0;
        const int val = std::stoi(s, &pos);
        if (pos != s.size()) return false;
        *out = val;
        return true;
    } catch (...) {
        return false;
    }
}

int cmd_show(const std::string& profile_path) {
    const std::string path = profile_path.empty() ? default_profile_path() : profile_path;
    const auto loaded = load_profile_file(path);
    if (!loaded.ok) {
        std::cerr << "Error loading profile (" << path << "): " << loaded.error << "\n";
        return 1;
    }
    std::cout << "# Profile path: " << path << "\n";
    std::cout << serialize_profile_text(loaded.profile);
    return 0;
}

int cmd_reset(const std::string& profile_path) {
    const std::string path = profile_path.empty() ? default_profile_path() : profile_path;
    std::string err;
    if (!save_profile_file(path, Profile::defaults(), &err)) {
        std::cerr << "Error saving default profile: " << err << "\n";
        return 1;
    }
    std::cout << "Reset profile to Xbox 360 defaults: " << path << "\n";
    return 0;
}

int cmd_map(const std::vector<std::string>& args) {
    std::string profile_path;
    std::vector<std::string> positional;
    ButtonMode mode = ButtonMode::Held;
    bool mode_set = false;
    int rate = kDefaultRapidRate;
    bool rate_set = false;

    for (std::size_t i = 0; i < args.size(); ++i) {
        if (args[i] == "--profile" && i + 1 < args.size()) {
            profile_path = args[++i];
        } else if (args[i] == "--mode" && i + 1 < args.size()) {
            const auto parsed = parse_button_mode(args[++i]);
            if (!parsed) {
                std::cerr << "Unknown mode '" << args[i] << "'. Expected held, toggle, or rapid.\n";
                return 1;
            }
            mode = *parsed;
            mode_set = true;
        } else if (args[i] == "--rate" && i + 1 < args.size()) {
            if (!parse_int_arg(args[++i], &rate) || rate < kMinRapidRate || rate > kMaxRapidRate) {
                std::cerr << "Rapid rate must be an integer between " << kMinRapidRate << " and " << kMaxRapidRate << ".\n";
                return 1;
            }
            rate_set = true;
        } else if (!args[i].empty() && args[i][0] == '-') {
            std::cerr << "Unknown option for 'map': " << args[i] << "\n";
            return 1;
        } else {
            positional.push_back(args[i]);
        }
    }

    if (positional.size() != 2) {
        std::cerr << "Usage: padrelay map <input> <output> [--mode held|toggle|rapid] [--rate 1..25] [--profile PATH]\n";
        return 1;
    }

    const auto src = parse_button_source(positional[0]);
    if (!src) {
        std::cerr << "Unknown Steam Controller input '" << positional[0] << "'.\n";
        return 1;
    }
    const auto out = parse_xbox_output(positional[1]);
    if (!out) {
        std::cerr << "Unknown Xbox output '" << positional[1] << "'.\n";
        return 1;
    }

    const std::string path = profile_path.empty() ? default_profile_path() : profile_path;
    const auto loaded = load_profile_file(path);
    if (!loaded.ok) {
        std::cerr << "Failed to load profile: " << loaded.error << "\n";
        return 1;
    }

    Profile p = loaded.profile;
    ButtonBinding& b = p.buttons[static_cast<std::size_t>(*src)];
    b.output = *out;
    if (mode_set) {
        b.mode = mode;
    } else if (*out == XboxOutput::None) {
        b.mode = ButtonMode::Held;
    }
    if (rate_set) {
        b.rate_hz = rate;
    }

    std::string err;
    if (!save_profile_file(path, p, &err)) {
        std::cerr << "Failed to save profile: " << err << "\n";
        return 1;
    }

    std::cout << "Mapped " << button_source_name(*src) << " -> " << xbox_output_name(b.output)
              << " (mode=" << button_mode_name(b.mode);
    if (b.mode == ButtonMode::Rapid) {
        std::cout << ", rate=" << b.rate_hz << "Hz";
    }
    std::cout << ") in " << path << "\n";
    return 0;
}

int cmd_axis(const std::vector<std::string>& args) {
    if (args.empty()) {
        std::cerr << "Usage: padrelay axis <source> [--target ...] [--deadzone 0..50] [--sensitivity 25..300]\n"
                  << "                     [--curve linear|precision|aggressive] [--invert-x on|off]\n"
                  << "                     [--invert-y on|off] [--threshold 10..95] [--activation SRC] [--profile PATH]\n";
        return 1;
    }

    const auto src = parse_axis_source(args[0]);
    if (!src) {
        std::cerr << "Unknown axis source '" << args[0] << "'. Valid: left-stick, right-stick, left-trigger, right-trigger, left-pad, right-pad, gyro.\n";
        return 1;
    }

    std::string profile_path;
    for (std::size_t i = 1; i < args.size(); ++i) {
        if (args[i] == "--profile" && i + 1 < args.size()) {
            profile_path = args[++i];
        }
    }

    const std::string path = profile_path.empty() ? default_profile_path() : profile_path;
    const auto loaded = load_profile_file(path);
    if (!loaded.ok) {
        std::cerr << "Failed to load profile: " << loaded.error << "\n";
        return 1;
    }

    Profile p = loaded.profile;
    AxisConfig& cfg = p.axes[static_cast<std::size_t>(*src)];
    bool modified = false;

    for (std::size_t i = 1; i < args.size(); ++i) {
        if (args[i] == "--profile" && i + 1 < args.size()) {
            ++i;
        } else if (args[i] == "--target" && i + 1 < args.size()) {
            const auto t = parse_axis_target(args[++i]);
            if (!t || !axis_target_allowed(*src, *t)) {
                std::cerr << "Unsupported target '" << args[i] << "' for " << axis_source_name(*src) << ".\n";
                return 1;
            }
            cfg.target = *t;
            modified = true;
        } else if (args[i] == "--deadzone" && i + 1 < args.size()) {
            int v = 0;
            if (!parse_int_arg(args[++i], &v) || v < 0 || v > 50) {
                std::cerr << "Deadzone must be between 0 and 50.\n";
                return 1;
            }
            cfg.deadzone = v;
            modified = true;
        } else if (args[i] == "--sensitivity" && i + 1 < args.size()) {
            int v = 0;
            if (!parse_int_arg(args[++i], &v) || v < 25 || v > 300) {
                std::cerr << "Sensitivity must be between 25 and 300.\n";
                return 1;
            }
            cfg.sensitivity = v;
            modified = true;
        } else if (args[i] == "--curve" && i + 1 < args.size()) {
            const auto c = parse_response_curve(args[++i]);
            if (!c) {
                std::cerr << "Unknown curve '" << args[i] << "'. Expected linear, precision, or aggressive.\n";
                return 1;
            }
            cfg.curve = *c;
            modified = true;
        } else if (args[i] == "--invert-x" && i + 1 < args.size()) {
            bool b = false;
            if (!parse_bool_flag(args[++i], &b)) {
                std::cerr << "Expected on/off for --invert-x.\n";
                return 1;
            }
            cfg.invert_x = b;
            modified = true;
        } else if (args[i] == "--invert-y" && i + 1 < args.size()) {
            bool b = false;
            if (!parse_bool_flag(args[++i], &b)) {
                std::cerr << "Expected on/off for --invert-y.\n";
                return 1;
            }
            cfg.invert_y = b;
            modified = true;
        } else if (args[i] == "--threshold" && i + 1 < args.size()) {
            int v = 0;
            if (!parse_int_arg(args[++i], &v) || v < 10 || v > 95) {
                std::cerr << "Threshold must be between 10 and 95.\n";
                return 1;
            }
            cfg.threshold = v;
            modified = true;
        } else if (args[i] == "--activation" && i + 1 < args.size()) {
            const std::string lower = to_lower_ascii(args[++i]);
            if (lower != "always" && !parse_button_source(lower).has_value()) {
                std::cerr << "Unknown activation source '" << args[i] << "'.\n";
                return 1;
            }
            cfg.activation = lower;
            modified = true;
        } else {
            std::cerr << "Unknown or incomplete option for 'axis': " << args[i] << "\n";
            return 1;
        }
    }

    if (!modified) {
        std::cout << axis_source_name(*src)
                  << ": target=" << axis_target_name(cfg.target)
                  << " deadzone=" << cfg.deadzone << "%"
                  << " sensitivity=" << cfg.sensitivity << "%"
                  << " curve=" << response_curve_name(cfg.curve)
                  << " invert_x=" << (cfg.invert_x ? "true" : "false")
                  << " invert_y=" << (cfg.invert_y ? "true" : "false")
                  << " threshold=" << cfg.threshold << "%";
        if (!cfg.activation.empty()) {
            std::cout << " activation=" << cfg.activation;
        }
        std::cout << "\n";
        return 0;
    }

    std::string err;
    if (!save_profile_file(path, p, &err)) {
        std::cerr << "Failed to save profile: " << err << "\n";
        return 1;
    }

    std::cout << "Updated " << axis_source_name(*src) << " -> target=" << axis_target_name(cfg.target)
              << " in " << path << "\n";
    return 0;
}

int cmd_rumble(const std::vector<std::string>& args) {
    std::string profile_path;
    int scale = -1;
    for (std::size_t i = 0; i < args.size(); ++i) {
        if (args[i] == "--profile" && i + 1 < args.size()) {
            profile_path = args[++i];
        } else if (scale < 0) {
            if (!parse_int_arg(args[i], &scale) || scale < 0 || scale > 100) {
                std::cerr << "Rumble scale must be 0..100.\n";
                return 1;
            }
        } else {
            std::cerr << "Unexpected argument for 'rumble': " << args[i] << "\n";
            return 1;
        }
    }
    if (scale < 0) {
        std::cerr << "Usage: padrelay rumble <0..100> [--profile PATH]\n";
        return 1;
    }

    const std::string path = profile_path.empty() ? default_profile_path() : profile_path;
    const auto loaded = load_profile_file(path);
    if (!loaded.ok) {
        std::cerr << "Failed to load profile: " << loaded.error << "\n";
        return 1;
    }
    Profile p = loaded.profile;
    p.rumble_scale = scale;
    std::string err;
    if (!save_profile_file(path, p, &err)) {
        std::cerr << "Failed to save profile: " << err << "\n";
        return 1;
    }
    std::cout << "Set rumble_scale = " << scale << "% in " << path << "\n";
    return 0;
}

int cmd_simulate(const std::vector<std::string>& args) {
    std::string profile_path;
    std::string script_path;
    for (std::size_t i = 0; i < args.size(); ++i) {
        if (args[i] == "--profile" && i + 1 < args.size()) {
            profile_path = args[++i];
        } else if (args[i] == "--script" && i + 1 < args.size()) {
            script_path = args[++i];
        } else {
            std::cerr << "Unknown option for 'simulate': " << args[i] << "\n";
            return 1;
        }
    }

    const std::string path = profile_path.empty() ? default_profile_path() : profile_path;
    const auto loaded = load_profile_file(path);
    if (!loaded.ok) {
        std::cerr << "Failed to load profile: " << loaded.error << "\n";
        return 1;
    }

    if (script_path.empty()) {
        return run_builtin_simulation(loaded.profile, std::cout);
    }
    if (script_path == "-") {
        return run_simulation_script(loaded.profile, std::cin, std::cout, std::cerr);
    }
    std::ifstream in(script_path);
    if (!in) {
        std::cerr << "Could not open simulation script: " << script_path << "\n";
        return 1;
    }
    return run_simulation_script(loaded.profile, in, std::cout, std::cerr);
}

int cmd_run(const std::vector<std::string>& args) {
    RelayOptions opts;
    for (std::size_t i = 0; i < args.size(); ++i) {
        if (args[i] == "--profile" && i + 1 < args.size()) {
            opts.profile_path = args[++i];
        } else if (args[i] == "--max-players" && i + 1 < args.size()) {
            int n = 4;
            if (!parse_int_arg(args[++i], &n) || n < 1 || n > 4) {
                std::cerr << "--max-players must be between 1 and 4.\n";
                return 1;
            }
            opts.max_players = n;
        } else if (args[i] == "--verbose" || args[i] == "-v") {
            opts.verbose = true;
        } else if (args[i] == "--no-watch") {
            opts.watch_profile = false;
        } else {
            std::cerr << "Unknown option for 'run': " << args[i] << "\n";
            return 1;
        }
    }
    return run_relay(opts);
}

int cmd_preview(const std::vector<std::string>& args) {
    PreviewOptions opts;
    for (std::size_t i = 0; i < args.size(); ++i) {
        if (args[i] == "--profile" && i + 1 < args.size()) {
            opts.profile_path = args[++i];
        } else {
            std::cerr << "Unknown option for 'preview': " << args[i] << "\n";
            return 1;
        }
    }
    return run_preview(opts);
}

}  // namespace

}  // namespace padrelay

int main(int argc, char** argv) {
    using namespace padrelay;

    std::vector<std::string> args;
    for (int i = 1; i < argc; ++i) {
        args.emplace_back(argv[i]);
    }

    if (args.empty()) {
        return cmd_run({});
    }

    const std::string cmd = to_lower_ascii(args[0]);
    std::vector<std::string> rest(args.begin() + 1, args.end());

    if (cmd == "help" || cmd == "--help" || cmd == "-h") {
        print_usage(std::cout);
        return 0;
    }
    if (cmd == "version" || cmd == "--version" || cmd == "-V") {
        std::cout << version_banner();
        return 0;
    }
    if (cmd == "run") {
        return cmd_run(rest);
    }
    if (cmd == "configure" || cmd == "config" || cmd == "ui") {
        std::string profile_path;
        for (std::size_t i = 0; i < rest.size(); ++i) {
            if (rest[i] == "--profile" && i + 1 < rest.size()) {
                profile_path = rest[++i];
            } else {
                std::cerr << "Unknown option for 'configure': " << rest[i] << "\n";
                return 1;
            }
        }
        return run_configure_tui(profile_path);
    }
    if (cmd == "map") {
        return cmd_map(rest);
    }
    if (cmd == "axis") {
        return cmd_axis(rest);
    }
    if (cmd == "rumble") {
        return cmd_rumble(rest);
    }
    if (cmd == "show") {
        std::string profile_path;
        for (std::size_t i = 0; i < rest.size(); ++i) {
            if (rest[i] == "--profile" && i + 1 < rest.size()) {
                profile_path = rest[++i];
            } else {
                std::cerr << "Unknown option for 'show': " << rest[i] << "\n";
                return 1;
            }
        }
        return cmd_show(profile_path);
    }
    if (cmd == "reset") {
        std::string profile_path;
        for (std::size_t i = 0; i < rest.size(); ++i) {
            if (rest[i] == "--profile" && i + 1 < rest.size()) {
                profile_path = rest[++i];
            } else {
                std::cerr << "Unknown option for 'reset': " << rest[i] << "\n";
                return 1;
            }
        }
        return cmd_reset(profile_path);
    }
    if (cmd == "devices") {
        return list_devices();
    }
    if (cmd == "doctor") {
        std::string profile_path;
        for (std::size_t i = 0; i < rest.size(); ++i) {
            if (rest[i] == "--profile" && i + 1 < rest.size()) {
                profile_path = rest[++i];
            } else {
                std::cerr << "Unknown option for 'doctor': " << rest[i] << "\n";
                return 1;
            }
        }
        return run_doctor(profile_path);
    }
    if (cmd == "simulate" || cmd == "sim") {
        return cmd_simulate(rest);
    }
    if (cmd == "preview") {
        return cmd_preview(rest);
    }

    // If the user passed flags directly (e.g. `padrelay --profile foo.conf`), treat as `run`
    if (!cmd.empty() && cmd[0] == '-') {
        return cmd_run(args);
    }

    std::cerr << "Unknown command '" << args[0] << "'. Run 'padrelay help' for usage.\n";
    return 1;
}
