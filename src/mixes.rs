//! Transitions: text files in a folder of the user's that say how Automix goes from one kind
//! of song to another (`rap-to-edm.txt`, which the folder starts out with, tells how they're
//! written). They're read again as they change. They may well be somebody else's, so they hold
//! settings within bounds and nothing else, and one with a mistake in it is left out.
//!
//! What kind a song is comes from the filters YouTube Music has for its radio, or from
//! `genres.txt` in the same folder.

use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use crate::audio::MixWhere;

/// The files a new folder starts out with, `rap-to-edm.txt` being the one that explains them.
/// EDM to EDM has none: Automix's own settings do more for it than one file can.
const STARTERS: [(&str, &str); 20] = [
    ("anything-to-calm.txt", include_str!("mixes/anything-to-calm.txt")),
    ("anything-to-latin.txt", include_str!("mixes/anything-to-latin.txt")),
    ("anything-to-rock.txt", include_str!("mixes/anything-to-rock.txt")),
    ("calm-to-anything.txt", include_str!("mixes/calm-to-anything.txt")),
    ("calm-to-calm.txt", include_str!("mixes/calm-to-calm.txt")),
    ("edm-to-edm.txt", include_str!("mixes/edm-to-edm.txt")),
    ("edm-to-pop.txt", include_str!("mixes/edm-to-pop.txt")),
    ("edm-to-rap.txt", include_str!("mixes/edm-to-rap.txt")),
    ("latin-to-latin.txt", include_str!("mixes/latin-to-latin.txt")),
    ("latin-to-rap-and-pop.txt", include_str!("mixes/latin-to-rap-and-pop.txt")),
    ("pop-to-edm.txt", include_str!("mixes/pop-to-edm.txt")),
    ("pop-to-pop.txt", include_str!("mixes/pop-to-pop.txt")),
    ("pop-to-rap.txt", include_str!("mixes/pop-to-rap.txt")),
    ("rap-to-edm.txt", include_str!("mixes/rap-to-edm.txt")),
    ("rap-to-pop.txt", include_str!("mixes/rap-to-pop.txt")),
    ("rap-to-rap.txt", include_str!("mixes/rap-to-rap.txt")),
    ("rock-to-edm.txt", include_str!("mixes/rock-to-edm.txt")),
    ("rock-to-rap-and-pop.txt", include_str!("mixes/rock-to-rap-and-pop.txt")),
    ("rock-to-rock.txt", include_str!("mixes/rock-to-rock.txt")),
    ("techno-to-techno.txt", include_str!("mixes/techno-to-techno.txt")),
];
/// One of them, for a test: the first in this style.
#[cfg(test)]
pub fn starter(style: &str) -> Arc<Mix> {
    let (file, text) = STARTERS.iter().find(|(_, text)| text.contains(&format!("style = {style}"))).unwrap();
    Arc::new(read(file, text).unwrap().unwrap())
}

const OWN_GENRES: &str = include_str!("mixes/genres.txt");
const GENRES_FILE: &str = "genres.txt";
/// The most files read, and how big they may be.
const MOST_FILES: usize = 200;
const MOST_BYTES: u64 = 64 << 10;
/// How often the folder's looked at.
const LOOK_EVERY: Duration = Duration::from_secs(2);
/// How many songs' genres are kept.
const MOST_KNOWN: usize = 5000;

pub const LENGTHS: RangeInclusive<u32> = 4..=20;
pub const TEMPOS: RangeInclusive<u32> = 1..=12;
const BASSES: RangeInclusive<u32> = 20..=80;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    /// On the beat, the basses trading.
    Blend,
    /// The next song's drop in place of this one's.
    Drop,
    /// Hard to the next song's drop.
    Cut,
    /// A plain crossfade.
    Fade,
}

/// One of the files.
#[derive(Clone, Debug, PartialEq)]
pub struct Mix {
    pub name: String,
    from: Vec<Kind>,
    to: Vec<Kind>,
    pub style: Style,
    pub length: Option<u32>,
    pub leave: Option<MixWhere>,
    pub tempo: Option<u32>,
    /// When the basses trade, in percent of the mix.
    pub bass: Option<u32>,
}

impl Mix {
    /// The same with a plain blend, for where its drop can't be had.
    pub fn blended(&self) -> Self {
        Self { style: Style::Blend, ..self.clone() }
    }
}

/// The kinds of songs there are at the least, one to a song.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Main {
    Rap,
    Edm,
    Pop,
    Rock,
    Metal,
    Rnb,
    Latin,
    Reggae,
    Jazz,
    Classical,
    Country,
    Folk,
    Indie,
    Schlager,
    KPop,
}

/// What a file asks of a song.
#[derive(Clone, Debug, PartialEq)]
enum Kind {
    Any,
    Main(Main),
    /// One of its filters has these words.
    Fine(String),
}

impl Main {
    /// By the names a file may call it.
    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "rap" | "hip hop" | "hiphop" => Self::Rap,
            "edm" | "electronic" | "dance" | "dance & electronic" => Self::Edm,
            "pop" => Self::Pop,
            "rock" => Self::Rock,
            "metal" => Self::Metal,
            "r&b" | "rnb" | "soul" | "r&b & soul" => Self::Rnb,
            "latin" => Self::Latin,
            "reggae" => Self::Reggae,
            "jazz" => Self::Jazz,
            "classical" => Self::Classical,
            "country" => Self::Country,
            "folk" => Self::Folk,
            "indie" | "alternative" | "indie & alternative" => Self::Indie,
            "schlager" => Self::Schlager,
            "k pop" | "kpop" => Self::KPop,
            _ => return None,
        })
    }

    /// The one a filter over a song's radio belongs to ("Dirty rap", "Tech house").
    fn of(filter: &str) -> Option<Self> {
        const WORDS: [(Main, &[&str]); 15] = [
            (Main::KPop, &["k pop"]),
            (Main::Schlager, &["schlager"]),
            (Main::Latin, &["reggaeton", "latin", "hispanic", "salsa", "bachata"]),
            (Main::Reggae, &["reggae", "dancehall", "lovers rock"]),
            (Main::Rap, &["hip hop", "rap", "drill", "g funk", "grime"]),
            (Main::Edm, &["electro", "edm", "house", "techno", "trance", "dubstep", "funkstep", "drum and bass", "drum & bass", "hardstyle", "rave", "dance"]),
            (Main::Metal, &["metal"]),
            (Main::Pop, &["pop"]),
            (Main::Rock, &["rock", "punk", "grunge"]),
            (Main::Rnb, &["r&b", "soul"]),
            (Main::Jazz, &["jazz"]),
            (Main::Classical, &["classical", "orchestra"]),
            (Main::Country, &["country"]),
            (Main::Folk, &["folk"]),
            (Main::Indie, &["indie", "alternative"]),
        ];
        // (Not a genre: "Popular".)
        let filter = filter.replace("popular", "");
        WORDS.iter().find(|(_, words)| words.iter().any(|w| filter.contains(w))).map(|w| w.0)
    }

    /// The one most of a song's filters are of, the first of them where it's a tie. Rap that
    /// comes first is rap: German rap has German pop after it.
    fn most(filters: &[String]) -> Option<Self> {
        let all: Vec<Self> = filters.iter().filter_map(|f| Self::of(f)).collect();
        if all.first() == Some(&Self::Rap) {
            return Some(Self::Rap);
        }
        let count = |m: &Self| all.iter().filter(|o| *o == m).count();
        let most = all.iter().map(count).max()?;
        all.iter().find(|m| count(m) == most).copied()
    }
}

/// A genre's name as they're compared: "Hip-Hop" and "hip hop" are one.
fn plain(name: &str) -> String {
    let name = name.to_lowercase().replace(['-', '_'], " ");
    let words: Vec<&str> = name.split_whitespace().collect();
    let words = if words.len() > 1 && words.last() == Some(&"music") { &words[..words.len() - 1] } else { &words[..] };
    words.join(" ")
}

impl Kind {
    fn read(name: &str) -> Self {
        let name = plain(name);
        if name == "any" { Self::Any } else { Main::named(&name).map_or(Self::Fine(name), Self::Main) }
    }

    /// How closely it's what a song with these filters is; `None`: it isn't.
    fn fits(&self, filters: &[String]) -> Option<u32> {
        match self {
            Self::Any => Some(0),
            Self::Main(m) => (Main::most(filters) == Some(*m)).then_some(1),
            Self::Fine(words) => filters.iter().any(|f| f.contains(words)).then_some(2),
        }
    }
}

/// `key = value` lines, each with its number. A line that's neither that nor a comment is an error.
fn lines(text: &str) -> impl Iterator<Item = Result<(usize, &str, &str), String>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    text.lines().enumerate().map(|(i, l)| (i + 1, l.trim())).filter(|(_, l)| !l.is_empty() && !l.starts_with('#')).map(|(n, l)| {
        let (key, value) = l.split_once('=').ok_or_else(|| format!("line {n}: \"{}\" isn't \"key = value\"", short(l)))?;
        Ok((n, key.trim(), value.trim()))
    })
}

/// So much of it that it fits a message.
fn short(s: &str) -> String {
    let mut out: String = s.chars().filter(|c| !c.is_control()).take(40).collect();
    if s.chars().nth(40).is_some() {
        out.push('…');
    }
    out
}

/// A file named `file`; `Ok(None)` for one that's switched off.
fn read(file: &str, text: &str) -> Result<Option<Mix>, String> {
    let (mut name, mut on, mut from, mut to, mut style) = (None, true, None, None, None);
    let (mut length, mut leave, mut tempo, mut bass) = (None, None, None, None);
    let mut seen: Vec<String> = Vec::new();
    for line in lines(text) {
        let (n, key, value) = line?;
        let key = key.to_lowercase();
        if seen.contains(&key) {
            return Err(format!("line {n}: {key} is there twice"));
        }
        let word = value.to_lowercase();
        let one_of = |what: &str| format!("line {n}: {key} must be {what}, not \"{}\"", short(value));
        let number = |r: RangeInclusive<u32>| word.parse().ok().filter(|v| r.contains(v)).map(Some).ok_or_else(|| one_of(&format!("a whole number from {} to {}", r.start(), r.end())));
        let kinds = || {
            let kinds: Vec<Kind> = value.split(',').map(str::trim).filter(|k| !k.is_empty()).map(Kind::read).collect();
            if kinds.is_empty() { Err(one_of("a genre or \"any\"")) } else { Ok(Some(kinds)) }
        };
        match key.as_str() {
            "name" => name = Some(value.chars().filter(|c| !c.is_control()).take(60).collect::<String>()).filter(|n| !n.is_empty()),
            "enabled" => {
                on = match word.as_str() {
                    "yes" | "true" | "on" => true,
                    "no" | "false" | "off" => false,
                    _ => return Err(one_of("yes or no")),
                }
            }
            "from" => from = kinds()?,
            "to" => to = kinds()?,
            "style" => {
                style = Some(match word.as_str() {
                    "blend" => Style::Blend,
                    "drop" => Style::Drop,
                    "cut" => Style::Cut,
                    "fade" => Style::Fade,
                    _ => return Err(one_of("blend, drop, cut or fade")),
                })
            }
            "leave" => leave = Some(MixWhere::ALL.into_iter().find(|w| w.key() == word).ok_or_else(|| one_of("end, part or early"))?),
            "length" => length = number(LENGTHS)?,
            "tempo" => tempo = number(TEMPOS)?,
            "bass" => bass = number(BASSES)?,
            _ => return Err(format!("line {n}: there's no \"{}\"", short(&key))),
        }
        seen.push(key);
    }
    let missing = |what: &str| format!("\"{what} = …\" is missing");
    let mix = Mix {
        name: name.unwrap_or_else(|| short(file.trim_end_matches(".txt"))),
        from: from.ok_or_else(|| missing("from"))?,
        to: to.ok_or_else(|| missing("to"))?,
        style: style.ok_or_else(|| missing("style"))?,
        length,
        leave,
        tempo,
        bass,
    };
    Ok(on.then_some(mix))
}

/// `genres.txt`: genres by artist, or "artist - song", in lower case.
fn read_genres(text: &str) -> Result<HashMap<String, Vec<String>>, String> {
    let mut own = HashMap::new();
    for line in lines(text) {
        let (n, who, genres) = line?;
        let genres: Vec<String> = genres.split(',').map(plain).filter(|g| !g.is_empty()).collect();
        if who.is_empty() || genres.is_empty() {
            return Err(format!("line {n}: it needs an artist and a genre"));
        }
        own.insert(who.to_lowercase(), genres);
    }
    Ok(own)
}

/// Makes the folder, with the files it starts out with, if there's none.
pub fn make(dir: &Path) -> std::io::Result<()> {
    if dir.is_dir() {
        return Ok(());
    }
    std::fs::create_dir_all(dir)?;
    // (Notepad's line ends, on Windows.)
    let text = |t: &str| if cfg!(windows) { t.replace("\r\n", "\n").replace('\n', "\r\n") } else { t.to_owned() };
    for (file, mix) in STARTERS {
        std::fs::write(dir.join(file), text(mix))?;
    }
    std::fs::write(dir.join(GENRES_FILE), text(OWN_GENRES))
}

/// What's in the folder.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Read {
    pub mixes: Vec<Arc<Mix>>,
    own: HashMap<String, Vec<String>>,
    /// The files left out, and why.
    pub wrong: Vec<(String, String)>,
}

/// The folder's text files, and when each was changed.
fn listed(dir: &Path) -> Vec<(PathBuf, SystemTime, u64)> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut files: Vec<_> = entries
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("txt")))
        .filter_map(|e| {
            let m = e.metadata().ok().filter(|m| m.is_file())?;
            Some((e.path(), m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len()))
        })
        .collect();
    files.sort();
    files.truncate(MOST_FILES);
    files
}

fn read_all(files: &[(PathBuf, SystemTime, u64)]) -> Read {
    let mut all = Read::default();
    for (path, _, size) in files {
        let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let text = if *size > MOST_BYTES { Err("it's too big".to_owned()) } else { std::fs::read(path).map_err(|e| e.to_string()).and_then(|b| String::from_utf8(b).map_err(|_| "it isn't saved as UTF-8 text".to_owned())) };
        let done = text.and_then(|t| {
            if file.eq_ignore_ascii_case(GENRES_FILE) {
                all.own = read_genres(&t)?;
            } else if let Some(m) = read(&file, &t)? {
                all.mixes.push(Arc::new(m));
            }
            Ok(())
        });
        if let Err(why) = done {
            log::info!("automix: {file:?} is left out: {why}");
            all.wrong.push((file, why));
        }
    }
    all
}

/// The folder, kept up with as it changes by a thread of its own.
#[derive(Default)]
pub struct Folder {
    read: Arc<std::sync::Mutex<Arc<Read>>>,
    /// Whether it's being looked at.
    looks: Option<Arc<()>>,
}

impl Folder {
    /// Looks at `dir` every so often from now on, `changed` being told of anything new.
    pub fn watch(&mut self, dir: PathBuf, changed: impl Fn() + Send + 'static) {
        if self.looks.is_some() {
            return;
        }
        let alive = Arc::new(());
        let (held, read) = (Arc::downgrade(&alive), self.read.clone());
        self.looks = Some(alive);
        std::thread::spawn(move || {
            let mut known = None;
            while held.upgrade().is_some() {
                let files = listed(&dir);
                if known.as_ref() != Some(&files) {
                    *read.lock().unwrap() = Arc::new(read_all(&files));
                    known = Some(files);
                    changed();
                }
                std::thread::sleep(LOOK_EVERY);
            }
        });
    }

    pub fn stop(&mut self) {
        if self.looks.take().is_some() {
            *self.read.lock().unwrap() = Arc::default();
        }
    }

    pub fn now(&self) -> Arc<Read> {
        self.read.lock().unwrap().clone()
    }
}

impl Read {
    /// The user's own genres for a song.
    pub fn own_genres(&self, artist: &str, title: &str) -> Option<&Vec<String>> {
        if self.own.is_empty() {
            return None;
        }
        let (artist, title) = (artist.to_lowercase(), title.to_lowercase());
        self.own.get(&format!("{artist} - {title}")).or_else(|| self.own.get(&artist))
    }

    /// The file for going from a song with `from`'s genres to one with `to`'s: the one that
    /// names them most closely, by file name where that's a tie.
    pub fn pick(&self, from: &[String], to: &[String]) -> Option<&Arc<Mix>> {
        let closest = |kinds: &[Kind], genres: &[String]| kinds.iter().filter_map(|k| k.fits(genres)).max();
        let fit = self.mixes.iter().filter_map(|m| Some((closest(&m.from, from)? + closest(&m.to, to)?, m)));
        fit.reduce(|a, b| if b.0 > a.0 { b } else { a }).map(|f| f.1)
    }
}

/// Songs' genres, by id, as YouTube Music has them: asked for once each.
#[derive(Default)]
pub struct Genres {
    known: HashMap<String, Vec<String>>,
    /// Asked for, and when.
    asked: HashMap<String, Instant>,
    path: PathBuf,
}

impl Genres {
    pub fn load(dir: &Path) -> Self {
        let path = dir.join("song-genres.json");
        let known = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Self { known, asked: HashMap::new(), path }
    }

    pub fn get(&self, id: &str) -> Option<&Vec<String>> {
        self.known.get(id)
    }

    /// Whether to ask for them now: not known, nor asked for lately.
    pub fn ask(&mut self, id: &str) -> bool {
        const AGAIN: Duration = Duration::from_secs(120);
        if self.known.contains_key(id) || self.asked.get(id).is_some_and(|at| at.elapsed() < AGAIN) {
            return false;
        }
        self.asked.insert(id.to_owned(), Instant::now());
        true
    }

    /// `filters` are those over the song's radio.
    pub fn found(&mut self, id: String, filters: Vec<String>) {
        self.asked.remove(&id);
        if self.known.len() >= MOST_KNOWN {
            self.known.clear();
        }
        self.known.insert(id, filters.iter().map(|f| plain(f)).filter(|f| f != "all").collect());
        let (path, known) = (self.path.clone(), serde_json::to_vec(&self.known));
        if let Ok(known) = known
            && let Err(e) = std::fs::write(&path, known)
        {
            log::warn!("automix: genres not kept: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = include_str!("mixes/rap-to-edm.txt");

    /// `YTM_TEST_MIXES`: also a folder of the user's, for a look at it.
    #[test]
    fn the_starters_have_one_file_for_any_two_main_genres() {
        let mut all: Vec<Mix> = STARTERS.iter().map(|(file, text)| read(file, text).unwrap_or_else(|e| panic!("{file}: {e}")).unwrap()).collect();
        if let Some(dir) = std::env::var_os("YTM_TEST_MIXES") {
            let read = read_all(&listed(Path::new(&dir)));
            assert_eq!(read.wrong, []);
            assert_eq!(read.mixes.len(), all.len());
            all = read.mixes.iter().map(|m| (**m).clone()).collect();
        }
        let main = ["rap", "electronic", "pop", "rock", "metal", "r&b", "latin", "reggae", "jazz", "classical", "country", "folk", "indie", "schlager", "k pop"];
        for from in main {
            for to in main {
                let fits = |kinds: &[Kind], genre: &str| kinds.iter().any(|k| k.fits(&[genre.to_owned()]).is_some());
                let names: Vec<&str> = all.iter().filter(|m| fits(&m.from, from) && fits(&m.to, to)).map(|m| m.name.as_str()).collect();
                assert_eq!(names.len(), 1, "{from} to {to}: {names:?}");
            }
        }
    }

    fn genres(filters: &str) -> Vec<String> {
        filters.split(", ").map(plain).collect()
    }

    #[test]
    fn the_example_reads_and_says_every_key() {
        let mix = read("rap-to-edm.txt", EXAMPLE).unwrap().unwrap();
        assert_eq!((mix.name.as_str(), mix.style, mix.leave), ("Rap to EDM", Style::Cut, Some(MixWhere::Part)));
        assert_eq!((mix.from, mix.to), (vec![Kind::Main(Main::Rap)], vec![Kind::Main(Main::Edm)]));
        assert!(read_genres(OWN_GENRES).unwrap().is_empty());
        for range in [LENGTHS, TEMPOS, BASSES] {
            assert!(EXAMPLE.contains(&format!("{} to {}", range.start(), range.end())), "{range:?}");
        }
        let main = EXAMPLE.split("# Main genres:").nth(1).unwrap().split(". A song").next().unwrap().replace('#', "");
        assert!(main.split(',').all(|g| Main::named(&plain(g)).is_some()), "{main}");
        assert_eq!(main.split(',').count(), 15);
    }

    #[test]
    fn a_whole_file_reads() {
        let mix = read("x.txt", "\u{feff}from = Tech-House, any\r\nTO=techno music\r\n\r\n# no\r\nstyle = Blend\r\nlength = 16\r\nleave=early\r\ntempo = 6\r\nbass = 70\r\n").unwrap().unwrap();
        assert_eq!(mix.name, "x");
        assert_eq!(mix.from, [Kind::Fine("tech house".into()), Kind::Any]);
        assert_eq!(mix.to, [Kind::Fine("techno".into())]);
        assert_eq!((mix.style, mix.length, mix.leave, mix.tempo, mix.bass), (Style::Blend, Some(16), Some(MixWhere::Early), Some(6), Some(70)));
        assert_eq!(read("x.txt", "from=any\nto=any\nstyle=cut\nenabled=no"), Ok(None));
    }

    #[test]
    fn a_mistake_is_told_with_its_line() {
        let with = |line: &str| read("x.txt", &format!("from = rap\nto = edm\nstyle = cut\n{line}")).unwrap_err();
        assert_eq!(with("length = 90"), "line 4: length must be a whole number from 4 to 20, not \"90\"");
        assert_eq!(with("length = -5"), "line 4: length must be a whole number from 4 to 20, not \"-5\"");
        assert_eq!(with("echo = 4"), "line 4: there's no \"echo\"");
        assert_eq!(with("to = pop"), "line 4: to is there twice");
        assert_eq!(with("rm -rf"), "line 4: \"rm -rf\" isn't \"key = value\"");
        assert!(with("leave = never").contains("end, part or early"));
        assert_eq!(read("x.txt", "from = rap\nto = edm").unwrap_err(), "\"style = …\" is missing");
        assert!(read("x.txt", "from = ,\nto = edm\nstyle = cut").unwrap_err().starts_with("line 1"));
        assert!(with(&"x".repeat(5000)).len() < 200);
    }

    /// As YouTube Music had them on 28 December 2026.
    #[test]
    fn songs_are_of_the_kind_most_of_their_filters_are() {
        for (kind, filters) in [
            (Main::Rap, "All, Popular, Party, 2010s, Workout, Hip hop, Trap music, Dirty rap"),
            (Main::Rap, "Party, 2020s, Focus, German hip-hop, German Pop-Rock, German Pop"),
            (Main::Edm, "Party, Pump-up, Electronic, Trancestep, Glitch house, Big room house"),
            (Main::Edm, "Party, Electronic, Schlager music, Techno Bass, Dark house, Trancestep, Hard trance"),
            (Main::Pop, "Romance, Party, Electronic, Pop, Adult Pop"),
            (Main::Metal, "Pump-up, Rock, Metal, Synth metal, Industrial metal"),
            (Main::Rock, "Rock, Alternative, Metal, Shock rock, Loud Rock"),
            (Main::Reggae, "Chill, Reggae, 1980s, Lovers rock"),
            (Main::Latin, "Romance, Party, Reggaeton, Hispanic rhythmic"),
            (Main::Schlager, "Romance, Upbeat, Focus, Schlager music"),
            (Main::Jazz, "Party, Chill, Jazz, Focus, Jazz Noir"),
        ] {
            assert_eq!(Main::most(&genres(filters)), Some(kind), "{filters}");
        }
        assert_eq!(Main::most(&genres("All, Popular, Party, 2010s")), None);
    }

    #[test]
    fn the_file_that_names_the_genres_most_closely_wins() {
        let mix = |name: &str, from: &str, to: &str| Arc::new(read(name, &format!("from = {from}\nto = {to}\nstyle = blend")).unwrap().unwrap());
        let all = Read { mixes: vec![mix("a", "any", "edm"), mix("b", "rap", "edm"), mix("c", "trap", "techno"), mix("d", "rap", "edm")], ..Read::default() };
        let pick = |from: &str, to: &str| all.pick(&genres(from), &genres(to)).map(|m| m.name.as_str());
        assert_eq!(pick("Hip hop, Trap music", "Electronic, Industrial techno"), Some("c"));
        assert_eq!(pick("Hip hop, Trap music", "Electronic, House"), Some("b"));
        assert_eq!(pick("Pop", "Electronic, House"), Some("a"));
        assert_eq!(pick("", "Electronic"), Some("a"));
        assert_eq!(pick("Electronic", "Hip hop"), None);
    }

    #[test]
    fn the_folder_is_made_once_and_a_bad_file_doesnt_stop_the_rest() {
        let dir = std::env::temp_dir().join(format!("ytm-rs-mixes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        make(&dir).unwrap();
        std::fs::write(dir.join("bad.txt"), "style = loud").unwrap();
        std::fs::write(dir.join("binary.txt"), [0xff, 0xfe, 0]).unwrap();
        std::fs::write(dir.join("notes.md"), "not one").unwrap();
        std::fs::write(dir.join("genres.txt"), "Some One = Techno\nsome one - Slow Song = pop").unwrap();
        let all = read_all(&listed(&dir));
        assert_eq!(all.mixes.len(), STARTERS.len());
        assert_eq!(all.wrong.iter().map(|w| w.0.as_str()).collect::<Vec<_>>(), ["bad.txt", "binary.txt"]);
        assert_eq!(all.own_genres("Some One", "Slow song"), Some(&vec!["pop".to_owned()]));
        assert_eq!(all.own_genres("SOME ONE", "Another"), Some(&vec!["techno".to_owned()]));
        assert_eq!(all.own_genres("Else", "Another"), None);
        // Left as it is once it's there.
        std::fs::remove_file(dir.join("rap-to-edm.txt")).unwrap();
        make(&dir).unwrap();
        assert!(!dir.join("rap-to-edm.txt").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
