package standalone

import (
	"strings"
	"testing"
)

func TestPuckSignal(t *testing.T) {
	// Includes the leading report ID and possible HID padding.
	for _, length := range []int{13, 64} {
		b := make([]byte, length)
		b[0] = 0x7b
		b[9] = 0xdd
		if dbm, ok := puckRSSI(b); !ok || dbm != -35 {
			t.Fatal(dbm, ok)
		}
		b[0] = 0x45
		if _, ok := puckRSSI(b); ok {
			t.Fatal("mistook an input report for radio data")
		}
		b[0] = 0x7b
		for _, value := range []byte{0, 1, 127, 128} {
			b[9] = value
			if _, ok := puckRSSI(b); ok {
				t.Fatal(value)
			}
		}
	}
	if _, ok := puckRSSI(make([]byte, 9)); ok {
		t.Fatal("short report")
	}
	for _, tc := range []struct {
		dbm  int32
		bars int
	}{{0, 0}, {-35, 4}, {-60, 3}, {-71, 2}, {-90, 1}} {
		if got := signalBars(tc.dbm); got != tc.bars {
			t.Fatal(got, tc)
		}
	}
}
func TestPuckCollection(t *testing.T) {
	p := `\\?\HID#VID_28DE&PID_1304&MI_03&Col03#test`
	if !puckCollection(p) {
		t.Fatal("puck vendor collection rejected")
	}
	for _, wrong := range []string{"", strings.Replace(p, "1304", "1303", 1), strings.Replace(p, "Col03", "Col01", 1), strings.Replace(p, "Col03", "Col02", 1), strings.Replace(p, "MI_03", "MI_06", 1)} {
		if puckCollection(wrong) {
			t.Fatal("unexpected collection", wrong)
		}
	}
}
func TestSliderBounds(t *testing.T) {
	for _, s := range sliders {
		if s.value(-10, 5, 105) != s.minimum || s.value(200, 5, 105) != s.maximum || s.position(s.minimum, 5, 105) != 5 || s.position(s.maximum, 5, 105) != 105 {
			t.Fatal(s)
		}
		for x := int32(5); x <= 105; x++ {
			if s.value(x, 5, 105) > s.value(x+1, 5, 105) {
				t.Fatal("reversed slider")
			}
		}
	}
}
