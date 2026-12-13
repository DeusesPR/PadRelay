package handler

import (
	"context"
	"log/slog"
	"time"

	"padrelay.local/padrelay/cmd"
	"padrelay.local/padrelay/input"
	"padrelay.local/padrelay/sdl"
)

var createDeviceTimeout = createTimeout

// CreateViiperDevice schedules virtual VIIPER controller creation for gpID on dev.
// Caller must hold dev.Lock().
func CreateViiperDevice(ctx context.Context, c *cmd.Context, gpID sdl.GamepadID, dev *input.Device) {
	if ctx == nil || ctx.Err() != nil || c == nil || c.ViiperBridge == nil || c.DeviceStore == nil || dev == nil {
		return
	}
	if !c.ViiperBridge.Ready() {
		return
	}
	if dev.IsViiperCreatePending() || !dev.HasLiveSteamVirtualGamepad(gpID) {
		return
	}
	if c.ViiperBridge.IsCreateDeviceScheduled(gpID) {
		return
	}

	token, ok := dev.BeginViiperCreate(gpID)
	if !ok {
		return
	}

	var controllerType string
	if c.Config != nil {
		c.Config.Lock()
		if c.Config.ControllerEmulation != nil {
			controllerType = c.Config.DefaultControllerType
		}
		c.Config.Unlock()
	}

	createCtx, cancel := context.WithTimeout(ctx, createDeviceTimeout)
	dev.SetViiperCreateCancel(token, cancel)

	deviceChan, errChan := c.ViiperBridge.CreateDevice(createCtx, gpID, controllerType)
	go func() {
		defer cancel()

		select {
		case vd, ok := <-deviceChan:
			if !ok || vd == nil {
				dev.Lock()
				dev.FinishViiperCreate(token)
				dev.Unlock()
				return
			}
			if ctx.Err() != nil {
				dev.Lock()
				dev.FinishViiperCreate(token)
				dev.Unlock()
				_ = vd.Close()
				slog.Debug("Discarding VIIPER device during shutdown", "gamepad_id", gpID, "viiper_device", vd.Info())
				return
			}

			info := vd.Info()

			liveDev, exists := c.DeviceStore.DeviceForID(gpID)
			if !exists || liveDev != dev {
				dev.Lock()
				dev.FinishViiperCreate(token)
				dev.Unlock()
				_ = vd.Close()
				slog.Info("Discarding stale VIIPER device; gamepad no longer active", "gamepad_id", gpID, "viiper_device", info)
				return
			}

			dev.Lock()
			assigned, replaced := dev.CompleteViiperCreate(token, gpID, vd)
			dev.Unlock()

			if replaced != nil {
				_ = replaced.Close()
			}
			if !assigned {
				_ = vd.Close()
				slog.Info("Discarding stale VIIPER device; device state changed before assignment", "gamepad_id", gpID, "viiper_device", info)
				return
			}

			slog.Info("VIIPER device created and assigned to gamepad", "gamepad_id", gpID, "viiper_device", info)
		case err := <-errChan:
			dev.Lock()
			stillCurrent := dev.FinishViiperCreate(token)
			dev.Unlock()
			if !stillCurrent || ctx.Err() != nil {
				slog.Debug("Abandoned VIIPER device creation ended", "gamepad_id", gpID, "error", err)
				return
			}
			slog.Error("Failed to create VIIPER device", "gamepad_id", gpID, "error", err)
			pingCtx, pingCancel := context.WithTimeout(ctx, 10*time.Second)
			defer pingCancel()
			_, _ = c.ViiperBridge.Ping(pingCtx)
		case <-createCtx.Done():
			dev.Lock()
			stillCurrent := dev.FinishViiperCreate(token)
			dev.Unlock()
			if stillCurrent && ctx.Err() == nil {
				slog.Error("Timed out creating VIIPER device", "gamepad_id", gpID)
			}
		}
	}()
}

// CreateViiperKBMDevice schedules virtual VIIPER keyboard or mouse creation on devices.
// Caller must hold devices.Lock().
func CreateViiperKBMDevice(ctx context.Context, c *cmd.Context, deviceType string, devices *KBMDevices) {
	if ctx == nil || ctx.Err() != nil || c == nil || c.ViiperBridge == nil || devices == nil {
		return
	}
	if !c.ViiperBridge.Ready() {
		return
	}

	_, _, virtualID, ok := devices.slotForType(deviceType)
	if !ok {
		return
	}
	if devices.IsCreatePending(deviceType) {
		return
	}
	if c.ViiperBridge.IsCreateDeviceScheduled(virtualID) {
		return
	}

	token, ok := devices.BeginCreate(deviceType)
	if !ok {
		return
	}

	createCtx, cancel := context.WithTimeout(ctx, createDeviceTimeout)
	devices.SetCreateCancel(deviceType, token, cancel)

	deviceChan, errChan := c.ViiperBridge.CreateDevice(createCtx, virtualID, deviceType)
	go func() {
		defer cancel()

		select {
		case vd, ok := <-deviceChan:
			if !ok || vd == nil {
				devices.Lock()
				devices.FinishCreate(deviceType, token)
				devices.Unlock()
				return
			}
			if ctx.Err() != nil {
				devices.Lock()
				devices.FinishCreate(deviceType, token)
				devices.Unlock()
				_ = vd.Close()
				slog.Debug("Discarding VIIPER KBM device during shutdown", "device_type", deviceType, "viiper_device", vd.Info())
				return
			}

			devices.Lock()
			assigned, replaced := devices.CompleteCreate(deviceType, token, vd)
			devices.Unlock()

			if replaced != nil {
				_ = replaced.Close()
			}
			if !assigned {
				_ = vd.Close()
				slog.Info("Discarding stale VIIPER KBM device; device state changed before assignment", "device_type", deviceType, "viiper_device", vd.Info())
				return
			}

			go devices.watchDevice(deviceType, vd)
			slog.Info("VIIPER KBM device created", "device_type", deviceType, "viiper_device", vd.Info())
		case err, ok := <-errChan:
			devices.Lock()
			stillCurrent := devices.FinishCreate(deviceType, token)
			devices.Unlock()
			if !ok || err == nil || !stillCurrent || ctx.Err() != nil {
				slog.Debug("Abandoned VIIPER KBM device creation ended", "device_type", deviceType, "error", err)
				return
			}
			slog.Error("Failed to create VIIPER KBM device", "error", err, "device_type", deviceType)
		case <-createCtx.Done():
			devices.Lock()
			stillCurrent := devices.FinishCreate(deviceType, token)
			devices.Unlock()
			if stillCurrent && ctx.Err() == nil {
				slog.Error("Timed out creating VIIPER KBM device", "device_type", deviceType)
			}
		}
	}()
}
