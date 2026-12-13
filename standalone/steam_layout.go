package standalone

import (
	"errors"
	"fmt"
	"slices"
	"strconv"
	"strings"
)

type steamSwitch struct {
	key, target string
	delay       int
}
type steamPreset struct {
	profile
	changes []steamSwitch
	name    string
}

func (l *layoutFile) note(s string) {
	if len(l.Notes) >= 80 {
		if len(l.Notes) == 80 {
			l.Notes = append(l.Notes, "Additional unsupported settings omitted.")
		}
		return
	}
	if len(s) > 220 {
		s = string([]rune(s)[:min(210, len([]rune(s)))]) + "…"
	}
	if !slices.Contains(l.Notes, s) {
		l.Notes = append(l.Notes, s)
	}
}

// Keep a valid Steam mapping even when its display name is too long or
// includes line breaks or directional overrides.
func steamLabel(raw, fallback string) string {
	var label strings.Builder
	n := 0
	for _, r := range strings.TrimSpace(raw) {
		if n == 128 {
			break
		}
		if !layoutLabel(string(r)) {
			r = ' '
		}
		label.WriteRune(r)
		n++
	}
	if clean := strings.TrimSpace(label.String()); clean != "" {
		return clean
	}
	return fallback
}

func convertSteam(data []byte) (layoutFile, error) {
	r, err := parseKV(data)
	if err != nil {
		return layoutFile{}, err
	}
	if r.key != "controller_mappings" {
		return layoutFile{}, errors.New("choose a Steam controller_mappings VDF")
	}
	title := r.get("title")
	if title == "" || strings.HasPrefix(title, "#") {
		title = r.child("localization").child("english").get("title")
	}
	title = steamLabel(title, "Steam controller layout")
	l := layoutFile{Format: layoutFormat, Title: title, SteamVDF: data}
	groups := map[string]kv{}
	presets := map[string]*steamPreset{}
	var order []string
	for _, g := range r.children {
		if g.key == "group" {
			groups[g.get("id")] = g
		}
	}
	uses := 0
	for _, v := range r.children {
		if v.key != "preset" {
			continue
		}
		id, err := strconv.Atoi(v.get("id"))
		if err != nil || id < 0 || id > 100000 || len(order) >= 64 {
			return layoutFile{}, errors.New("invalid Steam preset index")
		}
		num := strconv.Itoa(id + 1)
		if presets[num] != nil {
			return layoutFile{}, errors.New("duplicate Steam preset")
		}
		name := v.get("name")
		if t := r.child("actions").child(name).get("title"); t != "" {
			name = t
		}
		name = steamLabel(name, "Set "+num)
		if strings.EqualFold(name, "Base") {
			name = "Set " + num
		}
		p := &steamPreset{profile: newProfile(""), name: name}
		presets[num] = p
		order = append(order, num)
		// Steam leaves unassigned controls silent. PadRelay normally passes them through.
		for _, s := range sources {
			p.Bindings[s.id] = binding{Mode: modeHeld, Rate: defaultRate}
		}
		for i, s := range axisSources {
			a := p.axis(i)
			a.Target = targetOff
			p.Axes[s.id] = a
		}
		seen := map[string]bool{}
		for _, entry := range v.child("group_source_bindings").children {
			fields := strings.Fields(strings.ToLower(entry.value))
			if len(fields) < 2 || fields[1] == "inactive" {
				continue
			}
			g, ok := groups[entry.key]
			if !ok || fields[1] != "active" || seen[fields[0]] {
				l.note("Skipped missing or shifted group: " + entry.value)
				continue
			}
			seen[fields[0]] = true
			uses += len(g.child("inputs").children) + 1
			if uses > 5000 {
				return layoutFile{}, errors.New("too many Steam inputs")
			}
			l.group(p, fields[0], g)
		}
	}
	base := presets["1"]
	if base == nil {
		return layoutFile{}, errors.New("no default Steam preset")
	}
	l.Profile = base.profile
	for _, num := range order {
		if num == "1" {
			continue
		}
		p := presets[num]
		added := false
		for _, c := range base.changes {
			if c.target != num {
				continue
			}
			if !slices.Contains(p.changes, steamSwitch{c.key, "1", c.delay}) {
				continue
			}
			s := actionSet{Name: p.name, Hold: c.key, HoldMS: c.delay, Latch: true, Bindings: p.Bindings, Axes: p.Axes}
			for k, b := range s.Bindings {
				if b == base.Bindings[k] {
					delete(s.Bindings, k)
				}
			}
			for k, a := range s.Axes {
				if a == base.Axes[k] {
					delete(s.Axes, k)
				}
			}
			l.Profile.Sets = append(l.Profile.Sets, s)
			if l.Profile.validate() != nil {
				l.Profile.Sets = l.Profile.Sets[:len(l.Profile.Sets)-1]
				continue
			}
			added = true
			if c.delay != 0 {
				l.note("A short tap keeps its normal action. You can change the hold time under Shortcut.")
			}
			if len(p.changes) > 1 {
				l.note("Additional switches in " + p.name + " were skipped.")
			}
			break
		}
		if !added {
			l.note("Skipped set " + p.name + " — no matching two-way button switch.")
		}
	}
	if len(base.changes) != len(l.Profile.Sets) {
		l.note("Some Steam set changes could not be paired.")
	}
	l.note("PadRelay uses its own timing and movement settings. Steam haptics are skipped.")
	return l, l.validate()
}

var steamButtons = map[string]string{
	"button_a": "a", "button_b": "b", "button_x": "x", "button_y": "y",
	"button_back_left": "l4", "button_back_right": "r4", "button_menu": "back", "button_escape": "start", "left_bumper": "lb", "right_bumper": "rb",
	"button_back_left_upper": "l4", "button_back_right_upper": "r4", "button_back_left_lower": "l5", "button_back_right_lower": "r5",
	"dpad_north": "up", "dpad_south": "down", "dpad_east": "right", "dpad_west": "left",
}

func (l *layoutFile) group(p *steamPreset, src string, g kv) {
	mode := g.get("mode")
	settings := g.child("settings")
	ax, ok := map[string]int{"joystick": leftStick, "right_joystick": rightStick, "left_trigger": leftTrigger, "right_trigger": rightTrigger, "left_trackpad": leftPad, "right_trackpad": rightPad, "gyro": gyro}[src]
	prefix := ""
	var analog string
	if ok {
		prefix = []string{"ls", "rs", "lt", "rt", "lpad", "rpad", ""}[ax]
		a := p.axis(ax)
		switch mode {
		case "joystick_move", "mouse_joystick":
			a.Target = targetLeftStick
			if ax == rightStick || ax == rightPad || settings.get("output_joystick") == "2" {
				a.Target = targetRightStick
			}
			if settings.get("output_joystick") == "1" {
				a.Target = targetLeftStick
			}
			if mode == "mouse_joystick" {
				l.note(src + " uses stick movement without Steam trackball physics.")
			}
		case "trigger":
			a.Threshold = 85
			a.Soft = 15
			switch settings.get("output_trigger") {
			case "1":
				a.Target = targetLeftTrig
				analog = "lt"
			case "2":
				a.Target = targetRightTrig
				analog = "rt"
			}
		case "joystick_mouse":
			a.Target = targetMouse
			a.Deadzone = 18
			l.note(src + " uses PadRelay mouse speed.")
		case "absolute_mouse":
			a.Target = targetMouse
			l.note(src + " uses relative mouse movement with PadRelay sensitivity.")
		case "dpad":
			a.Target = targetDPad
			if ax == leftStick || ax == rightStick {
				a.Deadzone = 24
			} else if settings.get("requires_click") != "0" {
				a.Target = targetClickPad
			}
		case "single_button":
		default:
			l.note("Movement skipped: " + src + " / " + mode)
		}
		if !slices.Contains(axisSources[ax].targets, a.Target) {
			a.Target = targetOff
			l.note("Unsupported movement: " + src + " / " + mode)
		}
		p.Axes[axisSources[ax].id] = a
	} else if src != "switch" && src != "button_diamond" && src != "dpad" {
		l.note("Source skipped: " + src)
		return
	}
	for _, in := range g.child("inputs").children {
		id := steamButtons[in.key]
		if ok {
			switch in.key {
			case "click":
				id = prefix
				if ax == leftPad || ax == rightPad {
					id += "-click"
				}
			case "edge":
				if mode == "trigger" {
					id = prefix + "-soft"
				}
			case "touch":
				id = prefix + "-touch"
			default:
				if mode == "dpad" {
					id = prefix + "-" + id
				} else {
					id = ""
				}
			}
		}
		if _, valid := sourceIndex[id]; !valid {
			l.note("Input skipped: " + src + " / " + in.key)
			continue
		}
		b := l.activators(p, id, in.child("activators"))
		if b.Output != "" {
			if b.Output == analog && b.Mode == modeHeld && b.Also == "" {
				continue
			}
			if analog != "" && (b.Output == analog || b.Also == analog) {
				l.note(src + " analog travel may mask digital presses.")
			}
			p.Bindings[id] = b
		}
	}
	if mode == "trigger" && g.child("inputs").child("click").key == "" && p.Bindings[prefix+"-soft"].Output != "" {
		p.Bindings[prefix] = p.Bindings[prefix+"-soft"]
	}
}
func (l *layoutFile) activators(p *steamPreset, id string, acts kv) binding {
	var result binding
	for _, a := range acts.children {
		s := a.child("settings")
		b := binding{Mode: modeHeld, Rate: defaultRate}
		switch a.key {
		case "soft_press":
			l.note(id + " uses a physical press instead of a Steam pressure threshold.")
		case "full_press":
		case "start_press":
			b.Mode = modeStart
		case "release", "release_press":
			b.Mode = modeRelease
		case "long_press":
			if s.get("long_press_time") != "0" {
				b.Mode = modeLong
				b.Delay = 500
			}
		default:
			l.note(id + " skipped " + a.key)
			continue
		}
		if s.get("toggle") == "1" {
			b.Mode = modeToggle
		}
		if s.get("hold_repeats") == "1" {
			b.Mode = modeRapidHeld
			if s.get("toggle") == "1" {
				b.Mode = modeRapidToggle
			}
			l.note(fmt.Sprintf("%s repeats %d times per second. Adjust it if Steam’s speed (%s) feels different.", sources[sourceIndex[id]].label, defaultRate, s.get("repeat_rate")))
		}
		for _, cmd := range a.child("bindings").children {
			if cmd.key != "binding" {
				l.note("Unsupported binding: " + cmd.key)
				continue
			}
			raw, _, _ := strings.Cut(cmd.value, ",")
			w := strings.Fields(strings.ToLower(raw))
			if len(w) < 2 {
				l.note("Skipped: " + raw)
				continue
			}
			if w[0] == "controller_action" && w[1] == "change_preset" && len(w) >= 3 {
				delay := 0
				if a.key == "long_press" {
					delay = 500
				} else if a.key != "full_press" {
					l.note("Skipped set change on " + a.key)
					continue
				}
				p.changes = append(p.changes, steamSwitch{id, w[2], delay})
				continue
			}
			out := steamOutput(w[0], w[1])
			if out == "" {
				l.note(id + " skipped: " + raw)
				continue
			}
			if b.Output == "" {
				b.Output = out
			} else if out != b.Output && b.Also == "" {
				b.Also = out
			} else {
				l.note(id + " skipped extra output: " + raw)
			}
		}
		if b.Output == "" {
			continue
		}
		if result.Output == "" {
			result = b
			continue
		}
		if result.Output == b.Output && result.Also == b.Also && ((result.Mode == modeStart && b.Mode == modeRelease) || (result.Mode == modeRelease && b.Mode == modeStart)) {
			result.Mode = modeEdges
			continue
		}
		l.note(id + " skipped additional activator: " + a.key)
	}
	return result
}

func steamOutput(kind, name string) string {
	switch kind {
	case "xinput_button":
		if alias := map[string]string{"select": "back", "shoulder_left": "lb", "shoulder_right": "rb", "joystick_left": "ls", "joystick_right": "rs", "trigger_left": "lt", "trigger_right": "rt"}[name]; alias != "" {
			return alias
		}
		id := strings.TrimPrefix(name, "dpad_")
		if k := actions[actionIndex[id]].kind; k == outputXboxButton || k == outputXboxTrigger {
			return id
		}
	case "mouse_button":
		if _, ok := actionIndex["mouse-"+name]; ok {
			return "mouse-" + name
		}
	case "mouse_wheel":
		if name == "scroll_up" {
			return "wheel-up"
		}
		if name == "scroll_down" {
			return "wheel-down"
		}
	case "key_press":
		if alias := map[string]string{"return": "enter", "capslock": "caps_lock", "forward_slash": "/", "single_quote": "'", "backslash": "\\", "comma": ",", "period": ".", "semicolon": ";", "minus": "-", "equal": "="}[name]; alias != "" {
			name = alias
		}
		name = strings.ReplaceAll(strings.TrimSuffix(name, "_arrow"), "control", "ctrl")
		for _, a := range actions {
			if a.kind == outputKey && strings.EqualFold(a.label, "Keyboard "+strings.ReplaceAll(name, "_", " ")) {
				return a.id
			}
		}
	}
	return ""
}
