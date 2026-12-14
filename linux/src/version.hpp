#pragma once

#include <string>

#ifndef PADRELAY_LINUX_VERSION
#define PADRELAY_LINUX_VERSION "0.1.0-linux"
#endif

#ifndef PADRELAY_GIT_COMMIT
#define PADRELAY_GIT_COMMIT "unknown"
#endif

#ifndef PADRELAY_SDL_PIN
#define PADRELAY_SDL_PIN "ea3042350d3aac4b83ae83047185ba703d8f0a5c"
#endif

namespace padrelay {

inline constexpr const char* kAppName = "PadRelay";
inline constexpr const char* kAppEdition = "Linux";
inline constexpr const char* kLicenseSummary =
    "GNU General Public License, version 3 or later (GPL-3.0-or-later)";
inline constexpr const char* kCopyrightSummary =
    "Copyright (C) 2026 PadRelay contributors. Based on SISR by Peter Repukat.";
inline constexpr const char* kSourceUrl = "https://github.com/DeusesPR/PadRelay";

inline std::string version_banner() {
    std::string out = std::string(kAppName) + " " + PADRELAY_LINUX_VERSION + " (" + kAppEdition;
    if (std::string(PADRELAY_GIT_COMMIT) != "unknown" && std::string(PADRELAY_GIT_COMMIT) != "") {
        out += ", ";
        out += PADRELAY_GIT_COMMIT;
    }
    out += ")\n";
    out += "Native Xbox 360 gamepad relay for the 2026 Steam Controller on Linux.\n";
    out += std::string(kCopyrightSummary) + "\n";
    out += std::string(kLicenseSummary) + "\n";
    out += "Source: " + std::string(kSourceUrl) + "\n";
    return out;
}

}  // namespace padrelay
