// Package viiperembed runs PadRelay's pinned VIIPER backend without the VIIPER CLI.
package viiperembed

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"net"
	"strconv"
	"strings"
	"time"

	"github.com/Alia5/VIIPER/device"
	"github.com/Alia5/VIIPER/internal/server/api"
	"github.com/Alia5/VIIPER/internal/server/api/auth"
	"github.com/Alia5/VIIPER/internal/server/api/handler"
	"github.com/Alia5/VIIPER/internal/server/usb"
	usbdev "github.com/Alia5/VIIPER/usb"
	"github.com/Alia5/VIIPER/usbip"
	"github.com/Alia5/VIIPER/viiperclient"
	"github.com/Alia5/VIIPER/virtualbus"
)

const loopback = "127.0.0.1:0"
const version = `{"server":"VIIPER","version":"v0.9.0"}`

// Start starts private loopback listeners. Only the returned client has the API key.
func Start(logger *slog.Logger, attach bool) (*viiperclient.Client, string, func(), error) {
	return start(logger, attach, newUSBServer(logger))
}

// StartLoopback exposes the host end of a private bus for driver-free tests.
// The API and controller streams still use the normal authenticated sockets.
func StartLoopback(logger *slog.Logger) (*viiperclient.Client, func(uint32) *virtualbus.VirtualBus, func(), error) {
	server := newUSBServer(logger)
	client, _, stop, err := start(logger, false, server)
	return client, server.GetBus, stop, err
}

func newUSBServer(logger *slog.Logger) *usb.Server {
	return usb.New(usb.ServerConfig{
		Addr:              loopback,
		ConnectionTimeout: 30 * time.Second,
		BusCleanupTimeout: 5 * time.Second,
	}, logger, nil)
}

func start(logger *slog.Logger, attach bool, usbServer *usb.Server) (*viiperclient.Client, string, func(), error) {
	key, err := auth.GenerateKey()
	if err != nil {
		return nil, "", nil, err
	}
	usbDone := make(chan error, 1)
	go func() { usbDone <- usbServer.ListenAndServe() }()
	select {
	case err := <-usbDone:
		return nil, "", nil, err
	case <-usbServer.Ready():
	}
	stopUSB := func() {
		for _, busID := range usbServer.ListBuses() {
			if err := usbServer.RemoveBus(busID); err != nil {
				logger.Debug("VIIPER bus cleanup", "bus", busID, "error", err)
			}
		}
		_ = usbServer.Close()
		if err := <-usbDone; err != nil && !errors.Is(err, net.ErrClosed) {
			logger.Warn("VIIPER USB/IP listener stopped", "error", err)
		}
	}
	apiServer := api.New(usbServer, loopback, api.ServerConfig{
		Addr:                        loopback,
		ConnectionTimeout:           30 * time.Second,
		DeviceHandlerConnectTimeout: 5 * time.Second,
		RequireLocalHostAuth:        true,
		Password:                    key,
		PlatformOpts:                api.PlatformOpts{AutoAttachWindowsNative: true},
	}, logger)
	var attachClient attachFunc
	if attach {
		attachClient = api.AttachLocalhostClient
	}
	router := apiServer.Router()
	router.Register("ping", func(_ *api.Request, response *api.Response, _ *slog.Logger) error {
		response.JSON = version
		return nil
	})
	router.Register("bus/list", handler.BusList(usbServer))
	router.Register("bus/create", handler.BusCreate(usbServer))
	router.Register("bus/{id}/add", addDevice(usbServer, apiServer.Config(), attachClient))
	router.Register("bus/{id}/remove", handler.BusDeviceRemove(usbServer))
	router.RegisterStream("bus/{busId}/{deviceid}", api.DeviceStreamHandler(usbServer))
	if err := apiServer.Start(); err != nil {
		stopUSB()
		return nil, "", nil, err
	}
	addr := apiServer.Addr()
	return viiperclient.NewWithPassword(addr, key), addr, func() {
		apiServer.Close()
		stopUSB()
	}, nil
}

type attachFunc func(context.Context, *usbip.ExportMeta, uint16, bool, *slog.Logger) error

// VIIPER 0.9.0's BusDeviceAdd starts the stream timeout before Windows
// finishes attaching. Keep the registered object throughout that call so
// a slow attachment can't lose its address or clean up a later occupant.
func addDevice(server *usb.Server, cfg *api.ServerConfig, attach attachFunc) api.HandlerFunc {
	return func(req *api.Request, res *api.Response, logger *slog.Logger) (err error) {
		id, err := strconv.ParseUint(req.Params["id"], 10, 32)
		if err != nil {
			return viiperclient.ErrBadRequest("invalid bus ID")
		}
		bus := server.GetBus(uint32(id))
		if bus == nil {
			return viiperclient.ErrNotFound("virtual bus disconnected")
		}
		var request viiperclient.DeviceCreateRequest
		if err := json.Unmarshal([]byte(req.Payload), &request); err != nil || request.Type == nil {
			return viiperclient.ErrBadRequest("invalid device request")
		}
		kind := strings.ToLower(*request.Type)
		factory := api.GetRegistration(kind)
		if factory == nil {
			return viiperclient.ErrBadRequest("unknown device type")
		}
		options := device.CreateOptions{IDVendor: request.IDVendor, IDProduct: request.IDProduct}
		if request.DeviceSpecific != nil {
			data, err := json.Marshal(request.DeviceSpecific)
			if err != nil {
				return viiperclient.ErrBadRequest(err.Error())
			}
			options.DeviceSpecific = string(data)
		}
		dev, err := factory.CreateDevice(&options)
		if err != nil {
			return viiperclient.ErrBadRequest(err.Error())
		}
		local := &Host{server: server, logger: logger, native: cfg.AutoAttachWindowsNative, attach: attach}
		a, err := local.register(req.Ctx, bus, kind, dev)
		if err != nil {
			return err
		}
		data, err := json.Marshal(a.Info)
		if err != nil {
			a.Remove()
			return viiperclient.ErrInternal(err.Error())
		}
		timer := device.GetConnTimer(a.Context)
		// The API stops this exact timer when OpenStream claims the device.
		// Release an unclaimed device even if the client dropped its request.
		timer.Reset(cfg.DeviceHandlerConnectTimeout)
		go func() {
			select {
			case <-a.Context.Done():
				timer.Stop()
			case <-timer.C:
				a.Remove()
			}
		}()
		res.JSON = string(data)
		return nil
	}
}

// Host connects a local endpoint directly to the same USB/IP bus as streamed
// devices. Only the Windows driver needs a socket for these reports.
type Host struct {
	server *usb.Server
	logger *slog.Logger
	attach attachFunc
	native bool
}

func StartHost(logger *slog.Logger, attach bool) (*viiperclient.Client, string, *Host, func(), error) {
	h := &Host{server: newUSBServer(logger), logger: logger, native: true}
	if attach {
		h.attach = api.AttachLocalhostClient
	}
	client, address, stop, err := start(logger, attach, h.server)
	if err != nil {
		return nil, "", nil, nil, err
	}
	return client, address, h, stop, nil
}

// Bus is the USB host view, also used by the driver-free transfer tests.
func (h *Host) Bus(id uint32) *virtualbus.VirtualBus { return h.server.GetBus(id) }

// USBPort identifies this host's own loopback listener for transfer tests.
func (h *Host) USBPort() uint16 { return h.server.GetListenPort() }

type Attachment struct {
	Context context.Context
	Info    viiperclient.Device
	Remove  func()
}

// ConnectXbox skips the API stream and its connection timer. A caller that
// gives up must remove its own device, even if the bus address has been reused.
func (h *Host) ConnectXbox(ctx context.Context, id uint32, dev usbdev.Device) (*Attachment, error) {
	bus := h.Bus(id)
	if bus == nil {
		return nil, viiperclient.ErrNotFound("virtual bus disconnected")
	}
	return h.register(ctx, bus, "xbox360", dev)
}

func (h *Host) register(ctx context.Context, bus *virtualbus.VirtualBus, kind string, dev usbdev.Device) (_ *Attachment, err error) {
	lifetime, err := bus.Add(dev)
	if err != nil {
		return nil, viiperclient.ErrInternal(err.Error())
	}
	defer func() {
		if err != nil && lifetime.Err() == nil {
			_ = bus.Remove(dev)
		}
	}()
	meta, timer := device.GetDeviceMeta(lifetime), device.GetConnTimer(lifetime)
	if meta == nil || timer == nil {
		return nil, viiperclient.ErrInternal("missing virtual device metadata")
	}
	timer.Stop()
	desc := dev.GetDescriptor()
	// Preserve the original primary Xbox identity. Give each sibling
	// a distinct serial independent of SDL and XInput order.
	if kind == "xbox360" && (meta.BusID != 1 || meta.DevID != 1) {
		desc.Strings[desc.Device.ISerialNumber] += fmt.Sprintf("-%d-%d", meta.BusID, meta.DevID)
	}
	info := viiperclient.Device{
		Type: kind, BusID: meta.BusID, DevID: strconv.FormatUint(uint64(meta.DevID), 10),
		Vid: fmt.Sprintf("0x%04x", desc.Device.IDVendor), Pid: fmt.Sprintf("0x%04x", desc.Device.IDProduct),
		DeviceSpecific: dev.GetDeviceSpecificArgs(),
	}
	connected := func() bool {
		return ctx.Err() == nil && lifetime.Err() == nil && h.server.GetBus(meta.BusID) == bus
	}
	if h.attach != nil && connected() {
		// A native driver may still be returning when the owner gives up.
		// Retire only this endpoint, even if its bus address is reused.
		stopRemoval := context.AfterFunc(ctx, func() { _ = bus.Remove(dev) })
		attachErr := h.attach(ctx, meta, h.server.GetListenPort(), h.native, h.logger)
		stopRemoval()
		if err := attachErr; err != nil {
			return nil, viiperclient.ErrConflict(fmt.Sprintf("failed to attach device: %v", err))
		}
	}
	if !connected() {
		return nil, viiperclient.ErrConflict("controller disconnected during attachment")
	}
	return &Attachment{Context: lifetime, Info: info, Remove: func() { _ = bus.Remove(dev) }}, nil
}
