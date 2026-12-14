// Optional GPL-3.0-or-later Windows Xbox 360 output bridge for PadRelay.
//
// Upstream credits:
//   - SISR v0.6.2 and VIIPER v0.9.0: copyright 2025-2026 Peter Repukat (Alia5), GPL-3.0-or-later.
//   - PadRelay modifications: copyright 2026 PadRelay contributors, GPL-3.0-or-later.
//   - usbip-win2 driver (external prerequisite): copyright 2021-2026 Vadym Hrynchyshyn, BSD-2-Clause.

package main

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"math"
	"sync"
	"sync/atomic"
	"time"

	"github.com/Alia5/VIIPER/device/xbox360"
	"github.com/Alia5/VIIPER/padrelayembed"
	"github.com/Alia5/VIIPER/viiperclient"
	"padrelay.local/padrelay/input/viiperdevice"
)

const (
	bridgeABIVersion uint32 = 1
	maxXboxSlots            = 4

	defaultAttachTimeout = 10 * time.Second

	rcOK                int32 = 0
	rcInvalidArg        int32 = -1
	rcDriverUnavailable int32 = -2
	rcSlotInUse         int32 = -3
	rcDisconnected      int32 = -4
	rcInternal          int32 = -5

	fbNone    int32 = 0
	fbReady   int32 = 1
	fbInvalid int32 = -1
)

// Xbox output button bits 1..17 in order:
// a, b, x, y, lb, rb, ls, rs, back, start, guide, up, down, left, right, lt, rt (bit 0 unused).
const (
	bitXboxA     uint64 = 1 << 1
	bitXboxB     uint64 = 1 << 2
	bitXboxX     uint64 = 1 << 3
	bitXboxY     uint64 = 1 << 4
	bitXboxLB    uint64 = 1 << 5
	bitXboxRB    uint64 = 1 << 6
	bitXboxLS    uint64 = 1 << 7
	bitXboxRS    uint64 = 1 << 8
	bitXboxBack  uint64 = 1 << 9
	bitXboxStart uint64 = 1 << 10
	bitXboxGuide uint64 = 1 << 11
	bitXboxUp    uint64 = 1 << 12
	bitXboxDown  uint64 = 1 << 13
	bitXboxLeft  uint64 = 1 << 14
	bitXboxRight uint64 = 1 << 15
	bitXboxLT    uint64 = 1 << 16
	bitXboxRT    uint64 = 1 << 17
)

type buttonBitMapping struct {
	bit  uint64
	mask uint32
}

var xboxButtonBits = [...]buttonBitMapping{
	{bitXboxA, xbox360.ButtonA},
	{bitXboxB, xbox360.ButtonB},
	{bitXboxX, xbox360.ButtonX},
	{bitXboxY, xbox360.ButtonY},
	{bitXboxLB, xbox360.ButtonLShoulder},
	{bitXboxRB, xbox360.ButtonRShoulder},
	{bitXboxLS, xbox360.ButtonLThumb},
	{bitXboxRS, xbox360.ButtonRThumb},
	{bitXboxBack, xbox360.ButtonBack},
	{bitXboxStart, xbox360.ButtonStart},
	{bitXboxGuide, xbox360.ButtonGuide},
	{bitXboxUp, xbox360.ButtonDPadUp},
	{bitXboxDown, xbox360.ButtonDPadDown},
	{bitXboxLeft, xbox360.ButtonDPadLeft},
	{bitXboxRight, xbox360.ButtonDPadRight},
}

// encodeXboxInput translates PadRelay's button bitfield (bits 1..17, bit 0 unused)
// and SDL-ordered axes [LX, LY, RX, RY, LT, RT] (Y positive down) into a VIIPER
// Xbox 360 InputState (Y positive up, triggers 0..255).
func encodeXboxInput(buttons uint64, axes [6]int16) xbox360.InputState {
	var state xbox360.InputState
	var mask uint32
	for _, entry := range xboxButtonBits {
		if buttons&entry.bit != 0 {
			mask |= entry.mask
		}
	}
	state.Buttons = mask
	state.LX = axes[0]
	state.LY = invertStickY(axes[1])
	state.RX = axes[2]
	state.RY = invertStickY(axes[3])
	state.LT = sdlTriggerToXbox(axes[4])
	state.RT = sdlTriggerToXbox(axes[5])
	if buttons&bitXboxLT != 0 {
		state.LT = 255
	}
	if buttons&bitXboxRT != 0 {
		state.RT = 255
	}
	return state
}

func invertStickY(v int16) int16 {
	// Match the Rust transport. The two half ranges differ by one
	// step, so beyond half travel the nearest reflected value is -v-1.
	if v < -16384 || v >= 16384 {
		return ^v
	}
	return -v
}

func sdlTriggerToXbox(v int16) uint8 {
	if v <= 0 {
		return 0
	}
	return uint8((int32(v)*255 + math.MaxInt16/2) / math.MaxInt16)
}

func scaleRumble(r xbox360.XRumbleState) (low, high uint16) {
	return uint16(r.LeftMotor) * 257, uint16(r.RightMotor) * 257
}

type slotEntry struct {
	slot   uint32
	handle uint64
	dev    *viiperdevice.Device

	mu           sync.Mutex
	state        xbox360.InputState
	closed       bool
	disconnected atomic.Bool
}

func (e *slotEntry) isDead() bool {
	return e.disconnected.Load() || e.dev == nil || e.dev.IsClosed() || e.dev.DeviceCtx.Err() != nil
}

type bridgeManager struct {
	attach        bool
	probeDriver   func() error
	logger        *slog.Logger
	attachTimeout time.Duration
	connect       func(context.Context, *viiperembed.Host, uint32, func(*viiperdevice.Device)) (*viiperdevice.Device, error)
	pending       [maxXboxSlots]context.CancelFunc

	// Lock ordering: lifecycleMu -> slotMu -> slotEntry.mu.
	lifecycleMu sync.Mutex
	slotMu      sync.RWMutex

	client     *viiperclient.Client
	host       *viiperembed.Host
	stopHost   func()
	busID      uint32
	nextHandle uint64
	slots      [maxXboxSlots]*slotEntry
	handles    map[uint64]*slotEntry
}

func newBridgeManager(attach bool, probeDriver func() error) *bridgeManager {
	return &bridgeManager{
		attach:        attach,
		probeDriver:   probeDriver,
		logger:        slog.New(slog.DiscardHandler),
		attachTimeout: defaultAttachTimeout,
		connect:       viiperdevice.NewLocalXbox,
		handles:       make(map[uint64]*slotEntry, maxXboxSlots),
	}
}

// Set by the DLL build that includes the USB transport patch.
var patchedUSB bool

var defaultBridge = newBridgeManager(true, checkUSBIPDriverAvailable)

func (m *bridgeManager) Open(slot uint32) (uint64, int32, error) {
	if slot >= maxXboxSlots {
		return 0, rcInvalidArg, fmt.Errorf("slot %d out of range (expected 0..%d)", slot, maxXboxSlots-1)
	}

	m.lifecycleMu.Lock()
	defer m.lifecycleMu.Unlock()

	if m.pending[slot] != nil {
		return 0, rcSlotInUse, fmt.Errorf("slot %d is attaching", slot)
	}
	var stale *slotEntry
	m.slotMu.Lock()
	if cur := m.slots[slot]; cur != nil {
		if !cur.isDead() {
			m.slotMu.Unlock()
			return 0, rcSlotInUse, fmt.Errorf("slot %d is already open", slot)
		}
		stale = cur
		m.slots[slot] = nil
		delete(m.handles, cur.handle)
	}
	m.slotMu.Unlock()

	if stale != nil {
		m.closeEntry(stale)
	}

	if m.attach && m.probeDriver != nil {
		if err := m.probeDriver(); err != nil {
			m.stopHostIfIdleLocked()
			return 0, rcDriverUnavailable, err
		}
	}

	timeout := m.attachTimeout
	if timeout <= 0 {
		timeout = defaultAttachTimeout
	}
	ctx, cancel := context.WithTimeout(context.Background(), timeout)
	defer cancel()

	if err := m.ensureHostLocked(ctx); err != nil {
		return 0, rcInternal, err
	}

	entry := &slotEntry{slot: slot}
	// Reserve only this slot. A wedged driver must not hold the host lock,
	// prevent other pads from closing, or publish a late result after shutdown.
	m.pending[slot] = cancel
	host, busID, connect := m.host, m.busID, m.connect
	m.lifecycleMu.Unlock()
	type result struct {
		dev *viiperdevice.Device
		err error
	}
	ready := make(chan result)
	go func() {
		dev, err := connect(ctx, host, busID, func(d *viiperdevice.Device) { m.onDeviceClosed(entry, d) })
		select {
		case ready <- result{dev, err}:
		case <-ctx.Done():
			if dev != nil {
				_ = dev.Close()
			}
		}
	}()
	var res result
	select {
	case res = <-ready:
	case <-ctx.Done():
	}
	m.lifecycleMu.Lock()
	// Shutdown may have retired this host and started another one.
	if host == m.host {
		m.pending[slot] = nil
	}
	dev, err := res.dev, res.err
	if ctx.Err() != nil || host != m.host {
		if dev != nil {
			_ = dev.Close()
		}
		m.stopHostIfIdleLocked()
		return 0, rcDisconnected, fmt.Errorf("attach slot %d cancelled: %w", slot, ctx.Err())
	}
	if err != nil {
		m.stopHostIfIdleLocked()
		return 0, rcInternal, fmt.Errorf("attach virtual Xbox controller on slot %d: %w", slot, err)
	}

	entry.dev = dev
	*dev.State() = &entry.state

	m.slotMu.Lock()
	if entry.isDead() {
		m.slotMu.Unlock()
		_ = dev.Close()
		m.stopHostIfIdleLocked()
		return 0, rcDisconnected, errors.New("virtual Xbox controller disconnected during attach")
	}
	m.nextHandle++
	entry.handle = m.nextHandle
	m.slots[slot] = entry
	m.handles[entry.handle] = entry
	m.slotMu.Unlock()

	return entry.handle, rcOK, nil
}

func (m *bridgeManager) Submit(handle uint64, buttons uint64, axes [6]int16) (int32, error) {
	if handle == 0 {
		return rcInvalidArg, errors.New("invalid controller handle")
	}
	entry := m.lookup(handle)
	if entry == nil {
		return rcDisconnected, errors.New("virtual Xbox controller is closed")
	}

	next := encodeXboxInput(buttons, axes)

	entry.mu.Lock()
	defer entry.mu.Unlock()
	if entry.closed || entry.isDead() {
		return rcDisconnected, errors.New("virtual Xbox controller disconnected")
	}
	entry.state = next
	entry.dev.QueueStateSend()
	return rcOK, nil
}

func (m *bridgeManager) Feedback(handle uint64) (uint16, uint16, int32) {
	if handle == 0 {
		return 0, 0, fbInvalid
	}
	entry := m.lookup(handle)
	if entry == nil || entry.isDead() {
		return 0, 0, fbInvalid
	}
	select {
	case raw, ok := <-entry.dev.FeedbackCh:
		if !ok || raw == nil {
			return 0, 0, fbNone
		}
		if rs, ok := raw.(*xbox360.XRumbleState); ok && rs != nil {
			low, high := scaleRumble(*rs)
			return low, high, fbReady
		}
		return 0, 0, fbNone
	default:
		return 0, 0, fbNone
	}
}

func (m *bridgeManager) Close(handle uint64) int32 {
	if handle == 0 {
		return rcOK
	}

	m.lifecycleMu.Lock()
	defer m.lifecycleMu.Unlock()

	m.slotMu.Lock()
	entry := m.handles[handle]
	if entry != nil {
		delete(m.handles, handle)
		if m.slots[entry.slot] == entry {
			m.slots[entry.slot] = nil
		}
	}
	m.slotMu.Unlock()

	if entry != nil {
		m.closeEntry(entry)
	}
	m.stopHostIfIdleLocked()
	return rcOK
}

func (m *bridgeManager) Shutdown() {
	m.lifecycleMu.Lock()
	defer m.lifecycleMu.Unlock()

	m.slotMu.Lock()
	for slot, cancel := range m.pending {
		if cancel != nil {
			cancel()
			m.pending[slot] = nil
		}
	}
	entries := make([]*slotEntry, 0, len(m.handles))
	for h, entry := range m.handles {
		entries = append(entries, entry)
		delete(m.handles, h)
	}
	for i := range m.slots {
		m.slots[i] = nil
	}
	m.slotMu.Unlock()

	for _, entry := range entries {
		m.closeEntry(entry)
	}
	m.stopHostLocked()
}

func (m *bridgeManager) lookup(handle uint64) *slotEntry {
	m.slotMu.RLock()
	entry := m.handles[handle]
	m.slotMu.RUnlock()
	return entry
}

func (m *bridgeManager) onDeviceClosed(entry *slotEntry, _ *viiperdevice.Device) {
	entry.disconnected.Store(true)
}

func (m *bridgeManager) closeEntry(entry *slotEntry) {
	entry.mu.Lock()
	alreadyClosed := entry.closed
	entry.closed = true
	if !alreadyClosed && !entry.isDead() {
		ctx, cancel := context.WithTimeout(context.Background(), 75*time.Millisecond)
		entry.dev.DrainXbox(ctx)
		cancel()
	}
	dev := entry.dev
	entry.mu.Unlock()

	if dev != nil {
		_ = dev.Close()
	}
}

func (m *bridgeManager) ensureHostLocked(ctx context.Context) error {
	if m.host == nil || m.client == nil {
		client, _, host, stop, err := viiperembed.StartHost(m.logger, m.attach)
		if err != nil {
			return fmt.Errorf("start embedded VIIPER host: %w", err)
		}
		bus, err := client.BusCreateCtx(ctx, 0)
		if err != nil {
			stop()
			return fmt.Errorf("create virtual USB bus: %w", err)
		}
		m.client = client
		m.host = host
		m.stopHost = stop
		m.busID = bus.BusID
		return nil
	}

	if m.busID == 0 || m.host.Bus(m.busID) == nil {
		bus, err := m.client.BusCreateCtx(ctx, 0)
		if err != nil {
			return fmt.Errorf("recreate virtual USB bus: %w", err)
		}
		m.busID = bus.BusID
	}
	return nil
}

func (m *bridgeManager) stopHostIfIdleLocked() {
	for _, cancel := range m.pending {
		if cancel != nil {
			return
		}
	}
	m.slotMu.RLock()
	total := len(m.handles)
	m.slotMu.RUnlock()
	if total == 0 {
		m.stopHostLocked()
	}
}

func (m *bridgeManager) stopHostLocked() {
	stop := m.stopHost
	m.client = nil
	m.host = nil
	m.stopHost = nil
	m.busID = 0
	if stop != nil {
		stop()
	}
}
