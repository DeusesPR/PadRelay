package standalone

// A common switch goes from one set to Base and back. Keep only those two
// finished bitmaps and the logo. No font, render target or scratch bitmap
// needs to stay allocated between switches.
type noticePainter struct {
	logo       mapBitmap
	background editorColor
	cards      [2]struct {
		state  noticeState
		bitmap mapBitmap
		name   string
		dpi    int32
	}
}

func (p *noticePainter) close() {
	p.logo.close()
	for i := range p.cards {
		p.cards[i].bitmap.close()
	}
}

func (p *noticePainter) draw(info setNotice, dpi int32) *mapBitmap {
	if dpi < 48 || dpi > 768 || info.corner == 4 {
		return nil
	}
	card := &p.cards[truth(info.state == noticeActive)]
	if card.bitmap.dc != 0 && card.state == info.state && card.name == info.text && card.dpi == dpi {
		return &card.bitmap
	}
	colors, dark := editorColors()
	inkStart()
	defer inkStop()
	s := &editorStyle{
		surface: surface{scale: (188*dpi + 48) / 96},
		palette: colors, dark: dark, brushes: make(map[editorColor]uintptr), pens: make(map[editorColor]uintptr),
	}
	defer s.releaseDrawingObjects()
	defer inkClearFormats()
	caption := s.typeface("Segoe UI", 13, 600)
	name := s.typeface("Segoe UI", 19, 600)
	size := s.px(38)
	if p.logo.width != size || p.background != colors.frame {
		p.logo.close()
		p.logo = renderLogo(colors.frame, size)
		p.background = colors.frame
	}

	left, height := s.px(65), s.px(66)
	width := max(s.px(218), min(s.px(330), left+textWidth(p.logo.dc, name, info.text)+s.px(20)))
	card.bitmap.close()
	card.bitmap = newMapBitmap(0, width, height)
	if card.bitmap.dc == 0 {
		return nil
	}
	card.name, card.dpi, card.state = info.text, dpi, info.state
	b := &card.bitmap
	s.rounded(b.dc, editorRect{0, 0, width, height}, colors.frame, colors.line, s.px(14))
	if p.logo.dc != 0 {
		pad := (height - size) / 2
		mapBitBlt.Call(b.dc, uintptr(pad), uintptr(pad), uintptr(size), uintptr(size), p.logo.dc, 0, 0, mapSRCCopy)
	}
	state, accent := "Restored", colors.accentHover
	switch info.state {
	case noticeActive:
		state, accent = "Active", colors.live
	case noticeBattery:
		state = "Low battery"
	}
	if !dark && info.state != noticeActive {
		accent = colors.text
	}
	right := width - s.px(14)
	label := editorRect{left, s.px(9), right, s.px(27)}
	textAt(b.dc, caption, label, colors.secondary, "PadRelay", 0)
	label.left += textWidth(b.dc, caption, "PadRelay") + s.px(8)
	textAt(b.dc, caption, label, accent, "·  "+state, 0)
	textAt(b.dc, name, editorRect{left, s.px(26), right, s.px(56)}, colors.text, info.text, 0)
	mapGdiFlush.Call()
	// GDI's icon blit and text fallback may clear the alpha channel.
	// The content lies inside the opaque part of the rounded background.
	for i := 3; i < len(b.pixels); i += 4 {
		if b.pixels[i] == 0 && (b.pixels[i-3]|b.pixels[i-2]|b.pixels[i-1]) != 0 {
			b.pixels[i] = 255
		}
	}
	return b
}
