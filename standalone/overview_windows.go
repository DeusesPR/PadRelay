package standalone

import (
	"fmt"
	"strings"
	"unsafe"
)

func (e *editor) setDetail(detail bool) {
	e.stopPick()
	e.activationControls(false)
	e.detail = detail
	if !detail {
		e.hideExtra()
		e.visible(false, titleLabel, summaryLabel, outputList, outputLabel, behaviorLabel, behaviorList, rateLabel, rateEdit, helpLabel, axisLabelID, axisTargetList, curveLabel, curveList, deadzoneEdit, deadzoneLabel, sensitivityEdit, sensitivityLabel, invertXCheck, invertYCheck, thresholdEdit, thresholdLabel, activationList, activationLabel)
	}
	e.visible(detail, doneButton, resetButton, helpLabel, titleLabel)
	e.layoutViews()
	editorInvalidateRect.Call(e.hwnd.Load(), 0, 1)
}

type controlMark uint8

const (
	markChanged controlMark = 1 << iota
	markSwitch
)

var (
	plusPolygon   = plus.NewProc("GdipFillPolygonI")
	editorPolygon = editorGDI.NewProc("Polygon")
)

type overviewState struct {
	labels map[string]string
	hover  map[string]string
	marks  map[string]controlMark
	idle   [2]string
}

func (e *editor) overview() {
	e.setDetail(false)
	e.followSide()
	e.refreshMappingLabels()
	e.refresh(true)
}

func (e *editor) refreshMappingLabels() {
	p := e.profiles.at(e.profile)
	cur := e.current()
	base := newProfile("")
	if e.set > 0 {
		base = p.effective(0)
	}
	state := buildOverviewState(*p, cur, base, e.set)
	for _, m := range e.views() {
		if m != nil {
			m.labels = state.labels
			m.hoverLabels = state.hover
			m.controlMarks = state.marks
			m.idleSummary = state.idle
			if m.hwnd != 0 {
				m.invalidate()
			} else {
				m.frameValid = false
			}
		}
	}
}

func normalizeBinding(b binding) binding {
	if b.Output == "" {
		return binding{}
	}
	out := binding{Output: b.Output, Also: b.Also, Mode: b.Mode}
	if b.Mode == modeTap || b.Mode == modeLong || b.Mode == modeDouble {
		if b.Delay == 0 {
			out.Delay = defaultDelay
		} else {
			out.Delay = b.Delay
		}
	}
	if isRapid(b.Mode) {
		out.Rate = b.Rate
	}
	return out
}

func normalizeAxis(i int, a axisOptions) axisOptions {
	out := axisOptions{Target: a.Target}
	if i == leftTrigger || i == rightTrigger {
		out.Threshold = a.Threshold
		out.Soft = a.softThreshold()
		if a.Target != targetOff {
			out.Deadzone = a.Deadzone
			out.Sensitivity = a.Sensitivity
			out.Curve = a.Curve
		}
		return out
	}
	if a.Target == targetOff {
		return out
	}
	out.Deadzone = a.Deadzone
	out.Sensitivity = a.Sensitivity
	out.Curve = a.Curve
	out.InvertX = a.InvertX
	out.InvertY = a.InvertY
	if i == gyro {
		out.Activation = a.Activation
	}
	return out
}

func partForSource(sourceID string) string {
	if sourceID == "" {
		return ""
	}
	for _, pt := range parts {
		if pt.id == sourceID {
			return pt.id
		}
		for _, page := range pt.pages {
			if page == sourceID {
				return pt.id
			}
		}
	}
	return ""
}

func dormantDirection(p profile, key string) bool {
	switch key {
	case "ls-up", "ls-down", "ls-left", "ls-right":
		return p.axis(leftStick).Target != targetDPad
	case "rs-up", "rs-down", "rs-left", "rs-right":
		return p.axis(rightStick).Target != targetDPad
	case "lpad-up", "lpad-down", "lpad-left", "lpad-right":
		t := p.axis(leftPad).Target
		return t != targetDPad && t != targetClickPad
	case "rpad-up", "rpad-down", "rpad-left", "rpad-right":
		t := p.axis(rightPad).Target
		return t != targetDPad && t != targetClickPad
	default:
		return false
	}
}

func consumedSwitchSources(sets []actionSet) map[string]bool {
	var consumed map[string]bool
	for _, s := range sets {
		if s.Hold == "" || s.Second != "" || s.HoldMS != 0 {
			continue
		}
		if _, ok := sourceIndex[s.Hold]; !ok {
			continue
		}
		// An overlapping delayed chord supersedes the single-button switch
		// while held, allowing a brief tap to still fire the underlying button.
		supersededByDelayed := false
		for _, other := range sets {
			if other.Second != "" && other.HoldMS > 0 && (other.Hold == s.Hold || other.Second == s.Hold) {
				supersededByDelayed = true
				break
			}
		}
		if supersededByDelayed {
			continue
		}
		if consumed == nil {
			consumed = make(map[string]bool)
		}
		consumed[s.Hold] = true
	}
	return consumed
}

func partChanged(pt part, cur, base profile, consumed map[string]bool) bool {
	for _, key := range pt.pages {
		if idx, ok := sourceIndex[key]; ok {
			if consumed[key] || dormantDirection(cur, key) {
				continue
			}
			if normalizeBinding(cur.binding(idx)) != normalizeBinding(base.binding(idx)) {
				return true
			}
		} else {
			for axis, a := range axisSources {
				if key == a.id {
					if normalizeAxis(axis, cur.axis(axis)) != normalizeAxis(axis, base.axis(axis)) {
						return true
					}
					break
				}
			}
		}
	}
	return false
}

func shortKeyName(id string) string {
	switch id {
	case "back":
		return "View"
	case "start":
		return "Menu"
	case "guide":
		return "Steam"
	case "quick":
		return "Quick"
	case "lb":
		return "L1"
	case "rb":
		return "R1"
	case "lt":
		return "L2"
	case "rt":
		return "R2"
	case "ls":
		return "LS"
	case "rs":
		return "RS"
	case "lpad-click":
		return "L-pad"
	case "rpad-click":
		return "R-pad"
	case "lg-touch":
		return "LG"
	case "rg-touch":
		return "RG"
	case "up":
		return "Up"
	case "down":
		return "Down"
	case "left":
		return "Left"
	case "right":
		return "Right"
	default:
		return strings.ToUpper(id)
	}
}

func controlHoverName(pt part) string {
	switch pt.id {
	case "guide":
		return "Steam"
	case "quick":
		return "Quick access"
	default:
		return pt.name
	}
}

func sourceRolePrefix(sourceID, partID string) string {
	if sourceID == partID {
		return ""
	}
	switch {
	case strings.HasSuffix(sourceID, "-soft"):
		return "Soft pull: "
	case strings.HasSuffix(sourceID, "-touch"):
		return "Touch: "
	}
	return ""
}

func switchNote(s actionSet, sourceID, partnerID, partID string) string {
	verb := "Hold"
	if s.Latch {
		verb = "Toggle"
	}
	var note string
	if partnerID != "" {
		partner := shortKeyName(partForSource(partnerID))
		if idx, ok := sourceIndex[partnerID]; ok && partner == "" {
			partner = sources[idx].label
		}
		if s.Latch {
			note = fmt.Sprintf("Toggle + %s for %s", partner, s.Name)
		} else {
			note = fmt.Sprintf("Hold + %s for %s", partner, s.Name)
		}
	} else if s.Latch {
		note = verb + " " + s.Name
	} else {
		note = verb + " for " + s.Name
	}
	return sourceRolePrefix(sourceID, partID) + note
}

func formatBindingLabel(b binding) string {
	name := actions[actionIndex[b.Output]].label
	if b.Also != "" {
		name += " + " + actions[actionIndex[b.Also]].label
	}
	if b.Mode == modeDouble {
		name += " ×2"
	}
	name = strings.Replace(name, "Keyboard ", "Key ", 1)
	if isRapid(b.Mode) {
		name = fmt.Sprintf("%s · %d/s", name, b.Rate)
	}
	switch b.Mode {
	case modeToggle, modeRapidToggle:
		name += " · Toggle"
	case modeTap:
		name += " · Tap"
	case modeLong:
		name += " · Long press"
	case modeStart:
		name += " · On press"
	case modeRelease:
		name += " · On release"
	case modeEdges:
		name += " · Both edges"
	}
	return name
}

func analogDiffSummary(axis int, cur, base axisOptions) []string {
	c, b := normalizeAxis(axis, cur), normalizeAxis(axis, base)
	if c == b {
		return nil
	}
	var notes []string
	if axis == leftTrigger || axis == rightTrigger {
		if c.Soft != b.Soft || c.Threshold != b.Threshold {
			notes = append(notes, fmt.Sprintf("Soft %d%% / Full %d%%", c.Soft, c.Threshold))
		}
	}
	if c.Target != targetOff {
		if c.Curve != b.Curve {
			switch c.Curve {
			case curvePrecision:
				notes = append(notes, "Precision")
			case curveAggressive:
				notes = append(notes, "Aggressive")
			case curveLinear:
				notes = append(notes, "Linear")
			}
		}
		if c.InvertX != b.InvertX || c.InvertY != b.InvertY {
			switch {
			case c.InvertX && c.InvertY:
				notes = append(notes, "Invert X/Y")
			case c.InvertX && !b.InvertX:
				notes = append(notes, "Invert X")
			case c.InvertY && !b.InvertY:
				notes = append(notes, "Invert Y")
			case !c.InvertX && b.InvertX && !c.InvertY && b.InvertY:
				notes = append(notes, "Normal X/Y")
			case !c.InvertX && b.InvertX:
				notes = append(notes, "Normal X")
			case !c.InvertY && b.InvertY:
				notes = append(notes, "Normal Y")
			}
		}
		if c.Deadzone != b.Deadzone {
			notes = append(notes, fmt.Sprintf("Deadzone %d%%", c.Deadzone))
		}
		if c.Sensitivity != b.Sensitivity {
			notes = append(notes, fmt.Sprintf("Sens %d%%", c.Sensitivity))
		}
	}
	return notes
}

func hoverMapping(pt part, cur, base profile, baseLabel string, switches []string, directSwitch bool, changed bool, consumed map[string]bool) string {
	var mapping string
	if pt.id == "lt" || pt.id == "rt" {
		axis := leftTrigger
		if pt.id == "rt" {
			axis = rightTrigger
		}
		soft, full := cur.binding(sourceIndex[pt.id+"-soft"]), cur.binding(sourceIndex[pt.id])
		if consumed[pt.id+"-soft"] {
			soft = binding{}
		}
		if consumed[pt.id] {
			full = binding{}
		}
		var segs []string
		if soft.Output != "" || full.Output != "" {
			segs = append(segs, "Soft "+shortPull(soft), "Full "+shortPull(full))
			if cur.axis(axis).Target != base.axis(axis).Target {
				segs = append([]string{axisLabel(cur.axis(axis).Target)}, segs...)
			}
		} else {
			segs = append(segs, baseLabel)
		}
		segs = append(segs, analogDiffSummary(axis, cur.axis(axis), base.axis(axis))...)
		mapping = strings.Join(segs, " · ")
	} else {
		var segs []string
		if baseLabel != "" {
			segs = append(segs, strings.ReplaceAll(baseLabel, "\n", " · "))
		}
		if len(pt.pages) > 1 {
			if idx, ok := sourceIndex[pt.id]; ok && !consumed[pt.id] {
				cb, bb := normalizeBinding(cur.binding(idx)), normalizeBinding(base.binding(idx))
				if cb != bb && cb.Output == "" {
					segs = append(segs, "Click off")
				}
			}
			for _, key := range pt.pages {
				for axis, a := range axisSources {
					if key == a.id {
						segs = append(segs, analogDiffSummary(axis, cur.axis(axis), base.axis(axis))...)
						break
					}
				}
			}
		}
		mapping = strings.Join(segs, " · ")
	}
	if len(switches) > 0 {
		sw := strings.Join(switches, " · ")
		if mapping == "" || mapping == "Unassigned" || (directSwitch && !changed) {
			mapping = sw
		} else {
			mapping += " · " + sw
		}
	}
	if mapping == "" {
		mapping = "Unassigned"
	}
	return mapping
}

func buildOverviewState(p, cur, base profile, set int) overviewState {
	consumed := consumedSwitchSources(p.Sets)
	rawLabels := mappingLabelsFor(cur, consumed)
	labels := make(map[string]string, len(rawLabels))
	for k, v := range rawLabels {
		labels[k] = v
	}
	marks := make(map[string]controlMark, len(parts))
	for _, pt := range parts {
		if partChanged(pt, cur, base, consumed) {
			marks[pt.id] |= markChanged
		}
	}
	switches := make(map[string][]string)
	directSwitch := make(map[string]bool)
	labeledSwitch := make(map[string]bool)
	for _, s := range p.Sets {
		holdPart := partForSource(s.Hold)
		secondPart := partForSource(s.Second)
		if holdPart != "" {
			marks[holdPart] |= markSwitch
			switches[holdPart] = append(switches[holdPart], switchNote(s, s.Hold, s.Second, holdPart))
			if s.Hold == holdPart && s.HoldMS == 0 {
				directSwitch[holdPart] = true
			}
			if s.Hold == holdPart {
				label := "Hold for " + s.Name
				if s.Latch {
					label = "Toggle " + s.Name
				}
				if s.Second != "" {
					label = "+ " + sources[sourceIndex[s.Second]].label + " · " + s.Name
				}
				labels[s.Hold] = label
				labeledSwitch[s.Hold] = true
			}
		}
		if secondPart != "" {
			marks[secondPart] |= markSwitch
			switches[secondPart] = append(switches[secondPart], switchNote(s, s.Second, s.Hold, secondPart))
			if s.Second == secondPart && s.HoldMS == 0 {
				directSwitch[secondPart] = true
			}
			if s.Second == secondPart && !labeledSwitch[secondPart] {
				labels[secondPart] = "+ " + sources[sourceIndex[s.Hold]].label + " · " + s.Name
				labeledSwitch[secondPart] = true
			}
		}
	}
	hover := make(map[string]string, len(parts))
	for _, pt := range parts {
		m := hoverMapping(pt, cur, base, rawLabels[pt.id], switches[pt.id], directSwitch[pt.id], marks[pt.id]&markChanged != 0, consumed)
		hover[pt.id] = controlHoverName(pt) + "   →   " + m
	}
	return overviewState{
		labels: labels,
		hover:  hover,
		marks:  marks,
		idle: [2]string{
			formatIdleSummary(frontRows, marks, false, set),
			formatIdleSummary(backRows, marks, true, set),
		},
	}
}

func pluralWord(singular, plural string, n int) string {
	if n == 1 {
		return singular
	}
	return plural
}

func formatNameList(names []string, limit int) string {
	if len(names) <= limit {
		return strings.Join(names, ", ")
	}
	return fmt.Sprintf("%s, +%d", strings.Join(names[:limit], ", "), len(names)-limit)
}

func formatIdleSummary(rows [2][]callout, marks map[string]controlMark, rear bool, set int) string {
	var changed, switches []string
	for _, side := range rows {
		for _, c := range side {
			m := marks[c.id]
			if m&markChanged != 0 {
				changed = append(changed, shortKeyName(c.id))
			}
			if m&markSwitch != 0 {
				switches = append(switches, shortKeyName(c.id))
			}
		}
	}
	if len(changed)+len(switches) == 0 {
		if set > 0 {
			return "Same as Base · Click a control to change it for this set"
		}
		if rear {
			return "Use New set to switch controls with a hold or a tap"
		}
		return "Click any control to change what it does"
	}
	var summary []string
	if len(changed) > 0 {
		what := "remapped"
		if set > 0 {
			what = pluralWord("change", "changes", len(changed)) + " vs Base"
		}
		summary = append(summary, fmt.Sprintf("● %d %s (%s)", len(changed), what, formatNameList(changed, 3)))
	} else if set > 0 {
		summary = append(summary, "Same as Base")
	}
	if len(switches) > 0 {
		// A pair activates one set. List the marked buttons without
		// claiming each one is an independent shortcut.
		summary = append(summary, "◆ Switch buttons  "+formatNameList(switches, 4))
	}
	return strings.Join(summary, "    ")
}

func (p profile) mappingLabels() map[string]string {
	return mappingLabelsFor(p, consumedSwitchSources(p.Sets))
}

func mappingLabelsFor(p profile, consumed map[string]bool) map[string]string {
	result := make(map[string]string, len(parts))
	for _, part := range parts {
		var labels []string
		for _, key := range part.pages {
			if idx, ok := sourceIndex[key]; ok {
				if consumed[key] || dormantDirection(p, key) {
					continue
				}
				b := p.binding(idx)
				if len(part.pages) > 1 && (b.Output == "" || b == (profile{}).binding(idx)) {
					continue
				}
				labels = append(labels, formatBindingLabel(b))
			} else {
				for axis, a := range axisSources {
					if key == a.id {
						if target := p.axis(axis).Target; target != targetOff {
							labels = append(labels, axisLabel(target))
						}
						break
					}
				}
			}
		}
		result[part.id] = strings.Join(labels, " + ")
		if len(labels) == 0 {
			result[part.id] = "Unassigned"
		}
		if part.id == "lt" || part.id == "rt" {
			soft, full := p.binding(sourceIndex[part.id+"-soft"]), p.binding(sourceIndex[part.id])
			if consumed[part.id+"-soft"] {
				soft = binding{}
			}
			if consumed[part.id] {
				full = binding{}
			}
			if soft.Output != "" || full.Output != "" {
				result[part.id] = "Soft   " + shortPull(soft) + "\nFull    " + shortPull(full)
			}
		}
	}
	return result
}

func shortPull(b binding) string {
	if b.Output == "" {
		return "Off"
	}
	// Keep secondary actions and press behavior in sync with the button map.
	return strings.NewReplacer("Xbox ", "", " (full press)", "", "Key ", "").Replace(formatBindingLabel(b))
}

// Callout rows follow the physical order on each side of the controller.
// Endpoints sit just outside the printed symbols to keep them readable.
type callout struct {
	id, name string
	x, y     int32
}

var frontRows = [2][]callout{
	{{"guide", "Steam", 399, 91}, {"back", "View", 304, 65}, {"lb", "Left bumper", 215, 51}, {"up", "D-pad up", 220, 85}, {"left", "D-pad left", 190, 113}, {"down", "D-pad down", 221, 144}, {"right", "D-pad right", 261, 127}, {"ls", "Left stick", 288, 156}, {"lpad-click", "Left trackpad", 252, 279}},

	{{"start", "Menu", 497, 65}, {"rb", "Right bumper", 570, 44}, {"y", "Y", 581, 78}, {"b", "B", 614, 111}, {"a", "A", 580, 151}, {"x", "X", 527, 126}, {"rs", "Right stick", 512, 156}, {"rpad-click", "Right trackpad", 546, 276}, {"quick", "Quick access", 400, 263}},
}
var backRows = [2][]callout{
	{{"rb", "Right bumper", 213, 37}, {"rt", "Right trigger", 201, 70}, {"r4", "R4", 225, 243}, {"rg-touch", "Right grip", 160, 285}, {"r5", "R5", 210, 323}},

	{{"lb", "Left bumper", 587, 37}, {"lt", "Left trigger", 599, 70}, {"l4", "L4", 575, 243}, {"lg-touch", "Left grip", 640, 285}, {"l5", "L5", 590, 323}},
}

func (m *controllerMap) rows() [2][]callout {
	if m.rear {
		return backRows
	}
	return frontRows
}
func calloutRect(client mapRect, side, index, count int) editorRect {
	x := client.width() / 40
	w := client.width() * 16 / 100
	if side == 1 {
		x = client.width() - w - x
	}
	margin := client.height() / 44
	step := (client.height() - 2*margin) / int32(count)
	y := margin + int32(index)*step + step/2
	half := min(step/2-1, client.height()/20)
	if count == len(backRows[0]) && index == 1 {
		half = min(step/2-1, client.height()/15)
	}
	return editorRect{x, y - half, x + w, y + half}
}

// Both keeps the same row order before and after opening the inspector.
// Position is horizontal percent and signed distance from the top/bottom.
// The endpoint sits on the edge of the pictured control nearest its key.
type keyPosition struct{ x, y, anchorX, anchorY int32 }

var frontKeys = map[string]keyPosition{
	"lb": {15, 65, 220, 39}, "back": {33, 65, 304, 64}, "guide": {50, 65, 400, 90}, "start": {67, 65, 496, 64}, "rb": {85, 65, 580, 39},
	"left": {10, 108, 190, 105}, "up": {20, 108, 228, 71}, "down": {30, 108, 245, 124}, "right": {40, 108, 274, 100},
	"x": {60, 108, 530, 92}, "y": {70, 108, 565, 65}, "a": {80, 108, 583, 132}, "b": {90, 108, 614, 103},
	"ls": {13, -73, 291, 161}, "lpad-click": {32, -73, 287, 309}, "quick": {50, -73, 400, 263}, "rpad-click": {68, -73, 513, 309}, "rs": {87, -73, 509, 161},
}
var rearKeys = map[string]keyPosition{
	"rb": {16, 91, 211, 28}, "rt": {30, 91, 269, 59}, "lt": {70, 91, 531, 59}, "lb": {84, 91, 589, 28},
	"rg-touch": {10, -73, 151, 347}, "r5": {23, -73, 229, 356}, "r4": {36, -73, 259, 273},
	"l4": {64, -73, 541, 274}, "l5": {77, -73, 571, 356}, "lg-touch": {90, -73, 649, 347},
}

func (m *controllerMap) pairedKey(id string) keyPosition {
	if m.rear {
		return rearKeys[id]
	}
	return frontKeys[id]
}

func (m *controllerMap) keyHalfWidth(id string) int32 {
	if m.paired {
		switch id {
		case "guide", "quick", "lg-touch", "rg-touch", "lpad-click", "rpad-click":
			return m.style.px(27)
		}
	}
	if id == "back" || id == "start" {
		return m.style.px(24)
	}
	return m.style.px(15)
}

// The hit area and the rendered key share the same bounds.
func (m *controllerMap) keyRect(client mapRect, side, i, count int) editorRect {
	if !m.paired {
		return calloutRect(client, side, i, count)
	}
	s := m.style
	id := m.rows()[side][i].id
	r := s.px(15)
	hw := m.keyHalfWidth(id)
	key := m.pairedKey(id)
	x, y := client.width()*key.x/100, s.px(key.y)
	if key.y < 0 {
		y = client.height() - s.px(-key.y)
	}
	return editorRect{x - hw, y - r, x + hw, y + r}
}

func (m *controllerMap) calloutAt(x, y int32) string {
	if m.style == nil || m.selected != "" && !m.paired {
		return ""
	}
	client, _ := m.clientPhoto()
	for side, items := range m.rows() {
		for i, c := range items {
			r := m.keyRect(client, side, i, len(items))
			if m.paired {
				r = r.inset(-m.style.px(4))
			}
			if x >= r.left && x <= r.right && y >= r.top && y <= r.bottom {
				return c.id
			}
		}
	}
	return ""
}

type linePoint struct{ x, y int32 }

var calloutSymbols = map[string]string{
	"up": "\ue74a", "down": "\ue74b", "left": "\ue72b", "right": "\ue72a",
	"guide": "\ue7fc", "quick": "\ue712",
}

func drawDiamond(g uintptr, x, y, r int32, c editorColor) {
	if g == 0 {
		return
	}
	pts := [4]linePoint{{x, y - r}, {x + r, y}, {x, y + r}, {x - r, y}}
	var brush uintptr
	plusBrush.Call(c.argb(), uintptr(unsafe.Pointer(&brush)))
	plusPolygon.Call(g, brush, uintptr(unsafe.Pointer(&pts[0])), 4, 0)
	plusDeleteBrush.Call(brush)
}

func (m *controllerMap) drawControlMarkers(dc uintptr, cap editorRect, corner int32, mark controlMark, live bool) {
	if mark == 0 {
		return
	}
	s := m.style
	p := s.palette
	inset := (corner*293 + 500) / 1000
	dotR := max(int32(2), s.px(3))
	haloR := max(s.px(4), dotR+1)
	diaR := max(int32(3), s.px(4))
	haloD := max(s.px(5), diaR+1)

	dotColor := p.accent
	switchColor := p.text
	if s.dark {
		switchColor = editorRGB(119, 181, 255)
	}
	if live {
		dotColor, switchColor = p.live, p.live
	}

	if g := s.graphics(dc); g != 0 {
		if mark&markChanged != 0 {
			dx, dy := cap.right-inset, cap.top+inset
			drawDisc(g, dx, dy, haloR, p.base)
			drawDisc(g, dx, dy, dotR, dotColor)
		}
		if mark&markSwitch != 0 {
			sx, sy := cap.left+inset, cap.top+inset
			drawDiamond(g, sx, sy, haloD, p.base)
			drawDiamond(g, sx, sy, diaR, switchColor)
		}
		plusDeleteGraphics.Call(g)
		return
	}
	if mark&markChanged != 0 {
		dx, dy := cap.right-inset, cap.top+inset
		s.fill(dc, p.base, editorRect{dx - haloR, dy - haloR, dx + haloR, dy + haloR})
		s.fill(dc, dotColor, editorRect{dx - dotR, dy - dotR, dx + dotR, dy + dotR})
	}
	if mark&markSwitch != 0 {
		sx, sy := cap.left+inset, cap.top+inset
		fillPoly := func(r int32, c editorColor) {
			pts := [4]linePoint{{sx, sy - r}, {sx + r, sy}, {sx, sy + r}, {sx - r, sy}}
			oldBrush, _, _ := editorSelectObject.Call(dc, s.brush(c))
			oldPen, _, _ := editorSelectObject.Call(dc, s.pen(c))
			editorPolygon.Call(dc, uintptr(unsafe.Pointer(&pts[0])), 4)
			editorSelectObject.Call(dc, oldPen)
			editorSelectObject.Call(dc, oldBrush)
		}
		fillPoly(haloD, p.base)
		fillPoly(diaR, switchColor)
	}
}

// The labels stay available for navigation. Only the current selection,
// pointer target and physical inputs need leaders and endpoint markers.
func (m *controllerMap) connectorState(id string) (visible, live bool) {
	for _, t := range m.targets() {
		if t.id == id {
			live = m.active&t.live != 0
			return live || m.hovered == id || m.isSelected(t), live
		}
	}
	return false, false
}

func (m *controllerMap) isSelected(t mapTarget) bool {
	return m.selected == t.id || m.shortcut&t.live != 0
}

func (m *controllerMap) drawConnector(dc uintptr, c callout, photo mapRect, from, mid int32, paired bool, line editorColor) {
	s := m.style
	tx := photo.left + photo.width()*c.x/artWidth
	ty := photo.top + photo.height()*c.y/artHeight
	elbow := from + (tx-from)/3
	points := []linePoint{{from, mid}, {elbow, mid}, {tx, ty}}
	if paired {
		bend := photo.top + s.px(4)
		if mid < ty {
			mid += s.px(15)
		} else {
			mid -= s.px(15)
			bend = photo.bottom - s.px(6)
		}
		points = []linePoint{{from, mid}, {from, bend}, {tx, ty}}
		if c.id == "x" {
			points[1].x = tx
		}
		if c.id == "ls" || c.id == "rs" {
			points[1].y = photo.top + photo.height()*200/artHeight
		}
	} else {
		switch c.id {
		case "ls", "rs":
			// Lead around the pad so neither the line nor the endpoint
			// obscures a fingertip when both surfaces are being used.
			outside := int32(211)
			if c.id == "rs" {
				outside = artWidth - outside
			}
			x := photo.left + photo.width()*outside/artWidth
			y := photo.top + photo.height()*210/artHeight
			points = []linePoint{{from, mid}, {from + (x-from)/3, mid}, {x, y}, {x + (tx-x)/2, ty}, {tx, ty}}
		case "guide", "start":
			y := mid
			points = []linePoint{{from, mid}, {from + (tx-from)/8, mid}, {from + (tx-from)/5, y}, {tx, y}, {tx, ty}}
		case "back":
			y := photo.top + photo.height()/16
			points = []linePoint{{from, mid}, {from + s.px(12), mid}, {from + s.px(64), y}, {tx, y}, {tx, ty}}
		case "quick":
			bottom := photo.top + photo.height()*81/100
			points = []linePoint{{from, mid}, {from - s.px(14), mid}, {elbow, bottom}, {tx, bottom}, {tx, ty}}
		}
	}
	g := s.graphics(dc)
	if g != 0 {
		weight := float32(s.scale) / 158
		drawWire(g, points, line, weight)
		drawDisc(g, tx, ty, s.px(3), s.palette.base)
		drawDisc(g, tx, ty, s.px(2), line)
		plusDeleteGraphics.Call(g)
	} else {
		old, _, _ := editorSelectObject.Call(dc, s.pen(line))
		editorPolyline.Call(dc, uintptr(unsafe.Pointer(&points[0])), uintptr(len(points)))
		editorSelectObject.Call(dc, old)
	}
}

func (m *controllerMap) drawCallouts(dc uintptr, client, photo mapRect) {
	if m.style == nil || m.labels == nil {
		return
	}
	s := m.style
	p := s.palette
	detail := !m.paired && m.selected != ""
	showMarks := !m.testing && m.selected != "activation"
	if m.paired {
		m.drawSideHeading(dc, client)
	}
	for side, items := range m.rows() {
		for i, c := range items {
			state, live := m.connectorState(c.id)
			if detail && !state {
				continue
			}
			r := m.keyRect(client, side, i, len(items))
			mid := (r.top + r.bottom) / 2
			radius := s.px(15)
			hw := m.keyHalfWidth(c.id)
			if detail {
				// Preserve a compact anchor in the gutter when the mapping
				// editor takes the place of the overview's text columns.
				radius = min(radius, client.width()/32)
				margin := client.width() / 22
				hw = min(hw, max(radius, margin-s.px(4)))
				x := margin
				if side == 1 {
					x = client.width() - margin
				}
				r.left, r.right = x-hw, x+hw
			}
			fg, sub := p.text, p.secondary
			from := r.right
			align := uintptr(0)
			if side == 1 {
				from = r.left
				align = 2
			}
			if state {
				fg, sub = p.accent, p.text
				if live {
					fg, sub = p.live, p.live
				}
				paired := m.paired
				if paired {
					from = (r.left + r.right) / 2
					key := m.pairedKey(c.id)
					c.x, c.y = key.anchorX, key.anchorY
				}
				m.drawConnector(dc, c, photo, from, mid, paired, fg)
			}
			var cap editorRect
			if m.paired || detail {
				cap = editorRect{r.left, mid - radius, r.right, mid + radius}
			} else if side == 1 {
				cap = editorRect{r.right - 2*hw, mid - radius, r.right, mid + radius}
			} else {
				cap = editorRect{r.left, mid - radius, r.left + 2*hw, mid + radius}
			}
			cx := (cap.left + cap.right) / 2
			color := fg
			label, face := strings.ToUpper(c.id), s.caption
			if symbol, ok := calloutSymbols[c.id]; ok {
				label, face = symbol, s.icons
			}
			if len(c.id) == 1 {
				face = s.medium
				if !state && s.dark {
					color = keycapColor(label, p)
				}
			}
			switch c.id {
			case "back":
				label = "View"
			case "start":
				label = "Menu"
			case "lt":
				label = "L2"
			case "rt":
				label = "R2"
			case "lb":
				label = "L1"
			case "rb":
				label = "R1"
			case "lg-touch":
				label = "LG"
			case "rg-touch":
				label = "RG"
			}
			if m.paired {
				switch c.id {
				case "guide", "quick":
					label, face = shortKeyName(c.id), s.caption
				case "lg-touch", "rg-touch":
					label = label[:1] + " grip"
				case "lpad-click", "rpad-click":
					label = strings.ToUpper(c.id[:1]) + " pad"
				}
			}
			corner := s.px(9)
			if len(c.id) == 1 || c.id == "ls" || c.id == "rs" || c.id == "guide" {
				corner = radius
			}
			mark := controlMark(0)
			if showMarks {
				mark = m.controlMarks[c.id]
			}
			border := p.line
			if state {
				border = fg
			} else if mark != 0 {
				if s.dark {
					if mark&markChanged != 0 {
						border = editorRGB(142, 82, 80)
					} else {
						border = editorRGB(82, 114, 152)
					}
				} else {
					border = p.text
				}
			}
			s.rounded(dc, cap, p.field, border, corner)
			if !m.paired && (c.id == "lpad-click" || c.id == "rpad-click") {
				// Mirror the tilted outline and a fingertip on each trackpad.
				if g := s.graphics(dc); g != 0 {
					d := s.px(7)
					tilt := s.px(1)
					if c.id == "rpad-click" {
						tilt = -tilt
					}
					a, b := d-tilt, d+tilt
					drawWire(g, []linePoint{{cx - a, mid - b}, {cx + b, mid - a}, {cx + a, mid + b}, {cx - b, mid + a}, {cx - a, mid - b}}, color, float32(s.scale)/139)
					drawDisc(g, cx-tilt, mid+tilt, s.px(2), color)
					plusDeleteGraphics.Call(g)
				}
			} else {
				textAt(dc, face, cap, color, label, 1)
			}
			if mark != 0 {
				m.drawControlMarkers(dc, cap, corner, mark, live)
			}
			if detail || m.paired {
				continue
			}
			if side == 0 {
				r.left = cap.right + s.px(9)
				r.right -= s.px(5)
			} else {
				r.right = cap.left - s.px(9)
				r.left += s.px(5)
			}
			h := s.px(18)
			if first, second, ok := strings.Cut(m.labels[c.id], "\n"); ok {
				textAt(dc, s.medium, editorRect{r.left, mid - h - h/2, r.right, mid - h/2}, fg, c.name, align)
				textAt(dc, s.small, editorRect{r.left, mid - h/2, r.right, mid + h/2}, sub, first, align)
				textAt(dc, s.small, editorRect{r.left, mid + h/2, r.right, mid + h + h/2}, sub, second, align)
			} else if len(c.id) == 1 {
				textAt(dc, s.medium, r, fg, m.labels[c.id], align)
			} else {
				textAt(dc, s.medium, editorRect{r.left, mid - h, r.right, mid}, fg, c.name, align)
				textAt(dc, s.small, editorRect{r.left, mid, r.right, mid + h}, sub, m.labels[c.id], align)
			}
		}
	}
}

// Keep the images large in Both. Read the name and mapping under the
// controller being used. The zoomed views keep all mapping names visible.
func (m *controllerMap) drawSideHeading(dc uintptr, client mapRect) {
	s := m.style
	p := s.palette
	width, height := client.width(), client.height()
	title := "Front"
	side := 0
	if m.rear {
		title = "Back"
		side = 1
		s.fill(dc, p.line, editorRect{0, s.px(21), 1, height - s.px(21)})
	}
	textAt(dc, s.heading, editorRect{0, s.px(12), width, s.px(43)}, p.text, title, 1)

	id := m.hovered
	if id == "" {
		for _, t := range m.targets() {
			if m.active&t.live != 0 {
				id = t.id
				break
			}
		}
	}
	lineRect := editorRect{s.px(15), height - s.px(47), width - s.px(15), height - s.px(10)}
	if id == "" {
		if m.selected == "" && !m.testing && m.idleSummary[side] != "" {
			textAt(dc, s.small, lineRect, p.secondary, m.idleSummary[side], 1)
		} else if !m.testing && m.selected != "activation" {
			// In the paired view the two captions share one legend.
			// Draw each symbol only when it appears on the map.
			mark, legend := markChanged, "●  Remapped"
			if m.rear {
				mark, legend = markSwitch, "◆  Set shortcut"
			}
			for _, value := range m.controlMarks {
				if value&mark != 0 {
					textAt(dc, s.small, lineRect, p.secondary, legend, 1)
					break
				}
			}
		}
		return
	}
	n := indexOfPart(id)
	if n < 0 {
		return
	}
	name := controlHoverName(parts[n])
	if !m.testing && m.selected != "activation" {
		if text := m.hoverLabels[id]; text != "" {
			name = text
		} else if m.selected == "" && m.labels[id] != "" {
			name += "   →   " + strings.ReplaceAll(m.labels[id], "\n", "    ")
		}
	}
	fg := p.secondary
	if _, live := m.connectorState(id); live {
		fg = p.live
	} else if m.hovered == id {
		fg = p.text
	}
	textAt(dc, s.medium, lineRect, fg, name, 1)
}
