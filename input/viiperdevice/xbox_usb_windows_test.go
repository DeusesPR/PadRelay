package viiperdevice

import (
	"bytes"
	"context"
	"encoding/binary"
	"fmt"
	"log/slog"
	"net"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/Alia5/VIIPER/device/xbox360"
	"github.com/Alia5/VIIPER/padrelayembed"
	"github.com/Alia5/VIIPER/usbip"
)

type usbSlot struct {
	pad   *Device
	conn  net.Conn
	state xbox360.InputState
	last  []byte
	seq   uint32
}

func (s *usbSlot) close() { _ = s.conn.Close(); _ = s.pad.Close() }

func openUSBSlot(ctx context.Context, host *viiperembed.Host, port uint16, busID uint32, neutral []byte) (*usbSlot, error) {
	pad, err := NewLocalXbox(ctx, host, busID, nil)
	if err != nil {
		return nil, err
	}
	conn, err := (&net.Dialer{Timeout: 2 * time.Second}).DialContext(ctx, "tcp", fmt.Sprintf("127.0.0.1:%d", port))
	if err != nil {
		_ = pad.Close()
		return nil, err
	}
	s := &usbSlot{pad: pad, conn: conn}
	*pad.State() = &s.state
	var bus [32]byte
	copy(bus[:], fmt.Sprintf("%d-%s", busID, pad.Info().DevID))
	var rep struct {
		usbip.MgmtHeader
		Body [312]byte
	}
	_ = conn.SetDeadline(time.Now().Add(2 * time.Second))
	if err = (&usbip.MgmtHeader{Version: usbip.Version, Command: usbip.OpReqImport}).Write(conn); err == nil {
		if _, err = conn.Write(bus[:]); err == nil {
			err = binary.Read(conn, binary.BigEndian, &rep)
		}
	}
	if err == nil && (rep.Version != usbip.Version || rep.Command != usbip.OpRepImport || rep.Status != 0 ||
		binary.BigEndian.Uint16(rep.Body[300:302]) != 0x045e || binary.BigEndian.Uint16(rep.Body[302:304]) != 0x028e) {
		err = fmt.Errorf("import %+v vid:pid=%x", rep.MgmtHeader, rep.Body[300:304])
	}
	if err == nil {
		if s.last, err = s.urb(ctx, usbip.DirIn, nil, 20); err == nil && !bytes.Equal(s.last, neutral) {
			err = fmt.Errorf("initial %x want %x", s.last, neutral)
		}
	}
	if err != nil {
		s.close()
		return nil, err
	}
	return s, nil
}

func (s *usbSlot) urb(ctx context.Context, dir uint32, out []byte, n uint32) ([]byte, error) {
	dl := time.Now().Add(2 * time.Second)
	if d, ok := ctx.Deadline(); ok && d.Before(dl) {
		dl = d
	}
	s.seq++
	var req bytes.Buffer
	var ret usbip.RetSubmit
	_ = (&usbip.CmdSubmit{Basic: usbip.HeaderBasic{Command: usbip.CmdSubmitCode, Seqnum: s.seq, Dir: dir, Ep: 1}, TransferBufferLen: n}).Write(&req)
	req.Write(out)
	err := s.conn.SetDeadline(dl)
	if err == nil {
		if _, err = s.conn.Write(req.Bytes()); err == nil {
			err = binary.Read(s.conn, binary.BigEndian, &ret)
		}
	}
	if err != nil {
		return nil, err
	}
	if ret.Basic.Command != usbip.RetSubmitCode || ret.Basic.Seqnum != s.seq || ret.Status != 0 || ret.ActualLength != n {
		return nil, fmt.Errorf("URB dir=%d %+v", dir, ret)
	}
	if dir != usbip.DirIn {
		return nil, nil
	}
	rep := make([]byte, n)
	return rep, usbip.ReadExactly(s.conn, rep)
}

// expectReports checks ordered transitions; cached USB repeats match s.last and are skipped.
func (s *usbSlot) expectReports(ctx context.Context, want []xbox360.InputState) error {
	for i := 0; i < len(want); {
		got, err := s.urb(ctx, usbip.DirIn, nil, 20)
		if err != nil {
			return fmt.Errorf("report %d/%d: %w", i, len(want), err)
		}
		if bytes.Equal(got, s.last) {
			continue
		}
		if exp := want[i].BuildReport(); !bytes.Equal(got, exp) {
			return fmt.Errorf("report %d/%d: got %x want %x (prev %x)", i, len(want), got, exp, s.last)
		}
		s.last, i = got, i+1
	}
	return nil
}

func (s *usbSlot) checkRumble(ctx context.Context, cmds ...xbox360.XRumbleState) error {
	for _, r := range cmds {
		if _, err := s.urb(ctx, usbip.DirOut, []byte{0, 8, 0, r.LeftMotor, r.RightMotor, 0, 0, 0}, 8); err != nil {
			return err
		}
	}
	want := cmds[len(cmds)-1]
	select {
	case raw := <-s.pad.FeedbackCh:
		if got, ok := raw.(*xbox360.XRumbleState); !ok || *got != want {
			return fmt.Errorf("rumble got %#v want %+v", raw, want)
		}
		return nil
	case <-ctx.Done():
		return fmt.Errorf("rumble %+v: %w", want, ctx.Err())
	}
}

func TestLocalXboxUSBHost(t *testing.T) {
	client, _, host, stop, err := viiperembed.StartHost(slog.New(slog.DiscardHandler), false)
	if err != nil {
		t.Fatal(err)
	}
	defer stop()
	ctx, cancel := context.WithTimeout(t.Context(), 15*time.Second)
	defer cancel()
	port := host.USBPort()
	bus, err := client.BusCreateCtx(ctx, 0)
	if err != nil || port == 0 {
		t.Fatalf("setup bus=%v port=%d err=%v", bus, port, err)
	}
	neutral := xbox360.NewInputState().BuildReport()
	var slots [4]*usbSlot
	for i := range slots {
		if slots[i], err = openUSBSlot(ctx, host, port, bus.BusID, neutral); err != nil {
			t.Fatal(err)
		}
		defer slots[i].close()
	}
	var slotsDone atomic.Bool
	var churnWG, slotsWG sync.WaitGroup
	churnWG.Go(func() {
		for c := 0; (c < 6 || !slotsDone.Load()) && ctx.Err() == nil; c++ {
			s, err := openUSBSlot(ctx, host, port, bus.BusID, neutral)
			if err != nil {
				t.Errorf("reconnect %d: %v", c, err)
				return
			}
			taps := []xbox360.InputState{{Buttons: xbox360.ButtonStart, LX: int16(c + 1)}, {LX: int16(c + 1)}}
			for _, st := range taps {
				s.state = st
				s.pad.QueueStateSend()
			}
			if err = s.expectReports(ctx, taps); err == nil {
				err = s.checkRumble(ctx, xbox360.XRumbleState{LeftMotor: uint8(c + 1), RightMotor: uint8(c + 11)})
			}
			if err == nil {
				closeCtx, closeCancel := context.WithTimeout(ctx, 2*time.Second)
				timer := time.AfterFunc(time.Duration(c%2)*2*time.Millisecond, func() { _ = s.pad.Close() })
				for _, rerr := s.urb(closeCtx, usbip.DirIn, nil, 20); rerr == nil; _, rerr = s.urb(closeCtx, usbip.DirIn, nil, 20) {
				}
				timer.Stop()
				err = closeCtx.Err()
				closeCancel()
			}
			s.close()
			if err != nil {
				t.Errorf("reconnect %d: %v", c, err)
				return
			}
		}
	})
	for i, s := range slots {
		slotsWG.Go(func() {
			// Idle poll returns cached neutral report without swallowing later taps.
			if rep, err := s.urb(ctx, usbip.DirIn, nil, 20); err != nil || !bytes.Equal(rep, neutral) {
				t.Errorf("slot %d cached repeat: %x (%v)", i+1, rep, err)
				return
			}
			var pushWG sync.WaitGroup
			for r := range 8 {
				var burst [12]xbox360.InputState
				for k := range 6 {
					seq := int16(r*6 + k + 1)
					burst[2*k], burst[2*k+1] = xbox360.InputState{Buttons: uint32(xbox360.ButtonA) << i, LX: seq, RY: int16(i + 1)}, xbox360.InputState{LX: seq, RY: int16(i + 1)}
				}
				pushWG.Go(func() {
					if r%2 == 1 {
						time.Sleep(6 * time.Millisecond)
					}
					for _, st := range burst {
						s.state = st
						s.pad.QueueStateSend()
					}
				})
				err := s.expectReports(ctx, burst[:])
				pushWG.Wait()
				if err == nil {
					cmds := [2]xbox360.XRumbleState{{LeftMotor: uint8(10 + i*40 + r), RightMotor: uint8(20 + i*40 + r)}}
					err = s.checkRumble(ctx, cmds[:1+r%2]...)
				}
				if err != nil {
					t.Errorf("slot %d round %d: %v", i+1, r, err)
					return
				}
			}
			if n := s.pad.XboxOverflows(); n != 0 {
				t.Errorf("slot %d: overflows %d", i+1, n)
			}
		})
	}
	slotsWG.Wait()
	slotsDone.Store(true)
	churnWG.Wait()
}
