// DirectWrite and Direct2D live on the owning window's locked thread.
// Native controls keep their focus, input, access keys and accessibility.
#define COBJMACROS
#include <windows.h>
#include <initguid.h>
#include <d2d1.h>
#include <dwrite.h>
#include "ink_windows.h"
#include <math.h>

typedef struct {
    HFONT font;
    IDWriteTextFormat *format;
} Face;

static _Thread_local struct {
    unsigned users;
    IDWriteFactory *text;
    ID2D1Factory *draw;
    ID2D1DCRenderTarget *target;
    ID2D1SolidColorBrush *brush;
    ID2D1LinearGradientBrush *light;
    HDC layer, dest;
    HBITMAP bitmap, previous;
    LONG width, height;
    RECT bounds;
    Face faces[32];
} ink;

static D2D1_COLOR_F rgb(COLORREF color) {
    return (D2D1_COLOR_F){GetRValue(color) / 255.f, GetGValue(color) / 255.f, GetBValue(color) / 255.f, 1};
}

void ink_start(void) {
    if (ink.users++ != 0)
        return;
    DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED, &IID_IDWriteFactory, (IUnknown **)&ink.text);
    D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, &IID_ID2D1Factory, NULL, (void **)&ink.draw);
}

static void discard_target(void) {
    if (ink.light)
        ID2D1LinearGradientBrush_Release(ink.light);
    ink.light = NULL;
    if (ink.brush)
        ID2D1SolidColorBrush_Release(ink.brush);
    if (ink.target)
        ID2D1DCRenderTarget_Release(ink.target);
    ink.brush = NULL;
    ink.target = NULL;
    if (ink.layer) {
        SelectObject(ink.layer, ink.previous);
        DeleteObject(ink.bitmap);
        DeleteDC(ink.layer);
        ink.layer = NULL;
    }
}

void ink_clear_formats(void) {
    for (size_t i = 0; i < ARRAYSIZE(ink.faces); ++i) {
        if (ink.faces[i].format)
            IDWriteTextFormat_Release(ink.faces[i].format);
        ink.faces[i] = (Face){0};
    }
}

void ink_stop(void) {
    if (ink.users == 0 || --ink.users != 0)
        return;
    discard_target();
    ink_clear_formats();
    if (ink.text)
        IDWriteFactory_Release(ink.text);
    if (ink.draw)
        ID2D1Factory_Release(ink.draw);
    ink.text = NULL;
    ink.draw = NULL;
}

static IDWriteTextFormat *format_for(HFONT font) {
    if (!font || !ink.text)
        return NULL;
    Face *face = NULL;
    for (size_t i = 0; i < ARRAYSIZE(ink.faces); ++i) {
        if (ink.faces[i].font == font)
            return ink.faces[i].format;
        if (!ink.faces[i].font) {
            face = &ink.faces[i];
            break;
        }
    }
    LOGFONTW f;
    if (!face || !GetObjectW(font, sizeof(f), &f))
        return NULL;
    HRESULT hr = IDWriteFactory_CreateTextFormat(ink.text, f.lfFaceName, NULL, f.lfWeight,
                                                 DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL,
                                                 (FLOAT)abs(f.lfHeight), L"en-US", &face->format);
    if (FAILED(hr))
        return NULL;
    face->font = font;
    IDWriteInlineObject *ellipsis = NULL;
    if (SUCCEEDED(IDWriteFactory_CreateEllipsisTrimmingSign(ink.text, face->format, &ellipsis))) {
        DWRITE_TRIMMING trim = {DWRITE_TRIMMING_GRANULARITY_CHARACTER, 0, 0};
        IDWriteTextFormat_SetTrimming(face->format, &trim, ellipsis);
        IDWriteInlineObject_Release(ellipsis);
    }
    return face->format;
}

static BOOL begin_ink(HDC dc, const RECT *r) {
    if (!ink.draw || !dc || r->right <= r->left || r->bottom <= r->top)
        return FALSE;
    if (!ink.target) {
        D2D1_RENDER_TARGET_PROPERTIES props = {D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                                               {DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED},
                                               96.f,
                                               96.f,
                                               D2D1_RENDER_TARGET_USAGE_NONE,
                                               D2D1_FEATURE_LEVEL_DEFAULT};
        if (FAILED(ID2D1Factory_CreateDCRenderTarget(ink.draw, &props, &ink.target)))
            return FALSE;
        ID2D1DCRenderTarget_SetTextAntialiasMode(ink.target, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        D2D1_COLOR_F white = {1, 1, 1, 1};
        if (FAILED(ID2D1DCRenderTarget_CreateSolidColorBrush(ink.target, &white, NULL, &ink.brush))) {
            discard_target();
            return FALSE;
        }
    }
    // BindDC replaces all pixels, including transparent ones. Keep a
    // grow-only scratch DIB so each draw blends over the existing surface.
    LONG w = r->right - r->left, h = r->bottom - r->top;
    if (!ink.layer || ink.width < w || ink.height < h) {
        LONG width = max(w, ink.width), height = max(h, ink.height);
        BITMAPINFO info = {0};
        info.bmiHeader = (BITMAPINFOHEADER){sizeof(BITMAPINFOHEADER), width, -height, 1, 32, BI_RGB};
        void *bits;
        HBITMAP bitmap = CreateDIBSection(NULL, &info, DIB_RGB_COLORS, &bits, NULL, 0);
        if (!bitmap)
            return FALSE;
        if (!ink.layer)
            ink.layer = CreateCompatibleDC(NULL);
        if (!ink.layer) {
            DeleteObject(bitmap);
            return FALSE;
        }
        HBITMAP old = SelectObject(ink.layer, bitmap);
        if (ink.bitmap)
            DeleteObject(old);
        else
            ink.previous = old;
        ink.bitmap = bitmap;
        ink.width = width;
        ink.height = height;
    }
    RECT local = {0, 0, w, h};
    if (FAILED(ID2D1DCRenderTarget_BindDC(ink.target, ink.layer, &local)))
        return FALSE;
    ink.dest = dc;
    ink.bounds = *r;
    ID2D1DCRenderTarget_BeginDraw(ink.target);
    D2D1_COLOR_F transparent = {0};
    ID2D1DCRenderTarget_Clear(ink.target, &transparent);
    return TRUE;
}

static BOOL end_ink(void) {
    HRESULT hr = ID2D1DCRenderTarget_EndDraw(ink.target, NULL, NULL);
    if (FAILED(hr)) {
        discard_target();
        return FALSE;
    }
    RECT r = ink.bounds;
    LONG w = r.right - r.left, h = r.bottom - r.top;
    return GdiAlphaBlend(ink.dest, r.left, r.top, w, h, ink.layer, 0, 0, w, h,
                         (BLENDFUNCTION){AC_SRC_OVER, 0, 255, AC_SRC_ALPHA});
}

// DT_CALCRECT returns the same natural glyph metrics used for painting.
// This keeps icons and captions as a unit even at fractional scaling.
int ink_text(uintptr_t dc, uintptr_t font, const RECT *r, const WCHAR *str, UINT32 length, COLORREF color,
             UINT flags) {
    IDWriteTextFormat *fmt = format_for((HFONT)font);
    if (!fmt || !length)
        return -1;
    BOOL wrap = (flags & DT_WORDBREAK) != 0, measure = (flags & DT_CALCRECT) != 0;
    FLOAT w = r->right - r->left, h = r->bottom - r->top;
    if (measure) {
        h = 32768;
        if (!wrap)
            w = 32768;
    }
    if (w <= 0 || h <= 0)
        return -1;
    IDWriteTextFormat_SetWordWrapping(fmt, wrap ? DWRITE_WORD_WRAPPING_WRAP : DWRITE_WORD_WRAPPING_NO_WRAP);
    IDWriteTextFormat_SetTextAlignment(fmt, (flags & DT_CENTER)  ? DWRITE_TEXT_ALIGNMENT_CENTER
                                            : (flags & DT_RIGHT) ? DWRITE_TEXT_ALIGNMENT_TRAILING
                                                                 : DWRITE_TEXT_ALIGNMENT_LEADING);
    IDWriteTextFormat_SetParagraphAlignment(fmt, (flags & DT_VCENTER) ? DWRITE_PARAGRAPH_ALIGNMENT_CENTER
                                                                      : DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
    IDWriteTextLayout *layout = NULL;
    if (FAILED(IDWriteFactory_CreateTextLayout(ink.text, str, length, fmt, w, h, &layout)))
        return -1;
    DWRITE_TEXT_METRICS metrics = {0};
    HRESULT hr = IDWriteTextLayout_GetMetrics(layout, &metrics);
    int result = -1;
    if (SUCCEEDED(hr)) {
        int extent = (int)ceilf(wrap ? metrics.height : metrics.widthIncludingTrailingWhitespace);
        if (measure)
            result = extent;
        else if (begin_ink((HDC)dc, r)) {
            D2D1_COLOR_F fg = rgb(color);
            ID2D1SolidColorBrush_SetColor(ink.brush, &fg);
            D2D1_POINT_2F origin = {0, 0};
            ID2D1DCRenderTarget_DrawTextLayout(ink.target, origin, layout, (ID2D1Brush *)ink.brush,
                                               D2D1_DRAW_TEXT_OPTIONS_CLIP);
            if (end_ink())
                result = extent;
        }
    }
    IDWriteTextLayout_Release(layout);
    return result;
}

// One soft highlight brush follows the height of each button. Solid
// backgrounds, high-contrast controls and status dots skip this step.
static void light_surface(const D2D1_ROUNDED_RECT *box) {
    if (!ink.light) {
        const D2D1_GRADIENT_STOP ramp[] = {{0, {1, 1, 1, 0.043f}},
                                           {0.48f, {1, 1, 1, 0.010f}},
                                           {0.54f, {0, 0, 0, 0}},
                                           {1, {0, 0, 0, 0.052f}}};
        ID2D1GradientStopCollection *stops = NULL;
        ID2D1RenderTarget *target = (ID2D1RenderTarget *)ink.target;
        if (FAILED(target->lpVtbl->CreateGradientStopCollection(target, ramp, ARRAYSIZE(ramp), D2D1_GAMMA_2_2,
                                                                D2D1_EXTEND_MODE_CLAMP, &stops)))
            return;
        D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES props = {{0, 0}, {0, 1}};
        HRESULT hr =
            ID2D1DCRenderTarget_CreateLinearGradientBrush(ink.target, &props, NULL, stops, &ink.light);
        ID2D1GradientStopCollection_Release(stops);
        if (FAILED(hr))
            return;
    }
    D2D1_POINT_2F end = {0, box->rect.bottom};
    ID2D1LinearGradientBrush_SetEndPoint(ink.light, end);
    ID2D1DCRenderTarget_FillRoundedRectangle(ink.target, box, (ID2D1Brush *)ink.light);
}

int ink_box(uintptr_t dc, const RECT *r, COLORREF fill, COLORREF border, float radius, float width,
            BOOL lit) {
    if (!begin_ink((HDC)dc, r))
        return FALSE;
    float inset = fill == border ? 0 : width * .5f;
    D2D1_ROUNDED_RECT box = {
        {inset, inset, r->right - r->left - inset, r->bottom - r->top - inset}, radius, radius};
    D2D1_COLOR_F bg = rgb(fill), line = rgb(border);
    ID2D1SolidColorBrush_SetColor(ink.brush, &bg);
    ID2D1DCRenderTarget_FillRoundedRectangle(ink.target, &box, (ID2D1Brush *)ink.brush);
    if (lit)
        light_surface(&box);
    if (fill != border) {
        ID2D1SolidColorBrush_SetColor(ink.brush, &line);
        ID2D1DCRenderTarget_DrawRoundedRectangle(ink.target, &box, (ID2D1Brush *)ink.brush, width, NULL);
    }
    return end_ink();
}
