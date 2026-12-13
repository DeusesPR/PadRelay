package standalone

/*
#cgo LDFLAGS: -lole32 -lwindowscodecs
#define COBJMACROS
#include <windows.h>
#include <wincodec.h>
#include <stdlib.h>
#include <limits.h>

// Keep COM and the borrowed read-only PNG stream inside one native call.
// A thread already initialized in another apartment can use its own.
static BYTE *controller_png(BYTE *png, UINT len, UINT *w, UINT *h) {
	HRESULT init = CoInitializeEx(NULL, COINIT_APARTMENTTHREADED);
	if (FAILED(init) && init != RPC_E_CHANGED_MODE) return NULL;

	IWICImagingFactory *factory = NULL;
	IWICStream *stream = NULL;
	IWICBitmapDecoder *decoder = NULL;
	IWICBitmapFrameDecode *frame = NULL;
	WICPixelFormatGUID format;
	BYTE *pixels = NULL;
	if (FAILED(CoCreateInstance(&CLSID_WICImagingFactory, NULL, CLSCTX_INPROC_SERVER,
			&IID_IWICImagingFactory, (void **)&factory)) ||
		FAILED(IWICImagingFactory_CreateStream(factory, &stream)) ||
		FAILED(IWICStream_InitializeFromMemory(stream, png, len)) ||
		FAILED(CoCreateInstance(&CLSID_WICPngDecoder, NULL, CLSCTX_INPROC_SERVER,
			&IID_IWICBitmapDecoder, (void **)&decoder)) ||
		FAILED(IWICBitmapDecoder_Initialize(decoder, (IStream *)stream, WICDecodeMetadataCacheOnDemand)) ||
		FAILED(IWICBitmapDecoder_GetFrame(decoder, 0, &frame)))
		goto done;

	// Accept only the straight BGRA layout used by the existing GDI resampler.
	if (FAILED(IWICBitmapFrameDecode_GetPixelFormat(frame, &format)) ||
		!IsEqualGUID(&format, &GUID_WICPixelFormat32bppBGRA) ||
		FAILED(IWICBitmapFrameDecode_GetSize(frame, w, h)) ||
		!*w || !*h || *w > INT_MAX / 4 / *h)
		goto done;

	UINT size = *w * *h * 4;
	pixels = malloc(size);
	if (pixels && FAILED(IWICBitmapFrameDecode_CopyPixels(frame, NULL, *w * 4, size, pixels))) {
		free(pixels);
		pixels = NULL;
	}
done:
	if (frame) IWICBitmapFrameDecode_Release(frame);
	if (decoder) IWICBitmapDecoder_Release(decoder);
	if (stream) IWICStream_Release(stream);
	if (factory) IWICImagingFactory_Release(factory);
	if (SUCCEEDED(init)) CoUninitialize();
	return pixels;
}
*/
import "C"

import "unsafe"

func rasterizeWIC(dc uintptr, width, height int32, encoded string, other *mapBitmap) mapBitmap {
	size := C.UINT(len(encoded))
	if size == 0 || int(size) != len(encoded) {
		return mapBitmap{}
	}
	var w, h C.UINT
	data := (*C.BYTE)(unsafe.Pointer(unsafe.StringData(encoded)))
	pixels := C.controller_png(data, size, &w, &h)
	if pixels == nil {
		return mapBitmap{}
	}
	defer C.free(unsafe.Pointer(pixels))
	b := newMapBitmap(dc, width, height)
	if b.dc != 0 {
		src := unsafe.Slice((*byte)(unsafe.Pointer(pixels)), int(w)*int(h)*4)
		b.stretchMapPixels(src, int32(w), int32(h))
		if b.dc != 0 && other != nil && other.dc != 0 {
			other.stretchMapPixels(src, int32(w), int32(h))
		}
	}
	return b
}
