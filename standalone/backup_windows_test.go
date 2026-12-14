package standalone

import (
	"bytes"
	"context"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func profilesEqual(a, b profileSet) bool {
	return bytes.Equal(canonicalProfiles(a), canonicalProfiles(b))
}

func syntheticProfileSet(tag string, games ...string) profileSet {
	def := newProfile("")
	def.Bindings["a"] = binding{Output: "b", Mode: modeHeld, Rate: defaultRate}
	def.Bindings["x"] = binding{Output: tag, Mode: modeHeld, Rate: defaultRate}
	s := profileSet{Default: def, BatteryAlert: 20}
	for i, name := range games {
		g := newProfile(filepath.Join(`C:\SyntheticGames`, name, name+".exe"))
		g.Title = "Synthetic " + name
		g.Bindings["y"] = binding{Output: tag, Mode: modeToggle, Rate: defaultRate}
		if i == 0 {
			g.Sets = []actionSet{{Name: "Aim", Hold: "l4", Bindings: map[string]binding{"r4": {Output: "a", Mode: modeHeld, Rate: defaultRate}}}}
		}
		s.Games = append(s.Games, g)
	}
	return s
}

func TestProfileSaveKeepsLastThreeKnownGoodBackups(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, profilesFile)

	versions := []profileSet{
		syntheticProfileSet("a", "Alpha"),
		syntheticProfileSet("b", "Alpha", "Beta"),
		syntheticProfileSet("x", "Alpha", "Beta", "Gamma"),
		syntheticProfileSet("y", "Delta"),
		syntheticProfileSet("lb", "Epsilon"),
	}

	for i, v := range versions {
		if err := v.save(path); err != nil {
			t.Fatalf("save version %d: %v", i+1, err)
		}
		backups := listProfileBackups(path)
		wantCount := min(i+1, maxProfileBackups)
		if len(backups) != wantCount {
			t.Fatalf("after save %d: got %d backups, want %d", i+1, len(backups), wantCount)
		}
		for j := 0; j < wantCount; j++ {
			want := versions[i-j]
			if !profilesEqual(backups[j].profiles, want) {
				t.Fatalf("after save %d: backup[%d] mismatch", i+1, j)
			}
		}
	}

	// Saving identical content again must not push older backups out of the 3-slot window.
	if err := versions[len(versions)-1].save(path); err != nil {
		t.Fatalf("duplicate save: %v", err)
	}
	backups := listProfileBackups(path)
	if len(backups) != maxProfileBackups {
		t.Fatalf("after duplicate save: got %d backups, want %d", len(backups), maxProfileBackups)
	}
	for j := 0; j < maxProfileBackups; j++ {
		want := versions[len(versions)-1-j]
		if !profilesEqual(backups[j].profiles, want) {
			t.Fatalf("after duplicate save: backup[%d] lost expected version", j)
		}
	}

	// Verify only 3 backup files remain on disk.
	entries, err := os.ReadDir(profileBackupsDir(path))
	if err != nil {
		t.Fatal(err)
	}
	count := 0
	for _, entry := range entries {
		if _, ok := parseBackupFilename(entry.Name()); ok {
			count++
		}
	}
	if count != maxProfileBackups {
		t.Fatalf("backup files on disk = %d, want %d", count, maxProfileBackups)
	}
}

func TestProfileSaveCapturesPreExistingKnownGoodFile(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, profilesFile)

	v0 := syntheticProfileSet("a", "Legacy")
	rawV0 := canonicalProfiles(v0)
	if err := os.WriteFile(path, rawV0, 0o600); err != nil {
		t.Fatal(err)
	}
	past := time.Now().Add(-2 * time.Hour).Truncate(time.Second)
	if err := os.Chtimes(path, past, past); err != nil {
		t.Fatal(err)
	}

	v1 := syntheticProfileSet("b", "Legacy", "Updated")
	if err := v1.save(path); err != nil {
		t.Fatal(err)
	}
	backups := listProfileBackups(path)
	if len(backups) != 2 {
		t.Fatalf("got %d backups, want 2 (new save + pre-existing known-good)", len(backups))
	}
	if !profilesEqual(backups[0].profiles, v1) || !profilesEqual(backups[1].profiles, v0) {
		t.Fatal("backup order did not preserve pre-existing file behind new save")
	}
}

func TestCorruptProfileNeverEntersBackupsAndIsPreservedOnSave(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, profilesFile)

	v1 := syntheticProfileSet("a", "One")
	v2 := syntheticProfileSet("b", "Two")
	if err := v1.save(path); err != nil {
		t.Fatal(err)
	}
	if err := v2.save(path); err != nil {
		t.Fatal(err)
	}

	corruptRaw := []byte(`{"default": {"bindings": broken`)
	if err := os.WriteFile(path, corruptRaw, 0o600); err != nil {
		t.Fatal(err)
	}

	// Regular gameplay loadProfiles must remain unchanged: return error without modifying disk.
	if _, err := loadProfiles(path); err == nil {
		t.Fatal("loadProfiles accepted corrupted file")
	}
	if got, err := os.ReadFile(path); err != nil || !bytes.Equal(got, corruptRaw) {
		t.Fatal("loadProfiles modified the corrupted file")
	}
	if preserved := preservedCorruptFiles(t, path); len(preserved) != 0 {
		t.Fatalf("loadProfiles unexpectedly created preserved files: %v", preserved)
	}

	// Saving over a corrupt file preserves the corrupted original and only backs up valid data.
	v3 := syntheticProfileSet("x", "Three")
	if err := v3.save(path); err != nil {
		t.Fatal(err)
	}
	preserved := preservedCorruptFiles(t, path)
	if len(preserved) != 1 {
		t.Fatalf("got %d preserved corrupt files, want 1", len(preserved))
	}
	if got, err := os.ReadFile(preserved[0]); err != nil || !bytes.Equal(got, corruptRaw) {
		t.Fatal("preserved corrupt copy did not match original bytes")
	}
	backups := listProfileBackups(path)
	if len(backups) != 3 || !profilesEqual(backups[0].profiles, v3) || !profilesEqual(backups[1].profiles, v2) || !profilesEqual(backups[2].profiles, v1) {
		t.Fatal("known-good backups were polluted or lost after saving over corrupt file")
	}
}

func TestLoadEditorProfilesRecoveryConsentAndPreservation(t *testing.T) {
	origChoose := chooseRecoveryBackup
	t.Cleanup(func() { chooseRecoveryBackup = origChoose })

	t.Run("missing and valid files never prompt", func(t *testing.T) {
		prompted := false
		chooseRecoveryBackup = func(backups []profileBackup, err error) (profileBackup, bool, error) {
			prompted = true
			return profileBackup{}, false, nil
		}
		path := filepath.Join(t.TempDir(), profilesFile)
		got, err := loadEditorProfiles(path, nil)
		if err != nil || prompted || got.Default.Executable != "" || len(got.Games) != 0 {
			t.Fatalf("missing file load failed or prompted: err=%v prompted=%v", err, prompted)
		}
		v1 := syntheticProfileSet("a", "Clean")
		if err := v1.save(path); err != nil {
			t.Fatal(err)
		}
		got, err = loadEditorProfiles(path, nil)
		if err != nil || prompted || !profilesEqual(got, v1) {
			t.Fatalf("valid file load failed or prompted: err=%v prompted=%v", err, prompted)
		}
	})

	t.Run("corrupt with no backups returns original error", func(t *testing.T) {
		prompted := false
		chooseRecoveryBackup = func(backups []profileBackup, err error) (profileBackup, bool, error) {
			prompted = true
			return profileBackup{}, false, nil
		}
		path := filepath.Join(t.TempDir(), profilesFile)
		corrupt := []byte(`{"standalone":true}`)
		if err := os.WriteFile(path, corrupt, 0o600); err != nil {
			t.Fatal(err)
		}
		if _, err := loadEditorProfiles(path, nil); err == nil || errors.Is(err, errBackupRecoveryCancelled) {
			t.Fatalf("expected original load error, got %v", err)
		}
		if prompted {
			t.Fatal("prompted for recovery when no backups existed")
		}
		if got, err := os.ReadFile(path); err != nil || !bytes.Equal(got, corrupt) {
			t.Fatal("corrupted file was altered when no backups existed")
		}
	})

	t.Run("declining consent leaves corrupt file untouched", func(t *testing.T) {
		path := filepath.Join(t.TempDir(), profilesFile)
		v1 := syntheticProfileSet("a", "First")
		if err := v1.save(path); err != nil {
			t.Fatal(err)
		}
		corrupt := []byte(`not json at all`)
		if err := os.WriteFile(path, corrupt, 0o600); err != nil {
			t.Fatal(err)
		}
		chooseRecoveryBackup = func(backups []profileBackup, err error) (profileBackup, bool, error) {
			if len(backups) != 1 {
				t.Fatalf("expected 1 backup offered, got %d", len(backups))
			}
			return profileBackup{}, false, nil
		}
		if _, err := loadEditorProfiles(path, nil); !errors.Is(err, errBackupRecoveryCancelled) {
			t.Fatalf("expected errBackupRecoveryCancelled, got %v", err)
		}
		if got, err := os.ReadFile(path); err != nil || !bytes.Equal(got, corrupt) {
			t.Fatal("declined recovery modified the corrupted file")
		}
		if preserved := preservedCorruptFiles(t, path); len(preserved) != 0 {
			t.Fatalf("declined recovery should not create preserved copy: %v", preserved)
		}
	})

	t.Run("explicit consent preserves corrupt original and restores chosen backup", func(t *testing.T) {
		cases := []struct {
			name    string
			corrupt func(t *testing.T, path string) []byte
		}{
			{
				name: "truncated json",
				corrupt: func(t *testing.T, path string) []byte {
					data := []byte(`{"default": {`)
					if err := os.WriteFile(path, data, 0o600); err != nil {
						t.Fatal(err)
					}
					return data
				},
			},
			{
				name: "missing default",
				corrupt: func(t *testing.T, path string) []byte {
					data := []byte(`{"games":[]}`)
					if err := os.WriteFile(path, data, 0o600); err != nil {
						t.Fatal(err)
					}
					return data
				},
			},
			{
				name: "invalid battery alert",
				corrupt: func(t *testing.T, path string) []byte {
					data := []byte(`{"batteryAlert":99,"default":{}}`)
					if err := os.WriteFile(path, data, 0o600); err != nil {
						t.Fatal(err)
					}
					return data
				},
			},
			{
				name: "oversized file",
				corrupt: func(t *testing.T, path string) []byte {
					f, err := os.Create(path)
					if err != nil {
						t.Fatal(err)
					}
					if err := f.Truncate(maxProfileBytes + 1); err != nil {
						f.Close()
						t.Fatal(err)
					}
					f.Close()
					return nil
				},
			},
		}

		for _, tc := range cases {
			t.Run(tc.name, func(t *testing.T) {
				path := filepath.Join(t.TempDir(), profilesFile)
				v1 := syntheticProfileSet("a", "GameOne")
				v2 := syntheticProfileSet("b", "GameOne", "GameTwo")
				if err := v1.save(path); err != nil {
					t.Fatal(err)
				}
				if err := v2.save(path); err != nil {
					t.Fatal(err)
				}
				corruptBytes := tc.corrupt(t, path)
				chooseRecoveryBackup = func(backups []profileBackup, err error) (profileBackup, bool, error) {
					if len(backups) != 2 {
						t.Fatalf("expected 2 backups, got %d", len(backups))
					}
					// Choose the older backup (v1) explicitly to prove selection is respected.
					return backups[1], true, nil
				}
				got, err := loadEditorProfiles(path, nil)
				if err != nil {
					t.Fatalf("loadEditorProfiles recovery failed: %v", err)
				}
				if !profilesEqual(got, v1) {
					t.Fatal("recovered profiles did not match selected backup")
				}
				reloaded, err := loadProfiles(path)
				if err != nil || !profilesEqual(reloaded, v1) {
					t.Fatalf("restored file on disk did not reload cleanly: %v", err)
				}
				preserved := preservedCorruptFiles(t, path)
				if len(preserved) != 1 {
					t.Fatalf("expected 1 preserved corrupt file, got %d", len(preserved))
				}
				if corruptBytes != nil {
					savedCorrupt, err := os.ReadFile(preserved[0])
					if err != nil || !bytes.Equal(savedCorrupt, corruptBytes) {
						t.Fatal("preserved corrupt copy did not match corrupted original")
					}
				} else {
					info, err := os.Stat(preserved[0])
					if err != nil || info.Size() != maxProfileBytes+1 {
						t.Fatalf("preserved oversized corrupt file size mismatch: %v", err)
					}
				}
				// Rotating backups later must never delete the preserved corrupt original.
				for _, tag := range []string{"x", "y", "lb", "rb"} {
					if err := syntheticProfileSet(tag, "Later").save(path); err != nil {
						t.Fatal(err)
					}
				}
				if _, err := os.Stat(preserved[0]); err != nil {
					t.Fatalf("backup rotation removed preserved corrupt original: %v", err)
				}
			})
		}
	})
}

func TestBackupsSkipInvalidHardlinkedAndNeverExport(t *testing.T) {
	root := t.TempDir()
	path := filepath.Join(root, profilesFile)
	v1 := syntheticProfileSet("a", "LocalOnly")
	v2 := syntheticProfileSet("b", "LocalOnly", "Second")
	if err := v1.save(path); err != nil {
		t.Fatal(err)
	}
	if err := v2.save(path); err != nil {
		t.Fatal(err)
	}

	bdir := profileBackupsDir(path)
	// Stray corrupt and invalid-schema files inside backups/ must be ignored.
	if err := os.WriteFile(filepath.Join(bdir, "backup-00000099-20261213-220000.bak"), []byte("{bad"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(bdir, "backup-00000098-20261213-220000.bak"), []byte(`{"batteryAlert":99,"default":{}}`), 0o600); err != nil {
		t.Fatal(err)
	}
	// Hardlink dropped into backups/ must be rejected (NumberOfLinks != 1).
	external := filepath.Join(root, "external.json")
	if err := os.WriteFile(external, canonicalProfiles(syntheticProfileSet("x", "Linked")), 0o600); err != nil {
		t.Fatal(err)
	}
	linkedBackup := filepath.Join(bdir, "backup-00000097-20261213-220000.bak")
	if err := os.Link(external, linkedBackup); err == nil {
		backups := listProfileBackups(path)
		for _, b := range backups {
			if strings.EqualFold(b.path, linkedBackup) {
				t.Fatal("accepted hardlinked backup file")
			}
		}
	}

	backups := listProfileBackups(path)
	if len(backups) != 2 || !profilesEqual(backups[0].profiles, v2) || !profilesEqual(backups[1].profiles, v1) {
		t.Fatalf("unexpected valid backups list: got %d", len(backups))
	}

	// Backups must never be discovered as shareable layouts or read as layouts.
	if found := findLayouts(filepath.Join(root, "layouts"), ""); len(found) != 0 {
		t.Fatalf("findLayouts discovered backup files: %v", found)
	}
	if _, err := readLayout(backups[0].path); err == nil {
		t.Fatal("readLayout accepted a profile backup file")
	}

	// Backup UI dialogs must never offer export controls.
	for _, recovery := range []bool{false, true} {
		layout := backupDialogLayout(recovery)
		for _, c := range layout.controls {
			if int(c.id) == layoutExport || strings.Contains(strings.ToLower(c.title), "export") {
				t.Fatalf("backup dialog (recovery=%v) contains export control %+v", recovery, c)
			}
		}
	}
}

func TestBackupDialogUIAndApplyBackupInEditor(t *testing.T) {
	origConfirm := confirmBackupRestore
	t.Cleanup(func() { confirmBackupRestore = origConfirm })

	dir := t.TempDir()
	path := filepath.Join(dir, profilesFile)
	v1 := syntheticProfileSet("a", "Starlight")
	v2 := syntheticProfileSet("b", "Starlight", "Nebula")
	v3 := syntheticProfileSet("x", "Comet")
	for _, v := range []profileSet{v1, v2, v3} {
		if err := v.save(path); err != nil {
			t.Fatal(err)
		}
	}
	backups := listProfileBackups(path)
	if len(backups) != 3 {
		t.Fatalf("got %d backups, want 3", len(backups))
	}

	t.Run("empty state dialog", func(t *testing.T) {
		d := &backupModal{layout: backupDialogLayout(false), selected: -1}
		d.ctx = context.Background()
		hiddenDialog(t, d, d.layout.template(), backupProc)
		if enabled, _, _ := editorIsWindowEnabled.Call(d.style.control(saveButton)); enabled != 0 {
			t.Fatal("Restore button should be disabled when no backups exist")
		}
		if title := windowText(d.style.control(layoutTitle)); title != "No local backups yet" {
			t.Fatalf("unexpected empty title: %q", title)
		}
		_ = dialogPixels(t, d.style)
	})

	t.Run("editor restore flow and undo safety", func(t *testing.T) {
		e := hiddenEditor(t, v3.clone())
		e.profile = 1 // Comet
		e.loadProfiles()
		e.syncDraft()

		d := &backupModal{
			layout:       backupDialogLayout(false),
			backups:      backups,
			currentSaved: e.saved,
			hasUnsaved:   true,
			selected:     -1,
		}
		d.ctx = context.Background()
		hiddenDialog(t, d, d.layout.template(), backupProc)

		if count := int(d.send(backupList, 0x18b, 0, 0)); count != 3 { // LB_GETCOUNT
			t.Fatalf("backupList count = %d, want 3", count)
		}
		// Select backup index 1 (v2: Starlight + Nebula).
		d.send(backupList, lbSetCurSel, 1, 0)
		d.selectBackup(1)
		if d.selected != 1 || len(d.lines) == 0 {
			t.Fatal("selecting backup did not populate preview details")
		}
		// Exercise custom GDI painting for both listboxes.
		_ = dialogPixels(t, d.style)

		// Declining confirmation must not accept.
		confirmBackupRestore = func(hwnd uintptr, b profileBackup, hasUnsaved bool) bool {
			if !hasUnsaved {
				t.Error("expected hasUnsaved=true")
			}
			return false
		}
		if d.acceptSelected() {
			t.Fatal("acceptSelected succeeded despite declined confirmation")
		}

		// Accepting confirmation loads backup into editor draft as dirty (not saved yet).
		confirmBackupRestore = func(hwnd uintptr, b profileBackup, hasUnsaved bool) bool { return true }
		if !d.acceptSelected() {
			t.Fatal("acceptSelected failed after confirmation")
		}
		e.applyBackup(d.chosen.profiles)
		if !profilesEqual(e.profiles, v2) {
			t.Fatal("applyBackup did not load chosen backup into editor")
		}
		if e.profile != 0 {
			t.Fatalf("expected fallback to default profile when Comet absent, got %d", e.profile)
		}
		if !e.dirty {
			t.Fatal("restoring an older backup into editor should mark draft dirty until saved")
		}
		// Undo changes must still revert cleanly back to v3 (e.saved).
		e.revertChanges()
		if !profilesEqual(e.profiles, v3) || e.dirty {
			t.Fatal("revertChanges did not undo restored backup draft")
		}
	})

	t.Run("recovery dialog defaults to cancel and renders cleanly", func(t *testing.T) {
		d := &backupModal{
			layout:   backupDialogLayout(true),
			backups:  backups,
			recovery: true,
			selected: -1,
		}
		d.ctx = context.Background()
		hiddenDialog(t, d, d.layout.template(), backupProc)

		defID, _, _ := editorSendMessage.Call(d.hwnd.Load(), 0x400, 0, 0) // DM_GETDEFID
		if uint16(defID) != cancelButton {
			t.Fatalf("recovery dialog default button = %d, want cancelButton (%d)", uint16(defID), cancelButton)
		}
		if d.selected != 0 {
			t.Fatalf("expected latest backup preselected for review, got %d", d.selected)
		}
		_ = dialogPixels(t, d.style)
		// Explicit acceptance in recovery mode succeeds without extra confirmation box.
		if !d.acceptSelected() || !profilesEqual(d.chosen.profiles, v3) {
			t.Fatal("recovery acceptSelected did not return selected backup")
		}
	})
}

func preservedCorruptFiles(t *testing.T, profilesPath string) []string {
	t.Helper()
	dir := profileBackupsDir(profilesPath)
	entries, err := os.ReadDir(dir)
	if err != nil {
		if errors.Is(err, os.ErrNotExist) {
			return nil
		}
		t.Fatal(err)
	}
	var out []string
	for _, e := range entries {
		name := strings.ToLower(e.Name())
		if strings.HasPrefix(name, corruptBackupPrefix) && strings.HasSuffix(name, profileBackupExt) {
			out = append(out, filepath.Join(dir, e.Name()))
		}
	}
	return out
}
