//! Beats, for Automix: how fast a song keeps time and where its beats fall, worked out from
//! a stretch of its audio, and how to bring one song in under another on the beat.
//!
//! The audio becomes an onset envelope (how much each short slice of it has more sound,
//! band by band, than the one before), whose rhythm shows in its autocorrelation: the lag
//! at which it best repeats is the beat. That is then refined by laying a comb of beats
//! over the envelope at nearby tempos and phases and keeping the one that lands on the most
//! onsets. How much better that comb does than the average phase says how clearly the song
//! keeps time (`Grid::strength`): music without a pulse, or with a pulse too weak to hear
//! through everything else, is left alone.

use std::f64::consts::TAU;

use realfft::RealFftPlanner;

/// The slowest and fastest tempos looked for, in beats a minute. A song at half or double
/// one of them is found at the other.
const MIN_BPM: f64 = 70.0;
const MAX_BPM: f64 = 180.0;
/// The analysis frame, and how far apart its frames start (so about 86 a second at 44.1 kHz).
const FRAME: usize = 1024;
const HOP: usize = 512;
/// The bands (Hz) the onsets are found in, and what each counts for. Summed bin by bin, the
/// hundred-odd bins of voice, hi-hats and guitar would outvote the three or so of the kick
/// drum that keeps the beat; as bands, each has a say, the kick's twice. Above 6 kHz, cymbals
/// and hiss say little more. (Bin 0, the DC, is left out.)
const BANDS: [(f64, f64, f32); 4] = [(40.0, 130.0, 2.0), (130.0, 350.0, 1.0), (350.0, 1200.0, 1.0), (1200.0, 6000.0, 1.0)];
/// How long the envelope's running average is, in seconds: what rises above it is an onset.
const TREND_SECS: f64 = 0.4;
/// An onset shows up in the envelope a little after it happens: its frame is centered
/// later, and the log-compressed flux peaks once the sound fills the window. In seconds.
const ONSET_LAG: f64 = 0.010;
/// The least stretch of a song worth looking at, in seconds: a dozen beats or so.
pub const MIN_SECS: f64 = 6.0;
/// How alike music must be to itself a beat, two, four and eight later (`ROUNDS`) for the song
/// to count as keeping time, as `FULL_STRENGTH` has it. On 57 real songs (rap, phonk, dance and
/// pop, cut into stretches of 20 s) nearly every tempo above this was right.
pub const MIN_STRENGTH: f32 = 4.0;
/// A beat this strong is trusted too, if it agrees with the other song's clear one (its
/// tempo within `MAX_NUDGE` of it, or half or twice that).
pub const AGREEING_STRENGTH: f32 = 2.8;
/// The strength of music that's the same over and over. Steady noise gets to about 1.5.
const FULL_STRENGTH: f64 = 25.0;
/// After how many beats music is compared with itself, and what each counts for.
const ROUNDS: [(f64, f64); 4] = [(1.0, 0.5), (2.0, 0.7), (4.0, 1.0), (8.0, 1.0)];
/// It's compared with itself this much of its length later at most: less than that much of it
/// overlapping says little.
const LONGEST_LAG: f64 = 0.62;
/// How far apart the tempos tried are, as a ratio.
const TEMPO_STEP: f64 = 0.0015;
/// How many of the best tempos are looked at closer, and how far apart they are at least.
const TEMPOS_KEPT: usize = 8;
const TEMPOS_APART: f64 = 0.015;
/// How far from one song's tempo the other's can be brought, as a ratio: further than this
/// the stretch is heard.
pub const MAX_NUDGE: f64 = 0.08;
/// The incoming song's first samples take this long to be heard, in seconds: the beat it
/// lands on is no sooner than that.
const MIN_LEAD: f64 = 0.02;
/// The next song is held back at least this long (seconds): the time from working the plan
/// out to its first sample being asked for (the decoder set up, the device's buffer) must
/// not eat into it, or its beats would all come that much late.
const MARGIN: f64 = 0.08;
/// How clearly the chords must change on one beat of the bar rather than the others for it
/// to count as the bar's first: how many standard errors above the rest of them, and above
/// the runner-up alone.
const DOWN_OVER_REST: f64 = 3.0;
const DOWN_OVER_NEXT: f64 = 2.0;

/// Where a song's beats fall: one at `anchor + k × period` for every whole `k`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    /// Seconds into the song.
    pub anchor: f64,
    /// Seconds from one beat to the next, in the song's own time.
    pub period: f64,
    /// How clearly the song keeps time: 1 is as much as noise, music with a pulse is well past 2.
    pub strength: f32,
    /// Where a bar's first beat falls (seconds into the song, then every four beats), where
    /// the chords tell: see `downbeat`.
    pub down: Option<f64>,
}

/// The first of the times `anchor + k × every` at or after `t`.
fn next_on(anchor: f64, every: f64, t: f64) -> f64 {
    anchor + ((t - anchor) / every).ceil() * every
}

impl Grid {
    /// The same beats, counted from `secs` earlier in the song.
    pub fn moved(self, secs: f64) -> Self {
        Self { anchor: self.anchor + secs, down: self.down.map(|d| d + secs), ..self }
    }

    /// With a bar taken to start where its music does (`secs`), if that's on a beat and nothing
    /// better is known: most songs open on a bar's first beat.
    pub fn opening_at(self, secs: f64) -> Self {
        let first = self.next_beat(secs - self.period * 0.15);
        Self { down: self.down.or((first - secs <= self.period * 0.15).then_some(first)), ..self }
    }

    pub fn bpm(&self) -> f64 {
        60.0 / self.period
    }

    /// The first beat at or after `t` (seconds into the song).
    pub fn next_beat(&self, t: f64) -> f64 {
        next_on(self.anchor, self.period, t)
    }

    /// The song keeps time clearly enough to line up with, or fairly clearly and in step
    /// with `other`, which keeps time clearly: two songs agreeing is evidence a weak beat
    /// is the real one.
    pub fn trusted(&self, other: &Grid) -> bool {
        self.clear() || (self.strength >= AGREEING_STRENGTH && other.clear() && (fold(self.period / other.period) - 1.0).abs() <= MAX_NUDGE)
    }

    /// The song keeps time clearly enough to line up with.
    pub fn clear(&self) -> bool {
        self.strength >= MIN_STRENGTH
    }
}

/// Finds the beats in `mono`, a song's samples from some point on (`rate` Hz), with the
/// grid's anchor counted from that point. None where there's too little of it, or no beat
/// stands out.
#[cfg(test)]
fn analyze(mono: &[f32], rate: u32) -> Option<Grid> {
    measure(mono, rate).filter(Grid::clear)
}

/// The best fit for beats in `mono`, however weak: `Grid::clear` says whether to trust it.
/// None where there's too little of it to say anything.
pub fn measure(mono: &[f32], rate: u32) -> Option<Grid> {
    let mut grid = grid_of(soften(&onset_envelope(mono, rate)?), rate)?;
    grid.down = downbeat(mono, rate, &grid);
    Some(grid)
}

/// Where a bar starts: chords and bass notes mostly change on its first beat, so of the four
/// beats it could be, the one whose notes differ most from the beat before's. None unless it
/// stands out clearly (the same chord throughout, or changes every other beat).
fn downbeat(mono: &[f32], rate: u32, grid: &Grid) -> Option<f64> {
    const SIZE: usize = 8192;
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(SIZE);
    let (mut input, mut spectrum) = (fft.make_input_vec(), fft.make_output_vec());
    let window: Vec<f32> = (0..SIZE).map(|i| (0.5 - 0.5 * (TAU * i as f64 / SIZE as f64).cos()) as f32).collect();
    // Which of the twelve notes each bin is, from the bass up to the middle of the voice.
    let hz = |bin: usize| bin as f64 * rate as f64 / SIZE as f64;
    let notes: Vec<(usize, usize)> =
        (1..SIZE / 2).filter(|&b| (60.0..2000.0).contains(&hz(b))).map(|b| (b, ((12.0 * (hz(b) / 440.0).log2()).round() as i64).rem_euclid(12) as usize)).collect();
    let mut chords: Vec<[f64; 12]> = Vec::new();
    // Each beat's notes, a little after it: past the drum hit on it.
    for k in 0.. {
        let start = ((grid.anchor + (k as f64 + 0.15) * grid.period) * rate as f64) as usize;
        let Some(frame) = mono.get(start..start + SIZE) else { break };
        for ((x, w), s) in input.iter_mut().zip(&window).zip(frame) {
            *x = s * w;
        }
        fft.process(&mut input, &mut spectrum).ok()?;
        let mut chord = [0.0f64; 12];
        for &(bin, note) in &notes {
            chord[note] += spectrum[bin].norm() as f64;
        }
        // What every note has (drums, hiss) says nothing.
        let floor = chord.iter().copied().fold(f64::MAX, f64::min);
        chord.iter_mut().for_each(|c| *c -= floor);
        let size = chord.iter().map(|c| c * c).sum::<f64>().sqrt();
        if size > 1e-9 {
            chord.iter_mut().for_each(|c| *c /= size);
        }
        chords.push(chord);
    }
    // How far each beat's notes are from the last one's, by where in a bar it could be.
    let mut changes: [Vec<f64>; 4] = Default::default();
    for (k, pair) in chords.windows(2).enumerate() {
        changes[(k + 1) % 4].push(1.0 - pair[0].iter().zip(&pair[1]).map(|(a, b)| a * b).sum::<f64>());
    }
    if changes.iter().any(|c| c.len() < 4) {
        return None;
    }
    let mean = |c: &[f64]| c.iter().sum::<f64>() / c.len() as f64;
    let spread = |c: &[f64]| c.iter().map(|x| (x - mean(c)).powi(2)).sum::<f64>() / (c.len() - 1) as f64 / c.len() as f64;
    let mut order = [0, 1, 2, 3];
    order.sort_by(|&a, &b| mean(&changes[b]).total_cmp(&mean(&changes[a])));
    let best = &changes[order[0]];
    let over = |others: &[f64]| (mean(best) - mean(others)) / (spread(best) + spread(others)).sqrt().max(1e-6);
    let rest: Vec<f64> = order[1..].iter().flat_map(|&p| changes[p].iter().copied()).collect();
    let clear = mean(best) > 0.02 && over(&rest) >= DOWN_OVER_REST && over(&changes[order[1]]) >= DOWN_OVER_NEXT;
    clear.then(|| grid.anchor + order[0] as f64 * grid.period)
}

/// The best fit for beats in an onset envelope (frames `HOP` apart at `rate`).
fn grid_of(env: Vec<f32>, rate: u32) -> Option<Grid> {
    let fps = rate as f64 / HOP as f64;
    let slowest = fps * 60.0 / MIN_BPM;
    if (env.len() as f64) < slowest * 3.0 {
        return None;
    }
    // The tempo is the one at which the music comes round: beat for beat, and also every two,
    // four and eight of them. Rap's kick falls beside the beat as often as on it, and three
    // sixteenths apart as often as four, so going by single beats it's weak, or found at two
    // thirds or three quarters of its tempo. Its bars come round all the same.
    let longest = (env.len() as f64 * LONGEST_LAG).min(slowest * 8.0 + 2.0);
    let repeats = repeats(&env, longest as usize + 2)?;
    let at = |lag: f64| repeats[lag as usize] * (1.0 - lag.fract()) + repeats[lag as usize + 1] * lag.fract();
    let round = |period: f64| {
        let (sum, weights) = ROUNDS.iter().filter(|(beats, _)| beats * period < longest).fold((0.0, 0.0), |(s, w), (beats, weight)| (s + weight * at(beats * period), w + weight));
        sum / weights
    };
    // Between two tempos that come round about as well (a beat and its double), the usual one.
    let prior = |period: f64| (-0.5 * (60.0 * fps / period / 120.0).log2().powi(2)).exp();
    let steps = ((MAX_BPM / MIN_BPM).ln() / TEMPO_STEP) as i32;
    let mut tempos: Vec<(f64, f64)> = (0..=steps).map(|i| slowest * (-TEMPO_STEP * f64::from(i)).exp()).map(|p| (p, round(p) * prior(p))).collect();
    tempos.sort_by(|a, b| b.1.total_cmp(&a.1));
    // Where every sixteenth sounds, five of them come round about as well as four: of the best
    // few, the one with the most of the sound on its beats.
    let mut few: Vec<(f64, f64)> = Vec::new();
    for t in tempos {
        if few.len() < TEMPOS_KEPT && few.iter().all(|f| (f.0 / t.0 - 1.0).abs() > TEMPOS_APART) {
            few.push(t);
        }
    }
    let on_beat = |t: &(f64, f64)| {
        let (score, _, usual) = (-4..=4).map(|i| comb(&env, t.0 * (1.0 + f64::from(i) * 0.0005))).max_by(|a, b| a.0.total_cmp(&b.0)).unwrap_or_default();
        t.1.max(1e-6) * f64::from(score / usual.max(1e-9))
    };
    let rough = few.iter().map(|t| (t.0, on_beat(t))).max_by(|a, b| a.1.total_cmp(&b.1))?.0;

    // Where its beats fall, and then finer: a tempo a thousandth off is 12 ms out at either end
    // of 24 s, and two drums that far apart are heard as two.
    let mut best: Option<(f32, f64, f64)> = None;
    for (count, step) in [(3, 0.001), (10, 0.0002)] {
        let from = best.map_or(rough, |b| b.1);
        for i in -count..=count {
            let period = from * (1.0 + f64::from(i) * step);
            let (score, phase, _) = comb(&env, period);
            if best.is_none_or(|b| score > b.0) {
                best = Some((score, period, phase));
            }
        }
    }
    let (_, period, phase) = best?;
    let centered = (phase * HOP as f64 + FRAME as f64 / 2.0) / rate as f64;
    let strength = (round(period) * FULL_STRENGTH).max(0.0) as f32;
    let period = period * HOP as f64 / rate as f64;
    Some(Grid { anchor: (centered - ONSET_LAG).rem_euclid(period), period, strength, down: None })
}

/// How alike `env` is to itself every so many frames later, up to `longest`: 1 is the same
/// over again, 0 no more than by chance. None where nothing stands out of it.
fn repeats(env: &[f32], longest: usize) -> Option<Vec<f64>> {
    let n = env.len();
    let mean = env.iter().map(|&e| f64::from(e)).sum::<f64>() / n as f64;
    // By way of the spectrum: lag by lag, long lags of a whole song take too long. As much
    // silence after it as the longest lag, so its end isn't compared with its start.
    let size = (n + longest + 1).next_power_of_two();
    let mut planner = RealFftPlanner::<f64>::new();
    let (forward, back) = (planner.plan_fft_forward(size), planner.plan_fft_inverse(size));
    let mut wave = forward.make_input_vec();
    wave.iter_mut().zip(env).for_each(|(w, &e)| *w = f64::from(e) - mean);
    let mut spectrum = forward.make_output_vec();
    forward.process(&mut wave, &mut spectrum).ok()?;
    spectrum.iter_mut().for_each(|c| *c = (c.norm_sqr()).into());
    back.process(&mut spectrum, &mut wave).ok()?;
    let energy = wave[0];
    if energy <= 1e-9 * size as f64 {
        return None;
    }
    // Per pair of frames it was taken over: a longer lag has fewer.
    Some((0..=longest.min(n - 1)).map(|lag| wave[lag] / energy * n as f64 / (n - lag) as f64).collect())
}

/// How much each frame of `mono` has more sound than the one before (half-wave rectified
/// flux of the log-compressed `BANDS`), less its running average. Frame `i` is centered
/// `i × HOP + FRAME / 2` samples in.
fn onset_envelope(mono: &[f32], rate: u32) -> Option<Vec<f32>> {
    if mono.len() < FRAME * 8 {
        return None;
    }
    let bin = |hz: f64| ((hz * FRAME as f64 / rate as f64).round() as usize).clamp(1, FRAME / 2);
    let bands: Vec<(usize, usize, f32)> = BANDS.iter().map(|&(lo, hi, weight)| (bin(lo), bin(hi).max(bin(lo) + 1), weight)).collect();
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FRAME);
    let mut input = fft.make_input_vec();
    let mut spectrum = fft.make_output_vec();
    let window: Vec<f32> = (0..FRAME).map(|i| (0.5 - 0.5 * (TAU * i as f64 / FRAME as f64).cos()) as f32).collect();
    let mut before = vec![0.0f32; bands.len()];
    let mut flux = Vec::with_capacity(mono.len() / HOP);
    for (n, start) in (0..=mono.len() - FRAME).step_by(HOP).enumerate() {
        for ((x, w), s) in input.iter_mut().zip(&window).zip(&mono[start..start + FRAME]) {
            *x = s * w;
        }
        fft.process(&mut input, &mut spectrum).ok()?;
        let mut sum = 0.0;
        for (b, &(lo, hi, weight)) in before.iter_mut().zip(&bands) {
            let mean = spectrum[lo..hi].iter().map(|c| c.norm()).sum::<f32>() / (hi - lo) as f32;
            let level = (1.0 + 1000.0 * mean / FRAME as f32).ln();
            sum += weight * (level - *b).max(0.0);
            *b = level;
        }
        // The first frame has nothing before it: all of its sound would count as an onset.
        flux.push(if n == 0 { 0.0 } else { sum });
    }
    // Less the running average (prefix sums), so only what stands out of it is left.
    let half = ((rate as f64 / HOP as f64 * TREND_SECS) as usize).max(1);
    let mut sums = vec![0.0f64];
    sums.extend(flux.iter().scan(0.0f64, |acc, &f| {
        *acc += f as f64;
        Some(*acc)
    }));
    Some(
        flux.iter()
            .enumerate()
            .map(|(i, &f)| {
                let (from, to) = (i.saturating_sub(half), (i + half + 1).min(flux.len()));
                let mean = (sums[to] - sums[from]) / (to - from) as f64;
                (f as f64 - mean).max(0.0) as f32
            })
            .collect(),
    )
}

/// `env` spread a frame either way (`[¼, ½, ¼]`): a drummer a few milliseconds early or late,
/// as in music played live, still lands under the comb's teeth. Even, so it moves no peak.
fn soften(env: &[f32]) -> Vec<f32> {
    let at = |i: usize| env[i.min(env.len() - 1)];
    (0..env.len()).map(|i| 0.25 * at(i.saturating_sub(1)) + 0.5 * env[i] + 0.25 * at(i + 1)).collect()
}

/// How well beats every `period` frames (fractional) fit `env`, at the best of the phases
/// tried: that best (the mean of the envelope under its beats), the phase in frames, and the
/// mean over every phase tried.
fn comb(env: &[f32], period: f64) -> (f32, f64, f32) {
    let at = |x: f64| {
        let (i, frac) = (x as usize, x.fract() as f32);
        env[i] * (1.0 - frac) + env.get(i + 1).copied().unwrap_or(0.0) * frac
    };
    let steps = (period * 4.0) as usize;
    let (mut best, mut best_phase, mut total) = (f32::MIN, 0.0, 0.0);
    for s in 0..steps {
        let phase = s as f64 / 4.0;
        let beats = ((env.len() as f64 - 1.0 - phase) / period).floor() as usize + 1;
        let score = (0..beats).map(|k| at(phase + k as f64 * period)).sum::<f32>() / beats as f32;
        total += score;
        if score > best {
            (best, best_phase) = (score, phase);
        }
    }
    (best, best_phase, total / steps as f32)
}

/// A ratio of two songs' beats taken half or twice where that's nearer 1: a song found at
/// double time (its hi-hats counted) or half time still lines up, beat for every other beat.
pub fn fold(ratio: f64) -> f64 {
    [0.5, 1.0, 2.0].into_iter().map(|m| ratio * m).min_by(|a, b| (a - 1.0).abs().total_cmp(&(b - 1.0).abs())).unwrap_or(ratio)
}

/// Where to leave a song: in the song's own seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Exit {
    /// The mix starts here, on a beat,
    pub start: f64,
    /// the basses trade here (`swap_at`), as a new part of the song begins if one was found,
    pub trade: f64,
    /// and the song is gone here.
    pub end: f64,
    /// A new part begins at `trade`, rather than it being only as late as it can be.
    pub part: bool,
}

/// The bands (Hz) a song's parts are told apart by: which instruments play, roughly.
const PART_BANDS: [(f64, f64); 5] = [(40.0, 130.0), (130.0, 350.0), (350.0, 1200.0), (1200.0, 4000.0), (4000.0, 10_000.0)];
/// Parts are compared over this many beats before and after the point between them.
const PART_BEATS: usize = 8;
/// How different (dB, over the bands) two parts are at least: verses and choruses of dense
/// pop are only a few apart, two bars of the same part about one.
const PART_LEAST: f64 = 3.0;

/// How loud each beat of `mono` is in each of `PART_BANDS` (dB), from `grid`'s first beat on.
fn beat_levels(mono: &[f32], rate: u32, grid: &Grid) -> Vec<[f64; 5]> {
    const SIZE: usize = 2048;
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(SIZE);
    let (mut input, mut spectrum) = (fft.make_input_vec(), fft.make_output_vec());
    let window: Vec<f32> = (0..SIZE).map(|i| (0.5 - 0.5 * (TAU * i as f64 / SIZE as f64).cos()) as f32).collect();
    let bins = PART_BANDS.map(|(lo, hi)| {
        let bin = |hz: f64| ((hz * SIZE as f64 / rate as f64).round() as usize).clamp(1, SIZE / 2);
        bin(lo)..bin(hi).max(bin(lo) + 1)
    });
    let mut levels = Vec::new();
    for k in 0.. {
        let at = |k: usize| ((grid.anchor + k as f64 * grid.period) * rate as f64) as usize;
        let Some(beat) = mono.get(at(k)..at(k + 1)) else { break };
        let (mut power, mut frames) = ([0.0f64; 5], 0);
        for frame in beat.windows(SIZE).step_by(SIZE / 2) {
            for ((x, w), s) in input.iter_mut().zip(&window).zip(frame) {
                *x = s * w;
            }
            if fft.process(&mut input, &mut spectrum).is_err() {
                return levels;
            }
            for (p, bins) in power.iter_mut().zip(&bins) {
                *p += spectrum[bins.clone()].iter().map(|c| c.norm_sqr() as f64).sum::<f64>();
            }
            frames += 1;
        }
        // Not below what's heard: silence in one band against hiss in it is no difference.
        levels.push(power.map(|p| 10.0 * (p / f64::from(frames.max(1)) / (SIZE * SIZE) as f64 / 0.1 + 1e-7).log10()));
    }
    levels
}

/// Where a DJ would leave the song that ends with `mono`: so that the next one takes over as
/// a new part begins (the last chorus over, the drums dropping out), at most `early` seconds
/// before the latest it could. `grid`'s beats and `music_end` are counted from `mono`'s start;
/// `overlap` is the longest the songs may run together. `sooner`: as early as that allows,
/// where no part begins. The basses trade `share` of the way through. None where not even a
/// short mix fits.
#[allow(clippy::too_many_arguments)]
pub fn exit(mono: &[f32], rate: u32, grid: &Grid, music_end: f64, overlap: f64, early: f64, sooner: bool, share: f64) -> Option<Exit> {
    let len = snap((overlap * 1000.0) as u32, grid.period * 1000.0, 0.0);
    let into = f64::from(swap_at(len, grid.period * 1000.0, 0.0, share)?) / 1000.0;
    let len = f64::from(len) / 1000.0;
    let levels = beat_levels(mono, rate, grid);
    let time = |k: usize| grid.anchor + k as f64 * grid.period;
    let loud = |k: usize| 10.0 * levels[k].iter().map(|db| 10f64.powf(db / 10.0)).sum::<f64>().log10();
    let latest = music_end - (len - into);
    let earliest = (latest - early).max(into);
    // Its last loud bar: from there on it only rings out, and the next song should have it.
    let bars: Vec<f64> = (0..levels.len().saturating_sub(3)).map(|k| (k..k + 4).map(loud).sum::<f64>() / 4.0).collect();
    let mut sorted = bars.clone();
    sorted.sort_by(f64::total_cmp);
    let usual = *sorted.get(sorted.len() * 8 / 10)?;
    let last_loud = bars.iter().rposition(|&b| b >= usual - 6.0).map_or(latest, |k| time(k + 4));
    let last = if early > 0.0 { latest.min(last_loud).max(earliest) } else { latest };

    let mean = |from: usize, to: usize| {
        let mut sum = [0.0; 5];
        for beat in &levels[from..to] {
            sum.iter_mut().zip(beat).for_each(|(s, b)| *s += b / (to - from) as f64);
        }
        sum
    };
    // How unlike what comes before each beat is what comes after it, and how much quieter.
    let changes: Vec<(usize, f64, f64)> = (PART_BEATS..(levels.len() + 1).saturating_sub(PART_BEATS))
        .map(|k| {
            let (before, after) = (mean(k - PART_BEATS, k), mean(k, k + PART_BEATS));
            let unlike = (before.iter().zip(&after).map(|(b, a)| (b - a).powi(2)).sum::<f64>() / 5.0).sqrt();
            let quieter = before.iter().zip(&after).map(|(b, a)| b - a).sum::<f64>() / 5.0;
            (k, unlike, quieter)
        })
        .collect();
    let mut usually: Vec<f64> = changes.iter().map(|c| c.1).collect();
    usually.sort_by(f64::total_cmp);
    let usually = usually.get(usually.len() / 2).copied().unwrap_or(0.0);
    let half = grid.period / 2.0;
    let part = changes
        .iter()
        .filter(|(k, unlike, _)| early > 0.0 && (earliest - half..=last + half).contains(&time(*k)) && *unlike >= PART_LEAST.max(usually * 1.5))
        // Leaving as it quietens is better than as it lifts, and later better than sooner.
        .max_by(|a, b| {
            let score = |c: &(usize, f64, f64)| c.1 + 0.7 * c.2 - if sooner { 0.0 } else { 3.0 * (last - time(c.0)) / early };
            score(a).total_cmp(&score(b))
        })
        .map(|c| time(c.0));
    let trade = part.unwrap_or_else(|| {
        let want = if sooner { earliest } else { last };
        // On a bar's first beat where that's known, else on a beat; not past what's left.
        let (anchor, every) = grid.down.map_or((grid.anchor, grid.period), |d| (d, grid.period * 4.0));
        let at = anchor + ((want - anchor) / every).floor() * every;
        if at < into { grid.next_beat(into) } else { at }
    });
    let start = trade - into;
    (start >= -half).then(|| Exit { start: start.max(0.0), trade, end: (start + len).min(music_end), part: part.is_some() })
}

/// Where a song drops: its kick and bass are back, at full force, after a stretch without them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drop {
    /// Seconds into the song, on a beat.
    pub at: f64,
    /// The beats from there on, a bar starting at `at`.
    pub grid: Grid,
    /// How much louder the bass is after it than before (dB).
    pub lift: f64,
}

/// Seconds a break has no bass for at least, and how long the bass stays after it.
const BREAK_SECS: f64 = 4.0;
const DROP_SECS: f64 = 8.0;
/// How much louder (dB) the bass is after a drop than in the break before it, at least.
const DROP_LIFT: f64 = 8.0;
/// Two drops are this far apart at least, in seconds.
const DROPS_APART: f64 = 16.0;
/// How much of what follows a drop its beats are looked for in, in seconds.
const DROP_BEATS: f64 = 24.0;
/// The longest break its length is counted of, in beats.
const LONGEST_BREAK: usize = 128;

/// `grid` with its beats on the kick: a bass line between the kicks, on every sixteenth, can
/// have more onsets than they do. The kick is where the lowest notes swell most, beat for beat,
/// near the first hit in there, at its start.
fn on_kick(mono: &[f32], rate: u32, grid: &Grid) -> Grid {
    const STEP: f64 = 0.004;
    let steps = (grid.period / STEP).round().max(8.0) as usize;
    let k = 1.0 - (-TAU * 100.0 / rate as f64).exp();
    let (mut one, mut two) = (0.0, 0.0);
    let mut beat = vec![0.0f64; steps];
    for (i, &s) in mono.iter().enumerate() {
        one += k * (s as f64 - one);
        two += k * (one - two);
        let phase = ((i as f64 / rate as f64 - grid.anchor) / grid.period).rem_euclid(1.0);
        beat[((phase * steps as f64) as usize).min(steps - 1)] += two * two;
    }
    // How much more there is in the 40 ms from a step on than in the 40 ms before it.
    let wide = ((0.04 / grid.period * steps as f64).round() as usize).clamp(1, steps / 3);
    let swell = |p: usize| (0..wide).map(|j| beat[(p + j) % steps] - beat[(p + steps - 1 - j) % steps]).sum::<f64>();
    // Less what comes on every sixteenth.
    let rise = |p: usize| swell(p) - (1..4).map(|q| swell(p + q * steps / 4)).sum::<f64>() / 3.0;
    // How far into a beat's time from the first hit a step is, either way.
    let from_hit = |p: usize| {
        let phase = (grid.anchor / grid.period + p as f64 / steps as f64).rem_euclid(1.0);
        phase.min(1.0 - phase)
    };
    let near = (0..steps).filter(|&p| from_hit(p) < 0.25);
    let Some(best) = near.max_by(|&a, &b| rise(a).total_cmp(&rise(b))) else { return *grid };
    let off = best as f64 / steps as f64;
    let off = if off > 0.5 { off - 1.0 } else { off } * grid.period;
    // Near enough, the finer measure is the better one.
    if off.abs() < 0.03 || rise(best) <= 0.0 || rise(best) < 1.3 * rise(0) { *grid } else { Grid { anchor: grid.anchor + off, down: None, ..*grid } }
}

/// The drops in `mono`, a whole song, in order. None in one that keeps its bass throughout, or
/// whose beat isn't clear.
pub fn drops(mono: &[f32], rate: u32) -> Vec<Drop> {
    let hop = (rate as usize / 20).max(1);
    let secs = hop as f64 / rate as f64;
    // How much there is below 130 Hz, and of everything, in every slice of a twentieth second.
    // (Two gentle low passes in a row: a kick's thump gets through, a voice doesn't.)
    let k = 1.0 - (-TAU * 130.0 / rate as f64).exp();
    let (mut one, mut two) = (0.0, 0.0);
    let (mut bass, mut all) = (vec![0.0f64], vec![0.0f64]);
    for slice in mono.chunks_exact(hop) {
        let (mut b, mut a) = (0.0, 0.0);
        for &s in slice {
            one += k * (s as f64 - one);
            two += k * (one - two);
            b += two * two;
            a += (s * s) as f64;
        }
        // Summed up, for the mean of any stretch.
        bass.push(bass[bass.len() - 1] + b / hop as f64);
        all.push(all[all.len() - 1] + a / hop as f64);
    }
    let n = bass.len() - 1;
    let count = |s: f64| (s / secs).round() as usize;
    let (before, after, part) = (count(BREAK_SECS), count(DROP_SECS), count(2.0));
    if n < before + after {
        return Vec::new();
    }
    let db = |sums: &[f64], from: usize, to: usize| 10.0 * ((sums[to] - sums[from]) / (to - from) as f64 + 1e-9).log10();
    let usual = |sums: &[f64]| {
        let mut all: Vec<f64> = (0..=n - after).step_by(part).map(|i| db(sums, i, i + after)).collect();
        all.sort_by(f64::total_cmp);
        all[all.len() * 9 / 10]
    };
    let (full_bass, full) = (usual(&bass), usual(&all));
    let mut found: Vec<(usize, f64)> = Vec::new();
    for i in before..=n - after {
        let level = db(&bass, i, i + after);
        let lift = level - db(&bass, i - before, i);
        // As loud as the song gets, and it stays that way.
        let holds = level >= full_bass - 3.0 && db(&all, i, i + after) >= full - 3.0 && (i..i + after).step_by(part).all(|j| db(&bass, j, j + part) >= full_bass - 6.0);
        if lift < DROP_LIFT || !holds {
            continue;
        }
        match found.last_mut() {
            Some(last) if i - last.0 < count(DROPS_APART) => {
                if lift > last.1 {
                    *last = (i, lift);
                }
            }
            _ => found.push((i, lift)),
        }
    }
    let on_beat = |(i, lift): (usize, f64)| {
        // Its first full hit: a slice near as loud as the kicks from there on get. (What's
        // before it may be a roll, quieter than that.)
        let loudest = (i + part..i + after).map(|j| db(&bass, j, j + 1)).fold(f64::MIN, f64::max);
        let hit = (i.saturating_sub(count(0.5))..(i + count(2.5)).min(n)).find(|&j| db(&bass, j, j + 1) >= loudest - 5.0)?;
        let from = hit * hop;
        let window = mono.get(from..(from + (DROP_BEATS * rate as f64) as usize).min(mono.len()))?;
        let at = from as f64 / rate as f64;
        let grid = measure(window, rate)?;
        let grid = on_kick(window, rate, &grid).moved(at);
        // (A slice's length early at most: the beat nearest to its middle.)
        let beat = grid.next_beat(at + secs / 2.0 - grid.period / 2.0);
        if !grid.clear() || (beat - at).abs() >= grid.period * 0.3 {
            return None;
        }
        // Kicks leading into it (a roll over the last bar, one on the last beat) aren't it:
        // counted from where the bass went, a drop comes after whole phrases.
        let level = |beats: usize| {
            let (a, b) = ((beat - beats as f64 * grid.period) / secs, (beat - (beats as f64 - 1.0) * grid.period) / secs);
            (a >= 0.0 && b.round() > a.round()).then(|| db(&bass, a.round() as usize, (b.round() as usize).min(n)))
        };
        let gone = (1..=LONGEST_BREAK).find(|&k| level(k).is_none_or(|l| l >= full_bass - 6.0)).filter(|&k| level(k).is_some()).map(|k| k - 1);
        // (A last kick or a note ringing on as the break begins is a part of the break.)
        let rings = |k: usize| {
            (0..=4).any(|more| {
                let before: Option<Vec<f64>> = (1..=4).map(|b| level(k + more + b)).collect();
                let usual = before.map(|b| b.iter().sum::<f64>() / 4.0);
                (k + more) % 8 == 0 && usual.is_some_and(|u| (1..=more).all(|b| level(k + b).is_some_and(|l| l <= u - 2.0)))
            })
        };
        let early = gone.filter(|&k| !rings(k)).map_or(0, |k| match (k.next_multiple_of(16) - k, k.next_multiple_of(8) - k) {
            (sixteen, _) if sixteen <= 4 => sixteen,
            (_, eight) if eight <= 2 => eight,
            _ => 0,
        });
        let later = beat + early as f64 * grid.period;
        let j = (later / secs).round() as usize;
        let beat = if early > 0 && j + after <= n && db(&bass, j, j + after) >= full_bass - 3.0 { later } else { beat };
        Some(Drop { at: beat, grid: Grid { anchor: beat, down: Some(beat), ..grid }, lift })
    };
    found.into_iter().filter_map(on_beat).collect()
}

/// How long a mix into a drop runs before it at most, in real seconds, what the song waits for
/// the beat not counted: a fade can't be told more.
const LONGEST_BUILD: f64 = 14.5;
/// A drop later than this in its song (as a part of it) isn't one to come in by: too much of the
/// song would be left out. Nor is one with less than this left after it, in seconds.
const LATEST_DROP: f64 = 0.5;
const LEAST_LEFT: f64 = 45.0;

/// Where in a song a mix that ends in its drop starts, and in how many beats that comes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entry {
    pub start: f64,
    pub beats: u32,
    pub drop: Drop,
}

/// The drops a song `length` seconds long can come in by: the good ones in its first half, or
/// anywhere there's enough left after them where only a `part` of it is played anyway.
fn early_drops(drops: &[Drop], length: f64, part: bool) -> impl Iterator<Item = &Drop> {
    // (How silent the break was says nothing past a point.)
    let lift = |d: &Drop| d.lift.min(20.0);
    let early = move || drops.iter().filter(move |d| (part || d.at <= length * LATEST_DROP) && length - d.at >= LEAST_LEFT);
    let best = early().map(lift).fold(0.0, f64::max);
    early().filter(move |d| lift(d) >= best * 0.6)
}

/// How to bring a song `length` seconds long in so that it drops as the mix has the basses
/// trade: at its first good drop in its first half, with 32 beats before it where they're no
/// longer than `overlap` seconds, else 16, or 8 where the song hasn't more. Heard at `speed`,
/// and up to `most` slower than that. None without such a drop.
pub fn entry(drops: &[Drop], length: f64, part: bool, overlap: f64, speed: f64, most: f64) -> Option<Entry> {
    early_drops(drops, length, part).find_map(|d| {
        let fits = |beats: u32| {
            let build = f64::from(beats) * d.grid.period;
            d.at >= build + 0.1 && build / speed / (1.0 - most) <= LONGEST_BUILD && (beats <= 16 || build / speed <= overlap)
        };
        let beats = [32, 16, 8].into_iter().find(|b| fits(*b))?;
        // A hair before the beat, for that to be the first one in it.
        Some(Entry { start: d.at - f64::from(beats) * d.grid.period - 0.005, beats, drop: *d })
    })
}

/// How long before its drop a song cut to there starts, in seconds: not to miss its first hit.
pub const CUT_LEAD: f64 = 0.02;

/// How to cut to a song `length` seconds long right at its drop, whatever its tempo.
pub fn cut_entry(drops: &[Drop], length: f64, part: bool) -> Option<Entry> {
    early_drops(drops, length, part).find(|d| d.at >= CUT_LEAD).map(|d| Entry { start: d.at - CUT_LEAD, beats: 0, drop: *d })
}

/// Where to cut from the playing song to the next one's drop, in place of its own: as
/// `trade_drops`, but nothing of the two is heard together, so their tempos don't matter.
pub fn cut_drops(drops: &[Drop], from: f64, earliest: f64, latest: f64, sooner: bool) -> Option<(Exit, Grid)> {
    let mut fit = drops
        .iter()
        .filter(|d| (earliest..=latest).contains(&d.at) && d.at - CUT_LEAD >= from)
        .map(|d| (Exit { start: d.at - CUT_LEAD, trade: d.at, end: d.at + 4.0 * d.grid.period, part: true }, d.grid));
    if sooner { fit.next() } else { fit.last() }
}

/// Where to cut to `next`'s drop from a song that's to be left at about `at`, wherever its own
/// drops are: on the last bar's first beat (or beat) before that, by its beats if they're known.
pub fn cut_at(grid: Option<Grid>, at: f64) -> (Exit, Grid) {
    let known = grid.unwrap_or(Grid { anchor: at, period: 0.5, strength: 0.0, down: Some(at) });
    let (anchor, every) = known.down.map_or((known.anchor, known.period), |d| (d, known.period * 4.0));
    // (A hair past it is still on it.)
    let on = anchor + ((at - anchor) / every + 0.01).floor() * every;
    (Exit { start: on - CUT_LEAD, trade: on, end: on + 4.0 * known.period, part: true }, known)
}

/// The plan for that cut: the next song starts as the playing one comes to `exit`, or, past
/// that already, a bar or more later.
pub fn cut_plan(exit: &Exit, out: &Grid, out_pos: f64, speed: f64) -> Plan {
    let every = out.period * 4.0;
    let late = ((out_pos + MARGIN * speed - exit.start) / every).ceil().max(0.0);
    let start = exit.start + late * every;
    let delay = (start - out_pos) / speed;
    Plan { delay, start, every, nudge: 1.0, beat: out.period / speed, until: delay }
}

/// Where to leave the playing song for the next one, come in by `next`, to drop in place of its
/// own drop: the last of `drops` between `earliest` and `latest` (the first of them if `sooner`)
/// whose mix would start after `from`. None unless the tempos are within `most` of each other,
/// one at half or double time counting as the same.
pub fn trade_drops(drops: &[Drop], next: &Entry, from: f64, earliest: f64, latest: f64, sooner: bool, most: f64) -> Option<(Exit, Grid)> {
    let mut fit = drops.iter().filter(|d| (earliest..=latest).contains(&d.at)).filter_map(|d| {
        let nudge = fold(next.drop.grid.period / d.grid.period);
        // How long the next song's beats before its drop are on this one's clock.
        let build = f64::from(next.beats) * next.drop.grid.period / nudge;
        let exit = Exit { start: d.at - build, trade: d.at, end: d.at + 4.0 * d.grid.period, part: true };
        ((nudge - 1.0).abs() <= most && exit.start >= from).then_some((exit, d.grid))
    });
    if sooner { fit.next() } else { fit.last() }
}

/// How to bring the next song in under the playing one: held back `delay` seconds before it
/// starts, so its beat lands on one of the playing song's without any of its start cut, and
/// played at `nudge` times the listener's speed to keep it there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    pub delay: f64,
    /// Where the playing song is (seconds into it) when the next one starts: what `delay`
    /// comes to on its clock, for the wait to be measured out when it really begins.
    pub start: f64,
    /// How far apart the places the next song may start at are, a beat or a bar, seconds on
    /// the playing song's clock: past `start` already, it's the next of them.
    pub every: f64,
    pub nudge: f32,
    /// How long a beat is, in real time at the speed it's playing: what the fade is cut to.
    pub beat: f64,
    /// Real seconds from now until the beat the next song's lands on: where the fade's bars
    /// are counted from, so it ends on a beat.
    pub until: f64,
}

/// What `next` must be sped up by to keep `out`'s beat, where both keep time clearly enough
/// and that's within `most`.
pub fn matches(out: &Grid, next: &Grid, most: f64) -> Option<f64> {
    let nudge = fold(next.period / out.period);
    (out.trusted(next) && next.trusted(out) && (nudge - 1.0).abs() <= most).then_some(nudge)
}

/// The incoming song `next`, to start `next_pos` seconds in, under `out` (playing at
/// `out_pos`, at `speed`). None unless both keep time clearly and their tempos are close
/// enough (or half or twice that) to match without the stretch showing (`most`, as a ratio).
/// `aim`: where in the playing song the mix should start, if not at once.
pub fn plan(out: &Grid, out_pos: f64, speed: f32, next: &Grid, next_pos: f64, most: f64, aim: Option<f64>) -> Option<Plan> {
    let nudge = matches(out, next, most)?;
    let speed = speed as f64;
    let beat = out.period / speed;
    // Real seconds until the playing song's next beat.
    // (Aimed at a beat, it's that one, though the sums come to a hair after it.)
    let soon = (out_pos + MIN_LEAD * speed).max(aim.map_or(0.0, |a| a - out.period * 0.1));
    // Where both songs' bars are known, a bar's first beat lands on one, rather than any beat
    // on any: the songs' phrases then run together, and the basses trade as a bar starts.
    let (on, first, every) = match (out.down, next.down) {
        (Some(o), Some(n)) => (next_on(o, out.period * 4.0, soon), next_on(n, next.period * 4.0, next_pos), beat * 4.0),
        _ => (out.next_beat(soon), next.next_beat(next_pos), beat),
    };
    let until = (on - out_pos) / speed;
    // The incoming song plays `speed × nudge` times faster than it was recorded, so its
    // first beat comes this long after it starts; held back by `delay`, that lands on one of
    // the playing song's beats. (Its beats come every beat of the playing song's, or every
    // other, or twice in one: any of them lines up.)
    let lead = (first - next_pos) / (speed * nudge);
    // Aimed at a place further on, it isn't there before that either.
    let least = aim.map_or(MARGIN, |a| ((a - out_pos) / speed - beat * 0.1).max(MARGIN));
    let delay = least + (until - lead - least).rem_euclid(every);
    Some(Plan { delay, start: out_pos + delay * speed, every: every * speed, nudge: nudge as f32, beat, until })
}

/// A crossfade of at most `len_ms` that ends on a beat: the first beat comes `first_ms` in,
/// then whole bars (four beats of `beat_ms`) after it, or beats where not even a bar fits.
/// Left as it is if not even a beat after the first one fits.
pub fn snap(len_ms: u32, beat_ms: f64, first_ms: f64) -> u32 {
    let len = len_ms as f64 - first_ms;
    if len < beat_ms {
        return len_ms;
    }
    let bar = beat_ms * 4.0;
    let unit = if len >= bar { bar } else { beat_ms };
    ((len / unit).floor() * unit + first_ms).round() as u32
}

/// Where in a fade of `len_ms` (its first shared beat `first_ms` in, beats `beat_ms` apart) a
/// DJ would trade the songs' basses: on the first bar, counted from that beat, past the
/// fade's middle, or the first beat where fewer than two bars fit. At least a bar or a beat
/// before its end, for the playing song to fade out over. None where not even two beats fit.
/// `share`: how far through it that is, 0.5 for the middle.
pub fn swap_at(len_ms: u32, beat_ms: f64, first_ms: f64, share: f64) -> Option<u32> {
    let room = len_ms as f64 - first_ms;
    let bar = beat_ms * 4.0;
    let unit = if room >= 2.0 * bar { bar } else { beat_ms };
    // (A fade cut to whole bars is rounded to the ms: five bars may come to 4.9999.)
    let units = (room / unit + 0.01).floor();
    (units >= 2.0).then(|| (first_ms + (units * share).ceil().clamp(1.0, units - 1.0) * unit).round() as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_at_a_place_comes_on_a_bar_before_it() {
        let grid = Grid { anchor: 0.2, period: 0.5, strength: 6.0, down: Some(0.7) };
        let (exit, _) = cut_at(Some(grid), 60.0);
        assert!((exit.trade - 58.7).abs() < 1e-9 && (exit.start - (58.7 - CUT_LEAD)).abs() < 1e-9, "{exit:?}");
        assert!((cut_at(Some(grid), 58.7).0.trade - 58.7).abs() < 1e-9);
        assert!((cut_at(Some(Grid { down: None, ..grid }), 60.0).0.trade - 59.7).abs() < 1e-9);
        // No beat to go by: right there.
        assert!((cut_at(None, 60.0).0.trade - 60.0).abs() < 1e-9);
    }

    const RATE: u32 = 44_100;

    fn swap(len_ms: u32, beat_ms: f64, first_ms: f64) -> Option<u32> {
        swap_at(len_ms, beat_ms, first_ms, 0.5)
    }

    /// A drum machine: a burst of noise, dying away in 40 ms, every beat from `offset`, with
    /// a quiet pad under it.
    fn clicks(bpm: f64, offset: f64, secs: f64) -> Vec<f32> {
        let n = (secs * RATE as f64) as usize;
        let mut seed = 12345u32;
        let mut noise = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1u32 << 23) as f32 - 1.0
        };
        let beat = 60.0 / bpm;
        (0..n)
            .map(|i| {
                let t = i as f64 / RATE as f64;
                let since = (t - offset).rem_euclid(beat);
                let hit = if t >= offset { (-since * 120.0).exp() as f32 } else { 0.0 };
                0.8 * hit * noise() + 0.02 * (t * 220.0 * TAU).sin() as f32
            })
            .collect()
    }

    /// Distance between two times on a circle of `period`.
    fn apart(a: f64, b: f64, period: f64) -> f64 {
        let d = (a - b).rem_euclid(period);
        d.min(period - d)
    }

    #[test]
    fn finds_the_tempo_and_where_the_beats_fall() {
        for (bpm, offset) in [(120.0, 0.13), (100.0, 0.31), (87.0, 0.05), (140.0, 0.2)] {
            let grid = analyze(&clicks(bpm, offset, 12.0), RATE).unwrap_or_else(|| panic!("no beat found at {bpm}"));
            assert!((grid.bpm() - bpm).abs() < bpm * 0.01, "{bpm} BPM found as {}", grid.bpm());
            let off = apart(grid.anchor, offset, grid.period);
            assert!(off < 0.02, "{bpm} BPM: beats {off:.3} s off");
            assert!(grid.strength > MIN_STRENGTH);
        }
    }

    fn noise(seed: u32, n: usize, level: f32) -> Vec<f32> {
        let mut seed = seed;
        (0..n)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                ((seed >> 8) as f32 / (1u32 << 23) as f32 - 1.0) * level
            })
            .collect()
    }

    /// A pop groove: a kick (a falling 55 Hz thump) on every beat from `offset`, hi-hats on
    /// every half beat, and a synth stab (a bright 880 Hz chord) on every off-beat, `stab`
    /// loud: the busy middle and top that would pull a beat finder off the kick.
    fn groove(bpm: f64, offset: f64, secs: f64, stab: f32) -> Vec<f32> {
        let n = (secs * RATE as f64) as usize;
        let hiss = noise(4242, n, 1.0);
        let beat = 60.0 / bpm;
        (0..n)
            .map(|i| {
                let t = i as f64 / RATE as f64;
                if t < offset {
                    return 0.0;
                }
                let since = (t - offset).rem_euclid(beat);
                let half = (t - offset).rem_euclid(beat / 2.0);
                let off = (t - offset - beat / 2.0).rem_euclid(beat);
                let kick = (-since * 30.0).exp() * (TAU * 55.0 * since * (1.0 + 2.0 * (-since * 40.0).exp())).sin();
                let hat = (-half * 300.0).exp() * (hiss[i] as f64 - hiss[i.saturating_sub(1)] as f64);
                let chord = (-off * 18.0).exp() * ((TAU * 880.0 * t).sin() + (TAU * 1108.7 * t).sin() + (TAU * 1318.5 * t).sin()) / 3.0;
                (0.7 * kick + 0.25 * hat + stab as f64 * chord) as f32
            })
            .collect()
    }

    #[test]
    fn steady_noise_has_no_beat() {
        for seed in [7, 99, 1000, 1077, 1154, 1231, 1308, 1385] {
            assert_eq!(analyze(&noise(seed, RATE as usize * 12, 0.3), RATE), None, "seed {seed}");
        }
        assert_eq!(analyze(&noise(1, 1000, 0.3), RATE), None);
        assert_eq!(analyze(&vec![0.0; RATE as usize * 12], RATE), None);
    }

    #[test]
    fn a_busy_groove_is_found_on_its_kick_not_its_off_beats() {
        // Hi-hats on every half beat and a synth stab three times as loud on every off-beat,
        // under a bed of noise: the beat is the kick's, not half a beat off it. (Every bin
        // summed alike found these songs' tempos but put their beats on the off-beats.)
        for (bpm, offset) in [(128.0, 0.21), (96.0, 0.05), (140.0, 0.33)] {
            let mut mix = groove(bpm, offset, 12.0, 3.0);
            for (s, n) in mix.iter_mut().zip(noise(7, RATE as usize * 12, 0.3)) {
                *s += n;
            }
            let grid = analyze(&mix, RATE).unwrap_or_else(|| panic!("no beat found at {bpm}"));
            assert!((grid.bpm() - bpm).abs() < bpm * 0.01, "{bpm} BPM found as {}", grid.bpm());
            let off = apart(grid.anchor, offset, grid.period);
            assert!(off < 0.02, "{bpm} BPM: beats {off:.3} s off");
        }
    }

    #[test]
    fn a_rap_beat_is_found_though_its_kick_falls_beside_it() {
        // Kicks three sixteenths apart, a snare on the bar's third beat, hi-hats in threes too:
        // by single beats it's at three quarters or four thirds of its tempo.
        for (bpm, offset) in [(144.0, 0.2), (92.0, 0.1), (160.0, 0.05)] {
            let sixteenth = 60.0 / bpm / 4.0;
            let hiss = noise(99, RATE as usize * 24, 1.0);
            let hits = |t: f64, steps: &[usize]| {
                let at = (t - offset) / sixteenth;
                steps.iter().map(|&s| (at - s as f64).rem_euclid(32.0) * sixteenth).fold(f64::MAX, f64::min)
            };
            let song: Vec<f32> = (0..RATE as usize * 24)
                .map(|i| {
                    let t = i as f64 / RATE as f64;
                    if t < offset {
                        return 0.0;
                    }
                    let (kick, snare, hat) = (hits(t, &[0, 3, 6, 16, 19, 22, 26]), hits(t, &[8, 24]), hits(t, &[0, 3, 6, 8, 11, 14, 16, 19, 22, 24, 27, 30]));
                    let low = (-kick * 25.0).exp() * (TAU * 50.0 * kick).sin();
                    (0.7 * low + (0.4 * (-snare * 30.0).exp() + 0.1 * (-hat * 200.0).exp()) * f64::from(hiss[i])) as f32
                })
                .collect();
            let grid = analyze(&song, RATE).unwrap_or_else(|| panic!("no beat found at {bpm}"));
            let ratio = fold(grid.bpm() / bpm);
            assert!((ratio - 1.0).abs() < 0.01, "{bpm} BPM found as {}", grid.bpm());
            let off = apart(grid.anchor, offset, 60.0 / bpm);
            assert!(off < 0.03, "{bpm} BPM: beats {off:.3} s off");
        }
    }

    fn grid(anchor: f64, period: f64) -> Grid {
        Grid { anchor, period, strength: 5.0, down: None }
    }

    /// Real seconds from now until the incoming song's first beat, held back as `plan` says.
    fn first_beat(plan: &Plan, next: &Grid, next_pos: f64, speed: f32) -> f64 {
        plan.delay + (next.next_beat(next_pos) - next_pos) / (speed as f64 * plan.nudge as f64)
    }

    #[test]
    fn the_next_song_lands_on_the_playing_songs_beat() {
        for speed in [1.0f32, 1.25, 0.8] {
            let (out, next) = (grid(0.2, 0.5), grid(0.13, 0.52));
            let out_pos = 31.337;
            let plan = plan(&out, out_pos, speed, &next, 0.4, MAX_NUDGE, None).unwrap();
            assert!((plan.nudge - 1.04).abs() < 1e-6);
            // Held back less than a beat past the margin, and nothing of its start cut.
            assert!(plan.delay >= MARGIN && plan.delay < MARGIN + out.period / speed as f64, "{}", plan.delay);
            assert!((plan.start - out_pos - plan.delay * speed as f64).abs() < 1e-9);
            // The playing song's beat, in real seconds from now.
            let until = (out.next_beat(out_pos + MIN_LEAD * speed as f64) - out_pos) / speed as f64;
            let got = first_beat(&plan, &next, 0.4, speed);
            // On the beat, or a whole beat of it later.
            assert!(apart(got, until, out.period / speed as f64) < 1e-6, "speed {speed}: {got} vs {until}");
        }
    }

    #[test]
    fn songs_too_far_apart_in_tempo_or_unclear_are_left_alone() {
        let out = grid(0.0, 0.5);
        assert!(plan(&out, 10.0, 1.0, &grid(0.0, 0.5 * 1.2), 0.0, MAX_NUDGE, None).is_none());
        assert!(plan(&out, 10.0, 1.0, &grid(0.0, 0.5 * 0.9), 0.0, MAX_NUDGE, None).is_none());
        assert!(plan(&out, 10.0, 1.0, &grid(0.0, 0.5 * 1.05), 0.0, MAX_NUDGE, None).is_some());
        let weak = Grid { strength: 1.2, ..grid(0.0, 0.5) };
        assert!(plan(&out, 10.0, 1.0, &weak, 0.0, MAX_NUDGE, None).is_none());
        assert!(plan(&weak, 10.0, 1.0, &out, 0.0, MAX_NUDGE, None).is_none());
    }

    #[test]
    fn songs_found_at_half_or_double_time_still_line_up() {
        assert_eq!(fold(1.03), 1.03);
        assert!((fold(0.515) - 1.03).abs() < 1e-12);
        assert!((fold(1.94) - 0.97).abs() < 1e-12);
        // 71 BPM into 69 BPM found at 138 (its hi-hats counted): 2.9% apart, not 49%.
        let slow = grid(0.25, 60.0 / 71.0);
        let doubled = grid(0.1, 60.0 / 138.0);
        let plan = plan(&slow, 200.0, 1.0, &doubled, 0.0, MAX_NUDGE, None).expect("half time should line up");
        assert!((plan.nudge - (2.0 * 71.0 / 138.0) as f32).abs() < 1e-4, "{}", plan.nudge);
        let until = slow.next_beat(200.0 + MIN_LEAD) - 200.0;
        let got = first_beat(&plan, &doubled, 0.0, 1.0);
        assert!(apart(got, until, slow.period) < 1e-6, "{got} vs {until}");
        // And the other way round, with a weak beat beside a clear one.
        let weak = Grid { strength: 3.0, ..grid(0.1, 60.0 / 71.0) };
        assert!(weak.trusted(&grid(0.0, 60.0 / 140.0)));
        assert!(plan_ok(&grid(0.0, 60.0 / 140.0), &weak));
    }

    #[test]
    fn beats_stay_together_through_a_long_mix() {
        // Tempos between the coarse steps: the beats right at both ends of 24 s, and 12 s on.
        let mut offs = Vec::new();
        for (bpm, offset) in [(123.37, 0.11), (97.83, 0.27), (141.29, 0.05), (110.61, 0.4), (128.0, 0.2), (87.13, 0.3)] {
            let grid = analyze(&groove(bpm, offset, 24.0, 1.0), RATE).unwrap_or_else(|| panic!("no beat found at {bpm}"));
            let beat = 60.0 / bpm;
            for t in [0.0, 12.0, 24.0, 36.0] {
                offs.push((grid.next_beat(t) - offset + beat / 2.0).rem_euclid(beat) - beat / 2.0);
            }
        }
        // All off by about as much (when a kick's onset is taken to be), which two songs lined
        // up have in common: what they'd be apart is how much that varies.
        let (lo, hi) = offs.iter().fold((f64::MAX, f64::MIN), |(lo, hi), &o| (lo.min(o), hi.max(o)));
        assert!(hi - lo < 0.008, "{:.1} to {:.1} ms", lo * 1000.0, hi * 1000.0);
    }

    /// A pad changing chord every bar (from `first`, a beat's number), over a groove.
    fn chords(bpm: f64, offset: f64, secs: f64, first: usize, changing: bool) -> Vec<f32> {
        let mut x = groove(bpm, offset, secs, 0.3);
        let beat = 60.0 / bpm;
        for (i, s) in x.iter_mut().enumerate() {
            let t = i as f64 / RATE as f64;
            let bar = (((t - offset) / beat - first as f64) / 4.0).floor() as i64;
            // Am F C G, or A minor all along.
            let root = if changing { [220.0, 174.61, 261.63, 196.0][bar.rem_euclid(4) as usize] } else { 220.0 };
            *s += (0.25 * ((TAU * root * t).sin() + (TAU * root * 1.5 * t).sin() + 0.8 * (TAU * root / 2.0 * t).sin())) as f32;
        }
        x
    }

    #[test]
    fn a_bar_starts_where_the_chords_change() {
        for (bpm, offset, first) in [(120.0, 0.13, 0), (96.0, 0.3, 2), (128.0, 0.05, 3), (140.0, 0.2, 1)] {
            let grid = measure(&chords(bpm, offset, 20.0, first, true), RATE).unwrap();
            let down = grid.down.unwrap_or_else(|| panic!("no bar found at {bpm}"));
            let beat = 60.0 / bpm;
            assert!(apart(down, offset + first as f64 * beat, beat * 4.0) < 0.03, "{bpm} BPM: {down}");
        }
        // The same chord all along, or no notes to speak of: not guessed at.
        assert_eq!(measure(&chords(120.0, 0.13, 20.0, 0, false), RATE).unwrap().down, None);
        assert_eq!(measure(&clicks(120.0, 0.13, 20.0), RATE).unwrap().down, None);
    }

    #[test]
    fn bars_land_on_bars_where_both_are_known() {
        let out = Grid { down: Some(0.7), ..grid(0.2, 0.5) };
        let next = Grid { down: Some(1.13), ..grid(0.13, 0.5) };
        let p = plan(&out, 31.337, 1.0, &next, 0.0, MAX_NUDGE, None).unwrap();
        // The next song's first bar, on the playing one's clock.
        let lands = p.start + 1.13;
        assert!(apart(lands, 0.7, 2.0) < 1e-6, "{lands}");
        assert!(apart(31.337 + p.until, 0.7, 2.0) < 1e-6);
        assert!(p.delay < MARGIN + 2.0);
        // One of them not known: on a beat, as before.
        let p = plan(&out, 31.337, 1.0, &grid(0.13, 0.5), 0.0, MAX_NUDGE, None).unwrap();
        assert!(p.delay < MARGIN + 0.5 && apart(p.start + 0.13, 0.2, 0.5) < 1e-6);
    }

    fn plan_ok(out: &Grid, next: &Grid) -> bool {
        plan(out, 100.0, 1.0, next, 0.0, MAX_NUDGE, None).is_some()
    }

    #[test]
    fn a_fairly_weak_beat_is_trusted_only_beside_a_clear_one_in_step_with_it() {
        let clear = grid(0.2, 60.0 / 125.0);
        // 130 BPM at 3.2 (a real song's first seconds): beside a clear 125 BPM, yes.
        let weak = Grid { strength: 3.2, ..grid(0.1, 60.0 / 130.0) };
        assert!(plan(&clear, 100.0, 1.0, &weak, 0.0, MAX_NUDGE, None).is_some());
        assert!(plan(&weak, 100.0, 1.0, &clear, 0.0, MAX_NUDGE, None).is_some());
        // Not beside another weak one, nor one too far off in tempo, nor if it's weaker still.
        let weak_too = Grid { strength: 3.0, ..grid(0.2, 60.0 / 125.0) };
        assert!(plan(&weak_too, 100.0, 1.0, &weak, 0.0, MAX_NUDGE, None).is_none());
        let far = Grid { strength: 3.2, ..grid(0.1, 60.0 / 100.0) };
        assert!(!far.trusted(&clear));
        let weaker = Grid { strength: 2.5, ..weak };
        assert!(plan(&clear, 100.0, 1.0, &weaker, 0.0, MAX_NUDGE, None).is_none());
    }

    #[test]
    fn a_beat_just_above_the_noise_is_still_placed_right() {
        // A groove deep under noise: its strength is between what `clear` asks and what
        // noise reaches, and the tempo and beats are still right.
        let mut mix = groove(125.0, 0.05, 12.0, 1.0);
        for (s, n) in mix.iter_mut().zip(noise(7, RATE as usize * 12, 3.2)) {
            *s += n;
        }
        let grid = measure(&mix, RATE).unwrap();
        assert!((AGREEING_STRENGTH..MIN_STRENGTH).contains(&grid.strength), "{}", grid.strength);
        assert!((grid.bpm() - 125.0).abs() < 1.25, "{} BPM", grid.bpm());
        assert!(apart(grid.anchor, 0.05, grid.period) < 0.02);
    }

    #[test]
    fn a_house_track_into_a_pop_track_a_few_percent_faster() {
        // About 124 BPM into about 130: within what the stretch can hide, so the second
        // song slows by under 5% for the overlap, and 12 s of overlap is six bars.
        let (out, next) = (grid(0.3, 60.0 / 124.0), grid(0.1, 60.0 / 130.0));
        let plan = plan(&out, 252.0, 1.0, &next, 0.0, MAX_NUDGE, None).expect("124 into 130 BPM should line up");
        assert!((plan.nudge - 124.0 / 130.0).abs() < 1e-4, "{}", plan.nudge);
        assert!((plan.beat - 60.0 / 124.0).abs() < 1e-9);
        let overlap = snap(12_000, plan.beat * 1000.0, plan.until * 1000.0);
        assert!(overlap <= 12_000, "{overlap}");
        // Whole bars after the first beat: it ends on a beat.
        let bars = (overlap as f64 - plan.until * 1000.0) / (plan.beat * 4000.0);
        assert!((bars - bars.round()).abs() < 0.01 && bars.round() >= 5.0, "{bars} bars");
    }

    #[test]
    fn the_basses_trade_on_a_bar_past_the_middle() {
        // 123 BPM (488 ms beats, 1951 ms bars), the first shared beat 464 ms in, five bars
        // after it: the third bar's start, 6.3 s in, leaving two bars to fade out over.
        let (beat, first) = (60_000.0f64 / 123.0, 464.0f64);
        let len = (first + 5.0 * 4.0 * beat).round() as u32;
        assert_eq!(swap(len, beat, first), Some((first + 3.0 * 4.0 * beat).round() as u32));
        // Four bars: on the third.
        assert_eq!(swap(8000, 500.0, 0.0), Some(4000));
        // Sooner or later than that, always with a bar on either side.
        assert_eq!(swap_at(16_000, 500.0, 0.0, 0.3), Some(6000));
        assert_eq!(swap_at(16_000, 500.0, 0.0, 0.8), Some(14_000));
        assert_eq!(swap_at(4000, 500.0, 0.0, 0.8), Some(2000));
        // Under two bars: on a beat past the middle.
        assert_eq!(swap(3000, 500.0, 0.0), Some(1500));
        assert_eq!(swap(2300, 500.0, 300.0), Some(1300));
        // Not two beats: none.
        assert_eq!(swap(900, 500.0, 0.0), None);
        assert_eq!(swap(1200, 500.0, 300.0), None);
    }

    #[test]
    fn a_fade_ends_on_a_bar_or_a_beat() {
        // 120 BPM: 500 ms beats, 2000 ms bars, the first beat right away.
        assert_eq!(snap(5000, 500.0, 0.0), 4000);
        assert_eq!(snap(12_000, 500.0, 0.0), 12_000);
        assert_eq!(snap(1700, 500.0, 0.0), 1500);
        // Under a beat: as it was.
        assert_eq!(snap(300, 500.0, 0.0), 300);
        // The first beat 300 ms in: bars counted from there, so it ends on a beat too.
        assert_eq!(snap(5000, 500.0, 300.0), 4300);
        assert_eq!(snap(2000, 500.0, 300.0), 1800);
        // Not a beat after the first one fits: as it was.
        assert_eq!(snap(700, 500.0, 300.0), 700);
    }

    /// A song in two parts: full (kick, bass, pad, hiss) to `turn`, then its pad alone.
    fn two_parts(bpm: f64, turn: f64, secs: f64) -> Vec<f32> {
        let beat = 60.0 / bpm;
        clicks(bpm, 0.1, secs)
            .iter()
            .enumerate()
            .map(|(i, hit)| {
                let t = i as f64 / RATE as f64;
                let since = (t - 0.1).rem_euclid(beat);
                let kick = ((-since * 25.0).exp() * (since * 60.0 * TAU).sin()) as f32;
                let bass = 0.2 * (t * 90.0 * TAU).sin() as f32;
                let pad = 0.05 * (t * 440.0 * TAU).sin() as f32;
                if t < turn { 0.4 * hit + 0.5 * kick + bass + pad } else { 0.1 * hit + pad }
            })
            .collect()
    }

    #[test]
    fn a_song_is_left_as_a_new_part_begins() {
        // 120 BPM; the drums and bass go on the 80th beat, 40.1 s in, of 60 s.
        let song = two_parts(120.0, 40.1, 60.0);
        let grid = measure(&song[..24 * RATE as usize], RATE).unwrap();
        let e = exit(&song, RATE, &grid, 60.0, 12.0, 30.0, false, 0.5).unwrap();
        assert!(e.part && (e.trade - 40.1).abs() < 0.05, "{e:?}");
        assert!((e.trade - e.start - 6.0).abs() < 0.05 && (9.9..=12.05).contains(&(e.end - e.start)), "{e:?}");
        // Only at its end: as late as the mix fits.
        let late = exit(&song, RATE, &grid, 60.0, 12.0, 0.0, false, 0.5).unwrap();
        assert!(!late.part && (47.4..=50.1).contains(&late.start), "{late:?}");
    }

    #[test]
    fn a_song_all_of_a_piece_is_left_at_its_end_or_sooner_if_wanted() {
        let song = two_parts(120.0, 99.0, 60.0);
        let grid = measure(&song[..24 * RATE as usize], RATE).unwrap();
        let e = exit(&song, RATE, &grid, 60.0, 12.0, 30.0, false, 0.5).unwrap();
        assert!(!e.part && (45.4..=50.1).contains(&e.start), "{e:?}");
        let e = exit(&song, RATE, &grid, 60.0, 12.0, 30.0, true, 0.5).unwrap();
        assert!((15.4..=20.1).contains(&e.start), "{e:?}");
    }

    /// Techno: kick, bass and hats, with breaks (a pad and hats) between the times given.
    fn techno(bpm: f64, offset: f64, secs: f64, breaks: &[(f64, f64)]) -> Vec<f32> {
        let beat = 60.0 / bpm;
        groove(bpm, offset, secs, 0.1)
            .iter()
            .zip(noise(77, (secs * RATE as f64) as usize, 0.02))
            .enumerate()
            .map(|(i, (full, hiss))| {
                let t = i as f64 / RATE as f64;
                let half = (t - offset).rem_euclid(beat);
                let pad = 0.1 * (TAU * 440.0 * t).sin() as f32;
                let hat = (-half * 200.0).exp() as f32 * hiss * 8.0;
                if breaks.iter().any(|(a, b)| (*a..*b).contains(&t)) { pad + hat + hiss } else { full + pad + 0.15 * (TAU * 60.0 * t).sin() as f32 }
            })
            .collect()
    }

    #[test]
    fn a_drop_is_found_where_the_bass_comes_back() {
        for bpm in [126.0, 132.0, 140.0] {
            let beat = 60.0 / bpm;
            let on = |beats: f64| 0.3 + beats * beat;
            let song = techno(bpm, 0.3, on(384.0), &[(on(96.0), on(128.0)), (on(224.0), on(272.0))]);
            let found = drops(&song, RATE);
            assert_eq!(found.len(), 2, "{bpm}: {found:?}");
            for (d, want) in found.iter().zip([on(128.0), on(272.0)]) {
                assert!((d.at - want).abs() < 0.03 && (d.grid.bpm() - bpm).abs() < 0.5, "{bpm}: {d:?}, not {want}");
            }
        }
        // Kicks leading into it, on the last beat or over the last bar, full or quieter, aren't it.
        let beat = 60.0 / 128.0;
        let on = |beats: f64| 0.3 + beats * beat;
        for (from, every, level) in [(127.0, 1.0, 1.0), (124.0, 0.5, 1.0), (124.0, 0.5, 0.3), (120.0, 0.5, 0.3)] {
            let mut song = techno(128.0, 0.3, on(256.0), &[(on(96.0), on(128.0))]);
            for (i, s) in song.iter_mut().enumerate() {
                let t = i as f64 / RATE as f64;
                if t >= on(from) && t < on(128.0) {
                    let since = (t - on(from)).rem_euclid(beat * every);
                    *s += (level * 0.7 * (-since * 30.0).exp() * (TAU * 55.0 * since * (1.0 + 2.0 * (-since * 40.0).exp())).sin()) as f32;
                }
            }
            let found = drops(&song, RATE);
            assert!(found.len() == 1 && (found[0].at - on(128.0)).abs() < 0.03, "{from} {level}: {found:?}, not {}", on(128.0));
        }
        // Nor does a last kick as the break begins make it late.
        for last in [1.0, 2.0] {
            let mut song = techno(128.0, 0.3, on(256.0), &[(on(96.0), on(128.0))]);
            for (i, s) in song.iter_mut().enumerate() {
                let t = i as f64 / RATE as f64;
                if t >= on(96.0) && t < on(96.0 + last) {
                    let since = (t - 0.3).rem_euclid(beat);
                    *s += (0.6 * (-since * 30.0).exp() * (TAU * 55.0 * since).sin()) as f32;
                }
            }
            let found = drops(&song, RATE);
            assert!(found.len() == 1 && (found[0].at - on(128.0)).abs() < 0.03, "{last}: {found:?}, not {}", on(128.0));
        }
        // A bass line on every sixteenth between the kicks doesn't pull it off them.
        let mut song = techno(128.0, 0.3, on(256.0), &[(on(96.0), on(128.0))]);
        for (i, s) in song.iter_mut().enumerate() {
            let t = i as f64 / RATE as f64;
            let sixteenth = (t - 0.3).rem_euclid(beat / 4.0) / (beat / 4.0);
            if t >= 0.3 && !(on(96.0)..on(128.0)).contains(&t) && sixteenth > 0.35 {
                *s += 0.25 * (TAU * 55.0 * t).sin().signum() as f32;
            }
        }
        let found = drops(&song, RATE);
        assert!(found.len() == 1 && (found[0].at - on(128.0)).abs() < 0.03, "{found:?}, not {}", on(128.0));
        // The same all the way through, or not music: none.
        assert!(drops(&techno(130.0, 0.3, 90.0, &[]), RATE).is_empty());
        assert!(drops(&noise(5, RATE as usize * 60, 0.3), RATE).is_empty());
        assert!(drops(&[], RATE).is_empty());
        assert!(drops(&noise(5, RATE as usize, 0.3), RATE).is_empty());
    }

    #[test]
    fn one_song_drops_in_place_of_the_others_drop() {
        let drop = |at: f64, period: f64, lift: f64| Drop { at, grid: Grid { anchor: at, period, strength: 8.0, down: Some(at) }, lift };
        // 16 beats of build-up at the usual length, 32 where there's room for them.
        let come = |drops: &[Drop], overlap: f64| entry(drops, 240.0, false, overlap, 1.0, 0.08);
        let short = come(&[drop(5.0, 0.47, 15.0), drop(60.0, 0.47, 15.0)], 12.0).unwrap();
        assert_eq!((short.beats, short.drop.at), (8, 5.0));
        let next = [drop(20.0, 0.47, 8.0), drop(60.0, 0.47, 45.0)];
        let usual = come(&next, 12.0).unwrap();
        assert_eq!((usual.beats, usual.drop.at), (16, 60.0), "a weak one is passed over");
        assert_eq!(come(&[drop(60.0, 0.4, 15.0)], 16.0).unwrap().beats, 32);
        assert_eq!(come(&[drop(1.0, 0.47, 15.0)], 12.0), None);
        // Not one that leaves most of the song out, nor for that one's sake a good early one.
        assert_eq!(come(&[drop(60.0, 0.47, 14.0), drop(190.0, 0.47, 45.0)], 12.0).unwrap().drop.at, 60.0);
        assert_eq!(come(&[drop(190.0, 0.47, 45.0)], 12.0), None);
        assert_eq!(entry(&[drop(40.0, 0.47, 15.0)], 80.0, false, 12.0, 1.0, 0.08), None);
        // However slow it's heard, the mix is no longer than a fade can be.
        for speed in [0.5, 0.75, 0.8, 1.0, 1.5] {
            for period in [0.34, 0.37, 0.43, 0.47, 0.83] {
                if let Some(e) = entry(&[drop(60.0, period, 15.0)], 240.0, false, 20.0, speed, 0.12) {
                    assert!(f64::from(e.beats) * period / speed / 0.88 + 1.6 < 16.3, "{speed} {period}: {e:?}");
                }
            }
        }
        // Out of the playing song's last drop it can, its first being what it came in with.
        let out = [drop(50.0, 0.46, 12.0), drop(120.0, 0.46, 12.0), drop(180.0, 0.46, 12.0)];
        let leave = |from: f64, latest: f64, sooner: bool, most: f64| trade_drops(&out, &usual, from, 90.0, latest, sooner, most);
        assert_eq!(leave(45.0, f64::INFINITY, false, 0.08).unwrap().0.trade, 180.0);
        let (exit, grid) = leave(45.0, f64::INFINITY, true, 0.08).unwrap();
        assert!((exit.trade - 120.0).abs() < 1e-9 && (exit.start - (120.0 - 16.0 * 0.46)).abs() < 1e-9);
        // The plan has both drops fall together.
        let plan = plan(&grid, exit.start - 1.5, 1.0, &usual.drop.grid, usual.start, 0.08, Some(exit.start)).unwrap();
        let theirs = plan.delay + (usual.drop.at - usual.start) / f64::from(plan.nudge);
        assert!((theirs - (exit.trade - (exit.start - 1.5))).abs() < 0.01, "{plan:?}: {theirs}");
        // Past its beginning, or too far apart in tempo: not there.
        assert_eq!(leave(113.0, 150.0, true, 0.08), None);
        assert_eq!(leave(45.0, f64::INFINITY, true, 0.01), None);
        assert_eq!(leave(45.0, 110.0, true, 0.08), None);
        // Found at half or double time, they still drop together.
        for period in [0.235, 0.94] {
            let next = come(&[drop(60.0, period, 15.0)], 12.0).unwrap();
            let (exit, grid) = trade_drops(&out, &next, 45.0, 90.0, f64::INFINITY, true, 0.08).unwrap();
            let plan = super::plan(&grid, exit.start - 1.5, 1.0, &next.drop.grid, next.start, 0.08, Some(exit.start)).unwrap();
            let theirs = plan.delay + (next.drop.at - next.start) / f64::from(plan.nudge);
            assert!((theirs - (exit.trade - (exit.start - 1.5))).abs() < 0.01, "{period}: {plan:?}: {theirs}");
        }
    }

    #[test]
    fn a_song_is_cut_to_its_drop_whatever_its_tempo() {
        let drop = |at: f64, period: f64| Drop { at, grid: Grid { anchor: at, period, strength: 8.0, down: Some(at) }, lift: 15.0 };
        let out = [drop(40.0, 0.43), drop(100.0, 0.43)];
        let next = cut_entry(&[drop(3.0, 0.6), drop(60.0, 0.6)], 200.0, false).unwrap();
        assert_eq!((next.beats, next.drop.at), (0, 3.0), "its build-up isn't needed");
        let (exit, grid) = cut_drops(&out, 30.0, 25.0, 90.0, true).unwrap();
        assert_eq!(exit.trade, 40.0);
        assert_eq!(cut_drops(&out, 30.0, 25.0, 200.0, false).unwrap().0.trade, 100.0);
        assert_eq!(cut_drops(&out, 39.99, 25.0, 90.0, true), None);
        // Both drops at once, at any speed; asked for too late, at the next bar.
        for speed in [0.5, 1.0, 1.5] {
            let plan = cut_plan(&exit, &grid, 38.6, speed);
            assert!((38.6 + (plan.delay + CUT_LEAD / speed) * speed - 40.0).abs() < 1e-9, "{plan:?}");
            let late = cut_plan(&exit, &grid, 40.5, speed);
            assert!((late.start - (exit.start + 4.0 * 0.43)).abs() < 1e-9 && late.delay >= MARGIN, "{late:?}");
        }
        assert_eq!(cut_entry(&[], 200.0, false), None);
        assert_eq!(cut_entry(&[drop(150.0, 0.6)], 200.0, false), None);
        assert_eq!(cut_entry(&[drop(150.0, 0.6)], 200.0, true).unwrap().drop.at, 150.0, "only a part of it is played anyway");
        assert_eq!(cut_entry(&[drop(170.0, 0.6)], 200.0, true), None);
    }

    #[test]
    fn a_mix_starts_where_it_was_aimed() {
        let grid = |anchor| Grid { anchor, period: 0.5, strength: 9.0, down: None };
        let p = plan(&grid(0.1), 98.7, 1.0, &grid(0.2), 0.0, MAX_NUDGE, Some(100.1)).unwrap();
        assert!((p.until - 1.4).abs() < 1e-6, "{p:?}");
        // Its start is up to a beat after, its beats on the playing song's.
        assert!((1.35..1.9).contains(&p.delay) && ((98.7 + p.delay + 0.2 - 0.1) / 0.5).fract().min(1.0 - ((98.7 + p.delay + 0.1) / 0.5).fract()) < 1e-6, "{p:?}");
    }
}
