//go:build padrelay3d

package standalone

import "math"

type modelControl struct {
	cap    capProfile
	origin vector3
	rear   bool
	layer  keyLayer
}

// The optional 3D study is only built for geometry tests and Blender export.
type modelMap struct {
	controllerMap
	model *controllerModel
}

type controllerModel struct {
	shoulderLayers [4]shoulderLayer
	shoulders      [2]*shoulderShape
	shoulderSkin   [2]mapBitmap
	shell          *modelShell
	controls       []modelControl
	raster         modelRaster
	rubber         mapBitmap
	patch          modelPatch
	baseDepth      []uint16
	basePick       []byte
	poseValid      bool
	sticks         uint32
}

func newControllerModel() *controllerModel {
	model := &controllerModel{shell: newModelShell(), rubber: gripTexture()}
	for side, targets := range [2][]mapTarget{frontTargets, rearTargets} {
		for _, t := range targets {
			cap := profileFor(t)
			x, y := cap.t.x, cap.t.y
			switch t.id {
			case "r4", "l4", "r5", "l5":
				// Invert the shell's texture inset at the center of each cap.
				x = 400 + (x-400)/.993
				c := model.shell.section((400 - x) / rearScale)
				y += 1.65 * (2*(y-c.rearTop)/(c.rearBottom-c.rearTop) - 1)
			}
			if t.id == "ls" || t.id == "rs" {
				// Photo targets are on top of the caps. The centers of the
				// sockets sit lower in the source perspective.
				x, y = stickX(t.id == "rs"), stickY
			}
			model.controls = append(model.controls, modelControl{cap: cap, origin: model.shell.surface(x, y, side == 1), rear: side == 1})
		}
	}
	model.shell.seatKeys(model.controls)
	for k := range model.shoulders {
		model.shoulders[k] = newShoulder(shoulderKind(k))
	}
	model.resetCamera(false)
	return model
}
func (v *controllerModel) resetCamera(rear bool) {
	v.raster.camera = orbitCamera{pitch: -.38}
	if rear {
		v.raster.camera = orbitCamera{pitch: .22}
	}
	v.poseValid = false
}
func (v *controllerModel) partAt(x, y int32) string {
	r := &v.raster
	if !v.poseValid || r.target == nil || x < 0 || y < 0 || x >= r.target.width || y >= r.target.height {
		return ""
	}
	k := int(y*r.target.width + x)
	if k >= len(r.pick) {
		return ""
	}
	i := int(r.pick[k])
	if i > 0 && i <= len(v.controls) {
		return v.controls[i-1].cap.t.id
	}
	return ""
}
func (m *modelMap) drawModel(dc uintptr, client, photo mapRect, reset bool) bool {
	v := m.model
	r := &v.raster
	w, h := photo.width(), photo.height()
	if w < 2 || h < 2 {
		return false
	}
	for i := range m.art {
		a := &m.art[i]
		if a.width != w || a.height != h {
			data := controllerFrontPNG
			if i == 1 {
				data = controllerRearPNG
			}
			a.close()
			a.mapBitmap = rasterizeMap(dc, w, h, data)
			if a.dc == 0 {
				return false
			}
			a.coverage = outlineCoverage(w, h, i == 1)
		}
	}
	if v.poseValid && m.stagedSide != int(truth(m.rear)) {
		v.resetCamera(m.rear)
	}
	if reset || m.stagedSide != int(truth(m.rear)) || m.stagedPhoto != photo {
		v.poseValid = false
	}
	n := int(client.width() * client.height())
	if len(r.depth) != n {
		r.depth = make([]uint16, n)
		r.pick = make([]byte, n)
		v.baseDepth = make([]uint16, n)
		v.basePick = make([]byte, n)
		v.poseValid = false
	}
	if !v.poseValid {
		mapGdiFlush.Call()
		m.stage.drawStage(nil, photo)
		clear(r.depth)
		r.target = &m.stage
		r.camera.set(photo, m.rear)
		r.camera.fit(v.shell)
		clear(r.pick)
		r.drawShell(v.shell, &m.art)
		r.drawShoulderSeam(v.shell, &v.patch)
		for i := range 2 {
			if v.shoulderSkin[i].pixels == nil {
				v.shoulderSkin[i] = shoulderFinish(i == 1)
			}
		}
		// Socket geometry and its hit IDs are camera-dependent only.
		for i := range v.controls {
			part := &v.controls[i]
			part.layer.ready = false
			if id := part.cap.t.id; id == "ls" || id == "rs" {
				r.drawSocket(part.origin, &m.art[0].mapBitmap, byte(i+1))
			}
		}
		r.smoothCase()
		copy(v.basePick, r.pick)
		copy(v.baseDepth, r.depth)
		m.stagedSide, m.stagedPhoto = int(truth(m.rear)), photo
		v.poseValid = true
		m.frameValid = false
	}
	if m.frame.width != client.width() || m.frame.height != client.height() {
		m.frame.close()
		m.frame = newMapBitmap(dc, client.width(), client.height())
		m.frameValid = false
	}
	if m.frame.dc == 0 {
		return false
	}
	if !m.frameValid {
		mapGdiFlush.Call()
		copy(m.frame.pixels, m.stage.pixels)
		r.target = &m.frame
		copy(r.depth, v.baseDepth)
		copy(r.pick, v.basePick)
		m.drawModelControls()
		m.frameValid = true
	}
	mapBitBlt.Call(dc, 0, 0, uintptr(client.width()), uintptr(client.height()), m.frame.dc, 0, 0, mapSRCCopy)
	return true
}

func (m *modelMap) drawModelControls() {
	v := m.model
	r := &v.raster
	// At a grazing angle the edge of the front buttons is visible
	// above the case even with the camera looking from behind.
	showFace := !m.rear || r.camera.forward.z > -.47
	if showFace {
		m.drawRocker()
	}
	for i := range v.controls {
		part := &v.controls[i]
		p := &part.cap
		t := p.t
		side := int(truth(part.rear))
		if i < 4 {
			continue
		}
		stick := t.id == "ls" || t.id == "rs"
		trigger := t.id == "lt" || t.id == "rt"
		frontKey := !part.rear && t.id != "lb" && t.id != "rb"
		if part.rear != m.rear && !trigger && !stick && !(showFace && frontKey) {
			continue
		}
		pick := byte(i + 1)
		edge := uint32(0)
		if m.active&t.live != 0 {
			edge = 0x5de7bf
		}
		if edge == 0 && (m.hovered == t.id || m.selected == t.id) {
			edge = 0xff705f
		}
		if t.id == "lg-touch" || t.id == "rg-touch" {
			if edge != 0 {
				v.shell.grips[truth(t.id == "rg-touch")].draw(r, edge)
			}
			continue
		}
		if trigger || t.id == "lb" || t.id == "rb" {
			m.drawShoulder(t, pick, edge)
			continue
		}
		j := jointFor(t, part.origin, part.rear, m.active, m.position, v.sticks)
		if stick {
			r.drawStick(part.origin, j, &m.art[0].mapBitmap, &v.rubber, &v.patch, pick, edge, m.active&t.pressed != 0)
			continue
		}
		m.drawKey(part, j, modelMaterial{texture: &m.art[side].mapBitmap, pick: pick}, edge)
		if t.id == "lpad-click" || t.id == "rpad-click" {
			s := int(truth(t.id == "rpad-click"))
			if m.active&livePadTouch[s] == 0 {
				continue
			}
			x, y := touchPercent(m.position, s)
			at := j.at((float64(x)/50-1)*(t.rx-7), (float64(y)/50-1)*(t.ry-7), 1)
			j.center = at
			dot := profileFor(mapTarget{rx: 6, ry: 6, oval: true, cos: 1})
			center := r.camera.project(at)
			half := int(math.Ceil(6*r.camera.scale)) + 2
			if !v.patch.region(r, int(center.x)-half, int(center.y)-half, int(center.x)+half+1, int(center.y)+half+1) {
				continue
			}
			pr := &v.patch.r
			rim := pr.ring(&dot, j, 1, 0, 1, false)
			color := uint32(0x61edc9)
			if m.active&t.pressed != 0 {
				color = 0xff705f
			}
			pr.disk(&rim, pr.project(modelVertex{vector3: at, light: 1}), modelMaterial{color: color, pick: pick})
			v.patch.resolve(r, pick)
		}
	}
}
func (m *modelMap) modelEndpoint(c callout) (int32, int32) {
	v := m.model
	for i := range v.controls {
		p := &v.controls[i]
		t := p.cap.t
		if p.rear != m.rear || t.id != c.id {
			continue
		}
		j := jointFor(t, p.origin, p.rear, m.active, m.position, v.sticks)
		if t.id == "rt" || t.id == "lt" || t.id == "rb" || t.id == "lb" {
			mark := v.raster.camera.project(j.center)
			return int32(math.Round(mark.x)), int32(math.Round(mark.y))
		}
		dx, dy := float64(c.x)-t.x, float64(c.y)-t.y
		switch t.id {
		case "r4", "l4", "r5", "l5":
			dx, dy = math.Copysign(.56*t.rx, dx), 0
		}
		if t.id == "ls" || t.id == "rs" {
			// End the leader just inside the moving thumb rest.
			f := min(1., 5.8*stickMM/max(1., math.Hypot(dx, dy)))
			dx, dy = dx*f, dy*f
		}
		at := v.raster.camera.project(j.at(dx*t.cos+dy*t.sin, dy*t.cos-dx*t.sin, 0))
		return int32(math.Round(at.x)), int32(math.Round(at.y))
	}
	return 0, 0
}

// One cross-shaped lever pivots about the center. Its four sectors retain
// independent hit IDs and can show a diagonal without splitting the D-pad.
func (m *modelMap) drawRocker() {
	v := m.model
	layer := &v.controls[0].layer
	var state keyState
	for i := range 4 {
		key := v.controls[i].cap.t
		state.active |= m.active & key.live
		if key.id == m.hovered {
			state.hovered = key.id
		}
		if key.id == m.selected {
			state.selected = key.id
		}
	}
	if layer.ready && state == layer.state {
		layer.draw(&v.raster)
		return
	}
	r := &v.patch.r
	var angleX, angleY float64
	t := mapTarget{x: 233.6, y: 112.7, rx: 42, ry: 39, cos: 1}
	p := capProfile{t: t}
	const sector = ringSteps / 4
	quarter := [sector]outlinePoint{
		{17.55, -17.55}, {16.46, -19.2}, {16, -21.1}, {16, -27}, {15.86, -31.9},
		{15.32, -34.6}, {14.27, -36.55}, {12.55, -37.86}, {9.2, -38.63}, {4.5, -38.96},
		{0, -39.05}, {-4.5, -38.96}, {-9.2, -38.63}, {-12.55, -37.86}, {-14.27, -36.55},
		{-15.32, -34.6}, {-15.86, -31.9}, {-16, -27}, {-16, -21.1}, {-16.46, -19.2},
	}
	order := [4]int{0, 2, 1, 3}
	for q, i := range order {
		if m.active&v.controls[i].cap.t.live != 0 {
			angleX += [4]float64{.139, 0, -.139, 0}[q]
			angleY += [4]float64{0, -.139, 0, .139}[q]
		}
		for k, d := range quarter {
			for j := 0; j < q; j++ {
				d.x, d.y = d.y, -d.x
			}
			p.perimeter[q*sector+k] = outlinePoint{1.055 * d.x, d.y}
		}
	}
	spin := func(pt vector3) vector3 { return pt.rotateX(angleX).rotateY(angleY) }
	at := v.shell.surface(t.x, t.y, false)
	at.z += 6.5
	j := joint{at, spin(vector3{x: 1}), spin(vector3{y: 1}), spin(vector3{z: 1})}
	if !v.keyRegion(&p, j) {
		return
	}
	normals := r.rimNormals(&p, j)
	form := func(s keySection) modelRing { return r.keyRing(&p, j, &normals, s, .944) }
	base := form(keySection{.34, -keySkirt, .33, .42, 0})
	edge := form(keySection{0, -1.4, .91, 1, 0})
	lip := form(keySection{.52, -.6, 1.1, .7, .16})
	band := form(keySection{.93, -.23, 1.06, .24, .95})
	roll := form(keySection{2.27, .04, 1.04, .17, .95})
	top := form(keySection{2.94, .11, 1.04, .12, 0})
	center := r.project(modelVertex{at, t.x, t.y, 1, 0})
	for k := range ringSteps {
		i := order[k/sector]
		n := (k + 1) % ringSteps
		key := v.controls[i].cap.t
		tint := uint32(0)
		if m.active&key.live != 0 {
			tint = 0x63e9bf
		}
		if tint == 0 && (m.selected == key.id || m.hovered == key.id) {
			tint = 0xff705f
		}
		mat := modelMaterial{color: 0x101115, pick: byte(i + 1)}
		r.tri(base[k], base[n], edge[n], mat)
		r.tri(base[k], edge[k], edge[n], mat)
		mat = modelMaterial{texture: &m.art[0].mapBitmap, inlay: tint, pick: mat.pick}
		// Fade each arm into the hub to avoid a diagonal cut through
		// the middle of the cross on a single or diagonal press.
		lastA, lastB := edge[k], edge[n]
		for _, ring := range [...]*modelRing{&lip, &band, &roll, &top} {
			a, b := ring[k], ring[n]
			strength := func(idx int) float64 {
				if tint == 0 {
					return 0
				}
				pt := p.perimeter[idx]
				return shoulderBlend((max(math.Abs(pt.x), math.Abs(pt.y)) - 18.6) / 10)
			}
			a.cover *= strength(k)
			b.cover *= strength(n)
			r.tri(lastA, lastB, b, mat)
			r.tri(lastA, b, a, mat)
			lastA, lastB = a, b
		}
		r.tri(center, lastA, lastB, mat)
	}
	layer.capture(v, state)
	layer.draw(&v.raster)
}
