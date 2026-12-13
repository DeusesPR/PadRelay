// Package about shows PadRelay's version, copyright, warranty and license notices.
package about

import (
	"fmt"
	"os"
	"os/exec"
	"path/filepath"

	"golang.org/x/sys/windows"
	"padrelay.local/padrelay/meta"
)

// Show displays the About PadRelay dialog owned by owner (0 for the tray).
func Show(owner uintptr) {
	aboutDialog(owner).show()
}

// Notice formats the concise About PadRelay text for the given version.
func Notice(version string) string {
	heading := meta.Name
	if version != "" {
		heading += " " + version
	}
	return fmt.Sprintf(
		"%s\n\n%s\n%s.\n\n%s.\n%s Third-party components retain their own notices.\n\nSource: %s",
		heading, meta.Copyright, meta.UpstreamCopyright, meta.License, meta.Warranty, meta.SourceURL,
	)
}

type dialog struct {
	version    string
	licenseDir func() string
	message    func(body string, flags uint32) bool
	openDir    func(dir string) error
}

func aboutDialog(owner uintptr) dialog {
	title, _ := windows.UTF16PtrFromString("About " + meta.Name)
	extra := uint32(windows.MB_SETFOREGROUND)
	if owner == 0 {
		extra |= windows.MB_TOPMOST
	}
	message := func(body string, flags uint32) bool {
		text, _ := windows.UTF16PtrFromString(body)
		const idYes = 6
		result, err := windows.MessageBox(windows.HWND(owner), text, title, flags|extra)
		return err == nil && result == idYes
	}
	return dialog{
		version:    meta.Version,
		licenseDir: installedLicenseDir,
		message:    message,
		openDir: func(dir string) error {
			return exec.Command("explorer.exe", dir).Start()
		},
	}
}

func installedLicenseDir() string {
	exe, err := os.Executable()
	if err != nil || exe == "" {
		return ""
	}
	return licenseDirForExe(exe)
}

func licenseDirForExe(exe string) string {
	if exe == "" {
		return ""
	}
	dir := filepath.Join(filepath.Dir(exe), "licenses")
	stat, err := os.Stat(dir)
	if err != nil || !stat.IsDir() {
		return ""
	}
	return dir
}

func (d dialog) show() {
	info := Notice(d.version)
	var dir string
	if d.licenseDir != nil {
		dir = d.licenseDir()
	}
	if dir == "" {
		d.message(info, windows.MB_ICONINFORMATION)
		return
	}
	if d.message(info+"\n\nOpen the licenses folder?", windows.MB_ICONINFORMATION|windows.MB_YESNO|windows.MB_DEFBUTTON2) {
		if err := d.openDir(dir); err != nil {
			d.message("You can find the licenses in "+dir, windows.MB_ICONINFORMATION)
		}
	}
}
