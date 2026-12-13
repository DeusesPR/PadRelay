package padrelay

import (
	"context"
	"errors"
	"testing"
)

type switchClient struct {
	running bool
	starts  int
	fail    error
	onStart func()
}

func (c *switchClient) ClientRunning() bool { return c.running }
func (c *switchClient) Start() error {
	c.starts++
	if c.onStart != nil {
		c.onStart()
	} else {
		c.running = c.fail == nil
	}
	return c.fail
}

func TestSteamModeSwitch(t *testing.T) {
	failed := errors.New("unavailable")
	for _, tc := range []struct {
		name                                                 string
		running, yes, openedDuringPrompt, cancelDuringPrompt bool
		promptErr, startErr                                  error
		wantProceed                                          bool
		prompts, starts                                      int
	}{
		{name: "already open", running: true, wantProceed: true},
		{name: "stay", prompts: 1},
		{name: "ask failed", promptErr: failed, prompts: 1},
		{name: "start failed", yes: true, startErr: failed, prompts: 1, starts: 1},
		{name: "confirm", yes: true, wantProceed: true, prompts: 1, starts: 1},
		{name: "opened manually", yes: true, openedDuringPrompt: true, wantProceed: true, prompts: 1},
		{name: "shutting down", yes: true, cancelDuringPrompt: true, prompts: 1},
	} {
		t.Run(tc.name, func(t *testing.T) {
			ctx, cancel := context.WithCancel(t.Context())
			defer cancel()
			c := &switchClient{running: tc.running, fail: tc.startErr}
			prompts := 0
			ok, err := prepareSteamInput(ctx, c, func(context.Context) (bool, error) {
				prompts++
				if tc.openedDuringPrompt {
					c.running = true
				}
				if tc.cancelDuringPrompt {
					cancel()
				}
				return tc.yes, tc.promptErr
			})
			if ok != tc.wantProceed || prompts != tc.prompts || c.starts != tc.starts || (err != nil) != (tc.promptErr != nil || tc.startErr != nil) {
				t.Fatalf("switched=%v, asks=%d, starts=%d, err=%v", ok, prompts, c.starts, err)
			}
		})
	}
}
func TestCancelDuringSteamStartup(t *testing.T) {
	ctx, cancel := context.WithCancel(t.Context())
	defer cancel()
	client := &switchClient{onStart: cancel}
	ok, err := prepareSteamInput(ctx, client, func(context.Context) (bool, error) { return true, nil })
	if ok || err != nil || client.starts != 1 {
		t.Fatalf("unexpected switch %v %v", ok, err)
	}
}
