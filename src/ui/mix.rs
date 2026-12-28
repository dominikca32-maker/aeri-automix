//! The pictures while Automix mixes one song into the next, following the sound: the new
//! song's art and cover come in over as long as the two songs overlap, rather than the
//! theme's second or so, and turn over as the songs trade basses (see `audio::fade_word`).
//!
//! The cover holds the song being left's till the basses trade and turns over in a couple of
//! seconds around it: the cover being left swells a little as it fades and the new one
//! settles in from a little big. Behind them a soft glow swells as the next song comes up,
//! is brightest as the basses trade and fades with the song being left, its color going from
//! that song's to the next's. The background, slower, is half way at the trade. (A mix
//! without one, its songs' beats not lined up, turns over in its middle, all of it going
//! evenly.) The cover and glow run from when the song was asked for; the background from
//! when its new art is on show (it has nothing to move before that).

use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Color32, Pos2, Ui};

use super::{App, AUTOMIX_SECS};
use crate::backend::{self, Req};
use crate::model::{Thumb, Track};
use crate::theme;

/// How long before a song ends the next one's pictures are fetched, so they're there when
/// the mix starts rather than arriving during it.
const AHEAD: Duration = Duration::from_secs(40);

/// The next song's pictures, fetched ahead of the mix.
pub(super) struct ArtAhead {
    pub(super) key: String,
    /// For its cover to be loaded in the size it'll be shown at (Now playing does that).
    pub(super) thumbs: Vec<Thumb>,
    /// The background's art, once it has come.
    art: Option<crate::art::Art>,
}

/// Time is near enough to the end of the song to fetch the next one's pictures.
fn ahead_due(left: Option<Duration>) -> bool {
    left.is_some_and(|left| left <= AHEAD)
}

/// How much bigger than its place the cover coming in starts, and the cover going out ends.
const ZOOM: f32 = 0.09;
/// The glow's brightest, and how far it reaches at most past the cover's middle, in covers.
const AURA_PEAK: f32 = 0.85;
const AURA_REACH: f32 = 0.95;
const AURA_SWELL: f32 = 0.6;
/// How bright the glow behind the cover that announces the next song is, breathing about it.
const AHEAD_GLOW: f32 = 0.6;

/// How long the cover takes to turn over as the basses trade, in seconds, centered on it: a
/// turn, not a flash.
const COVER_TURN: f64 = 2.0;

fn smooth(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// `t` seconds into a mix `len` long that turns over at `swap` (seconds; its middle without
/// one): how far through it is, 0 to 1, warped so the turn comes half way.
fn warped(t: f64, len: f64, swap: Option<f64>) -> f32 {
    let len = len.max(0.05);
    let turn = swap.map_or(0.5, |s| (s / len).clamp(0.1, 0.9));
    let x = (t / len).clamp(0.0, 1.0);
    (if x < turn { 0.5 * x / turn } else { 0.5 + 0.5 * (x - turn) / (1.0 - turn) }) as f32
}

/// The two covers `e` of the way through a mix (eased, 0 to 1): how plainly each shows and how
/// big, as a multiple of its place. The old swells and fades; the new settles from a little
/// big. Each is nearly solid while the other isn't, so the middle doesn't dip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Zoom {
    pub(super) old_alpha: f32,
    pub(super) old_scale: f32,
    pub(super) new_alpha: f32,
    pub(super) new_scale: f32,
}

pub(super) fn zoom(e: f32) -> Zoom {
    let e = e.clamp(0.0, 1.0);
    Zoom { old_alpha: 1.0 - smooth(0.3, 1.0, e), old_scale: 1.0 + ZOOM * e, new_alpha: smooth(0.0, 0.7, e), new_scale: 1.0 + ZOOM * (1.0 - e) }
}

/// The glow behind the covers `e` of the way through: how far it reaches (in covers, from the
/// cover's middle) and how bright. None of it at either end, so it never pops in or out.
fn aura_state(e: f32) -> (f32, f32) {
    // (sin of pi comes out a hair under zero in f32, and a power of that is NaN: held at 0.)
    let swell = (std::f32::consts::PI * e.clamp(0.0, 1.0)).sin().max(0.0);
    (AURA_REACH + AURA_SWELL * swell, (AURA_PEAK * swell.powf(0.8)).min(0.9))
}

/// A soft glow behind the cover at `center` (a square `side` across): a disc of the color,
/// fading out to nothing in two steps, so there's no edge to see. The color goes from `from`
/// to `to` as the mix goes (`e`).
pub(super) fn paint_aura(painter: &egui::Painter, center: Pos2, side: f32, from: Color32, to: Color32, e: f32) {
    let (reach, alpha) = aura_state(e);
    glow(painter, center, side, reach, alpha, theme::lerp_color(from, to, e));
}

/// The glow behind the cover at `at` that announces the next song, `on` of the way up, in that
/// song's `color`: it breathes slowly.
pub(super) fn paint_ahead_glow(painter: &egui::Painter, at: egui::Rect, color: Color32, on: f32, now: f64) {
    let breath = (now * std::f64::consts::TAU / 2.4).sin() as f32;
    glow(painter, at.center(), at.width(), 1.15 + 0.08 * breath, on * AHEAD_GLOW * (1.0 + 0.2 * breath), color);
}

fn glow(painter: &egui::Painter, center: Pos2, side: f32, reach: f32, alpha: f32, color: Color32) {
    if alpha <= 0.002 {
        return;
    }
    const SEGMENTS: usize = 72;
    let (inner, outer) = (side * 0.2, side * reach);
    let mid = inner + (outer - inner) * 0.55;
    let rings = [(inner, alpha), (mid, alpha * 0.45), (outer, 0.0)];
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(center, color.gamma_multiply(alpha));
    for (radius, a) in rings {
        for i in 0..SEGMENTS {
            let turn = i as f32 / SEGMENTS as f32 * std::f32::consts::TAU;
            mesh.colored_vertex(center + egui::vec2(turn.cos(), turn.sin()) * radius, color.gamma_multiply(a));
        }
    }
    let at = |ring: usize, i: usize| (1 + ring * SEGMENTS + i % SEGMENTS) as u32;
    for i in 0..SEGMENTS {
        mesh.add_triangle(0, at(0, i), at(0, i + 1));
        for ring in 0..rings.len() - 1 {
            let (a, b, c, d) = (at(ring, i), at(ring, i + 1), at(ring + 1, i), at(ring + 1, i + 1));
            mesh.add_triangle(a, c, b);
            mesh.add_triangle(b, c, d);
        }
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// A mix the pictures follow. Armed when the next song is asked for, started once its art is
/// on show.
#[derive(Clone, Copy)]
pub(super) struct ArtMix {
    /// The generation of the song being mixed in.
    song: u64,
    armed: Instant,
    /// When its sound began, which the covers go by: one picked by hand can take a moment.
    began: Option<Instant>,
    /// How long from then till it's heard (`audio::Mix::wait`).
    wait: Duration,
    start: Option<f64>,
    /// The accent of the song being left, for the glow to start from.
    from: Option<Color32>,
}

impl ArtMix {
    pub(super) fn armed(song: u64) -> Self {
        log::debug!(target: "ytm_rs::audio", "mix art: armed for song {song}");
        Self { song, armed: Instant::now(), began: None, wait: Duration::ZERO, start: None, from: None }
    }

    pub(super) fn is_for(&self, song: u64) -> bool {
        self.song == song
    }

    /// How long it's been on, in seconds: 0 till it's heard, or that's long overdue.
    fn on(&self) -> f64 {
        const OVERDUE: Duration = Duration::from_secs(5);
        let on = self.began.map_or_else(|| self.armed.elapsed().saturating_sub(OVERDUE), |at| at.elapsed().saturating_sub(self.wait));
        on.as_secs_f64()
    }

    /// The new art is on show, at `now`, the accent before it being `from`.
    pub(super) fn started(&mut self, now: f64, from: Color32) {
        if self.start.is_none() {
            log::debug!(target: "ytm_rs::audio", "mix art: background dissolve starts for song {}, {:?} after the song was asked for", self.song, self.armed.elapsed());
            self.from = Some(from);
        }
        self.start.get_or_insert(now);
    }

    /// How far the cover's dissolve has gone, eased 0 to 1, in a mix `len` seconds long from
    /// when its sound began: over `COVER_TURN` around the basses' trade `swap`, or over
    /// all of it without one. Its own clock, not the art's: a cover can't be left holding the
    /// old song's for want of a signal. None once it's over.
    fn cover_progress(&self, len: f64, swap: Option<f64>) -> Option<f32> {
        let t = self.on();
        let (from, over) = match swap {
            Some(s) => {
                let half = (COVER_TURN / 2.0).min(s).min(len - s).max(0.05);
                (s - half, 2.0 * half)
            }
            None => (0.0, len.max(0.05)),
        };
        let done = (t - from) / over;
        (done < 1.0).then(|| theme::ease_in_out(done.max(0.0) as f32))
    }

    /// How far the glow has gone, 0 to 1 (its brightest half way, as the basses trade). None
    /// once the mix is over.
    fn aura_progress(&self, len: f64, swap: Option<f64>) -> Option<f32> {
        let t = self.on();
        (t < len).then(|| warped(t, len, swap))
    }

    /// How far the background's dissolve has gone, from when the new art is on show: half way
    /// as the basses trade. None before that (it has nothing to move) and once it's over.
    fn art_progress(&self, now: f64, len: f64, swap: Option<f64>) -> Option<f32> {
        // (Not before it's heard, however early the art is here.)
        let t = (now - self.start?).min(self.on());
        (t < len.max(0.05)).then(|| theme::ease_in_out(warped(t, len, swap)))
    }
}

impl App {
    /// How long the playing song is mixed in over, and when the basses trade (seconds), as the
    /// engine says: Automix's longest, and none, until it has started the song.
    fn mix_times(&self) -> (f64, Option<f64>) {
        self.audio.status.mix(self.generation).map_or((f64::from(AUTOMIX_SECS), None), |m| (m.len.as_secs_f64(), m.swap.map(|s| s.as_secs_f64())))
    }

    /// The mix into the playing song, if one is on.
    fn mixing(&self) -> Option<ArtMix> {
        self.mix.filter(|m| m.song == self.generation)
    }

    /// The cover's dissolve into the playing song, if one is on: how far it's gone.
    pub(super) fn mix_cover(&self) -> Option<f32> {
        let (len, swap) = self.mix_times();
        self.mixing()?.cover_progress(len, swap)
    }

    /// The glow behind the covers, if a mix is on: how far it's gone.
    pub(super) fn mix_aura(&self) -> Option<f32> {
        let (len, swap) = self.mix_times();
        self.mixing()?.aura_progress(len, swap)
    }

    /// The background's dissolve into the playing song's art, if one is on.
    pub(super) fn mix_art(&self, now: f64) -> Option<f32> {
        let (len, swap) = self.mix_times();
        self.mixing()?.art_progress(now, len, swap)
    }

    /// The colors the glow goes between: the song being left's accent, then the playing one's.
    pub(super) fn mix_colors(&self) -> (Color32, Color32) {
        (self.mix.and_then(|m| m.from).unwrap_or(self.accent), self.accent)
    }

    /// With Automix, once the song has `AHEAD` left, the next one's background art is asked for
    /// (and its cover starts loading, see `ahead`), so neither is late when the mix begins.
    pub(super) fn fetch_art_ahead(&mut self) {
        if !(self.crossfade && self.automix) {
            return;
        }
        let status = &self.audio.status;
        let out = status.mix_out(self.generation).map(|m| Duration::from_secs_f64(m.start.max(0.0)));
        if !ahead_due(out.or(status.duration()).map(|d| d.saturating_sub(status.position_smooth()))) {
            return;
        }
        let Some(next) = self.queue.upcoming() else { return };
        if self.current_id() == Some(next.id.as_str()) || self.ahead.as_ref().is_some_and(|a| a.key == next.id) {
            return;
        }
        let (key, url, thumbs) = (next.id.clone(), if crate::covers::hidden() { None } else { backend::art_url(next) }, next.thumbs.clone());
        log::debug!(target: "ytm_rs::audio", "mix art: fetching the next song's pictures ahead ({key})");
        self.ahead = Some(ArtAhead { key: key.clone(), thumbs, art: None });
        self.backend.request(Req::Art { key, url });
    }

    /// The art fetched ahead arrived for `key`: kept for when that song plays. False if it
    /// wasn't asked for.
    pub(super) fn keep_art_ahead(&mut self, key: &str, art: crate::art::Art) -> bool {
        match self.ahead.as_mut().filter(|a| a.key == key) {
            Some(ahead) => {
                ahead.art = Some(art);
                true
            }
            None => false,
        }
    }

    /// Whether the art for `key` is already here, fetched ahead (nothing to ask for).
    pub(super) fn has_art_ahead(&self, key: &str) -> bool {
        self.ahead.as_ref().is_some_and(|a| a.key == key && a.art.is_some())
    }

    /// Once the song whose art was fetched ahead is playing, it goes on show as a response
    /// would put it: the song's own cover and colours, with nothing waited for.
    pub(super) fn show_art_ahead(&mut self, now: f64) {
        let playing = self.ahead.as_ref().is_some_and(|a| self.current_id() == Some(a.key.as_str()));
        if !playing {
            return;
        }
        let Some(ahead) = self.ahead.take() else { return };
        // Not here yet: the response, whenever it comes, is the song's own as usual.
        let Some(art) = ahead.art else { return };
        log::debug!(target: "ytm_rs::audio", "mix art: showing the art fetched ahead for {}", ahead.key);
        self.art_uncovered = false;
        self.mini.cover_changed();
        self.track_art = Some(art);
        self.art_key = Some(ahead.key);
        self.show_cover_colours(now);
    }
}

/// How the covers stand in for the mix, in covers' widths: the next one looks out from behind
/// the right of the one playing by `PEEK`, a little smaller, and the one being left slides off
/// to the left over it.
const PEEK: f32 = 0.3;
const PEEK_SCALE: f32 = 0.865;
const PEEK_ALPHA: f32 = 0.95;
const SLIDE: f32 = 0.39;
const SLID_SCALE: f32 = 0.92;
/// How long before the mix the next cover looks out, in seconds.
const PEEK_AHEAD: f32 = 8.0;

/// Where a cover goes, by the place it has at rest: how far to the right (in covers' widths),
/// how big, how plain.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Spot {
    pub(super) right: f32,
    pub(super) scale: f32,
    pub(super) alpha: f32,
    /// How far down, in covers' widths.
    pub(super) down: f32,
}

/// What the next cover has while it's announced, in covers' widths.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Room {
    /// Its size over the album (`Grow`), or how far it looks out on the right (`Stack`).
    pub(super) next: f32,
    /// How much of it is over the album's own top.
    pub(super) over: f32,
    /// How far down the album can go to make way. Where that's not enough, it gets smaller too.
    pub(super) down: f32,
}

/// How now playing shows a mix (Settings › Automix).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum MixLook {
    /// The next cover looks out from behind the album, and comes to the front.
    #[default]
    Stack,
    /// It's announced small over the album, which makes way, and grows into its place.
    Grow,
    /// A line says what's next; the covers dissolve where they are.
    Line,
    /// Nothing ahead of it: the covers dissolve, title and lyrics are the next song's at once.
    Off,
}

impl MixLook {
    pub(super) const ALL: [Self; 4] = [Self::Stack, Self::Grow, Self::Line, Self::Off];

    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Stack => "stack",
            Self::Grow => "grow",
            Self::Line => "line",
            Self::Off => "off",
        }
    }

    pub(super) fn from_key(key: &str) -> Self {
        Self::ALL.into_iter().find(|l| l.key() == key).unwrap_or_default()
    }

    /// Where the next cover and the one being left are, `p` of the way through the mix, the
    /// announcement `on` of the way up.
    pub(super) fn spots(self, room: Room, on: f32, p: f32) -> (Spot, Spot) {
        match self {
            Self::Stack => (next_spot(room.next, on, p), old_spot(p)),
            Self::Grow => {
                // Both on show side by side for the middle of it, about as big, never one over the
                // other: the next takes its place once the old one is on its way out.
                let half = HALF.max(room.next);
                let scale = egui::lerp(egui::lerp(room.next..=half, smooth(0.04, 0.42, p))..=1.0, smooth(0.6, 0.95, p));
                let top = -room.over * (1.0 - scale) / (1.0 - room.next).max(0.01);
                // By its top left corner: that goes straight down to the album's.
                let next = Spot { right: (scale - 1.0) / 2.0, down: top + (scale - 1.0) / 2.0, scale, alpha: on };
                // The album gets smaller by its bottom left corner, over its title.
                let made = room.down.min(room.next);
                let size = egui::lerp(1.0 - (room.next - made)..=half, smooth(0.04, 0.42, p)).min(1.0 + made - top - scale - room.over).max(0.0);
                let size = egui::lerp(1.0..=size, on);
                let less = (1.0 - size) / 2.0;
                (next, Spot { right: -less, down: made * on + less, scale: size, alpha: 1.0 - smooth(0.54, 0.7, p) })
            }
            Self::Line | Self::Off => {
                let still = Spot { right: 0.0, down: 0.0, scale: 1.0, alpha: 1.0 };
                (Spot { alpha: smooth(0.0, 0.75, p), ..still }, Spot { alpha: 1.0 - smooth(0.5, 1.0, p), ..still })
            }
        }
    }

    /// How plain what announces the next song is, `p` of the way through the mix.
    pub(super) fn words_ahead(self, on: f32, p: f32) -> f32 {
        match self {
            // By its cover till that's in the album's place, with its title under it.
            Self::Grow => on * (1.0 - smooth(0.64, 0.78, p)),
            Self::Line => on * (1.0 - smooth(0.25, 0.6, p)),
            Self::Stack | Self::Off => 0.0,
        }
    }
}

/// How big `MixLook::Grow` announces the next cover, in covers' widths, which is what the album
/// makes way by; and how much of that is over the album's own top.
pub(super) const GROW: f32 = 0.36;
pub(super) const GROW_OVER: f32 = 0.42;
/// How big both covers are in the middle of the mix.
const HALF: f32 = 0.56;

/// How far now playing's lyrics make way for the album, under it, in points.
pub(super) fn lyrics_down(ctx: &egui::Context) -> f32 {
    ctx.data(|d| d.get_temp::<f32>(egui::Id::unique("mix-lyrics-down"))).unwrap_or(0.0)
}

pub(super) fn set_lyrics_down(ctx: &egui::Context, by: f32, p: f32) {
    let by = by * (1.0 - smooth(0.6, 0.95, p));
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("mix-lyrics-down"), by));
}

/// The next cover, looking out by `peek` at most and `on` of the way there (0 to 1), `p` of the
/// way through the mix.
pub(super) fn next_spot(peek: f32, on: f32, p: f32) -> Spot {
    let q = smooth(0.0, 1.0, p);
    let out = (0.5 + peek.clamp(0.0, PEEK) - PEEK_SCALE / 2.0) * on;
    Spot { right: out * (1.0 - q), scale: egui::lerp(PEEK_SCALE..=1.0, q), alpha: on * egui::lerp(PEEK_ALPHA..=1.0, q), down: 0.0 }
}

/// The cover being left, `p` of the way through the mix.
pub(super) fn old_spot(p: f32) -> Spot {
    let q = smooth(0.0, 1.0, p);
    Spot { right: -SLIDE * q, scale: egui::lerp(1.0..=SLID_SCALE, q), alpha: 1.0 - smooth(0.15, 0.9, p), down: 0.0 }
}

/// Whether words still are the old song's `p` of the way through the mix, and how plain: gone
/// as `turn` comes, the new song's up from there.
fn words(p: f32, from: f32, turn: f32, to: f32) -> (bool, f32) {
    if p < turn { (true, 1.0 - smooth(from, turn, p)) } else { (false, smooth(turn, to, p)) }
}

/// What the remote's clients were told of the mixes, see `App::sync_mix_news`.
#[derive(Default)]
pub(super) struct News {
    /// The play it was last looked at in, and how long that has been stopped in all.
    of: u64,
    held: Duration,
    stopped: Option<Instant>,
    /// The song heard last, and the one before this play.
    last: Option<String>,
    from: Option<String>,
}

/// The song being left, for what of it stays on show into the mix.
pub(super) struct Left {
    song: Arc<Track>,
    /// Where it was as the next was asked for, its length and its speed.
    pos: f32,
    total: f32,
    speed: f32,
    accent: Color32,
    /// Its lyrics, till the new song's take over.
    lyrics: Option<LeftLyrics>,
    /// Where it was to be mixed out of.
    out: Option<crate::audio::MixOut>,
}

impl Left {
    /// It was left about where `m` says (its next was asked for a moment before that).
    fn near(&self, m: &crate::audio::MixOut) -> bool {
        (m.start as f32 - 4.0 * self.speed.max(1.0)..=m.end as f32).contains(&self.pos)
    }

    pub(super) fn is(&self, id: &str) -> bool {
        self.song.id == id
    }
}

type LeftLyrics = (Option<(String, crate::lyrics::LyricsSet)>, Option<(String, String, String, crate::translate::Extras)>);

/// The end of a song's shape: from and to where (0 to 1 along it) the next one grows into it,
/// in what color, and how far that has come up. And how the song is played, for what of it
/// isn't to step back.
#[derive(Clone, Copy)]
pub(super) struct Tail {
    pub(super) from: f32,
    pub(super) to: f32,
    pub(super) color: Color32,
    pub(super) shown: f32,
    /// Where the song came in: what's before it isn't played.
    pub(super) head: f32,
    /// Where the next song drops, if it's brought in for that.
    pub(super) drop: Option<f32>,
    /// The song is left in the middle, by playing only a part of it or for a drop.
    pub(super) part: bool,
    /// The songs after it, from the next one on, in the place of what isn't played of it: how
    /// far along each is over (about), and its color. Those there's no room or song for are
    /// over at 0.
    pub(super) then: [(f32, Color32); THEN],
}

/// How many songs a bar shows after the one playing.
pub(super) const THEN: usize = 6;
/// How much of its color the next song has past the mix, and those after it, only estimated.
const NEXT_UP: f32 = 0.5;
const LATER: f32 = 0.28;
/// Space between two of them along the bar.
const THEN_GAP: f32 = 0.004;

/// How plain what isn't played of a song is, beside the rest.
const UNPLAYED: f32 = 0.35;
/// How far along the bar the next song's color goes out again, past a mix in the middle of a
/// song, and up to where a mix is so near its end that it doesn't.
const TAIL_OUT: f32 = 0.06;
const TAIL_ENDS: f32 = 0.9;
/// How much of the next song shows before its drop.
const BUILD_UP: f32 = 0.35;

impl Tail {
    /// How much of the bar at `x` is the next song's.
    pub(super) fn at(&self, x: f32) -> f32 {
        let to = self.to.max(self.from + 1e-4);
        let comes = match self.drop {
            // It builds up under this one, and is there at once as it drops.
            Some(drop) if x < drop => BUILD_UP * smooth(self.from, drop.max(self.from + 1e-4), x),
            Some(_) => 1.0,
            None => smooth(self.from, to, x),
        };
        comes * (1.0 - self.past(x)) * self.shown
    }

    /// The songs after this one, each from and to where on the bar, in what color, how much.
    fn after(&self) -> impl Iterator<Item = (f32, f32, Color32, f32)> + '_ {
        let mut from = self.to;
        let on = !self.ends();
        self.then.iter().enumerate().take_while(move |(_, (to, _))| on && *to > 0.0).map(move |(i, &(to, color))| {
            let at = (from + if i > 0 { THEN_GAP } else { 0.0 }, to, color, if i == 0 { NEXT_UP } else { LATER });
            from = to;
            at
        })
    }

    /// The song after this one that's on at `x`, by its color, and how much of it.
    pub(super) fn later(&self, x: f32) -> Option<(Color32, f32)> {
        if x < self.to {
            return None;
        }
        // (Nothing in the space between two.)
        self.after().find(|(_, to, ..)| x < *to).map(|(from, _, color, much)| (color, if x < from { 0.0 } else { much * self.shown }))
    }

    /// How far past the mix `x` is, where that's in the middle of the song.
    fn past(&self, x: f32) -> f32 {
        if self.ends() { 0.0 } else { smooth(self.to, self.to + TAIL_OUT, x) }
    }

    /// The mix is the song's end: the next one's color runs on from there.
    fn ends(&self) -> bool {
        !self.part || self.to >= TAIL_ENDS
    }

    /// How plain the song itself is at `x`: what's not played of it steps back.
    pub(super) fn plain(&self, x: f32) -> f32 {
        let out = if x < self.head { 1.0 } else { self.past(x) };
        1.0 - (1.0 - UNPLAYED) * out * self.shown
    }
}

/// The next song's color coming into a seek bar's `line`, where it's mixed in.
pub(super) fn paint_tail(p: &egui::Painter, line: egui::Rect, tail: Option<Tail>) {
    let Some(t) = tail else { return };
    // A little thicker than the rest of the bar.
    let line = line.expand2(egui::vec2(0.0, 1.5 * t.shown));
    let part = |from: f32, to: f32, a: f32, b: f32| {
        let x = |f: f32| egui::lerp(line.x_range(), f.clamp(0.0, 1.0));
        let c = |f: f32| if f > 0.0 { theme::with_alpha(t.color, f * t.shown) } else { Color32::TRANSPARENT };
        super::shell::hgradient(p, egui::Rect::from_x_y_ranges(x(from)..=x(to), line.y_range()), c(a), c(b));
    };
    let full = match t.drop {
        Some(drop) => {
            part(t.from, drop, 0.0, BUILD_UP);
            drop
        }
        None => {
            part(t.from, t.to, 0.0, 1.0);
            t.to
        }
    };
    if t.ends() {
        part(full, 1.0, 1.0, 1.0);
    } else {
        part(full, t.to, 1.0, 1.0);
        for (from, to, color, much) in t.after() {
            let x = |f: f32| egui::lerp(line.x_range(), f.clamp(0.0, 1.0));
            p.rect_filled(egui::Rect::from_x_y_ranges(x(from)..=x(to), line.y_range()), 0.0, theme::with_alpha(color, much * t.shown));
        }
        part(t.to, t.to + TAIL_OUT, 1.0, 0.0);
    }
}

/// The part of a song a bar shows, from and to where along it (0 to 1): all of it, or with
/// `only` what's played of it, and where it is now, at `pos`.
fn seen(tail: Option<Tail>, only: bool, pos: f32) -> (f32, f32) {
    let Some(t) = tail.filter(|t| only && t.part) else { return (0.0, 1.0) };
    let (from, to) = (t.head.min(pos), if t.ends() { 1.0 } else { t.to.max(pos) });
    // (Hardly any of it isn't a place to point at.)
    if to - from < 0.02 { (0.0, 1.0) } else { (from.max(0.0), to.min(1.0)) }
}

/// Where a bar that began at `kept` begins, now that it would at `from`.
fn still_from(from: f32, kept: Option<f32>, pos: f32) -> f32 {
    kept.filter(|k| *k <= pos).map_or(from, |k| k.min(from))
}

/// `line` for all of a song, where the line itself shows only that part of it: it sticks out
/// at both ends.
pub(super) fn stretched(line: egui::Rect, (from, to): (f32, f32)) -> egui::Rect {
    let wide = line.width() / (to - from);
    let left = line.left() - from * wide;
    line.with_min_x(left).with_max_x(left + wide)
}

/// How far along and how long, in seconds, a clock beside a seek bar says it is: by the part of
/// the song it shows, `(from, to)` along `total`, all of it for (0, 1).
fn clock((pos, total): (f32, f32), (from, to): (f32, f32)) -> (f32, f32) {
    let long = (to - from) * total;
    ((pos - from * total).clamp(0.0, long.max(0.0)), long)
}

/// What a seek bar's time tip says at `t` seconds: that the songs are mixed there, if they are.
pub(super) fn mix_tip(app: &App, total: f32, t: f32, time: String) -> String {
    match app.mix_out(total) {
        Some((start, _, end)) if (start..=end).contains(&t) => {
            let drop = app.audio.status.mix_out(app.generation).is_some_and(|m| m.drop);
            if drop { crate::tr!("ui-drop-at", time = time) } else { crate::tr!("ui-mix-at", time = time) }
        }
        // (Past it, whose turn it is by then.)
        Some((_, _, end)) if app.mix_bar().0.is_none() => match app.then(total, end, false).into_iter().find(|(to, _)| t > end && t < *to) {
            Some((_, song)) => format!("{time} · {}", song.title),
            None => time,
        },
        _ => time,
    }
}

impl App {
    /// Where the playing song will be mixed out of: from, the basses trading (its middle where
    /// it's a plain crossfade), to, in seconds. None without a song to follow, or `total`.
    pub(super) fn mix_out(&self, total: f32) -> Option<(f32, f32, f32)> {
        if total <= 0.0 || !(self.crossfade && self.automix) || self.jam.guest() || self.phone_plays() {
            return None;
        }
        if self.queue.upcoming().is_none() && !self.repeats_one() {
            return None;
        }
        let m = self.audio.status.mix_out(self.generation)?;
        Some((m.start as f32, m.trade.unwrap_or((m.start + m.end) / 2.0) as f32, m.end as f32))
    }

    /// The part of the song at `pos` of `total` a seek bar shows (see `seen`), moving there as
    /// it comes to be known.
    pub(super) fn seen(&self, ctx: &egui::Context, tail: Option<Tail>, (pos, total): (f32, f32), left: bool) -> (f32, f32) {
        let pos = if total > 0.0 { (pos / total).clamp(0.0, 1.0) } else { 0.0 };
        let (from, to) = seen(tail, self.automix_only_part, pos);
        let song = if left { self.left.as_ref().map(|l| l.song.id.clone()) } else { self.current_id().map(str::to_owned) };
        let id = egui::Id::unique(("bar-seen", song));
        // Sought further on in it, another part begins there: the bar goes on from where it
        // did, not to slide away under the pointer.
        let kept = ctx.data(|d| d.get_temp::<(u64, f32)>(id)).filter(|(of, _)| left || *of == self.generation).map(|k| k.1);
        let from = still_from(from, kept, pos);
        if !left && (from, to) != (0.0, 1.0) {
            ctx.data_mut(|d| d.insert_temp(id, (self.generation, from)));
        }
        let (from, to) = (ctx.animate_value_with_time(id.with("from"), from, 0.4), ctx.animate_value_with_time(id.with("to"), to, 0.4));
        (from.min(pos), to.max(pos).max(from + 0.01))
    }

    /// What a clock beside the seek bar says at `pos` of `total` (see `clock`), `left`: of the
    /// song being left.
    pub(super) fn bar_clock(&self, ctx: &egui::Context, (pos, total): (f32, f32), left: bool) -> (f32, f32) {
        clock((pos, total), self.bar_part(ctx, (pos, total), left))
    }

    /// The part of the song the seek bar comes to show, where `seen` is on its way to.
    pub(super) fn bar_part(&self, ctx: &egui::Context, (pos, total): (f32, f32), left: bool) -> (f32, f32) {
        if total <= 0.0 {
            return (0.0, 1.0);
        }
        let at = (pos / total).clamp(0.0, 1.0);
        let (from, to) = seen(self.mix_tail(ctx, total, left), self.automix_only_part, at);
        if (from, to) == (0.0, 1.0) {
            return (from, to);
        }
        let song = if left { self.left.as_ref().map(|l| l.song.id.clone()) } else { self.current_id().map(str::to_owned) };
        let kept = ctx.data(|d| d.get_temp::<(u64, f32)>(egui::Id::unique(("bar-seen", song)))).filter(|(of, _)| left || *of == self.generation);
        (still_from(from, kept.map(|k| k.1), at), to)
    }

    /// The songs that play after a mix that's over at `end` of a bar `total` long, `left` being
    /// what it shows: when each is over by that bar's time, about. None where the song it
    /// shows is played to its end.
    fn then(&self, total: f32, end: f32, left: bool) -> Vec<(f32, &Track)> {
        let asked = self.part();
        let part = left || self.audio.status.mix_out(self.generation).is_some_and(|m| m.part);
        if !self.automix_marks || self.automix_only_part || !part || self.repeats_one() || end >= total * TAIL_ENDS {
            return Vec::new();
        }
        let first = if left { self.queue.current() } else { None };
        let mut at = end;
        // (Hidden ones are passed over.)
        let songs = first.into_iter().chain(self.queue.following(4 * THEN).filter(|t| !self.hiding.hides(t)));
        let mut then = Vec::new();
        for song in songs.take(THEN) {
            let whole = song.duration.map_or(total, |d| d as f32);
            at += whole.min(asked.secs(f64::from(whole)) as f32);
            then.push((at.min(total), song));
            if at >= total {
                break;
            }
        }
        then
    }

    /// The colors of the songs the bars show after the one playing, asked for as they come up.
    pub(super) fn fetch_then_colors(&mut self) {
        let Some(total) = self.audio.status.duration().map(|d| d.as_secs_f32()) else { return };
        let Some((_, _, end)) = self.mix_out(total) else { return };
        if crate::covers::hidden() {
            return;
        }
        let ask: Vec<(String, Option<String>)> =
            self.then(total, end, false).into_iter().filter(|(_, t)| !self.then_colors.contains_key(&t.id)).map(|(_, t)| (t.id.clone(), backend::art_url(t))).collect();
        if ask.is_empty() {
            return;
        }
        if self.then_colors.len() > 200 {
            self.then_colors.clear();
        }
        for (key, url) in ask {
            self.then_colors.insert(key.clone(), None);
            self.backend.request(Req::Art { key, url });
        }
    }

    /// How far a mix the pictures follow has gone (0 to 1, half way as the basses trade), with
    /// the song being left known and shown (Settings › Automix).
    pub(super) fn mix_gone(&self) -> Option<f32> {
        self.mix_aura().filter(|_| self.automix_look != MixLook::Off && self.left.is_some())
    }

    /// The song being left, in a mix.
    pub(super) fn left_song(&self) -> Option<Arc<Track>> {
        self.left.as_ref().filter(|_| self.mixing().is_some()).map(|l| l.song.clone())
    }

    /// The next song, whether the mix into it is near enough for its cover to look out, and in
    /// how many seconds it starts.
    pub(super) fn mix_coming(&self) -> Option<(&Track, bool, f32)> {
        if !(self.automix_look != MixLook::Off && self.crossfade && self.automix) || self.repeats_one() || self.jam.guest() || self.phone_plays() {
            return None;
        }
        let next = self.queue.upcoming()?;
        let status = &self.audio.status;
        let start = status.duration().and_then(|d| self.mix_out(d.as_secs_f32())).map(|m| m.0);
        let secs = start.map(|start| (start - status.position_smooth().as_secs_f32()) / status.speed().max(0.1));
        let near = secs.is_some_and(|secs| (-3.0..=PEEK_AHEAD).contains(&secs));
        Some((next, near && self.playing(), secs.unwrap_or(0.0)))
    }

    /// The part of the playing song that's played, from and to where in it (0 to 1).
    pub(super) fn played_part(&self) -> Option<(f32, f32)> {
        let total = self.audio.status.duration().map(|d| d.as_secs_f32()).filter(|t| *t > 0.0)?;
        let (_, _, end) = self.mix_out(total)?;
        let from = self.audio.status.mix_out(self.generation)?.from as f32;
        Some(((from / total).clamp(0.0, 1.0), (end / total).clamp(0.0, 1.0)))
    }

    /// The next song's color, once its art is here.
    pub(super) fn ahead_color(&self) -> Color32 {
        let known = self.ahead.as_ref().and_then(|a| a.art.as_ref()).map(|a| a.accent);
        known.unwrap_or_else(|| self.queue.upcoming().map_or(theme::with_alpha(theme::text(), 0.6), |t| self.then_color(t)))
    }

    fn then_color(&self, song: &Track) -> Color32 {
        self.then_colors.get(&song.id).copied().flatten().unwrap_or(theme::with_alpha(theme::text(), 0.6))
    }

    /// Whose title and artists to show, the song's being left or the playing one's (`None`), and
    /// how plainly. `under`: under the cover, where they wait for one that grows.
    pub(super) fn mix_title(&self, under: bool) -> (Option<Arc<Track>>, f32) {
        let Some(p) = self.mix_gone() else { return (None, 1.0) };
        let (old, alpha) = if under && self.automix_look == MixLook::Grow {
            if p < 0.66 { (true, 1.0 - smooth(0.52, 0.66, p)) } else { (false, smooth(0.66, 0.8, p)) }
        } else {
            words(p, 0.42, 0.5, 0.58)
        };
        (self.left_song().filter(|_| old), alpha)
    }

    /// Whether the lyrics on show are still those of the song being left, and how plain.
    pub(super) fn mix_lyrics(&self) -> (bool, f32) {
        let Some(p) = self.mix_gone() else { return (false, 1.0) };
        let (old, alpha) = words(p, 0.38, 0.48, 0.58);
        if old && self.left.as_ref().is_none_or(|l| l.lyrics.is_none()) { (false, 0.0) } else { (old, alpha) }
    }

    /// Changes places between the playing song's lyrics and those of the one being left.
    pub(super) fn swap_left_lyrics(&mut self) {
        if let Some((lyrics, extras)) = self.left.as_mut().and_then(|l| l.lyrics.as_mut()) {
            std::mem::swap(&mut self.lyrics, lyrics);
            std::mem::swap(&mut self.lyrics_extras, extras);
        }
    }

    /// Where the song being left is by now, in seconds.
    pub(super) fn left_pos(&self) -> Option<f32> {
        let (l, m) = (self.left.as_ref()?, self.mixing()?);
        Some((l.pos + m.armed.elapsed().as_secs_f32() * l.speed).min(l.total))
    }

    /// What a seek bar shows into a mix: the song being left still (where it is, its length and
    /// its color), or the playing one (`None`), and how plainly.
    pub(super) fn mix_bar(&self) -> (Option<(f32, f32, Color32)>, f32) {
        let Some(p) = self.mix_aura().filter(|_| self.automix_marks && self.seek_drag.is_none()) else { return (None, 1.0) };
        let (Some(l), Some(pos)) = (&self.left, self.left_pos()) else { return (None, 1.0) };
        let (old, alpha) = words(p, 0.75, 0.875, 1.0);
        (old.then_some((pos, l.total, l.accent)), alpha)
    }

    /// The song being left's shape.
    pub(super) fn left_waveform(&self) -> Option<&crate::waveform::Waveform> {
        let l = self.left.as_ref()?;
        self.waveforms.get(&l.song.id)?.as_ref().filter(|w| self.waveform_seek_bar && w.fits(l.total))
    }

    /// Where the next song grows into the one a seek bar shows, `left` or the playing one.
    pub(super) fn mix_tail(&self, ctx: &egui::Context, total: f32, left: bool) -> Option<Tail> {
        if !self.automix_marks || total <= 0.0 {
            return None;
        }
        let (id, from, to, color, out) = if left {
            let l = self.left.as_ref()?;
            // Left where it was to be, the bar stays as it was; skipped, the mix is here.
            let (from, to) = match l.out.filter(|m| l.near(m)) {
                Some(m) => (m.start as f32, m.end as f32),
                None => (l.pos, l.pos + self.mix_times().0 as f32 * l.speed),
            };
            (l.song.id.clone(), from, to, self.accent, l.out.map(|m| crate::audio::MixOut { drop: m.drop && l.near(&m), ..m }))
        } else {
            let (from, _, to) = self.mix_out(total)?;
            (self.current_id()?.to_owned(), from, to, self.ahead_color(), self.audio.status.mix_out(self.generation))
        };
        let head = out.map_or(0.0, |m| m.from as f32 / total);
        let drop = out.filter(|m| m.drop).and_then(|m| m.trade).map(|t| t as f32 / total);
        let mut then = [(0.0, color); THEN];
        for (i, (place, (over, song))) in then.iter_mut().zip(self.then(total, to, left)).enumerate() {
            *place = (over / total, if i == 0 { color } else { self.then_color(song) });
        }
        let id = egui::Id::unique(("mix-tail", id));
        // (The first ask gives the end value at once: from nothing, it comes up.)
        if ctx.data(|d| d.get_temp::<bool>(id)).is_none() {
            ctx.data_mut(|d| d.insert_temp(id, true));
            theme::anim_bool(ctx, id, false, 0.6);
        }
        Some(Tail { from: from / total, to: to / total, color, shown: theme::anim_bool(ctx, id, true, 0.6), head, drop, part: out.is_some_and(|m| m.part), then })
    }

    /// The song playing until now, as the next is asked for: before anything of it is let go.
    /// (`generation`: its own.)
    pub(super) fn leave(&mut self, next: &Track, generation: u64) -> Option<Left> {
        let song = self.heard.replace(Arc::new(next.clone()))?;
        let status = &self.audio.status;
        let total = status.duration()?.as_secs_f32();
        let lyrics = (!self.no_lyrics() && self.lyrics.as_ref().is_some_and(|(id, _)| *id == song.id)).then(|| (self.lyrics.clone(), self.lyrics_extras.clone()));
        Some(Left { song, pos: status.position_smooth().as_secs_f32(), total, speed: status.speed(), accent: self.accent, lyrics, out: status.mix_out(generation) })
    }

    /// In how many seconds the mix that has been asked for is heard.
    pub(super) fn mix_heard_in(&self) -> f32 {
        self.mixing().and_then(|m| Some(m.wait.saturating_sub(m.began?.elapsed()).as_secs_f32())).unwrap_or(0.0)
    }

    /// The mix's pictures start as its sound does.
    pub(super) fn mix_begins(&mut self) {
        let started = self.audio.status.started(self.generation);
        if let Some(m) = self.mix.as_mut().filter(|m| started && m.song == self.generation) {
            if m.began.is_none() {
                m.wait = self.audio.status.mix(self.generation).map_or(Duration::ZERO, |m| m.wait);
                m.began = Some(Instant::now());
            }
        }
    }

    /// Every frame: the song being left goes with the mix, its lyrics as the new ones come.
    pub(super) fn let_go_of_left(&mut self) {
        let Some(gone) = self.left.as_ref().map(|_| self.mix_aura()) else { return };
        let old_lyrics = self.mix_lyrics().0;
        if !old_lyrics && self.left.as_mut().and_then(|l| l.lyrics.take()).is_some() {
            self.lyric_view.reset();
        }
        if gone.is_none() {
            self.left = None;
        }
    }

    pub(super) fn transitions_dir(&self) -> std::path::PathBuf {
        self.backend.data_dir().join("transitions")
    }

    /// Every frame: the user's file for the mix that's next, by the two songs' genres. The one a
    /// mix began with holds till its song plays.
    pub(super) fn sync_transition(&mut self, ctx: &egui::Context) {
        let status = self.audio.status.clone();
        if !(self.crossfade && self.automix) {
            self.transitions.stop();
            return status.set_mix_file(None);
        }
        let wake = ctx.clone();
        self.transitions.watch(self.transitions_dir(), move || wake.request_repaint());
        if status.started(self.generation) && self.mix_from.as_ref().is_none_or(|(g, _)| *g != self.generation) {
            self.mix_from = self.current().map(|t| (self.generation, Arc::new(t.clone())));
        }
        let files = self.transitions.now();
        // (In a jam everyone hears the same.)
        if files.mixes.is_empty() || self.jam.active() || self.repeats_one() {
            return status.set_mix_file(None);
        }
        let Some((generation, from)) = self.mix_from.clone() else { return };
        let to = if generation == self.generation { self.queue.upcoming() } else { self.current() };
        let Some(to) = to.cloned() else { return status.set_mix_file(None) };
        let [from, to] = [&*from, &to].map(|song| {
            let artist = song.artists.first().map_or("", |a| a.name.as_str());
            if let Some(own) = files.own_genres(artist, &song.title) {
                return own.clone();
            }
            if crate::jam::is_video_id(&song.id) && self.genres.ask(&song.id) {
                self.backend.request(crate::backend::Req::Genres { video_id: song.id.clone() });
            }
            self.genres.get(&song.id).cloned().unwrap_or_default()
        });
        let file = files.pick(&from, &to).cloned().map(|f| {
            use crate::mixes::Style;
            // At another speed the next song's drop can't be lined up.
            if matches!(f.style, Style::Drop | Style::Cut) && generation == self.generation && !self.can_drop() {
                Arc::new(f.blended())
            } else {
                f
            }
        });
        status.set_mix_file(file);
    }

    /// Every frame: tells the remote's clients of the mix that's next, or on.
    pub(super) fn sync_mix_news(&mut self) {
        let now = Instant::now();
        if !self.remote.has_clients() {
            self.mix_news = News::default();
            return self.remote.publish_mix(None);
        }
        let playing = self.playing();
        // Stopped in the middle of one, it goes on from there.
        match (playing, self.mix_news.stopped) {
            (false, None) => self.mix_news.stopped = Some(now),
            (true, Some(at)) => {
                self.mix_news.held += now - at;
                self.mix_news.stopped = None;
            }
            _ => {}
        }
        let on = self.crossfade && self.automix && !self.jam.guest() && !self.phone_plays();
        let status = &self.audio.status;
        let waits = !status.started(self.generation);
        // The next song's on its way, or stopped at: what was said still goes, till it's here.
        if on && waits && self.buffering {
            return;
        }
        let begun = self.mix.filter(|m| on && playing && m.song == self.generation).and_then(|m| m.began.map(|at| (at, m.wait)));
        let held = if self.mix_news.of == self.generation { self.mix_news.held } else { Duration::ZERO };
        if self.mix_news.of != self.generation {
            (self.mix_news.of, self.mix_news.held) = (self.generation, Duration::ZERO);
            self.mix_news.from = self.mix_news.last.clone();
        }
        let running = begun.zip(status.mix(self.generation)).and_then(|((began, wait), mix)| {
            let start = began + wait + held;
            let song = self.playing_track()?;
            let from = self.mix_news.from.clone().unwrap_or_default();
            (now < start + mix.len).then(|| self.news(from, song, start, mix.len.as_secs_f64(), mix.swap.map(|s| s.as_secs_f64())))
        });
        let news = running.or_else(|| {
            if !on || !playing || waits {
                return None;
            }
            let next = if self.repeats_one() { self.current() } else { self.queue.upcoming() }?;
            let out = status.mix_out(self.generation)?;
            let speed = f64::from(status.speed().max(0.1));
            let secs = (out.start - status.position_smooth().as_secs_f64()) / speed;
            let from = self.playing_id()?.to_owned();
            // (Cut to, there's nothing to trade.)
            let trade = out.trade.filter(|t| t - out.start > 0.1).map(|t| (t - out.start) / speed);
            let len = if out.trade.is_some() && trade.is_none() { 1.0 } else { (out.end - out.start) / speed };
            // (Long past it, it isn't coming.)
            (secs > -2.0).then(|| self.news(from, next, now + Duration::from_secs_f64(secs.max(0.0)), len, trade))
        });
        if playing && !waits {
            self.mix_news.last = self.playing_id().map(str::to_owned);
        }
        self.remote.publish_mix(news);
    }

    fn news(&self, from: String, song: &Track, start: Instant, len: f64, swap: Option<f64>) -> crate::remote::MixNews {
        crate::remote::MixNews {
            from,
            id: song.id.clone(),
            title: song.title.clone(),
            artist: song.artist_line(),
            cover_url: crate::backend::art_url(song),
            look: self.automix_look.key(),
            start,
            len,
            swap,
        }
    }

    /// The next change in words, for Settings: when, and how.
    pub(super) fn mix_out_short(&self) -> Option<String> {
        let (start, ..) = self.mix_out(self.audio.status.duration()?.as_secs_f32())?;
        let time = self.mix_out_in(start);
        let on_beat = self.audio.status.mix_out(self.generation).is_some_and(|m| m.trade.is_some());
        Some(if on_beat { crate::tr!("ui-mix-next-beat", time = time) } else { crate::tr!("ui-mix-next-plain", time = time) })
    }

    /// How long until a mix from `start` seconds of the playing song on.
    fn mix_out_in(&self, start: f32) -> String {
        super::fmt_time((start - self.audio.status.position_smooth().as_secs_f32()).max(0.0) as u32)
    }

    /// The same in a sentence.
    pub(super) fn mix_out_words(&self) -> Option<String> {
        let total = self.audio.status.duration()?.as_secs_f32();
        let (start, ..) = self.mix_out(total)?;
        let time = self.mix_out_in(start);
        let on_beat = self.audio.status.mix_out(self.generation).is_some_and(|m| m.trade.is_some());
        let words = if on_beat { crate::tr!("settings-automix-next-beat", time = time) } else { crate::tr!("settings-automix-next-plain", time = time) };
        // And by which of the user's files, if one's for these two.
        Some(match self.audio.status.mix_file() {
            Some(file) => format!("{words} ({})", super::automix_menu::kinds(&file.name)),
            None => words,
        })
    }
}

/// While the cover dissolves: the pictures of the cover it's leaving, remembered from the
/// frames before the song changed. None when it isn't dissolving, or there's nothing to leave.
pub(super) fn leaving_cover(ui: &Ui, song: &Track, dissolving: bool) -> Option<Arc<Track>> {
    #[derive(Clone)]
    struct Seen {
        song: Arc<Track>,
        old: Option<Arc<Track>>,
    }
    let key = egui::Id::unique("mix-cover");
    let known = ui.ctx().data(|d| d.get_temp::<Seen>(key));
    let mut changed = known.is_none();
    let mut seen = known.unwrap_or_else(|| Seen { song: Arc::new(song.clone()), old: None });
    if seen.song.id != song.id {
        seen = Seen { song: Arc::new(song.clone()), old: Some(seen.song) };
        changed = true;
    }
    if !dissolving && seen.old.take().is_some() {
        changed = true;
    }
    if changed {
        ui.ctx().data_mut(|d| d.insert_temp(key, seen.clone()));
    }
    seen.old.filter(|old| !old.thumbs.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mix whose sound began `secs` ago.
    fn asked(secs: f64) -> ArtMix {
        let mut mix = ArtMix::armed(7);
        mix.began = Instant::now().checked_sub(Duration::from_secs_f64(secs));
        mix
    }

    #[test]
    fn the_clock_goes_by_the_part_the_bar_shows() {
        let near = |(a, b): (f32, f32), (c, d): (f32, f32)| (a - c).abs() < 0.01 && (b - d).abs() < 0.01;
        assert!(near(clock((72.0, 214.0), (0.0, 1.0)), (72.0, 214.0)));
        assert!(near(clock((72.0, 200.0), (0.3, 0.9)), (12.0, 120.0)));
        // Not below none, nor past the end of it.
        assert!(near(clock((10.0, 200.0), (0.3, 0.9)), (0.0, 120.0)));
        assert!(near(clock((199.0, 200.0), (0.3, 0.9)), (120.0, 120.0)));
        assert!(near(clock((0.0, 0.0), (0.0, 1.0)), (0.0, 0.0)));
    }

    #[test]
    fn the_cover_turns_over_as_the_basses_trade() {
        // A 10 s mix whose basses trade 6 s in: the cover being left is all there is till 5 s,
        // half way at 6, gone by 7.
        assert_eq!(asked(4.0).cover_progress(10.0, Some(6.0)), Some(0.0));
        let half = asked(6.0).cover_progress(10.0, Some(6.0)).unwrap();
        assert!((half - 0.5).abs() < 0.01, "{half}");
        assert_eq!(asked(7.1).cover_progress(10.0, Some(6.0)), None);
        // A trade close to the start: the turn is cut to fit, still half way at it.
        let early = asked(0.5).cover_progress(10.0, Some(0.5)).unwrap();
        assert!((early - 0.5).abs() < 0.02, "{early}");
    }

    #[test]
    fn the_glow_and_the_background_are_half_way_as_the_basses_trade() {
        let glow = |t: f64| asked(t).aura_progress(10.0, Some(6.0));
        // Brightest (half way) at the trade, 6 s into 10, not at 5.
        assert!((glow(6.0).unwrap() - 0.5).abs() < 0.01);
        assert!((glow(3.0).unwrap() - 0.25).abs() < 0.01);
        assert!((glow(8.0).unwrap() - 0.75).abs() < 0.01);
        assert_eq!(glow(10.1), None);
        // Without a trade: evenly.
        assert!((asked(5.0).aura_progress(10.0, None).unwrap() - 0.5).abs() < 0.01);
        let mut mix = asked(60.0);
        mix.started(10.0, Color32::RED);
        assert!((mix.art_progress(16.0, 10.0, Some(6.0)).unwrap() - 0.5).abs() < 1e-6);
        // From start to end, only ever forward.
        let steps: Vec<f32> = (0..=40).map(|i| warped(i as f64 / 4.0, 10.0, Some(6.0))).collect();
        assert!(steps[0] == 0.0 && steps[40] == 1.0 && steps.windows(2).all(|w| w[0] <= w[1]), "{steps:?}");
    }

    #[test]
    fn the_cover_being_left_swells_and_fades_and_the_new_one_settles_in() {
        let start = zoom(0.0);
        assert_eq!(start, Zoom { old_alpha: 1.0, old_scale: 1.0, new_alpha: 0.0, new_scale: 1.0 + ZOOM });
        let end = zoom(1.0);
        assert_eq!(end, Zoom { old_alpha: 0.0, old_scale: 1.0 + ZOOM, new_alpha: 1.0, new_scale: 1.0 });
        // Out of range is held to the ends.
        assert_eq!(zoom(-3.0), start);
        assert_eq!(zoom(9.0), end);
        // The old only fades, the new only comes up, and the two together always cover what's
        // behind them (the new over the old): the middle doesn't dip to the background.
        let steps: Vec<Zoom> = (0..=20).map(|i| zoom(i as f32 / 20.0)).collect();
        assert!(steps.windows(2).all(|w| w[0].old_alpha >= w[1].old_alpha && w[0].new_alpha <= w[1].new_alpha));
        let covered = |z: &Zoom| 1.0 - (1.0 - z.old_alpha) * (1.0 - z.new_alpha);
        assert!(steps.iter().all(|z| covered(z) > 0.95), "{:?}", steps.iter().map(covered).collect::<Vec<_>>());
    }

    #[test]
    fn the_next_cover_looks_out_and_comes_to_the_middle_as_the_old_one_slides_off() {
        // Not there, then out by a bit of its width on the right, behind the one playing.
        assert_eq!(next_spot(PEEK, 0.0, 0.0).alpha, 0.0);
        let out = next_spot(PEEK, 1.0, 0.0);
        assert!((out.right + out.scale / 2.0 - 0.5 - PEEK).abs() < 1e-6 && out.alpha == PEEK_ALPHA, "{out:?}");
        // With less room, less of it.
        let tight = next_spot(0.05, 1.0, 0.0);
        assert!((tight.right + tight.scale / 2.0 - 0.55).abs() < 1e-6, "{tight:?}");
        // The mix starts from there, the old one in its place, and ends the other way round.
        assert_eq!(old_spot(0.0), Spot { right: 0.0, scale: 1.0, alpha: 1.0, down: 0.0 });
        assert_eq!(next_spot(PEEK, 1.0, 1.0), Spot { right: 0.0, scale: 1.0, alpha: 1.0, down: 0.0 });
        assert_eq!(old_spot(1.0).alpha, 0.0);
    }

    #[test]
    fn every_look_ends_with_the_next_cover_in_the_albums_place() {
        let place = Spot { right: 0.0, down: 0.0, scale: 1.0, alpha: 1.0 };
        let room = Room { next: 0.18, over: 0.07, down: 0.1 };
        for look in MixLook::ALL {
            assert_eq!(MixLook::from_key(look.key()), look);
            let (next, old) = look.spots(room, 1.0, 1.0);
            assert_eq!(next, place, "{look:?}");
            assert_eq!(old.alpha, 0.0, "{look:?}");
            assert_eq!(look.words_ahead(1.0, 1.0), 0.0);
            // And unannounced, the album is where it always is.
            assert_eq!(look.spots(room, 0.0, 0.0).1, place, "{look:?}");
            assert_eq!(look.spots(room, 0.0, 0.0).0.alpha, 0.0, "{look:?}");
        }
        // Growing, it starts small, its left edge on the album's, clear of the album under it.
        // Room under the album or not: with little, that gets smaller, its left edge where it was.
        for down in [f32::INFINITY, GROW, 0.1, 0.0] {
            let (next, old) = MixLook::Grow.spots(Room { next: GROW, over: 0.1, down }, 1.0, 0.0);
            assert!((next.right - next.scale / 2.0 + 0.5).abs() < 1e-6 && next.scale == GROW);
            assert!((old.right - old.scale / 2.0 + 0.5).abs() < 1e-6, "{old:?}");
            assert!((old.down - old.scale / 2.0 - (next.down + next.scale / 2.0) - 0.1).abs() < 1e-5, "{next:?} {old:?}");
            assert!((old.down + old.scale / 2.0 - 0.5 - down.min(GROW)).abs() < 1e-5, "{old:?}");
        }
    }

    #[test]
    fn growing_the_two_songs_are_told_apart_all_the_way() {
        for (over, down) in [(0.1, f32::INFINITY), (0.15, 0.36), (0.05, 0.1), (0.1, 0.0)] {
            let room = Room { next: GROW, over, down };
            for i in 0..=100 {
                let p = i as f32 / 100.0;
                let (next, old) = MixLook::Grow.spots(room, 1.0, p);
                // Never one over the other while both are there.
                let clear = (old.down - old.scale / 2.0) - (next.down + next.scale / 2.0);
                assert!(old.alpha < 0.01 || clear > 0.0, "{p}: {next:?} {old:?}");
                // One of them is always named: by its cover, or under it.
                let under = if p < 0.66 { 1.0 - smooth(0.52, 0.66, p) } else { smooth(0.66, 0.8, p) };
                assert!(under.max(MixLook::Grow.words_ahead(1.0, p)) > 0.35, "{p}");
            }
        }
    }

    #[test]
    fn words_change_songs_unseen() {
        assert_eq!(words(0.0, 0.15, 0.405, 0.7), (true, 1.0));
        assert!(words(0.404, 0.15, 0.405, 0.7).0 && words(0.404, 0.15, 0.405, 0.7).1 < 0.01);
        assert_eq!(words(0.405, 0.15, 0.405, 0.7), (false, 0.0));
        assert_eq!(words(1.0, 0.15, 0.405, 0.7), (false, 1.0));
        let tail = Tail { from: 0.8, to: 0.9, color: Color32::RED, shown: 1.0, head: 0.0, drop: None, part: false, then: [(0.0, Color32::RED); THEN] };
        assert!(tail.at(0.5) == 0.0 && (tail.at(0.85) - 0.5).abs() < 1e-3 && tail.at(1.0) == 1.0);
        assert!([0.0, 0.5, 1.0].iter().all(|x| tail.plain(*x) == 1.0));
    }

    #[test]
    fn only_what_is_played_of_a_song_is_plain() {
        // A part of it, from a quarter to a half: the next song shows around where it's left.
        let part = Tail { from: 0.45, to: 0.5, color: Color32::RED, shown: 1.0, head: 0.25, drop: None, part: true, then: [(0.0, Color32::RED); THEN] };
        assert!((part.plain(0.1) - UNPLAYED).abs() < 1e-6 && part.plain(0.3) == 1.0 && (part.plain(0.9) - UNPLAYED).abs() < 1e-6);
        assert!(part.at(0.5) == 1.0 && part.at(0.6) == 0.0 && part.at(1.0) == 0.0);
        // A drop is there at once, after a build-up that's only hinted at.
        let drop = Tail { drop: Some(0.48), ..part };
        assert!(drop.at(0.4799) < BUILD_UP + 1e-3 && drop.at(0.48) == 1.0 && drop.at(0.44) == 0.0 && drop.at(0.6) == 0.0);
        // The songs after it are in the place of the rest of it, those further off paler.
        let mut full = part;
        full.then[..3].copy_from_slice(&[(0.7, Color32::RED), (0.9, Color32::GREEN), (1.0, Color32::BLUE)]);
        assert_eq!(full.later(0.45), None);
        assert_eq!(full.later(0.6), Some((Color32::RED, NEXT_UP)));
        assert_eq!(full.later(0.8), Some((Color32::GREEN, LATER)));
        assert_eq!(full.later(0.95), Some((Color32::BLUE, LATER)));
        assert_eq!(full.later(0.701), Some((Color32::GREEN, 0.0)), "the space between two");
        assert_eq!((part.later(0.6), Tail { part: false, ..full }.later(0.6)), (None, None));
        // Only what's played of it on show, that's as wide as the bar, wherever it's played.
        assert_eq!(seen(Some(part), true, 0.3), (0.25, 0.5));
        assert_eq!((seen(Some(part), true, 0.1), seen(Some(part), true, 0.8)), ((0.1, 0.5), (0.25, 0.8)));
        assert_eq!((seen(Some(part), false, 0.3), seen(None, true, 0.3)), ((0.0, 1.0), (0.0, 1.0)));
        assert_eq!(seen(Some(Tail { part: false, ..part }), true, 0.3), (0.0, 1.0));
        assert_eq!(seen(Some(Tail { to: 0.95, ..part }), true, 0.3), (0.25, 1.0));
        // Sought further on, it stays where it began; before that, it begins there.
        assert_eq!((still_from(0.45, Some(0.25), 0.45), still_from(0.1, Some(0.25), 0.1), still_from(0.25, None, 0.3)), (0.25, 0.1, 0.25));
        let line = egui::Rect::from_min_max(egui::pos2(100.0, 0.0), egui::pos2(300.0, 3.0));
        let whole = stretched(line, (0.25, 0.5));
        assert!((whole.left() + whole.width() * 0.25 - 100.0).abs() < 1e-3 && (whole.left() + whole.width() * 0.5 - 300.0).abs() < 1e-3);
        assert_eq!(stretched(line, (0.0, 1.0)), line);
        // Mixed at its end, the next one's runs on, wherever that is.
        let end = Tail { from: 0.7, to: 0.8, head: 0.0, part: false, ..part };
        assert!(end.at(1.0) == 1.0 && end.plain(1.0) == 1.0 && end.plain(0.0) == 1.0);
        // Coming up, nothing has stepped back yet.
        assert!(Tail { shown: 0.0, ..part }.plain(0.1) == 1.0);
    }

    #[test]
    fn the_glow_swells_in_the_middle_and_is_nothing_at_either_end() {
        let (_, start) = aura_state(0.0);
        let (_, end) = aura_state(1.0);
        assert!(start.abs() < 1e-6 && end.abs() < 1e-5, "{start} {end}");
        let (reach, peak) = aura_state(0.5);
        assert!((peak - AURA_PEAK).abs() < 1e-5, "{peak}");
        assert!((reach - (AURA_REACH + AURA_SWELL)).abs() < 1e-5, "{reach}");
        // Up to the middle and down after it.
        let alphas: Vec<f32> = (0..=20).map(|i| aura_state(i as f32 / 20.0).1).collect();
        assert!(alphas[..=10].windows(2).all(|w| w[0] <= w[1]) && alphas[10..].windows(2).all(|w| w[0] >= w[1]), "{alphas:?}");
    }

    #[test]
    fn the_cover_runs_from_when_the_sound_begins_even_if_no_art_comes() {
        // Asked for 3 s ago and still loading, nothing moves; it doesn't wait forever.
        let mut late = ArtMix::armed(7);
        late.armed = Instant::now().checked_sub(Duration::from_secs(3)).unwrap();
        assert_eq!(late.aura_progress(10.0, None), Some(0.0));
        late.armed = Instant::now().checked_sub(Duration::from_secs(16)).unwrap();
        assert_eq!(late.aura_progress(10.0, None), None);
        let at_start = ArtMix::armed(7).cover_progress(10.0, None).unwrap();
        assert!(at_start < 0.001, "{at_start}");
        let half = asked(5.0).cover_progress(10.0, None).unwrap();
        assert!((half - 0.5).abs() < 0.01, "{half}");
        // Over once the mix is: asked for 11 s ago, a 10 s mix is done.
        assert_eq!(asked(11.0).cover_progress(10.0, None), None);
        // Never started: the background has nothing to move.
        assert_eq!(ArtMix::armed(7).art_progress(100.0, 10.0, None), None);
    }

    #[test]
    fn nothing_moves_before_the_mix_is_heard() {
        // Started 4 s ago on a speaker that plays it 6 s later.
        let mut mix = asked(4.0);
        mix.wait = Duration::from_secs(6);
        mix.started(10.0, Color32::RED);
        assert_eq!((mix.cover_progress(10.0, None), mix.aura_progress(10.0, Some(6.0)), mix.art_progress(14.0, 10.0, Some(6.0))), (Some(0.0), Some(0.0), Some(0.0)));
        // Half way 5 s after it's heard.
        let mut mix = asked(11.0);
        mix.wait = Duration::from_secs(6);
        assert!((mix.aura_progress(10.0, None).unwrap() - 0.5).abs() < 0.01);
    }

    #[test]
    fn the_background_runs_from_when_the_new_art_is_on_show() {
        let mut mix = asked(60.0);
        mix.started(10.0, Color32::RED);
        // Starting again doesn't move it, nor the color it started from.
        mix.started(14.0, Color32::BLUE);
        assert_eq!(mix.from, Some(Color32::RED));
        assert_eq!(mix.art_progress(10.0, 10.0, None), Some(0.0));
        let half = mix.art_progress(15.0, 10.0, None).unwrap();
        assert!((half - 0.5).abs() < 1e-6, "{half}");
        let late = mix.art_progress(19.9, 10.0, None).unwrap();
        assert!(late > 0.99 && late < 1.0, "{late}");
        assert_eq!(mix.art_progress(20.0, 10.0, None), None);
        // The engine shortening the mix (a 6 s one, not Automix's longest) brings the end in.
        assert_eq!(mix.art_progress(16.1, 6.0, None), None);
    }

    #[test]
    fn the_next_songs_pictures_are_fetched_with_forty_seconds_left() {
        assert!(!ahead_due(None));
        assert!(!ahead_due(Some(Duration::from_secs(41))));
        assert!(ahead_due(Some(Duration::from_secs(40))));
        assert!(ahead_due(Some(Duration::from_secs(3))));
    }
}
