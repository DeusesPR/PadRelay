//go:build windows && cgo && padrelay_usb

// Optional GPL-3.0-or-later Windows Xbox 360 output bridge C ABI exports.
// Based on SISR and VIIPER (copyright 2025-2026 Peter Repukat / Alia5)
// and PadRelay modifications (copyright 2026 PadRelay contributors).

package main

/*
#include <stddef.h>
#include <stdint.h>
*/
import "C"

import (
	"errors"
	"unicode/utf8"
	"unsafe"
)

func init() { patchedUSB = true }

func writeCErr(buf *C.char, cap C.size_t, err error) {
	if buf == nil || cap == 0 || err == nil {
		return
	}
	msg := err.Error()
	limit := int(cap) - 1
	if len(msg) > limit {
		msg = msg[:limit]
		for len(msg) > 0 && !utf8.ValidString(msg) {
			msg = msg[:len(msg)-1]
		}
	}
	dst := unsafe.Slice((*byte)(unsafe.Pointer(buf)), int(cap))
	copy(dst, msg)
	dst[len(msg)] = 0
}

//export padrelay_bridge_abi_version
func padrelay_bridge_abi_version() C.uint32_t {
	return C.uint32_t(bridgeABIVersion)
}

//export padrelay_bridge_open
func padrelay_bridge_open(slot C.uint32_t, outHandle *C.uint64_t, errBuf *C.char, errCap C.size_t) C.int32_t {
	if outHandle == nil {
		writeCErr(errBuf, errCap, errors.New("out_handle pointer is null"))
		return C.int32_t(rcInvalidArg)
	}
	*outHandle = 0
	handle, code, err := defaultBridge.Open(uint32(slot))
	if err != nil {
		writeCErr(errBuf, errCap, err)
		return C.int32_t(code)
	}
	*outHandle = C.uint64_t(handle)
	return C.int32_t(rcOK)
}

//export padrelay_bridge_submit
func padrelay_bridge_submit(handle C.uint64_t, buttons C.uint64_t, axes *C.int16_t, errBuf *C.char, errCap C.size_t) C.int32_t {
	if axes == nil {
		writeCErr(errBuf, errCap, errors.New("axes pointer is null"))
		return C.int32_t(rcInvalidArg)
	}
	raw := unsafe.Slice((*int16)(unsafe.Pointer(axes)), 6)
	var arr [6]int16
	copy(arr[:], raw)
	code, err := defaultBridge.Submit(uint64(handle), uint64(buttons), arr)
	if err != nil {
		writeCErr(errBuf, errCap, err)
		return C.int32_t(code)
	}
	return C.int32_t(rcOK)
}

//export padrelay_bridge_feedback
func padrelay_bridge_feedback(handle C.uint64_t, outLow *C.uint16_t, outHigh *C.uint16_t) C.int32_t {
	if outLow == nil || outHigh == nil {
		return C.int32_t(fbInvalid)
	}
	low, high, status := defaultBridge.Feedback(uint64(handle))
	if status == fbReady {
		*outLow = C.uint16_t(low)
		*outHigh = C.uint16_t(high)
	} else {
		*outLow = 0
		*outHigh = 0
	}
	return C.int32_t(status)
}

//export padrelay_bridge_close
func padrelay_bridge_close(handle C.uint64_t) C.int32_t {
	return C.int32_t(defaultBridge.Close(uint64(handle)))
}

//export padrelay_bridge_shutdown
func padrelay_bridge_shutdown() {
	defaultBridge.Shutdown()
}

func main() {}
