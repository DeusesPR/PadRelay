//! Keep the .lnk itself in the picker. Resolving it in the dialog silently
//! discards the user's launch arguments and working directory.
use super::{INVALID, Launch};
use crate::{games::local_directory, signin::manage::ComGuard};
use std::{
    path::{Path, PathBuf},
    ptr,
};
use windows::{
    Win32::{
        Foundation::{ERROR_CANCELLED, HWND},
        Storage::FileSystem::{
            FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
            FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT, FindClose, FindFirstFileW,
            WIN32_FIND_DATAW,
        },
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IPersistFile, STGM_READ},
            Environment::ExpandEnvironmentStringsW,
        },
        UI::Shell::{
            Common::COMDLG_FILTERSPEC, FOS_DONTADDTORECENT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM,
            FOS_NOCHANGEDIR, FOS_NODEREFERENCELINKS, FileOpenDialog, IFileOpenDialog,
            IShellLinkDataList, IShellLinkW, SIGDN_FILESYSPATH, SLDF_RUNAS_USER, SLGP_RAWPATH,
            ShellLink,
        },
    },
    core::{HSTRING, Interface, w},
};

pub(super) fn pick(owner: isize) -> windows::core::Result<Option<PathBuf>> {
    let _com = ComGuard::init_sta();
    // SAFETY: COM interfaces stay on this thread. The owner is PadRelay's window.
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetTitle(w!("Choose an app or shortcut"))?;
        dialog.SetOptions(
            dialog.GetOptions()?
                | FOS_FILEMUSTEXIST
                | FOS_FORCEFILESYSTEM
                | FOS_NODEREFERENCELINKS
                | FOS_NOCHANGEDIR
                | FOS_DONTADDTORECENT,
        )?;
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
            pszName: w!("Apps and shortcuts"),
            pszSpec: w!("*.exe;*.lnk"),
        }])?;
        if let Err(e) = dialog.Show(Some(HWND(owner as *mut _))) {
            if e.code() == ERROR_CANCELLED.to_hresult() {
                return Ok(None);
            }
            return Err(e);
        }
        let raw = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = raw.to_string();
        CoTaskMemFree(Some(raw.0.cast()));
        Ok(Some(PathBuf::from(path?)))
    }
}

fn text(buffer: &[u16]) -> Result<String, String> {
    let end = buffer.iter().position(|&c| c == 0).ok_or(INVALID)?;
    String::from_utf16(&buffer[..end]).map_err(|_| INVALID.into())
}

fn expanded(value: &str) -> Result<PathBuf, String> {
    let mut buffer = vec![0u16; 32768];
    let count = unsafe { ExpandEnvironmentStringsW(&HSTRING::from(value), Some(&mut buffer)) };
    if count == 0 || count as usize > buffer.len() {
        return Err(INVALID.into());
    }
    Ok(text(&buffer)?.into())
}

fn available(attrs: u32, tag: u32) -> bool {
    let pending = FILE_ATTRIBUTE_OFFLINE
        | FILE_ATTRIBUTE_RECALL_ON_OPEN
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
    // The SDK reserves four bits for the sixteen IO_REPARSE_TAG_CLOUD variants.
    attrs & pending.0 == 0
        && (attrs & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0 || tag & !0xf000 == 0x9000_001a)
}

// A synchronized Desktop can have cloud tags even on locally available
// shortcuts. Never traverse junctions or fetch an online-only shortcut.
fn local_shortcut(source: &Path) -> bool {
    let Some(raw) = source.to_str() else {
        return false;
    };
    if !source.is_absolute()
        || raw
            .get(2..)
            .is_none_or(|s| s.contains([':', '*', '?', '\0']))
        || source
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    {
        return false;
    }
    let mut path = PathBuf::new();
    for part in source.components() {
        path.push(part);
        if path.parent().is_none() {
            if path.has_root() && !local_directory(&path) {
                return false;
            }
            continue;
        }
        let mut data = WIN32_FIND_DATAW::default();
        // SAFETY: the metadata buffer is valid and every search handle is closed.
        unsafe {
            let Ok(handle) = FindFirstFileW(&HSTRING::from(path.as_path()), &mut data) else {
                return false;
            };
            let _ = FindClose(handle);
        }
        if !available(data.dwFileAttributes, data.dwReserved0)
            || (data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0) != (path != source)
        {
            return false;
        }
    }
    true
}

pub(super) fn read(source: &Path) -> Result<Launch, String> {
    if !local_shortcut(source) {
        return Err(
            "Choose a shortcut stored on this PC. For a synced shortcut, keep a local copy.".into(),
        );
    }
    let _com = ComGuard::init_sta();
    let mut buffer = vec![0u16; 32768];
    let unsupported = "Choose a shortcut to a local .exe that runs without administrator rights.";
    // SAFETY: GetPath reads the stored target without invoking Resolve or
    // executing a shell verb. Each call writes a terminated UTF-16 buffer.
    unsafe {
        let invalid = |_| unsupported.to_string();
        let link: IShellLinkW =
            CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(invalid)?;
        let file: IPersistFile = link.cast().map_err(invalid)?;
        file.Load(&HSTRING::from(source), STGM_READ)
            .map_err(invalid)?;
        let data: IShellLinkDataList = link.cast().map_err(invalid)?;
        if data.GetFlags().map_err(invalid)? & SLDF_RUNAS_USER.0 as u32 != 0 {
            return Err(unsupported.into());
        }
        link.GetPath(&mut buffer, ptr::null_mut(), SLGP_RAWPATH.0 as u32)
            .map_err(invalid)?;
        let exe = expanded(&text(&buffer)?)?;
        buffer[0] = 0;
        link.GetArguments(&mut buffer).map_err(invalid)?;
        let args = text(&buffer)?;
        if args.chars().count() > 1024
            || args.chars().any(char::is_control)
            || args.contains("        ")
        {
            return Err(
                "Shorten the shortcut’s launch options so you can review them before sign-in."
                    .into(),
            );
        }
        buffer[0] = 0;
        link.GetWorkingDirectory(&mut buffer).map_err(invalid)?;
        let directory = text(&buffer)?;
        let directory = if directory.is_empty() {
            exe.parent().ok_or(unsupported)?.to_owned()
        } else {
            expanded(&directory)?
        };
        Ok(Launch {
            exe,
            args,
            directory,
        })
    }
}

#[test]
fn only_local_cloud_files_can_be_shortcut_sources() {
    let tag = FILE_ATTRIBUTE_REPARSE_POINT.0;
    assert!(available(tag, 0x9000_301a));
    assert!(!available(
        tag | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0,
        0x9000_301a
    ));
    assert!(!available(tag, 0xa000_000c));
    assert!(!local_shortcut(Path::new(r"\\server\share\shortcut.lnk")));
}

#[test]
fn shortcut_keeps_quoted_options_and_directory_and_rejects_retargeting() {
    let _com = ComGuard::init_sta();
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("My TV setup.lnk");
    let exe = dir.path().join("Example Launcher.exe");
    let cwd = dir.path().join("Living room");
    std::fs::create_dir(&cwd).unwrap();
    std::fs::write(&exe, b"MZfixture").unwrap();
    let save = |args: &str| unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
        link.SetPath(&HSTRING::from(exe.as_path())).unwrap();
        link.SetArguments(&HSTRING::from(args)).unwrap();
        link.SetWorkingDirectory(&HSTRING::from(cwd.as_path()))
            .unwrap();
        let file: IPersistFile = link.cast().unwrap();
        file.Save(&HSTRING::from(source.as_path()), true).unwrap();
    };
    let options = r#"--fullscreen --profile "Living Room""#;
    save(options);
    let (choice, _) = super::inspect(source.clone()).unwrap();
    let stored = serde_json::to_string(&choice).unwrap();
    assert!(!stored.contains("--profile"));
    let restored: super::Choice = serde_json::from_str(&stored).unwrap();
    let launch = restored.target.launch().unwrap();
    assert_eq!(launch.command().get_current_dir(), Some(cwd.as_path()));
    assert_eq!(launch.exe, exe);
    assert_eq!(launch.args, options);
    save("--other");
    assert!(restored.target.launch().is_err());
}
