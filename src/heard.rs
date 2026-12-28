//! The visualizer's bars of what a Cast speaker plays, for a program on this computer that
//! draws them (see `remote`): nothing is heard here then, for it to measure on its own.
//! They're measured as the audio goes out, seconds before it's heard, and kept until then.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::audio::spectrum::{BARS, Bars, Spectrum};

/// The bars, low to high, then how loud it is, 0..1 as 0..255 each.
pub type Frame = [u8; BARS + 1];

/// Frames of audio per measurement, as `Spectrum` has them.
const WINDOW: u32 = 1024;
/// How far a client may shift them, to match its speaker by ear.
pub const MOST_SHIFT: Duration = Duration::from_secs(2);
/// They're of no use this long after they were due.
const STALE: Duration = Duration::from_millis(250);

/// How many ask for them. With none, nothing is measured.
static ASKED: AtomicUsize = AtomicUsize::new(0);
/// What's been measured, and when each is heard.
static AHEAD: Mutex<VecDeque<(Instant, Frame)>> = Mutex::new(VecDeque::new());

fn ahead() -> MutexGuard<'static, VecDeque<(Instant, Frame)>> {
    AHEAD.lock().unwrap_or_else(|e| e.into_inner())
}

/// Asks for the bars for as long as it's held.
pub struct Listener {
    /// They come this much later than they're thought to be heard, or sooner (negative), in ms.
    shift: i64,
    last: Option<Instant>,
}

impl Listener {
    pub fn new(shift_ms: i64) -> Self {
        let most = MOST_SHIFT.as_millis() as i64;
        ASKED.fetch_add(1, Ordering::Relaxed);
        Self { shift: shift_ms.clamp(-most, most), last: None }
    }

    /// The bars heard by `now`, if there are new ones.
    pub fn next(&mut self, now: Instant) -> Option<Frame> {
        let by = Duration::from_millis(self.shift.unsigned_abs());
        let now = if self.shift < 0 { now + by } else { now.checked_sub(by)? };
        let ahead = ahead();
        let (at, frame) = ahead.iter().rev().find(|(at, _)| *at <= now)?;
        if self.last == Some(*at) || now - *at > STALE {
            return None;
        }
        self.last = Some(*at);
        Some(*frame)
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        ASKED.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Measures the stereo audio going out to a speaker, at `rate`.
pub struct Tap {
    rate: u32,
    spectrum: Option<Spectrum>,
    bars: Bars,
    power: f32,
    frames: u32,
    level: f32,
}

impl Tap {
    pub fn new(rate: u32) -> Self {
        Self { rate, spectrum: None, bars: std::array::from_fn(|_| AtomicU32::new(0)), power: 0.0, frames: 0, level: 0.0 }
    }

    /// The speaker drops what it was sent: none of that is heard any more.
    pub fn restart(&mut self) {
        *self = Self::new(self.rate);
        ahead().clear();
    }

    /// One frame of 16-bit stereo, heard at `at`.
    pub fn push(&mut self, frame: [u8; 4], at: impl FnOnce() -> Instant) {
        if ASKED.load(Ordering::Relaxed) == 0 {
            if self.spectrum.is_some() {
                self.restart();
            }
            return;
        }
        let spectrum = self.spectrum.get_or_insert_with(|| Spectrum::new(self.rate, 2));
        for side in [[frame[0], frame[1]], [frame[2], frame[3]]] {
            let s = f32::from(i16::from_le_bytes(side)) / f32::from(i16::MAX);
            spectrum.push(s, &self.bars);
            self.power += s * s;
        }
        self.frames += 1;
        if self.frames < WINDOW {
            return;
        }
        let rms = (self.power / (WINDOW * 2) as f32).sqrt();
        // As the level meter has it (see `audio::Meter`).
        self.level += (rms - self.level) * if rms > self.level { 0.6 } else { 0.08 };
        (self.power, self.frames) = (0.0, 0);
        let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        let measured = std::array::from_fn(|i| byte(self.bars.get(i).map_or(self.level, |b| f32::from_bits(b.load(Ordering::Relaxed)))));
        let mut ahead = ahead();
        let now = Instant::now();
        while ahead.front().is_some_and(|(at, _)| now.saturating_duration_since(*at) > MOST_SHIFT + STALE) {
            ahead.pop_front();
        }
        ahead.push_back((at(), measured));
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        ahead().clear();
    }
}

/// Only one test at a time may measure: there's one speaker.
#[cfg(test)]
pub static TESTING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[cfg(test)]
mod tests {
    use super::*;

    /// A second of a 1 kHz tone, from `from` on.
    pub fn tone(tap: &mut Tap, from: Instant) {
        for n in 0..44_100u32 {
            let t = n as f32 / 44_100.0;
            let [a, b] = (((std::f32::consts::TAU * 1000.0 * t).sin() * 16_000.0) as i16).to_le_bytes();
            tap.push([a, b, a, b], || from + Duration::from_secs_f32(t));
        }
    }

    #[test]
    fn bars_come_when_theyre_heard_and_go_with_a_restart() {
        let _one = TESTING.blocking_lock();
        let start = Instant::now() + Duration::from_secs(8);
        let mut tap = Tap::new(44_100);
        // Nobody asked: nothing is measured.
        tone(&mut tap, start);
        assert!(ahead().is_empty());
        let (mut heard, mut later, mut sooner) = (Listener::new(0), Listener::new(300), Listener::new(-300));
        tone(&mut tap, start);
        assert_eq!(heard.next(start - Duration::from_millis(10)), None);
        assert!(sooner.next(start - Duration::from_millis(200)).is_some());
        let half = start + Duration::from_millis(500);
        let frame = heard.next(half).unwrap();
        assert_eq!(heard.next(half), None, "the same ones only once");
        assert!(later.next(start + Duration::from_millis(200)).is_none() && later.next(half).is_some());
        let top = (0..BARS).max_by_key(|&i| frame[i]).unwrap();
        // 1 kHz of 40 Hz to 16 kHz in 24 steps.
        assert!((11..=13).contains(&top), "{frame:?}");
        assert!((70..=100).contains(&frame[BARS]), "{frame:?}");
        // Long over.
        assert_eq!(heard.next(start + Duration::from_secs(3)), None);
        tap.restart();
        assert_eq!(heard.next(start + Duration::from_millis(700)), None);
    }
}
