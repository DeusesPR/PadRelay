# Timed delivery in PadRelay Next

This test follows a synthetic press or release from the mapper to a simulated reader. Each transport carried **175,000 button changes** in 700,000 mapper calls. All arrived in order. No game, controller, wireless connection, real driver, display, or editor was in the timing path. These numbers cannot predict end-to-end latency in a game.

## Recorded sample

The [Windows CSV](windows-delivery.csv) and [Linux CSV](linux-delivery.csv) contain five runs of 20 seconds per row on the same Ryzen 9 9900X. The development build used the release profile, Rust 1.100.1, Windows build 26300 and Linux 6.18 under WSL2. These are observations on one host with ordinary scheduling, including time spent waiting for other processes.

- **xbox_queue** reads the native Windows queue through a report encoder in the same process, before USB/IP.
- **usbip_loopback** adds the native Windows USB/IP endpoint and a local TCP client standing in for the driver.
- **evdev_socket** uses the Linux Xbox output writer with a private datagram socket in place of `/dev/uinput`. The reader parses each batch through `SYN_REPORT`.

A socket, a memory queue and the kernel driver have different costs. Use the same reader and machine when comparing changes. The Windows and Linux transports measure different work.

| Reader | Pads | CPU, one core | Submit p99 | Reader p99 | Slowest read | Reads of 1 ms or more | Reads of 4 ms or more |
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

## From simulated controller to game reader

A second test includes the SDL driver for virtual controllers, the delay until the next poll, mapping and output. Each simulated controller changes A every 4 ms during active play. The [Windows recording](windows-polling.csv) and [Linux recording](linux-polling.csv) each contain three 10-second runs per scenario. The readers received all 52,500 changes on each platform. This checks software delivery on one machine. It excludes the radio, physical devices, real output drivers, game processing and display.

Times are milliseconds. p50, p95 and p99 show the median of each run's percentile. The slowest time and counts span all runs. Idle means connected controllers at rest in Play. CPU includes test producers and readers as well as the relay, with 100% equal to one logical processor. Windows serves repeated USB/IP reads even when a pad is idle. Linux only sends changed events over the socket. Compare builds on the same operating system and reader.

| Reader | Pads | Idle CPU | Active CPU | Changes | p50 | p95 | p99 | Slowest | 4 ms or more |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Windows USB/IP | 1 | 3.75% | 6.25% | 7,500 | 0.610 | 1.123 | 1.450 | 1.702 | 0 |
| Windows USB/IP | 2 | 6.25% | 8.28% | 15,000 | 0.611 | 1.126 | 1.497 | 1.724 | 0 |
| Windows USB/IP | 4 | 13.28% | 19.37% | 30,000 | 0.617 | 1.130 | 1.424 | 2.560 | 0 |
| Linux socket | 1 | 2.03% | 3.50% | 7,500 | 0.603 | 1.092 | 1.141 | 1.850 | 0 |
| Linux socket | 2 | 2.17% | 4.53% | 15,000 | 0.619 | 1.103 | 1.153 | 1.514 | 0 |
| Linux socket | 4 | 2.61% | 6.99% | 30,000 | 0.645 | 1.143 | 1.215 | 2.901 | 0 |

The [polling test](../README.md#polling-and-delivery-during-play) uses the release build settings with a test-only input driver and simulated output readers. The recordings used the relay and mapper from `3f68b1b` on the same machine as the delivery test above. The CSV also records how late the producer ran, the interval between polls and the work per poll. The last column uses Windows thread cycles or Linux thread CPU nanoseconds.

```sh
python3 -B rust/qa/polling.py --runs 3 --seconds 10 > polling.csv
python3 -B rust/qa/polling.py --summary polling.csv
```

## Drawing the controller map

[Editor samples](editor-highlights.csv) measure the work of lighting a control and clearing it again at 150% scaling. One sweep visits all 28 labels on the two photographs at a logical window size of 1360 × 810. Each release build ran five times per system, alternating the order between pairs. Both builds use the same single-buffer stroke renderer. The earlier build draws the radial gradient during repaints. The newer build shares a 384 × 384 RGB backdrop and keeps the controller photographs at the requested display resolution.

| Median per highlight and clear | Gradient | Shared backdrop |
| --- | ---: | ---: |
| Windows process cycles | 135.84 million | 70.23 million |
| Linux editor CPU time | 11.79 ms | 5.00 ms |

These are local offline editor measurements. They include repainting and handling pointer messages. Windows uses four messages on a private desktop. Linux uses two under Xvfb. Compare builds within each system. Windows process time varies with accounting ticks, so the Windows comparison uses cycle counts directly. The interval excludes the screenshot reader. No game, virtual gamepad or input relay participates in this test.

Run `python -B rust/qa/editor_cost.py /path/to/editor --scale 1.5 --sweeps 1 --runs 1 --idle 1` for each sample. The reported peak covers the process lifetime up to the end of the sweep.

### Stick and trigger movement

[Windows](windows-movement.csv) and [Linux](linux-movement.csv) compare two Rust editor builds. In `15c5aff`, a change to a reading can repaint the entire inspector. In `c7defd2`, the scrollbar responds to actual height changes and the connector keeps its stationary section between samples. Only the part of the line near the moving control needs new pixels.

| Median editor work per move | Before | After | Reduction |
| --- | ---: | ---: | ---: |
| Windows, left stick | 15.32 million cycles | 9.93 million cycles | 35.2% |
| Windows, L2 | 14.30 million cycles | 8.94 million cycles | 37.5% |
| Linux, left stick | 2.79 ms CPU | 1.62 ms CPU | 41.8% |
| Linux, L2 | 2.64 ms CPU | 1.52 ms CPU | 42.3% |

Each pair used the same PC, with Windows on a private desktop and Linux under Xvfb in WSL. The order of the two builds alternated over five pairs. Each drag sent 197 pointer moves at 60 Hz at 150% scaling. No move was sent a full interval late. The test checks that the control moves. It does not measure the number of frames presented or any delay from a physical controller.

Run `python -B rust/qa/editor_cost.py /path/to/editor --motion --scale 1.5 --idle 0.5 --runs 1` for each sample. Use the same test script for both binaries.
