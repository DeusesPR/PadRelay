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
		e.visible(false, titleLabel, summaryLabel, quickLabel, quickA, quickB, quickX, quickY, outputList, outputLabel, behaviorLabel, behaviorList, rateLabel, rateEdit, helpLabel, axisLabelID, axisTargetList, curveLabel, curveList, deadzoneEdit, deadzoneLabel, sensitivityEdit, sensitivityLabel, invertXCheck, invertYCheck, thresholdEdit, thresholdLabel, activationList, activationLabel)
	}
	e.visible(detail, doneButton, resetButton, helpLabel, titleLabel)
	e.layoutViews()
	editorInvalidateRect.Call(e.hwnd.Load(), 0, 1)
}

func (e *editor) overview() {
	e.setDetail(false)
	p := e.profiles.at(e.profile)
	e.followSide()
	if e.canvas != nil {
		labels := e.current().mappingLabels()
		for _, s := range p.Sets {
			label := "Hold for " + s.Name
			if s.Latch {
				label = "Toggle " + s.Name
			}
			if s.Second != "" {
				label = "+ " + sources[sourceIndex[s.Second]].label + " · " + s.Name
			}
			labels[s.Hold] = label
		}
		for _, m := range e.views() {
			if m != nil {
				m.labels = labels
				m.invalidate()
			}
		}
	}
	e.refresh(true)
}

func (p profile) mappingLabels() map[string]string {
	result := make(map[string]string, len(parts))
	for _, part := range parts {
		var labels []string
		for _, key := range part.pages {
			if idx, ok := sourceIndex[key]; ok {
				b := p.binding(idx)
				if len(part.pages) > 1 && (b.Output == "" || b == (profile{}).binding(idx)) {
					continue
				}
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
				if b.Mode == modeToggle || b.Mode == modeRapidToggle {
					name += " · Toggle"
				}
				labels = append(labels, name)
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
	name := strings.NewReplacer("Xbox ", "", " (full press)", "", "Keyboard ", "", "Mouse ", "").Replace(actions[actionIndex[b.Output]].label)
	switch b.Mode {
	case modeRapidHeld, modeRapidToggle:
		return fmt.Sprintf("%s · %d/s", name, b.Rate)
	case modeStart:
		return name + " · press"
	case modeRelease:
		return name + " · release"
	case modeEdges:
		return name + " · both edges"
	case modeTap:
		return name + " · tap"
	case modeLong:
		return name + " · long press"
	case modeToggle:
		return name + " · toggle"
	}
	return name + " · hold"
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

// With the inspector open each half becomes portrait. Move the same
// shortcuts above and below the photo to give the controller more width.
func (m *controllerMap) portrait(client mapRect) bool {
	return m.paired && client.width() < client.height()
}

// Position is horizontal percent and signed distance from the top/bottom.
// The endpoint sits on the edge of the pictured control nearest its key.
type keyPosition struct{ x, y, anchorX, anchorY int32 }

var frontKeys = map[string]keyPosition{
	"lb": {15, 67, 220, 39}, "back": {35, 67, 304, 64}, "guide": {50, 67, 400, 90}, "start": {65, 67, 496, 64}, "rb": {85, 67, 580, 39},
	"left": {10, 114, 190, 105}, "up": {20, 114, 228, 71}, "down": {30, 114, 245, 124}, "right": {40, 114, 274, 100},
	"x": {60, 114, 530, 92}, "y": {70, 114, 565, 65}, "a": {80, 114, 583, 132}, "b": {90, 114, 614, 103},
	"ls": {13, -89, 291, 161}, "lpad-click": {32, -89, 287, 309}, "quick": {50, -89, 400, 263}, "rpad-click": {68, -89, 513, 309}, "rs": {87, -89, 509, 161},
}
var rearKeys = map[string]keyPosition{
	"rb": {16, 91, 211, 28}, "rt": {30, 91, 269, 59}, "lt": {70, 91, 531, 59}, "lb": {84, 91, 589, 28},
	"rg-touch": {10, -89, 151, 347}, "r5": {23, -89, 229, 356}, "r4": {36, -89, 259, 273},
	"l4": {64, -89, 541, 274}, "l5": {77, -89, 571, 356}, "lg-touch": {90, -89, 649, 347},
}

func (m *controllerMap) portraitKey(id string) keyPosition {
	if m.rear {
		return rearKeys[id]
	}
	return frontKeys[id]
}

// The hit area and the rendered key share the same bounds.
func (m *controllerMap) keyRect(client mapRect, side, i, count int) editorRect {
	if !m.paired {
		return calloutRect(client, side, i, count)
	}
	s := m.style
	var x, y int32
	if m.portrait(client) {
		key := m.portraitKey(m.rows()[side][i].id)
		x, y = client.width()*key.x/100, s.px(key.y)
		if key.y < 0 {
			y = client.height() - s.px(-key.y)
		}
	} else {
		x = s.px(28)
		if side == 1 {
			x = client.width() - x
		}
		top := s.px(45)
		step := (client.height() - 2*top) / int32(count)
		y = top + int32(i)*step + step/2
	}
	r := s.px(15)
	return editorRect{x - r, y - r, x + r, y + r}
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
	"guide": "\ue7fc", "back": "\ue8c8", "start": "\ue700", "quick": "\ue712",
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

func (m *controllerMap) drawConnector(dc uintptr, c callout, photo mapRect, from, mid int32, portrait bool, line editorColor) {
	s := m.style
	tx := photo.left + photo.width()*c.x/artWidth
	ty := photo.top + photo.height()*c.y/artHeight
	elbow := from + (tx-from)/3
	points := []linePoint{{from, mid}, {elbow, mid}, {tx, ty}}
	if portrait {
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
			if detail {
				// Preserve a compact anchor in the gutter when the mapping
				// editor takes the place of the overview's text columns.
				radius = min(radius, client.width()/32)
				x := client.width() / 22
				if side == 1 {
					x = client.width() - x
				}
				r.left, r.right = x-radius, x+radius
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
				portrait := m.portrait(client)
				if portrait {
					from = (r.left + r.right) / 2
					key := m.portraitKey(c.id)
					c.x, c.y = key.anchorX, key.anchorY
				}
				m.drawConnector(dc, c, photo, from, mid, portrait, fg)
			}
			cx := r.left + radius
			if side == 1 {
				cx = r.right - radius
			}
			cap := editorRect{cx - radius, mid - radius, cx + radius, mid + radius}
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
			corner := s.px(9)
			if len(c.id) == 1 || c.id == "ls" || c.id == "rs" || c.id == "guide" {
				corner = radius
			}
			border := p.line
			if state {
				border = fg
			}
			s.rounded(dc, cap, p.field, border, corner)
			if c.id == "lpad-click" || c.id == "rpad-click" {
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
	if m.rear {
		title = "Back"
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
	if id == "" {
		return
	}
	n := indexOfPart(id)
	if n < 0 {
		return
	}
	name := parts[n].name
	if m.selected == "" && m.labels[id] != "" {
		name += "   →   " + strings.ReplaceAll(m.labels[id], "\n", "    ")
	}
	fg := p.secondary
	if _, live := m.connectorState(id); live {
		fg = p.live
	}
	textAt(dc, s.medium, editorRect{s.px(15), height - s.px(47), width - s.px(15), height - s.px(10)}, fg, name, 1)
}
