package standalone

import (
	"image"
	"slices"
	"testing"

	"padrelay.local/padrelay/input"
	"padrelay.local/padrelay/sdl"
)

func TestBatteryReadings(t *testing.T) {
	for _, tc := range []struct {
		state, percent int
		title, value   string
	}{
		{sdl.PowerStateOnBattery, 0, "Battery", "0%"},
		{sdl.PowerStateOnBattery, 100, "Battery", "100%"},
		{sdl.PowerStateOnBattery, -1, "Battery", "Unknown"},
		{sdl.PowerStateOnBattery, 255, "Battery", "Unknown"},
		{sdl.PowerStateCharging, 3, "Charging", "3%"},
		{sdl.PowerStateCharging, 101, "Battery", "Charging"},
		{sdl.PowerStateCharged, -1, "Battery", "Full"},
		{sdl.PowerStateNoBattery, 0, "Battery", "None"},
		{sdl.PowerStateUnknown, 0, "Battery", "Unknown"},
		{sdl.PowerStateError, 80, "Battery", "Unknown"},
	} {
		level := controllerBattery(tc.state, tc.percent)
		if title, value := level.labels(); title != tc.title || value != tc.value {
			t.Errorf("state %d level %d: got %q %q", tc.state, tc.percent, title, value)
		}
	}
}

func TestBatteryEventSelectionAndDisconnect(t *testing.T) {
	defer liveOutput.Store(liveOutput.Load())
	defer liveSnapshot.Store(liveSnapshot.Load())
	defer editorMeter.Store(editorMeter.Load())
	s := &session{id: 9, device: &input.Device{}, editing: true, meter: &signalMeter{product: 0x1304}}
	editorMeter.Store(s.meter)
	var alerts []int
	s.warnBattery = func(percent int) { alerts = append(alerts, percent) }
	report := func(which uint32, at uint64, percent int32) {
		s.handleEvent(&sdl.JoyBatteryEvent{
			BaseEvent: sdl.BaseEvent{Type: sdl.EventTypeJoystickBatteryUpdated, Timestamp: at},
			Which:     which, State: int32(sdl.PowerStateOnBattery), Percent: percent,
		})
	}
	s.profiles.BatteryAlert = 20
	report(9, 13, 15)
	report(8, 14, 90)
	report(9, 12, 80)
	if got := s.meter.battery.Load(); got == nil || got.percent != 15 || len(alerts) != 0 {
		t.Fatalf("editing should only show the active controller's latest reading: %v, %v", got, alerts)
	}
	s.stopMeter()
	s.editing = false
	s.checkBattery()
	s.checkBattery()
	s.closeDevice()
	report(9, 15, 4)
	if editorMeter.Load() != nil || s.battery != (batteryMonitor{}) || !slices.Equal(alerts, []int{15}) {
		t.Fatalf("disconnected controller retained state or alerted twice: %+v %v", s.battery, alerts)
	}
	s.id, s.device = 10, &input.Device{}
	report(9, 17, 1)
	report(10, 16, 8)
	if !slices.Equal(alerts, []int{15, 8}) {
		t.Fatalf("switching devices produced %v", alerts)
	}
}

func TestBatteryWarningHysteresis(t *testing.T) {
	s := &session{device: &input.Device{}}
	var alerts []int
	s.warnBattery = func(percent int) { alerts = append(alerts, percent) }
	send := func(state, percent int) { s.recordBattery(s.battery.timestamp+1, state, percent) }
	send(sdl.PowerStateOnBattery, 7) // Off
	s.profiles.BatteryAlert = 20
	s.checkBattery() // apply saved preference even without another event
	for _, level := range []int{7, 6, 21, 24, 19, -1, 255, 15, 0, 25, 20, 19} {
		send(sdl.PowerStateOnBattery, level)
	}
	send(sdl.PowerStateUnknown, 0)
	send(sdl.PowerStateOnBattery, 10)
	send(sdl.PowerStateCharging, 2)
	send(sdl.PowerStateOnBattery, 0)
	send(sdl.PowerStateCharged, -1)
	send(sdl.PowerStateNoBattery, 0)
	s.battery.wired = true
	send(sdl.PowerStateOnBattery, 2)
	s.profiles.BatteryAlert = 0
	s.checkBattery()
	s.battery.wired = false
	send(sdl.PowerStateOnBattery, 1)
	if !slices.Equal(alerts, []int{7, 20, 0}) {
		t.Fatalf("unexpected battery alerts %v", alerts)
	}
}

// Explicit developer-only fixtures. The live editor never invents a reading.
func batteryPreviewMeter(product uint16, dbm int32, state, percent int) *signalMeter {
	m := &signalMeter{product: product, threshold: 20}
	m.dbm.Store(dbm)
	m.setBattery(controllerBattery(state, percent))
	return m
}

func TestBatteryMeterPreview(t *testing.T) {
	dir := previewDirectory(t)
	s := hiddenEditor(t, profileSet{Default: newProfile("")}).style
	defer editorMeter.Store(editorMeter.Load())
	fixtures := []*signalMeter{
		nil,
		batteryPreviewMeter(0x1304, -42, sdl.PowerStateOnBattery, 82),
		batteryPreviewMeter(0x1304, -127, sdl.PowerStateOnBattery, 9),
		batteryPreviewMeter(0x1304, 0, sdl.PowerStateUnknown, -1),
		batteryPreviewMeter(0x1303, 0, sdl.PowerStateOnBattery, 100),
		batteryPreviewMeter(0x1302, 0, sdl.PowerStateCharging, 27),
		batteryPreviewMeter(0x1302, 0, sdl.PowerStateCharged, -1),
	}
	r := s.fieldRect(s.control(signalLabel)).inset(s.px(6))
	w, h := r.right-r.left, r.bottom-r.top
	b := newMapBitmap(0, w, h*int32(len(fixtures)))
	defer b.close()
	if b.dc == 0 {
		t.Fatal("could not create the meter preview")
	}
	for i, m := range fixtures {
		editorMeter.Store(m)
		y := int32(i) * h
		s.paintSignal(&editorItem{dc: b.dc, rect: editorRect{0, y, w, y + h}})
	}
	mapGdiFlush.Call()
	img := image.NewRGBA(image.Rect(0, 0, int(w), int(b.height)))
	for k := 0; k < len(img.Pix); k += 4 {
		img.Pix[k], img.Pix[k+1], img.Pix[k+2], img.Pix[k+3] = b.pixels[k+2], b.pixels[k+1], b.pixels[k], 255
	}
	writePreview(t, dir, "battery", img)
}
