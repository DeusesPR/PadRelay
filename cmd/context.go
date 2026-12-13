package cmd

import (
	"context"
	"sync"

	"padrelay.local/padrelay/config"
	"padrelay.local/padrelay/input"
	"padrelay.local/padrelay/input/steaminputbindings"
	"padrelay.local/padrelay/sdl"
)

// Context is what the event handlers and the tray share.
type Context struct {
	WindowDispatcher WindowDispatcher
	DeviceStore      input.DeviceStore
	ViiperBridge     input.ViiperBridge
	BindingEnforcer  steaminputbindings.Enforcer
	QuitFn           context.CancelFunc
	RestartFn        func()
	Config           *SessionConfig
}

type SessionConfig struct {
	*config.RunMisc
	*config.ControllerEmulation
	*config.KbMEmuation
	*config.Viiper
	*config.Window
	*config.Steam

	mtx sync.Mutex
}

func (sc *SessionConfig) Lock()   { sc.mtx.Lock() }
func (sc *SessionConfig) Unlock() { sc.mtx.Unlock() }

// WindowDispatcher runs functions on the SDL thread, which owns the window.
type WindowDispatcher interface {
	// Schedule queues fn to run on the SDL thread and wakes the event loop.
	Schedule(fn func(w *sdl.Window))
	// Dispatch runs everything queued; call it from the SDL thread only.
	Dispatch(w *sdl.Window)
}

type windowDispatcher struct {
	scheduled []func(w *sdl.Window)
	mtx       sync.Mutex
	wake      func()
}

func NewWindowDispatcher(wake func()) WindowDispatcher {
	return &windowDispatcher{wake: wake}
}

func (d *windowDispatcher) Schedule(fn func(w *sdl.Window)) {
	d.mtx.Lock()
	first := len(d.scheduled) == 0
	d.scheduled = append(d.scheduled, fn)
	d.mtx.Unlock()
	if first {
		d.wake()
	}
}

func (d *windowDispatcher) Dispatch(w *sdl.Window) {
	d.mtx.Lock()
	scheduled := d.scheduled
	d.scheduled = nil
	d.mtx.Unlock()
	for _, fn := range scheduled {
		fn(w)
	}
}
