package standalone

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"maps"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"unicode"
)

const profilesFile = "standalone-profiles.json"
const maxProfileBytes = 32 << 20

var errProfileSize = errors.New("PadRelay’s profiles file is too large or complex. Restore a backup or keep fewer games in this file")

// Even a small file full of empty objects or nulls can inflate into
// millions of profiles on decode. Count those only for unusually large files.
// Apply the same guard when saving so that every saved file can be reopened.
func checkProfileSize(data []byte) error {
	const maxRecords = 1 << 18
	if len(data) > maxProfileBytes || len(data) >= maxRecords && bytes.Count(data, []byte("{"))+bytes.Count(data, []byte("null")) > maxRecords {
		return errProfileSize
	}
	return nil
}

type buttonMode string

const (
	modeStart       buttonMode = "press"
	modeRelease     buttonMode = "release"
	modeEdges       buttonMode = "press-release"
	modeHeld        buttonMode = "held"
	modeToggle      buttonMode = "toggle"
	modeRapidHeld   buttonMode = "rapid-held"
	modeRapidToggle buttonMode = "rapid-toggle"
	modeTap         buttonMode = "tap"
	modeLong        buttonMode = "long"
	defaultDelay               = 250
	minDelay                   = 50
	maxDelay                   = 3000
)

var buttonModes = []buttonMode{modeHeld, modeToggle, modeRapidHeld, modeRapidToggle, modeTap, modeLong, modeDouble, modeStart, modeRelease, modeEdges}

const (
	defaultRate = 10
	minRate     = 1
	maxRate     = 25
)

const modeDouble buttonMode = "double"

type binding struct {
	Also   string     `json:"also,omitempty"`
	Delay  int        `json:"delayMs,omitempty"`
	Output string     `json:"output"`
	Mode   buttonMode `json:"mode"`
	Rate   int        `json:"rate,omitempty"`
}

type axisTarget string

const (
	targetOff        axisTarget = "off"
	targetLeftStick  axisTarget = "left-stick"
	targetRightStick axisTarget = "right-stick"
	targetLeftTrig   axisTarget = "left-trigger"
	targetRightTrig  axisTarget = "right-trigger"
	targetMouse      axisTarget = "mouse"
	targetClickPad   axisTarget = "click-d-pad"
	targetDPad       axisTarget = "d-pad"
)

const (
	leftStick = iota
	rightStick
	leftTrigger
	rightTrigger
	leftPad
	rightPad
	gyro
)

type axisSource struct {
	id, label string
	targets   []axisTarget
}

var axisSources = []axisSource{
	{"left-stick", "Left stick", []axisTarget{targetLeftStick, targetRightStick, targetOff, targetDPad, targetMouse}},
	{"right-stick", "Right stick", []axisTarget{targetRightStick, targetLeftStick, targetOff, targetDPad, targetMouse}},
	{"left-trigger", "Left trigger", []axisTarget{targetLeftTrig, targetRightTrig, targetOff}},
	{"right-trigger", "Right trigger", []axisTarget{targetRightTrig, targetLeftTrig, targetOff}},
	{"left-pad", "Left trackpad", []axisTarget{targetOff, targetMouse, targetLeftStick, targetRightStick, targetDPad, targetClickPad}},
	{"right-pad", "Right trackpad", []axisTarget{targetOff, targetMouse, targetLeftStick, targetRightStick, targetDPad, targetClickPad}},
	{"gyro", "Gyro", []axisTarget{targetOff, targetMouse, targetLeftStick, targetRightStick}},
}

type curve string

const (
	curveLinear     curve = "linear"
	curvePrecision  curve = "precision"
	curveAggressive curve = "aggressive"
)

var curves = []curve{curveLinear, curvePrecision, curveAggressive}

type axisOptions struct {
	Soft        int        `json:"soft,omitempty"`
	Target      axisTarget `json:"target"`
	Deadzone    int        `json:"deadzone"`
	Sensitivity int        `json:"sensitivity"`
	Curve       curve      `json:"curve"`
	InvertX     bool       `json:"invertX,omitempty"`
	InvertY     bool       `json:"invertY,omitempty"`
	Threshold   int        `json:"threshold,omitempty"`
	Activation  string     `json:"activation,omitempty"`
}

type profile struct {
	Title               string                 `json:"title,omitempty"`
	GameRumbleReduction int                    `json:"gameRumbleReduction,omitempty"`
	Sets                []actionSet            `json:"sets,omitempty"`
	Executable          string                 `json:"executable,omitempty"`
	Aliases             []string               `json:"aliases,omitempty"`
	Bindings            map[string]binding     `json:"bindings,omitempty"`
	Axes                map[string]axisOptions `json:"axes,omitempty"`
}

type profileSet struct {
	// Local preference across all games, excluded from shared layouts.
	BatteryAlert int                           `json:"batteryAlert,omitempty"`
	Calibration  [maxPlayers]deviceCalibration `json:"calibration,omitzero"`
	Default      profile                       `json:"default"`
	Games        []profile                     `json:"games,omitempty"`
}

func newProfile(executable string) profile {
	return profile{Executable: executable, Bindings: make(map[string]binding), Axes: make(map[string]axisOptions)}
}

// A draft, a saved snapshot and each game's controls must be independently
// editable, including the overrides in nested action sets.
func (p profile) clone() profile {
	p.Aliases = slices.Clone(p.Aliases)
	p.Bindings = maps.Clone(p.Bindings)
	p.Axes = maps.Clone(p.Axes)
	p.Sets = slices.Clone(p.Sets)
	for i := range p.Sets {
		p.Sets[i].Bindings = maps.Clone(p.Sets[i].Bindings)
		p.Sets[i].Axes = maps.Clone(p.Sets[i].Axes)
	}
	return p
}

func (s profileSet) clone() profileSet {
	s.Default = s.Default.clone()
	s.Games = slices.Clone(s.Games)
	for i := range s.Games {
		s.Games[i] = s.Games[i].clone()
	}
	return s
}

func (p profile) displayName() string {
	if p.Executable == "" {
		return "Default profile"
	}
	if title := strings.TrimSpace(p.Title); title != "" && !strings.ContainsAny(title, "\r\n\x00") {
		return title
	}
	return filepath.Base(p.Executable)
}

func (p profile) binding(i int) binding {
	id := sources[i].id
	if b, ok := p.Bindings[id]; ok {
		return b
	}
	out := id
	if a, ok := actionIndex[out]; !ok || actions[a].kind != outputXboxButton {
		out = ""
	}
	if id == "lpad-click" {
		out = ""
	}
	for _, prefix := range []string{"lpad-", "rpad-"} {
		if direction, ok := strings.CutPrefix(id, prefix); ok {
			switch direction {
			case "up", "down", "left", "right":
				out = direction
			}
		}
	}
	return binding{Output: out, Mode: modeHeld, Rate: defaultRate}
}

func (p profile) axis(i int) axisOptions {
	s := axisSources[i]
	if a, ok := p.Axes[s.id]; ok {
		return a
	}
	a := axisOptions{Target: s.targets[0], Sensitivity: 100, Curve: curveLinear, Threshold: 70}
	if i == leftPad || i == rightPad {
		a.Deadzone = 18
	}
	if i == gyro {
		a.Deadzone = 4
	}
	return a
}

func loadProfiles(path string) (profileSet, error) {
	file, err := os.Open(path)
	if errors.Is(err, os.ErrNotExist) {
		return profileSet{Default: newProfile("")}, nil
	}
	if err != nil {
		return profileSet{}, err
	}
	defer file.Close()
	info, err := file.Stat()
	if err != nil {
		return profileSet{}, err
	}
	if !info.Mode().IsRegular() {
		return profileSet{}, errors.New("PadRelay’s profiles must be stored in a regular file")
	}
	if info.Size() > maxProfileBytes {
		return profileSet{}, errProfileSize
	}
	data, err := io.ReadAll(io.LimitReader(file, maxProfileBytes+1))
	if err != nil {
		return profileSet{}, err
	}
	return parseProfiles(data)
}

func parseProfiles(data []byte) (profileSet, error) {
	if err := checkProfileSize(data); err != nil {
		return profileSet{}, err
	}
	// Every saved database has a default profile, even when its controls
	// are empty. A shared layout or settings file must never load as a reset.
	var saved struct {
		BatteryAlert int                           `json:"batteryAlert"`
		Calibration  [maxPlayers]deviceCalibration `json:"calibration,omitzero"`
		Default      *profile                      `json:"default"`
		Games        []profile                     `json:"games"`
	}
	if err := json.Unmarshal(data, &saved); err != nil {
		return profileSet{}, err
	}
	if saved.Default == nil {
		return profileSet{}, errors.New("PadRelay’s profiles file is missing the default profile. Restore a backup of " + profilesFile)
	}
	set := profileSet{Default: *saved.Default, Games: saved.Games, BatteryAlert: saved.BatteryAlert, Calibration: saved.Calibration}
	if err := set.validate(); err != nil {
		return profileSet{}, err
	}
	return set, nil
}

func (s profileSet) validate() error {
	for _, cal := range s.Calibration {
		if err := cal.validate(); err != nil {
			return err
		}
	}
	if s.BatteryAlert < 0 || s.BatteryAlert > 50 || s.BatteryAlert%5 != 0 {
		return errors.New("choose a battery alert in 5% steps from 5% to 50%, or turn it off")
	}
	if s.Default.Executable != "" || len(s.Default.Aliases) != 0 {
		return errors.New("the default profile cannot be assigned to a game")
	}
	if err := s.Default.validate(); err != nil {
		return fmt.Errorf("default profile: %w", err)
	}
	assigned := make(map[string]bool, len(s.Games))
	for i, p := range s.Games {
		for _, path := range append([]string{p.Executable}, p.Aliases...) {
			if !validExecutable(path) {
				return fmt.Errorf("choose a Windows executable for game profile %d", i+1)
			}
			key := strings.Map(foldPathRune, filepath.Clean(path))
			if assigned[key] {
				return fmt.Errorf("%s is assigned more than once", filepath.Base(path))
			}
			assigned[key] = true
		}
		if err := p.validate(); err != nil {
			return fmt.Errorf("%s: %w", filepath.Base(p.Executable), err)
		}
	}
	return nil
}

func (p profile) validate() error {
	if p.GameRumbleReduction < 0 || p.GameRumbleReduction > 100 || p.GameRumbleReduction%25 != 0 {
		return errors.New("choose a valid game vibration strength")
	}
	for i, s := range p.Sets {
		idx, ok := sourceIndex[s.Hold]
		if !ok || !canActivate(sources[idx]) || strings.TrimSpace(s.Name) == "" || strings.EqualFold(s.Name, "Base") {
			return fmt.Errorf("choose a valid name and hold button for set %d", i+1)
		}
		if s.Second != "" {
			j, ok := sourceIndex[s.Second]
			if !ok || !canActivate(sources[j]) || s.Second == s.Hold {
				return fmt.Errorf("%s needs two different buttons", s.Name)
			}
		}
		if s.HoldMS < 0 || s.HoldMS > 3000 {
			return fmt.Errorf("%s hold time must be 0–3000 ms", s.Name)
		}
		if s.Notice < 0 || s.Notice > 4 {
			return errors.New("invalid notification position")
		}
		if err := s.validateFeedback(); err != nil {
			return fmt.Errorf("%s: %w", s.Name, err)
		}
		for _, prior := range p.Sets[:i] {
			if prior.mask() == s.mask() || strings.EqualFold(prior.Name, s.Name) {
				return errors.New("each action set needs a unique name and button combination")
			}
		}
		if err := p.effective(i + 1).validate(); err != nil {
			return fmt.Errorf("%s: %w", s.Name, err)
		}
	}
	for id, b := range p.Bindings {
		i, exists := sourceIndex[id]
		_, validOutput := actionIndex[b.Output]
		if _, ok := actionIndex[b.Also]; !ok || (b.Also != "" && (b.Output == "" || b.Also == b.Output)) {
			return fmt.Errorf("choose distinct outputs for %s", id)
		}
		if !exists || !validOutput || !slices.Contains(buttonModes, b.Mode) {
			return fmt.Errorf("invalid button binding for %s", id)
		}
		if b.Also == "open-editor" || b.Output == "open-editor" && (b.Also != "" || b.Mode != modeHeld) {
			return fmt.Errorf("use Open PadRelay editor on its own with a normal press for %s", sources[i].label)
		}
		if (b.Mode == modeLong || b.Mode == modeTap || b.Mode == modeDouble) && b.Delay != 0 && (b.Delay < minDelay || b.Delay > maxDelay) {
			return fmt.Errorf("%s needs a delay of 50–3000 ms", sources[i].label)
		}
		if isRapid(b.Mode) && (b.Rate < minRate || b.Rate > maxRate) {
			return fmt.Errorf("choose %d–%d presses per second for %s", minRate, maxRate, sources[i].label)
		}
	}
	for id, a := range p.Axes {
		i := slices.IndexFunc(axisSources, func(source axisSource) bool { return source.id == id })
		if i < 0 || !slices.Contains(axisSources[i].targets, a.Target) || !slices.Contains(curves, a.Curve) {
			return fmt.Errorf("invalid settings for %s", id)
		}
		if a.Deadzone < 0 || a.Deadzone > 95 || a.Sensitivity < 1 || a.Sensitivity > 300 {
			return fmt.Errorf("%s needs a deadzone of 0–95%% and sensitivity of 1–300%%", axisSources[i].label)
		}
		if (i == leftTrigger || i == rightTrigger) && (a.Threshold < 1 || a.Threshold > 100 || a.Soft < 0 || a.Soft >= a.Threshold) {
			return fmt.Errorf("%s needs a full pull above the soft pull and at most 100%%", axisSources[i].label)
		}
		if _, valid := sourceIndex[a.Activation]; i == gyro && a.Activation != "" && !valid {
			return errors.New("invalid gyro activation button")
		}
	}
	return nil
}

func (s profileSet) save(path string) error {
	if err := s.validate(); err != nil {
		return err
	}
	data, err := json.MarshalIndent(s, "", "  ")
	if err != nil {
		return err
	}
	if err := checkProfileSize(data); err != nil {
		return err
	}
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		return err
	}
	if err := prepareBackupBeforeSave(path); err != nil {
		return err
	}
	if err := writeAtomic(path, data); err != nil {
		return err
	}
	recordProfileBackup(path, data)
	return nil
}

func writeAtomic(path string, data []byte) error {
	tmp, err := os.CreateTemp(filepath.Dir(path), "PadRelay-*.tmp")
	if err != nil {
		return err
	}
	defer os.Remove(tmp.Name())
	_, writeErr := tmp.Write(data)
	if err := errors.Join(writeErr, tmp.Close()); err != nil {
		return err
	}
	return os.Rename(tmp.Name(), path)
}

func validExecutable(path string) bool {
	return filepath.IsAbs(path) && strings.EqualFold(filepath.Ext(path), ".exe") &&
		!strings.ContainsAny(strings.TrimPrefix(path, `\\?\`), "*?<>|\"\x00\r\n")
}

// Use the smallest rune in each EqualFold group for the validation map.
// Uppercasing alone misses pairs such as ß and ẞ in localized game names.
func foldPathRune(r rune) rune {
	for {
		next := unicode.SimpleFold(r)
		if next <= r {
			return next
		}
		r = next
	}
}

func (s profileSet) profileIndex(path string) int {
	if !validExecutable(path) {
		return 0
	}
	path = filepath.Clean(path)
	matches := func(file string) bool { return strings.EqualFold(path, filepath.Clean(file)) }
	for i := range s.Games {
		p := &s.Games[i]
		if matches(p.Executable) || slices.ContainsFunc(p.Aliases, matches) {
			return i + 1
		}
	}
	return 0
}

// The scanner ranks candidates. Prefer the first one with a saved profile
// if an older installation has different controls for two game editions.
func (s profileSet) gameIndex(paths []string) int {
	for _, path := range paths {
		if i := s.profileIndex(path); i != 0 {
			return i
		}
	}
	return 0
}

func (s *profileSet) at(i int) *profile {
	if i == 0 {
		return &s.Default
	}
	return &s.Games[i-1]
}

type actionSet struct {
	OnSound   string                 `json:"onSound,omitempty"`
	OffSound  string                 `json:"offSound,omitempty"`
	Vibration int                    `json:"vibration,omitempty"`
	PulseMS   int                    `json:"pulseMs,omitempty"`
	Notice    int                    `json:"notice,omitempty"`
	Second    string                 `json:"second,omitempty"`
	Latch     bool                   `json:"toggle,omitempty"`
	HoldMS    int                    `json:"holdMs,omitempty"`
	Name      string                 `json:"name"`
	Hold      string                 `json:"hold"`
	Bindings  map[string]binding     `json:"bindings,omitempty"`
	Axes      map[string]axisOptions `json:"axes,omitempty"`
}

func (p profile) effective(index int) profile {
	if index == 0 {
		p.Sets = nil
		return p
	}
	s := p.Sets[index-1]
	out := p
	out.Sets = nil
	out.Bindings = make(map[string]binding, len(p.Bindings))
	out.Axes = make(map[string]axisOptions, len(p.Axes))
	maps.Copy(out.Bindings, p.Bindings)
	maps.Copy(out.Axes, p.Axes)
	maps.Copy(out.Bindings, s.Bindings)
	maps.Copy(out.Axes, s.Axes)
	return out
}

func (a axisOptions) softThreshold() int {
	if a.Soft != 0 {
		return a.Soft
	}
	return max(0, min(15, a.Threshold-1))
}

func canActivate(s buttonSource) bool {
	return s.button != synthetic || s.id == "lt" || s.id == "rt" || s.id == "lt-soft" || s.id == "rt-soft" || strings.HasSuffix(s.id, "-touch")
}
