package standalone

import (
	_ "embed"
	"image"
	"image/png"
	"math"
	"runtime"
	"runtime/cgo"
	"strings"
	"unsafe"

	"golang.org/x/sys/windows"
)

// Keep the original photos in the read-only image section. Windows can
// page in the selected side when the editor opens without a writable copy.
//
//go:embed art/front.png
var controllerFrontPNG string

//go:embed art/rear.png
var controllerRearPNG string

const (
	artWidth  = 800
	artHeight = 450
)

type mapTarget struct {
	id       string
	x, y     float64
	rx, ry   float64
	radius   float64
	cos, sin float64
	oval     bool
	pressed  uint64
	live     uint64
}

func controllerTarget(id string, x, y, rx, ry, radius, rotation float64, extra ...string) mapTarget {
	t := mapTarget{id: id, x: x, y: y, rx: rx, ry: ry, radius: radius, oval: radius == 0}
	t.sin, t.cos = math.Sincos(rotation * math.Pi / 180)
	t.pressed = uint64(1) << sourceIndex[id]
	t.live = t.pressed
	for _, id := range extra {
		t.live |= uint64(1) << sourceIndex[id]
	}
	return t
}

// Coordinates are registered against the full front and rear photographs.
// Right-hand buttons appear on the viewer's left in the rear photograph.
var frontTargets = []mapTarget{
	controllerTarget("up", 234, 86, 15, 14, 6, 0),
	controllerTarget("down", 233, 138, 15, 14, 6, 0),
	controllerTarget("left", 205, 114, 16, 15, 7, -3),
	controllerTarget("right", 262, 112, 15, 15, 6, -3),
	controllerTarget("back", 304, 75, 18, 8, 8, 0),
	controllerTarget("start", 496, 75, 18, 8, 8, 0),
	controllerTarget("guide", 400, 110, 18, 18, 0, 0),
	controllerTarget("quick", 400, 250, 24, 10, 10, 0),
	controllerTarget("y", 566, 83, 17, 16, 0, 0),
	controllerTarget("x", 535, 110, 17, 16, 0, 0),
	controllerTarget("a", 567, 141, 17, 16, 0, 0),
	controllerTarget("b", 598, 113, 17, 16, 0, 0),
	controllerTarget("ls", 321, 143, 32, 32, 0, 0, "ls-touch"),
	controllerTarget("rs", 479, 143, 32, 32, 0, 0, "rs-touch"),
	controllerTarget("lpad-click", 296, 250, 58, 57, 19, 9, "lpad-touch"),
	controllerTarget("rpad-click", 503, 250, 58, 57, 19, -9, "rpad-touch"),
	controllerTarget("lb", 239, 46, 34, 6, 6, -11),
	controllerTarget("rb", 560, 46, 34, 6, 6, 11),
}

var rearTargets = []mapTarget{
	controllerTarget("rb", 233, 36, 42, 12, 10, -11),
	controllerTarget("rt", 231, 62, 43, 12, 10, -10),
	controllerTarget("lb", 567, 36, 42, 12, 10, 11),
	controllerTarget("lt", 569, 62, 43, 12, 10, 10),
	controllerTarget("r4", 248, 246, 23, 31, 0, 12),
	controllerTarget("l4", 552, 246, 23, 31, 0, -12),
	controllerTarget("r5", 227, 325, 17, 31, 0, 13),
	controllerTarget("l5", 573, 325, 17, 31, 0, -13),
	controllerTarget("rg-touch", 158, 289, 21, 64, 20, 11),
	controllerTarget("lg-touch", 642, 289, 21, 64, 20, -11),
}

func targetAt(targets []mapTarget, x, y float64) string {
	best := ""
	distance := 3.0 // Extend small targets slightly beyond the photo's edge.
	for _, t := range targets {
		d := t.distance(x, y)
		if d < distance {
			best, distance = t.id, d
		}
	}
	return best
}

// The same geometry drives both hit testing and the highlight.
func (t mapTarget) distance(x, y float64) float64 {
	x, y = x-t.x, y-t.y
	x, y = t.cos*x+t.sin*y, -t.sin*x+t.cos*y
	if t.oval {
		x, y = x/t.rx, y/t.ry
		return (math.Sqrt(x*x+y*y) - 1) * min(t.rx, t.ry)
	}
	x, y = math.Abs(x)-t.rx+t.radius, math.Abs(y)-t.ry+t.radius
	outX, outY := max(x, 0), max(y, 0)
	return math.Sqrt(outX*outX+outY*outY) + min(max(x, y), 0) - t.radius
}

type mapRect struct{ left, top, right, bottom int32 }

func (r mapRect) width() int32  { return r.right - r.left }
func (r mapRect) height() int32 { return r.bottom - r.top }

var (
	mapComctl32         = windows.NewLazySystemDLL("comctl32.dll")
	mapSetSubclass      = mapComctl32.NewProc("SetWindowSubclass")
	mapRemoveSubclass   = mapComctl32.NewProc("RemoveWindowSubclass")
	mapDefSubclass      = mapComctl32.NewProc("DefSubclassProc")
	mapUser32           = windows.NewLazySystemDLL("user32.dll")
	mapBeginPaint       = mapUser32.NewProc("BeginPaint")
	mapEndPaint         = mapUser32.NewProc("EndPaint")
	mapClientRect       = mapUser32.NewProc("GetClientRect")
	mapInvalidate       = mapUser32.NewProc("InvalidateRect")
	mapTrackMouse       = mapUser32.NewProc("TrackMouseEvent")
	mapLoadCursor       = mapUser32.NewProc("LoadCursorW")
	mapSetCursor        = mapUser32.NewProc("SetCursor")
	mapGetCursorPos     = mapUser32.NewProc("GetCursorPos")
	mapScreenToClient   = mapUser32.NewProc("ScreenToClient")
	mapFillRect         = mapUser32.NewProc("FillRect")
	mapGdi32            = windows.NewLazySystemDLL("gdi32.dll")
	mapCreateDC         = mapGdi32.NewProc("CreateCompatibleDC")
	mapDeleteDC         = mapGdi32.NewProc("DeleteDC")
	mapCreateDIB        = mapGdi32.NewProc("CreateDIBSection")
	mapSelectObject     = mapGdi32.NewProc("SelectObject")
	mapDeleteObject     = mapGdi32.NewProc("DeleteObject")
	mapCreateBrush      = mapGdi32.NewProc("CreateSolidBrush")
	mapStretchDIB       = mapGdi32.NewProc("StretchDIBits")
	mapStretchMode      = mapGdi32.NewProc("SetStretchBltMode")
	mapBrushOrigin      = mapGdi32.NewProc("SetBrushOrgEx")
	mapBitBlt           = mapGdi32.NewProc("BitBlt")
	mapSubclassCallback uintptr
)

func init() {
	mapSubclassCallback = windows.NewCallback(controllerMapWindow)
}

const (
	mapWMSize        = 0x0005
	mapWMPaint       = 0x000f
	mapWMErase       = 0x0014
	mapWMSetCursor   = 0x0020
	mapWMNCDestroy   = 0x0082
	mapWMMouseMove   = 0x0200
	mapWMLButtonUp   = 0x0202
	mapWMMouseLeave  = 0x02a3
	mapWMPrintClient = 0x0318
	mapWMClientHit   = 1
	mapIDCHand       = 32649
	mapTrackLeave    = 0x00000002
	mapSRCCopy       = 0x00cc0020
	mapHalftone      = 4
	mapSubclassID    = 1
	mapBackdrop      = 0x181312 // COLORREF for RGB #121318
)

type mapPaintState struct {
	dc                 uintptr
	erase              int32
	bounds             mapRect
	restore, incUpdate int32
	reserved           [32]byte
}

type mapMouseState struct {
	size, flags uint32
	hwnd        uintptr
	hoverTime   uint32
}

type mapBitmapInfo struct {
	size                  uint32
	width, height         int32
	planes, bitCount      uint16
	compression, dataSize uint32
	xPerMeter, yPerMeter  int32
	colors, important     uint32
}

func mapBitmapHeader(width, height int32) mapBitmapInfo {
	return mapBitmapInfo{size: 40, width: width, height: -height, planes: 1, bitCount: 32}
}

// A top-down DIB gives the painter direct access to the pixels of a GDI bitmap.
type mapBitmap struct {
	width, height int32
	dc, bmp, old  uintptr
	pixels        []byte
}

func newMapBitmap(paintDC uintptr, width, height int32) mapBitmap {
	if width <= 0 || height <= 0 {
		return mapBitmap{}
	}
	dc, _, _ := mapCreateDC.Call(paintDC)
	if dc == 0 {
		return mapBitmap{}
	}
	info := mapBitmapHeader(width, height)
	var pixels unsafe.Pointer
	bmp, _, _ := mapCreateDIB.Call(dc, uintptr(unsafe.Pointer(&info)), 0, uintptr(unsafe.Pointer(&pixels)), 0, 0)
	if bmp == 0 || pixels == nil {
		if bmp != 0 {
			mapDeleteObject.Call(bmp)
		}
		mapDeleteDC.Call(dc)
		return mapBitmap{}
	}
	old, _, _ := mapSelectObject.Call(dc, bmp)
	if old == 0 || old == ^uintptr(0) {
		mapDeleteObject.Call(bmp)
		mapDeleteDC.Call(dc)
		return mapBitmap{}
	}
	return mapBitmap{width, height, dc, bmp, old, unsafe.Slice((*byte)(pixels), int(width)*int(height)*4)}
}

func (b *mapBitmap) close() {
	if b.dc != 0 {
		mapSelectObject.Call(b.dc, b.old)
		mapDeleteObject.Call(b.bmp)
		mapDeleteDC.Call(b.dc)
		*b = mapBitmap{}
	}
}

var mapGdiFlush = mapGdi32.NewProc("GdiFlush")

// Resize the source once per view and canvas size. Neither the decoded PNG nor
// its conversion buffer is needed for subsequent paints.
func rasterizeMap(dc uintptr, width, height int32, encoded string) mapBitmap {
	return rasterizeSizes(dc, width, height, encoded, nil)
}

func rasterizeSizes(dc uintptr, width, height int32, encoded string, other *mapBitmap) mapBitmap {
	if b := rasterizeWIC(dc, width, height, encoded, other); b.dc != 0 {
		return b
	}
	if other != nil {
		other.close()
	}
	// Keep the portable path for unavailable codecs and other pixel formats.
	src, err := png.Decode(strings.NewReader(encoded))
	if err != nil {
		return mapBitmap{}
	}
	return rasterizeImage(dc, width, height, src)
}

// Consumes src and converts its pixels in place before native resampling.
func rasterizeImage(dc uintptr, width, height int32, src image.Image) mapBitmap {
	b := newMapBitmap(dc, width, height)
	if b.dc == 0 {
		return b
	}
	r := src.Bounds()
	var pixels []byte
	switch src := src.(type) {
	case *image.RGBA:
		pixels = convertMapPixels(src.Pix, r.Dx(), r.Dy(), src.Stride)
	case *image.NRGBA:
		pixels = convertMapPixels(src.Pix, r.Dx(), r.Dy(), src.Stride)
	default:
		pixels = make([]byte, r.Dx()*r.Dy()*4)
		for y := 0; y < r.Dy(); y++ {
			for x := 0; x < r.Dx(); x++ {
				red, green, blue, _ := src.At(r.Min.X+x, r.Min.Y+y).RGBA()
				i := (y*r.Dx() + x) * 4
				pixels[i], pixels[i+1], pixels[i+2] = byte(blue>>8), byte(green>>8), byte(red>>8)
			}
		}
	}
	b.stretchMapPixels(pixels, int32(r.Dx()), int32(r.Dy()))
	return b
}

func (b *mapBitmap) stretchMapPixels(pixels []byte, width, height int32) {
	info := mapBitmapHeader(width, height)
	mapStretchMode.Call(b.dc, mapHalftone)
	mapBrushOrigin.Call(b.dc, 0, 0, 0)
	lines, _, _ := mapStretchDIB.Call(b.dc, 0, 0, uintptr(b.width), uintptr(b.height), 0, 0,
		uintptr(width), uintptr(height), uintptr(unsafe.Pointer(&pixels[0])),
		uintptr(unsafe.Pointer(&info)), 0, mapSRCCopy)
	runtime.KeepAlive(pixels)
	if lines == 0 || lines == ^uintptr(0) {
		b.close()
	}
	mapGdiFlush.Call()
}

func convertMapPixels(pixels []byte, width, height, stride int) []byte {
	rowSize := width * 4
	if stride != rowSize {
		tight := make([]byte, rowSize*height)
		for y := 0; y < height; y++ {
			copy(tight[y*rowSize:][:rowSize], pixels[y*stride:][:rowSize])
		}
		pixels = tight
	}
	for i := 0; i < len(pixels); i += 4 {
		pixels[i], pixels[i+2] = pixels[i+2], pixels[i]
	}
	return pixels
}

type mapArtwork struct {
	mapBitmap
	coverage []uint8
}

type controllerMap struct {
	motion            photoMotion
	sticks            uint32
	hwnd, backdrop    uintptr
	onSelect          func(string)
	onTestPress       func(string)
	onTestRelease     func()
	testing, holding  bool
	style             *editorStyle
	labels            map[string]string
	hoverLabels       map[string]string
	controlMarks      map[string]controlMark
	idleSummary       [2]string
	rear, tracking    bool
	paired            bool
	shortcut          uint64
	suspended         bool
	selected, hovered string
	active            uint64
	position          uint64
	art               [2]mapArtwork
	stage, frame      mapBitmap
	alternate         mapBitmap
	alternatePhoto    mapRect
	frameValid        bool
	stagedSide        int
	stagedPhoto       mapRect
}

func newControllerMap(hwnd uintptr, selectPart func(string)) *controllerMap {
	if hwnd == 0 {
		return nil
	}
	m := &controllerMap{hwnd: hwnd, onSelect: selectPart}
	m.motion.enabled = clientAnimations()
	handle := cgo.NewHandle(m)
	ok, _, _ := mapSetSubclass.Call(hwnd, mapSubclassCallback, mapSubclassID, uintptr(handle))
	if ok == 0 {
		handle.Delete()
		return nil
	}
	m.backdrop, _, _ = mapCreateBrush.Call(mapBackdrop)
	return m
}

func (m *controllerMap) update(rear bool, selected string, mask, pos uint64, sticks uint32) {
	if m == nil || m.hwnd == 0 || m.suspended {
		return
	}
	if m.rear != rear || m.selected != selected {
		// Changing the editor layout moves both the photo and labels.
		// Don't keep a leader attached to the previous pointer target.
		m.hovered = ""
	}
	var visible uint64
	targets := frontTargets
	if rear {
		targets = rearTargets
	}
	for _, t := range targets {
		visible |= t.live
	}
	mask &= visible
	if rear {
		pos &= 0xffff00000000
		sticks = 0
	} else {
		pos &= 0xffffffff
	}
	m.updateMotion(rear, mask)
	moved := sticks != m.sticks || rear && m.position != pos
	m.sticks = sticks
	if m.rear != rear || m.selected != selected || m.active != mask {
		m.position = pos
		m.rear, m.selected, m.active = rear, selected, mask
		m.invalidate()
	} else if m.position != pos {
		// A finger or trigger moved inside an already highlighted control.
		// Keep the background, callouts and highlights intact.
		m.invalidatePositions(m.position, pos)
		m.position = pos
	}
	if moved && m.frameValid {
		m.invalidateMotion()
	}
}

func (m *controllerMap) invalidate() {
	m.frameValid = false
	if !m.suspended {
		mapInvalidate.Call(m.hwnd, 0, 0)
	}
}

// Keep the current, fully composited HD background for a quick restore.
// Source photos, outline masks and animation surfaces can all be rebuilt.
func (m *controllerMap) dropFrames() {
	mapGdiFlush.Call()
	m.frame.close()
	m.alternate.close()
	m.alternatePhoto = mapRect{}
	m.frameValid = false
	m.motion.patch = [2]photoPatch{}
	m.motion.dirty = false
	for i := range m.art {
		m.art[i].close()
		m.art[i].coverage = nil
	}
}

func (m *controllerMap) clientPhoto() (mapRect, mapRect) {
	var client mapRect
	mapClientRect.Call(m.hwnd, uintptr(unsafe.Pointer(&client)))
	return client, m.photoIn(client)
}

func (m *controllerMap) photoIn(client mapRect) mapRect {
	// Leave a consistent gutter around the grips when the editor opens.
	h := client.height() * 91 / 100
	if m.paired {
		// The shell occupies 71% of the HD source. Keep hands and keycaps
		// clear of it even in the narrower view beside the editor.
		h = min(client.height()-m.style.px(212), (client.width()-m.style.px(34))*artHeight*100/(artWidth*71))
	}
	w := h * artWidth / artHeight
	if w <= 0 || h <= 0 {
		return mapRect{}
	}
	left, top := (client.width()-w)/2, (client.height()-h)/2
	if m.paired {
		top += m.style.px(16)
	}
	return mapRect{left, top, left + w, top + h}
}

func (m *controllerMap) targets() []mapTarget {
	if m.rear {
		return rearTargets
	}
	return frontTargets
}

func (m *controllerMap) partAt(x, y int32) string {
	if id := m.calloutAt(x, y); id != "" {
		return id
	}
	_, photo := m.clientPhoto()
	if x < photo.left || x >= photo.right || y < photo.top || y >= photo.bottom {
		return ""
	}
	return m.photoPartAt(float64(x-photo.left)*artWidth/float64(photo.width()),
		float64(y-photo.top)*artHeight/float64(photo.height()))
}

func (m *controllerMap) setHover(part string) {
	if part != m.hovered {
		m.hovered = part
		m.invalidate()
	}
}

func controllerMapWindow(hwnd, msg, wParam, lParam, _ uintptr, ref uintptr) uintptr {
	handle := cgo.Handle(ref)
	m := handle.Value().(*controllerMap)
	switch msg {
	case 0x0113: // WM_TIMER
		if wParam == motionTimer {
			m.advanceMotion()
			return 0
		}
	case mapWMPaint:
		var state mapPaintState
		dc, _, _ := mapBeginPaint.Call(hwnd, uintptr(unsafe.Pointer(&state)))
		if dc != 0 {
			m.paint(dc)
		}
		mapEndPaint.Call(hwnd, uintptr(unsafe.Pointer(&state)))
		return 0
	case mapWMPrintClient:
		if wParam != 0 {
			m.paint(wParam)
		}
		return 0
	case mapWMErase:
		return 1
	case mapWMSize:
		m.invalidate()
	case mapWMSetCursor:
		if uint16(lParam) == mapWMClientHit {
			var pt struct{ x, y int32 }
			mapGetCursorPos.Call(uintptr(unsafe.Pointer(&pt)))
			mapScreenToClient.Call(hwnd, uintptr(unsafe.Pointer(&pt)))
			if m.partAt(pt.x, pt.y) != "" {
				cursor, _, _ := mapLoadCursor.Call(0, mapIDCHand)
				mapSetCursor.Call(cursor)
				return 1
			}
		}
	case mapWMMouseMove:
		if !m.tracking {
			track := mapMouseState{flags: mapTrackLeave, hwnd: hwnd}
			track.size = uint32(unsafe.Sizeof(track))
			ok, _, _ := mapTrackMouse.Call(uintptr(unsafe.Pointer(&track)))
			m.tracking = ok != 0
		}
		m.setHover(m.partAt(int32(int16(lParam)), int32(int16(lParam>>16))))
		return 0
	case mapWMMouseLeave:
		m.tracking = false
		m.setHover("")
		return 0
	case 0x201: // WM_LBUTTONDOWN
		if m.testing {
			if part := m.partAt(int32(int16(lParam)), int32(int16(lParam>>16))); part != "" {
				sliderCapture.Call(hwnd)
				m.holding = true
				m.onTestPress(part)
			}
			return 0
		}
	case 0x1f, 0x215: // WM_CANCELMODE, WM_CAPTURECHANGED
		if m.holding {
			m.holding = false
			m.onTestRelease()
		}
	case mapWMLButtonUp:
		if m.testing || m.holding {
			m.releaseTestPress()
			return 0
		}
		if part := m.partAt(int32(int16(lParam)), int32(int16(lParam>>16))); part != "" && m.onSelect != nil {
			m.onSelect(part)
		}
		return 0
	case mapWMNCDestroy:
		mapRemoveSubclass.Call(hwnd, mapSubclassCallback, mapSubclassID)
		m.stopMotion()
		m.hwnd = 0
		m.dropFrames()
		m.stage.close()
		if m.backdrop != 0 {
			mapDeleteObject.Call(m.backdrop)
		}
		handle.Delete()
	}
	result, _, _ := mapDefSubclass.Call(hwnd, msg, wParam, lParam)
	return result
}

func (m *controllerMap) releaseTestPress() {
	if m != nil && m.holding {
		m.holding = false
		if h, _, _ := user32.NewProc("GetCapture").Call(); h == m.hwnd {
			sliderRelease.Call()
		}
		m.onTestRelease()
	}
}

func (m *controllerMap) paint(dc uintptr) {
	if m.suspended {
		return
	}
	client, photo := m.clientPhoto()
	m.paintPhoto(dc, client, photo)
}

// Both has exactly two sizes at one display scale. Retain only the
// neutral image of the other size while editing, so opening and closing
// the mapping panel doesn't repeatedly decompress the full HD sources.
func (m *controllerMap) swapStage(client, photo mapRect) {
	if !m.paired || m.stage.width == client.width() && m.stage.height == client.height() {
		return
	}
	if m.stage.height != client.height() || m.stagedPhoto.width() == 0 {
		m.alternate.close()
		return
	}
	if m.alternate.width != client.width() || m.alternate.height != client.height() || m.alternatePhoto != photo {
		m.alternate.close()
		m.alternatePhoto = mapRect{}
	}
	m.stage, m.alternate = m.alternate, m.stage
	m.stagedPhoto, m.alternatePhoto = m.alternatePhoto, m.stagedPhoto
	m.frameValid = false
}

// In Both view the first click shrinks each picture to make room for the
// editor. Scale both sizes from the same HD pixels before releasing them.
// The smaller neutral stage uses the existing two-size cache, which is
// discarded when minimizing or changing display scale.
func (m *controllerMap) rasterizePhoto(dc uintptr, w, h int32, encoded string, client mapRect) mapBitmap {
	if !m.paired || m.alternate.dc != 0 || m.style == nil || m.style.layout.width == 0 {
		return rasterizeMap(dc, w, h, encoded)
	}
	const half = editorPanel / 2
	x := int32(0)
	if m.rear {
		x = half
	}
	// Match place's independently rounded left and right edges.
	width := m.style.horizontal(x+half) - m.style.horizontal(x)
	if width <= 0 || width >= client.width() {
		return rasterizeMap(dc, w, h, encoded)
	}
	photo := m.photoIn(mapRect{right: width, bottom: client.height()})
	art := mapArtwork{mapBitmap: newMapBitmap(dc, photo.width(), photo.height())}
	defer art.close()
	base := rasterizeSizes(dc, w, h, encoded, &art.mapBitmap)
	if base.dc != 0 && art.dc != 0 {
		m.alternate = newMapBitmap(dc, width, client.height())
		if m.alternate.dc != 0 {
			art.coverage = outlineCoverage(photo.width(), photo.height(), m.rear)
			mapGdiFlush.Call()
			m.alternate.drawStage(&art, photo)
			m.alternatePhoto = photo
		}
	}
	return base
}

func (m *controllerMap) paintPhoto(dc uintptr, client, photo mapRect) {
	w, h := photo.width(), photo.height()
	if w <= 0 || h <= 0 {
		return
	}
	side, encoded := 0, controllerFrontPNG
	if m.rear {
		side, encoded = 1, controllerRearPNG
	}
	clientWidth, clientHeight := client.width(), client.height()
	m.swapStage(client, photo)
	stageResized := m.stage.width != clientWidth || m.stage.height != clientHeight
	if stageResized || m.stagedSide != side || m.stagedPhoto != photo {
		base := &m.art[side]
		if base.width != w || base.height != h {
			base.close()
			base.mapBitmap = m.rasterizePhoto(dc, w, h, encoded, client)
			if base.dc != 0 {
				base.coverage = outlineCoverage(w, h, m.rear)
			}
		}
		if stageResized {
			m.stage.close()
			m.stage = newMapBitmap(dc, clientWidth, clientHeight)
		}
		if base.dc == 0 || m.stage.dc == 0 {
			m.stagedPhoto = mapRect{}
			mapFillRect.Call(dc, uintptr(unsafe.Pointer(&client)), m.backdrop)
			return
		}
		mapGdiFlush.Call()
		m.stage.drawStage(base, photo)
		if m.paired {
			// Each side has its own neutral stage. There is no need to
			// retain a second copy of the scaled photo or its alpha mask.
			base.close()
			base.coverage = nil
		}
		m.frameValid = false
		m.stagedSide, m.stagedPhoto = side, photo
	}
	// Draw the labels and highlights offscreen so input changes cannot flash
	// a frame with the connectors missing.
	if m.frame.width != clientWidth || m.frame.height != clientHeight {
		m.frame.close()
		m.frame = newMapBitmap(dc, clientWidth, clientHeight)
		m.frameValid = false
	}
	if m.frame.dc == 0 {
		mapBitBlt.Call(dc, 0, 0, uintptr(clientWidth), uintptr(clientHeight), m.stage.dc, 0, 0, mapSRCCopy)
		m.drawCallouts(dc, client, photo)
		m.drawPositions(dc, photo)
		return
	}
	if !m.frameValid {
		mapGdiFlush.Call()
		copy(m.frame.pixels, m.stage.pixels)
		m.paintButtons(photo)
		m.drawCallouts(m.frame.dc, client, photo)
		mapGdiFlush.Call()
		m.paintAnalog(photo, true)
		m.frameValid = true
	} else if m.motion.dirty {
		mapGdiFlush.Call()
		m.paintAnalog(photo, false)
	}
	// BeginPaint clips the blit and the dynamic markers to the dirty region.
	mapBitBlt.Call(dc, 0, 0, uintptr(clientWidth), uintptr(clientHeight), m.frame.dc, 0, 0, mapSRCCopy)
	m.drawPositions(dc, photo)
}

type markColor struct{ b, g, r float64 }

var (
	markOrange = markColor{97, 113, 255}  // #FF7161
	markMint   = markColor{188, 231, 104} // #68E7BC
	markWhite  = markColor{248, 242, 237}
	markShadow = markColor{22, 16, 11}
)

func blendMark(pixel []byte, color markColor, alpha float64) {
	keep := 1 - alpha
	pixel[0] = byte(float64(pixel[0])*keep + color.b*alpha + .5)
	pixel[1] = byte(float64(pixel[1])*keep + color.g*alpha + .5)
	pixel[2] = byte(float64(pixel[2])*keep + color.r*alpha + .5)
}
