package padrelay

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"fmt"
	"io"
	"log/slog"
	"net"
	"net/http"
	"time"

	"padrelay.local/padrelay/cefpayloads"
	"padrelay.local/padrelay/cmd"
	"padrelay.local/padrelay/sdl"
	"padrelay.local/padrelay/sdl/extras"
	"padrelay.local/padrelay/steam"
)

const (
	overlayInjectRetry    = 3 * time.Second
	overlayInjectRefresh  = 30 * time.Second
	overlayNotifyMaxBytes = 16
)

// overlayNotifier receives overlay open/close callbacks from a payload injected
// into Steam's CEF, over a loopback-only listener with a random token path.
type overlayNotifier struct {
	listener net.Listener
	srv      *http.Server
	url      string
	onChange func(open bool)
}

func newOverlayNotifier(onChange func(open bool)) (*overlayNotifier, error) {
	token := make([]byte, 16)
	if _, err := rand.Read(token); err != nil {
		return nil, err
	}
	ln, err := net.Listen("tcp4", "127.0.0.1:0")
	if err != nil {
		return nil, err
	}
	n := &overlayNotifier{listener: ln, onChange: onChange}
	path := "/" + hex.EncodeToString(token)
	n.url = fmt.Sprintf("http://%s%s", ln.Addr().String(), path)
	mux := http.NewServeMux()
	mux.HandleFunc("POST "+path, n.handle)
	n.srv = &http.Server{Handler: mux, ReadHeaderTimeout: 5 * time.Second}
	return n, nil
}

func (n *overlayNotifier) serve() { _ = n.srv.Serve(n.listener) }

func (n *overlayNotifier) close() { _ = n.srv.Close() }

func (n *overlayNotifier) handle(w http.ResponseWriter, r *http.Request) {
	body, _ := io.ReadAll(io.LimitReader(r.Body, overlayNotifyMaxBytes))
	switch string(body) {
	case "1":
		n.onChange(true)
	case "0":
		n.onChange(false)
	default:
		http.Error(w, "bad request", http.StatusBadRequest)
		return
	}
	w.WriteHeader(http.StatusNoContent)
}

// overlayInput switches the overlay window between click-through and
// input-accepting, like upstream: while the Steam overlay is open the
// window takes mouse hit testing, on close the previous state is restored
// (always hit-testing when keyboard/mouse emulation is on).
type overlayInput struct {
	c           *cmd.Context
	prevHitTest bool
	open        bool
}

func (o *overlayInput) set(open bool) {
	o.c.Config.Lock()
	kbm := o.c.Config.KeyboardMouseEmulation
	o.c.Config.Unlock()
	o.c.WindowDispatcher.Schedule(func(w *sdl.Window) {
		if open {
			if !o.open {
				o.prevHitTest = extras.GetWindowHitTest(w)
			}
			o.open = true
			logIf("set cursor hit test", extras.SetCursorHitTest(w, true))
			return
		}
		o.open = false
		logIf("set cursor hit test", extras.SetCursorHitTest(w, o.prevHitTest || kbm))
	})
}

// watchOverlay injects the overlay notifier into Steam and keeps it injected:
// it retries until Steam is reachable, refreshes periodically (the payload is
// idempotent) and re-injects right after Steam restarts. If injection keeps
// failing the window stays click-through and the idle-fps fallback applies.
func (s *PadRelay) watchOverlay(ctx context.Context, c *cmd.Context) {
	in := &overlayInput{c: c}
	n, err := newOverlayNotifier(func(open bool) {
		slog.Debug("Steam overlay state changed", "open", open)
		s.overlay.SetOpen(open)
		in.set(open)
	})
	if err != nil {
		slog.Warn("Overlay notifier unavailable; overlay will not accept mouse input", "error", err)
		return
	}
	go n.serve()
	defer n.close()

	wasRunning := false
	injected := false
	warned := false
	next := time.Now()
	ticker := time.NewTicker(time.Second)
	defer ticker.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
		}
		running := steam.ClientRunning()
		if !running {
			if wasRunning && s.overlay.state.Load() == overlayOpen {
				s.overlay.SetOpen(false)
				in.set(false)
			}
			wasRunning, injected = false, false
			continue
		}
		if !wasRunning {
			wasRunning, injected = true, false
			next = time.Now()
		}
		if time.Now().Before(next) {
			continue
		}
		ictx, cancel := context.WithTimeout(ctx, 5*time.Second)
		_, err := cefpayloads.NewOverlayCallback(&s.Steam).Execute(ictx, &cefpayloads.OverlayCallbackArgs{URL: n.url})
		cancel()
		if err != nil {
			injected = false
			next = time.Now().Add(overlayInjectRetry)
			if !warned {
				warned = true
				slog.Warn("Could not inject the Steam overlay notifier; the overlay may not accept mouse input (will keep retrying)", "error", err)
			}
			continue
		}
		if !injected || warned {
			slog.Info("Steam overlay notifier injected")
		}
		injected, warned = true, false
		next = time.Now().Add(overlayInjectRefresh)
	}
}
