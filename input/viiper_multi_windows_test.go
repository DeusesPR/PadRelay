package input

import (
	"bytes"
	"context"
	"log/slog"
	"net"
	"strconv"
	"testing"
	"time"

	"github.com/Alia5/VIIPER/device/xbox360"
	"github.com/Alia5/VIIPER/padrelayembed"
	"github.com/Alia5/VIIPER/usb"
	"github.com/Alia5/VIIPER/usbip"
	"github.com/Alia5/VIIPER/viiperclient"
	"padrelay.local/padrelay/input/viiperdevice"
	"padrelay.local/padrelay/sdl"
)

// Run against the real bus with simulated USB reads. The built-in Xbox
// endpoint and the optional socket transport must isolate players equally.
func TestFourXboxControllersLoopback(t *testing.T) {
	for _, direct := range []bool{true, false} {
		name := "Stream"
		if direct {
			name = "Local"
		}
		t.Run(name, func(t *testing.T) { testFourXboxControllers(t, direct) })
	}
}

func testFourXboxControllers(t *testing.T, direct bool) {
	client, _, host, stop, err := viiperembed.StartHost(slog.New(slog.DiscardHandler), false)
	if err != nil {
		t.Fatal(err)
	}
	defer stop()
	lookup := host.Bus
	ctx, cancel := context.WithTimeout(t.Context(), 20*time.Second)
	defer cancel()
	bridge := &viiperBridge{
		ctx: ctx, client: client, outputs: NewOutputTracker(), scheduled: make(map[sdl.GamepadID]*createDeviceEntry), busGate: make(chan struct{}, 1),
	}
	if direct {
		bridge.host = host
	}
	defer bridge.closeDevices()
	type player struct {
		device  Device // no physical gamepad
		virtual *viiperdevice.Device
		host    usb.Device
		state   xbox360.InputState
	}
	var players [4]player
	unplug := func(p *player) {
		p.device.Lock()
		p.device.Close()
		p.device.Unlock()
	}
	attach := func(p *player, id sdl.GamepadID) func() {
		created, failed := bridge.CreateDevice(ctx, id, defaultDeviceType)
		return func() {
			t.Helper()
			select {
			case p.virtual = <-created:
			case err := <-failed:
				t.Fatalf("SDL %d: %v", id, err)
			case <-ctx.Done():
				t.Fatalf("SDL %d: attachment timed out", id)
			}
			p.device.Lock()
			p.device.SetViiperDevice(p.virtual)
			p.device.Unlock()
			*p.virtual.State() = &p.state
			info := p.virtual.Info()
			bus := lookup(info.BusID)
			if bus == nil {
				t.Fatal("missing bus", info.BusID)
			}
			for _, endpoint := range bus.GetAllDeviceMetas() {
				if strconv.Itoa(int(endpoint.Meta.DevID)) == info.DevID {
					p.host = endpoint.Dev
					// Drain the initial neutral report before sending input.
					if !bytes.Equal(p.host.HandleTransfer(ctx, 1, usbip.DirIn, nil), xbox360.NewInputState().BuildReport()) {
						t.Fatal("new controller did not start neutral")
					}
					return
				}
			}
			t.Fatal("missing host endpoint", info.DevID)
		}
	}
	// Submit all requests before receiving, with unrelated physical IDs.
	var finish [4]func()
	for i, id := range []sdl.GamepadID{91, 6, 103, 42} {
		defer unplug(&players[i])
		finish[i] = attach(&players[i], id)
	}
	for i := range finish {
		finish[3-i]()
	}
	bus := lookup(players[0].virtual.Info().BusID)
	check := func(round int) {
		t.Helper()
		bridge.outputs.mtx.Lock()
		tracked := len(bridge.outputs.active)
		bridge.outputs.mtx.Unlock()
		if tracked != len(players) {
			t.Fatalf("tracked %d outputs, want %d", tracked, len(players))
		}
		if len(bus.Devices()) != len(players) {
			t.Fatalf("expected four devices on one bus, got %d", len(bus.Devices()))
		}
		for i := range players {
			p := &players[i]
			p.state = xbox360.InputState{
				Buttons: xbox360.ButtonA << i, LT: uint8(10 + i + round), RT: uint8(210 - i),
				LX: int16(1000 + i), RY: -int16(2000 + i + round),
			}
			p.virtual.QueueStateSend()
		}
		var want [4][2]uint16
		ids, serials := map[string]bool{}, map[string]bool{}
		for i := range players {
			p := &players[i]
			if got := p.host.HandleTransfer(ctx, 1, usbip.DirIn, nil); !bytes.Equal(got, p.state.BuildReport()) {
				t.Fatalf("player %d input: %x, want %x", i+1, got, p.state.BuildReport())
			}
			info := p.virtual.Info()
			desc := p.host.GetDescriptor()
			serial := desc.Strings[desc.Device.ISerialNumber]
			if info.BusID != bus.BusID() || ids[info.DevID] || serial == "" || serials[serial] {
				t.Fatalf("wrong bus or duplicate identity: %v, serial %q", info, serial)
			}
			if info.DevID == "1" && serial != xbox360.MakeDescriptor().Strings[desc.Device.ISerialNumber] {
				t.Fatal("primary controller identity changed")
			}
			ids[info.DevID], serials[serial] = true, true
			left, right := byte(12+i+round), byte(240-i-round)
			want[i] = [2]uint16{uint16(left) * 257, uint16(right) * 257}
			p.host.HandleTransfer(ctx, 1, usbip.DirOut, []byte{0, 8, 0, left, right, 0, 0, 0})
		}
		for i := range players {
			awaitVibration(t, ctx, &players[i].device, want[i])
		}
	}
	check(0)
	p := &players[1]
	old, oldHost := p.virtual, p.host
	unplug(p)
	bridge.removals.active.Wait()
	if !old.IsClosed() || len(bus.Devices()) != 3 || bus.GetDeviceContext(oldHost) != nil {
		t.Fatal("unplug left a stale virtual controller")
	}
	attach(p, 176)()
	if p.host == oldHost || p.virtual.Info().DevID != old.Info().DevID {
		t.Fatal("expected a fresh controller in the vacant USB slot")
	}
	_ = old.Close()
	p.device.handleXbox360Feedback(old, &xbox360.XRumbleState{LeftMotor: 255})
	awaitVibration(t, ctx, &p.device, [2]uint16{})
	check(20)
	// Losing the server-side endpoint before the API socket closes can
	// hand its address to a new controller. Late cleanup must spare it.
	p = &players[2]
	old = p.virtual
	if err := bus.Remove(p.host); err != nil {
		t.Fatal(err)
	}
	attach(p, 217)()
	if !old.IsClosed() || old.Info().DevID != p.virtual.Info().DevID {
		t.Fatal("a stale stream survived reassignment of its USB address")
	}
	stale := old.Info()
	bridge.removeDevice(&stale, bridge.outputs.registerDevice(stale))
	bridge.removals.active.Wait()
	check(40)
	// Simulate a shutdown while three controllers are still attached.
	unplug(&players[0])
	cancel()
	bridge.closeDevices()
	for i := range players {
		if !players[i].virtual.IsClosed() {
			t.Fatalf("player %d stream survived shutdown", i+1)
		}
	}
	if len(bus.Devices()) != 0 || len(bridge.active) != 0 || bridge.outputs.hasPendingOrActiveVIDPID(viiperXboxVID, viiperXboxPID) {
		t.Fatal("controller leaked after shutdown")
	}
	_, failed := bridge.CreateDevice(t.Context(), 319, defaultDeviceType)
	select {
	case err := <-failed:
		if err != context.Canceled {
			t.Fatal("expected shutdown cancellation, got", err)
		}
	default:
		t.Fatal("started attaching to a stopped bridge")
	}
}

func awaitVibration(t *testing.T, ctx context.Context, d *Device, want [2]uint16) {
	t.Helper()
	for {
		d.Lock()
		got := d.vibration.game
		d.Unlock()
		if got == want {
			return
		}
		select {
		case <-ctx.Done():
			t.Fatalf("vibration = %v, want %v", got, want)
		case <-time.After(time.Millisecond):
		}
	}
}

func TestIdleXboxDisconnect(t *testing.T) {
	// A loopback peer drops the stream with rumble active and no pending
	// input writes. The session must still learn that it needs to reconnect.
	listener, err := net.Listen("tcp4", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	defer listener.Close()
	ctx, cancel := context.WithTimeout(t.Context(), 3*time.Second)
	defer cancel()
	client := viiperclient.New(listener.Addr().String())
	stream, err := client.OpenStream(ctx, 1, "3")
	if err != nil {
		t.Fatal(err)
	}
	vd := viiperdevice.New(stream, &viiperclient.Device{BusID: 1, DevID: "3", Type: defaultDeviceType}, nil)
	defer vd.Close()
	peer, err := listener.Accept()
	if err != nil {
		t.Fatal(err)
	}
	defer peer.Close()
	var d Device
	d.SetViiperDevice(vd)
	if _, err := peer.Write([]byte{33, 87}); err != nil {
		t.Fatal(err)
	}
	awaitVibration(t, ctx, &d, [2]uint16{33 * 257, 87 * 257})
	_ = peer.Close()
	select {
	case <-vd.DeviceCtx.Done():
	case <-ctx.Done():
		t.Fatal("feedback EOF did not wake an idle controller")
	}
	awaitVibration(t, ctx, &d, [2]uint16{})
	d.handleXbox360Feedback(vd, &xbox360.XRumbleState{LeftMotor: 1})
	awaitVibration(t, ctx, &d, [2]uint16{})
}
