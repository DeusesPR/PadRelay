package sdl

import (
	"encoding/binary"
	"reflect"
	"testing"
)

func TestBufferedGamepadEvents(t *testing.T) {
	var b GamepadEventBuffer
	for i := range b.raw {
		b.raw[i] = byte(i % 2)
	}
	for _, kind := range []EventType{
		EventTypeGamepadAdded, EventTypeGamepadRemoved,
		EventTypeGamepadAxisMotion, EventTypeGamepadButtonDown, EventTypeGamepadButtonUp,
		EventTypeGamepadTouchpadDown, EventTypeGamepadTouchpadMotion, EventTypeGamepadTouchpadUp,
		EventTypeGamepadCapSenseTouch, EventTypeGamepadCapSenseRelease, EventTypeGamepadSensorUpdate,
		EventTypeJoystickBatteryUpdated,
	} {
		binary.NativeEndian.PutUint32(b.raw[:], uint32(kind))
		got, want := b.decode(), wrapEvent(&b.raw)
		if got == nil || !reflect.DeepEqual(got, want) {
			t.Fatalf("event %v got %#v, want %#v", kind, got, want)
		}
	}
	for _, kind := range []EventType{EventTypeUser, EventTypeGamepadUpdateComplete, EventTypeQuit} {
		binary.NativeEndian.PutUint32(b.raw[:], uint32(kind))
		if b.decode() != nil {
			t.Errorf("stale input on %v", kind)
		}
	}
}

func BenchmarkGamepadEvent(b *testing.B) {
	var buf GamepadEventBuffer
	binary.NativeEndian.PutUint32(buf.raw[:], uint32(EventTypeGamepadAxisMotion))
	b.Run("Snapshot", func(b *testing.B) {
		for b.Loop() {
			wrapEvent(&buf.raw)
		}
	})
	b.Run("Buffered", func(b *testing.B) {
		for b.Loop() {
			buf.decode()
		}
	})
}
