package standalone

/*
#cgo LDFLAGS: -ld2d1 -ldwrite -lgdi32 -luuid
#include "ink_windows.h"
*/
import "C"

import "unsafe"

func inkStart()        { C.ink_start() }
func inkStop()         { C.ink_stop() }
func inkClearFormats() { C.ink_clear_formats() }

// The editor uses physical pixels. Both paint and measurement take the
// same UTF-16 range, excluding the Win32 string terminator.
func inkText(dc, face uintptr, r editorRect, text []uint16, color editorColor, flags uintptr) int32 {
	if len(text) == 0 {
		return 0
	}
	return int32(C.ink_text(C.uintptr_t(dc), C.uintptr_t(face), (*C.RECT)(unsafe.Pointer(&r)),
		(*C.WCHAR)(unsafe.Pointer(&text[0])), C.UINT32(len(text)), C.COLORREF(color), C.UINT(flags)))
}

func (s *editorStyle) inkBox(dc uintptr, r editorRect, fill, border editorColor, radius int32) bool {
	p := s.palette
	lit := s.dark && radius >= s.px(6) && (fill == p.field && border != fill || fill == p.hover || fill == p.accent || fill == p.tab)
	return C.ink_box(C.uintptr_t(dc), (*C.RECT)(unsafe.Pointer(&r)), C.COLORREF(fill),
		C.COLORREF(border), C.float(radius), C.float(max(1, s.px(1))), C.BOOL(truth(lit))) != 0
}
