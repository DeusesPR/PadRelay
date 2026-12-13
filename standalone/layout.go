package standalone

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"
	"unicode"
	"unicode/utf8"
)

const layoutFormat = "padrelay-layout-1"
const maxVDF = 4 << 20
const maxLayoutRows = 4096

type layoutFile struct {
	Format   string `json:"format"`
	Title    string
	Profile  profile
	Notes    []string
	SteamVDF []byte            `json:",omitempty"`
	Sounds   map[string][]byte `json:"sounds,omitempty"`
}

// Keep repeated groups, bindings and presets in their original order.
type kv struct {
	key, value string
	children   []kv
}

func (n kv) child(k string) kv {
	for _, c := range n.children {
		if strings.EqualFold(c.key, k) {
			return c
		}
	}
	return kv{}
}
func (n kv) get(k string) string { return n.child(k).value }

func parseKV(data []byte) (kv, error) {
	bad := errors.New("invalid or incomplete Steam text layout")
	if len(data) > maxVDF || !utf8.Valid(data) || bytes.IndexByte(data, 0) >= 0 {
		return kv{}, bad
	}
	data = bytes.TrimPrefix(data, []byte("\xef\xbb\xbf"))
	root := kv{}
	stack := []*kv{&root}
	key := ""
	count := 0
	for len(data) > 0 {
		data = bytes.TrimLeft(data, " \t\r\n")
		if len(data) == 0 {
			break
		}
		if bytes.HasPrefix(data, []byte("//")) {
			_, data, _ = bytes.Cut(data, []byte("\n"))
			continue
		}
		count++
		if count > 160000 {
			return kv{}, bad
		}
		parent := stack[len(stack)-1]
		var tok string
		switch data[0] {
		case '{':
			if key == "" || len(stack) > 48 {
				return kv{}, bad
			}
			parent.children = append(parent.children, kv{key: key})
			stack = append(stack, &parent.children[len(parent.children)-1])
			key = ""
			data = data[1:]
			continue
		case '}':
			if key != "" || len(stack) == 1 {
				return kv{}, bad
			}
			stack = stack[:len(stack)-1]
			data = data[1:]
			continue
		case '"':
			data = data[1:]
			var b strings.Builder
			for len(data) > 0 && data[0] != '"' {
				if data[0] == '\\' && len(data) > 1 && (data[1] == '\\' || data[1] == '"') {
					data = data[1:]
				}
				b.WriteByte(data[0])
				data = data[1:]
			}
			if len(data) == 0 {
				return kv{}, bad
			}
			data = data[1:]
			tok = b.String()
		default:
			i := bytes.IndexAny(data, " \t\r\n{}\"")
			if i < 0 {
				i = len(data)
			}
			tok = string(data[:i])
			data = data[i:]
		}
		if key == "" {
			if tok == "" {
				return kv{}, bad
			}
			key = strings.ToLower(tok)
		} else {
			parent.children = append(parent.children, kv{key: key, value: tok})
			key = ""
		}
	}
	if key != "" || len(stack) != 1 || len(root.children) != 1 {
		return kv{}, bad
	}
	return root.children[0], nil
}

// A layout carries controls only. Never copy a game's local file paths or
// its profile title to another game or a shared layout.
func (p profile) portable() profile {
	p.Executable, p.Aliases, p.Title = "", nil, ""
	return p
}

// A short JSON array of empty objects can expand to millions of action
// sets before profile validation runs. Bound complex documents first.
// Ordinary exports, even with large base64 sounds, need only one decode.
func boundedLayout(data []byte) bool {
	if bytes.Count(data, []byte{','}) < maxLayoutRows {
		return true
	}
	d := json.NewDecoder(bytes.NewReader(data))
	// Allow room for each control's fields and the surrounding set.
	for objects, tokens := 0, 0; objects <= maxLayoutRows*3 && tokens <= maxLayoutRows*32; tokens++ {
		t, err := d.Token()
		if err != nil {
			return err == io.EOF
		}
		if t == json.Delim('{') || t == nil {
			objects++
		}
	}
	return false
}

func decodeLayout(data []byte) (layoutFile, error) {
	if len(data) > 2*maxVDF || bytes.IndexByte(data, 0) >= 0 || !utf8.Valid(data) {
		return layoutFile{}, errors.New("invalid layout file")
	}
	if !boundedLayout(data) {
		return layoutFile{}, errors.New("this layout is too complex or damaged. Ask for a fresh export")
	}
	// Distinguish an explicit empty profile (original controls) from missing
	// controls, and bound the preview text before decoding its string slice.
	var doc struct {
		layoutFile
		Profile *profile
		Notes   json.RawMessage
	}
	d := json.NewDecoder(bytes.NewReader(data))
	d.DisallowUnknownFields()
	if err := d.Decode(&doc); err != nil || d.Decode(new(json.RawMessage)) != io.EOF || doc.Profile == nil {
		return layoutFile{}, errors.New("choose a PadRelay layout exported as JSON")
	}
	l := doc.layoutFile
	l.Profile = *doc.Profile
	if len(doc.Notes) > 128<<10 || len(doc.Notes) > 0 && json.Unmarshal(doc.Notes, &l.Notes) != nil {
		return layoutFile{}, errors.New("invalid layout notes")
	}
	if err := l.validate(); err != nil {
		return layoutFile{}, err
	}
	if strings.TrimSpace(l.Title) == "" {
		l.Title = "Untitled layout"
	}
	return l, nil
}

func readLayout(path string) (layoutFile, error) {
	ext := filepath.Ext(path)
	var limit int64
	switch {
	case strings.EqualFold(ext, ".json"):
		limit = 2 * maxVDF
	case strings.EqualFold(ext, ".vdf"):
		limit = maxVDF
	default:
		return layoutFile{}, errLayoutFile
	}
	data, _, err := readLocalLayoutFile(path, limit)
	if err != nil {
		return layoutFile{}, err
	}
	if strings.EqualFold(ext, ".vdf") {
		return convertSteam(data)
	}
	return decodeLayout(data)
}

func layoutLabel(s string) bool {
	return utf8.RuneCountInString(s) <= 128 && strings.IndexFunc(s, func(r rune) bool {
		return unicode.IsControl(r) || r >= 0x2028 && r <= 0x202e || r >= 0x2066 && r <= 0x2069
	}) < 0
}

func (l layoutFile) validate() error {
	if l.Format != layoutFormat || l.Profile.Executable != "" || len(l.Profile.Aliases) != 0 || l.Profile.Title != "" || len(l.SteamVDF) > maxVDF {
		return errors.New("expected a portable PadRelay layout")
	}
	if !layoutLabel(l.Title) || len(l.Notes) > 128 {
		return errors.New("invalid layout name or notes")
	}
	for _, note := range l.Notes {
		if utf8.RuneCountInString(note) > 512 || strings.ContainsRune(note, 0) {
			return errors.New("invalid layout note")
		}
	}
	rows := len(l.Notes)
	for _, set := range l.Profile.Sets {
		if !layoutLabel(set.Name) {
			return errors.New("invalid set name")
		}
		rows += 2 + len(set.Bindings) + len(set.Axes)
		if rows > maxLayoutRows {
			return errors.New("too many controls to preview in one layout")
		}
	}
	if err := l.Profile.validate(); err != nil {
		if !layoutLabel(err.Error()) {
			return errors.New("this layout has invalid controls. Check its buttons and shortcuts before sharing")
		}
		return err
	}
	return l.validateSounds()
}

func (l layoutFile) encode() ([]byte, error) {
	l.Profile = l.Profile.portable()
	if err := l.validate(); err != nil {
		return nil, err
	}
	data, err := json.MarshalIndent(l, "", "  ")
	if err != nil {
		return nil, err
	}
	if len(data) > 2*maxVDF {
		return nil, errors.New("this layout exceeds 8 MB. Try exporting without custom sounds")
	}
	return data, nil
}

func (l layoutFile) saveCopy(dir string) (string, error) {
	data, err := l.encode()
	if err != nil {
		return "", err
	}
	if err = os.MkdirAll(dir, 0700); err != nil {
		return "", err
	}
	// The title is also used for the file shown by Open folder. Always
	// create a new file, even if a second layout has the same name.
	stem := strings.Map(func(r rune) rune {
		if r < 32 || strings.ContainsRune("\\/:*?\"<>|", r) {
			return '-'
		}
		return r
	}, l.Title)
	stem = strings.TrimSpace(stem)
	if name := []rune(stem); len(name) > 48 {
		stem = string(name[:48])
	}
	if stem != "" {
		stem += "-"
	}
	f, err := os.CreateTemp(dir, "Layout-"+stem+"*.json")
	if err != nil {
		return "", err
	}
	_, err = f.Write(data)
	err = errors.Join(err, f.Close())
	if err != nil {
		_ = os.Remove(f.Name())
		return "", err
	}
	return f.Name(), nil
}

func describeBinding(v binding) string {
	if v.Output == "" {
		return "Off"
	}
	label := func(id string) string { return strings.TrimSuffix(actions[actionIndex[id]].label, " (full press)") }
	out := label(v.Output)
	if v.Also != "" {
		out += " + " + label(v.Also)
	}
	switch v.Mode {
	case modeRapidHeld, modeRapidToggle:
		mode, unit := "Rapid", "presses"
		if v.Mode == modeRapidToggle {
			mode = "Rapid (toggle)"
		}
		if v.Rate == 1 {
			unit = "press"
		}
		return fmt.Sprintf("%s   ·   %s, %d %s per second", out, mode, v.Rate, unit)
	case modeHeld:
		return out + "   ·   Normal"
	case modeToggle:
		return out + "   ·   Toggle"
	case modeTap, modeLong, modeDouble:
		ms := v.Delay
		if ms == 0 {
			ms = defaultDelay
		}
		switch v.Mode {
		case modeTap:
			return fmt.Sprintf("%s   ·   Tap within %d ms", out, ms)
		case modeLong:
			return fmt.Sprintf("%s   ·   Long press, %d ms", out, ms)
		default:
			return fmt.Sprintf("%s   ·   Double press, %d ms apart", out, ms)
		}
	case modeStart:
		return out + "   ·   Once on press"
	case modeRelease:
		return out + "   ·   Once on release"
	case modeEdges:
		return out + "   ·   Once on press and release"
	}
	return out
}

type layoutLine struct {
	label, value string
	note         bool
}

func padDirection(id string) (int, bool) {
	prefix, direction, ok := strings.Cut(id, "-")
	if !ok || (prefix != "lpad" && prefix != "rpad") {
		return 0, false
	}
	side := leftPad
	if prefix == "rpad" {
		side = rightPad
	}
	switch direction {
	case "up", "down", "left", "right":
		return side, true
	}
	return side, false
}

func padDirectionsOn(target axisTarget) bool { return target == targetDPad || target == targetClickPad }

func (l layoutFile) details() []layoutLine {
	var rows []layoutLine
	add := func(label, value string) { rows = append(rows, layoutLine{label, value, false}) }
	if n := len(l.Sounds); n != 0 {
		add("Custom sounds", fmt.Sprintf("%d included", n))
	}
	if r := l.Profile.GameRumbleReduction; r != 0 {
		add("Game vibration", fmt.Sprintf("%d%%", 100-r))
	}
	for i, s := range l.Profile.Sets {
		add(s.description(), "")
		add("Feedback", s.feedbackSummary())
		p := l.Profile.effective(i + 1)
		for j, src := range sources {
			if _, ok := s.Bindings[src.id]; !ok {
				// Enabling a directional trackpad can expose base mappings that
				// were dormant and therefore hidden in the base preview.
				side, direction := padDirection(src.id)
				if !direction || !padDirectionsOn(p.axis(side).Target) || padDirectionsOn(l.Profile.axis(side).Target) {
					continue
				}
			}
			if src.id == "rt" || src.id == "lt" {
				soft := src.id + "-soft"
				if _, ok := s.Bindings[soft]; !ok && p.binding(sourceIndex[soft]).Output != "" {
					add(sources[sourceIndex[soft]].label, describeBinding(p.binding(sourceIndex[soft])))
				}
			}
			add(src.label, describeBinding(p.binding(j)))
		}
		for j, a := range axisSources {
			if _, ok := s.Axes[a.id]; ok {
				add(a.label, axisLabel(p.axis(j).Target))
			}
		}
	}
	if len(l.Notes) > 0 {
		add("What to check", "")
		for _, n := range l.Notes {
			rows = append(rows, layoutLine{n, "", true})
		}
	}
	add("Base controls", "")
	p := l.Profile
	for j, a := range axisSources {
		v := p.axis(j)
		if j == leftTrigger || j == rightTrigger {
			add(a.label, fmt.Sprintf("Analog %s   ·   Soft %d%%, full %d%%", axisLabel(v.Target), v.softThreshold(), v.Threshold))
		} else if v.Target != targetOff {
			add(a.label, axisLabel(v.Target))
		}
	}
	for j, src := range sources {
		v := p.binding(j)
		if v.Output == "" {
			continue
		}
		if side, direction := padDirection(src.id); direction && !padDirectionsOn(p.axis(side).Target) {
			continue
		}
		add(src.label, describeBinding(v))
	}
	return rows
}
func (row layoutLine) String() string {
	if row.value != "" {
		return row.label + "   →   " + row.value
	}
	if row.note {
		return "•  " + row.label
	}
	return row.label
}
func (l layoutFile) report() string {
	var b strings.Builder
	for _, row := range l.details() {
		b.WriteString(row.String() + "\r\n")
	}
	return b.String()
}
