#pragma once

#include <string>

namespace padrelay {

inline constexpr const char* kSteamTritonDevicesFilter =
    "0x28de/0x1302,0x28de/0x1303,0x28de/0x1304,0x28de/0x1305";

struct RelayOptions {
    std::string profile_path;
    int max_players = 4;
    bool verbose = false;
    bool watch_profile = true;
};

int run_relay(const RelayOptions& opts);
int list_devices();
int run_doctor(const std::string& profile_path);

}  // namespace padrelay
