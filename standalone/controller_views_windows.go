package standalone

// Both views use the same mapping and input snapshot. The native controls
// keep independent invalidation regions, so moving a stick leaves the rear
// view untouched.
func (e *editor) initViews() {
	e.canvas = newControllerMap(e.style.control(mapView), e.selectControl)
	e.backCanvas = newControllerMap(e.style.control(mapBackView), e.selectControl)
	for _, m := range e.views() {
		if m != nil {
			m.style = e.style
			m.onTestPress, m.onTestRelease = e.simulatePress, e.simulateRelease
		}
	}
	e.style.view = bothButton
	if e.backCanvas == nil {
		e.style.view = frontButton
		e.enable(bothButton, false)
	}
}

func (e *editor) views() [2]*controllerMap {
	return [2]*controllerMap{e.canvas, e.backCanvas}
}

func (e *editor) selectControl(id string) {
	switch {
	case e.testing:
		e.simulateTap(id)
	case e.activating:
		e.shortcutClick(id)
	default:
		if n := indexOfPart(id); n >= 0 && e.apply() {
			e.choose(n, firstPage(parts[n]))
		}
	}
}

func (e *editor) layoutViews() {
	width := uint16(editorWidth)
	if e.detail {
		width = editorPanel
	}
	paired := e.style.view == bothButton
	if paired {
		width /= 2
	}
	const height = editorBottom - editorToolbar
	if e.canvas != nil && e.canvas.paired != paired {
		e.canvas.paired = paired
		e.canvas.dropFrames()
		e.canvas.stage.close()
		e.canvas.hovered = ""
	}
	e.style.moveControl(mapView, 0, editorToolbar, width, height)
	if b := e.backCanvas; b != nil {
		b.paired = true
		if paired {
			e.style.moveControl(mapBackView, width, editorToolbar, width, height)
		} else if b.stage.dc != 0 || b.motion.animating != 0 {
			b.stopMotion()
			b.dropFrames()
			b.stage.close()
			b.hovered, b.tracking = "", false
		}
	}
	e.show(mapBackView, paired)
}

func (e *editor) markView(id int) {
	if e.style.view == id {
		return
	}
	e.style.view = id
	for _, button := range []int{bothButton, frontButton, rearButton} {
		editorInvalidateRect.Call(e.style.control(button), 0, 0)
	}
}

// Changing the view never commits a partially filled shortcut or leaves
// the active panel. The two zoomed views retain the full list of mappings.
func (e *editor) switchView(id int) {
	if id == bothButton && e.backCanvas == nil {
		return
	}
	e.releasePresses()
	if id != bothButton {
		e.rear = id == rearButton
	}
	e.markView(id)
	e.layoutViews()
	e.refresh(true)
}

func (e *editor) followSide() {
	if e.style.view != bothButton {
		if e.rear {
			e.markView(rearButton)
		} else {
			e.markView(frontButton)
		}
	}
}

func (e *editor) releasePresses() {
	for _, m := range e.views() {
		m.releaseTestPress()
	}
}

func (e *editor) updateViews(selected string, shown, pos uint64, sticks uint32) {
	if e.style.view == bothButton {
		e.canvas.update(false, selected, shown, pos, sticks)
		e.backCanvas.update(true, selected, shown, pos, sticks)
	} else {
		e.canvas.update(e.rear, selected, shown, pos, sticks)
	}
}
