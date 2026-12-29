# Aeri Automix

**[Aeri](https://github.com/grapedjuice/aeri) with a DJ built in.** Songs run into each other on the beat, enter at their drop, or play only their best part.

This is an unofficial version of Aeri, the fast native desktop app for YouTube Music. Apart from the points under [What's different](#whats-different-from-the-official-aeri), everything official Aeri 0.5.1 does is here too.

**More for Aeri**, click to open:

<details>
<summary><b>Aeri Wallpaper</b>: the song's colours on your desktop</summary>

<a href="https://github.com/dominikca32-maker/aeri-wallpaper"><img src="docs/wallpaper.gif" alt="The desktop background and its cover change to the next song during a mix" width="100%"></a>

The cover's colours and bars that move to the music, behind your desktop icons. It goes along with each mix. **[Go to Aeri Wallpaper](https://github.com/dominikca32-maker/aeri-wallpaper)**

</details>

<details>
<summary><b>Aeri Room Ambience</b>: the song's colours on your lamps</summary>

<a href="https://github.com/dominikca32-maker/aeri-room-ambience"><img src="docs/room-ambience.gif" alt="Drawing of a room: wall panels, a light strip and a floor lamp glide to the next song's colours" width="100%"></a>

Your lamps take on the colours of the cover: Home Assistant, Nanoleaf and Magic Home. **[Go to Aeri Room Ambience](https://github.com/dominikca32-maker/aeri-room-ambience)**

</details>

<details>
<summary><b>Aeri All-in-One</b>: all three in one download</summary>

<a href="https://github.com/dominikca32-maker/aeri-all-in-one"><img src="docs/all-in-one.gif" alt="Drawn scene: player, desktop and lamps change to the next song's colours together" width="100%"></a>

This player, the wallpaper and the lamps in one ZIP. **[Go to Aeri All-in-One](https://github.com/dominikca32-maker/aeri-all-in-one)**

</details>

<p align="center">
  <img src="docs/transition.webp" alt="Two songs being mixed: the next cover moves out from behind the album to the front while background, visualizer and seek bar turn from blue to green" width="100%">
</p>

## Get this look

A fresh Aeri has the visualizer and the waveform bar switched off. For the look in the pictures here, set these:

| Where | Setting | Value |
| --- | --- | --- |
| Settings › Appearance › Layout | Waveform seek bar | on |
| Settings › Appearance › Background | Background speed | 125% |
| Settings › Appearance › Background | Background brightness | 110% |
| Settings › Appearance › Background | Visualizer | on |
| Settings › Automix | Turn on Automix | on |
| Settings › Automix › Transition | Length of a mix | 12 s |
| Settings › Automix › Display | Transition display | Stacked covers |

Everything else can stay as it is. In Now playing, close the lyrics so that only the cover is there.

**Shorter:** download [`look-from-the-gifs.json`](https://github.com/dominikca32-maker/aeri-automix/releases/latest/download/look-from-the-gifs.json) and pick it under **Settings › Advanced › Settings file › Import…**. It sets all of this, Aeri restarts, and your other settings stay.

## What it adds

- **Automix** mixes each song into the next like a DJ. Both play on the same beat, the next song a little faster or slower if need be, then the basses trade. Songs that don't fit get a short crossfade.
- **Come in at the high point** brings the next song in right where its bass hits. Made for techno, house and EDM. On *Auto*, only when it suits both songs.
- **Short mix** cuts every song down to its best part. You set how long that is, up to 4 minutes or as a percentage of the song.
- **Play in full** lets the current song run to the end, for the one you don't want cut.
- **Mix now** starts the transition right away. Songs you click can be mixed in too, instead of starting at once.
- **Transitions by genre:** 20 small text files say how one genre goes into another, such as rap to EDM. You can change them and add your own.
- **Transitions you can see:** the covers, the background and the seek bar change over together with the music.

## See it mix

Pick the look you like under **Settings › Automix › Transition display**, or switch it off.

| Stacked covers | Small to big | Just a line |
| :---: | :---: | :---: |
| ![The next cover peeks out behind the album and moves to the front](docs/stacked-covers.gif) | ![The small next cover grows into the new album](docs/small-to-big.gif) | ![One line names the next song, then the covers fade in place](docs/just-a-line.gif) |

**The whole window**, during a mix with queue and Automix menu open, and with just the cover and the visualizer:

<p align="center">
  <img src="docs/transition-app.gif" alt="Aeri Automix in a tall window: cover, colours, visualizer and seek bar change from one song to the next" width="387">
  <img src="docs/now-playing.png" alt="Aeri Automix with the queue closed: a large cover, the visualizer and the seek bar in the colours of the song" width="387">
</p>

**In the seek bar**, the old song's bars run out and the next song's grow in, in their own colour:

![The seek bar during a transition](docs/seek-bar.webp)

**The Automix menu** sits right above the player bar. You choose what it shows.

| Menu | All options open | Mini player |
| :---: | :---: | :---: |
| ![The Automix menu](docs/menu.png) | ![The Automix menu with all options](docs/menu-all.png) | ![Automix in the mini player](docs/mini-player.png) |

<details>
<summary><b>More pictures: settings and the other seek bar</b></summary>

![Automix settings](docs/settings.png)

The seek bar has a second look. With **Only the played part in the seek bar** switched off, it shows the whole song, and the next songs line up behind it:

![The seek bar with the next songs in their own colours](docs/seek-bar-queue.gif)

</details>

## Start

1. Download `aeri-automix.exe` from [Releases](https://github.com/dominikca32-maker/aeri-automix/releases).
2. Put it in a folder of its own and start it. The app is not signed, so Windows may warn about it the first time. Close the official Aeri before: both use the same settings and sign-in.
3. Click the disc symbol in the player bar and switch on **Automix**.

**Songs play for only about a minute?** That is **Short mix**. It comes on together with Automix and is set to 60 seconds. Switch it off in the same menu to hear songs in full.

All options are in **Settings › Automix**, and you choose which of them show up in the menu.

Only Windows is built and tested here. Official Aeri also runs on macOS and Linux.

## Your own transitions

**Settings › Automix › Your own transitions** opens a folder of text files. The 20 files are put there when you open it for the first time, and count from then on. Each file is one transition:

```ini
name = Rap to EDM
from = rap
to = edm
style = cut
leave = part
```

`style` is `blend` (on the beat), `drop` (one drop replaces the other), `cut` (a hard change at the drop) or `fade` (a plain crossfade). Aeri reads the files again as soon as you save.

`rap-to-edm.txt` explains every option. It also has a text to paste into an AI, which then writes a transition from your description.

Genres come from YouTube Music. If one is wrong, put your own in `genres.txt`.

## How well does it mix?

It depends on the playlist. Two songs only run on one beat if their tempos are close enough, so a shuffled playlist also gets plenty of short crossfades.

Measured on 57 songs, going through the pairs within each genre, with tempo changes of up to 8 % and without the transition files:

| Genre | Songs | Mixed on the beat | Possible at most |
| --- | --- | --- | --- |
| Rap | 25 | 23 % | 25 % |
| Dance | 18 | 21 % | 25 % |
| Phonk | 7 | 26 % | 33 % |
| Pop | 7 | 14 % | 14 % |

"Possible at most" is the share of pairs whose tempos are close enough at all. With only 7 songs each, phonk and pop are a rough hint. Playlists with similar tempos should do better than these numbers.

To get more songs on the beat, raise **Match the tempo**. The higher it is, the more likely you are to hear the change. If a transition file sets its own tempo limit, that one counts.

## What's different from the official Aeri

- **Updates:** automatic updates are off. Leave them off: they would replace this version with the official one, without Automix. New versions are under [Releases](https://github.com/dominikca32-maker/aeri-automix/releases).
- **Newer Aeri changes:** this version is based on Aeri 0.5.1. What the official Aeri has added since is not in it yet.
- **Lyrics:** the lyrics proxy belongs to Aeri's maintainer and is for official releases only, so this version doesn't use it. Better Lyrics, BiniLyrics, Legato and Portato are missing as sources. The others still work.
- **Last.fm:** off, because it needs an API key that is not in the source.

Please report problems with this version [here](https://github.com/dominikca32-maker/aeri-automix/issues), not to the official project.

## Stream Deck, desktop and lamps

With **Settings › Connections › Stream Deck** switched on, programs on your PC can follow and control the player at `ws://127.0.0.1:26540`. It is off at first and has no password: any program on your PC can use it, web pages are refused.

Official Aeri has this too. This version also reports the DJ mode (`dj`: `off`, `mix`, `short`, `drops` or `both`), announces each transition, and sends the visualizer bars while the music plays on a Chromecast speaker.

Aeri Wallpaper and Aeri Room Ambience, both at the top of this page, use it.

## Build

With [Rust](https://rustup.rs) and the MSVC C++ build tools: `cargo build --release`. The app is at `target\release\ytm-rs.exe`. More in the [official README](https://github.com/grapedjuice/aeri#building-from-source).

## License and thanks

GPL-3.0, like Aeri, see [LICENSE](LICENSE).

- [Aeri](https://github.com/grapedjuice/aeri) by grapedjuice and its contributors is the whole player. Its own README is kept [here](README-aeri.md).
- [PhucDaizz](https://github.com/PhucDaizz/ytm-rs) wrote the Automix this one is built on.

This version is not made by or connected with Aeri's developers, YouTube or Google.
