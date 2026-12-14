# Timed delivery in PadRelay Next

This test follows a synthetic press or release from the mapper to a simulated reader. Each transport carried **175,000 button changes** in 700,000 mapper calls. All arrived in order. No game, controller, wireless connection, real driver, display, or editor was in the timing path. These numbers cannot predict end-to-end latency in a game.

## Recorded sample

The [Windows CSV](windows-delivery.csv) and [Linux CSV](linux-delivery.csv) contain five runs of 20 seconds per row on the same Ryzen 9 9900X. The development build used the release profile, Rust 1.100.1, Windows build 26300 and Linux 6.18 under WSL2. These are observations on one host with ordinary scheduling, including time spent waiting for other processes.

- **xbox_queue** reads the native Windows queue through a report encoder in the same process, before USB/IP.
- **usbip_loopback** adds the native Windows USB/IP endpoint and a local TCP client standing in for the driver.
- **evdev_socket** uses the Linux Xbox output writer with a private datagram socket in place of `/dev/uinput`. The reader parses each batch through `SYN_REPORT`.

A socket, a memory queue and the kernel driver have different costs. Use the same reader and machine when comparing changes. The Windows and Linux transports measure different work.

| Reader | Pads | CPU, one core | Submit p99 | Reader p99 | Slowest read | Reads ≥1 ms | Reads ≥4 ms |
|---|---:|---:|---:|---:|---:|---:|---:|
| xbox_queue | 1 | 0.70% | 13.7 µs | 28.0 µs | 0.391 ms | 0 | 0 |
| usbip_loopback | 1 | 3.67% | 12.9 µs | 165.1 µs | 0.361 ms | 0 | 0 |
| xbox_queue | 2 | 1.09% | 11.4 µs | 26.2 µs | 0.569 ms | 0 | 0 |
| usbip_loopback | 2 | 6.95% | 12.0 µs | 146.2 µs | 0.449 ms | 0 | 0 |
| xbox_queue | 4 | 1.72% | 11.1 µs | 23.8 µs | 1.178 ms | 2 | 0 |
| usbip_loopback | 4 | 13.36% | 10.9 µs | 123.2 µs | 1.830 ms | 3 | 0 |
| evdev_socket | 1 | 1.97% | 50.3 µs | 95.4 µs | 2.580 ms | 1 | 0 |
| evdev_socket | 2 | 5.46% | 44.9 µs | 83.2 µs | 0.690 ms | 0 | 0 |
| evdev_socket | 4 | 15.31% | 45.4 µs | 83.6 µs | 0.893 ms | 0 | 0 |

CPU and p99 are medians of the five run values. CPU is process time divided by elapsed time and includes all simulated readers. 100% means one fully occupied logical processor. The Windows process clock uses coarse CPU increments, so short runs can report zero. **Submit p99** includes mapping and handing the result to the output. **Reader p99** runs from the same start time through receipt of a button transition. The slowest read and spike counts cover all five runs combined. Each reader sees 25,000, 50,000 and 100,000 button transitions for one, two and four pads respectively.

## Reproduce

Run from the repository root with cached Rust dependencies. Each machine writes its own CSV. In Windows PowerShell use `| Set-Content -Encoding utf8 run.csv` in place of `> run.csv`.

```sh
python3 -B rust/qa/delivery.py --runs 5 --seconds 20 > run.csv
python3 -B rust/qa/delivery.py --summary run.csv
```

The [workload](../README.md#timed-delivery) runs without dropping late scheduled bursts. The CSV keeps timing in nanoseconds, elapsed and CPU time in milliseconds. `catchups` counts bursts starting at least 4 ms late. `max_late_ns` records the largest scheduling delay before a burst. The reported **reader** times begin after that wait.
