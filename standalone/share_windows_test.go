package standalone

import (
	"bytes"
	"encoding/binary"
	"encoding/json"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"testing"

	"padrelay.local/padrelay/helper"
	"padrelay.local/padrelay/settings"
)

func TestShareLayoutBetweenPCs(t *testing.T) {
	sender, receiver := t.TempDir(), t.TempDir()
	t.Setenv("APPDATA", sender)
	wave := feedbackChime(true)
	filename := filepath.Join(sender, "private recording.wav")
	if err := os.WriteFile(filename, wave, 0600); err != nil {
		t.Fatal(err)
	}
	id, err := importFeedbackSound(filename)
	if err != nil {
		t.Fatal(err)
	}
	p := newProfile(filepath.Join(sender, "private.exe"))
	p.Title = "Private profile"
	p.Aliases = []string{filepath.Join(sender, "private alternate.exe")}
	p.GameRumbleReduction = 50
	p.Bindings["b"] = binding{Output: "x", Mode: modeHeld}
	p.Axes["right-stick"] = axisOptions{Target: targetRightStick, Curve: curvePrecision, Deadzone: 15, Sensitivity: 160}
	p.Sets = []actionSet{{Name: "Driving", Hold: "l4", Latch: true, HoldMS: 350,
		Bindings: map[string]binding{"r4": {Output: "a", Also: "key-32", Mode: modeHeld}},
		OnSound:  id, OffSound: id, Vibration: 2, PulseMS: 220}}
	l := layoutFile{Format: layoutFormat, Title: "Private layout", Profile: p, Notes: []string{"Private import notes"}, SteamVDF: []byte("Private Steam data")}
	before := p.clone()
	controls := filepath.Join(receiver, "Controls only.json")
	complete := filepath.Join(receiver, "Sunset Rally.json")
	for path, audio := range map[string]bool{controls: false, complete: true} {
		if err := l.export(path, audio); err != nil {
			t.Fatal(err)
		}
		raw, err := os.ReadFile(path)
		if err != nil {
			t.Fatal(err)
		}
		for _, secret := range []string{"private", "SteamVDF", "executable", "aliases", filepath.Base(sender)} {
			if strings.Contains(strings.ToLower(string(raw)), strings.ToLower(secret)) {
				t.Fatalf("export included %q", secret)
			}
		}
		if bytes.Contains(raw, []byte(id)) != audio {
			t.Fatalf("sound consent not respected for %s", path)
		}
	}
	if !reflect.DeepEqual(before, p) || l.Profile.Sets[0].OnSound != id {
		t.Fatal("export changed sender's controls")
	}
	t.Setenv("APPDATA", receiver)
	noAudio, err := readLayout(controls)
	if err != nil || noAudio.Profile.Sets[0].OnSound != builtInSound || noAudio.Profile.Sets[0].OffSound != builtInSound || len(noAudio.Sounds) != 0 {
		t.Fatalf("chime substitution failed: %v", err)
	}
	incoming, err := readLayout(complete)
	if err != nil {
		t.Fatal(err)
	}
	if len(incoming.Sounds) != 1 || !bytes.Equal(incoming.Sounds[id], wave) || incoming.Title != "Sunset Rally" ||
		len(incoming.Notes) != 0 || len(incoming.SteamVDF) != 0 || !reflect.DeepEqual(incoming.Profile, p.portable()) ||
		!incoming.Profile.hasDesktopActions() {
		t.Fatal("shared controls, audio or privacy mismatch")
	}
	game := newProfile(filepath.Join(receiver, "newgame.exe"))
	game.Title = "Recipient game"
	game.Aliases = []string{filepath.Join(receiver, "other.exe")}
	dst := hiddenEditor(t, profileSet{Default: newProfile(""), Games: []profile{game}})
	dst.profile = 1
	library := dst.layoutLibrary(filepath.Join(receiver, "layouts"))
	hiddenDialog(t, library, libraryTemplate(), layoutProc)
	if library.exportTitle() != "" {
		t.Fatal("game or executable name offered as a shared file name")
	}
	library.text(layoutName, "Game night")
	if library.exportTitle() != "Game night" || windowText(library.style.control(layoutTitle)) != "Game night" {
		t.Fatal("edited name not reflected in the preview and file picker")
	}
	library.appendPath(complete, "Preview   ·   Sunset Rally.json")
	if library.selected.Title != "Sunset Rally" || dst.dirty {
		t.Fatal("import did not preview cleanly")
	}
	if _, err := os.Stat(feedbackDirectory(false)); !os.IsNotExist(err) {
		t.Fatal("preview installed audio")
	}
	// Re-export a preview before it has been installed on this PC.
	if err := library.selected.export(filepath.Join(receiver, "Shared again.json"), true); err != nil {
		t.Fatal(err)
	}
	if err := library.selected.installSounds(); err != nil {
		t.Fatal(err)
	}
	savedWave, err := storedFeedbackSound(id)
	if err != nil || !bytes.Equal(savedWave, wave) || feedbackSoundName(id) != "Custom sound" {
		t.Fatal("audio changed in transfer or original filename leaked")
	}
	dst.useLayout(library.selected.Profile)
	dst.syncDraft()
	if !dst.dirty {
		t.Fatal("shared layout was not staged for testing")
	}
	path := filepath.Join(receiver, "profiles.json")
	if err := dst.profiles.save(path); err != nil {
		t.Fatal(err)
	}
	reloaded, err := loadProfiles(path)
	if err != nil {
		t.Fatal(err)
	}
	got := reloaded.Games[0]
	if got.Executable != game.Executable || got.Title != game.Title || !reflect.DeepEqual(got.Aliases, game.Aliases) || !reflect.DeepEqual(got.portable(), p.portable()) {
		t.Fatal("recipient lost game association or controls after save and reload")
	}
}

func TestShareRequiresExplicitControlsAndBoundedText(t *testing.T) {
	if boundedLayout([]byte("["+strings.Repeat("{},", 15000)+"null]")) ||
		boundedLayout([]byte("["+strings.Repeat("null,", 15000)+"null]")) ||
		!boundedLayout([]byte("[\""+strings.Repeat(",", 15000)+"\"]")) {
		t.Fatal("layout structure limits should count JSON objects, not commas in labels")
	}
	path := filepath.Join(t.TempDir(), "sender.json")
	accepts := func(doc string) bool {
		t.Helper()
		if err := os.WriteFile(path, []byte(doc), 0600); err != nil {
			t.Fatal(err)
		}
		_, err := readLayout(path)
		return err == nil
	}
	prefix := "{\"format\":\"padrelay-layout-1\""
	if !accepts(prefix + ",\"Profile\":{}}") {
		t.Fatal("original controls rejected")
	}
	for _, tail := range []string{
		"}", ",\"Profile\":null}", ",\"Profile\":{},\"Title\":\"Racing\\nSpoof\"}",
		",\"Profile\":{},\"Title\":\"\\u202etest\"}",
		",\"Profile\":{},\"Title\":\"" + strings.Repeat("a", 129) + "\"}",
		",\"Profile\":{},\"Notes\":[" + strings.Repeat("\"x\",", 128) + "\"x\"]}",
		",\"Profile\":{},\"Notes\":[\"" + strings.Repeat("a", 513) + "\"]}",
		",\"Profile\":{\"sets\":[{\"name\":\"a\\r\\nb\",\"hold\":\"r5\"}]}}",
	} {
		if accepts(prefix + tail) {
			t.Fatal("accepted missing controls or invalid layout text")
		}
	}
}

func TestShareLegacySoundsPreserveLocalCues(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	wave := feedbackChime(true)
	id := feedbackSoundID(wave)
	dir := feedbackDirectory(true)
	if err := saveFeedbackFile(filepath.Join(dir, id+".wav"), wave); err != nil {
		t.Fatal(err)
	}
	missing := feedbackSoundID(feedbackChime(false))
	p := newProfile("")
	p.Sets = []actionSet{{Name: "Camera", Hold: "r4", OnSound: id, OffSound: missing}}
	l := layoutFile{Format: layoutFormat, Title: "Copied", Profile: p}
	path, err := l.saveCopy(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	old, err := readLayout(path)
	if err != nil || !old.replaceMissingSounds() || old.Profile.Sets[0].OnSound != id || old.Profile.Sets[0].OffSound != builtInSound {
		t.Fatal("the recipient's existing sound should survive a fallback")
	}
	if old.replaceMissingSounds() || l.Profile.Sets[0].OffSound != missing {
		t.Fatal("changed the source or a working cue")
	}
	t.Setenv("APPDATA", t.TempDir())
	friend, err := readLayout(path)
	if err != nil || !friend.replaceMissingSounds() || friend.Profile.Sets[0].OnSound != builtInSound || friend.Profile.Sets[0].OffSound != builtInSound {
		t.Fatal("missing legacy cues should be announced and replaced in the draft")
	}
}

func TestSharePreviewShowsInheritedPadDirections(t *testing.T) {
	p := newProfile("")
	p.Bindings["rpad-up"] = binding{Mode: modeHeld, Output: "key-32"}
	p.Sets = []actionSet{{Name: "Camera", Hold: "l4", Axes: map[string]axisOptions{"right-pad": {Target: targetClickPad, Curve: curveLinear, Sensitivity: 100}}}}
	l := layoutFile{Format: layoutFormat, Title: "Test", Profile: p}
	if err := l.validate(); err != nil {
		t.Fatal(err)
	}
	set, base, ok := strings.Cut(l.report(), "Base controls")
	if !ok || !strings.Contains(set, "Right pad D-pad up") || !strings.Contains(set, "Keyboard Space") || strings.Contains(base, "Keyboard Space") {
		t.Fatal(l.report())
	}
}

func TestShareRejectsInvalidSoundAttachments(t *testing.T) {
	dir := t.TempDir()
	t.Setenv("APPDATA", dir)
	wave := feedbackChime(true)
	tagged := append(bytes.Clone(wave[:12]), []byte("JUNK\x02\x00\x00\x00ab")...)
	tagged = append(tagged, wave[12:]...)
	binary.LittleEndian.PutUint32(tagged[4:], uint32(len(tagged)-8))
	for _, tc := range []struct {
		name, id string
		wave     []byte
	}{
		{"file name", "../other.wav", wave},
		{"wrong digest", strings.Repeat("a", 64), wave},
		{"metadata", feedbackSoundID(tagged), tagged},
		{"invalid audio", feedbackSoundID([]byte("bad")), []byte("bad")},
		{"unreferenced", feedbackSoundID(wave), wave},
	} {
		t.Run(tc.name, func(t *testing.T) {
			p := newProfile("")
			if tc.name != "unreferenced" {
				p.Sets = []actionSet{{Name: "Drive", Hold: "back", OnSound: tc.id}}
			}
			l := layoutFile{Format: layoutFormat, Title: "Untrusted", Profile: p, Sounds: map[string][]byte{tc.id: tc.wave}}
			data, err := json.Marshal(l)
			if err != nil {
				t.Fatal(err)
			}
			path := filepath.Join(dir, "bad.json")
			if err := os.WriteFile(path, data, 0600); err != nil {
				t.Fatal(err)
			}
			if _, err := readLayout(path); err == nil {
				t.Fatal("accepted invalid audio")
			}
			if err := l.installSounds(); err == nil {
				t.Fatal("installed invalid audio")
			}
			if _, err := os.Stat(feedbackDirectory(false)); !os.IsNotExist(err) {
				t.Fatal("wrote sound library before validation")
			}
		})
	}
}

func TestExportFailureKeepsPreviousFile(t *testing.T) {
	root := t.TempDir()
	t.Setenv("APPDATA", root)
	const original = "existing content"
	path := filepath.Join(root, "My setup.json")
	if err := os.WriteFile(path, []byte(original), 0600); err != nil {
		t.Fatal(err)
	}
	p := newProfile("")
	p.Sets = []actionSet{{Name: "Racing", Hold: "back", OnSound: strings.Repeat("0", 64)}}
	l := layoutFile{Format: layoutFormat, Profile: p}
	if err := l.export(path, true); err == nil {
		t.Fatal("missing sound was silently skipped")
	}
	data, err := os.ReadFile(path)
	if err != nil || string(data) != original {
		t.Fatal("lost previous export")
	}
	if err := l.export(path, false); err != nil {
		t.Fatal(err)
	}
	if _, err := readLayout(path); err != nil {
		t.Fatal(err)
	}
	if err := l.export(filepath.Join(root, "bad.exe"), false); err == nil {
		t.Fatal("non-JSON output")
	}
	for _, name := range []string{"", "CON", "C:\\Users\\private", "test\x00file", "line\nbreak"} {
		if layoutExportName(name) != "PadRelay layout.json" {
			t.Fatalf("unsafe name %q", name)
		}
	}
	if layoutExportName("Racing 🏎") != "Racing 🏎.json" {
		t.Fatal("localized title changed")
	}
	if p.hasDesktopActions() {
		t.Fatal("false keyboard warning")
	}
	p.Axes["gyro"] = axisOptions{Target: targetMouse}
	if !p.hasDesktopActions() {
		t.Fatal("missing gyro mouse warning")
	}
}

func TestExportProtectsPadRelayFiles(t *testing.T) {
	root := t.TempDir()
	t.Setenv("APPDATA", root)
	dir, err := helper.GetDataDir()
	if err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(dir, 0700); err != nil {
		t.Fatal(err)
	}
	l := layoutFile{Format: layoutFormat, Profile: newProfile("")}
	for _, name := range []string{profilesFile, settings.FileName} {
		path := filepath.Join(dir, name)
		if err := os.WriteFile(path, []byte("original"), 0600); err != nil {
			t.Fatal(err)
		}
		for _, dest := range []string{path, strings.ToUpper(path), dir + `\..\data\` + name} {
			if l.export(dest, false) == nil {
				t.Fatalf("allowed export over %s", name)
			}
		}
		if data, err := os.ReadFile(path); err != nil || string(data) != "original" {
			t.Fatalf("changed %s: %v", name, err)
		}
		if err := l.export(filepath.Join(root, name), false); err != nil {
			t.Fatalf("same filename in a different directory should work: %v", err)
		}
	}
}

func TestProfileDatabaseBounds(t *testing.T) {
	path := filepath.Join(t.TempDir(), profilesFile)
	f, err := os.Create(path)
	if err != nil {
		t.Fatal(err)
	}
	err = f.Truncate(maxProfileBytes + 1)
	f.Close()
	if err != nil {
		t.Fatal(err)
	}
	if _, err = loadProfiles(path); err != errProfileSize {
		t.Fatal("accepted oversized database", err)
	}
	for _, record := range []string{"{},", "null,"} {
		data := "{\"default\":{},\"games\":[" + strings.Repeat(record, 1<<18) + "{}]}"
		if err := os.WriteFile(path, []byte(data), 0600); err != nil {
			t.Fatal(err)
		}
		if _, err = loadProfiles(path); err != errProfileSize {
			t.Fatal("decoded excessive profile count", err)
		}
	}
}

func TestProfileDatabaseRequiresDefault(t *testing.T) {
	path := filepath.Join(t.TempDir(), profilesFile)
	for _, data := range []string{`null`, `{}`, `{"default":null}`, `{"format":"padrelay-layout-1","Profile":{}}`, `{"standalone":true}`} {
		if err := os.WriteFile(path, []byte(data), 0600); err != nil {
			t.Fatal(err)
		}
		if _, err := loadProfiles(path); err == nil {
			t.Fatalf("read %s as an empty database", data)
		}
	}
	if err := os.WriteFile(path, []byte(`{"default":{}}`), 0600); err != nil {
		t.Fatal(err)
	}
	if _, err := loadProfiles(path); err != nil {
		t.Fatalf("valid default-only database rejected: %v", err)
	}
}

func TestImportedSetNameSurvivesShortcutEdit(t *testing.T) {
	name := strings.Repeat("a", 62) + "🏎 Night race"
	p := newProfile("")
	p.Sets = []actionSet{{Name: name, Hold: "l4", Latch: true, HoldMS: 350}}
	e := hiddenEditor(t, profileSet{Default: p})
	e.set = 1
	e.loadSets()
	e.openActivation()
	e.text(holdEdit, "600")
	if err := e.commitSet(); err != nil {
		t.Fatal(err)
	}
	if got := e.profiles.Default.Sets[0]; got.Name != name || got.HoldMS != 600 {
		t.Fatalf("shortcut edit lost the imported name or delay: %q %d", got.Name, got.HoldMS)
	}
}

func TestExportRejectsOtherNamesForLiveFiles(t *testing.T) {
	root := t.TempDir()
	t.Setenv("APPDATA", root)
	dir, err := helper.GetDataDir()
	if err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(dir, 0700); err != nil {
		t.Fatal(err)
	}
	for _, name := range []string{profilesFile, settings.FileName} {
		original := filepath.Join(dir, name)
		if err := os.WriteFile(original, []byte("private"), 0600); err != nil {
			t.Fatal(err)
		}
		alias := filepath.Join(root, "copy-"+name)
		if err := os.Link(original, alias); err != nil {
			t.Skip("filesystem lacks hard links", err)
		}
		if err := checkExportDestination(alias); err == nil {
			t.Fatal("accepted an alias for a live file", name)
		}
	}
}
