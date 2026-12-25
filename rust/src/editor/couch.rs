use super::{App, dialog, shell::Shell};
use padrelay::{
    layout::AppTarget,
    tray::{
        SessionEvent, Tray,
        couch::{self, Outcome, Trigger},
    },
    wake,
};
use std::{
    thread,
    time::{Duration, Instant},
};

const SETTLE: Duration = Duration::from_millis(900);
const RETRY: Duration = Duration::from_millis(300);

struct Request {
    trigger: Trigger,
    due: Instant,
    retries: u8,
}

impl Request {
    fn new(trigger: Trigger, due: Instant) -> Self {
        Self {
            trigger,
            due,
            retries: 0,
        }
    }
}

#[derive(Default)]
struct Schedule {
    request: Option<Request>,
    locked: bool,
    handled: bool,
    resumed: Option<Instant>,
}

impl Schedule {
    fn session(&mut self, event: SessionEvent, now: Instant) {
        match event {
            SessionEvent::Suspend => {
                self.request.take_if(|r| r.trigger != Trigger::Login);
                self.handled = false;
                self.resumed = None;
            }
            SessionEvent::Locked => {
                self.locked = true;
                // Keep an in-flight resume request until we collect its result.
                // Otherwise a lock between spawn and join can run a shortcut twice.
                if self
                    .resumed
                    .take()
                    .is_none_or(|t| now.duration_since(t) > Duration::from_secs(4))
                {
                    self.request.take_if(|r| r.trigger != Trigger::Login);
                    self.handled = false;
                }
            }
            SessionEvent::Resume => {
                self.resumed = Some(now);
                if !self.locked && !self.handled && self.request.is_none() {
                    self.request = Some(Request::new(Trigger::Return, now + SETTLE));
                }
            }
            SessionEvent::Unlocked => {
                self.locked = false;
                if !self.handled {
                    self.request
                        .get_or_insert_with(|| Request::new(Trigger::Return, now))
                        .due = now;
                }
            }
        }
    }

    fn ready(&self, now: Instant) -> Option<Trigger> {
        let r = self.request.as_ref()?;
        (!self.locked && now >= r.due).then_some(r.trigger)
    }

    fn complete(&mut self, outcome: Outcome, now: Instant) -> bool {
        let Some(request) = &mut self.request else {
            return false;
        };
        if outcome == Outcome::Waiting && request.trigger != Trigger::Manual {
            if request.retries < 12 {
                request.retries += 1;
                request.due = now + RETRY;
                return true;
            }
            // Windows can start login apps behind the lock screen. Keep the
            // original login trigger even if no unlock notification arrives.
            if request.trigger == Trigger::Login {
                request.due = now + Duration::from_secs(5);
                return true;
            }
        }
        if request.trigger != Trigger::Manual && outcome == Outcome::Opened {
            self.handled = true;
        }
        self.request = None;
        false
    }
}

struct ButtonLaunch {
    target: AppTarget,
    started: Instant,
    task: Option<thread::JoinHandle<Result<Outcome, String>>>,
}

#[derive(Default)]
pub(super) struct Couch {
    buttons: Vec<ButtonLaunch>,
    visible: bool,
    connected: bool,
    scan: Option<thread::JoinHandle<Result<wake::Status, String>>>,
    launch: Option<thread::JoinHandle<Result<Outcome, String>>>,
    schedule: Schedule,
}

impl Couch {
    pub(super) fn new(login: bool) -> Self {
        let mut state = Self::default();
        if login {
            state.schedule.request = Some(Request::new(Trigger::Login, Instant::now()));
        }
        state
    }

    pub(super) fn session(&mut self, event: SessionEvent) {
        self.schedule.session(event, Instant::now());
    }

    fn refresh_app(w: &App) {
        match couch::selected() {
            Ok(choice) => {
                w.set_couch_app(
                    choice
                        .as_ref()
                        .map(couch::Choice::label)
                        .unwrap_or_default()
                        .into(),
                );
                w.set_couch_return(choice.is_some_and(|c| !c.sign_in_only));
            }
            Err(error) => {
                w.set_couch_app("Saved app".into());
                w.set_couch_error(error.into());
            }
        }
    }

    fn scan(&mut self, w: &App, enable: bool) {
        if self.scan.is_some() {
            return;
        }
        let owner = dialog::owner_hwnd();
        w.set_can_wake(false);
        w.set_wake_status(
            if enable {
                "Confirm the Windows prompt to enable wake."
            } else {
                "Checking connected controllers…"
            }
            .into(),
        );
        match thread::Builder::new()
            .name("padrelay-wake".into())
            .spawn(move || {
                if enable {
                    wake::enable_from_ui(owner)?;
                }
                wake::check()
            }) {
            Ok(task) => {
                self.scan = Some(task);
                w.set_wake_busy(true);
            }
            Err(error) => {
                w.set_wake_status(format!("Couldn’t check wake settings. {error}").into())
            }
        }
    }

    pub(super) fn command(&mut self, w: &App, cmd: &str, shell: &mut Shell) {
        match cmd {
            "wake-check" => self.scan(w, false),
            "wake-enable" if w.get_can_wake() => self.scan(w, true),
            _ if self.launch.is_none() && w.get_can_startup() => {
                w.set_done(Default::default());
                w.set_couch_error("".into());
                self.schedule.request = None;
                if let Err(error) = self.configure(w, cmd, shell) {
                    w.set_couch_error(error.into());
                }
                Self::refresh_app(w);
            }
            _ => (),
        }
    }

    fn configure(&mut self, w: &App, cmd: &str, shell: &mut Shell) -> Result<(), String> {
        match cmd {
            "couch-off" => couch::set(None)?,
            "couch-open" => {
                self.schedule.request = Some(Request::new(Trigger::Manual, Instant::now()));
            }
            "couch-return" => {
                let mut choice = couch::selected()?.ok_or("Choose an app first.")?;
                choice.sign_in_only = !choice.sign_in_only;
                couch::set(Some(&choice))?;
            }
            "couch-choose" => {
                let Some((mut choice, detail)) = couch::pick(dialog::owner_hwnd())? else {
                    return Ok(());
                };
                let old = couch::selected().ok().flatten();
                choice.sign_in_only = old.as_ref().is_some_and(|c| c.sign_in_only);
                let start = if w.get_startup() {
                    "Open"
                } else {
                    "Start PadRelay with this PC and open"
                };
                let when = if choice.sign_in_only {
                    "when you sign in to Windows"
                } else {
                    "after sign-in, unlock or waking without a lock screen, including keyboard use"
                };
                if !dialog::confirm(
                    "Confirm startup app",
                    &format!(
                        "{start} {} {when}?\n\n{detail}\n\nOnly approve an app and launch options you trust.",
                        choice.label()
                    ),
                ) {
                    return Ok(());
                }
                couch::set(Some(&choice))?;
                if !w.get_startup()
                    && let Err(error) = shell.toggle_startup(w)
                {
                    couch::set(old.as_ref()).map_err(|_| {
                        format!("{error} Check the saved app before enabling startup.")
                    })?;
                    return Err(error);
                }
            }
            _ => (),
        }
        Ok(())
    }

    pub(super) fn press(&mut self, target: &AppTarget) -> Result<(), String> {
        if self.buttons.iter().any(|b| b.target == *target) {
            return Ok(());
        }
        let app = target.clone();
        let task = thread::Builder::new()
            .name("padrelay-button".into())
            .spawn(move || couch::open_target(&app))
            .map_err(|e| e.to_string())?;
        self.buttons.push(ButtonLaunch {
            target: target.clone(),
            started: Instant::now(),
            task: Some(task),
        });
        Ok(())
    }

    pub(super) fn tick(&mut self, w: &App, mut tray: Option<&mut Tray>) {
        self.buttons.retain_mut(|button| {
            if button
                .task
                .as_ref()
                .is_some_and(thread::JoinHandle::is_finished)
            {
                let result = button
                    .task
                    .take()
                    .unwrap()
                    .join()
                    .unwrap_or_else(|_| Err("Couldn’t start the app.".into()));
                if let Err(error) = result {
                    if let Some(tray) = tray.as_deref_mut() {
                        tray.notify("App button", &error);
                    }
                    w.set_hint(error.into());
                }
            }
            button.task.is_some() || button.started.elapsed() < Duration::from_millis(1200)
        });
        let visible = w.get_section() == 3 && w.get_page() == "settings";
        if visible {
            let watching = tray.as_deref().is_some_and(Tray::watching_unlock);
            if watching != w.get_couch_watching() {
                w.set_couch_watching(watching);
            }
            if !self.visible {
                Self::refresh_app(w);
            }
            if !self.visible || self.connected != w.get_has_pad() && self.scan.is_none() {
                self.connected = w.get_has_pad();
                self.scan(w, false);
            }
        }
        self.visible = visible;
        if self
            .scan
            .as_ref()
            .is_some_and(thread::JoinHandle::is_finished)
        {
            w.set_wake_busy(false);
            match self
                .scan
                .take()
                .unwrap()
                .join()
                .unwrap_or_else(|_| Err("Check wake settings again.".into()))
            {
                Ok(status) => {
                    w.set_can_wake(status.can_enable);
                    w.set_wake_status(status.detail.into());
                }
                Err(error) => w.set_wake_status(error.into()),
            }
        }
        if let Some(job) = &self.launch {
            if !job.is_finished() {
                return;
            }
            let result = self
                .launch
                .take()
                .unwrap()
                .join()
                .unwrap_or_else(|_| Err("Couldn’t start your app.".into()));
            let manual = self
                .schedule
                .request
                .as_ref()
                .is_some_and(|r| r.trigger == Trigger::Manual);
            w.set_couch_busy(false);
            if self.schedule.complete(
                result.as_ref().copied().unwrap_or(Outcome::Skipped),
                Instant::now(),
            ) {
                return;
            }
            let error = match result {
                Err(error) => Some(error),
                Ok(Outcome::Waiting) if manual => {
                    Some("Unlock this PC locally before opening the app.".into())
                }
                Ok(Outcome::Skipped) if manual => Some("Choose your app again.".into()),
                Ok(Outcome::Opened) => {
                    w.set_couch_error("".into());
                    if manual {
                        w.set_done("Opened your app".into());
                    }
                    None
                }
                _ => None,
            };
            if let Some(error) = error {
                if !manual && let Some(tray) = tray {
                    tray.notify("Couldn’t open your app", &error);
                }
                w.set_couch_error(error.into());
            }
        }
        if !w.get_can_startup() {
            return;
        }
        let Some(trigger) = self.schedule.ready(Instant::now()) else {
            return;
        };
        if trigger != Trigger::Manual && !w.get_startup() {
            self.schedule.request = None;
            w.set_couch_busy(false);
            return;
        }
        match thread::Builder::new()
            .name("padrelay-couch".into())
            .spawn(move || couch::open(trigger))
        {
            Ok(job) => {
                self.launch = Some(job);
                w.set_couch_busy(true);
            }
            Err(error) => {
                self.schedule.request = None;
                w.set_couch_busy(false);
                w.set_couch_error(format!("Couldn’t start your app. {error}").into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resume_and_slow_pin_entry_open_once_per_cycle() {
        use SessionEvent::*;
        let t = Instant::now();
        let mut s = Schedule::default();
        s.session(Suspend, t);
        s.session(Resume, t);
        assert!(s.request.as_ref().unwrap().due > t);
        s.session(Locked, t);
        assert!(s.ready(t + SETTLE).is_none());
        s.session(Unlocked, t + Duration::from_secs(20));
        assert!(s.complete(Outcome::Waiting, t));
        assert_eq!(s.request.as_ref().unwrap().due, t + RETRY);
        assert!(!s.complete(Outcome::Opened, t + RETRY));
        s.session(Unlocked, t + Duration::from_secs(30));
        assert!(s.request.is_none());
        s.session(Locked, t + Duration::from_secs(31));
        s.session(Unlocked, t + Duration::from_secs(33));
        assert!(s.request.is_some());
    }

    #[test]
    fn a_late_lock_after_interactive_resume_does_not_launch_twice() {
        use SessionEvent::*;
        let t = Instant::now();
        let mut s = Schedule::default();
        s.session(Suspend, t);
        s.session(Resume, t);
        s.complete(Outcome::Opened, t + SETTLE);
        s.session(Locked, t + Duration::from_secs(2));
        s.session(Unlocked, t + Duration::from_secs(22));
        assert!(s.request.is_none());
    }

    #[test]
    fn lock_between_spawn_and_join_remembers_a_successful_resume() {
        use SessionEvent::*;
        let t = Instant::now();
        let mut s = Schedule::default();
        s.session(Suspend, t);
        s.session(Resume, t);
        assert_eq!(s.ready(t + SETTLE), Some(Trigger::Return));
        s.session(Locked, t + SETTLE);
        s.complete(Outcome::Opened, t + SETTLE);
        s.session(Unlocked, t + Duration::from_secs(20));
        assert!(s.request.is_none());
    }

    #[test]
    fn login_survives_slow_startup_and_a_locked_desktop() {
        use SessionEvent::*;
        let t = Instant::now();
        let mut s = Couch::new(true).schedule;
        for i in 0..13 {
            assert!(s.complete(Outcome::Waiting, t + RETRY * i));
        }
        assert!(s.ready(t + Duration::from_secs(4)).is_none());
        assert_eq!(s.ready(t + Duration::from_secs(9)), Some(Trigger::Login));
        s.session(Locked, t + Duration::from_secs(9));
        s.session(Unlocked, t + Duration::from_secs(30));
        assert_eq!(s.ready(t + Duration::from_secs(30)), Some(Trigger::Login));
    }

    #[test]
    fn return_waits_are_bounded_and_manual_opens_never_retry() {
        let t = Instant::now();
        let mut s = Schedule::default();
        s.session(SessionEvent::Unlocked, t);
        for _ in 0..12 {
            assert!(s.complete(Outcome::Waiting, t));
        }
        assert!(!s.complete(Outcome::Waiting, t));
        assert!(s.request.is_none());
        s.request = Some(Request::new(Trigger::Manual, t));
        assert!(!s.complete(Outcome::Waiting, t));
        assert!(s.request.is_none());
    }
}
