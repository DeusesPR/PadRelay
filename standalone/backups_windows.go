package standalone

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"time"

	"golang.org/x/sys/windows"
	"padrelay.local/padrelay/helper"
)

const (
	maxProfileBackups       = 3
	profileBackupsDirName   = "backups"
	profileBackupPrefix     = "backup-"
	profileBackupExt        = ".bak"
	corruptBackupPrefix     = "corrupt-"
	maxCorruptPreserveBytes = 64 << 20
)

var (
	errBackupRecoveryCancelled = errors.New("Your profiles file was left unchanged. Open the editor again anytime to restore a backup.")
	errBackupStoreUnsafe       = errors.New("PadRelay couldn’t access the local backups folder safely.")
	errBackupInvalid           = errors.New("That backup file is no longer available or valid.")
	errCorruptPreserve         = errors.New("PadRelay couldn’t preserve your original profiles file before restoring.")
)

type profileBackup struct {
	path     string
	seq      uint64
	savedAt  time.Time
	profiles profileSet
	raw      []byte
}

func defaultProfilesPath() (string, error) {
	dataDir, err := helper.GetDataDir()
	if err != nil {
		return "", err
	}
	return filepath.Join(dataDir, profilesFile), nil
}

func profileBackupsDir(profilesPath string) string {
	return filepath.Join(filepath.Dir(filepath.Clean(profilesPath)), profileBackupsDirName)
}

func parseBackupFilename(name string) (uint64, bool) {
	lower := strings.ToLower(name)
	if !strings.HasPrefix(lower, profileBackupPrefix) || !strings.HasSuffix(lower, profileBackupExt) {
		return 0, false
	}
	rest := name[len(profileBackupPrefix) : len(name)-len(profileBackupExt)]
	seqStr, _, ok := strings.Cut(rest, "-")
	if !ok || seqStr == "" {
		return 0, false
	}
	seq, err := strconv.ParseUint(seqStr, 10, 64)
	if err != nil || seq == 0 {
		return 0, false
	}
	return seq, true
}

func formatBackupFilename(seq uint64, when time.Time) string {
	return fmt.Sprintf("%s%08d-%s%s", profileBackupPrefix, seq, when.Format("20060102-150405"), profileBackupExt)
}

func ensureLocalBackupDir(profilesPath string) (string, error) {
	parent := filepath.Clean(filepath.Dir(profilesPath))
	if !localDirectory(parent) {
		return "", errBackupStoreUnsafe
	}
	dir := filepath.Join(parent, profileBackupsDirName)
	if err := os.Mkdir(dir, 0o700); err != nil && !os.IsExist(err) {
		return "", err
	}
	if !localDirectory(dir) {
		return "", errBackupStoreUnsafe
	}
	return dir, nil
}

func openLocalRegularFile(path string, allowHardlinks bool) (*os.File, windows.ByHandleFileInformation, error) {
	var info windows.ByHandleFileInformation
	path = filepath.Clean(path)
	base := filepath.Base(path)
	stem, _, _ := strings.Cut(base, ".")
	stem = strings.TrimRight(stem, " ")
	if !filepath.IsAbs(path) || !filepath.IsLocal(base) || (stem != "" && !filepath.IsLocal(stem)) ||
		strings.Contains(base, ":") || !localDirectory(filepath.Dir(path)) {
		return nil, info, errBackupStoreUnsafe
	}
	name, err := windows.UTF16PtrFromString(path)
	if err != nil {
		return nil, info, errBackupStoreUnsafe
	}
	const reject = windows.FILE_ATTRIBUTE_DIRECTORY | windows.FILE_ATTRIBUTE_REPARSE_POINT | windows.FILE_ATTRIBUTE_OFFLINE |
		windows.FILE_ATTRIBUTE_RECALL_ON_OPEN | windows.FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
	attrs, err := windows.GetFileAttributes(name)
	if err != nil {
		if errors.Is(err, windows.ERROR_FILE_NOT_FOUND) || errors.Is(err, windows.ERROR_PATH_NOT_FOUND) {
			return nil, info, os.ErrNotExist
		}
		return nil, info, err
	}
	if attrs&reject != 0 {
		return nil, info, errBackupStoreUnsafe
	}
	h, err := windows.CreateFile(name, windows.GENERIC_READ, windows.FILE_SHARE_READ|windows.FILE_SHARE_WRITE|windows.FILE_SHARE_DELETE, nil,
		windows.OPEN_EXISTING, windows.FILE_FLAG_OPEN_REPARSE_POINT|windows.FILE_FLAG_OPEN_NO_RECALL, 0)
	if err != nil {
		if errors.Is(err, windows.ERROR_FILE_NOT_FOUND) || errors.Is(err, windows.ERROR_PATH_NOT_FOUND) {
			return nil, info, os.ErrNotExist
		}
		return nil, info, err
	}
	f := os.NewFile(uintptr(h), path)
	ft, err := windows.GetFileType(h)
	if err != nil || ft != windows.FILE_TYPE_DISK {
		_ = f.Close()
		return nil, info, errBackupStoreUnsafe
	}
	if err := windows.GetFileInformationByHandle(h, &info); err != nil || info.FileAttributes&reject != 0 || (!allowHardlinks && info.NumberOfLinks != 1) {
		_ = f.Close()
		return nil, info, errBackupStoreUnsafe
	}
	return f, info, nil
}

func isLocalRegularProfileFile(path string) bool {
	f, _, err := openLocalRegularFile(path, true)
	if err != nil {
		return false
	}
	_ = f.Close()
	return true
}

func readLocalBackupData(path string) ([]byte, time.Time, error) {
	f, info, err := openLocalRegularFile(path, false)
	if err != nil {
		return nil, time.Time{}, err
	}
	defer f.Close()
	if info.FileSizeHigh != 0 || int64(info.FileSizeLow) > maxProfileBytes {
		return nil, time.Time{}, errProfileSize
	}
	data, err := io.ReadAll(io.LimitReader(f, maxProfileBytes+1))
	if err != nil {
		return nil, time.Time{}, err
	}
	if len(data) > maxProfileBytes {
		return nil, time.Time{}, errProfileSize
	}
	return data, time.Unix(0, info.LastWriteTime.Nanoseconds()), nil
}

func highestBackupSeq(dir string) uint64 {
	entries, err := os.ReadDir(dir)
	if err != nil {
		return 0
	}
	var highest uint64
	for _, entry := range entries {
		if seq, ok := parseBackupFilename(entry.Name()); ok && seq > highest {
			highest = seq
		}
	}
	return highest
}

// listProfileBackups returns all valid local known-good backups for profilesPath,
// ordered newest first. Corrupt, oversized or non-local files are skipped.
func listProfileBackups(profilesPath string) []profileBackup {
	dir := profileBackupsDir(profilesPath)
	if !localDirectory(dir) {
		return nil
	}
	entries, err := os.ReadDir(dir)
	if err != nil {
		return nil
	}
	type candidate struct {
		path string
		seq  uint64
	}
	var candidates []candidate
	for _, entry := range entries {
		if !entry.Type().IsRegular() {
			continue
		}
		if seq, ok := parseBackupFilename(entry.Name()); ok {
			candidates = append(candidates, candidate{path: filepath.Join(dir, entry.Name()), seq: seq})
		}
	}
	slices.SortFunc(candidates, func(a, b candidate) int {
		if a.seq > b.seq {
			return -1
		}
		if a.seq < b.seq {
			return 1
		}
		return strings.Compare(b.path, a.path)
	})
	var backups []profileBackup
	for _, c := range candidates {
		data, modTime, err := readLocalBackupData(c.path)
		if err != nil {
			continue
		}
		set, err := parseProfiles(data)
		if err != nil {
			continue
		}
		backups = append(backups, profileBackup{
			path:     c.path,
			seq:      c.seq,
			savedAt:  modTime,
			profiles: set,
			raw:      data,
		})
	}
	return backups
}

func writeProfileBackupSnapshot(profilesPath string, data []byte, savedAt time.Time) error {
	if _, err := parseProfiles(data); err != nil {
		return err
	}
	dir, err := ensureLocalBackupDir(profilesPath)
	if err != nil {
		return err
	}
	existing := listProfileBackups(profilesPath)
	if len(existing) > 0 && bytes.Equal(existing[0].raw, data) {
		for _, old := range existing[min(len(existing), maxProfileBackups):] {
			_ = os.Remove(old.path)
		}
		return nil
	}
	if savedAt.IsZero() {
		savedAt = time.Now()
	}
	seq := highestBackupSeq(dir) + 1
	dst := filepath.Join(dir, formatBackupFilename(seq, savedAt))
	if err := writeAtomic(dst, data); err != nil {
		return err
	}
	_ = os.Chtimes(dst, savedAt, savedAt)
	valid := listProfileBackups(profilesPath)
	for _, old := range valid[min(len(valid), maxProfileBackups):] {
		_ = os.Remove(old.path)
	}
	return nil
}

// preserveCorruptProfiles copies an existing local regular profiles file byte-for-byte
// into a unique file in the local backups folder without modifying or overwriting any
// prior preserved copies.
func preserveCorruptProfiles(profilesPath string) (string, error) {
	src, info, err := openLocalRegularFile(profilesPath, true)
	if err != nil {
		if errors.Is(err, os.ErrNotExist) {
			return "", os.ErrNotExist
		}
		return "", errCorruptPreserve
	}
	defer src.Close()
	size := int64(info.FileSizeHigh)<<32 | int64(info.FileSizeLow)
	if size < 0 || size > maxCorruptPreserveBytes {
		return "", errCorruptPreserve
	}
	dir, err := ensureLocalBackupDir(profilesPath)
	if err != nil {
		return "", errCorruptPreserve
	}
	stamp := time.Now().Format("20060102-150405")
	for attempt := 1; attempt <= 9999; attempt++ {
		dst := filepath.Join(dir, fmt.Sprintf("%s%s-%02d%s", corruptBackupPrefix, stamp, attempt, profileBackupExt))
		out, err := os.OpenFile(dst, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
		if errors.Is(err, os.ErrExist) {
			continue
		}
		if err != nil {
			return "", errCorruptPreserve
		}
		written, copyErr := io.Copy(out, io.LimitReader(src, maxCorruptPreserveBytes+1))
		closeErr := out.Close()
		if copyErr != nil || closeErr != nil || written > maxCorruptPreserveBytes {
			_ = os.Remove(dst)
			return "", errCorruptPreserve
		}
		return dst, nil
	}
	return "", errCorruptPreserve
}

// prepareBackupBeforeSave snapshots an existing valid profiles file that has not
// yet been backed up (for example after upgrading from an older version), or
// preserves a corrupted original before overwriting it.
func prepareBackupBeforeSave(path string) error {
	src, info, err := openLocalRegularFile(path, true)
	if err != nil {
		if errors.Is(err, os.ErrNotExist) {
			return nil
		}
		return nil
	}
	size := int64(info.FileSizeHigh)<<32 | int64(info.FileSizeLow)
	var raw []byte
	var readErr error
	if size >= 0 && size <= maxProfileBytes {
		raw, readErr = io.ReadAll(io.LimitReader(src, maxProfileBytes+1))
	} else {
		readErr = errProfileSize
	}
	_ = src.Close()
	if readErr == nil && len(raw) <= maxProfileBytes {
		if _, err := parseProfiles(raw); err == nil {
			modTime := time.Unix(0, info.LastWriteTime.Nanoseconds())
			if err := writeProfileBackupSnapshot(path, raw, modTime); err != nil {
				slog.Warn("Could not back up previous profiles", "error", err)
			}
			return nil
		}
	}
	preserved, err := preserveCorruptProfiles(path)
	if err != nil {
		return err
	}
	slog.Warn("Preserved corrupted profiles file before saving", "preserved", preserved)
	return nil
}

func recordProfileBackup(path string, data []byte) {
	if err := writeProfileBackupSnapshot(path, data, time.Now()); err != nil {
		slog.Warn("Could not save profile backup", "error", err)
	}
}

// restoreProfileBackup validates the chosen local backup, preserves any existing
// corrupted profiles file first, and atomically writes the backup to profilesPath.
func restoreProfileBackup(profilesPath string, chosen profileBackup) (profileSet, string, error) {
	dir := profileBackupsDir(profilesPath)
	if !localDirectory(dir) || !strings.EqualFold(filepath.Clean(filepath.Dir(chosen.path)), filepath.Clean(dir)) {
		return profileSet{}, "", errBackupInvalid
	}
	data, _, err := readLocalBackupData(chosen.path)
	if err != nil {
		return profileSet{}, "", errBackupInvalid
	}
	restored, err := parseProfiles(data)
	if err != nil {
		return profileSet{}, "", errBackupInvalid
	}
	preserved, err := preserveCorruptProfiles(profilesPath)
	if err != nil && !errors.Is(err, os.ErrNotExist) {
		return profileSet{}, "", err
	}
	if err := writeAtomic(profilesPath, data); err != nil {
		return profileSet{}, preserved, err
	}
	return restored, preserved, nil
}

func canonicalProfiles(s profileSet) []byte {
	data, _ := json.Marshal(s)
	return data
}

func backupTitle(index int, b profileBackup) string {
	if index == 0 {
		return "Latest backup"
	}
	return "Backup from " + b.savedAt.Format("Jan 2, 2006")
}

func backupListLabel(b profileBackup, currentSaved []byte) string {
	return b.savedAt.Format("Jan 2, 2006  15:04:05") + "   ·   " + backupSubtitle(b, currentSaved)
}

func backupSubtitle(b profileBackup, currentSaved []byte) string {
	summary := "Default profile only"
	switch n := len(b.profiles.Games); n {
	case 0:
	case 1:
		summary = "Default + 1 game"
	default:
		summary = fmt.Sprintf("Default + %d games", n)
	}
	if len(currentSaved) > 0 && bytes.Equal(canonicalProfiles(b.profiles), currentSaved) {
		summary += " · Current save"
	}
	return summary
}

func summarizeBackupProfile(p profile) string {
	var parts []string
	if n := len(p.Bindings); n == 1 {
		parts = append(parts, "1 custom button")
	} else if n > 1 {
		parts = append(parts, fmt.Sprintf("%d custom buttons", n))
	}
	if n := len(p.Axes); n == 1 {
		parts = append(parts, "1 custom stick/pad")
	} else if n > 1 {
		parts = append(parts, fmt.Sprintf("%d custom sticks/pads", n))
	}
	if n := len(p.Sets); n == 1 {
		parts = append(parts, "1 action set")
	} else if n > 1 {
		parts = append(parts, fmt.Sprintf("%d action sets", n))
	}
	if p.GameRumbleReduction != 0 {
		parts = append(parts, fmt.Sprintf("%d%% vibration", 100-p.GameRumbleReduction))
	}
	if len(parts) == 0 {
		return "Original controls"
	}
	return strings.Join(parts, ", ")
}

func backupDetailsLines(b profileBackup, recovery bool) []layoutLine {
	var rows []layoutLine
	add := func(label, value string) { rows = append(rows, layoutLine{label: label, value: value}) }
	add("Saved", b.savedAt.Format("Jan 2, 2006  15:04:05"))
	switch n := len(b.profiles.Games); n {
	case 0:
		add("Profiles", "Default profile")
	case 1:
		add("Profiles", "Default profile + 1 game")
	default:
		add("Profiles", fmt.Sprintf("Default profile + %d games", n))
	}
	if b.profiles.BatteryAlert > 0 {
		add("Battery alert", fmt.Sprintf("%d%%", b.profiles.BatteryAlert))
	}
	add("Included profiles", "")
	add("Default profile", summarizeBackupProfile(b.profiles.Default))
	const maxListedGames = 25
	for i, g := range b.profiles.Games {
		if i >= maxListedGames {
			remaining := len(b.profiles.Games) - maxListedGames
			label := "1 more game profile"
			if remaining > 1 {
				label = fmt.Sprintf("%d more game profiles", remaining)
			}
			rows = append(rows, layoutLine{label: label, note: true})
			break
		}
		add(g.displayName(), summarizeBackupProfile(g))
	}
	if recovery {
		rows = append(rows, layoutLine{label: "Restoring keeps a copy of your unreadable profiles file in the local backups folder.", note: true})
	} else {
		rows = append(rows, layoutLine{label: "Restoring loads these profiles into the editor. Save changes when you’re ready to apply them.", note: true})
	}
	return rows
}
