package standalone

// The first page of each physical part is what opens when the image is clicked.
// A page is either a button source or an analog source, never both.
type part struct {
	id, name string
	pages    []string
}

var parts = func() []part {
	var list []part
	for _, id := range []string{"a", "b", "x", "y", "up", "down", "left", "right", "back", "start", "guide", "quick", "lb", "rb"} {
		list = append(list, part{id, sources[sourceIndex[id]].label, []string{id}})
	}
	return append(list,
		part{"ls", "Left stick", []string{"left-stick", "ls", "ls-touch", "ls-up", "ls-down", "ls-left", "ls-right"}},
		part{"rs", "Right stick", []string{"right-stick", "rs", "rs-touch", "rs-up", "rs-down", "rs-left", "rs-right"}},
		part{"lpad-click", "Left trackpad", []string{"left-pad", "lpad-click", "lpad-touch", "lpad-up", "lpad-down", "lpad-left", "lpad-right"}},
		part{"rpad-click", "Right trackpad", []string{"right-pad", "rpad-click", "rpad-touch", "rpad-up", "rpad-down", "rpad-left", "rpad-right"}},
		part{"lt", "L2 trigger", []string{"left-trigger", "lt-soft", "lt"}},
		part{"rt", "R2 trigger", []string{"right-trigger", "rt-soft", "rt"}},
		part{"l4", "L4", []string{"l4"}}, part{"r4", "R4", []string{"r4"}},
		part{"l5", "L5", []string{"l5"}}, part{"r5", "R5", []string{"r5"}},
		part{"lg-touch", "Left grip", []string{"lg-touch"}}, part{"rg-touch", "Right grip", []string{"rg-touch"}},
		part{"gyro", "Gyro", []string{"gyro"}})
}()

func (p part) side(current bool) bool {
	switch p.id {
	case "lb", "rb", "gyro":
		return current
	case "lt", "rt", "l4", "r4", "l5", "r5", "lg-touch", "rg-touch":
		return true
	default:
		return false
	}
}

func actionGroup(a action) int {
	switch a.kind {
	case outputXboxButton, outputXboxTrigger:
		return 0
	case outputKey:
		return 1
	case outputMouseButton:
		return 2
	case outputEditor:
		return 3
	default:
		return 4
	}
}
