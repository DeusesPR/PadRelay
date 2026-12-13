package standalone

import (
	"testing"
	"time"

	"padrelay.local/padrelay/sdl"
)

// Exercise one input update and its output report without device I/O, Windows
// scheduling, or the USB/IP transport. Keep this distinct from hardware latency.
func BenchmarkMappedReport(b *testing.B) {
	for _, set := range []bool{false, true} {
		name := "Default"
		p := newProfile("")
		if set {
			name = "ActionSet"
			p.Sets = []actionSet{{Name: "Camera", Hold: "l5", Latch: true, Bindings: map[string]binding{"r4": {Output: "y", Mode: modeHeld}}}}
		}
		b.Run(name, func(b *testing.B) {
			e := newEngine(p)
			now := time.Now()
			if set {
				e.setButton(sourceIndex["l5"], true, now)
				now = now.Add(time.Second)
				e.output(now)
				e.setButton(sourceIndex["l5"], false, now)
				if e.activeSet != 1 {
					b.Fatal("inactive set")
				}
			}
			b.ReportAllocs()
			for b.Loop() {
				now = now.Add(time.Millisecond)
				e.setAxis(sdl.GamepadAxisRightTrigger, int16(now.UnixNano()>>12&32767), now)
				e.output(now)
			}
		})
	}
}
