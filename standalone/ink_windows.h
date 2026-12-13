#pragma once
#include <windows.h>
#include <stdint.h>
void ink_start(void);
void ink_stop(void);
void ink_clear_formats(void);
int ink_text(uintptr_t, uintptr_t, const RECT *, const WCHAR *, UINT32, COLORREF, UINT);
int ink_box(uintptr_t, const RECT *, COLORREF, COLORREF, float, float, BOOL);
