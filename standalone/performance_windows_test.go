package standalone

import (
	"context"
	"crypto/sha256"
	"encoding/binary"
	"log/slog"
	"os"
	"runtime"
	"runtime/debug"
	"slices"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/Alia5/VIIPER/device/xbox360"
	"github.com/Alia5/VIIPER/padrelayembed"
	"github.com/Alia5/VIIPER/usb"
	"github.com/Alia5/VIIPER/usbip"
	"github.com/shirou/gopsutil/v4/cpu"
	"github.com/shirou/gopsutil/v4/mem"
	"github.com/shirou/gopsutil/v4/process"
	"golang.org/x/sys/windows"
	"padrelay.local/padrelay/input"
	"padrelay.local/padrelay/input/viiperdevice"
	"padrelay.local/padrelay/sdl"
)

// TestRelayPerformance measures the real local Xbox endpoint. Its reader
// stands in for Windows. It never starts a driver, a game or desktop input.
func TestRelayPerformance(t *testing.T) {
	value := os.Getenv("PADRELAY_MEASURE")
	if value == "" {
		t.Skip("set PADRELAY_MEASURE=20s to run the relay load test")
	}
	duration, err := time.ParseDuration(value)
	if err != nil || duration < time.Second || duration > time.Minute {
		t.Fatal("use a duration from 1s to 60s per scenario")
	}
	openTestPads(t, 0)
	client, _, host, stop, err := viiperembed.StartHost(slog.New(slog.DiscardHandler), false)
	if err != nil {
		t.Fatal(err)
	}
	defer stop()
	ctx := t.Context()
	var events controllerEvents
	g := newControllerGroup(ctx, nil, func() {}, profileSet{Default: newProfile("")})
	s := &g.players[0]
	var endpoints [maxPlayers]usb.Device
	run := func(name string, active bool) {
		// Reserve timing storage before the measurement interval.
		var times []time.Duration
		type observations struct {
			sent, received []uint64
			n              atomic.Int32
		}
		var pads [maxPlayers]observations
		var readers sync.WaitGroup
		observe, stopReaders := context.WithCancel(ctx)
		defer stopReaders()
		if active {
			samples := int(duration/time.Millisecond) + 4
			times = make([]time.Duration, 0, samples*g.count)
			for i := range g.count {
				p := &pads[i]
				p.sent = make([]uint64, 0, samples/4+1)
				p.received = make([]uint64, 0, cap(p.sent))
				down := g.players[i].sent.Buttons&xbox360.ButtonA != 0
				readers.Go(func() {
					for {
						raw := endpoints[i].HandleTransfer(observe, 1, usbip.DirIn, nil)
						if observe.Err() != nil {
							return
						}
						if len(raw) != 20 {
							t.Errorf("invalid USB report on pad %d", i+1)
							return
						}
						now := binary.LittleEndian.Uint16(raw[2:4])&xbox360.ButtonA != 0
						if now != down {
							p.received = append(p.received, sdl.GetTicksNS())
							p.n.Add(1)
							down = now
						}
					}
				})
			}
		}
		systemBefore, freeBefore := systemSample(t)
		runtime.GC()
		var before, after runtime.MemStats
		runtime.ReadMemStats(&before)
		cpuStart := processCPU(t)
		start := time.Now()
		end := start.Add(duration)
		next := start
		var longestDelay time.Duration
		var catchups int
		var axes [maxPlayers]sdl.GamepadAxisEvent
		var buttons [maxPlayers]sdl.GamepadButtonEvent
		for i := range g.count {
			axes[i] = sdl.GamepadAxisEvent{Which: uint32(g.players[i].id), Axis: uint8(sdl.GamepadAxisLeftX)}
			buttons[i] = sdl.GamepadButtonEvent{Which: uint32(g.players[i].id), Button: uint8(sdl.GamepadButtonSouth), Down: g.players[i].sent.Buttons&xbox360.ButtonA != 0}
		}
		for time.Now().Before(end) {
			if !active {
				var deadline time.Duration
				if s.device != nil {
					deadline = profilePoll
				}
				if _, err := events.next(s.device != nil, deadline); err != nil {
					t.Fatal(err)
				}
				g.advance(ctx, time.Now())
				continue
			}
			// Supply each pad with one button edge and three moving axis
			// samples per 4 ms. Count waits and simulated host reads in CPU.
			wait := time.Until(next)
			if wait > 0 {
				if _, err := events.next(true, wait+time.Millisecond-1); err != nil {
					t.Fatal(err)
				}
				continue
			}
			// Keep late bursts in the sample, including the work to catch up.
			longestDelay = max(longestDelay, -wait)
			if -wait >= 4*time.Millisecond {
				catchups++
			}
			next = next.Add(4 * time.Millisecond)
			for n := range 4 {
				for i := range g.count {
					button, axis := &buttons[i], &axes[i]
					var ev sdl.Event
					if n == 0 {
						button.Down = !button.Down
						ev = button
					} else {
						axis.Value += 1453
						ev = axis
					}
					t0 := sdl.GetTicksNS()
					g.handleEvent(ev)
					g.advance(ctx, time.Now())
					times = append(times, time.Duration(sdl.GetTicksNS()-t0))
					if n == 0 {
						pads[i].sent = append(pads[i].sent, t0)
					}
				}
			}
		}
		elapsed := time.Since(start)
		cpu := processCPU(t) - cpuStart
		runtime.ReadMemStats(&after)
		systemAfter, freeAfter := systemSample(t)
		busy := systemAfter.User - systemBefore.User + systemAfter.System - systemBefore.System
		total := busy + systemAfter.Idle - systemBefore.Idle
		if total <= 0 {
			t.Fatal("could not measure system load")
		}
		proc := &process.Process{Pid: int32(os.Getpid())}
		mem, err := proc.MemoryInfo()
		if err != nil {
			t.Fatal(err)
		}
		var deliveries []time.Duration
		if active {
			limit := time.Now().Add(2 * time.Second)
			for i := range g.count {
				p := &pads[i]
				for int(p.n.Load()) < len(p.sent) && time.Now().Before(limit) {
					time.Sleep(time.Millisecond)
				}
			}
			stopReaders()
			readers.Wait()
			for i := range g.count {
				p := &pads[i]
				drops := g.players[i].device.ViiperDevice.XboxOverflows()
				if len(p.received) != len(p.sent) || drops != 0 {
					t.Errorf("%s pad %d: read %d of %d transitions, %d overflows, generator up to %s late", name, i+1, len(p.received), len(p.sent), drops, longestDelay)
					continue
				}
				for k, stamp := range p.sent {
					if p.received[k] < stamp {
						t.Fatal("button observed before input", i, k)
					}
					deliveries = append(deliveries, time.Duration(p.received[k]-stamp))
				}
			}
		}
		slices.Sort(times)
		slices.Sort(deliveries)
		percentile := func(data []time.Duration, p int) time.Duration {
			if len(data) == 0 {
				return 0
			}
			return data[(len(data)*p+99)/100-1]
		}
		slow, _ := slices.BinarySearch(deliveries, time.Millisecond)
		late, _ := slices.BinarySearch(deliveries, 4*time.Millisecond)
		t.Logf("relay %s wall_ms=%d cpu_ms=%.3f core_pct=%.4f rss_bytes=%d private_bytes=%d heap_bytes=%d allocated_bytes=%d events=%d p50_ns=%d p95_ns=%d p99_ns=%d max_ns=%d edges=%d read50_ns=%d read95_ns=%d read99_ns=%d readmax_ns=%d read_ge_1ms=%d read_ge_4ms=%d catchups=%d max_late_ns=%d system_pct=%.2f available_start_mib=%d available_end_mib=%d",
			name, elapsed.Milliseconds(), float64(cpu)/1e6, 100*float64(cpu)/float64(elapsed), mem.RSS, mem.VMS, after.HeapAlloc, after.TotalAlloc-before.TotalAlloc, len(times), percentile(times, 50), percentile(times, 95), percentile(times, 99), percentile(times, 100), len(deliveries), percentile(deliveries, 50), percentile(deliveries, 95), percentile(deliveries, 99), percentile(deliveries, 100), len(deliveries)-slow, len(deliveries)-late, catchups, longestDelay, 100*busy/total, freeBefore, freeAfter)
		if active && percentile(times, 99) == 0 {
			t.Fatal("insufficient timer resolution")
		}
		for i := range g.count {
			slot := &g.players[i]
			if slot.device.ViiperDevice.IsClosed() || !slot.haveSent {
				t.Fatalf("stream %d stopped during sample", i+1)
			}
		}
	}
	run("disconnected", false)
	attach, cancel := context.WithTimeout(ctx, 5*time.Second)
	defer cancel()
	bus, err := client.BusCreateCtx(attach, 0)
	if err != nil {
		t.Fatal(err)
	}
	for i := range maxPlayers {
		create, release := context.WithTimeout(ctx, 5*time.Second)
		d, err := viiperdevice.NewLocalXbox(create, host, bus.BusID, nil)
		release()
		if err != nil {
			t.Fatal(err)
		}
		endpoints[i] = host.Bus(bus.BusID).Devices()[i]
		defer d.Close()
		slot := &g.players[i]
		pad := attachTestPad(t)
		physical, err := sdl.OpenGamepad(pad.id)
		if err != nil {
			t.Fatal(err)
		}
		t.Cleanup(physical.Close)
		slot.id = pad.id
		slot.device = &input.Device{RealGamepad: physical, ViiperDevice: d}
		slot.engine = newEngine(slot.profiles.Default)
		slot.dirty = true
		g.count, g.selected = i+1, 0
		if g.count == 1 {
			run("connected", false)
			run("active", true)
		}
	}
	run("connected4", false)
	run("active4", true)
}

// Record test conditions outside the process timer. Aggregate CPU usage
// and available RAM help distinguish background contention across runs.
func systemSample(t *testing.T) (cpu.TimesStat, uint64) {
	t.Helper()
	times, err := cpu.Times(false)
	if err != nil || len(times) != 1 {
		t.Fatalf("read system CPU counters: %v", err)
	}
	memory, err := mem.VirtualMemory()
	if err != nil {
		t.Fatal(err)
	}
	return times[0], memory.Available >> 20
}

func processCPU(t *testing.T) time.Duration {
	var created, exited, kernel, user windows.Filetime
	if err := windows.GetProcessTimes(windows.CurrentProcess(), &created, &exited, &kernel, &user); err != nil {
		t.Fatal(err)
	}
	nanos := func(ft windows.Filetime) time.Duration {
		return time.Duration(uint64(ft.HighDateTime)<<32|uint64(ft.LowDateTime)) * 100 * time.Nanosecond
	}
	return nanos(kernel) + nanos(user)
}

// Run each size in a fresh process. Paint the real window's controller
// surface offscreen, keeping the temporary print destination out of the
// memory readings. Report retained canvas bytes separately from the process.
func TestEditorPerformance(t *testing.T) {
	size := os.Getenv("PADRELAY_MEASURE_EDITOR")
	area, dpi, expand := editorRect{right: 1920, bottom: 1080}, int32(96), false
	switch size {
	case "":
		t.Skip("set PADRELAY_MEASURE_EDITOR to standard or 4k")
	case "standard":
	case "4k":
		area, dpi, expand = editorRect{right: 3840, bottom: 2160}, 192, true
	default:
		t.Fatal("choose standard or 4k")
	}
	debug.FreeOSMemory()
	e := offlineEditor(t, newProfile(""))
	e.command(frontButton, 0) // measure the two full-size views
	m := e.canvas
	w, h := e.style.layout.fit(area, dpi, expand)
	e.style.expanded = expand
	e.style.resize(0, 0, w, h)
	m.motion.enabled = true
	r, _ := m.clientPhoto()
	paint := func() (time.Duration, [32]byte) {
		dst := newMapBitmap(0, r.width(), r.height())
		defer dst.close()
		if dst.dc == 0 {
			t.Fatal("could not allocate print surface")
		}
		start := time.Now()
		editorSendMessage.Call(m.hwnd, mapWMPrintClient, dst.dc, 0)
		mapGdiFlush.Call()
		return time.Since(start), sha256.Sum256(dst.pixels)
	}
	memory := func() (int, uint64) { return mapBytes(m), privateBytes(t) }
	front, first := paint()
	e.command(rearButton, 0)
	rear, back := paint()
	e.command(frontButton, 0)
	_, before := paint()
	open, privateOpen := memory()
	e.setMinimized(true)
	small, privateMin := memory()
	e.setMinimized(false)
	restore, after := paint()
	if first == back || before != first || before != after || open <= small || small == 0 {
		t.Fatal("could not verify the editor's paint and restore cycle")
	}
	t.Logf("editor %s width=%d height=%d front_ns=%d rear_ns=%d restore_ns=%d canvas_bytes=%d minimized_bytes=%d private_bytes=%d minimized_private_bytes=%d",
		size, r.width(), r.height(), front, rear, restore, open, small, privateOpen, privateMin)
}

// TestPairedEditorPerformance includes both native views, a trip to a
// button's inspector, a return to the overview, and minimize/restore.
func TestPairedEditorPerformance(t *testing.T) {
	size := os.Getenv("PADRELAY_MEASURE_EDITOR")
	area, dpi, expand := editorRect{right: 1920, bottom: 1080}, int32(96), false
	switch size {
	case "":
		t.Skip("set PADRELAY_MEASURE_EDITOR to standard or 4k")
	case "standard":
	case "4k":
		area, dpi, expand = editorRect{right: 3840, bottom: 2160}, 192, true
	default:
		t.Fatal("choose standard or 4k")
	}
	debug.FreeOSMemory()
	e := offlineEditor(t, newProfile(""))
	w, h := e.style.layout.fit(area, dpi, expand)
	e.style.expanded = expand
	e.style.resize(0, 0, w, h)
	maps := e.views()
	paint := func() (time.Duration, [2][32]byte) {
		var sums [2][32]byte
		var elapsed time.Duration
		for i, m := range maps {
			r, _ := m.clientPhoto()
			dst := newMapBitmap(0, r.width(), r.height())
			if dst.dc == 0 {
				t.Fatal("could not allocate print surface")
			}
			start := time.Now()
			editorSendMessage.Call(m.hwnd, mapWMPrintClient, dst.dc, 0)
			mapGdiFlush.Call()
			elapsed += time.Since(start)
			sums[i] = sha256.Sum256(dst.pixels)
			dst.close()
		}
		return elapsed, sums
	}
	memory := func() (int, uint64) {
		total := 0
		for _, m := range maps {
			total += mapBytes(m)
		}
		return total, privateBytes(t)
	}
	r, _ := maps[0].clientPhoto()
	back, _ := maps[1].clientPhoto()
	first, before := paint()
	start, _ := memory()
	maps[0].onSelect("b")
	detail, selected := paint()
	e.overview()
	again, returned := paint()
	open, privateOpen := memory()
	e.setMinimized(true)
	small, privateMin := memory()
	e.setMinimized(false)
	restore, after := paint()
	if before[0] == before[1] || before == selected || before != returned || before != after || open <= small || small == 0 {
		t.Fatal("paired editor failed to reproduce both full controller images")
	}
	t.Logf("paired %s width=%d height=%d first_ns=%d detail_ns=%d return_ns=%d restore_ns=%d first_bytes=%d canvas_bytes=%d minimized_bytes=%d private_bytes=%d minimized_private_bytes=%d",
		size, r.width()+back.width(), r.height(), first, detail, again, restore, start, open, small, privateOpen, privateMin)
}

func mapBytes(m *controllerMap) int {
	canvas := len(m.stage.pixels) + len(m.frame.pixels) + len(m.alternate.pixels)
	for i := range m.art {
		canvas += len(m.art[i].pixels) + len(m.art[i].coverage)
		canvas += cap(m.motion.patch[i].base)
	}
	return canvas
}

func privateBytes(t *testing.T) uint64 {
	t.Helper()
	proc := &process.Process{Pid: int32(os.Getpid())}
	mem, err := proc.MemoryInfo()
	if err != nil {
		t.Fatal(err)
	}
	return mem.VMS
}
