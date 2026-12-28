//! Opt-in remote control for a Stream Deck plugin or another controller on this
//! computer: a WebSocket on `127.0.0.1` only.
//!
//! Browser pages send an `Origin` header and are refused, so a site the user has open
//! can't drive the player. Any other program on this machine can. There is no auth.
//!
//! Position is whole seconds. Finer than that isn't shown on a key, and the UI would
//! push an update every frame while a song plays. A seek may include a fraction of a second.
//!
//! A client that draws the visualizer's bars asks for them with `{"cmd":"bars","value":true}`,
//! and gets them while a Cast speaker plays, as they're heard: binary frames of 25 bytes, the
//! 24 bars from low to high and how loud it is (see `heard`). `"delay"` shifts them by that
//! many ms. Everything else is text.
//!
//! With `{"cmd":"mix","value":true}` a client is told of Automix's mixes ahead of time:
//! `{"mix":{"from":…,"id":…,"title":…,"artist":…,"cover_url":…,"look":"stack","in":9.4,"len":12.0,"swap":6.1}}`,
//! `in` how many seconds from now it begins to be heard (less than 0: it's on), `swap` when in
//! it the basses trade. Said again whenever any of it changes; `{"mix":null}`: it isn't coming.
//! The bars' `"delay"` goes for `in` too.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, unbounded};
use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use serde_json::Value;
use tokio::net::TcpListener;
use tokio::sync::{oneshot, watch};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

use crate::heard::Listener;

/// `ws://127.0.0.1:26540`. Not `localhost`: that can resolve to IPv6, which isn't bound.
pub const PORT: u16 = 26540;

/// How far off a mix's times may turn out before it's said again, in seconds: before it's on,
/// and then.
const MIX_OFF: f64 = 0.25;
const MIX_OFF_ON: f64 = 0.04;

/// A mix that's coming, or on.
#[derive(Clone, Debug, PartialEq)]
pub struct MixNews {
    pub from: String,
    pub id: String,
    pub title: String,
    pub artist: String,
    pub cover_url: Option<String>,
    pub look: &'static str,
    /// When it begins to be heard,
    pub start: Instant,
    /// how long it is, and when in it the basses trade, in seconds.
    pub len: f64,
    pub swap: Option<f64>,
}

impl MixNews {
    /// Seconds till it begins.
    fn comes(&self, now: Instant) -> f64 {
        self.start.checked_duration_since(now).map_or_else(|| -(now - self.start).as_secs_f64(), |d| d.as_secs_f64())
    }

    fn over(&self, now: Instant) -> bool {
        self.comes(now) + self.len <= 0.0
    }

    /// Whether `new` says nothing worth telling after this.
    fn covers(&self, new: &Self, now: Instant) -> bool {
        let off = if new.comes(now) <= 0.0 { MIX_OFF_ON } else { MIX_OFF };
        let near = |a: f64, b: f64| (a - b).abs() <= off;
        let swaps = match (self.swap, new.swap) {
            (Some(a), Some(b)) => near(a, b),
            (a, b) => a == b,
        };
        swaps && near(self.comes(now), new.comes(now)) && near(self.len, new.len) && Self { start: new.start, len: new.len, swap: new.swap, ..self.clone() } == *new
    }

    fn json(&self, now: Instant, delay_ms: i64) -> String {
        let round = |s: f64| (s * 1000.0).round() / 1000.0;
        serde_json::json!({ "mix": {
            "from": self.from,
            "id": self.id,
            "title": self.title,
            "artist": self.artist,
            "cover_url": self.cover_url,
            "look": self.look,
            "in": round(self.comes(now) + delay_ms as f64 / 1000.0),
            "len": round(self.len),
            "swap": self.swap.map(round),
        } })
        .to_string()
    }
}

const MAX_MESSAGE: usize = 4096;

/// How often a client that asked for the bars is sent what's new.
const BARS_EVERY: Duration = Duration::from_millis(15);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RepeatMode {
    Off,
    All,
    One,
}

/// Automix off, or on: with whole songs, only a part of each (Kurzmix), dropping in place of
/// each other's drops (Drop-Mix), or both of these.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DjMode {
    Off,
    Mix,
    Short,
    Drops,
    Both,
}

impl DjMode {
    /// In the order a key goes through them.
    const ALL: [(Self, &str); 5] = [(Self::Off, "off"), (Self::Mix, "mix"), (Self::Short, "short"), (Self::Drops, "drops"), (Self::Both, "both")];

    pub fn of(on: bool, short: bool, drops: bool) -> Self {
        match (on, short, drops) {
            (false, ..) => Self::Off,
            (_, false, false) => Self::Mix,
            (_, true, false) => Self::Short,
            (_, false, true) => Self::Drops,
            (_, true, true) => Self::Both,
        }
    }

    pub fn next(self) -> Self {
        let at = Self::ALL.iter().position(|m| m.0 == self).unwrap_or(0);
        Self::ALL[(at + 1) % Self::ALL.len()].0
    }

    /// Whether only a part of each song plays, and whether they drop in place of each other.
    pub fn parts(self) -> (bool, bool) {
        (matches!(self, Self::Short | Self::Both), matches!(self, Self::Drops | Self::Both))
    }

    fn named(name: &str) -> Option<Self> {
        Self::ALL.iter().find(|m| m.1 == name).map(|m| m.0)
    }
}

/// What a client is told, as one JSON text frame, on connect and whenever it changes.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Snapshot {
    /// The playing song's video id.
    pub id: Option<String>,
    /// Where the playing song sits in the queue.
    pub index: Option<usize>,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub cover_url: Option<String>,
    pub playing: bool,
    pub liked: bool,
    pub disliked: bool,
    pub repeat: RepeatMode,
    pub shuffle: bool,
    /// How songs are mixed into each other (Settings › Automix).
    pub dj: DjMode,
    /// 0.0–1.0.
    pub volume: f32,
    pub position: u64,
    pub duration: u64,
    /// For a client's Up next list: see [`Remote::up_next`]. Shared, so the snapshot made
    /// every frame doesn't copy the rows, and comparing it with the last one is cheap.
    #[serde(serialize_with = "serialize_items")]
    pub up_next: Arc<Vec<QueueItem>>,
}

fn serialize_items<S: serde::Serializer>(items: &Arc<Vec<QueueItem>>, s: S) -> Result<S::Ok, S::Error> {
    items.as_slice().serialize(s)
}

/// How many upcoming songs a snapshot carries.
pub const UP_NEXT_SENT: usize = 50;

/// An upcoming song. `index` is its place in the queue when sent, which moves when the
/// queue changes: `{"cmd":"jump","value":index,"id":id}` plays it only while it's still there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct QueueItem {
    pub index: usize,
    pub id: String,
    pub title: String,
    pub artist: String,
    pub cover_url: Option<String>,
    /// Seconds, when known.
    pub duration: Option<u32>,
}

/// The rows for `tracks`, the first of which sits at `first` in the queue.
fn items(tracks: &[crate::model::Track], first: usize) -> Vec<QueueItem> {
    tracks
        .iter()
        .enumerate()
        .map(|(i, t)| QueueItem {
            index: first + i,
            id: t.id.clone(),
            title: t.title.clone(),
            artist: t.artist_line(),
            cover_url: crate::backend::art_url(t),
            duration: t.duration,
        })
        .collect()
}

/// The Up next rows last made, and the songs they were made from.
#[derive(Default)]
struct UpNext {
    /// Where the first of `tracks` sits in the queue.
    first: usize,
    tracks: Vec<crate::model::Track>,
    items: Arc<Vec<QueueItem>>,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            id: None,
            index: None,
            title: String::new(),
            artist: String::new(),
            album: None,
            cover_url: None,
            playing: false,
            liked: false,
            disliked: false,
            repeat: RepeatMode::Off,
            shuffle: false,
            dj: DjMode::Off,
            volume: 1.0,
            position: 0,
            duration: 0,
            up_next: Arc::default(),
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum Cmd {
    Toggle,
    Next,
    Prev,
    VolumeUp,
    VolumeDown,
    SetVolume(f32),
    /// `None` toggles the heart of what's playing.
    Like(Option<bool>),
    /// `None` toggles the thumbs-down of what's playing.
    Dislike(Option<bool>),
    /// Toggles shuffle.
    Shuffle,
    /// `None` turns Automix on or off, whichever it isn't, with what it did before.
    Automix(Option<bool>),
    /// `None` goes on to the next.
    Dj(Option<DjMode>),
    /// `None` cycles off, then all, then one.
    Repeat(Option<RepeatMode>),
    /// Play the queue's song at `index`; with `id`, only if that song is still there.
    Jump { index: usize, id: Option<String> },
    /// Seek the playing song to this far in.
    Seek(Duration),
    /// Look up the song with this video id and add it to the queue: after the one
    /// playing with `next`, else at the end.
    Enqueue { id: String, next: bool },
    /// Take the queue's song at `index` out (not the one playing); with `id`, only if
    /// that song is still there.
    Remove { index: usize, id: Option<String> },
    /// Move the queue's song at `from` so it ends up at `to`; with `id`, only if that
    /// song is still at `from`.
    Move { from: usize, to: usize, id: Option<String> },
}

pub struct Remote {
    cmds: Receiver<Cmd>,
    cmd_tx: Sender<Cmd>,
    state: watch::Sender<Snapshot>,
    mix: watch::Sender<Option<MixNews>>,
    /// Dropping it (or `stop`) ends the server thread.
    stop: Option<oneshot::Sender<()>>,
    up_next: UpNext,
    /// Clients connected now.
    clients: Arc<AtomicUsize>,
}

impl Remote {
    pub fn new() -> Self {
        let (cmd_tx, cmds) = unbounded();
        let (state, rx) = watch::channel(Snapshot::default());
        drop(rx);
        Self {
            cmds,
            cmd_tx,
            state,
            mix: watch::channel(None).0,
            stop: None,
            up_next: UpNext::default(),
            clients: Arc::default(),
        }
    }

    pub fn is_running(&self) -> bool {
        self.stop.is_some()
    }

    /// Whether a client is connected, which the position is sent to as it moves.
    pub fn has_clients(&self) -> bool {
        self.is_running() && self.clients.load(Ordering::Relaxed) > 0
    }

    /// Listen until [`Self::stop`]. A port already taken is retried; the previous
    /// thread may still be letting go of it.
    pub fn start(&mut self, wake: impl Fn() + Send + Sync + 'static) {
        if self.stop.is_some() {
            return;
        }
        let (stop_tx, stop_rx) = oneshot::channel();
        let cmd_tx = self.cmd_tx.clone();
        let state = (self.state.subscribe(), self.mix.subscribe());
        let clients = self.clients.clone();
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
        let spawned = std::thread::Builder::new()
            .name("remote".into())
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(rt) => rt,
                    Err(e) => {
                        log::warn!("remote control: {e}");
                        return;
                    }
                };
                rt.block_on(run(cmd_tx, state, wake, stop_rx, clients));
            });
        if let Err(e) = spawned {
            log::warn!("remote control: {e}");
            return;
        }
        self.stop = Some(stop_tx);
    }

    pub fn stop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }

    /// Send `snap` to every client, if it differs from the last one.
    pub fn publish(&self, snap: Snapshot) {
        self.state.send_if_modified(|cur| {
            if *cur == snap {
                false
            } else {
                *cur = snap;
                true
            }
        });
    }

    /// Tell the clients that asked of the mix that's coming, or on, if that's news to them.
    pub fn publish_mix(&self, mix: Option<MixNews>) {
        let now = Instant::now();
        self.mix.send_if_modified(|told| {
            let known = match (&*told, &mix) {
                (None, None) => true,
                // It has run its course: nothing to take back.
                (Some(old), None) => old.over(now),
                (Some(old), Some(new)) => old.covers(new, now),
                (None, Some(_)) => false,
            };
            if !known {
                *told = mix;
            }
            !known
        });
    }

    /// The songs after `current` (from the start when nothing is current), up to
    /// [`UP_NEXT_SENT`]. It doesn't wrap around when repeat is on. `index` is each song's
    /// place in the whole queue, which a jump sends back.
    ///
    /// The UI asks every frame, so the rows are made again only when those songs, or where
    /// they sit, change; otherwise it's the same `Arc`.
    pub fn up_next<'a, I>(&mut self, tracks: I, current: Option<usize>) -> Arc<Vec<QueueItem>>
    where
        I: IntoIterator<Item = &'a crate::model::Track>,
        I::IntoIter: Clone,
    {
        let first = current.map_or(0, |i| i + 1);
        let listed = tracks.into_iter().skip(first).take(UP_NEXT_SENT);
        let c = &mut self.up_next;
        if c.first != first || !listed.clone().eq(c.tracks.iter()) {
            c.tracks = listed.cloned().collect();
            c.first = first;
            // A change the rows don't show (a length, say) keeps the shared ones.
            let fresh = items(&c.tracks, first);
            if *c.items != fresh {
                c.items = Arc::new(fresh);
            }
        }
        c.items.clone()
    }

    pub fn drain(&self) -> Vec<Cmd> {
        self.cmds.try_iter().collect()
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        self.stop();
    }
}

async fn run(
    cmds: Sender<Cmd>,
    state: Published,
    wake: Arc<dyn Fn() + Send + Sync>,
    mut stop: oneshot::Receiver<()>,
    clients: Arc<AtomicUsize>,
) {
    let mut logged = false;
    loop {
        tokio::select! {
            _ = &mut stop => return,
            bound = TcpListener::bind(("127.0.0.1", PORT)) => {
                match bound {
                    Ok(listener) => {
                        log::info!("remote control on ws://127.0.0.1:{PORT}");
                        logged = false;
                        tokio::select! {
                            _ = &mut stop => return,
                            _ = accept_loop(listener, state.clone(), cmds.clone(), wake.clone(), clients.clone()) => {}
                        }
                    }
                    Err(e) => {
                        if !logged {
                            log::warn!("remote control on 127.0.0.1:{PORT}: {e}");
                            logged = true;
                        }
                        tokio::select! {
                            _ = &mut stop => return,
                            _ = tokio::time::sleep(Duration::from_millis(500)) => {}
                        }
                    }
                }
            }
        }
    }
}

fn socket_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(MAX_MESSAGE))
        .max_frame_size(Some(MAX_MESSAGE))
}

/// `Err` when the request comes from a browser (`Origin` set). The socket then answers 403.
// tungstenite's handshake callback fixes this signature, so the error can't be boxed.
#[allow(clippy::result_large_err)]
fn reject_browser_origin(request: &Request, response: Response) -> Result<Response, ErrorResponse> {
    if request.headers().contains_key(http::header::ORIGIN) {
        return Err(http::Response::builder()
            .status(http::StatusCode::FORBIDDEN)
            .body(Some("browser origins are not allowed".into()))
            .expect("403 response"));
    }
    Ok(response)
}

/// What's published: how the player is, and its next mix.
type Published = (watch::Receiver<Snapshot>, watch::Receiver<Option<MixNews>>);

async fn accept_loop(
    listener: TcpListener,
    state: Published,
    cmds: Sender<Cmd>,
    wake: Arc<dyn Fn() + Send + Sync>,
    clients: Arc<AtomicUsize>,
) {
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            return;
        };
        let state = state.clone();
        let cmds = cmds.clone();
        let wake = wake.clone();
        let client = Client::new(clients.clone());
        tokio::spawn(async move {
            // The UI moves the position on for the client: wake it to start doing so.
            wake();
            if let Err(e) = handle(stream, state, cmds, wake).await {
                log::debug!("remote client: {e}");
            }
            drop(client);
        });
    }
}

/// Counts a connection for as long as it's held, ended or dropped with its server.
struct Client(Arc<AtomicUsize>);

impl Client {
    fn new(count: Arc<AtomicUsize>) -> Self {
        count.fetch_add(1, Ordering::Relaxed);
        Self(count)
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

async fn handle(
    stream: tokio::net::TcpStream,
    (mut state, mut mix): Published,
    cmds: Sender<Cmd>,
    wake: Arc<dyn Fn() + Send + Sync>,
) -> Result<(), tokio_tungstenite::tungstenite::Error> {
    // The bars are small and many: held back to be sent together, they'd come in fits.
    let _ = stream.set_nodelay(true);
    let ws = tokio_tungstenite::accept_hdr_async_with_config(
        stream,
        reject_browser_origin,
        Some(socket_config()),
    )
    .await?;
    let (mut write, mut read) = ws.split();
    let mut bars: Option<Listener> = None;
    // Whether it's told of the mixes, and how much later than they're heard it wants all that.
    let (mut mixes, mut delay) = (false, 0);
    let mut due = tokio::time::interval(BARS_EVERY);
    due.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let snap = state.borrow_and_update().clone();
    write.send(Message::text(snapshot_json(&snap))).await?;
    loop {
        tokio::select! {
            changed = state.changed() => {
                if changed.is_err() {
                    return Ok(());
                }
                let snap = state.borrow_and_update().clone();
                write.send(Message::text(snapshot_json(&snap))).await?;
            }
            changed = mix.changed(), if mixes => {
                if changed.is_err() {
                    return Ok(());
                }
                let news = mix.borrow_and_update().clone();
                write.send(Message::text(news.map_or_else(|| NO_MIX.to_owned(), |m| m.json(Instant::now(), delay)))).await?;
            }
            _ = due.tick(), if bars.is_some() => {
                if let Some(frame) = bars.as_mut().and_then(|b| b.next(std::time::Instant::now())) {
                    write.send(Message::binary(frame.to_vec())).await?;
                }
            }
            msg = read.next() => {
                match msg {
                    Some(Ok(Message::Text(text))) => {
                        if let Some(asked) = asks_for_bars(&text) {
                            bars = asked.map(Listener::new);
                            let before = delay;
                            delay = asked.unwrap_or(delay);
                            if !mixes || before == delay {
                                continue;
                            }
                        } else if let Some(asked) = asks_for_mixes(&text) {
                            mixes = asked;
                            if !mixes {
                                continue;
                            }
                        } else {
                            match parse_cmd(&text) {
                                Some(cmd) => {
                                    let _ = cmds.send(cmd);
                                    wake();
                                }
                                None => log::debug!("remote: ignored {}", preview(&text)),
                            }
                            continue;
                        }
                        // As it is now, if one's coming or on.
                        let news = mix.borrow_and_update().clone();
                        if let Some(m) = news.filter(|m| !m.over(Instant::now())) {
                            write.send(Message::text(m.json(Instant::now(), delay))).await?;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => return Ok(()),
                    Some(Ok(_)) => {}
                    Some(Err(e)) => return Err(e),
                }
            }
        }
    }
}

/// Whether the frame asks for the bars, shifted by so many ms, or for no more of them
/// (`Some(None)`). `None`: it's about something else.
fn asks_for_bars(text: &str) -> Option<Option<i64>> {
    let v: Value = serde_json::from_str(text).ok()?;
    if v.get("cmd")?.as_str()? != "bars" {
        return None;
    }
    let delay = v.get("delay").and_then(Value::as_i64).unwrap_or(0);
    v.get("value")?.as_bool().map(|on| on.then_some(delay))
}

/// Whether the frame asks to be told of the mixes, or not to be any more.
fn asks_for_mixes(text: &str) -> Option<bool> {
    let v: Value = serde_json::from_str(text).ok()?;
    if v.get("cmd")?.as_str()? != "mix" { None } else { v.get("value")?.as_bool() }
}

const NO_MIX: &str = r#"{"mix":null}"#;

fn snapshot_json(snap: &Snapshot) -> String {
    serde_json::to_string(snap).unwrap_or_else(|_| "{}".into())
}

fn preview(text: &str) -> String {
    let mut s: String = text.chars().take(80).collect();
    if text.chars().nth(80).is_some() {
        s.push('…');
    }
    s
}

/// A YouTube video id: 11 of `A-Z a-z 0-9 - _`.
fn video_id(v: &Value) -> Option<String> {
    let id = v.as_str()?;
    (id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')).then(|| id.to_owned())
}

/// `None` for a frame that isn't a command. The connection stays up.
fn parse_cmd(text: &str) -> Option<Cmd> {
    let v: Value = serde_json::from_str(text).ok()?;
    let cmd = v.get("cmd")?.as_str()?;
    let value = v.get("value");
    Some(match cmd {
        "toggle" => Cmd::Toggle,
        "next" => Cmd::Next,
        "prev" => Cmd::Prev,
        "volume_up" => Cmd::VolumeUp,
        "volume_down" => Cmd::VolumeDown,
        "set_volume" => {
            let n = value?.as_f64()?;
            if !n.is_finite() {
                return None;
            }
            Cmd::SetVolume(n as f32)
        }
        "like" => Cmd::Like(match value {
            None => None,
            Some(v) => Some(v.as_bool()?),
        }),
        "dislike" => Cmd::Dislike(match value {
            None => None,
            Some(v) => Some(v.as_bool()?),
        }),
        "shuffle" => Cmd::Shuffle,
        "automix" => Cmd::Automix(match value {
            None => None,
            Some(v) => Some(v.as_bool()?),
        }),
        "dj" => Cmd::Dj(match value {
            None => None,
            Some(v) => Some(DjMode::named(v.as_str()?)?),
        }),
        "repeat" => Cmd::Repeat(match value {
            None => None,
            Some(v) => Some(match v.as_str()? {
                "off" => RepeatMode::Off,
                "all" => RepeatMode::All,
                "one" => RepeatMode::One,
                _ => return None,
            }),
        }),
        "jump" => Cmd::Jump {
            index: usize::try_from(value?.as_u64()?).ok()?,
            id: match v.get("id") {
                None => None,
                Some(id) => Some(id.as_str()?.to_owned()),
            },
        },
        // Not `from_secs_f64`: it panics on a negative, endless or too large number.
        "seek" => Cmd::Seek(Duration::try_from_secs_f64(value?.as_f64()?).ok()?),
        "enqueue" => Cmd::Enqueue {
            id: video_id(value?)?,
            next: match v.get("next") {
                None => false,
                Some(n) => n.as_bool()?,
            },
        },
        "remove" => Cmd::Remove {
            index: usize::try_from(value?.as_u64()?).ok()?,
            id: match v.get("id") {
                None => None,
                Some(id) => Some(id.as_str()?.to_owned()),
            },
        },
        "move" => Cmd::Move {
            from: usize::try_from(value?.as_u64()?).ok()?,
            to: usize::try_from(v.get("to")?.as_u64()?).ok()?,
            id: match v.get("id") {
                None => None,
                Some(id) => Some(id.as_str()?.to_owned()),
            },
        },
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_parse() {
        assert_eq!(parse_cmd(r#"{"cmd":"toggle"}"#), Some(Cmd::Toggle));
        assert_eq!(parse_cmd(r#"{"cmd":"next"}"#), Some(Cmd::Next));
        assert_eq!(parse_cmd(r#"{"cmd":"prev"}"#), Some(Cmd::Prev));
        assert_eq!(parse_cmd(r#"{"cmd":"jump","value":7}"#), Some(Cmd::Jump { index: 7, id: None }));
        assert_eq!(
            parse_cmd(r#"{"cmd":"jump","value":7,"id":"abc"}"#),
            Some(Cmd::Jump { index: 7, id: Some("abc".into()) })
        );
        assert_eq!(parse_cmd(r#"{"cmd":"seek","value":42.5}"#), Some(Cmd::Seek(Duration::from_millis(42_500))));
        assert_eq!(
            parse_cmd(r#"{"cmd":"enqueue","value":"dQw4w9WgXcQ"}"#),
            Some(Cmd::Enqueue { id: "dQw4w9WgXcQ".into(), next: false })
        );
        assert_eq!(
            parse_cmd(r#"{"cmd":"enqueue","value":"dQw4w9WgXcQ","next":true}"#),
            Some(Cmd::Enqueue { id: "dQw4w9WgXcQ".into(), next: true })
        );
        assert_eq!(parse_cmd(r#"{"cmd":"enqueue","value":"not an id!"}"#), None);
        assert_eq!(parse_cmd(r#"{"cmd":"enqueue"}"#), None);
        assert_eq!(
            parse_cmd(r#"{"cmd":"remove","value":4,"id":"abc"}"#),
            Some(Cmd::Remove { index: 4, id: Some("abc".into()) })
        );
        assert_eq!(
            parse_cmd(r#"{"cmd":"move","value":5,"to":2}"#),
            Some(Cmd::Move { from: 5, to: 2, id: None })
        );
        assert_eq!(parse_cmd(r#"{"cmd":"move","value":5}"#), None);
        // Not a place in the queue, an id that isn't text, or Next that isn't true or false.
        assert_eq!(parse_cmd(r#"{"cmd":"remove","value":-1}"#), None);
        assert_eq!(parse_cmd(r#"{"cmd":"remove","value":1.5}"#), None);
        assert_eq!(parse_cmd(r#"{"cmd":"remove","value":"3"}"#), None);
        assert_eq!(parse_cmd(r#"{"cmd":"remove","value":4,"id":7}"#), None);
        assert_eq!(parse_cmd(r#"{"cmd":"move","value":1,"to":-2}"#), None);
        assert_eq!(parse_cmd(r#"{"cmd":"move","value":1,"to":2,"id":null}"#), None);
        assert_eq!(parse_cmd(r#"{"cmd":"enqueue","value":"dQw4w9WgXcQ","next":"yes"}"#), None);
        assert_eq!(parse_cmd(r#"{"cmd":"enqueue","value":"dQw4w9WgXcQQ"}"#), None);
        assert_eq!(parse_cmd(r#"{"cmd":"enqueue","value":"dQw4w9WgXc/"}"#), None);
        assert_eq!(parse_cmd(r#"{"cmd":"enqueue","value":42}"#), None);
        assert_eq!(parse_cmd(r#"{"cmd":"volume_up"}"#), Some(Cmd::VolumeUp));
        assert_eq!(parse_cmd(r#"{"cmd":"volume_down"}"#), Some(Cmd::VolumeDown));
        assert_eq!(
            parse_cmd(r#"{"cmd":"set_volume","value":0.5}"#),
            Some(Cmd::SetVolume(0.5))
        );
        assert_eq!(parse_cmd(r#"{"cmd":"like"}"#), Some(Cmd::Like(None)));
        assert_eq!(
            parse_cmd(r#"{"cmd":"like","value":false}"#),
            Some(Cmd::Like(Some(false)))
        );
        assert_eq!(parse_cmd(r#"{"cmd":"dislike"}"#), Some(Cmd::Dislike(None)));
        assert_eq!(
            parse_cmd(r#"{"cmd":"dislike","value":false}"#),
            Some(Cmd::Dislike(Some(false)))
        );
        assert_eq!(parse_cmd(r#"{"cmd":"shuffle"}"#), Some(Cmd::Shuffle));
        assert_eq!(parse_cmd(r#"{"cmd":"dj"}"#), Some(Cmd::Dj(None)));
        assert_eq!(parse_cmd(r#"{"cmd":"dj","value":"loud"}"#), None);
        for (mode, name) in DjMode::ALL {
            assert_eq!(parse_cmd(&format!(r#"{{"cmd":"dj","value":"{name}"}}"#)), Some(Cmd::Dj(Some(mode))));
            assert_eq!(serde_json::to_value(mode).unwrap(), name);
            let (short, drops) = mode.parts();
            assert_eq!(DjMode::of(mode != DjMode::Off, short, drops), mode);
        }
        assert_eq!((DjMode::Off.next(), DjMode::Both.next()), (DjMode::Mix, DjMode::Off));
        assert_eq!(parse_cmd(r#"{"cmd":"automix"}"#), Some(Cmd::Automix(None)));
        assert_eq!(parse_cmd(r#"{"cmd":"automix","value":true}"#), Some(Cmd::Automix(Some(true))));
        assert_eq!(parse_cmd(r#"{"cmd":"automix","value":"on"}"#), None);
        assert_eq!(parse_cmd(r#"{"cmd":"repeat"}"#), Some(Cmd::Repeat(None)));
        assert_eq!(
            parse_cmd(r#"{"cmd":"repeat","value":"one"}"#),
            Some(Cmd::Repeat(Some(RepeatMode::One)))
        );
    }

    #[test]
    fn junk_is_not_a_command() {
        for bad in [
            "",
            "nope",
            "{}",
            r#"{"cmd":"fly"}"#,
            r#"{"cmd":"like","value":"yes"}"#,
            r#"{"cmd":"dislike","value":"no"}"#,
            r#"{"cmd":"set_volume"}"#,
            r#"{"cmd":"repeat","value":"two"}"#,
            r#"{"cmd":"jump"}"#,
            r#"{"cmd":"jump","value":-1}"#,
            r#"{"cmd":"jump","value":1,"id":5}"#,
            r#"{"cmd":"seek"}"#,
            r#"{"cmd":"seek","value":-3}"#,
            r#"{"cmd":"seek","value":1e300}"#,
        ] {
            assert_eq!(parse_cmd(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_browser_origin_is_refused_and_a_plain_client_is_not() {
        let browser = http::Request::builder()
            .uri("/")
            .header(http::header::ORIGIN, "https://evil.test")
            .body(())
            .unwrap();
        let plain = http::Request::builder().uri("/").body(()).unwrap();
        let response = || http::Response::builder().status(101).body(()).unwrap();
        let refused = reject_browser_origin(&browser, response()).unwrap_err();
        assert_eq!(refused.status(), http::StatusCode::FORBIDDEN);
        assert!(reject_browser_origin(&plain, response()).is_ok());
    }

    fn tracks(n: usize) -> Vec<crate::model::Track> {
        (0..n).map(|i| crate::model::Track { id: format!("t{i}"), title: format!("Song {i}"), ..Default::default() }).collect()
    }

    #[test]
    fn up_next_starts_after_the_current_song_with_queue_indexes() {
        let tracks = tracks(60);
        let mut remote = Remote::new();
        let ids = |items: Arc<Vec<QueueItem>>| items.iter().map(|q| (q.index, q.id.clone())).collect::<Vec<_>>();
        assert_eq!(ids(remote.up_next(&tracks[..5], Some(2))), [(3, "t3".to_owned()), (4, "t4".to_owned())]);
        assert_eq!(ids(remote.up_next(&tracks[..2], None)), [(0, "t0".to_owned()), (1, "t1".to_owned())]);
        assert!(remote.up_next(&tracks[..5], Some(4)).is_empty());
        let long = remote.up_next(&tracks, Some(0));
        assert_eq!(long.len(), UP_NEXT_SENT);
        assert_eq!((long[0].index, long[UP_NEXT_SENT - 1].index), (1, UP_NEXT_SENT));
    }

    #[test]
    fn up_next_is_made_again_only_when_its_songs_change() {
        let mut tracks = tracks(80);
        let mut remote = Remote::new();
        let first = remote.up_next(&tracks, Some(3));
        // Asked again with nothing changed: the same rows, not new ones.
        assert!(Arc::ptr_eq(&first, &remote.up_next(&tracks, Some(3))));
        // Nor does a change past the listed songs make new ones.
        tracks[70].title = "Changed far away".into();
        assert!(Arc::ptr_eq(&first, &remote.up_next(&tracks, Some(3))));
        // Nor a change to a listed song the rows don't show.
        tracks[10].plays = Some(200);
        assert!(Arc::ptr_eq(&first, &remote.up_next(&tracks, Some(3))));
        // A listed song's title, the next song playing, or songs moving do.
        tracks[10].title = "Renamed".into();
        let renamed = remote.up_next(&tracks, Some(3));
        assert!(!Arc::ptr_eq(&first, &renamed));
        assert_eq!(renamed[6].title, "Renamed");
        assert_eq!(remote.up_next(&tracks, Some(4))[0].index, 5);
        tracks.swap(5, 6);
        let swapped = remote.up_next(&tracks, Some(4));
        assert_eq!((swapped[0].id.as_str(), swapped[0].index), ("t6", 5));
        // A snapshot holding the same rows compares equal, so nothing is sent again.
        let snap = |up_next| Snapshot { up_next, ..Snapshot::default() };
        assert_eq!(snap(swapped.clone()), snap(remote.up_next(&tracks, Some(4))));
    }

    #[test]
    fn snapshot_json_uses_the_wire_names() {
        let snap = Snapshot {
            title: "Song".into(),
            artist: "Artist".into(),
            playing: true,
            up_next: Arc::new(vec![QueueItem { index: 3, id: "abc".into(), title: "Next".into(), artist: "B".into(), cover_url: None, duration: None }]),
            ..Snapshot::default()
        };
        let v: Value = serde_json::from_str(&snapshot_json(&snap)).unwrap();
        assert_eq!(v["up_next"][0]["index"], 3);
        assert_eq!(v["up_next"][0]["id"], "abc");
        assert_eq!(v["up_next"][0]["title"], "Next");
        assert!(v["up_next"][0]["cover_url"].is_null());
        assert_eq!(v["title"], "Song");
        assert_eq!(v["playing"], true);
        assert_eq!(v["liked"], false);
        assert_eq!(v["disliked"], false);
        assert_eq!(v["repeat"], "off");
        assert_eq!(v["shuffle"], false);
        assert_eq!(v["dj"], "off");
        assert!(v["album"].is_null());
    }

    #[tokio::test]
    async fn a_browser_handshake_is_refused_on_the_socket() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (_tx, rx) = watch::channel(Snapshot::default());
        let (cmd_tx, _cmd_rx) = unbounded();
        tokio::spawn(accept_loop(listener, (rx, watch::channel(None).1), cmd_tx, Arc::new(|| {}), Arc::default()));

        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        stream
            .write_all(
                b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\nOrigin: https://evil.test\r\n\r\n",
            )
            .await
            .unwrap();
        let mut buf = [0u8; 128];
        let n = stream.read(&mut buf).await.unwrap();
        let head = String::from_utf8_lossy(&buf[..n]);
        assert!(head.starts_with("HTTP/1.1 403"), "{head}");
    }

    #[tokio::test]
    async fn a_client_gets_the_state_and_its_command_is_queued() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = watch::channel(Snapshot {
            title: "Song".into(),
            ..Snapshot::default()
        });
        let (cmd_tx, cmd_rx) = unbounded();
        tokio::spawn(accept_loop(listener, (rx, watch::channel(None).1), cmd_tx, Arc::new(|| {}), Arc::default()));

        let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}"))
            .await
            .unwrap();
        let msg = ws.next().await.unwrap().unwrap();
        let Message::Text(text) = msg else {
            panic!("expected text, got {msg:?}")
        };
        assert!(text.contains("\"title\":\"Song\""), "{text}");
        ws.send(Message::text(r#"{"cmd":"next"}"#)).await.unwrap();
        let cmd = tokio::task::spawn_blocking(move || cmd_rx.recv_timeout(Duration::from_secs(2)))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(cmd, Cmd::Next);
        drop(tx);
    }

    #[tokio::test]
    async fn a_client_that_asks_is_told_of_the_mixes() {
        let remote = Remote::new();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(accept_loop(listener, (remote.state.subscribe(), remote.mix.subscribe()), unbounded().0, Arc::new(|| {}), Arc::default()));
        let (mut asks, _) = tokio_tungstenite::connect_async(format!("ws://{addr}")).await.unwrap();
        let (mut other, _) = tokio_tungstenite::connect_async(format!("ws://{addr}")).await.unwrap();
        assert!(asks.next().await.unwrap().unwrap().is_text() && other.next().await.unwrap().unwrap().is_text());
        let start = Instant::now() + Duration::from_secs(20);
        let mix = MixNews { from: "a".into(), id: "b".into(), title: "B".into(), artist: "C".into(), cover_url: None, look: "stack", start, len: 12.0, swap: Some(6.0) };
        // Known before it asked: told right away, and only it.
        remote.publish_mix(Some(mix.clone()));
        asks.send(Message::text(r#"{"cmd":"mix","value":true}"#)).await.unwrap();
        async fn next<S: StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin>(ws: &mut S) -> Option<String> {
            Some(tokio::time::timeout(Duration::from_millis(300), ws.next()).await.ok()??.ok()?.to_text().ok()?.to_owned())
        }
        let got = next(&mut asks).await.unwrap();
        assert!(got.starts_with(r#"{"mix":{"#), "{got}");
        let v: Value = serde_json::from_str(&got).unwrap();
        let comes = v["mix"]["in"].as_f64().unwrap();
        assert!((19.0..=20.0).contains(&comes) && v["mix"]["swap"] == 6.0 && v["mix"]["cover_url"].is_null(), "{got}");
        // About the same is no news; another length is.
        remote.publish_mix(Some(MixNews { start: start + Duration::from_millis(100), ..mix.clone() }));
        assert_eq!(next(&mut asks).await, None);
        remote.publish_mix(Some(MixNews { len: 8.0, ..mix.clone() }));
        assert!(next(&mut asks).await.unwrap().contains(r#""len":8.0"#));
        // The bars' delay goes for it too.
        asks.send(Message::text(r#"{"cmd":"bars","value":true,"delay":-1500}"#)).await.unwrap();
        let v: Value = serde_json::from_str(&next(&mut asks).await.unwrap()).unwrap();
        assert!(v["mix"]["in"].as_f64().unwrap() < comes - 1.4, "{v}");
        remote.publish_mix(None);
        assert_eq!(next(&mut asks).await.as_deref(), Some(NO_MIX));
        // One that's over needs no taking back.
        let past = Instant::now().checked_sub(Duration::from_secs(13)).unwrap();
        remote.publish_mix(Some(MixNews { start: past, ..mix }));
        assert!(next(&mut asks).await.unwrap().contains(r#""in":-1"#));
        remote.publish_mix(None);
        assert_eq!(next(&mut asks).await, None);
        assert_eq!(next(&mut other).await, None);
    }

    #[tokio::test]
    async fn only_a_client_that_asks_gets_the_bars() {
        let _one = crate::heard::TESTING.lock().await;
        assert_eq!(asks_for_bars(r#"{"cmd":"bars","value":true}"#), Some(Some(0)));
        assert_eq!(asks_for_bars(r#"{"cmd":"bars","value":true,"delay":-120}"#), Some(Some(-120)));
        assert_eq!(asks_for_bars(r#"{"cmd":"bars","value":false}"#), Some(None));
        assert_eq!(asks_for_bars(r#"{"cmd":"next"}"#), None);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (_tx, rx) = watch::channel(Snapshot::default());
        tokio::spawn(accept_loop(listener, (rx, watch::channel(None).1), unbounded().0, Arc::new(|| {}), Arc::default()));
        let (mut asks, _) = tokio_tungstenite::connect_async(format!("ws://{addr}")).await.unwrap();
        let (mut other, _) = tokio_tungstenite::connect_async(format!("ws://{addr}")).await.unwrap();
        assert!(asks.next().await.unwrap().unwrap().is_text() && other.next().await.unwrap().unwrap().is_text());
        asks.send(Message::text(r#"{"cmd":"bars","value":true}"#)).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        let mut tap = crate::heard::Tap::new(44_100);
        let now = std::time::Instant::now();
        for n in 0..22_050u32 {
            tap.push([0, 40, 0, 40], || now + Duration::from_secs_f32(n as f32 / 44_100.0));
        }
        let got = tokio::time::timeout(Duration::from_secs(2), asks.next()).await.unwrap().unwrap().unwrap();
        assert!(got.is_binary() && got.len() == 25, "{got:?}");
        assert!(tokio::time::timeout(Duration::from_millis(200), other.next()).await.is_err());
        asks.send(Message::text(r#"{"cmd":"bars","value":false}"#)).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        while let Ok(Some(Ok(_))) = tokio::time::timeout(Duration::from_millis(100), asks.next()).await {}
        assert!(tokio::time::timeout(Duration::from_millis(200), asks.next()).await.is_err());
    }
}
