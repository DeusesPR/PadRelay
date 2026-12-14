package standalone

import "unsafe"

func (s *editorStyle) paintBackground(dc uintptr) {
	p := s.palette
	var client editorRect
	editorGetClientRect.Call(s.hwnd, uintptr(unsafe.Pointer(&client)))
	s.fill(dc, p.base, client)
	s.fill(dc, p.frame, editorRect{right: client.right, bottom: s.headerBottom})
	s.fill(dc, p.sidebar, editorRect{s.sidebarLeft, s.headerBottom, client.right, s.footerTop})
	s.fill(dc, p.frame, editorRect{top: s.footerTop, right: client.right, bottom: client.bottom})
	divider := s.headerBottom - 1
	if s.modal {
		divider = s.headerBottom
	}
	for _, y := range []int32{divider, s.footerTop} {
		s.fill(dc, p.line, editorRect{0, y, client.right, y + 1})
	}
	if !s.modal {
		s.fill(dc, p.line, editorRect{s.sidebarLeft, s.headerBottom, s.sidebarLeft + 1, s.footerTop})
		top := s.vertical(36)
		s.fill(dc, p.line, editorRect{0, top, client.right, top + 1})
		for _, u := range []int32{119, 604} {
			x := s.horizontal(u)
			s.fill(dc, p.line, editorRect{x, s.px(21), x + 1, top - s.px(21)})
		}
	}
	s.paintFields(dc)
	if s.logo.dc != 0 {
		mapBitBlt.Call(dc, uintptr(s.px(29)), uintptr(s.px(17)), uintptr(s.logo.width), uintptr(s.logo.height), s.logo.dc, 0, 0, mapSRCCopy)
	}
}

func (s *editorStyle) controlBackground(hwnd uintptr) editorColor {
	r := s.fieldRect(hwnd)
	if r.top+s.px(6) < s.headerBottom || r.top >= s.footerTop {
		return s.palette.frame
	}
	if r.left >= s.sidebarLeft {
		return s.palette.sidebar
	}
	return s.palette.base
}
func (s *editorStyle) keyboardFocus() bool {
	state, _, _ := editorSendMessage.Call(s.hwnd, 0x129, 0, 0)
	return state&1 == 0
}

var buttonIcons = map[int]string{
	guideButton:  "\ue897",
	guideTryTest: "\ue9d9",
	layoutExport: "\ue898",
	testButton:   "\ue9d9", updatesButton: "\ue895", returnToEdit: "\ue70f", doneButton: "\ue72b", revertButton: "\ue7a7",
	editorHome: "\ue7fc", layoutsButton: "\ue8a9", addGameButton: "\ue710", removeGameButton: "\ue74d",
	newSet: "\ue710", activationButton: "\ue70f", gyroButton: "\ue7ad",
	switchControlsButton: "\ue8ab", buttonLess: "\ue72b", captureButton: "\ue765", openEditorTile: "\ue7fc",
	pickButton: "\ue7c9", resetButton: "\ue7a7",
	windowMinimize: "\ue921", windowExpand: "\ue922", windowClose: "\ue8bb", saveButton: "\ue73e", saveProfiles: "\ue73e", layoutFolder: "\ue8da", layoutBrowse: "\ue8e5", layoutCopy: "\ue74e",
}

func (s *editorStyle) paintButton(item *editorItem) {
	p := s.palette
	if item.controlID == signalLabel {
		s.paintSignal(item)
		return
	}
	id := int(item.controlID)
	dc := item.dc
	r := item.rect
	over := item.hwnd == s.hover
	pressed, disabled := item.state&1 != 0, item.state&4 != 0
	focus := item.state&0x10 != 0 && s.keyboardFocus()
	base := s.controlBackground(item.hwnd)
	bg, fg, border := base, p.secondary, base
	label := windowText(item.hwnd)
	glyph := buttonIcons[id]
	if id == doneButton && s.editingShortcut {
		glyph = "\ue72a"
	}
	if id == saveProfiles && s.playAvailable {
		glyph = ""
	}
	if id == saveAndPlay {
		glyph = "\ue768"
	}
	if id == windowExpand && s.expanded {
		glyph = "\ue923"
	}
	face := s.medium
	active := id == s.selectedTab || id == s.selectedGroup || id == s.view || id == s.selectedMode || id == s.selectedAction
	nav := id == editorHome || id == layoutsButton || id == testButton || id == guideButton || id == holdLabel || id == secondLabel
	testing := s.test != nil && s.test.testing
	selectedNav := id == editorHome && !testing || id == testButton && testing || (id == holdLabel || id == secondLabel) && active
	segment := id >= tabFirst && id <= groupNone || id >= normalPress && id <= rapidPress || id == bothButton || id == frontButton || id == rearButton || id >= layoutCurrent && id <= layoutSteam
	switch {
	case nav:
		if selectedNav {
			fg = p.text
		}
		if over {
			fg = p.accent
		}
	case segment:
		bg, border = p.field, p.field
		if active {
			bg, border, fg = p.tab, p.tab, p.accent
		}
	case id == saveProfiles && s.playAvailable:
		bg, border, fg = p.field, p.line, p.text
	case id == saveButton || id == saveProfiles || id == saveAndPlay || id == doneButton && s.editingShortcut || id == checkAppButton || id == guideTryTest:
		bg, fg, border = p.accent, p.onAccent, p.accent
	case s.listening && id == pickButton:
		bg, border, fg = p.tab, p.tab, p.accent
	case id >= quickA && id <= lastTile:
		label = actionTiles[id-quickA].caption
		bg, border, fg = p.field, p.line, p.text
		if id <= quickY {
			face = s.heading
			if s.dark {
				fg = keycapColor(label, p)
			}
		}
		if active {
			bg, border, fg = p.tab, p.accent, p.accent
		}
	case id == buttonMore || id == buttonLess || id == switchControlsButton || id == editSwitchedButtons || id == captureButton || id == triggerMix || id == testShortcutButton:
		bg, border, fg = p.field, p.line, p.text
		if id == buttonMore || id == triggerMix {
			face = s.small
		}
		if active {
			bg, border, fg = p.tab, p.accent, p.accent
		}
	case id == deleteSet || id == removeGameButton:
		fg = p.accent
	case id == updatesButton && availableVersion.Load() != nil:
		bg, border, fg = p.tab, p.accent, p.accent
	case id == openSteamButton || id == pickButton || id == layoutBrowse || id == layoutExport || id == layoutCopy || id == doneButton || id == returnToEdit || id == updatesButton || id == playButton || id == feedbackButton || id == feedbackTryOn || id == feedbackTryOff || id == feedbackTryGame || id == feedbackTryBattery:
		bg, border, fg = p.field, p.line, p.text
	case id == addGameButton || id == newSet:
		bg, border, fg = p.field, p.line, p.secondary
		face = s.small
	case id == setFeedback:
		bg, border, fg = p.field, p.line, p.text
		face = s.small
	case id == activationButton:
		fg = p.accent
	}
	if disabled {
		bg, fg, border = base, p.disabled, base
		if id == saveProfiles {
			bg, border, fg = p.field, p.field, p.secondary
		}
	} else if (over || pressed) && !nav {
		switch bg {
		case p.accent:
			bg = p.accentHover
			if pressed {
				bg = p.accentPress
			}
		case p.tab:
			bg = p.tabHover
			if pressed {
				bg = p.tabPress
			}
		default:
			bg = p.hover
			fg = p.text
			if pressed {
				bg = p.pressed
			}
		}
		if id == windowClose {
			bg = editorRGB(194, 48, 59)
		}
		border = bg
	}
	if !s.dark && bg == p.tab {
		fg = p.onAccent
	}
	if active && id >= quickA && id <= lastTile {
		border = p.accent
	}
	if focus && !nav {
		border = p.accent
	}
	s.fill(dc, base, r)
	if segment {
		// A single inset track, with one selected segment.
		rail := r
		pad := s.px(14)
		if id != bothButton && id != tabFirst && id != tabUp && id != groupXbox && id != normalPress && id != layoutCurrent {
			rail.left -= pad
		}
		if id != rearButton && id != tabThird && id != tabRight && id != groupNone && id != rapidPress && id != layoutSteam {
			rail.right += pad
		}
		s.round(dc, rail, p.field, p.field)
		if active || over || pressed || focus {
			if active && s.dark {
				bg, border, fg = p.hover, p.hover, p.text
				if id != bothButton && id != frontButton && id != rearButton {
					bg, border, fg = p.tab, p.tab, p.accent
				}
			}
			if focus {
				border = p.accent
			}
			s.rounded(dc, r.inset(s.px(3)), bg, border, s.px(7))
		}
	} else if id == addGameButton || id == newSet {
		rail := r
		rail.left -= s.px(14)
		s.round(dc, rail, bg, border)
		s.fill(dc, p.line, editorRect{r.left, r.top + s.px(8), r.left + 1, r.bottom - s.px(8)})
	} else if bg != base || border != base {
		s.round(dc, r, bg, border)
	}
	if active && id >= quickA && id <= lastTile {
		// A corner mark keeps the choice visible without relying on hue.
		inset, size := s.px(5), s.px(5)
		s.rounded(dc, editorRect{r.right - inset - size, r.top + inset, r.right - inset, r.top + inset + size}, fg, fg, size/2)
	}
	if nav {
		face = s.medium
		if focus && !selectedNav {
			s.fill(dc, p.secondary, editorRect{s.px(12), r.bottom - s.px(2), r.right - s.px(12), r.bottom})
		}
		if selectedNav {
			s.fill(dc, p.accent, editorRect{s.px(6), r.bottom - s.px(3), r.right - s.px(6), r.bottom})
		}
	}
	if id == windowClose || id == windowMinimize || id == windowExpand || id == removeGameButton {
		label = ""
	}
	if glyph != "" || id == feedbackButton {
		ico := s.icons
		if id == windowClose || id == windowMinimize || id == windowExpand || id == newSet || id == addGameButton || id == saveButton || id == saveProfiles || id == activationButton {
			ico = s.smallIcons
		}
		if label == "" {
			textAt(dc, ico, r, fg, glyph, 1)
			return
		}
		iconSize, gap := s.px(20), s.px(7)
		if id == newSet || id == addGameButton {
			iconSize, gap = s.px(14), s.px(5)
		}
		w := textWidth(dc, face, label)
		if w+iconSize+gap <= r.right-r.left-s.px(4) {
			a := r
			a.left += (r.right - r.left - w - iconSize - gap) / 2
			a.right = a.left + iconSize
			if id == feedbackButton {
				s.drawSliders(dc, a, fg)
			} else {
				textAt(dc, ico, a, fg, glyph, 1)
			}
			r.left = a.right + gap
			textAt(dc, face, r, fg, label, 0)
			return
		}
	}
	textAt(dc, face, r, fg, label, 1)
}

func (s *editorStyle) drawSliders(dc uintptr, r editorRect, fg editorColor) {
	g := s.graphics(dc)
	if g == 0 {
		textAt(dc, s.icons, r, fg, "\ue713", 1)
		return
	}
	defer plusDeleteGraphics.Call(g)
	mid := (r.top + r.bottom) / 2
	for i, knob := range [...]int32{6, 14, 8} {
		y := mid + (int32(i)-1)*s.px(6)
		drawWire(g, []linePoint{{r.left + s.px(1), y}, {r.right - s.px(1), y}}, fg, float32(s.scale)/140)
		drawDisc(g, r.left+s.px(knob), y, s.px(2), fg)
	}
}

func keycapColor(label string, p editorPalette) editorColor {
	switch label {
	case "A":
		return p.live
	case "B":
		return editorRGB(255, 131, 122)
	case "X":
		return editorRGB(119, 181, 255)
	case "Y":
		return editorRGB(250, 211, 115)
	}
	return p.text
}
