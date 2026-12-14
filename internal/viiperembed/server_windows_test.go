package viiperembed

import (
	"context"
	"encoding/json"
	"errors"
	"log/slog"
	"testing"
	"testing/synctest"
	"time"

	"github.com/Alia5/VIIPER/device"
	"github.com/Alia5/VIIPER/device/xbox360"
	"github.com/Alia5/VIIPER/internal/server/api"
	"github.com/Alia5/VIIPER/usbip"
	"github.com/Alia5/VIIPER/viiperclient"
	"github.com/Alia5/VIIPER/virtualbus"
)

// Exercise the actual route with an in-memory bus. No listeners or drivers.
func simulateAdd(t *testing.T, ctx context.Context, bus *virtualbus.VirtualBus, attach attachFunc) (string, error) {
	t.Helper()
	logger := slog.New(slog.DiscardHandler)
	server := newUSBServer(logger)
	if err := server.AddBus(bus); err != nil {
		t.Fatal(err)
	}
	cfg := &api.ServerConfig{
		DeviceHandlerConnectTimeout: 5 * time.Second,
		PlatformOpts:                api.PlatformOpts{AutoAttachWindowsNative: true},
	}
	req := &api.Request{
		Ctx: ctx, Params: map[string]string{"id": "1"},
		Payload: `{"type":"XBOX360","idVendor":"0x1234","idProduct":2421,"deviceSpecific":{"subType":7}}`,
	}
	var res api.Response
	err := addDevice(server, cfg, attach)(req, &res, logger)
	return res.JSON, err
}

func TestSlowAttachment(t *testing.T) {
	for _, claim := range []bool{true, false} {
		name := "orphan"
		if claim {
			name = "claimed"
		}
		t.Run(name, func(t *testing.T) {
			synctest.Test(t, func(t *testing.T) {
				bus := virtualbus.New(1)
				defer bus.Close()
				var lifetime context.Context
				payload, err := simulateAdd(t, t.Context(), bus, func(_ context.Context, meta *usbip.ExportMeta, _ uint16, native bool, _ *slog.Logger) error {
					if !native || meta.BusID != 1 || meta.DevID != 1 {
						t.Fatalf("unexpected attachment: native=%v, metadata=%v", native, meta)
					}
					lifetime = bus.GetDeviceContext(bus.Devices()[0])
					time.Sleep(12 * time.Second)
					synctest.Wait()
					if lifetime.Err() != nil || len(bus.Devices()) != 1 {
						t.Fatal("controller expired while attachment was in progress")
					}
					return nil
				})
				if err != nil || lifetime == nil {
					t.Fatal("attachment failed", err)
				}
				var info viiperclient.Device
				if json.Unmarshal([]byte(payload), &info) != nil || info.BusID != 1 || info.DevID != "1" ||
					info.Type != "xbox360" || info.Vid != "0x1234" || info.Pid != "0x0975" || info.DeviceSpecific["subType"] != float64(7) {
					t.Fatal("device options or response changed", payload)
				}
				time.Sleep(4999 * time.Millisecond)
				synctest.Wait()
				if lifetime.Err() != nil {
					t.Fatal("attachment consumed part of the stream timeout")
				}
				if claim && !device.GetConnTimer(lifetime).Stop() {
					t.Fatal("stream could not claim the endpoint")
				}
				time.Sleep(time.Second)
				synctest.Wait()
				if claim != (lifetime.Err() == nil) || claim != (len(bus.Devices()) == 1) {
					t.Fatalf("claimed=%v: remaining endpoints=%d", claim, len(bus.Devices()))
				}
			})
		})
	}
}

func TestFailedOrReplacedAttachment(t *testing.T) {
	for _, action := range []string{"failure", "cancel", "replace"} {
		t.Run(action, func(t *testing.T) {
			synctest.Test(t, func(t *testing.T) {
				bus := virtualbus.New(1)
				defer bus.Close()
				ctx, cancel := context.WithCancel(t.Context())
				defer cancel()
				var replacement *xbox360.Xbox360
				payload, err := simulateAdd(t, ctx, bus, func(context.Context, *usbip.ExportMeta, uint16, bool, *slog.Logger) error {
					time.Sleep(7 * time.Second)
					switch action {
					case "failure":
						return errors.New("simulated driver failure")
					case "cancel":
						cancel()
					case "replace":
						if err := bus.RemoveDeviceByID("1"); err != nil {
							t.Fatal(err)
						}
						replacement, _ = xbox360.New(nil)
						fresh, err := bus.Add(replacement)
						if err != nil || device.GetDeviceMeta(fresh).DevID != 1 {
							t.Fatal("vacated address was not reused", err)
						}
						device.GetConnTimer(fresh).Stop()
					}
					return nil
				})
				if err == nil || payload != "" {
					t.Fatal("returned an invalid attachment", payload)
				}
				if replacement == nil && len(bus.Devices()) != 0 {
					t.Fatal("failed attachment left an orphan")
				}
				time.Sleep(10 * time.Second)
				synctest.Wait()
				if replacement != nil && bus.GetDeviceContext(replacement) == nil {
					t.Fatal("late cleanup removed the replacement")
				}
			})
		})
	}
}

func TestReplacementAtStreamDeadline(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		bus := virtualbus.New(1)
		defer bus.Close()
		if _, err := simulateAdd(t, t.Context(), bus, nil); err != nil {
			t.Fatal(err)
		}
		old := bus.Devices()[0]
		// Replacement and the old endpoint's expiry become runnable at
		// the same instant. Either can remove the old instance first.
		time.Sleep(5 * time.Second)
		_ = bus.Remove(old)
		next, err := xbox360.New(nil)
		if err != nil {
			t.Fatal(err)
		}
		lifetime, err := bus.Add(next)
		if err != nil {
			t.Fatal(err)
		}
		device.GetConnTimer(lifetime).Stop()
		synctest.Wait()
		if device.GetDeviceMeta(lifetime).DevID != 1 || lifetime.Err() != nil || len(bus.Devices()) != 1 {
			t.Fatal("expiry removed a new occupant of the same address")
		}
	})
}

func TestCancelledAttachRetiresEndpointBeforeDriverReturns(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		bus := virtualbus.New(1)
		defer bus.Close()
		ctx, cancel := context.WithCancel(t.Context())
		defer cancel()
		replacement, err := xbox360.New(nil)
		if err != nil {
			t.Fatal(err)
		}
		_, err = simulateAdd(t, ctx, bus, func(context.Context, *usbip.ExportMeta, uint16, bool, *slog.Logger) error {
			cancel()
			synctest.Wait()
			if len(bus.Devices()) != 0 {
				t.Fatal("cancelled attach still advertised")
			}
			_, err := bus.Add(replacement)
			return err
		})
		if err == nil {
			t.Fatal("late attach succeeded")
		}
		if devices := bus.Devices(); len(devices) != 1 || devices[0] != replacement {
			t.Fatal("late attach removed replacement")
		}
	})
}
