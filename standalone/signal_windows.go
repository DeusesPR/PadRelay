package standalone

/*
#include <windows.h>
#include <stdint.h>

// Drain only the selected puck's vendor collection. The input driver has a
// separate handle. Stay in one blocking native call for high-rate input and
// return to Go for a status packet, expiry or cancellation.
static int next_puck_status(uintptr_t handle, uintptr_t stop, uintptr_t ready, unsigned char *out) {
 HANDLE device=(HANDLE)handle;
 HANDLE events[2]={(HANDLE)stop,(HANDLE)ready};
 ULONGLONG deadline=GetTickCount64()+6500;
 for(;;){
  if(WaitForSingleObject(events[0],0)==WAIT_OBJECT_0)return -1;
  ULONGLONG now=GetTickCount64();
  if(now>=deadline)return 0;
  OVERLAPPED ov={0};
  ov.hEvent=events[1];
  DWORD count=0;
  unsigned char packet[256];
  if(!ReadFile(device,packet,sizeof(packet),&count,&ov)){
   if(GetLastError()!=ERROR_IO_PENDING)return -1;
   DWORD result=WaitForMultipleObjects(2,events,FALSE,(DWORD)(deadline-now));
   if(result!=WAIT_OBJECT_0+1){
    CancelIoEx(device,&ov);
    GetOverlappedResult(device,&ov,&count,TRUE);
    return result==WAIT_TIMEOUT?0:-1;
   }
   if(!GetOverlappedResult(device,&ov,&count,FALSE))return -1;
  }
  if(count==0)return -1;
  if(packet[0]==0x7b && count>=13){
   memcpy(out,packet,13);
   return 1;
  }
 }
}
*/
import "C"

import (
	"fmt"
	"strings"
	"sync/atomic"
	"unsafe"

	"golang.org/x/sys/windows"
	"padrelay.local/padrelay/sdl"
)

// The 12-byte status payload follows the leading 0x7B report ID. Windows
// pads shorter input reports to the collection's maximum report size.
func puckRSSI(report []byte) (int, bool) {
	if len(report) < 13 || report[0] != 0x7b {
		return 0, false
	}
	dbm := int(int8(report[9]))
	return dbm, dbm < 0 && dbm > -128
}
func puckCollection(path string) bool {
	p := strings.ToLower(path)
	if !strings.HasPrefix(p, "\\\\?\\hid#vid_28de&pid_1304&mi_") {
		return false
	}
	_, suffix, _ := strings.Cut(p, "&mi_")
	return len(suffix) > 9 && suffix[0] == '0' && suffix[1] >= '2' && suffix[1] <= '5' && strings.HasPrefix(suffix[2:], "&col03#")
}

const wmSignal = 0x8000 + 53

type signalMeter struct {
	product   uint16
	threshold int
	battery   atomic.Pointer[batteryReading]
	dbm       atomic.Int32
	stop      windows.Handle
	done      chan struct{}
}

// Publish one immutable snapshot, so a paint cannot combine the percentage
// from one packet with the charging state from another.
func (m *signalMeter) setBattery(r batteryReading) { m.battery.Store(&r) }

var editorMeter atomic.Pointer[signalMeter]

func updateSignal() {
	if h := liveEditor.Load(); h != 0 {
		postMessage.Call(h, wmSignal, 0, 0)
	}
}
func (s *session) startLive(pad *sdl.Gamepad) {
	s.stopMeter()
	editorDevice.Store(s.device)
	m := &signalMeter{product: pad.Product(), threshold: s.profiles.BatteryAlert}
	m.setBattery(s.battery.reading)
	editorMeter.Store(m)
	s.meter = m
	s.live.start(pad)
	updateSignal()
	if m.product != 0x1304 {
		return
	}
	path := pad.Path()
	if !puckCollection(path) {
		return
	}
	stop, err := windows.CreateEvent(nil, 1, 0, nil)
	if err != nil {
		return
	}
	m.stop = stop
	m.done = make(chan struct{})
	go m.read(path)
}
func (s *session) stopMeter() {
	editorDevice.CompareAndSwap(s.device, nil)
	m := s.meter
	if m == nil {
		return
	}
	s.meter = nil
	editorMeter.CompareAndSwap(m, nil)
	if m.stop != 0 {
		windows.SetEvent(m.stop)
		<-m.done
		windows.CloseHandle(m.stop)
	}
	updateSignal()
}
func (m *signalMeter) read(path string) {
	defer close(m.done)
	defer func() { m.dbm.Store(0); updateSignal() }()
	name, err := windows.UTF16PtrFromString(path)
	if err != nil {
		return
	}
	h, err := windows.CreateFile(name, windows.GENERIC_READ, windows.FILE_SHARE_READ|windows.FILE_SHARE_WRITE, nil, windows.OPEN_EXISTING, windows.FILE_FLAG_OVERLAPPED, 0)
	if err != nil {
		return
	}
	defer windows.CloseHandle(h)
	ready, err := windows.CreateEvent(nil, 1, 0, nil)
	if err != nil {
		return
	}
	defer windows.CloseHandle(ready)
	var packet [13]byte
	for {
		status := C.next_puck_status(C.uintptr_t(h), C.uintptr_t(m.stop), C.uintptr_t(ready), (*C.uchar)(unsafe.Pointer(&packet[0])))
		if status < 0 {
			return
		}
		dbm, valid := puckRSSI(packet[:])
		if status == 0 || !valid {
			dbm = 0
		}
		if m.dbm.Swap(int32(dbm)) != int32(dbm) {
			updateSignal()
		}
	}
}

// These are visual bands only. The label shows the actual signed reading.
func signalBars(dbm int32) int {
	switch {
	case dbm >= 0 || dbm <= -128:
		return 0
	case dbm >= -50:
		return 4
	case dbm >= -65:
		return 3
	case dbm >= -80:
		return 2
	default:
		return 1
	}
}
func (r batteryReading) labels() (string, string) {
	switch r.state {
	case sdl.PowerStateCharged:
		return "Battery", "Full"
	case sdl.PowerStateNoBattery:
		return "Battery", "None"
	case sdl.PowerStateCharging:
		if r.percent < 0 {
			return "Battery", "Charging"
		}
		return "Charging", fmt.Sprintf("%d%%", r.percent)
	case sdl.PowerStateOnBattery:
		if r.percent >= 0 {
			return "Battery", fmt.Sprintf("%d%%", r.percent)
		}
	}
	return "Battery", "Unknown"
}

func (s *editorStyle) meterText(dc uintptr, r editorRect, title, value string, color editorColor, align uintptr) {
	mid := (r.top + r.bottom) / 2
	line := s.px(17)
	textAt(dc, s.caption, editorRect{r.left, mid - line, r.right, mid}, s.palette.secondary, title, align)
	textAt(dc, s.small, editorRect{r.left, mid, r.right, mid + line}, color, value, align)
}

func (s *editorStyle) paintSignal(item *editorItem) {
	r, dc, p := item.rect, item.dc, s.palette
	s.fill(dc, p.frame, r)
	m := editorMeter.Load()
	if m == nil {
		textAt(dc, s.small, r, p.secondary, "No controller", 1)
		return
	}
	mid, split := (r.top+r.bottom)/2, (r.left+r.right)/2
	left := r
	left.right = split - s.px(2)
	switch m.product {
	case 0x1302:
		s.meterText(dc, left, "Controller", "USB cable", p.text, 1)
	case 0x1303:
		s.meterText(dc, left, "Controller", "Bluetooth", p.text, 1)
	case 0x1304:
		dbm := m.dbm.Load()
		n := signalBars(dbm)
		label, color := "No reading", p.secondary
		if n > 0 {
			label, color = fmt.Sprintf("%d dBm", dbm), p.text
		}
		for i := range 4 {
			x := r.left + s.px(4+int32(i)*6)
			c := p.hover
			if n > i {
				c = p.live
				if n == 1 {
					c = p.accent
				}
			}
			s.rounded(dc, editorRect{x, mid - s.px(int32(i)*4) + s.px(3), x + s.px(4), mid + s.px(8)}, c, c, s.px(2))
		}
		left.left += s.px(33)
		s.meterText(dc, left, "Puck", label, color, 0)
	}
	s.fill(dc, p.line, editorRect{split, mid - s.px(13), split + max(1, s.px(1)), mid + s.px(13)})
	level := batteryReading{}
	if reading := m.battery.Load(); reading != nil {
		level = *reading
	}
	amount, fill, color := level.percent, p.live, p.text
	switch level.state {
	case sdl.PowerStateCharged:
		amount = 100
	case sdl.PowerStateCharging:
		color = p.live
	case sdl.PowerStateOnBattery:
		if m.product != 0x1302 && level.low(m.threshold) {
			fill, color = p.accent, p.accent
		}
	default:
		amount, color = -1, p.secondary
	}
	body := editorRect{split + s.px(10), mid - s.px(7), split + s.px(33), mid + s.px(7)}
	s.rounded(dc, body, p.frame, p.secondary, s.px(3))
	s.fill(dc, p.secondary, editorRect{body.right, mid - s.px(3), body.right + s.px(2), mid + s.px(3)})
	if amount > 0 {
		bar := body.inset(s.px(3))
		bar.right = bar.left + max(1, (bar.right-bar.left)*int32(amount)/100)
		s.fill(dc, fill, bar)
	}
	r.left = body.right + s.px(9)
	title, value := level.labels()
	s.meterText(dc, r, title, value, color, 0)
}
