//! One short-lived, output-only job per playing controller. A slow storage
//! device, codec or HID write must never hold up the other players' input.
//! Workers have no API for changing a device's settings, identity or firmware.
use super::{
    Buffer, Input,
    chimes::{Port, Target},
};
use crate::{
    locator::audio::{Clip, PACKET},
    profiles,
    sounds::Selection,
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const RUN: u8 = 0;
const STOP: u8 = 1;
const DETACHED: u8 = 2;

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub(crate) enum Outcome {
    Finished,
    InvalidClip,
    NoAudio,
    Stopped,
    Disconnected,
}

pub(super) struct Job {
    cancel: Arc<AtomicU8>,
    thread: Option<JoinHandle<Outcome>>,
}

impl Job {
    fn signal(&self, disconnected: bool) {
        // Never downgrade a slot loss to a regular stop. The replacement
        // controller must not receive the old controller's stop packet.
        self.cancel.fetch_max(
            if disconnected { DETACHED } else { STOP },
            Ordering::Release,
        );
    }

    fn finish(&mut self) -> Outcome {
        self.thread
            .take()
            .and_then(|t| t.join().ok())
            .unwrap_or(Outcome::NoAudio)
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        if self.thread.is_some() {
            self.signal(false);
            self.finish();
        }
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        // Signal every player before joining any one worker. The job fields
        // are dropped and joined before SDL_Quit, even on error exits.
        for job in self.jobs.iter().flatten() {
            job.signal(false);
        }
    }
}

impl Input {
    pub(crate) fn play_sound(&mut self, slot: usize, id: u32, source: Selection) -> bool {
        if slot >= self.jobs.len() || self.jobs[slot].is_some() || !source.valid() {
            return false;
        }
        let Some(target) = Target::capture(self, slot, id) else {
            return false;
        };
        let product = self.info(slot).product;
        let cancel = Arc::new(AtomicU8::new(RUN));
        let flag = cancel.clone();
        let requested = Instant::now();
        let Ok(thread) = thread::Builder::new()
            .name("padrelay-chime".into())
            .spawn(move || {
                if let Some(outcome) = cancelled(&flag) {
                    return outcome;
                }
                let Some(wav) = profiles::root()
                    .ok()
                    .and_then(|dir| source.audio(&dir).ok())
                else {
                    return Outcome::InvalidClip;
                };
                if let Some(outcome) = cancelled(&flag) {
                    return outcome;
                }
                let Some(clip) = Clip::encode(&wav, product, source.level) else {
                    return Outcome::InvalidClip;
                };
                // Only the small filtered, gain-limited sample stream is needed.
                drop(wav);
                if let Some(outcome) = cancelled(&flag) {
                    return outcome;
                }
                let Some(mut port) = target.connect() else {
                    return Outcome::NoAudio;
                };
                if let Some(outcome) = cancelled(&flag) {
                    return outcome;
                }
                if source.goodbye && requested.elapsed() > Duration::from_millis(350) {
                    return Outcome::Stopped;
                }
                let result = stream(&mut port, &clip, &flag);
                if flag.load(Ordering::Acquire) == DETACHED {
                    port.detach();
                    return Outcome::Disconnected;
                }
                result
            })
        else {
            return false;
        };
        self.jobs[slot] = Some(Job {
            cancel,
            thread: Some(thread),
        });
        true
    }

    pub(crate) fn stop_sound(&self, slot: usize, disconnected: bool) {
        if let Some(job) = self.jobs.get(slot).and_then(Option::as_ref) {
            job.signal(disconnected);
        }
    }

    pub(crate) fn sound_result(&mut self, slot: usize) -> Option<Outcome> {
        let job = self.jobs.get_mut(slot)?;
        if !job.as_ref()?.thread.as_ref()?.is_finished() {
            return None;
        }
        Some(job.take()?.finish())
    }
}

fn cancelled(flag: &AtomicU8) -> Option<Outcome> {
    match flag.load(Ordering::Acquire) {
        RUN => None,
        DETACHED => Some(Outcome::Disconnected),
        _ => Some(Outcome::Stopped),
    }
}

fn stream(port: &mut Port, clip: &Clip, flag: &AtomicU8) -> Outcome {
    if !port.start(clip.format()) {
        return Outcome::NoAudio;
    }
    let clock = Instant::now();
    let mut anchor = 12_000;
    let mut offset = 0;
    let deadline = clip.elapsed_us(clip.len()) + 300_000;
    loop {
        if let Some(outcome) = cancelled(flag) {
            return outcome;
        }
        let now = clock.elapsed().as_micros() as u64;
        let done = offset == clip.len();
        let due = anchor + clip.elapsed_us(offset) + if done { 25_000 } else { 0 };
        if now > deadline {
            return Outcome::NoAudio;
        }
        if now < due {
            // Bound cancellation latency without busy waiting or polling at
            // the game's report rate. Never send ahead of the sample clock.
            thread::sleep(Duration::from_micros((due - now).min(8_000)));
            continue;
        }
        if done {
            return Outcome::Finished;
        }
        match port.feedback() {
            Buffer::Ready => {}
            Buffer::Full if now - due < 100_000 => {
                thread::sleep(Duration::from_millis(1));
                continue;
            }
            _ => return Outcome::NoAudio,
        }
        if let Some(outcome) = cancelled(flag) {
            return outcome;
        }
        if !port.packet(&clip.packet(offset)) {
            return Outcome::NoAudio;
        }
        anchor += (now - due).saturating_sub(clip.elapsed_us(PACKET));
        offset = (offset + PACKET).min(clip.len());
    }
}
