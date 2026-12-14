package standalone

import (
	"context"
	"fmt"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
)

type playerProfileMode uint8

const (
	playerProfileAuto playerProfileMode = iota
	playerProfileDefault
	playerProfileGame
)

// playerProfileChoice records a session-only profile selection for one of the
// four controller slots. Saved game profiles are identified by executable path
// so editing, reordering or renaming profiles in the full editor keeps each
// slot pointed at the same game.
type playerProfileChoice struct {
	mode       playerProfileMode
	executable string
}

func (c playerProfileChoice) normalized() playerProfileChoice {
	if c.mode != playerProfileGame {
		return playerProfileChoice{mode: c.mode}
	}
	if !validExecutable(c.executable) {
		return playerProfileChoice{mode: playerProfileAuto}
	}
	return playerProfileChoice{mode: playerProfileGame, executable: filepath.Clean(c.executable)}
}

func (c playerProfileChoice) equal(other playerProfileChoice) bool {
	if c.mode != other.mode {
		return false
	}
	if c.mode != playerProfileGame {
		return true
	}
	return strings.EqualFold(filepath.Clean(c.executable), filepath.Clean(other.executable))
}

func (c playerProfileChoice) resolve(profiles profileSet, auto int) int {
	switch c.mode {
	case playerProfileDefault:
		return 0
	case playerProfileGame:
		if idx := profiles.profileIndex(c.executable); idx > 0 {
			return idx
		}
	}
	if auto < 0 || auto > len(profiles.Games) {
		return 0
	}
	return auto
}

// playerProfilesSnapshot is an immutable view of the four controller slots and
// saved profiles published by the SDL thread for the quick switcher dialog.
type playerProfilesSnapshot struct {
	ctx       context.Context
	wake      func()
	connected [maxPlayers]bool
	active    int
	choices   [maxPlayers]playerProfileChoice
	resolved  [maxPlayers]int
	names     []string
	execs     []string
}

func (s *playerProfilesSnapshot) options() []string {
	if s == nil {
		return []string{"Automatic", "Default profile"}
	}
	out := make([]string, 0, len(s.names)+1)
	out = append(out, "Automatic")
	if len(s.names) == 0 {
		out = append(out, "Default profile")
		return out
	}
	return append(out, s.names...)
}

func (s *playerProfilesSnapshot) choiceIndex(slot int) int {
	if s == nil || slot < 0 || slot >= maxPlayers {
		return 0
	}
	c := s.choices[slot]
	switch c.mode {
	case playerProfileDefault:
		return 1
	case playerProfileGame:
		target := filepath.Clean(c.executable)
		for i := 1; i < len(s.execs); i++ {
			if strings.EqualFold(target, filepath.Clean(s.execs[i])) {
				return i + 1
			}
		}
		if r := s.resolved[slot]; r > 0 && r < len(s.execs) {
			return r + 1
		}
	}
	return 0
}

func (s *playerProfilesSnapshot) choiceForRow(row int) playerProfileChoice {
	switch {
	case row <= 0:
		return playerProfileChoice{mode: playerProfileAuto}
	case row == 1:
		return playerProfileChoice{mode: playerProfileDefault}
	case s != nil && row-1 < len(s.execs) && s.execs[row-1] != "":
		return playerProfileChoice{mode: playerProfileGame, executable: s.execs[row-1]}
	default:
		return playerProfileChoice{mode: playerProfileAuto}
	}
}

func (s *playerProfilesSnapshot) hasOverride() bool {
	if s == nil {
		return false
	}
	for _, c := range s.choices {
		if c.mode != playerProfileAuto {
			return true
		}
	}
	return false
}

func (s *playerProfilesSnapshot) autoSummary() string {
	if s == nil || len(s.names) <= 1 {
		return "Save game profiles in Controller profiles to switch between them here."
	}
	current := "Default profile"
	if s.active >= 0 && s.active < len(s.names) {
		current = s.names[s.active]
	}
	return fmt.Sprintf("Automatic follows the foreground game (currently %s).", current)
}

func (s *playerProfilesSnapshot) slotLabel(slot int) string {
	if s != nil && slot >= 0 && slot < maxPlayers && s.connected[slot] {
		return fmt.Sprintf("Pad %d  ·  Connected", slot+1)
	}
	return fmt.Sprintf("Pad %d  ·  Not connected", slot+1)
}

func (s *playerProfilesSnapshot) choiceName(c playerProfileChoice) string {
	switch c.mode {
	case playerProfileAuto:
		return "Automatic"
	case playerProfileDefault:
		return "Default profile"
	case playerProfileGame:
		if s != nil {
			target := filepath.Clean(c.executable)
			for i := 1; i < len(s.execs); i++ {
				if strings.EqualFold(target, filepath.Clean(s.execs[i])) && i < len(s.names) {
					return s.names[i]
				}
			}
		}
		return filepath.Base(c.executable)
	}
	return "Automatic"
}

type playerProfileUpdate struct {
	set    [maxPlayers]bool
	choice [maxPlayers]playerProfileChoice
	reset  bool
}

var (
	livePlayerProfiles   atomic.Pointer[playerProfilesSnapshot]
	playerProfilePending atomic.Bool
	playerProfileQueue   struct {
		mu     sync.Mutex
		update playerProfileUpdate
	}
)

func requestSlotProfile(slot int, choice playerProfileChoice) {
	if slot < 0 || slot >= maxPlayers {
		return
	}
	choice = choice.normalized()
	playerProfileQueue.mu.Lock()
	playerProfileQueue.update.set[slot] = true
	playerProfileQueue.update.choice[slot] = choice
	playerProfilePending.Store(true)
	playerProfileQueue.mu.Unlock()
	wakePlayerProfiles()
}

func requestResetSlotProfiles() {
	playerProfileQueue.mu.Lock()
	playerProfileQueue.update = playerProfileUpdate{reset: true}
	playerProfilePending.Store(true)
	playerProfileQueue.mu.Unlock()
	wakePlayerProfiles()
}

func takePlayerProfileUpdate() (playerProfileUpdate, bool) {
	if !playerProfilePending.Load() {
		return playerProfileUpdate{}, false
	}
	playerProfileQueue.mu.Lock()
	update := playerProfileQueue.update
	playerProfileQueue.update = playerProfileUpdate{}
	playerProfilePending.Store(false)
	playerProfileQueue.mu.Unlock()
	return update, true
}

func clearPlayerProfileRequests() {
	playerProfilePending.Store(false)
	playerProfileQueue.mu.Lock()
	playerProfileQueue.update = playerProfileUpdate{}
	playerProfileQueue.mu.Unlock()
}

func wakePlayerProfiles() {
	if snap := livePlayerProfiles.Load(); snap != nil && snap.wake != nil {
		snap.wake()
		return
	}
	wakeTest()
}

func (g *controllerGroup) resolvedProfile(slot int) int {
	if slot < 0 || slot >= maxPlayers {
		return 0
	}
	return g.choices[slot].resolve(g.profiles, g.active)
}

// selectedProfile returns the active profile index for the selected controller,
// falling back to the foreground-matched profile when no controller is selected.
func (g *controllerGroup) selectedProfile() int {
	if g.selected >= 0 && g.selected < maxPlayers {
		return g.players[g.selected].active
	}
	return g.active
}

func (g *controllerGroup) pruneChoices() {
	for i := range g.choices {
		c := g.choices[i].normalized()
		if c.mode == playerProfileGame {
			idx := g.profiles.profileIndex(c.executable)
			if idx == 0 {
				c = playerProfileChoice{mode: playerProfileAuto}
			} else {
				// Canonicalize onto the saved primary executable in case an alias matched.
				c.executable = filepath.Clean(g.profiles.at(idx).Executable)
			}
		}
		g.choices[i] = c
	}
}

func (g *controllerGroup) applySlotProfile(slot int, force bool) {
	s := &g.players[slot]
	want := g.resolvedProfile(slot)
	if !force && s.active == want {
		return
	}
	if s.device == nil {
		s.active = want
		return
	}
	s.resetProfile(want)
	if g.editing {
		s.armEditorReturn(s.engine.buttons)
	}
}

func (g *controllerGroup) applySlotProfiles(force bool) {
	for i := range g.players {
		g.applySlotProfile(i, force)
	}
}

func (g *controllerGroup) setSlotProfile(slot int, choice playerProfileChoice) {
	if slot < 0 || slot >= maxPlayers {
		return
	}
	choice = choice.normalized()
	if choice.mode == playerProfileGame {
		idx := g.profiles.profileIndex(choice.executable)
		if idx == 0 {
			choice = playerProfileChoice{mode: playerProfileAuto}
		} else {
			choice.executable = filepath.Clean(g.profiles.at(idx).Executable)
		}
	}
	changed := !g.choices[slot].equal(choice)
	g.choices[slot] = choice
	before := g.players[slot].active
	g.applySlotProfile(slot, false)
	if changed || g.players[slot].active != before {
		g.publishPlayerProfiles()
	}
}

func (g *controllerGroup) resetSlotProfiles() {
	changed := false
	for i := range g.choices {
		if g.choices[i].mode != playerProfileAuto {
			g.choices[i] = playerProfileChoice{mode: playerProfileAuto}
			changed = true
		}
		before := g.players[i].active
		g.applySlotProfile(i, false)
		if g.players[i].active != before {
			changed = true
		}
	}
	if changed {
		g.publishPlayerProfiles()
	}
}

func (g *controllerGroup) drainPlayerProfileRequests() {
	update, ok := takePlayerProfileUpdate()
	if !ok {
		return
	}
	if update.reset {
		g.resetSlotProfiles()
	}
	for i := range maxPlayers {
		if update.set[i] {
			g.setSlotProfile(i, update.choice[i])
		}
	}
}

func (g *controllerGroup) publishPlayerProfiles() {
	names := g.profiles.profileNames()
	execs := make([]string, len(g.profiles.Games)+1)
	for i, p := range g.profiles.Games {
		execs[i+1] = filepath.Clean(p.Executable)
	}
	snap := &playerProfilesSnapshot{
		ctx:     g.ctx,
		wake:    g.wake,
		active:  g.active,
		choices: g.choices,
		names:   slices.Clone(names),
		execs:   execs,
	}
	for i := range g.players {
		snap.connected[i] = g.players[i].device != nil
		snap.resolved[i] = g.resolvedProfile(i)
	}
	livePlayerProfiles.Store(snap)
	notifyPlayerProfilesDialog()
}
