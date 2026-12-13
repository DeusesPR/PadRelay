package standalone

/*
#cgo LDFLAGS: -lcomdlg32 -lwinmm
#include <windows.h>
#include <commdlg.h>
#include <mmsystem.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

static int choose_feedback_sound(uintptr_t owner, WCHAR *path, DWORD size) {
	OPENFILENAMEW dialog = {0};
	dialog.lStructSize = sizeof(dialog);
	dialog.hwndOwner = (HWND)owner;
	dialog.lpstrTitle = L"Choose a sound up to 3 seconds long";
	dialog.lpstrFilter = L"WAV sounds (*.wav)\0*.wav\0";
	dialog.lpstrFile = path;
	dialog.nMaxFile = size;
	dialog.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR |
		OFN_EXPLORER | OFN_DONTADDTORECENT | OFN_NODEREFERENCELINKS;
	if (GetOpenFileNameW(&dialog)) return 1;
	return CommDlgExtendedError() ? -1 : 0;
}

// One worker owns this buffer. PlaySound needs it until playback stops.
// A new cue replaces the previous one in PadRelay's own audio session.
static void play_feedback_wave(const void *source, size_t size) {
	static void *current;
	if (current) {
		if (!PlaySoundW(NULL, NULL, 0)) return;
		free(current);
	}
	current = malloc(size);
	if (!current) return;
	memcpy(current, source, size);
	if (!PlaySoundW((LPCWSTR)current, NULL, SND_MEMORY | SND_ASYNC | SND_NODEFAULT)) {
		free(current);
		current = NULL;
	}
}
*/
import "C"

import (
	"crypto/sha256"
	"encoding/binary"
	"encoding/hex"
	"errors"
	"io"
	"math"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"
	"unicode"
	"unsafe"

	"golang.org/x/sys/windows"
	"padrelay.local/padrelay/helper"
)

const maxFeedbackBytes = 3 << 20

var (
	errFeedbackFile    = errors.New("Choose a WAV file stored on this PC, up to 3 MB. Shortcuts and online files won’t work.")
	errFeedbackFormat  = errors.New("Choose a mono or stereo PCM WAV file recorded at 8–96 kHz.")
	errFeedbackMissing = errors.New("This sound is missing or damaged. Choose it again or use the built-in chime.")
	errFeedbackStore   = errors.New("PadRelay couldn’t save the sound. Check that your app data folder is local and writable.")
)

func pickFeedbackSound(hwnd uintptr) (string, error) {
	var path [32768]uint16
	switch C.choose_feedback_sound(C.uintptr_t(hwnd), (*C.WCHAR)(unsafe.Pointer(&path[0])), C.DWORD(len(path))) {
	case -1:
		return "", errors.New("Windows couldn’t open the sound picker. Please try again.")
	case 0:
		return "", nil
	}
	return importFeedbackSound(windows.UTF16ToString(path[:]))
}

// Sound references are digests, never paths, devices, URLs or network shares.
func validFeedbackSound(id string) bool {
	if id == "" {
		return true
	}
	if len(id) != 2*sha256.Size {
		return false
	}
	for _, c := range id {
		if !(c >= '0' && c <= '9' || c >= 'a' && c <= 'f') {
			return false
		}
	}
	return true
}

func feedbackDirectory(create bool) string {
	data, err := helper.GetDataDir()
	if err != nil {
		return ""
	}
	dir := filepath.Join(data, "sounds")
	if create {
		// Check each parent before creating the next, including on first run.
		if !localDirectory(filepath.Dir(filepath.Dir(data))) {
			return ""
		}
		for _, path := range []string{filepath.Dir(data), data, dir} {
			if err := os.Mkdir(path, 0700); err != nil && !os.IsExist(err) || !localDirectory(path) {
				return ""
			}
		}
	}
	return dir
}

func readFeedbackFile(path string, limit int64) ([]byte, error) {
	if !filepath.IsAbs(path) || path != filepath.Clean(path) || !filepath.IsLocal(filepath.Base(path)) || !localDirectory(filepath.Dir(path)) {
		return nil, errFeedbackFile
	}
	name, err := windows.UTF16PtrFromString(path)
	if err != nil {
		return nil, errFeedbackFile
	}
	const reject = windows.FILE_ATTRIBUTE_DIRECTORY | windows.FILE_ATTRIBUTE_REPARSE_POINT | windows.FILE_ATTRIBUTE_OFFLINE |
		windows.FILE_ATTRIBUTE_RECALL_ON_OPEN | windows.FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
	if attrs, err := windows.GetFileAttributes(name); err != nil || attrs&reject != 0 {
		return nil, errFeedbackFile
	}
	h, err := windows.CreateFile(name, windows.GENERIC_READ, windows.FILE_SHARE_READ, nil,
		windows.OPEN_EXISTING, windows.FILE_FLAG_OPEN_REPARSE_POINT|windows.FILE_FLAG_OPEN_NO_RECALL, 0)
	if err != nil {
		return nil, errFeedbackFile
	}
	f := os.NewFile(uintptr(h), path)
	defer f.Close()
	var info windows.ByHandleFileInformation
	if windows.GetFileInformationByHandle(h, &info) != nil || info.FileAttributes&reject != 0 ||
		info.NumberOfLinks != 1 || info.FileSizeHigh != 0 || int64(info.FileSizeLow) > limit {
		return nil, errFeedbackFile
	}
	b := make([]byte, info.FileSizeLow)
	if _, err := io.ReadFull(f, b); err != nil {
		return nil, errFeedbackFile
	}
	return b, nil
}

func saveFeedbackFile(path string, data []byte) error {
	if writeAtomic(path, data) != nil {
		return errFeedbackStore
	}
	return nil
}

func feedbackSoundID(wave []byte) string {
	digest := sha256.Sum256(wave)
	return hex.EncodeToString(digest[:])
}

func importFeedbackSound(path string) (string, error) {
	if !strings.EqualFold(filepath.Ext(path), ".wav") {
		return "", errFeedbackFile
	}
	raw, err := readFeedbackFile(path, maxFeedbackBytes)
	if err != nil {
		return "", err
	}
	wave, err := cleanFeedbackWAV(raw)
	if err != nil {
		return "", err
	}
	dir := feedbackDirectory(true)
	if dir == "" {
		return "", errFeedbackStore
	}
	id := feedbackSoundID(wave)
	if err := saveFeedbackFile(filepath.Join(dir, id+".wav"), wave); err != nil {
		return "", err
	}
	// Cosmetic only. A missing label must never prevent playback.
	_ = saveFeedbackFile(filepath.Join(dir, id+".txt"), []byte(filepath.Base(path)))
	return id, nil
}

func feedbackSoundName(id string) string {
	if id == "" {
		return "Built-in chime"
	}
	if validFeedbackSound(id) {
		raw, err := readFeedbackFile(filepath.Join(feedbackDirectory(false), id+".txt"), 1024)
		name := string(raw)
		if err == nil && filepath.Base(name) == name && strings.EqualFold(filepath.Ext(name), ".wav") &&
			strings.IndexFunc(name, unicode.IsControl) < 0 {
			return name
		}
	}
	return "Custom sound"
}

func storedFeedbackSound(id string) ([]byte, error) {
	if id == "" || !validFeedbackSound(id) {
		return nil, errFeedbackMissing
	}
	raw, err := readFeedbackFile(filepath.Join(feedbackDirectory(false), id+".wav"), maxFeedbackBytes)
	if err != nil {
		return nil, errFeedbackMissing
	}
	if feedbackSoundID(raw) != id {
		return nil, errFeedbackMissing
	}
	wave, err := cleanFeedbackWAV(raw)
	if err != nil {
		return nil, errFeedbackMissing
	}
	return wave, nil
}

func loadFeedbackSound(id string) ([]byte, error) {
	wave, err := storedFeedbackSound(id)
	if err != nil {
		return nil, err
	}
	// Leave 6 dB of headroom on custom sounds. Apply gain to the playback
	// copy only so importing a saved sound again does not make it quieter.
	for i := 44; i < len(wave); i += 2 {
		sample := int16(binary.LittleEndian.Uint16(wave[i:]))
		binary.LittleEndian.PutUint16(wave[i:], uint16(sample/2))
	}
	return wave, nil
}

func newFeedbackWAV(rate, channels, frames int) []byte {
	wave := make([]byte, 44+2*channels*frames)
	copy(wave, "RIFF\x00\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00")
	le := binary.LittleEndian
	le.PutUint32(wave[4:], uint32(len(wave)-8))
	le.PutUint16(wave[22:], uint16(channels))
	le.PutUint32(wave[24:], uint32(rate))
	le.PutUint32(wave[28:], uint32(rate*2*channels))
	le.PutUint16(wave[32:], uint16(2*channels))
	le.PutUint16(wave[34:], 16)
	copy(wave[36:], "data")
	le.PutUint32(wave[40:], uint32(len(wave)-44))
	return wave
}

// Repack only audio samples. The Windows player never sees arbitrary tags,
// embedded paths, extra chunks or untrusted lengths from a selected file.
func cleanFeedbackWAV(raw []byte) ([]byte, error) {
	le := binary.LittleEndian
	if len(raw) < 44 || len(raw) > maxFeedbackBytes || string(raw[:4]) != "RIFF" ||
		int(le.Uint32(raw[4:])) != len(raw)-8 || string(raw[8:12]) != "WAVE" {
		return nil, errFeedbackFormat
	}
	var format, data []byte
	for rest := raw[12:]; len(rest) != 0; {
		if len(rest) < 8 {
			return nil, errFeedbackFormat
		}
		n := int(le.Uint32(rest[4:]))
		if n < 0 || n > len(rest)-8 {
			return nil, errFeedbackFormat
		}
		switch string(rest[:4]) {
		case "fmt ":
			if format != nil {
				return nil, errFeedbackFormat
			}
			format = rest[8 : 8+n]
		case "data":
			if data != nil {
				return nil, errFeedbackFormat
			}
			data = rest[8 : 8+n]
		}
		rest = rest[8+n:]
		if n%2 != 0 && len(rest) > 0 {
			rest = rest[1:]
		}
	}
	if len(format) < 16 || len(data) == 0 {
		return nil, errFeedbackFormat
	}
	code, channels, rate := le.Uint16(format), int(le.Uint16(format[2:])), int(le.Uint32(format[4:]))
	bits := int(le.Uint16(format[14:]))
	align := channels * (bits / 8)
	if code == 0xfffe && len(format) >= 40 && le.Uint16(format[16:]) >= 22 && int(le.Uint16(format[16:])) <= len(format)-18 &&
		string(format[26:40]) == "\x00\x00\x00\x00\x10\x00\x80\x00\x00\xaa\x00\x38\x9b\x71" {
		code = le.Uint16(format[24:])
	}
	if (code != 1 && !(code == 3 && bits == 32)) || (channels != 1 && channels != 2) ||
		rate < 8000 || rate > 96000 || (bits != 8 && bits != 16 && bits != 24 && bits != 32) ||
		int(le.Uint16(format[12:])) != align || int(le.Uint32(format[8:])) != rate*align || len(data)%align != 0 {
		return nil, errFeedbackFormat
	}
	frames := len(data) / align
	if frames > 3*rate {
		return nil, errors.New("Choose a WAV sound no longer than 3 seconds.")
	}
	// Local copies already have this exact two-chunk format. Reuse the
	// freshly read buffer rather than copying up to 1.1 MiB on each switch.
	if bits == 16 && len(raw) == 44+len(data) && string(raw[12:16]) == "fmt " {
		return raw, nil
	}
	wave := newFeedbackWAV(rate, channels, frames)
	if bits == 16 {
		copy(wave[44:], data)
		return wave, nil
	}
	for i, j := 0, 44; i < len(data); i, j = i+bits/8, j+2 {
		var sample uint16
		switch {
		case code == 3:
			x := float64(math.Float32frombits(le.Uint32(data[i:])))
			if math.IsNaN(x) || math.IsInf(x, 0) {
				return nil, errFeedbackFormat
			}
			sample = uint16(int16(max(-1.0, min(1.0, x)) * 32767))
		case bits == 8:
			sample = uint16(data[i]^0x80) << 8
		default:
			sample = le.Uint16(data[i+bits/8-2:])
		}
		le.PutUint16(wave[j:], sample)
	}
	return wave, nil
}

// A short ascending fifth when a set turns on, descending when it turns off.
// Soften each attack and release so the ends fall to zero without a click.
func feedbackChime(enabled bool) []byte {
	const rate = 44100
	const frames = rate * 18 / 100
	notes := [2]float64{523.25, 783.99}
	if !enabled {
		notes[0], notes[1] = notes[1], notes[0]
	}
	wave := newFeedbackWAV(rate, 1, frames)
	for i := 0; i < frames; i++ {
		var value float64
		for j, frequency := range notes {
			t := float64(i)/rate - .065*float64(j)
			if t < 0 {
				continue
			}
			phase := 2 * math.Pi * frequency * t
			attack := .5 - .5*math.Cos(math.Pi*min(1.0, t/.005))
			value += attack * math.Exp(-25*t) * (.86*math.Sin(phase) + .14*math.Sin(phase*2))
		}
		fade := min(1.0, float64(frames-1-i)/(.015*rate))
		binary.LittleEndian.PutUint16(wave[44+2*i:], uint16(int16(value*fade*6200)))
	}
	return wave
}

var (
	chimeOn  = sync.OnceValue(func() []byte { return feedbackChime(true) })
	chimeOff = sync.OnceValue(func() []byte { return feedbackChime(false) })
)

type feedbackCue struct {
	id      string
	enabled bool
	preview []byte
}

type feedbackPlayer struct {
	once    sync.Once
	pending atomic.Pointer[feedbackCue]
	wake    chan struct{}
	play    func([]byte)
}

var setSounds = feedbackPlayer{play: func(wave []byte) {
	C.play_feedback_wave(unsafe.Pointer(&wave[0]), C.size_t(len(wave)))
}}

// One sleeping worker, created only on the first sound. Rapid toggles
// replace queued cues instead of playing a backlog of stale notifications.
func (p *feedbackPlayer) queue(cue feedbackCue) {
	p.once.Do(func() {
		p.wake = make(chan struct{}, 1)
		go p.run()
	})
	p.pending.Store(&cue)
	select {
	case p.wake <- struct{}{}:
	default:
	}
}

func (p *feedbackPlayer) run() {
	for range p.wake {
		cue := p.pending.Swap(nil)
		if cue == nil {
			continue
		}
		wave := cue.preview
		if wave == nil && cue.id != "" {
			wave, _ = loadFeedbackSound(cue.id)
		}
		if wave == nil {
			if cue.enabled {
				wave = chimeOn()
			} else {
				wave = chimeOff()
			}
		}
		if p.pending.Load() == nil {
			p.play(wave)
		}
	}
}

func playFeedbackSound(id string, enabled bool) {
	setSounds.queue(feedbackCue{id: id, enabled: enabled})
}

func previewFeedbackSound(id string, enabled bool) error {
	cue := feedbackCue{enabled: enabled}
	if id != "" {
		var err error
		cue.preview, err = loadFeedbackSound(id)
		if err != nil {
			return err
		}
	}
	setSounds.queue(cue)
	return nil
}
