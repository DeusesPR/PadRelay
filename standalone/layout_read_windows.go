package standalone

import (
	"errors"
	"io"
	"os"
	"path/filepath"
	"strings"
	"time"

	"golang.org/x/sys/windows"
)

var (
	errLayoutFile     = errors.New("Choose a .json or .vdf file stored locally on this PC. If it is a shortcut, network file or online-only copy, save a copy locally first.")
	errLayoutTooLarge = errors.New("This layout file is too large to open.")
	errLayoutMissing  = errors.New("This layout file could not be found.")
)

func readLocalLayoutFile(path string, limit int64) ([]byte, time.Time, error) {
	base := filepath.Base(path)
	stem, _, _ := strings.Cut(base, ".")
	stem = strings.TrimRight(stem, " ")
	if limit < 0 || !filepath.IsAbs(path) || path != filepath.Clean(path) || !filepath.IsLocal(base) ||
		(stem != "" && !filepath.IsLocal(stem)) || strings.Contains(base, ":") || !localDirectory(filepath.Dir(path)) {
		return nil, time.Time{}, errLayoutFile
	}
	name, err := windows.UTF16PtrFromString(path)
	if err != nil {
		return nil, time.Time{}, errLayoutFile
	}
	const reject = windows.FILE_ATTRIBUTE_DIRECTORY | windows.FILE_ATTRIBUTE_REPARSE_POINT | windows.FILE_ATTRIBUTE_OFFLINE |
		windows.FILE_ATTRIBUTE_RECALL_ON_OPEN | windows.FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
	attrs, err := windows.GetFileAttributes(name)
	if err != nil {
		if errors.Is(err, windows.ERROR_FILE_NOT_FOUND) || errors.Is(err, windows.ERROR_PATH_NOT_FOUND) {
			return nil, time.Time{}, errLayoutMissing
		}
		return nil, time.Time{}, errLayoutFile
	}
	if attrs&reject != 0 {
		return nil, time.Time{}, errLayoutFile
	}
	h, err := windows.CreateFile(name, windows.GENERIC_READ, windows.FILE_SHARE_READ|windows.FILE_SHARE_WRITE|windows.FILE_SHARE_DELETE, nil,
		windows.OPEN_EXISTING, windows.FILE_FLAG_OPEN_REPARSE_POINT|windows.FILE_FLAG_OPEN_NO_RECALL, 0)
	if err != nil {
		if errors.Is(err, windows.ERROR_FILE_NOT_FOUND) || errors.Is(err, windows.ERROR_PATH_NOT_FOUND) {
			return nil, time.Time{}, errLayoutMissing
		}
		return nil, time.Time{}, errLayoutFile
	}
	f := os.NewFile(uintptr(h), path)
	defer f.Close()
	ft, err := windows.GetFileType(h)
	if err != nil || ft != windows.FILE_TYPE_DISK {
		return nil, time.Time{}, errLayoutFile
	}
	var info windows.ByHandleFileInformation
	if windows.GetFileInformationByHandle(h, &info) != nil || info.FileAttributes&reject != 0 || info.NumberOfLinks != 1 {
		return nil, time.Time{}, errLayoutFile
	}
	if info.FileSizeHigh != 0 || int64(info.FileSizeLow) > limit {
		return nil, time.Time{}, errLayoutTooLarge
	}
	data, err := io.ReadAll(io.LimitReader(f, limit+1))
	if err != nil {
		return nil, time.Time{}, errLayoutFile
	}
	if int64(len(data)) > limit {
		return nil, time.Time{}, errLayoutTooLarge
	}
	return data, time.Unix(0, info.LastWriteTime.Nanoseconds()), nil
}
