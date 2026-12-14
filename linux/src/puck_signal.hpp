#pragma once

#include <array>
#include <cstdint>
#include <fcntl.h>
#include <linux/hidraw.h>
#include <string_view>
#include <sys/ioctl.h>
#include <unistd.h>

namespace padrelay {

// Only read a second handle to the exact Valve puck interface SDL opened.
// Never probe unrelated devices or request a feature report.
class PuckSignal {
    int fd_ = -1;
    int level_ = 0;
    uint64_t at_ = 0;
public:
    PuckSignal() = default;
    PuckSignal(const PuckSignal&) = delete;
    PuckSignal& operator=(const PuckSignal&) = delete;
    ~PuckSignal() { reset(); }

    void reset() {
        if (fd_ >= 0) close(fd_);
        fd_ = -1;
        level_ = 0;
    }
    void attach(const char* path, uint16_t product) {
        reset();
        if (!path || (product != 0x1304 && product != 0x1305)) return;
        const std::string_view name(path);
        if (!name.starts_with("/dev/hidraw") || name.size() <= 11 ||
            name.find_first_not_of("0123456789", 11) != std::string_view::npos) return;
        fd_ = open(path, O_RDONLY | O_CLOEXEC | O_NONBLOCK | O_NOFOLLOW);
        hidraw_devinfo id{};
        if (fd_ >= 0 && (ioctl(fd_, HIDIOCGRAWINFO, &id) < 0 ||
                        id.vendor != 0x28de || id.product != product)) reset();
    }
    static int parse(const uint8_t* buf, int bytes) {
        if (bytes < 13 || buf[0] != 0x7b || buf[9] <= 128) return 0;
        return int(buf[9]) - 256;
    }
    int sample(uint64_t now) {
        if (fd_ < 0) return 0;
        std::array<uint8_t, 256> buf;
        for (int i=0; i<16; ++i) {
            auto n = read(fd_, buf.data(), buf.size());
            if (n <= 0) break;
            if (const int value = parse(buf.data(), int(n))) {
                level_ = value;
                at_ = now;
            }
        }
        return now - at_ < 6500 ? level_ : 0;
    }
};
} // namespace padrelay
