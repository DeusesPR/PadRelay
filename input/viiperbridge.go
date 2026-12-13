package input

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"maps"
	"net"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/Alia5/VIIPER/padrelayembed"
	"github.com/Alia5/VIIPER/viiperclient"
	"padrelay.local/padrelay/config"
	"padrelay.local/padrelay/input/viiperdevice"
	"padrelay.local/padrelay/sdl"
)

type ViiperBridge interface {
	// A successful receive transfers ownership. Cancel the context if the
	// request is abandoned so the bridge can release an unclaimed device.
	CreateDevice(ctx context.Context, gamepadID sdl.GamepadID, deviceType string) (chan *viiperdevice.Device, chan error)
	IsCreateDeviceScheduled(gamepadID sdl.GamepadID) bool
	Ping(ctx context.Context) (*viiperclient.PingResponse, error)
	Info() *viiperclient.PingResponse
	Ready() bool
	ResolvedAddressAndPort() string
	IsLoopbackAddress() bool
}

const minSupportedVIIPERVersion = "v0.9.0"
const expectedServerName = "VIIPER"
const defaultDeviceType = "xbox360"
const defaultAddress = "127.0.0.1:3242"
const startupPingTimeout = 1 * time.Second

var ErrInvalidViiperServer = errors.New("invalid VIIPER server")
var ErrUnsupportedViiperVersion = errors.New("unsupported VIIPER version")

func NewViiperBridge(ctx context.Context, cfg *config.Viiper, outputs *OutputTracker) (ViiperBridge, func(), error) {
	ctx, cancel := context.WithCancel(ctx)
	address := defaultAddress
	if cfg != nil && cfg.Address != "" {
		address = NormalizeAddress(cfg.Address)
	}
	var client *viiperclient.Client
	var host *viiperembed.Host
	local := address == defaultAddress && (cfg == nil || !cfg.External && cfg.Password == "")
	stopServer := func() {}
	if local {
		var err error
		client, address, host, stopServer, err = startLocalVIIPER()
		if err != nil {
			cancel()
			return nil, nil, fmt.Errorf("start local VIIPER: %w", err)
		}
	} else if cfg != nil && cfg.Password != "" {
		client = viiperclient.NewWithPassword(address, cfg.Password)
	} else {
		client = viiperclient.New(address)
	}
	v := &viiperBridge{
		client:    client,
		host:      host,
		outputs:   outputs,
		scheduled: make(map[sdl.GamepadID]*createDeviceEntry),
		busGate:   make(chan struct{}, 1),
		external:  !local,
		address:   address,
		ctx:       ctx,
	}
	go func() {
		ctx, cancel := context.WithTimeout(ctx, startupPingTimeout)
		defer cancel()

		_, err := v.Ping(ctx)
		if err != nil && v.ctx.Err() == nil {
			slog.Error("Initial VIIPER ping failed", "error", err)
		}
	}()
	return v, func() {
		cancel()
		v.closeDevices()
		stopServer()
	}, nil
}

type viiperBridge struct {
	removals         removalQueue
	host             *viiperembed.Host
	outputs          *OutputTracker
	client           *viiperclient.Client
	busGate          chan struct{}
	busID            uint32
	external         bool
	viiperServerInfo *viiperclient.PingResponse
	address          string

	scheduled map[sdl.GamepadID]*createDeviceEntry
	active    map[virtualAddress]activeOutput
	ctx       context.Context

	mtx sync.Mutex
}

type activeOutput struct {
	device     *viiperdevice.Device
	unregister func()
}

type virtualAddress struct {
	bus uint32
	id  string
}

type createDeviceEntry struct {
	deviceType string
	waiters    []deviceWaiter
}

type deviceWaiter struct {
	ctx     context.Context
	created chan *viiperdevice.Device
	failed  chan error
}

func (v *viiperBridge) CreateDevice(ctx context.Context, gamepadID sdl.GamepadID, deviceType string) (chan *viiperdevice.Device, chan error) {
	v.mtx.Lock()
	defer v.mtx.Unlock()

	// A buffered success can strand a live stream after the caller times out.
	w := deviceWaiter{ctx, make(chan *viiperdevice.Device), make(chan error, 1)}
	if err := v.ctx.Err(); err != nil {
		w.failed <- err
		return w.created, w.failed
	}
	if err := ctx.Err(); err != nil {
		w.failed <- err
		return w.created, w.failed
	}
	if deviceType == "" {
		deviceType = defaultDeviceType
	}
	if pending := v.scheduled[gamepadID]; pending != nil {
		// The first request owns the underlying call. Don't accumulate
		// retries while a canceled transport is still winding down.
		if err := pending.waiters[0].ctx.Err(); err != nil {
			w.failed <- err
		} else if deviceType != pending.deviceType {
			w.failed <- errors.New("a different virtual device is already being created for this controller")
		} else {
			pending.waiters = append(pending.waiters, w)
		}
		return w.created, w.failed
	}
	v.scheduled[gamepadID] = &createDeviceEntry{deviceType, []deviceWaiter{w}}
	// The transport can finish long after the caller times out. Track
	// the simulated device until the actual attach and cleanup finish.
	endCreate := v.outputs.trackCreate(deviceType)
	go func() {
		defer endCreate()
		busID, err := v.ensureBus(ctx)
		if err == nil {
			err = ctx.Err()
		}
		if err == nil {
			err = v.ctx.Err()
		}
		if err != nil {
			v.finishCreate(gamepadID, nil, err)
			return
		}

		if v.host != nil && deviceType == defaultDeviceType {
			vd, err := viiperdevice.NewLocalXbox(ctx, v.host, busID, v.forgetLocal)
			if err == nil {
				err = v.trackOutput(vd)
			}
			v.finishCreate(gamepadID, vd, err)
			return
		}

		// New pads can attach concurrently. A cleanup must not remove an
		// address between allocation by the server and registration here.
		// Never hold the input thread's scheduling mutex across either call.
		if err := v.removals.beginAttach(ctx, v.ctx); err != nil {
			v.finishCreate(gamepadID, nil, err)
			return
		}
		s, r, err := v.client.AddDeviceAndConnect(ctx, busID, deviceType, nil)
		var vd *viiperdevice.Device
		if err == nil {
			vd, err = v.openDevice(s, r)
		}
		v.removals.addresses.RUnlock()
		if err != nil {
			// The server may have created the device before OpenStream failed.
			if r != nil {
				v.removeDevice(r, v.outputs.registerDevice(*r))
			}
			v.finishCreate(gamepadID, nil, err)
			return
		}
		v.finishCreate(gamepadID, vd, nil)
	}()
	return w.created, w.failed
}

// The server recycles addresses. Only the endpoint registered for this
// address can retire it, even when a previous stream sees a late EOF.
func (v *viiperBridge) takeOutput(vd *viiperdevice.Device) func() {
	info := vd.Info()
	addr := virtualAddress{info.BusID, info.DevID}
	v.mtx.Lock()
	defer v.mtx.Unlock()
	current := v.active[addr]
	if current.device != vd {
		return nil
	}
	delete(v.active, addr)
	return current.unregister
}

// Local endpoints have already removed their own object from the bus.
func (v *viiperBridge) forgetLocal(vd *viiperdevice.Device) {
	if unregister := v.takeOutput(vd); unregister != nil {
		unregister()
	}
}

func (v *viiperBridge) trackOutput(vd *viiperdevice.Device) error {
	info := vd.Info()
	addr := virtualAddress{info.BusID, info.DevID}
	v.mtx.Lock()
	if vd.IsClosed() || vd.DeviceCtx.Err() != nil {
		v.mtx.Unlock()
		return errors.New("controller disconnected before registration")
	}
	if v.active == nil {
		v.active = make(map[virtualAddress]activeOutput)
	}
	old := v.active[addr]
	v.active[addr] = activeOutput{vd, v.outputs.registerDevice(info)}
	v.mtx.Unlock()
	if old.device != nil {
		_ = old.device.Close()
		old.unregister()
	}
	return nil
}

func (v *viiperBridge) openDevice(stream *viiperclient.DeviceStream, info *viiperclient.Device) (*viiperdevice.Device, error) {
	// The stream writer can exit as soon as it starts. Publish the owner
	// before the close callback can try to retire the address.
	var vd *viiperdevice.Device
	registered := make(chan struct{})
	vd = viiperdevice.New(stream, info, func() {
		<-registered
		if unregister := v.takeOutput(vd); unregister != nil {
			v.removeDevice(info, unregister)
		}
	})
	err := v.trackOutput(vd)
	close(registered)
	if err != nil {
		_ = vd.Close()
		return nil, err
	}
	return vd, nil
}

func (v *viiperBridge) closeDevices() {
	// Closing the server's listener alone leaves established sockets open.
	v.mtx.Lock()
	active := maps.Clone(v.active)
	v.mtx.Unlock()
	for _, output := range active {
		_ = output.device.Close()
	}
	v.removals.drain()
}

func (v *viiperBridge) finishCreate(id sdl.GamepadID, device *viiperdevice.Device, err error) {
	v.mtx.Lock()
	waiters := v.scheduled[id].waiters
	delete(v.scheduled, id)
	v.mtx.Unlock()

	claimed := false
	for _, w := range waiters {
		// One stream can have only one owner. Always complete canceled
		// requests too, including a transport that succeeded after timeout.
		switch {
		case err != nil:
			w.failed <- err
		case w.ctx.Err() != nil:
			w.failed <- w.ctx.Err()
		case v.ctx.Err() != nil:
			w.failed <- v.ctx.Err()
		case claimed:
			w.failed <- errors.New("virtual controller already claimed")
		default:
			select {
			case w.created <- device:
				claimed = true
			case <-w.ctx.Done():
				w.failed <- w.ctx.Err()
			case <-v.ctx.Done():
				w.failed <- v.ctx.Err()
			}
		}
	}
	if device != nil && !claimed {
		_ = device.Close()
	}
}

func (v *viiperBridge) removeDevice(device *viiperclient.Device, unregister func()) {
	remove := func(ctx context.Context) error {
		defer unregister()
		// A queued cleanup can run after a replacement was registered.
		v.mtx.Lock()
		replaced := v.active[virtualAddress{device.BusID, device.DevID}].device != nil
		v.mtx.Unlock()
		if replaced {
			return nil
		}
		_, err := v.client.DeviceRemoveCtx(ctx, device.BusID, device.DevID)
		return err
	}
	if v.removals.enqueue(remove) {
		return
	}
	if v.external {
		// A late response can outlive shutdown. Our own server tears down
		// its buses on exit, but an external server is still running.
		v.removals.run(remove)
	} else {
		unregister()
	}
}

func (v *viiperBridge) IsCreateDeviceScheduled(gamepadID sdl.GamepadID) bool {
	v.mtx.Lock()
	defer v.mtx.Unlock()

	_, ok := v.scheduled[gamepadID]
	return ok
}

func (v *viiperBridge) Info() *viiperclient.PingResponse {
	v.mtx.Lock()
	defer v.mtx.Unlock()

	if v.viiperServerInfo != nil {
		vi := *v.viiperServerInfo
		return &vi
	}
	return nil
}

func (v *viiperBridge) Ping(ctx context.Context) (*viiperclient.PingResponse, error) {
	slog.Debug("Pinging VIIPER server...")
	resp, err := v.client.PingCtx(ctx)
	if err != nil {
		v.mtx.Lock()
		v.viiperServerInfo = nil
		v.mtx.Unlock()
		return nil, err
	}
	if resp.Server != expectedServerName {
		return nil, fmt.Errorf("%w: got %q, expected %q", ErrInvalidViiperServer, resp.Server, expectedServerName)
	}

	v.mtx.Lock()
	defer v.mtx.Unlock()
	v.viiperServerInfo = resp
	slog.Info("VIIPER server ping successful", "version", resp.Version)

	if !isVersionSupported(resp.Version) {
		return nil, fmt.Errorf("%w: got %q, need >= %q", ErrUnsupportedViiperVersion, resp.Version, minSupportedVIIPERVersion)
	}

	return resp, nil
}

func (v *viiperBridge) Ready() bool {
	v.mtx.Lock()
	defer v.mtx.Unlock()

	return v.viiperServerInfo != nil
}

func (v *viiperBridge) ResolvedAddressAndPort() string {
	v.mtx.Lock()
	defer v.mtx.Unlock()

	if v.address != "" {
		ip, port, err := lookupIP(v.address)
		if err != nil {
			slog.Error("Failed to lookup VIIPER address", "address", v.address, "error", err)
			slog.Info("Returning as is...")
			return v.address
		}
		return net.JoinHostPort(ip.String(), port)
	}
	return defaultAddress
}

func (v *viiperBridge) IsLoopbackAddress() bool {
	return isLoopbackAddress(v.address)
}

func (v *viiperBridge) ensureBus(ctx context.Context) (busID uint32, err error) {
	// Serialize bus creation without holding the lock used by the input
	// thread to schedule new devices. Waiting for the bus is cancelable.
	select {
	case v.busGate <- struct{}{}:
		defer func() { <-v.busGate }()
	case <-ctx.Done():
		return 0, ctx.Err()
	case <-v.ctx.Done():
		return 0, v.ctx.Err()
	}

	if v.busID == 0 {
		slog.Debug("No previous VIIPER bus used, creating new bus")
		bus, err := v.client.BusCreateCtx(ctx, 0)
		if err != nil {
			return 0, err
		}
		v.busID = bus.BusID
		slog.Info("Created VIIPER bus", "busID", v.busID)
		return v.busID, nil
	}

	busResp, err := v.client.BusListCtx(ctx)
	if err != nil {
		return 0, err
	}
	if !slices.Contains(busResp.Buses, v.busID) {
		slog.Warn("Created VIIPER bus not found; Recreating")
		bus, err := v.client.BusCreateCtx(ctx, v.busID)
		if err != nil {
			return 0, err
		}
		v.busID = bus.BusID
		slog.Info("Re-Created VIIPER bus", "busID", v.busID)
	}
	return v.busID, nil
}

func isVersionSupported(v string) bool {
	parts := strings.Split(v, ".")
	if len(parts) != 3 {
		return false
	}
	major, err := strconv.Atoi(strings.Trim(parts[0], "vV"))
	if err != nil {
		return false
	}
	minor, err := strconv.Atoi(parts[1])
	if err != nil {
		return false
	}
	patchPart := parts[2]
	for i, r := range patchPart {
		if r < '0' || r > '9' {
			patchPart = patchPart[:i]
			break
		}
	}
	if patchPart == "" {
		return false
	}
	patch, err := strconv.Atoi(patchPart)
	if err != nil {
		return false
	}

	minParts := strings.Split(minSupportedVIIPERVersion, ".")
	minMajor, _ := strconv.Atoi(strings.Trim(minParts[0], "vV"))
	minMinor, _ := strconv.Atoi(minParts[1])
	minPatch, _ := strconv.Atoi(minParts[2])

	if major < minMajor {
		return false
	}
	if major == minMajor && minor < minMinor {
		return false
	}
	if major == minMajor && minor == minMinor && patch < minPatch {
		return false
	}
	return true
}

func lookupIP(addr string) (net.IP, string, error) {
	host, port, splitErr := net.SplitHostPort(addr)
	if splitErr != nil {
		slog.Error(
			"Failed to split VIIPER address",
			"address", addr,
			"error", splitErr,
		)
		return nil, port, splitErr
	}
	ips, lookupErr := net.LookupIP(host)
	if lookupErr != nil {
		slog.Error(
			"Failed to lookup VIIPER address host",
			"host", host,
			"error", lookupErr,
		)
		return nil, port, lookupErr
	}
	return ips[0], port, nil
}

func isLoopbackAddress(addr string) bool {
	ip, _, err := lookupIP(addr)
	if err != nil {
		return false
	}
	return ip.IsLoopback()
}

// NormalizeAddress replaces the host name "localhost" with 127.0.0.1 so that
// it is never resolved (it may resolve to ::1 first while VIIPER listens on IPv4 only).
func NormalizeAddress(addr string) string {
	host, port, err := net.SplitHostPort(addr)
	if err != nil || !strings.EqualFold(host, "localhost") {
		return addr
	}
	return net.JoinHostPort("127.0.0.1", port)
}

// A hot unplug must not block the input loop on the service. On shutdown,
// finish outstanding removals before closing the embedded API listener.
type removalQueue struct {
	addresses sync.RWMutex
	mu        sync.Mutex
	retry     chan struct{}
	stopping  bool
	active    sync.WaitGroup
}

// Cleanup owns addresses exclusively. Wait for it without pinning a canceled
// controller behind another player's USB attach or a slow external server.
func (q *removalQueue) beginAttach(ctx, bridge context.Context) error {
	for {
		if err := ctx.Err(); err != nil {
			return err
		}
		if err := bridge.Err(); err != nil {
			return err
		}
		q.mu.Lock()
		if q.addresses.TryRLock() {
			q.mu.Unlock()
			return nil
		}
		if q.retry == nil {
			q.retry = make(chan struct{})
		}
		retry := q.retry
		q.mu.Unlock()
		select {
		case <-retry:
		case <-ctx.Done():
			return ctx.Err()
		case <-bridge.Done():
			return bridge.Err()
		}
	}
}

func (q *removalQueue) enqueue(remove func(context.Context) error) bool {
	q.mu.Lock()
	defer q.mu.Unlock()
	if q.stopping {
		return false
	}
	q.active.Go(func() { q.run(remove) })
	return true
}

func (q *removalQueue) run(remove func(context.Context) error) {
	q.addresses.Lock()
	defer func() {
		q.mu.Lock()
		q.addresses.Unlock()
		if q.retry != nil {
			close(q.retry)
			q.retry = nil
		}
		q.mu.Unlock()
	}()
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()
	if err := remove(ctx); err != nil {
		slog.Error("Failed to remove VIIPER device", "error", err)
	}
}

func (q *removalQueue) drain() {
	q.mu.Lock()
	q.stopping = true
	q.mu.Unlock()
	q.active.Wait()
}
