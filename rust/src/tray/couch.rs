//! Per-user desktop preference. The sign-in service and imported profiles
//! never supply a command, path or argument to the launcher.
mod shortcut;
use super::startup::{Hkcu, RunRegistry};
use crate::layout::AppTarget;
use crate::{
    games::{local_directory, normalize_windows_path, valid_executable, win_executable},
    health::visit_processes,
    signin::{manage, session},
};
use sha2::{Digest, Sha256};
use std::os::windows::process::CommandExt;
use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

const SETTINGS: Hkcu = Hkcu(r"Software\PadRelay Next\Couch");
const INVALID: &str = "Choose a local Windows app (.exe) or a shortcut to one (.lnk).";

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Choice {
    #[serde(flatten)]
    pub target: AppTarget,
    #[serde(default)]
    pub sign_in_only: bool,
}

#[derive(serde::Serialize)]
struct Launch {
    exe: PathBuf,
    args: String,
    directory: PathBuf,
}

impl Launch {
    fn command(&self) -> Command {
        let mut command = Command::new(&self.exe);
        command.current_dir(&self.directory);
        if !self.args.is_empty() {
            // Windows shortcuts already contain a quoted command line.
            command.raw_arg(&self.args);
        }
        command
    }
}

fn owner() -> Result<String, String> {
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    let raw = exe.to_str().ok_or(INVALID)?;
    Ok(raw.strip_prefix(r"\\?\").unwrap_or(raw).into())
}

pub fn selected() -> Result<Option<Choice>, String> {
    SETTINGS
        .get_string(&owner()?)?
        .map(|value| {
            serde_json::from_str(&value).map_err(|_| "Choose your startup app again.".to_owned())
        })
        .transpose()
}

fn validate(path: &Path) -> Result<(), String> {
    if path.parent().is_some_and(local_directory)
        && path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| !n.contains(':'))
        && path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        && manage::validate_pe_header(path).is_ok()
        && valid_executable(path)
        && normalize_windows_path(path) != normalize_windows_path(Path::new(&owner()?))
    {
        Ok(())
    } else {
        Err(INVALID.into())
    }
}

pub fn set(choice: Option<&Choice>) -> Result<(), String> {
    let mut settings = SETTINGS;
    if let Some(choice) = choice {
        let value = serde_json::to_string(choice).map_err(|_| INVALID)?;
        settings.set_string(&owner()?, &value)
    } else {
        settings.delete_value(&owner()?)
    }
}

fn inspect(source: PathBuf) -> Result<(Choice, Launch), String> {
    let parent = source.parent().ok_or(INVALID)?;
    if source
        .file_name()
        .and_then(|n| n.to_str())
        .is_none_or(|n| n.contains(':'))
    {
        return Err(INVALID.into());
    }
    let launch = if source
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
    {
        shortcut::read(&source)?
    } else {
        Launch {
            exe: source.clone(),
            args: String::new(),
            directory: parent.to_owned(),
        }
    };
    validate(&launch.exe)?;
    if !local_directory(&launch.directory) {
        return Err("Choose a shortcut with a local Start in folder.".into());
    }
    // Don't save arguments. A retargeted shortcut needs fresh consent.
    let fingerprint = Sha256::digest(serde_json::to_vec(&launch).map_err(|_| INVALID)?).into();
    Ok((
        Choice {
            target: AppTarget {
                source,
                fingerprint,
            },
            sign_in_only: false,
        },
        launch,
    ))
}

impl Choice {
    pub fn label(&self) -> String {
        self.target.label()
    }
}

impl AppTarget {
    fn launch(&self) -> Result<Launch, String> {
        let (checked, launch) = inspect(self.source.clone())?;
        if self.fingerprint != checked.target.fingerprint {
            return Err(
                "The shortcut changed. Choose it again to approve the new settings.".into(),
            );
        }
        Ok(launch)
    }
}

pub fn pick(owner: isize) -> Result<Option<(Choice, String)>, String> {
    let Some(source) =
        shortcut::pick(owner).map_err(|e| format!("Couldn’t open the app picker. {e}"))?
    else {
        return Ok(None);
    };
    let (choice, launch) = inspect(source)?;
    let mut detail = launch.exe.display().to_string();
    if choice.target.source != launch.exe {
        detail = format!(
            "{}\nTarget: {detail}\nStart in: {}",
            choice.target.source.display(),
            launch.directory.display()
        );
        if !launch.args.is_empty() {
            detail.push_str(&format!("\nLaunch options\n{}", launch.args));
        }
        detail.push_str("\nThis shortcut runs even when the app is already open.");
    }
    Ok(Some((choice, detail)))
}

#[link(name = "user32")]
unsafe extern "system" {
    fn EnumWindows(callback: unsafe extern "system" fn(isize, isize) -> i32, param: isize) -> i32;
    fn GetWindowThreadProcessId(window: *mut std::ffi::c_void, pid: *mut u32) -> u32;
    fn IsWindowVisible(window: isize) -> i32;
    fn IsIconic(window: isize) -> i32;
    fn ShowWindowAsync(window: isize, command: i32) -> i32;
    fn SetForegroundWindow(window: isize) -> i32;
}

struct Windows {
    pids: Vec<u32>,
    focused: bool,
}

unsafe extern "system" fn restore(window: isize, param: isize) -> i32 {
    // SAFETY: EnumWindows visits windows synchronously while the request lives.
    let request = unsafe { &mut *(param as *mut Windows) };
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(window as *mut _, &mut pid);
        if request.pids.contains(&pid) && IsWindowVisible(window) != 0 {
            if IsIconic(window) != 0 {
                ShowWindowAsync(window, 9); // SW_RESTORE
            }
            request.focused = SetForegroundWindow(window) != 0;
            return 0;
        }
    }
    1
}

fn running(path: &Path) -> Result<Vec<u32>, String> {
    let name = path.file_name().and_then(|n| n.to_str()).ok_or(INVALID)?;
    let target = normalize_windows_path(path);
    let current = session::current_session_id().ok_or("Windows session unavailable.")?;
    let mut pids = Vec::new();
    visit_processes(|pid, image| {
        if image.eq_ignore_ascii_case(name)
            && session::process_session_id(pid) == Some(current)
            && win_executable(pid).is_some_and(|p| normalize_windows_path(&p) == target)
        {
            pids.push(pid);
        }
    })
    .map_err(|_| "Windows couldn’t check whether the app is open.")?;
    Ok(pids)
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Trigger {
    Login,
    Return,
    Manual,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Waiting,
    Skipped,
    Opened,
}

pub fn open(trigger: Trigger) -> Result<Outcome, String> {
    if trigger != Trigger::Manual && !super::startup_enabled() {
        return Ok(Outcome::Skipped);
    }
    let Some(choice) = selected()? else {
        return Ok(Outcome::Skipped);
    };
    if trigger == Trigger::Return && choice.sign_in_only {
        return Ok(Outcome::Skipped);
    }
    open_target(&choice.target)
}

pub fn open_target(choice: &AppTarget) -> Result<Outcome, String> {
    if !session::owns_unlocked_console() {
        return Ok(Outcome::Waiting);
    }
    if manage::elevation() != Some(false) {
        return Err("Open PadRelay without administrator rights to start your app.".into());
    }
    let launch = choice.launch()?;
    // A shortcut can restore a tray app or switch modes even without arguments.
    let pids = if choice.source == launch.exe {
        running(&launch.exe)?
    } else {
        Vec::new()
    };
    if !session::owns_unlocked_console() {
        return Ok(Outcome::Waiting);
    }
    if pids.is_empty() {
        launch
            .command()
            .spawn()
            .map_err(|e| format!("Couldn’t open {}. {e}", choice.label()))?;
    } else {
        let mut request = Windows {
            pids,
            focused: false,
        };
        unsafe {
            EnumWindows(restore, std::ptr::from_mut(&mut request) as isize);
        }
        if !request.focused {
            return Err(format!(
                "{} is already running. To reopen a tray app, choose its shortcut.",
                choice.label()
            ));
        }
    }
    Ok(Outcome::Opened)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn only_local_executables_and_no_recursive_start() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("My Launcher.exe");
        fs::write(&exe, b"fixture").unwrap();
        assert!(validate(&exe).is_err());
        fs::write(&exe, b"MZfixture").unwrap();
        assert!(validate(&exe).is_ok());
        for path in [
            Path::new("relative.exe"),
            Path::new(r"\\server\share\app.exe"),
            Path::new(r"C:\games\app.exe:other.exe"),
            &dir.path().join("missing.exe"),
            &env::current_exe().unwrap(),
            &dir.path().join("app.cmd"),
        ] {
            assert!(validate(path).is_err());
        }
        let (choice, _) = inspect(exe.clone()).unwrap();
        assert_eq!(choice.label(), "My Launcher");
        assert_eq!(choice.target.launch().unwrap().exe, exe);
    }
}
