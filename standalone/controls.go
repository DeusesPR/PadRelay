package standalone

import (
	"fmt"
	"strconv"

	"github.com/Alia5/VIIPER/device/xbox360"
	"padrelay.local/padrelay/sdl"
)

type buttonSource struct {
	id, label string
	button    sdl.GamepadButton
}

const synthetic = sdl.GamepadButtonInvalid

var sources = []buttonSource{
	{"a", "A", sdl.GamepadButtonSouth},
	{"b", "B", sdl.GamepadButtonEast},
	{"x", "X", sdl.GamepadButtonWest},
	{"y", "Y", sdl.GamepadButtonNorth},
	{"lb", "Left bumper", sdl.GamepadButtonLeftShoulder},
	{"rb", "Right bumper", sdl.GamepadButtonRightShoulder},
	{"ls", "Left stick click", sdl.GamepadButtonLeftStick},
	{"rs", "Right stick click", sdl.GamepadButtonRightStick},
	{"back", "View", sdl.GamepadButtonBack},
	{"start", "Menu", sdl.GamepadButtonStart},
	{"guide", "Steam button", sdl.GamepadButtonGuide},
	{"up", "D-pad up", sdl.GamepadButtonDpadUp},
	{"down", "D-pad down", sdl.GamepadButtonDpadDown},
	{"left", "D-pad left", sdl.GamepadButtonDpadLeft},
	{"right", "D-pad right", sdl.GamepadButtonDpadRight},
	{"r4", "R4", sdl.GamepadButtonRightPaddle1},
	{"l4", "L4", sdl.GamepadButtonLeftPaddle1},
	{"r5", "R5", sdl.GamepadButtonRightPaddle2},
	{"l5", "L5", sdl.GamepadButtonLeftPaddle2},
	{"quick", "Quick access button", sdl.GamepadButtonMisc1},
	// Triton buttons 16 (right) and 17 (left) map to misc2 and touchpad.
	{"rpad-click", "Right pad click", sdl.GamepadButtonMisc2},
	{"lpad-click", "Left pad click", sdl.GamepadButtonTouchpad},
	{"lt", "L2 full pull", synthetic},
	{"rt", "R2 full pull", synthetic},
	{"lt-soft", "L2 soft pull", synthetic},
	{"rt-soft", "R2 soft pull", synthetic},
	{"lpad-touch", "Left pad touch", synthetic},
	{"rpad-touch", "Right pad touch", synthetic},
	{"ls-touch", "Left stick touch", synthetic},
	{"rs-touch", "Right stick touch", synthetic},
	{"lg-touch", "Left grip touch", synthetic},
	{"rg-touch", "Right grip touch", synthetic},
	{"lpad-up", "Left pad D-pad up", synthetic},
	{"lpad-down", "Left pad D-pad down", synthetic},
	{"lpad-left", "Left pad D-pad left", synthetic},
	{"lpad-right", "Left pad D-pad right", synthetic},
	{"rpad-up", "Right pad D-pad up", synthetic},
	{"rpad-down", "Right pad D-pad down", synthetic},
	{"rpad-left", "Right pad D-pad left", synthetic},
	{"ls-up", "Left stick up", synthetic},
	{"ls-down", "Left stick down", synthetic},
	{"ls-left", "Left stick left", synthetic},
	{"ls-right", "Left stick right", synthetic},
	{"rs-up", "Right stick up", synthetic},
	{"rs-down", "Right stick down", synthetic},
	{"rs-left", "Right stick left", synthetic},
	{"rs-right", "Right stick right", synthetic},
	{"rpad-right", "Right pad D-pad right", synthetic},
}

type outputKind uint8

const (
	outputNone outputKind = iota
	outputXboxButton
	outputXboxTrigger
	outputKey
	outputMouseButton
	outputEditor
)

type action struct {
	id, label string
	kind      outputKind
	code      uint32
}

var actions = func() []action {
	items := []action{
		{"", "Unassigned", outputNone, 0},
		{"a", "Xbox A", outputXboxButton, xbox360.ButtonA},
		{"b", "Xbox B", outputXboxButton, xbox360.ButtonB},
		{"x", "Xbox X", outputXboxButton, xbox360.ButtonX},
		{"y", "Xbox Y", outputXboxButton, xbox360.ButtonY},
		{"lb", "Xbox LB", outputXboxButton, xbox360.ButtonLShoulder},
		{"rb", "Xbox RB", outputXboxButton, xbox360.ButtonRShoulder},
		{"ls", "Xbox left stick click", outputXboxButton, xbox360.ButtonLThumb},
		{"rs", "Xbox right stick click", outputXboxButton, xbox360.ButtonRThumb},
		{"back", "Xbox Back", outputXboxButton, xbox360.ButtonBack},
		{"start", "Xbox Start", outputXboxButton, xbox360.ButtonStart},
		{"guide", "Xbox Guide", outputXboxButton, xbox360.ButtonGuide},
		{"up", "Xbox D-pad up", outputXboxButton, xbox360.ButtonDPadUp},
		{"down", "Xbox D-pad down", outputXboxButton, xbox360.ButtonDPadDown},
		{"left", "Xbox D-pad left", outputXboxButton, xbox360.ButtonDPadLeft},
		{"right", "Xbox D-pad right", outputXboxButton, xbox360.ButtonDPadRight},
		{"lt", "Xbox LT (full press)", outputXboxTrigger, 0},
		{"rt", "Xbox RT (full press)", outputXboxTrigger, 1},
		{"mouse-left", "Mouse left button", outputMouseButton, 0},
		{"mouse-right", "Mouse right button", outputMouseButton, 1},
		{"mouse-middle", "Mouse middle button", outputMouseButton, 2},
		{"mouse-back", "Mouse back button", outputMouseButton, 3},
		{"wheel-up", "Mouse wheel up", outputMouseButton, 5},
		{"wheel-down", "Mouse wheel down", outputMouseButton, 6},
		{"mouse-forward", "Mouse forward button", outputMouseButton, 4},
	}
	keys := []struct {
		name string
		vk   uint32
	}{
		{"Space", 0x20}, {"Enter", 0x0d}, {"Escape", 0x1b}, {"Tab", 0x09}, {"Backspace", 0x08},
		{"Left Shift", 0xa0}, {"Right Shift", 0xa1}, {"Left Ctrl", 0xa2}, {"Right Ctrl", 0xa3},
		{"Left Alt", 0xa4}, {"Right Alt", 0xa5}, {"Up", 0x26}, {"Down", 0x28}, {"Left", 0x25},
		{"Right", 0x27}, {"Insert", 0x2d}, {"Delete", 0x2e}, {"Home", 0x24}, {"End", 0x23},
		{"Page Up", 0x21}, {"Page Down", 0x22},
	}
	for letter := 'A'; letter <= 'Z'; letter++ {
		keys = append(keys, struct {
			name string
			vk   uint32
		}{string(letter), uint32(letter)})
	}
	for digit := '0'; digit <= '9'; digit++ {
		keys = append(keys, struct {
			name string
			vk   uint32
		}{string(digit), uint32(digit)})
	}
	for i := 1; i <= 24; i++ {
		keys = append(keys, struct {
			name string
			vk   uint32
		}{fmt.Sprintf("F%d", i), uint32(0x6f + i)})
	}
	for i, name := range []string{"0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "*", "+", "Separator", "-", ".", "/"} {
		items = append(items, action{"key-" + strconv.Itoa(96+i), "Keyboard Numpad " + name, outputKey, uint32(96 + i)})
	}
	for _, key := range []struct {
		name string
		vk   uint32
	}{{"Caps Lock", 20}, {"Pause", 19}, {"Num Lock", 144}, {"Scroll Lock", 145}, {"Menu", 93}, {";", 186}, {"=", 187}, {",", 188}, {"-", 189}, {".", 190}, {"/", 191}, {"Grave", 192}, {"[", 219}, {"\\", 220}, {"]", 221}, {"'", 222}} {
		keys = append(keys, key)
	}
	for _, key := range keys {
		items = append(items, action{"key-" + strconv.Itoa(int(key.vk)), "Keyboard " + key.name, outputKey, key.vk})
	}
	return append(items, action{"open-editor", "Open PadRelay editor", outputEditor, 0})
}()

var actionIndex = func() map[string]int {
	m := make(map[string]int, len(actions))
	for i, action := range actions {
		m[action.id] = i
	}
	return m
}()

var sourceIndex = func() map[string]int {
	m := make(map[string]int, len(sources))
	for i, source := range sources {
		m[source.id] = i
	}
	return m
}()

var sdlSource = func() map[sdl.GamepadButton]int {
	m := make(map[sdl.GamepadButton]int, len(sources))
	for i, source := range sources {
		if source.button != synthetic {
			m[source.button] = i
		}
	}
	return m
}()

var touchSource = map[sdl.GamepadCapSense]int{
	sdl.GamepadCapSenseLeftStick:  sourceIndex["ls-touch"],
	sdl.GamepadCapSenseRightStick: sourceIndex["rs-touch"],
	sdl.GamepadCapSenseLeftGrip:   sourceIndex["lg-touch"],
	sdl.GamepadCapSenseRightGrip:  sourceIndex["rg-touch"],
}
