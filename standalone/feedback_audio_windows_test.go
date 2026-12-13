package standalone

import (
	"bytes"
	"crypto/sha256"
	"encoding/binary"
	"encoding/hex"
	"math"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestFeedbackChime(t *testing.T) {
	const rate = 44100
	for _, enabled := range []bool{true, false} {
		wave := feedbackChime(enabled)
		if clean, err := cleanFeedbackWAV(wave); err != nil || !bytes.Equal(clean, wave) {
			t.Fatalf("invalid chime: %v", err)
		}
		frames := (len(wave) - 44) / 2
		sample := func(i int) float64 {
			return float64(int16(binary.LittleEndian.Uint16(wave[44+2*i:]))) / 32768
		}
		if frames != rate*18/100 || sample(0) != 0 || sample(frames-1) != 0 {
			t.Fatal("chime must start and finish at silence in 180 ms")
		}
		var peak, sum float64
		for i := range frames {
			x := sample(i)
			peak = max(peak, math.Abs(x))
			sum += x * x
		}
		rms := 10 * math.Log10(sum/float64(frames))
		t.Logf("enabled=%t peak %.1f dBFS, RMS %.1f dBFS", enabled, 20*math.Log10(peak), rms)
		if peak > .22 || rms < -30 || rms > -20 {
			t.Errorf("unexpected level for enabled=%t", enabled)
		}
		// Check each note's pitch directly, without opening an audio device.
		energy := func(startMS int, hz float64) float64 {
			var x, y float64
			for i := startMS * rate / 1000; i < (startMS+40)*rate/1000; i++ {
				s, c := math.Sincos(2 * math.Pi * hz * float64(i) / rate)
				x += s * sample(i)
				y += c * sample(i)
			}
			return math.Hypot(x, y)
		}
		start, end := 523.25, 783.99
		if !enabled {
			start, end = end, start
		}
		if energy(10, start) < 3*energy(10, end) || energy(75, end) < 3*energy(75, start) {
			t.Errorf("expected %.2f Hz followed by %.2f Hz", start, end)
		}
	}
}

func TestFeedbackImport(t *testing.T) {
	root := t.TempDir()
	t.Setenv("APPDATA", root)
	dir := filepath.Join(root, "PadRelay", "data", "sounds")
	if feedbackDirectory(false) != dir {
		t.Fatal("missing temporary app data folder")
	}
	name := "Bell 🔔.WAV"
	file := filepath.Join(root, name)
	wave := feedbackChime(true)
	// An odd-sized metadata chunk with a padding byte should not survive.
	withTag := append(bytes.Clone(wave[:12]), []byte("JUNK\x03\x00\x00\x00abc\x00")...)
	withTag = append(withTag, wave[12:]...)
	binary.LittleEndian.PutUint32(withTag[4:], uint32(len(withTag)-8))
	if err := os.WriteFile(file, withTag, 0600); err != nil {
		t.Fatal(err)
	}
	id, err := importFeedbackSound(file)
	digest := sha256.Sum256(wave)
	if err != nil || id != hex.EncodeToString(digest[:]) || !validFeedbackSound(id) || feedbackSoundName(id) != name {
		t.Fatalf("import got id=%q, name=%q, err=%v", id, feedbackSoundName(id), err)
	}
	again, err := importFeedbackSound(file)
	if err != nil || again != id {
		t.Fatalf("repeat import got id=%q, err=%v", again, err)
	}
	if err := os.Remove(file); err != nil {
		t.Fatal(err)
	}
	copyPath := filepath.Join(dir, id+".wav")
	got, err := os.ReadFile(copyPath)
	if err != nil || !bytes.Equal(got, wave) {
		t.Fatalf("expected only clean PCM, err=%v", err)
	}
	playback, err := loadFeedbackSound(id)
	if err != nil || len(playback) != len(wave) {
		t.Fatalf("local copy failed after original removal: %v", err)
	}
	le := binary.LittleEndian
	for i := 44; i < len(wave); i += 2 {
		if int16(le.Uint16(playback[i:])) != int16(le.Uint16(wave[i:]))/2 {
			t.Fatal("custom sound gain was not applied once")
		}
	}
	if err := os.WriteFile(copyPath, feedbackChime(false), 0600); err != nil {
		t.Fatal(err)
	}
	if _, err := loadFeedbackSound(id); err != errFeedbackMissing {
		t.Fatalf("accepted a changed sound, err=%v", err)
	}
}

func TestFeedbackLocalFilesOnly(t *testing.T) {
	root := t.TempDir()
	t.Setenv("APPDATA", root)
	file := filepath.Join(root, "sample.wav")
	if err := os.WriteFile(file, feedbackChime(true), 0600); err != nil {
		t.Fatal(err)
	}
	candidates := []string{
		"..\\file.wav", file + ".exe", file + ":stream.wav", filepath.Join(root, "CON.wav"),
		"\\\\server\\share\\file.wav", "\\\\?\\C:\\file.wav", "C:file.wav",
		root + "\\missing\\..\\sample.wav",
	}
	if link := filepath.Join(root, "link.wav"); os.Symlink(file, link) == nil {
		candidates = append(candidates, link)
	}
	if link := filepath.Join(root, "hardlink.wav"); os.Link(file, link) == nil {
		candidates = append(candidates, link)
	}
	for _, path := range candidates {
		if _, err := importFeedbackSound(path); err == nil {
			t.Errorf("accepted %q", path)
		}
	}
	if _, err := os.Stat(filepath.Join(root, "PadRelay")); !os.IsNotExist(err) {
		t.Fatal("a failed selection created a saved sound")
	}
	if !validFeedbackSound("") {
		t.Fatal("empty ID should select the built-in chime")
	}
	for _, id := range append(candidates, strings.Repeat("a", 63), strings.Repeat("A", 64), strings.Repeat("z", 64), "\x00") {
		if validFeedbackSound(id) {
			t.Errorf("accepted invalid sound ID %q", id)
		}
	}
}

func TestFeedbackDecoder(t *testing.T) {
	le := binary.LittleEndian
	encoded := func(format, bits int, samples ...byte) []byte {
		raw := append(newFeedbackWAV(8000, 1, 0), samples...)
		le.PutUint32(raw[4:], uint32(len(raw)-8))
		le.PutUint16(raw[20:], uint16(format))
		le.PutUint32(raw[28:], uint32(8000*bits/8))
		le.PutUint16(raw[32:], uint16(bits/8))
		le.PutUint16(raw[34:], uint16(bits))
		le.PutUint32(raw[40:], uint32(len(samples)))
		return raw
	}
	for _, tc := range []struct {
		in   []byte
		want int16
	}{
		{encoded(1, 8, 0), -32768},
		{encoded(1, 8, 128), 0},
		{encoded(1, 16, 0, 64), 16384},
		{encoded(1, 24, 13, 0, 64), 16384},
		{encoded(1, 32, 99, 8, 0, 128), -32768},
		{encoded(3, 32, 0, 0, 128, 63), 32767},
	} {
		got, err := cleanFeedbackWAV(tc.in)
		if err != nil || len(got) != 46 || int16(le.Uint16(got[44:])) != tc.want {
			t.Errorf("decoded %x as %x (%v), want %d", tc.in[44:], got, err, tc.want)
		}
	}
	badSize := newFeedbackWAV(44100, 1, 12)
	le.PutUint32(badSize[40:], 0xffffffff)
	for i, raw := range [][]byte{
		nil, badSize, make([]byte, maxFeedbackBytes+1), newFeedbackWAV(44100, 2, 0), newFeedbackWAV(8000, 2, 24001),
		newFeedbackWAV(7999, 1, 30), newFeedbackWAV(96001, 1, 30), newFeedbackWAV(48000, 3, 30), encoded(1, 24, 0, 1),
		encoded(3, 32, 0, 0, 128, 127), encoded(3, 32, 255, 255, 255, 127), encoded(17, 16, 0, 0), encoded(1, 0, 0),
	} {
		if _, err := cleanFeedbackWAV(raw); err == nil {
			t.Errorf("accepted invalid WAV %d", i)
		}
	}
	if _, err := cleanFeedbackWAV(newFeedbackWAV(96000, 2, 3*96000)); err != nil {
		t.Fatalf("rejected 3s stereo boundary: %v", err)
	}
	// Extensible PCM is common in stereo exports from Windows audio editors.
	pcm := newFeedbackWAV(48000, 2, 100)
	ext := append(bytes.Clone(pcm[:36]), []byte("\x16\x00\x10\x00\x03\x00\x00\x00\x01\x00\x00\x00\x00\x00\x10\x00\x80\x00\x00\xaa\x00\x38\x9b\x71")...)
	ext = append(ext, pcm[36:]...)
	le.PutUint32(ext[4:], uint32(len(ext)-8))
	le.PutUint32(ext[16:], 40)
	le.PutUint16(ext[20:], 0xfffe)
	if got, err := cleanFeedbackWAV(ext); err != nil || !bytes.Equal(got, pcm) {
		t.Fatalf("extensible PCM did not convert to plain PCM: %v", err)
	}
	ext[59] = 0
	if _, err := cleanFeedbackWAV(ext); err == nil {
		t.Fatal("accepted an unknown subformat")
	}
}

func FuzzFeedbackWAV(f *testing.F) {
	f.Add(newFeedbackWAV(8000, 1, 8))
	f.Add(newFeedbackWAV(48000, 2, 64))
	f.Add([]byte("RIFF"))
	f.Fuzz(func(t *testing.T, input []byte) {
		wave, err := cleanFeedbackWAV(input)
		if err != nil {
			return
		}
		if len(wave) > 44+3*96000*2*2 || len(wave) <= 44 {
			t.Fatalf("invalid decoded size %d", len(wave))
		}
		got, err := cleanFeedbackWAV(wave)
		if err != nil || !bytes.Equal(got, wave) {
			t.Fatalf("decoded WAV was not canonical: %v", err)
		}
	})
}

func TestFeedbackCoalescesPendingCues(t *testing.T) {
	// A blocked output device must never block the controller loop or build
	// up stale cues. Use a private worker and fake playback, never WinMM.
	heard := make(chan []byte, 2)
	release := make(chan struct{})
	p := feedbackPlayer{play: func(wave []byte) {
		heard <- wave
		<-release
	}}
	p.queue(feedbackCue{enabled: true})
	defer close(p.wake)
	wait := func(want []byte) {
		t.Helper()
		select {
		case wave := <-heard:
			if !bytes.Equal(wave, want) {
				t.Fatal("played the wrong cue")
			}
		case <-time.After(5 * time.Second):
			t.Fatal("no cue played")
		}
	}
	wait(chimeOn())
	for range 1000 {
		p.queue(feedbackCue{enabled: true})
	}
	p.queue(feedbackCue{id: "invalid", enabled: false})
	if len(p.wake) != 1 {
		t.Fatal("expected a single wake-up for queued sounds")
	}
	close(release)
	wait(chimeOff())
}
