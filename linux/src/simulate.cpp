#include "simulate.hpp"

#include "mapping.hpp"

#include <algorithm>
#include <sstream>
#include <vector>

namespace padrelay {

std::string format_xbox_report(const XboxReport& r) {
    std::ostringstream os;
    os << "buttons=[";
    bool first = true;
    struct NamedBit {
        uint16_t bit;
        const char* name;
    };
    constexpr NamedBit kBits[] = {
        {kXboxBitA, "A"},         {kXboxBitB, "B"},       {kXboxBitX, "X"},
        {kXboxBitY, "Y"},         {kXboxBitLB, "LB"},     {kXboxBitRB, "RB"},
        {kXboxBitBack, "Back"},   {kXboxBitStart, "Start"}, {kXboxBitGuide, "Guide"},
        {kXboxBitLS, "LS"},       {kXboxBitRS, "RS"},     {kXboxBitUp, "Up"},
        {kXboxBitDown, "Down"},   {kXboxBitLeft, "Left"}, {kXboxBitRight, "Right"},
    };
    for (const auto& nb : kBits) {
        if (r.buttons & nb.bit) {
            if (!first) os << ",";
            os << nb.name;
            first = false;
        }
    }
    os << "] L=(" << r.left_x << "," << r.left_y << ")"
       << " R=(" << r.right_x << "," << r.right_y << ")"
       << " LT=" << static_cast<int>(r.left_trigger)
       << " RT=" << static_cast<int>(r.right_trigger)
       << " HAT=(" << static_cast<int>(r.hat_x) << "," << static_cast<int>(r.hat_y) << ")";
    return os.str();
}

int run_simulation_script(const Profile& profile, std::istream& in,
                          std::ostream& out, std::ostream& err) {
    MappingEngine engine(profile);
    RawControllerFrame frame{};
    uint64_t now_ms = 0;
    XboxReport last = engine.update(frame, now_ms);

    std::string line;
    int line_no = 0;
    int checks = 0;

    while (std::getline(in, line)) {
        ++line_no;
        const auto hash = line.find('#');
        if (hash != std::string::npos) {
            line.erase(hash);
        }
        std::istringstream ls(line);
        std::string cmd;
        if (!(ls >> cmd)) {
            continue;
        }
        cmd = to_lower_ascii(cmd);

        if (cmd == "press" || cmd == "release") {
            std::string btn_name;
            if (!(ls >> btn_name)) {
                err << "line " << line_no << ": missing button name\n";
                return 1;
            }
            const auto src = parse_button_source(btn_name);
            if (!src) {
                err << "line " << line_no << ": unknown button '" << btn_name << "'\n";
                return 1;
            }
            frame.buttons[static_cast<std::size_t>(*src)] = (cmd == "press");
            last = engine.update(frame, now_ms);
        } else if (cmd == "axis") {
            std::string ax;
            int val = 0;
            if (!(ls >> ax >> val)) {
                err << "line " << line_no << ": usage: axis <lx|ly|rx|ry|lt|rt> <value>\n";
                return 1;
            }
            ax = to_lower_ascii(ax);
            if (ax == "lx" || ax == "left_x") frame.left_x = static_cast<int16_t>(std::clamp(val, -32768, 32767));
            else if (ax == "ly" || ax == "left_y") frame.left_y = static_cast<int16_t>(std::clamp(val, -32768, 32767));
            else if (ax == "rx" || ax == "right_x") frame.right_x = static_cast<int16_t>(std::clamp(val, -32768, 32767));
            else if (ax == "ry" || ax == "right_y") frame.right_y = static_cast<int16_t>(std::clamp(val, -32768, 32767));
            else if (ax == "lt" || ax == "left_trigger") frame.left_trigger = static_cast<int16_t>(std::clamp(val, 0, 32767));
            else if (ax == "rt" || ax == "right_trigger") frame.right_trigger = static_cast<int16_t>(std::clamp(val, 0, 32767));
            else {
                err << "line " << line_no << ": unknown axis '" << ax << "'\n";
                return 1;
            }
            last = engine.update(frame, now_ms);
        } else if (cmd == "pad") {
            std::string side, state;
            if (!(ls >> side >> state)) {
                err << "line " << line_no << ": usage: pad <left|right> <down|up> [x] [y]\n";
                return 1;
            }
            side = to_lower_ascii(side);
            state = to_lower_ascii(state);
            TouchpadInput& pad = (side == "left") ? frame.left_pad : frame.right_pad;
            if (side != "left" && side != "right") {
                err << "line " << line_no << ": pad side must be 'left' or 'right'\n";
                return 1;
            }
            if (state == "down") {
                float x = 0.5f, y = 0.5f;
                ls >> x >> y;
                pad.touching = true;
                pad.x = std::clamp(x, 0.0f, 1.0f);
                pad.y = std::clamp(y, 0.0f, 1.0f);
            } else if (state == "up") {
                pad.touching = false;
            } else {
                err << "line " << line_no << ": pad state must be 'down' or 'up'\n";
                return 1;
            }
            last = engine.update(frame, now_ms);
        } else if (cmd == "gyro") {
            float gx = 0.0f, gy = 0.0f, gz = 0.0f;
            if (!(ls >> gx >> gy >> gz)) {
                err << "line " << line_no << ": usage: gyro <x> <y> <z>\n";
                return 1;
            }
            frame.gyro_x = gx;
            frame.gyro_y = gy;
            frame.gyro_z = gz;
            last = engine.update(frame, now_ms);
        } else if (cmd == "advance" || cmd == "wait") {
            uint64_t dt = 0;
            if (!(ls >> dt)) {
                err << "line " << line_no << ": usage: advance <ms>\n";
                return 1;
            }
            now_ms += dt;
            last = engine.update(frame, now_ms);
        } else if (cmd == "step") {
            last = engine.update(frame, now_ms);
        } else if (cmd == "print") {
            out << "t=" << now_ms << "ms " << format_xbox_report(last) << "\n";
        } else if (cmd == "expect_btn") {
            std::string xbox_name;
            int expected = 0;
            if (!(ls >> xbox_name >> expected)) {
                err << "line " << line_no << ": usage: expect_btn <output> <0|1>\n";
                return 1;
            }
            const auto xo = parse_xbox_output(xbox_name);
            if (!xo || *xo == XboxOutput::None) {
                err << "line " << line_no << ": unknown Xbox button '" << xbox_name << "'\n";
                return 1;
            }
            ++checks;
            bool actual = false;
            if (*xo == XboxOutput::LT) {
                actual = (last.left_trigger >= 250);
            } else if (*xo == XboxOutput::RT) {
                actual = (last.right_trigger >= 250);
            } else {
                actual = (last.buttons & xbox_output_button_bit(*xo)) != 0;
            }
            if (actual != (expected != 0)) {
                err << "line " << line_no << ": expect_btn " << xbox_name << " == " << expected
                    << " failed (got " << (actual ? 1 : 0) << "; " << format_xbox_report(last) << ")\n";
                return 1;
            }
        } else if (cmd == "expect_axis") {
            std::string ax;
            int min_v = 0, max_v = 0;
            if (!(ls >> ax >> min_v >> max_v)) {
                err << "line " << line_no << ": usage: expect_axis <lx|ly|rx|ry|lt|rt|hat_x|hat_y> <min> <max>\n";
                return 1;
            }
            ax = to_lower_ascii(ax);
            int actual = 0;
            if (ax == "lx") actual = last.left_x;
            else if (ax == "ly") actual = last.left_y;
            else if (ax == "rx") actual = last.right_x;
            else if (ax == "ry") actual = last.right_y;
            else if (ax == "lt") actual = last.left_trigger;
            else if (ax == "rt") actual = last.right_trigger;
            else if (ax == "hat_x") actual = last.hat_x;
            else if (ax == "hat_y") actual = last.hat_y;
            else {
                err << "line " << line_no << ": unknown axis '" << ax << "'\n";
                return 1;
            }
            ++checks;
            if (actual < min_v || actual > max_v) {
                err << "line " << line_no << ": expect_axis " << ax << " in [" << min_v << ", " << max_v
                    << "] failed (got " << actual << "; " << format_xbox_report(last) << ")\n";
                return 1;
            }
        } else {
            err << "line " << line_no << ": unknown command '" << cmd << "'\n";
            return 1;
        }
    }

    out << "Simulation complete (" << checks << " check(s) passed).\n";
    return 0;
}

int run_builtin_simulation(const Profile& profile, std::ostream& out) {
    MappingEngine engine(profile);
    out << "Simulating profile '" << profile.name << "' (2026 Steam Controller -> Xbox 360):\n";

    uint64_t t = 0;
    const ButtonSource sample_buttons[] = {
        ButtonSource::A, ButtonSource::B, ButtonSource::X, ButtonSource::Y,
        ButtonSource::LB, ButtonSource::RB, ButtonSource::L4, ButtonSource::R4,
        ButtonSource::L5, ButtonSource::R5, ButtonSource::Quick,
        ButtonSource::LPadClick, ButtonSource::RPadClick,
    };

    for (ButtonSource src : sample_buttons) {
        RawControllerFrame f{};
        f.buttons[static_cast<std::size_t>(src)] = true;
        t += 10;
        const XboxReport r = engine.update(f, t);
        out << "  press " << button_source_name(src) << " -> " << format_xbox_report(r) << "\n";
        RawControllerFrame empty{};
        t += 10;
        engine.update(empty, t);
    }

    {
        RawControllerFrame f{};
        f.left_x = 32767;
        f.right_y = -32768;
        f.left_trigger = 16384;
        f.right_trigger = 32767;
        t += 10;
        const XboxReport r = engine.update(f, t);
        out << "  analog sticks+triggers -> " << format_xbox_report(r) << "\n";
    }

    return 0;
}

}  // namespace padrelay
