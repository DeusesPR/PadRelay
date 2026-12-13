package standalone

import (
	"bytes"
	"context"
	"encoding/binary"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"unicode/utf16"

	"golang.org/x/sys/windows"
)

func writeTestFixture(t *testing.T, path string, data []byte) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(path), 0700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, data, 0600); err != nil {
		t.Fatal(err)
	}
}

func createTestJunction(t *testing.T, link, target string) {
	t.Helper()
	if err := os.MkdirAll(link, 0700); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.Remove(link) })
	p, err := windows.UTF16PtrFromString(link)
	if err != nil {
		t.Fatal(err)
	}
	h, err := windows.CreateFile(p, windows.GENERIC_WRITE, 0, nil, windows.OPEN_EXISTING,
		windows.FILE_FLAG_BACKUP_SEMANTICS|windows.FILE_FLAG_OPEN_REPARSE_POINT, 0)
	if err != nil {
		t.Fatal(err)
	}
	defer windows.CloseHandle(h)

	subst := utf16.Encode([]rune(`\??\` + filepath.Clean(target)))
	printName := utf16.Encode([]rune(filepath.Clean(target)))
	subBytes := uint16(len(subst) * 2)
	printBytes := uint16(len(printName) * 2)
	dataLen := uint16(8 + subBytes + 2 + printBytes + 2)

	buf := make([]byte, 0, 8+int(dataLen))
	buf = binary.LittleEndian.AppendUint32(buf, 0xA0000003) // IO_REPARSE_TAG_MOUNT_POINT
	buf = binary.LittleEndian.AppendUint16(buf, dataLen)
	buf = binary.LittleEndian.AppendUint16(buf, 0)
	buf = binary.LittleEndian.AppendUint16(buf, 0)
	buf = binary.LittleEndian.AppendUint16(buf, subBytes)
	buf = binary.LittleEndian.AppendUint16(buf, subBytes+2)
	buf = binary.LittleEndian.AppendUint16(buf, printBytes)
	for _, u := range subst {
		buf = binary.LittleEndian.AppendUint16(buf, u)
	}
	buf = binary.LittleEndian.AppendUint16(buf, 0)
	for _, u := range printName {
		buf = binary.LittleEndian.AppendUint16(buf, u)
	}
	buf = binary.LittleEndian.AppendUint16(buf, 0)

	var returned uint32
	const fsctlSetReparsePoint = 0x000900A4
	if err := windows.DeviceIoControl(h, fsctlSetReparsePoint, &buf[0], uint32(len(buf)), nil, 0, &returned, nil); err != nil {
		t.Fatal(err)
	}
}

func makeSteamVDF(title, controllerType string) []byte {
	extra := ""
	if controllerType != "" {
		extra = fmt.Sprintf("\n\tcontroller_type %q", controllerType)
	}
	return []byte(fmt.Sprintf(`controller_mappings {
	title %q%s
	group { id 1 mode four_buttons inputs {
		button_a { activators { Full_Press { bindings { binding "xinput_button a" } } } }
	} }
	preset { id 0 name Default group_source_bindings { 1 "button_diamond active" } }
}`, title, extra))
}

func TestLayoutImportDialogFlags(t *testing.T) {
	const (
		ofnNoDereferenceLinks = 0x00100000
		ofnDontAddToRecent    = 0x02000000
	)
	layoutFlags := chooseFileFlags(true)
	if layoutFlags&ofnNoDereferenceLinks == 0 || layoutFlags&ofnDontAddToRecent == 0 {
		t.Fatalf("layout picker missing expected flags: %#x", layoutFlags)
	}
	gameFlags := chooseFileFlags(false)
	if gameFlags&ofnNoDereferenceLinks != 0 || gameFlags&ofnDontAddToRecent != 0 {
		t.Fatalf("game picker should not set layout-only flags: %#x", gameFlags)
	}
}

func TestLayoutImportLocalFilesOnly(t *testing.T) {
	root := t.TempDir()
	downloads := filepath.Join(root, "Downloads [Local]")
	validJSON := []byte(`{"format":"padrelay-layout-1","Title":"Downloaded setup","Profile":{}}`)
	validVDF := makeSteamVDF("Steam setup", "")

	jsonPath := filepath.Join(downloads, "Friend Layout.JSON")
	vdfPath := filepath.Join(downloads, "Steam Layout.VDF")
	writeTestFixture(t, jsonPath, validJSON)
	writeTestFixture(t, vdfPath, validVDF)

	// Ordinary local downloads carry Mark of the Web (Zone.Identifier ADS).
	// The main file must still open cleanly while direct ADS paths are rejected.
	if err := os.WriteFile(jsonPath+":Zone.Identifier", []byte("[ZoneTransfer]\r\nZoneId=3\r\n"), 0600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(jsonPath+":hidden.json", validJSON, 0600); err != nil {
		t.Fatal(err)
	}
	if got, err := readLayout(jsonPath); err != nil || got.Title != "Downloaded setup" {
		t.Fatalf("ordinary local download rejected: got=%+v err=%v", got, err)
	}
	if got, err := readLayout(vdfPath); err != nil || got.Title != "Steam setup" {
		t.Fatalf("valid local VDF rejected: got=%+v err=%v", got, err)
	}

	// Wrong extensions must be rejected even with valid payload.
	for _, name := range []string{"shortcut.lnk", "notes.txt", "program.exe", "noext"} {
		p := filepath.Join(downloads, name)
		writeTestFixture(t, p, validJSON)
		if _, err := readLayout(p); !errors.Is(err, errLayoutFile) {
			t.Errorf("expected errLayoutFile for %q, got %v", name, err)
		}
	}

	// Directory disguised with layout extension.
	for _, name := range []string{"folder.json", "folder.vdf"} {
		p := filepath.Join(downloads, name)
		if err := os.MkdirAll(p, 0700); err != nil {
			t.Fatal(err)
		}
		if _, err := readLayout(p); !errors.Is(err, errLayoutFile) {
			t.Errorf("expected errLayoutFile for directory %q, got %v", name, err)
		}
	}

	// Hardlink, junction ancestor, symlink (when permitted), and offline file.
	hardTarget := filepath.Join(root, "hard_target.json")
	writeTestFixture(t, hardTarget, validJSON)
	hardlink := filepath.Join(downloads, "hardlink.json")
	if err := os.Link(hardTarget, hardlink); err != nil {
		t.Fatal(err)
	}
	junc := filepath.Join(root, "junction")
	createTestJunction(t, junc, downloads)

	offlinePath := filepath.Join(downloads, "offline.json")
	writeTestFixture(t, offlinePath, validJSON)
	pOffline, err := windows.UTF16PtrFromString(offlinePath)
	if err != nil {
		t.Fatal(err)
	}
	if err := windows.SetFileAttributes(pOffline, windows.FILE_ATTRIBUTE_OFFLINE); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = windows.SetFileAttributes(pOffline, windows.FILE_ATTRIBUTE_NORMAL) })

	rejected := []string{
		jsonPath + ":Zone.Identifier",
		jsonPath + ":hidden.json",
		hardlink,
		filepath.Join(junc, "Friend Layout.JSON"),
		filepath.Join(junc, "Steam Layout.VDF"),
		offlinePath,
		`..\layout.json`,
		`C:layout.json`,
		`\\server\share\layout.json`,
		`\\?\` + jsonPath,
		filepath.Join(downloads, "CON.json"),
		filepath.Join(downloads, "CON .json"),
		filepath.Join(downloads, "NUL.vdf"),
		downloads + `\missing\..\Friend Layout.JSON`,
	}
	if sym := filepath.Join(downloads, "symlink.json"); os.Symlink(jsonPath, sym) == nil {
		rejected = append(rejected, sym)
	}
	for _, candidate := range rejected {
		_, err := readLayout(candidate)
		if !errors.Is(err, errLayoutFile) {
			t.Errorf("candidate %q: got err=%v, want errLayoutFile", candidate, err)
		}
		if err != nil && !strings.Contains(strings.ToLower(err.Error()), "save a copy locally") {
			t.Errorf("expected friendly local-copy hint, got %q", err.Error())
		}
	}

	// Missing file in valid local directory.
	if _, err := readLayout(filepath.Join(downloads, "missing.json")); !errors.Is(err, errLayoutMissing) {
		t.Errorf("missing file got %v, want errLayoutMissing", err)
	}

	// Oversized files are rejected before full read.
	bigVDF := filepath.Join(downloads, "big.vdf")
	writeTestFixture(t, bigVDF, bytes.Repeat([]byte(" "), maxVDF+1))
	if _, err := readLayout(bigVDF); !errors.Is(err, errLayoutTooLarge) {
		t.Errorf("oversized VDF got %v, want errLayoutTooLarge", err)
	}
	bigJSON := filepath.Join(downloads, "big.json")
	writeTestFixture(t, bigJSON, bytes.Repeat([]byte(" "), 2*maxVDF+1))
	if _, err := readLayout(bigJSON); !errors.Is(err, errLayoutTooLarge) {
		t.Errorf("oversized JSON got %v, want errLayoutTooLarge", err)
	}
}

func TestScanLayoutsSteamLocationsAndBrackets(t *testing.T) {
	root := t.TempDir()
	savedDir := filepath.Join(root, "Saved [Layouts]")
	steam := filepath.Join(root, "Steam [Main]")
	secondLib := filepath.Join(root, "D [Games]")
	oldLib := filepath.Join(root, "Old [Library]")
	juncTarget := filepath.Join(root, "OutsideTarget")
	juncLib := filepath.Join(root, "JunctionLib")

	// Saved local layout plus a nested JSON that must NOT be found recursively.
	saved := layoutFile{Format: layoutFormat, Title: "My Saved Setup", Profile: newProfile("")}
	savedPath, err := saved.saveCopy(savedDir)
	if err != nil {
		t.Fatal(err)
	}
	writeTestFixture(t, filepath.Join(savedDir, "nested", "skip.json"), []byte(`{"format":"padrelay-layout-1","Title":"Nested","Profile":{}}`))

	// Junction library must be ignored.
	writeTestFixture(t, filepath.Join(juncTarget, "steamapps", "common", "Steam Controller Configs", "1", "config", "440", "junc.vdf"), makeSteamVDF("Junction Layout", ""))
	createTestJunction(t, juncLib, juncTarget)

	// libraryfolders.vdf with bracketed paths, legacy bare value, UNC, and junction.
	libsVDF := fmt.Sprintf("LibraryFolders {\n\t0 { path %q }\n\t1 { path %q }\n\t2 %q\n\t3 { path %q }\n\t4 { path %q }\n}",
		filepath.ToSlash(steam)+"/", secondLib, oldLib, juncLib, `\\server\share\steam`)
	writeTestFixture(t, filepath.Join(steam, "steamapps", "libraryfolders.vdf"), []byte(libsVDF))

	// App manifests across bracketed libraries.
	writeTestFixture(t, filepath.Join(steam, "steamapps", "appmanifest_440.acf"), []byte(`AppState { appid "440" name "Team Fortress" }`))
	writeTestFixture(t, filepath.Join(secondLib, "steamapps", "appmanifest_570.acf"), []byte(`AppState { appid "570" name "Arena [2]" }`))

	// Valid Steam layout locations.
	wantPaths := map[string]bool{
		strings.ToLower(savedPath): true,
	}
	addVDF := func(relRoot string, rel ...string) {
		p := filepath.Join(append([]string{relRoot}, rel...)...)
		writeTestFixture(t, p, makeSteamVDF(filepath.Base(p), ""))
		wantPaths[strings.ToLower(p)] = true
	}
	tritonPath := filepath.Join(secondLib, "steamapps", "common", "Steam Controller Configs", "100", "config", "570", "triton.vdf")
	writeTestFixture(t, tritonPath, makeSteamVDF("Triton Config", "controller_triton"))
	wantPaths[strings.ToLower(tritonPath)] = true

	addVDF(steam, "steamapps", "common", "Steam Controller Configs", "100", "config", "440", "primary.vdf")
	addVDF(oldLib, "steamapps", "common", "Steam Controller Configs", "200", "config", "730", "legacy.vdf")
	addVDF(steam, "userdata", "100", "241100", "remote", "root_remote.vdf")
	addVDF(steam, "userdata", "100", "241100", "remote", "440", "nested_remote.vdf")
	addVDF(steam, "userdata", "100", "config", "controller_configs", "root_cc.vdf")
	addVDF(steam, "userdata", "100", "config", "controller_configs", "440", "nested_cc.vdf")
	addVDF(steam, "userdata", "100", "config", "controller_config", "root_c.vdf")
	addVDF(steam, "userdata", "100", "config", "controller_config", "570", "nested_c.vdf")

	// Too-deep or off-location files must NOT be discovered (no recursive wandering).
	writeTestFixture(t, filepath.Join(steam, "userdata", "100", "241100", "remote", "440", "deeper", "too_deep.vdf"), makeSteamVDF("Too Deep", ""))
	writeTestFixture(t, filepath.Join(steam, "userdata", "100", "config", "controller_configs", "440", "deeper", "too_deep2.vdf"), makeSteamVDF("Too Deep 2", ""))
	writeTestFixture(t, filepath.Join(steam, "steamapps", "common", "Steam Controller Configs", "100", "other", "440", "wrong_dir.vdf"), makeSteamVDF("Wrong Dir", ""))

	// Pass steam with forward slashes as Windows Steam registry does.
	entries := scanLayouts(t.Context(), savedDir, filepath.ToSlash(steam))
	if len(entries) != len(wantPaths) {
		t.Fatalf("got %d entries, want %d: %+v", len(entries), len(wantPaths), entries)
	}
	if entries[0].rank != 0 || !strings.Contains(entries[0].label, "My Saved Setup") {
		t.Fatalf("expected saved layout first, got %+v", entries[0])
	}
	if entries[1].rank != 1 || !strings.Contains(entries[1].label, "Arena [2]   /   Steam Controller   ·   Triton Config") {
		t.Fatalf("expected Steam Controller layout second with bracketed app name, got %+v", entries[1])
	}
	for _, e := range entries {
		if !wantPaths[strings.ToLower(e.path)] {
			t.Errorf("unexpected layout discovered: %+v", e)
		}
		if _, err := readLayout(e.path); err != nil {
			t.Errorf("discovered layout %q failed readLayout: %v", e.path, err)
		}
	}
}

func TestScanLayoutsSkipsLinksOfflineAndOversized(t *testing.T) {
	root := t.TempDir()
	savedDir := filepath.Join(root, "saved")
	steam := filepath.Join(root, "steam")
	outside := filepath.Join(root, "outside")

	validJSON := []byte(`{"format":"padrelay-layout-1","Title":"Good Saved","Profile":{}}`)
	goodSaved := filepath.Join(savedDir, "good.json")
	writeTestFixture(t, goodSaved, validJSON)

	// Hardlink, offline, and oversized JSON in savedDir must be skipped.
	hardJSONTarget := filepath.Join(outside, "hard_target.json")
	writeTestFixture(t, hardJSONTarget, validJSON)
	if err := os.Link(hardJSONTarget, filepath.Join(savedDir, "hardlink.json")); err != nil {
		t.Fatal(err)
	}
	offlineSaved := filepath.Join(savedDir, "offline.json")
	writeTestFixture(t, offlineSaved, validJSON)
	pOffSaved, _ := windows.UTF16PtrFromString(offlineSaved)
	if err := windows.SetFileAttributes(pOffSaved, windows.FILE_ATTRIBUTE_OFFLINE); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = windows.SetFileAttributes(pOffSaved, windows.FILE_ATTRIBUTE_NORMAL) })
	writeTestFixture(t, filepath.Join(savedDir, "huge.json"), bytes.Repeat([]byte(" "), 2*maxVDF+1))

	// Valid Steam VDF plus junction, hardlink, offline, and oversized VDFs/ACF.
	goodVDF := filepath.Join(steam, "userdata", "1", "241100", "remote", "good.vdf")
	writeTestFixture(t, goodVDF, makeSteamVDF("Good Steam", ""))
	hardVDFTarget := filepath.Join(outside, "hard_target.vdf")
	writeTestFixture(t, hardVDFTarget, makeSteamVDF("Hardlink Steam", ""))
	if err := os.Link(hardVDFTarget, filepath.Join(steam, "userdata", "1", "241100", "remote", "hardlink.vdf")); err != nil {
		t.Fatal(err)
	}
	offlineVDF := filepath.Join(steam, "userdata", "1", "241100", "remote", "offline.vdf")
	writeTestFixture(t, offlineVDF, makeSteamVDF("Offline Steam", ""))
	pOffVDF, _ := windows.UTF16PtrFromString(offlineVDF)
	if err := windows.SetFileAttributes(pOffVDF, windows.FILE_ATTRIBUTE_OFFLINE); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = windows.SetFileAttributes(pOffVDF, windows.FILE_ATTRIBUTE_NORMAL) })
	writeTestFixture(t, filepath.Join(steam, "userdata", "1", "241100", "remote", "huge.vdf"), bytes.Repeat([]byte(" "), maxVDF+1))
	writeTestFixture(t, filepath.Join(steam, "steamapps", "appmanifest_999.acf"), bytes.Repeat([]byte(" "), maxVDF+1))

	writeTestFixture(t, filepath.Join(outside, "escaped.vdf"), makeSteamVDF("Escaped", ""))
	createTestJunction(t, filepath.Join(steam, "userdata", "1", "241100", "remote", "junc"), outside)
	createTestJunction(t, filepath.Join(steam, "steamapps", "common", "Steam Controller Configs", "junc"), outside)

	entries := scanLayouts(t.Context(), savedDir, steam)
	if len(entries) != 2 {
		t.Fatalf("expected only 2 clean entries, got %d: %+v", len(entries), entries)
	}

	// Junction as savedDir itself must yield nothing.
	juncSaved := filepath.Join(root, "junc_saved")
	createTestJunction(t, juncSaved, savedDir)
	if got := scanLayouts(t.Context(), juncSaved, ""); len(got) != 0 {
		t.Fatalf("followed junction savedDir: %+v", got)
	}
}

func TestScanLayoutsCancellation(t *testing.T) {
	root := t.TempDir()
	savedDir := filepath.Join(root, "saved")
	steam := filepath.Join(root, "steam")
	writeTestFixture(t, filepath.Join(savedDir, "a.json"), []byte(`{"format":"padrelay-layout-1","Title":"A","Profile":{}}`))
	writeTestFixture(t, filepath.Join(steam, "userdata", "1", "241100", "remote", "a.vdf"), makeSteamVDF("A", ""))

	ctx, cancel := context.WithCancel(t.Context())
	cancel()
	if got := scanLayouts(ctx, savedDir, steam); len(got) != 0 {
		t.Fatalf("cancelled scan returned entries: %+v", got)
	}
}
