package standalone

import (
	"context"
	"fmt"
	"log/slog"
	"strings"
	"sync/atomic"
	"time"

	"padrelay.local/padrelay/input"
	"padrelay.local/padrelay/sdl"
)

// Windows games using XInput have four shared controller slots. These
// numbers identify PadRelay's inputs. Windows assigns its own player order.
const maxPlayers = 4

type playerList struct {
	ids             [maxPlayers]sdl.GamepadID
	selected, count int
	needsHelp       int // one-based number of the first pad without Xbox output
}

func (p *playerList) current() sdl.GamepadID {
	if p == nil || p.selected < 0 {
		return 0
	}
	return p.ids[p.selected]
}

// The editor reads only an immutable list of IDs. A stale selection cannot
// accidentally pick a newly connected pad that has reused the same slot.
var livePlayers atomic.Pointer[playerList]
var playerRequest atomic.Int32

type controllerGroup struct {
	ctx             context.Context
	wake            func()
	players         [maxPlayers]session
	count, selected int
	editing         bool
	inAdvance       bool
	openedEditor    bool
	active          int
	choices         [maxPlayers]playerProfileChoice
	profiles        profileSet
	foreground      foreground
	foregroundApp   func() string
	nextProfile     time.Time
	notifier        notifier
	desktop         report
	sendKeys        func(report, report)
	openEditor      func()
	minimizeEditor  func()
}

func newControllerGroup(ctx context.Context, bridge input.ViiperBridge, wake func(), profiles profileSet) *controllerGroup {
	g := &controllerGroup{ctx: ctx, wake: wake, selected: -1, profiles: profiles, sendKeys: updateKeyboardMouse}
	g.foregroundApp = g.foreground.executable
	for i := range g.players {
		s := &g.players[i]
		s.group, s.slot = g, i
		s.bridge, s.wake, s.profiles = bridge, wake, profiles
		s.attach = make(chan attachResult, 1)
		s.warnBattery = func(percent int) {
			notice := batteryNotice(percent)
			if g.count > 1 {
				notice.text = g.lowBatteryText()
			}
			g.notifier.show(ctx, notice)
		}
	}
	g.publishPlayerProfiles()
	return g
}

// A single warning lists every low controller, including pads that
// crossed the threshold in the same frame or during the same edit.
func (g *controllerGroup) lowBatteryText() string {
	var pads []string
	lowest := 100
	for i := range g.players {
		s := &g.players[i]
		b := s.battery
		if s.device != nil && !b.wired && b.reading.low(g.profiles.BatteryAlert) {
			pads = append(pads, fmt.Sprint(i+1))
			lowest = min(lowest, b.reading.percent)
		}
	}
	if len(pads) == 1 {
		return fmt.Sprintf("Pad %s  ·  %d%% left", pads[0], lowest)
	}
	return fmt.Sprintf("Pads %s  ·  %d%% or less", strings.Join(pads, ", "), g.profiles.BatteryAlert)
}

// Stop all transports before waiting. A canceled attachment can still
// have delivered a stream into its slot's one-result channel.
func (g *controllerGroup) close() {
	for i := range g.players {
		s := &g.players[i]
		if s.device != nil {
			s.closeDevice()
		}
	}
	for i := range g.players {
		s := &g.players[i]
		s.workers.Wait()
		select {
		case result := <-s.attach:
			if result.virtual != nil {
				_ = result.virtual.Close()
			}
		default:
		}
	}
	livePlayers.Store(nil)
	playerRequest.Store(0)
	livePlayerProfiles.Store(nil)
	clearPlayerProfileRequests()
	closePlayerProfilesDialog()
}

// Keyboard and mouse buttons are shared Windows inputs. Releasing one
// player's key must not release the same key held by a different player.
// Only merge on an actual button change, never for ordinary stick motion.
func (g *controllerGroup) mergeDesktop() {
	var next report
	for i := range g.players {
		last := &g.players[i].last
		for j, bits := range last.keys {
			next.keys[j] |= bits
		}
		next.mouse |= last.mouse
	}
	if next.keys != g.desktop.keys || next.mouse != g.desktop.mouse {
		g.sendKeys(g.desktop, next)
		g.desktop = next
	}
}

func (g *controllerGroup) findControllers(exclude sdl.GamepadID) {
	ids, err := sdl.GetGamepads()
	if err != nil {
		slog.Warn("Could not enumerate gamepads", "error", err)
		return
	}
	for _, id := range ids {
		if g.count == maxPlayers {
			break
		}
		if id != exclude {
			g.open(id)
		}
	}
}

func (g *controllerGroup) slotFor(id sdl.GamepadID) int {
	for i := range g.players {
		s := &g.players[i]
		if s.device != nil && s.id == id {
			return i
		}
	}
	return -1
}

func (g *controllerGroup) open(id sdl.GamepadID) {
	if id == 0 || g.count == maxPlayers || g.slotFor(id) >= 0 {
		return
	}
	for i := range g.players {
		s := &g.players[i]
		if s.device != nil {
			continue
		}
		s.active = g.resolvedProfile(i)
		if s.openController(id) {
			g.count++
			s.startBattery(s.device.RealGamepad)
			if g.selected < 0 {
				g.selectPlayer(i)
			} else {
				g.publishPlayers()
			}
			g.publishPlayerProfiles()
		}
		return
	}
}

func (g *controllerGroup) remove(id sdl.GamepadID) {
	i := g.slotFor(id)
	if i < 0 {
		return
	}
	g.players[i].closeDevice()
	g.count--
	if g.selected == i {
		g.selected = -1
		for j := range g.players {
			if g.players[j].device != nil {
				g.selectPlayer(j)
				g.publishPlayerProfiles()
				return
			}
		}
	}
	g.publishPlayers()
	g.publishPlayerProfiles()
}

func (g *controllerGroup) publishPlayers() {
	list := &playerList{selected: g.selected, count: g.count}
	for i := range g.players {
		if g.players[i].device != nil {
			list.ids[i] = g.players[i].id
			if list.needsHelp == 0 && g.players[i].outputStatus == outputUnavailable {
				list.needsHelp = i + 1
			}
		}
	}
	livePlayers.Store(list)
	requestLiveRefresh()
}

func (g *controllerGroup) selectPlayer(i int) {
	if i < 0 || i == g.selected || i >= maxPlayers || g.players[i].device == nil {
		return
	}
	if g.editing && g.selected >= 0 {
		old := &g.players[g.selected]
		old.detachTest()
		old.stopMeter()
		old.configureGyro()
		publishLive(0)
	}
	g.selected = i
	s := &g.players[i]
	publishOutputStatus(s.outputStatus)
	if g.editing {
		s.startLive(s.device.RealGamepad)
	}
	g.publishPlayers()
}

func (g *controllerGroup) handleEvent(ev sdl.Event) {
	if device, ok := ev.(*sdl.GamepadDeviceEvent); ok {
		id := sdl.GamepadID(device.Which)
		switch device.Type {
		case sdl.EventTypeGamepadAdded:
			g.open(id)
		case sdl.EventTypeGamepadRemoved:
			full := g.count == maxPlayers
			g.remove(id)
			if full && g.count < maxPlayers {
				g.findControllers(id)
			}
		}
		return
	}
	for i := range g.players {
		s := &g.players[i]
		if s.device != nil && s.handleEvent(ev) {
			s.dirty = true
			return
		}
	}
}

func (g *controllerGroup) setEditing(editing bool, saved *profileSet) {
	if g.editing == editing && saved == nil {
		return
	}
	resume := g.editing && !editing
	g.editing = editing
	if saved != nil {
		g.profiles, g.active = *saved, 0
		g.pruneChoices()
	}
	g.nextProfile = time.Time{}
	for i := range g.players {
		s := &g.players[i]
		target := g.resolvedProfile(i)
		s.profiles, s.editing, s.active = g.profiles, editing, target
		if s.device == nil {
			continue
		}
		if resume {
			s.detachTest()
			s.stopMeter()
		}
		// Remember the active set's buttons before resetting the gameplay
		// engine. The set may only have been active while holding a shortcut.
		buttons := s.engine.buttons
		s.resetProfile(target)
		if editing {
			s.armEditorReturn(buttons)
		}
		if editing && g.selected == i {
			s.startLive(s.device.RealGamepad)
		}
		if !editing {
			s.checkBattery()
		}
	}
	if resume {
		playerRequest.Store(0)
		publishLive(0)
	}
	if saved != nil {
		g.publishPlayerProfiles()
	}
}

func (g *controllerGroup) pollProfile(now time.Time) {
	if len(g.profiles.Games) == 0 || g.editing || g.count == 0 {
		g.nextProfile = time.Time{}
		return
	}
	if now.Before(g.nextProfile) {
		return
	}
	if isPlayerProfilesForeground() {
		g.nextProfile = now.Add(profilePoll)
		return
	}
	app := g.foreground.executable
	if g.foregroundApp != nil {
		app = g.foregroundApp
	}
	next := g.profiles.profileIndex(app())
	if next != g.active {
		g.active = next
		g.applySlotProfiles(false)
		g.publishPlayerProfiles()
	}
	g.nextProfile = now.Add(profilePoll)
}

// Map only the controller that changed and any timed actions now due.
// All players share the SDL wait and one foreground application check.
func (g *controllerGroup) advance(ctx context.Context, now time.Time) time.Time {
	g.inAdvance, g.openedEditor = true, false
	defer func() { g.inAdvance, g.openedEditor = false, false }()
	g.drainPlayerProfileRequests()
	if g.editing {
		if id := playerRequest.Load(); id != 0 {
			g.selectPlayer(g.slotFor(sdl.GamepadID(playerRequest.Swap(0))))
		}
	}
	g.pollProfile(now)
	next := g.nextProfile
	for i := range g.players {
		s := &g.players[i]
		if s.device == nil && s.cancelAttach == nil {
			continue
		}
		s.pollOutput(ctx, now)
		if s.device == nil {
			continue
		}
		if g.editing {
			if g.selected == i {
				next = earlier(next, s.previewDraft(now))
			}
		} else {
			if s.dirty || !s.deadline.IsZero() && !now.Before(s.deadline) {
				s.play(ctx, now)
			}
			next = earlier(next, s.deadline)
		}
		if s.cancelAttach == nil {
			next = earlier(next, s.nextAttach)
		}
	}
	return next
}

func (g *controllerGroup) requestEditor(slot int) {
	if g.openEditor == nil || g.openedEditor {
		return
	}
	if g.inAdvance {
		g.openedEditor = true
	}
	g.selectPlayer(slot)
	g.openEditor()
}

func (s *session) play(ctx context.Context, now time.Time) {
	// SDL recenters a disconnected controller before its removal event.
	// Never turn those synthetic releases into taps or desktop actions.
	if pad := s.device.RealGamepad; pad != nil && !pad.Connected() {
		s.dirty, s.deadline = false, time.Time{}
		s.publish(report{})
		return
	}
	state, deadline := s.engine.output(now)
	s.dirty, s.deadline = false, deadline
	s.publish(state)
	// Only the gameplay engine may open a window. Test uses its own mapper.
	if s.engine.editorRequested {
		s.engine.editorRequested = false
		if !s.editing && s.group != nil {
			s.group.requestEditor(s.slot)
		}
	}
	if current := s.engine.activeSet; current != s.lastSet {
		p := s.profiles.at(s.active)
		if cue, ok := p.switchCue(s.lastSet, current); ok {
			if s.group.count > 1 && cue.notice.corner != 4 {
				cue.notice.text = fmt.Sprintf("Pad %d  ·  %s", s.slot+1, cue.notice.text)
			}
			cue.play(ctx, &s.group.notifier, s.device)
		}
		s.lastSet = current
	}
	if x, y := s.engine.takeMotion(); x != 0 || y != 0 {
		moveMouse(x, y)
	}
}
