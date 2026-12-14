#pragma once

#include <string>

namespace padrelay {

// Interactive native terminal configuration UI (pure POSIX termios + ANSI; no external libs).
int run_configure_tui(const std::string& profile_path);

}  // namespace padrelay
