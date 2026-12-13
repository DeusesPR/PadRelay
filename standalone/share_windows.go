package standalone

import (
	"bytes"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"unicode"

	"padrelay.local/padrelay/helper"
	"padrelay.local/padrelay/settings"
)

func (p profile) hasDesktopActions() bool {
	sendsInput := func(bindings map[string]binding, axes map[string]axisOptions) bool {
		for _, b := range bindings {
			for _, id := range []string{b.Output, b.Also} {
				switch actions[actionIndex[id]].kind {
				case outputKey, outputMouseButton:
					return true
				}
			}
		}
		for _, axis := range axes {
			if axis.Target == targetMouse {
				return true
			}
		}
		return false
	}
	if sendsInput(p.Bindings, p.Axes) {
		return true
	}
	for _, set := range p.Sets {
		if sendsInput(set.Bindings, set.Axes) {
			return true
		}
	}
	return false
}

func (p profile) customSounds() map[string]bool {
	ids := make(map[string]bool)
	for _, set := range p.Sets {
		for _, id := range []string{set.OnSound, set.OffSound} {
			if id != "" && id != builtInSound {
				ids[id] = true
			}
		}
	}
	return ids
}

// Each attachment must be referenced by the layout, identified by its content
// and already in PadRelay's canonical PCM format. Reject extra chunks and tags.
func (l layoutFile) validateSounds() error {
	if len(l.Sounds) == 0 {
		return nil
	}
	invalid := errors.New("this layout contains missing or invalid audio. Ask for a new export without sounds")
	ids := l.Profile.customSounds()
	if len(ids) != len(l.Sounds) {
		return invalid
	}
	for id, wave := range l.Sounds {
		if !ids[id] || feedbackSoundID(wave) != id {
			return invalid
		}
		clean, err := cleanFeedbackWAV(wave)
		if err != nil || !bytes.Equal(clean, wave) {
			return invalid
		}
	}
	return nil
}

// Previewing a shared file never writes to the sound library. Only the
// explicit Use layout confirmation can install its validated audio.
func (l layoutFile) installSounds() error {
	if len(l.Sounds) == 0 {
		return nil
	}
	if err := l.validateSounds(); err != nil {
		return err
	}
	dir := feedbackDirectory(true)
	if dir == "" {
		return errFeedbackStore
	}
	for id, wave := range l.Sounds {
		if err := saveFeedbackFile(filepath.Join(dir, id+".wav"), wave); err != nil {
			return err
		}
	}
	return nil
}

// Older saved copies can have local sound IDs without attached audio.
// Prepare a draft with chimes only for the cues missing from this PC.
func (l *layoutFile) replaceMissingSounds() bool {
	if len(l.Sounds) != 0 {
		return false
	}
	missing := l.Profile.customSounds()
	for id := range missing {
		if _, err := storedFeedbackSound(id); err == nil {
			delete(missing, id)
		}
	}
	if len(missing) == 0 {
		return false
	}
	l.Profile = l.Profile.clone()
	for i := range l.Profile.Sets {
		s := &l.Profile.Sets[i]
		if missing[s.OnSound] {
			s.OnSound = builtInSound
		}
		if missing[s.OffSound] {
			s.OffSound = builtInSound
		}
	}
	return true
}

func layoutExportName(title string) string {
	title = strings.TrimSpace(title)
	if title == "" || strings.ContainsAny(title, "\\/:*?\"<>|") || strings.IndexFunc(title, unicode.IsControl) >= 0 || !filepath.IsLocal(title) {
		return "PadRelay layout.json"
	}
	if name := []rune(title); len(name) > 64 {
		title = string(name[:64])
	}
	return title + ".json"
}

// Protect the active profile database and tray settings even when the save
// dialog is opened through a different spelling or a junction to the data
// directory. The same filenames are fine elsewhere.
func checkExportDestination(path string) error {
	data, err := helper.GetDataDir()
	if err != nil {
		return err
	}
	reserved := errors.New("choose a different file to avoid replacing PadRelay’s settings or game profiles")
	// A short Windows filename or a hard link can name the live file
	// without matching either of the two reserved names.
	if dest, err := os.Stat(path); err == nil {
		for _, file := range []string{profilesFile, settings.FileName} {
			actual, err := os.Stat(filepath.Join(data, file))
			if err != nil && !errors.Is(err, os.ErrNotExist) {
				return err
			}
			if actual != nil && os.SameFile(dest, actual) {
				return reserved
			}
		}
	} else if !errors.Is(err, os.ErrNotExist) {
		return err
	}
	base := filepath.Base(path)
	if !strings.EqualFold(base, profilesFile) && !strings.EqualFold(base, settings.FileName) {
		return nil
	}
	dir, err := filepath.Abs(filepath.Dir(path))
	if err != nil {
		return err
	}
	if strings.EqualFold(dir, filepath.Clean(data)) {
		return reserved
	}
	parent, err := os.Stat(dir)
	if err != nil {
		return err
	}
	active, err := os.Stat(data)
	if err != nil && !errors.Is(err, os.ErrNotExist) {
		return err
	}
	if active != nil && os.SameFile(parent, active) {
		return reserved
	}
	return nil
}

// Rebuild a shareable file from controls only. Steam's source VDF, import
// notes, the game title, installation paths and sound filenames stay local.
func (l layoutFile) export(path string, includeAudio bool) error {
	base, ext := filepath.Base(path), filepath.Ext(path)
	name := strings.TrimSpace(strings.TrimSuffix(base, ext))
	if !strings.EqualFold(ext, ".json") || !filepath.IsLocal(base) || name == "" || strings.Contains(base, ":") {
		return errors.New("choose a file name ending in .json")
	}
	if err := checkExportDestination(path); err != nil {
		return err
	}
	out := layoutFile{Format: layoutFormat, Title: name, Profile: l.Profile.portable().clone()}
	if includeAudio {
		out.Sounds = make(map[string][]byte)
		total := 0
		for id := range out.Profile.customSounds() {
			wave, ok := l.Sounds[id]
			if !ok {
				var err error
				wave, err = storedFeedbackSound(id)
				if err != nil {
					return errors.New("a custom sound is missing. Choose it again in Feedback or export without sounds")
				}
			}
			total += len(wave)
			// Bound memory before JSON expands audio into base64.
			if total > 2*maxVDF*3/4 {
				return errors.New("these sounds exceed the 8 MB file limit. Export without sounds")
			}
			out.Sounds[id] = wave
		}
	} else {
		for i := range out.Profile.Sets {
			s := &out.Profile.Sets[i]
			if s.OnSound != "" {
				s.OnSound = builtInSound
			}
			if s.OffSound != "" {
				s.OffSound = builtInSound
			}
		}
	}
	data, err := out.encode()
	if err != nil {
		return err
	}
	return writeAtomic(path, data)
}
