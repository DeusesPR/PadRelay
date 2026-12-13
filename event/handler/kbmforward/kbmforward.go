package kbmforward

import (
	"context"
	"log/slog"

	"github.com/Alia5/VIIPER/device/mouse"
	"padrelay.local/padrelay/cmd"
	"padrelay.local/padrelay/event/handler"
	"padrelay.local/padrelay/input/viiperdevice"
	"padrelay.local/padrelay/sdl"
)

func KeyboardDown(c *cmd.Context, devices *handler.KBMDevices) handler.Operation[*sdl.KeyboardEvent] {
	return handler.Operation[*sdl.KeyboardEvent]{
		Event: sdl.EventTypeKeyDown,
		Handler: handler.HandleFunc(func(ctx context.Context, ev *sdl.KeyboardEvent) error {
			if ev == nil || devices == nil {
				return nil
			}
			devices.Lock()
			defer devices.Unlock()

			if ev.Repeat {
				return nil
			}

			dev := devices.LiveKeyboard()
			if dev == nil {
				handler.CreateViiperKBMDevice(ctx, c, string(viiperdevice.DeviceTypeKeyboard), devices)
				return nil
			}

			state := dev.EnsureKeyboardState()
			mapKeyboardStateDown(state, ev)
			dev.QueueStateSend()
			return nil
		}),
	}
}

func KeyboardUp(c *cmd.Context, devices *handler.KBMDevices) handler.Operation[*sdl.KeyboardEvent] {
	return handler.Operation[*sdl.KeyboardEvent]{
		Event: sdl.EventTypeKeyUp,
		Handler: handler.HandleFunc(func(ctx context.Context, ev *sdl.KeyboardEvent) error {
			if ev == nil || devices == nil {
				return nil
			}
			devices.Lock()
			defer devices.Unlock()

			dev := devices.LiveKeyboard()
			if dev == nil {
				return nil
			}

			state := dev.EnsureKeyboardState()
			mapKeyboardStateUp(state, ev)
			dev.QueueStateSend()
			return nil
		}),
	}
}

func MouseMotion(c *cmd.Context, devices *handler.KBMDevices) handler.Operation[*sdl.MouseMotionEvent] {
	return handler.Operation[*sdl.MouseMotionEvent]{
		Event: sdl.EventTypeMouseMotion,
		Handler: handler.HandleFunc(func(ctx context.Context, ev *sdl.MouseMotionEvent) error {
			if ev == nil || devices == nil {
				return nil
			}
			devices.Lock()
			defer devices.Unlock()

			dev := devices.LiveMouse()
			if dev == nil {
				handler.CreateViiperKBMDevice(ctx, c, string(viiperdevice.DeviceTypeMouse), devices)
				return nil
			}

			state := dev.EnsureMouseState()
			state.DX = int16(ev.XRel)
			state.DY = int16(ev.YRel)
			dev.QueueStateSend()
			return nil
		}),
	}
}

func MouseButtonDown(c *cmd.Context, devices *handler.KBMDevices) handler.Operation[*sdl.MouseButtonEvent] {
	return handler.Operation[*sdl.MouseButtonEvent]{
		Event: sdl.EventTypeMouseButtonDown,
		Handler: handler.HandleFunc(func(ctx context.Context, ev *sdl.MouseButtonEvent) error {
			if ev == nil || devices == nil {
				return nil
			}
			devices.Lock()
			defer devices.Unlock()

			dev := devices.LiveMouse()
			if dev == nil {
				handler.CreateViiperKBMDevice(ctx, c, string(viiperdevice.DeviceTypeMouse), devices)
				return nil
			}

			state := dev.EnsureMouseState()
			switch ev.Button {
			case 1:
				state.Buttons |= mouse.BtnLeft
			case 2:
				state.Buttons |= mouse.BtnRight
			case 3:
				state.Buttons |= mouse.BtnMiddle
			case 4:
				state.Buttons |= mouse.BtnBack
			case 5:
				state.Buttons |= mouse.BtnForward
			}
			dev.QueueStateSend()
			return nil
		}),
	}
}

func MouseButtonUp(c *cmd.Context, devices *handler.KBMDevices) handler.Operation[*sdl.MouseButtonEvent] {
	return handler.Operation[*sdl.MouseButtonEvent]{
		Event: sdl.EventTypeMouseButtonUp,
		Handler: handler.HandleFunc(func(ctx context.Context, ev *sdl.MouseButtonEvent) error {
			if ev == nil || devices == nil {
				return nil
			}
			devices.Lock()
			defer devices.Unlock()

			dev := devices.LiveMouse()
			if dev == nil {
				return nil
			}

			state := dev.EnsureMouseState()
			switch ev.Button {
			case 1:
				state.Buttons &^= mouse.BtnLeft
			case 2:
				state.Buttons &^= mouse.BtnRight
			case 3:
				state.Buttons &^= mouse.BtnMiddle
			case 4:
				state.Buttons &^= mouse.BtnBack
			case 5:
				state.Buttons &^= mouse.BtnForward
			}
			dev.QueueStateSend()
			return nil
		}),
	}
}

func MouseWheel(c *cmd.Context, devices *handler.KBMDevices) handler.Operation[*sdl.MouseWheelEvent] {
	return handler.Operation[*sdl.MouseWheelEvent]{
		Event: sdl.EventTypeMouseWheel,
		Handler: handler.HandleFunc(func(ctx context.Context, ev *sdl.MouseWheelEvent) error {
			if ev == nil || devices == nil {
				return nil
			}
			devices.Lock()
			defer devices.Unlock()

			dev := devices.LiveMouse()
			if dev == nil {
				handler.CreateViiperKBMDevice(ctx, c, string(viiperdevice.DeviceTypeMouse), devices)
				return nil
			}

			state := dev.EnsureMouseState()
			state.Wheel = int16(ev.IntegerY)
			state.Pan = int16(ev.IntegerX)
			dev.QueueStateSend()
			return nil
		}),
	}
}

func WindowFocusLost(c *cmd.Context, window *sdl.Window, devices *handler.KBMDevices) handler.Operation[*sdl.WindowEvent] {
	return handler.Operation[*sdl.WindowEvent]{
		Event: sdl.EventTypeWindowFocusLost,
		Handler: handler.HandleFunc(func(ctx context.Context, ev *sdl.WindowEvent) error {
			if window != nil {
				if err := window.SetWindowMouseGrab(false); err != nil {
					slog.Error("Failed to release window mouse grab on focus lost", "error", err)
				}
				if err := window.SetWindowRelativeMouseMode(false); err != nil {
					slog.Error("Failed to disable relative mouse mode on focus lost", "error", err)
				}
			}
			if devices == nil {
				return nil
			}
			devices.Lock()
			defer devices.Unlock()
			if kb := devices.LiveKeyboard(); kb != nil {
				keyboardState := kb.EnsureKeyboardState()
				keyboardState.Modifiers = 0
				clear(keyboardState.KeyBitmap[:])
				kb.QueueStateSend()
			}
			if ms := devices.LiveMouse(); ms != nil {
				state := ms.EnsureMouseState()
				state.Buttons = 0
				state.DX = 0
				state.DY = 0
				state.Wheel = 0
				state.Pan = 0
				ms.QueueStateSend()
			}
			return nil
		}),
	}
}

func WindowFocusGained(c *cmd.Context, window *sdl.Window, devices *handler.KBMDevices) handler.Operation[*sdl.WindowEvent] {
	return handler.Operation[*sdl.WindowEvent]{
		Event: sdl.EventTypeWindowFocusGained,
		Handler: handler.HandleFunc(func(ctx context.Context, ev *sdl.WindowEvent) error {
			if window != nil {
				if err := window.SetWindowMouseGrab(true); err != nil {
					slog.Error("Failed to enable window mouse grab on focus gained", "error", err)
				}
				if err := window.SetWindowRelativeMouseMode(true); err != nil {
					slog.Error("Failed to enable relative mouse mode on focus gained", "error", err)
				}
			}
			return nil
		}),
	}
}

func WindowHidden(c *cmd.Context, window *sdl.Window, devices *handler.KBMDevices) handler.Operation[*sdl.WindowEvent] {
	return handler.Operation[*sdl.WindowEvent]{
		Event: sdl.EventTypeWindowHidden,
		Handler: handler.HandleFunc(func(ctx context.Context, ev *sdl.WindowEvent) error {
			if window != nil {
				if err := window.SetWindowMouseGrab(false); err != nil {
					slog.Error("Failed to release window mouse grab on window hidden", "error", err)
				}
				if err := window.SetWindowRelativeMouseMode(false); err != nil {
					slog.Error("Failed to disable relative mouse mode on window hidden", "error", err)
				}
			}
			if devices == nil {
				return nil
			}
			devices.Lock()
			defer devices.Unlock()
			if kb := devices.LiveKeyboard(); kb != nil {
				keyboardState := kb.EnsureKeyboardState()
				keyboardState.Modifiers = 0
				clear(keyboardState.KeyBitmap[:])
				kb.QueueStateSend()
			}
			if ms := devices.LiveMouse(); ms != nil {
				state := ms.EnsureMouseState()
				state.Buttons = 0
				state.DX = 0
				state.DY = 0
				state.Wheel = 0
				state.Pan = 0
				ms.QueueStateSend()
			}
			return nil
		}),
	}
}
