package standalone

import (
	"fmt"
	"math"
	"runtime/cgo"
	"strings"
	"time"
	"unsafe"

	"padrelay.local/padrelay/sdl"
)

// paintButton renders calibration-specific owner-drawn buttons using the same
// palette, rounded geometry, hover, pressed, high-contrast and focus-ring
// styling as chrome_windows.go without requiring edits there.
func (f *calibrationForm) paintButton(item *editorItem) {
	s := f.style
	p := s.palette
	id := int(item.controlID)
	dc, r := item.dc, item.rect
	over := item.hwnd == s.hover
	pressed, disabled := item.state&1 != 0, item.state&4 != 0
	focus := item.state&0x10 != 0 && s.keyboardFocus()
	base := s.controlBackground(item.hwnd)

	isTab := id >= calTabSticks && id <= calTabDiag
	isPreset := id >= calGyroPreset0 && id <= calGyroPreset3
	isPrimary := id == calStickMeasure && f.stickSampler.active ||
		id == calTrigMeasure && f.trigCal.active ||
		id == calGyroMeasure && f.gyroSampling ||
		id == calStickApply && !disabled

	active := (isTab && id-calTabSticks == f.tab) ||
		(isPreset && matchingGyroPreset(f.draft.axis(gyro)) == id-calGyroPreset0)

	bg, fg, border := p.field, p.text, p.line
	switch {
	case isTab || isPreset:
		bg, border, fg = p.field, p.field, p.secondary
		if active {
			bg, border, fg = p.tab, p.tab, p.accent
			if !s.dark {
				fg = p.onAccent
			}
		}
	case isPrimary:
		bg, fg, border = p.accent, p.onAccent, p.accent
	case id == calStickReset || id == calTrigReset || id == calGyroReset:
		bg, fg, border = p.field, p.secondary, p.line
	}

	if disabled {
		bg, fg, border = base, p.disabled, p.line
	} else if over || pressed {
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
		border = bg
	}
	if focus {
		border = p.accent
	}

	s.fill(dc, base, r)
	if isTab {
		rail := r
		pad := s.px(12)
		if id != calTabSticks {
			rail.left -= pad
		}
		if id != calTabDiag {
			rail.right += pad
		}
		s.round(dc, rail, p.field, p.field)
		if active || over || pressed || focus {
			if active && s.dark {
				bg, border, fg = p.tab, p.tab, p.accent
			}
			if focus {
				border = p.accent
			}
			s.rounded(dc, r.inset(s.px(3)), bg, border, s.px(7))
		}
	} else {
		s.round(dc, r, bg, border)
	}

	label := strings.Replace(windowText(item.hwnd), "&", "", 1)
	face := s.medium
	if isPreset {
		face = s.small
	}
	textAt(dc, face, r, fg, label, 1)
}

func calibrationCanvasSubclass(hwnd, msg, w, l, id, ref uintptr) uintptr {
	f := cgo.Handle(ref).Value().(*calibrationForm)
	tabIndex := int(id) - 1
	switch msg {
	case editorEraseBackground:
		return 1
	case wmSetText:
		// Store real accessible caption without triggering default unstyled STATIC paint.
		res, _, _ := editorDefWindowProc.Call(hwnd, msg, w, l)
		return res
	case 7, 8: // WM_SETFOCUS, WM_KILLFOCUS
		editorInvalidateRect.Call(hwnd, 0, 0)
	case editorPaintMessage, editorPrintClient:
		dc := w
		var paint editorPaint
		if msg == editorPaintMessage && dc == 0 {
			dc, _, _ = editorBeginPaint.Call(hwnd, uintptr(unsafe.Pointer(&paint)))
			defer editorEndPaint.Call(hwnd, uintptr(unsafe.Pointer(&paint)))
		}
		if dc != 0 && f.style != nil {
			f.paintCanvas(hwnd, dc, tabIndex)
		}
		return 0
	case editorNCDestroy:
		editorRemoveSubclass.Call(hwnd, calCanvasProc, id)
	}
	res, _, _ := editorDefaultSubclass.Call(hwnd, msg, w, l)
	return res
}

func (f *calibrationForm) paintCanvas(hwnd, dc uintptr, tabIndex int) {
	var r editorRect
	editorGetClientRect.Call(hwnd, uintptr(unsafe.Pointer(&r)))
	if r.right <= 0 || r.bottom <= 0 || tabIndex < 0 || tabIndex >= len(f.frames) {
		return
	}
	frame := &f.frames[tabIndex]
	if frame.dc == 0 || frame.width != r.right || frame.height != r.bottom {
		frame.close()
		*frame = newMapBitmap(dc, r.right, r.bottom)
	}
	target := frame.dc
	if target == 0 {
		target = dc
	}

	s := f.style
	s.fill(target, s.palette.base, r)
	switch tabIndex {
	case calTabIndexSticks:
		f.drawStickCanvas(target, r)
	case calTabIndexTriggers:
		f.drawTriggerCanvas(target, r)
	case calTabIndexGyro:
		f.drawGyroCanvas(target, r)
	case calTabIndexDiag:
		f.drawDiagCanvas(target, r)
	}
	if focus, _, _ := editorGetFocus.Call(); focus == hwnd && s.keyboardFocus() {
		s.fill(target, s.palette.accent, editorRect{0, 0, s.px(2), r.bottom})
	}
	if target != dc {
		mapBitBlt.Call(dc, 0, 0, uintptr(r.right), uintptr(r.bottom), target, 0, 0, mapSRCCopy)
	}
}

func drawCircleOutline(g uintptr, cx, cy, rad int32, c editorColor, weight float32) {
	if g == 0 || rad <= 1 {
		return
	}
	const steps = 40
	var pts [steps + 1]linePoint
	for i := 0; i <= steps; i++ {
		angle := float64(i) * (2 * math.Pi / steps)
		pts[i] = linePoint{
			x: cx + int32(math.Round(float64(rad)*math.Cos(angle))),
			y: cy + int32(math.Round(float64(rad)*math.Sin(angle))),
		}
	}
	drawWire(g, pts[:], c, weight)
}

func (f *calibrationForm) drawStickCanvas(dc uintptr, r editorRect) {
	s := f.style
	p := s.palette
	gap := s.px(12)
	cardW := (r.right - gap) / 2
	titles := [2]string{"Left stick", "Right stick"}

	for side := range 2 {
		left := int32(side) * (cardW + gap)
		card := editorRect{left, 0, left + cardW, r.bottom}
		s.rounded(dc, card, p.frame, p.line, s.px(10))

		pad := s.px(14)
		textAt(dc, s.medium, editorRect{card.left + pad, card.top + s.px(8), card.right - pad, card.top + s.px(30)}, p.text, titles[side], 0)

		ax := f.draft.axis(leftStick + side)
		rawX, rawY := normalize(f.rawSticks[side*2]), normalize(f.rawSticks[side*2+1])
		calVec := vector{recalibrateStickAxis(rawX, f.cal.Sticks[side].X), recalibrateStickAxis(rawY, f.cal.Sticks[side].Y)}
		outVec := shape(calVec, ax)

		// Plot area on the left side of the card
		plotSize := min(card.bottom-card.top-s.px(44), (card.right-card.left)/2-s.px(10))
		plotRad := max(s.px(28), plotSize/2-s.px(4))
		cx := card.left + pad + plotRad + s.px(2)
		cy := card.top + s.px(34) + (card.bottom-card.top-s.px(42))/2

		g := s.graphics(dc)
		if g != 0 {
			drawDisc(g, cx, cy, plotRad, p.base)
			// Active deadzone disc
			if ax.Deadzone > 0 {
				dzRad := max(s.px(3), int32(math.Round(float64(plotRad)*float64(ax.Deadzone)/100)))
				drawDisc(g, cx, cy, dzRad, p.tab)
				drawCircleOutline(g, cx, cy, dzRad, p.accent, 1.2)
			}
			// Recommended deadzone ring after measurement
			if f.hasStickRes && !f.stickResults[side].Moved && f.stickResults[side].RecommendedDeadzone > 0 {
				recRad := max(s.px(3), int32(math.Round(float64(plotRad)*float64(f.stickResults[side].RecommendedDeadzone)/100)))
				drawCircleOutline(g, cx, cy, recRad, p.live, 1.0)
			}
			// 50% and 100% rings + crosshair
			drawCircleOutline(g, cx, cy, plotRad/2, p.field, 1.0)
			drawCircleOutline(g, cx, cy, plotRad, p.line, 1.4)
			drawWire(g, []linePoint{{cx - plotRad, cy}, {cx + plotRad, cy}}, p.line, 1.0)
			drawWire(g, []linePoint{{cx, cy - plotRad}, {cx, cy + plotRad}}, p.line, 1.0)

			// Stored center offset marker
			if off := f.cal.Sticks[side]; !off.isZero() {
				ox := cx + int32(math.Round(off.X*float64(plotRad)))
				oy := cy + int32(math.Round(off.Y*float64(plotRad)))
				m := s.px(4)
				drawWire(g, []linePoint{{ox - m, oy}, {ox + m, oy}}, p.accent, 1.5)
				drawWire(g, []linePoint{{ox, oy - m}, {ox, oy + m}}, p.accent, 1.5)
			}

			if f.link.Connected {
				// Recent drift/motion trail
				tr := &f.trails[side]
				for i := range tr.count {
					pt := tr.pts[(tr.head-tr.count+i+len(tr.pts))%len(tr.pts)]
					px := cx + int32(math.Round(min(1, max(-1, pt.x))*float64(plotRad)))
					py := cy + int32(math.Round(min(1, max(-1, pt.y))*float64(plotRad)))
					drawDisc(g, px, py, max(1, s.px(2)), p.hover)
				}
				// Raw stick dot
				rx := cx + int32(math.Round(min(1, max(-1, rawX))*float64(plotRad)))
				ry := cy + int32(math.Round(min(1, max(-1, rawY))*float64(plotRad)))
				drawDisc(g, rx, ry, s.px(4), p.accent)
				// Shaped output dot
				ox := cx + int32(math.Round(min(1, max(-1, outVec.x))*float64(plotRad)))
				oy := cy + int32(math.Round(min(1, max(-1, outVec.y))*float64(plotRad)))
				drawDisc(g, ox, oy, s.px(4), p.live)
			}
			plusDeleteGraphics.Call(g)
		}

		// Right-column live readouts inside card
		infoLeft := cx + plotRad + s.px(14)
		infoRight := card.right - pad
		lineY := card.top + s.px(34)
		rowH := s.px(20)
		labelRow := func(k, v string, vc editorColor) {
			textAt(dc, s.small, editorRect{infoLeft, lineY, infoRight, lineY + rowH}, p.secondary, k, 0)
			lineY += s.px(16)
			textAt(dc, s.medium, editorRect{infoLeft, lineY, infoRight, lineY + rowH}, vc, v, 0)
			lineY += s.px(22)
		}
		if f.link.Connected {
			mag := math.Hypot(rawX, rawY) * 100
			labelRow("Raw position", fmt.Sprintf("%+.1f%%, %+.1f%% (%.1f%%)", rawX*100, rawY*100, mag), p.text)
			outMag := math.Hypot(outVec.x, outVec.y) * 100
			outColor := p.live
			if outMag == 0 {
				outColor = p.secondary
			}
			labelRow("Game output", fmt.Sprintf("%+.0f%%, %+.0f%%", outVec.x*100, outVec.y*100), outColor)
		} else {
			labelRow("Status", "No controller", p.secondary)
		}
		off := f.cal.Sticks[side]
		if !off.isZero() {
			labelRow("Center offset", fmt.Sprintf("%+.1f%%, %+.1f%% · DZ %d%%", off.X*100, off.Y*100, ax.Deadzone), p.accent)
		} else if f.hasStickRes && !f.stickResults[side].Moved {
			labelRow("Measured drift", fmt.Sprintf("Peak %.1f%% · Rec %d%%", f.stickResults[side].PeakDrift*100, f.stickResults[side].RecommendedDeadzone), p.live)
		} else {
			labelRow("Deadzone", fmt.Sprintf("%d%% · %s", ax.Deadzone, ax.Curve), p.text)
		}
	}
}

func (f *calibrationForm) drawTriggerCanvas(dc uintptr, r editorRect) {
	s := f.style
	p := s.palette
	gap := s.px(10)
	cardH := (r.bottom - gap) / 2
	titles := [2]string{"Left trigger (L2)", "Right trigger (R2)"}

	for side := range 2 {
		top := int32(side) * (cardH + gap)
		card := editorRect{0, top, r.right, top + cardH}
		s.rounded(dc, card, p.frame, p.line, s.px(10))

		pad := s.px(14)
		ax := f.draft.axis(leftTrigger + side)
		cal := f.cal.Triggers[side]
		rawPct := triggerRawPercent(f.rawTrigs[side])
		calRaw := calibrateTriggerRaw(f.rawTrigs[side], cal)
		outPct := int(math.Round(100 * shapeAxis(float64(calRaw)/math.MaxInt16, ax)))

		headerRect := editorRect{card.left + pad, card.top + s.px(8), card.right - pad, card.top + s.px(28)}
		textAt(dc, s.medium, headerRect, p.text, titles[side], 0)
		rightSummary := fmt.Sprintf("Deadzone %d%%  ·  Soft %d%%  ·  Full %d%%  ·  Range %d%%–%d%%",
			ax.Deadzone, ax.softThreshold(), ax.Threshold, cal.Min, cal.effectiveMax())
		textAt(dc, s.small, headerRect, p.secondary, rightSummary, 2)

		// Travel bar
		bar := editorRect{card.left + pad, card.top + s.px(36), card.right - pad, card.top + s.px(56)}
		s.rounded(dc, bar, p.base, p.line, s.px(6))
		barW := max(1, bar.right-bar.left-s.px(4))
		pctX := func(pct int) int32 {
			pct = min(100, max(0, pct))
			return bar.left + s.px(2) + int32(pct)*barW/100
		}

		// Deadzone band
		if ax.Deadzone > 0 {
			dzRect := editorRect{bar.left + s.px(2), bar.top + s.px(2), pctX(ax.Deadzone), bar.bottom - s.px(2)}
			if dzRect.right > dzRect.left {
				s.fill(dc, p.tab, dzRect)
			}
		}

		// Raw pull fill (subtle) + calibrated shaped output fill (bright live)
		if f.link.Connected && rawPct > 0 {
			rawRect := editorRect{bar.left + s.px(2), bar.top + s.px(3), pctX(rawPct), bar.bottom - s.px(3)}
			if rawRect.right > rawRect.left {
				s.fill(dc, p.hover, rawRect)
			}
		}
		if f.link.Connected && outPct > 0 {
			outRect := editorRect{bar.left + s.px(2), bar.top + s.px(5), pctX(outPct), bar.bottom - s.px(5)}
			if outRect.right > outRect.left {
				s.fill(dc, p.live, outRect)
			}
		}

		// Threshold vertical markers (soft = secondary, full = accent)
		softX := pctX(ax.softThreshold())
		fullX := pctX(ax.Threshold)
		s.fill(dc, p.text, editorRect{softX, bar.top - s.px(2), softX + max(1, s.px(2)), bar.bottom + s.px(2)})
		s.fill(dc, p.accent, editorRect{fullX, bar.top - s.px(2), fullX + max(1, s.px(2)), bar.bottom + s.px(2)})

		// Bottom numeric line
		footRect := editorRect{card.left + pad, bar.bottom + s.px(8), card.right - pad, card.bottom - s.px(6)}
		if f.link.Connected {
			leftInfo := fmt.Sprintf("Raw pull: %d%%    Calibrated output: %d%%", rawPct, outPct)
			textAt(dc, s.small, footRect, p.text, leftInfo, 0)
			if f.trigCal.active {
				cside := f.trigCal.sides[side]
				rec := fmt.Sprintf("Observed rest %d%% · peak %d%%", cside.restMax, cside.peak)
				textAt(dc, s.small, footRect, p.live, rec, 2)
			}
		} else {
			textAt(dc, s.small, footRect, p.secondary, "Connect a controller to view live trigger travel.", 0)
		}
	}
}

func (f *calibrationForm) drawGyroCanvas(dc uintptr, r editorRect) {
	s := f.style
	p := s.palette
	s.rounded(dc, r, p.frame, p.line, s.px(10))

	pad := s.px(14)
	yaw, pitch, roll := -float64(f.rawGyro.d1), -float64(f.rawGyro.d0), float64(f.rawGyro.d2)
	corrYaw, corrPitch := yaw-f.cal.Gyro.X, pitch-f.cal.Gyro.Y
	gy := f.draft.axis(gyro)

	// Left side: circular gyro angular velocity target (±180 deg/s full scale)
	plotRad := max(s.px(32), (r.bottom-r.top-s.px(36))/2)
	cx := r.left + pad + plotRad + s.px(10)
	cy := (r.top + r.bottom) / 2
	const fullScaleRad = 3.5

	g := s.graphics(dc)
	if g != 0 {
		drawDisc(g, cx, cy, plotRad, p.base)
		if gy.Deadzone > 0 {
			dzRad := max(s.px(3), int32(math.Round(float64(plotRad)*float64(gy.Deadzone)/100)))
			drawDisc(g, cx, cy, dzRad, p.tab)
			drawCircleOutline(g, cx, cy, dzRad, p.accent, 1.2)
		}
		drawCircleOutline(g, cx, cy, plotRad/2, p.field, 1.0)
		drawCircleOutline(g, cx, cy, plotRad, p.line, 1.4)
		drawWire(g, []linePoint{{cx - plotRad, cy}, {cx + plotRad, cy}}, p.line, 1.0)
		drawWire(g, []linePoint{{cx, cy - plotRad}, {cx, cy + plotRad}}, p.line, 1.0)

		if f.link.Connected && f.rawGyro.seq > 0 {
			clamp := func(v float64) float64 { return min(1, max(-1, v/fullScaleRad)) }
			rx := cx + int32(math.Round(clamp(yaw)*float64(plotRad)))
			ry := cy + int32(math.Round(clamp(pitch)*float64(plotRad)))
			drawDisc(g, rx, ry, s.px(4), p.accent)

			ox := cx + int32(math.Round(clamp(corrYaw)*float64(plotRad)))
			oy := cy + int32(math.Round(clamp(corrPitch)*float64(plotRad)))
			drawDisc(g, ox, oy, s.px(4), p.live)
		}
		plusDeleteGraphics.Call(g)
	}

	// Right side: numeric gyro readouts + calibration progress bar
	infoLeft := cx + plotRad + s.px(22)
	infoRight := r.right - pad
	y := r.top + s.px(12)

	textAt(dc, s.medium, editorRect{infoLeft, y, infoRight, y + s.px(22)}, p.text, "Gyroscope live rate & resting bias", 0)
	y += s.px(26)

	drawPair := func(title, val string, vc editorColor) {
		textAt(dc, s.small, editorRect{infoLeft, y, infoLeft + s.px(110), y + s.px(20)}, p.secondary, title, 0)
		textAt(dc, s.medium, editorRect{infoLeft + s.px(112), y, infoRight, y + s.px(20)}, vc, val, 0)
		y += s.px(22)
	}

	if !f.link.Connected {
		drawPair("Sensor", "No controller connected", p.secondary)
	} else if f.rawGyro.seq > 0 {
		drawPair("Raw rate", fmt.Sprintf("Yaw %+.1f  ·  Pitch %+.1f  ·  Roll %+.1f °/s", yaw*radToDeg, pitch*radToDeg, roll*radToDeg), p.text)
		drawPair("Corrected", fmt.Sprintf("Yaw %+.1f  ·  Pitch %+.1f °/s", corrYaw*radToDeg, corrPitch*radToDeg), p.live)
	} else if f.link.HasGyro {
		rateStr := "Waiting for gyro stream…"
		if f.link.GyroRateHz > 0 {
			rateStr = fmt.Sprintf("Ready (%.0f Hz sensor)", f.link.GyroRateHz)
		}
		drawPair("Sensor", rateStr, p.secondary)
	} else {
		drawPair("Sensor", "Gyroscope not reported by device", p.secondary)
	}

	if f.cal.Gyro.isZero() {
		drawPair("Stored bias", "Uncalibrated (0.0, 0.0 °/s)", p.secondary)
	} else {
		drawPair("Stored bias", fmt.Sprintf("Yaw %+.2f  ·  Pitch %+.2f °/s", f.cal.Gyro.X*radToDeg, f.cal.Gyro.Y*radToDeg), p.accent)
	}

	if f.gyroSampling {
		bar := editorRect{infoLeft, y + s.px(6), infoRight, y + s.px(18)}
		s.rounded(dc, bar, p.base, p.line, s.px(4))
		fillW := int32(math.Round(float64(bar.right-bar.left-s.px(4)) * f.gyroProgress))
		if fillW > 0 {
			s.fill(dc, p.live, editorRect{bar.left + s.px(2), bar.top + s.px(2), bar.left + s.px(2) + fillW, bar.bottom - s.px(2)})
		}
		textAt(dc, s.small, editorRect{infoLeft, bar.bottom + s.px(4), infoRight, bar.bottom + s.px(22)}, p.live,
			fmt.Sprintf("Hold still on flat surface… %.0f%% (%d samples)", f.gyroProgress*100, f.gyroSamples), 0)
	} else if f.hasGyroRes && !f.gyroResult.Moved && !f.gyroResult.Insufficient {
		drawPair("Last check", fmt.Sprintf("Noise %.2f °/s · Rec deadzone %d%% (%d samples)",
			f.gyroResult.PeakJitterRad*radToDeg, f.gyroResult.RecommendedDeadzone, f.gyroResult.Samples), p.live)
	}
}

func (f *calibrationForm) drawDiagCanvas(dc uintptr, r editorRect) {
	s := f.style
	p := s.palette
	gap := s.px(10)
	cardW := (r.right - gap) / 2
	bannerH := s.px(28)
	avail := max(s.px(160), r.bottom-bannerH-gap)
	topH := avail / 2
	midH := avail - topH

	card := func(col, row int) editorRect {
		x := int32(col) * (cardW + gap)
		y := int32(0)
		h := topH
		if row == 1 {
			y = topH + gap
			h = midH
		}
		rect := editorRect{x, y, x + cardW, y + h}
		s.rounded(dc, rect, p.frame, p.line, s.px(10))
		return rect
	}

	pad := s.px(14)

	// Card (0,0): Connection & Signal
	c0 := card(0, 0)
	textAt(dc, s.caption, editorRect{c0.left + pad, c0.top + s.px(8), c0.right - pad, c0.top + s.px(24)}, p.secondary, "CONNECTION & SIGNAL", 0)
	connColor := p.secondary
	if f.link.Connected {
		connColor = p.text
	}
	textAt(dc, s.heading, editorRect{c0.left + pad, c0.top + s.px(26), c0.right - pad, c0.top + s.px(52)}, connColor, f.link.transportName(), 0)
	sigColor := p.secondary
	if f.link.Connected && (f.link.Product != 0x1304 || signalBars(f.link.DBM) >= 2) {
		sigColor = p.live
	} else if f.link.Connected && f.link.Product == 0x1304 && signalBars(f.link.DBM) == 1 {
		sigColor = p.accent
	}
	textAt(dc, s.medium, editorRect{c0.left + pad, c0.top + s.px(56), c0.right - pad, c0.top + s.px(78)}, sigColor, f.link.signalSummary(), 0)
	sub0 := f.link.outputName()
	if f.link.Product == 0x1304 {
		sub0 = fmt.Sprintf("%s  ·  %d timeouts", f.link.outputName(), f.link.RSSIDrops)
	}
	textAt(dc, s.small, editorRect{c0.left + pad, c0.top + s.px(82), c0.right - pad, c0.bottom - s.px(6)}, p.secondary, sub0, 0)

	// Card (1,0): Battery
	c1 := card(1, 0)
	textAt(dc, s.caption, editorRect{c1.left + pad, c1.top + s.px(8), c1.right - pad, c1.top + s.px(24)}, p.secondary, "BATTERY", 0)
	batColor := p.text
	if !f.link.Connected {
		batColor = p.secondary
	} else if f.link.Battery.low(f.link.BatteryAlert) && f.link.Product != 0x1302 {
		batColor = p.accent
	} else if f.link.Battery.percent >= 0 {
		batColor = p.live
	}
	textAt(dc, s.heading, editorRect{c1.left + pad, c1.top + s.px(26), c1.right - pad, c1.top + s.px(52)}, batColor, f.link.batterySummary(), 0)
	// Battery gauge bar
	gauge := editorRect{c1.left + pad, c1.top + s.px(58), c1.right - pad, c1.top + s.px(72)}
	s.rounded(dc, gauge, p.base, p.line, s.px(4))
	pct := f.link.Battery.percent
	if f.link.Battery.state == sdl.PowerStateCharged {
		pct = 100
	}
	if f.link.Connected && pct > 0 {
		w := max(s.px(3), int32(pct)*(gauge.right-gauge.left-s.px(4))/100)
		s.fill(dc, batColor, editorRect{gauge.left + s.px(2), gauge.top + s.px(2), gauge.left + s.px(2) + w, gauge.bottom - s.px(2)})
	}
	alertText := "Low battery alert: Off"
	if f.link.BatteryAlert > 0 {
		alertText = fmt.Sprintf("Low battery alert at %d%%", f.link.BatteryAlert)
	}
	textAt(dc, s.small, editorRect{c1.left + pad, c1.top + s.px(82), c1.right - pad, c1.bottom - s.px(6)}, p.secondary, alertText, 0)

	// Card (0,1): Input Rate + interval sparkline
	c2 := card(0, 1)
	textAt(dc, s.caption, editorRect{c2.left + pad, c2.top + s.px(8), c2.right - pad, c2.top + s.px(24)}, p.secondary, "INPUT RATE", 0)
	rateStr, rateCol := "Idle", p.secondary
	if !f.link.Connected {
		rateStr = "—"
	} else if f.diag.Streaming && f.diag.RateHz > 0 {
		rateStr, rateCol = fmt.Sprintf("%.0f Hz", f.diag.RateHz), p.live
	} else if f.diag.RateHz > 0 {
		rateStr, rateCol = fmt.Sprintf("%.0f Hz (idle)", f.diag.RateHz), p.text
	}
	textAt(dc, s.heading, editorRect{c2.left + pad, c2.top + s.px(26), c2.right - pad, c2.top + s.px(52)}, rateCol, rateStr, 0)
	avgText := "Waiting for controller input…"
	if f.diag.AvgInterval > 0 {
		avgText = fmt.Sprintf("Avg %.1f ms  ·  Peak %.1f ms",
			float64(f.diag.AvgInterval)/float64(time.Millisecond),
			float64(f.diag.PeakInterval)/float64(time.Millisecond))
	}
	textAt(dc, s.small, editorRect{c2.left + pad, c2.top + s.px(54), c2.right - pad, c2.top + s.px(74)}, p.secondary, avgText, 0)

	// Sparkline of recent intervals
	spark := editorRect{c2.left + pad, c2.top + s.px(78), c2.right - pad, c2.bottom - s.px(10)}
	s.rounded(dc, spark, p.base, p.line, s.px(4))
	if f.diag.RecentCount > 0 {
		inner := spark.inset(s.px(3))
		bars := f.diag.RecentCount
		slotW := max(s.px(2), (inner.right-inner.left)/int32(len(f.diag.RecentIntervals)))
		for i := range bars {
			dt := f.diag.RecentIntervals[i]
			ratio := min(1.0, float64(dt)/float64(f.diag.GapThreshold))
			bh := max(s.px(2), int32(math.Round(ratio*float64(inner.bottom-inner.top))))
			bx := inner.left + int32(i)*slotW
			col := p.live
			if dt >= f.diag.GapThreshold {
				col = p.accent
			}
			s.fill(dc, col, editorRect{bx, inner.bottom - bh, bx + max(1, slotW-1), inner.bottom})
		}
	}

	// Card (1,1): Input Gaps
	c3 := card(1, 1)
	textAt(dc, s.caption, editorRect{c3.left + pad, c3.top + s.px(8), c3.right - pad, c3.top + s.px(24)}, p.secondary, "INPUT GAPS", 0)
	gapStr, gapCol := "0 gaps", p.live
	if !f.link.Connected {
		gapStr, gapCol = "—", p.secondary
	} else if f.diag.TotalGaps > 0 {
		gapStr = fmt.Sprintf("%d gap", f.diag.TotalGaps)
		if f.diag.TotalGaps != 1 {
			gapStr += "s"
		}
		gapCol = p.accent
	}
	textAt(dc, s.heading, editorRect{c3.left + pad, c3.top + s.px(26), c3.right - pad, c3.top + s.px(52)}, gapCol, gapStr, 0)
	maxGapText := fmt.Sprintf("Threshold >= %d ms  ·  Max gap: none", f.diag.GapThreshold.Milliseconds())
	if f.diag.MaxGap > 0 {
		maxGapText = fmt.Sprintf("Threshold >= %d ms  ·  Max gap %.1f ms",
			f.diag.GapThreshold.Milliseconds(), float64(f.diag.MaxGap)/float64(time.Millisecond))
	}
	textAt(dc, s.small, editorRect{c3.left + pad, c3.top + s.px(56), c3.right - pad, c3.top + s.px(78)}, p.secondary, maxGapText, 0)
	gyroInfo := fmt.Sprintf("Reports seen: %d", f.diag.TotalReports)
	if f.link.HasGyro && f.link.GyroRateHz > 0 {
		gyroInfo += fmt.Sprintf("  ·  Gyro sensor %.0f Hz", f.link.GyroRateHz)
	}
	textAt(dc, s.small, editorRect{c3.left + pad, c3.top + s.px(82), c3.right - pad, c3.bottom - s.px(6)}, p.secondary, gyroInfo, 0)

	// Bottom full-width health summary banner
	bannerTop := topH + gap + midH + s.px(8)
	if bannerTop+s.px(18) <= r.bottom {
		textAt(dc, s.small, editorRect{s.px(4), bannerTop, r.right - s.px(4), r.bottom}, p.text, diagHealthSummary(f.link, f.diag), 0)
	}
}
