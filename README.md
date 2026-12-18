<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="bundle/wordmark-on-dark.svg">
    <img src="bundle/wordmark-on-light.svg" width="320" alt="Odeion">
  </picture>
</h1>

<p align="center">
  <strong>A music player for learning songs by ear.</strong><br>
  Loop the tricky bit, slow it down and play along with your own music.
</p>

<p align="center">
  <a href="https://github.com/timvancann/odeion/releases/latest/download/Odeion-macOS.zip"><img src="https://img.shields.io/badge/Download_for_macOS-2350d6?style=for-the-badge&logo=apple&logoColor=white" alt="Download for macOS"></a>
  <a href="https://github.com/timvancann/odeion/releases/latest/download/Odeion-Windows.zip"><img src="https://img.shields.io/badge/Download_for_Windows_(trial)-2350d6?style=for-the-badge&logo=windows&logoColor=white" alt="Download for Windows (trial build)"></a>
</p>

<p align="center">
  <a href="#get-started">Get started</a> ·
  <a href="https://youtu.be/_kaOeKP2ras">Five-minute demo (earlier interface)</a> ·
  <a href="CHANGELOG.md">What's new</a> ·
  <a href="LICENSE">Free for noncommercial use</a>
</p>

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/readme/demo.png">
  <img src="docs/readme/demo.gif" alt="Open High Water in Practice, drop in five stem files and select stems. Drag across the waveform, save the loop as Solo, then play it at 85% with the lead guitar muted.">
</picture>

*Recorded in Odeion 0.12.0 with a demo library. [View a still frame](docs/readme/demo.png).*

## Learn a solo, a few bars at a time

The demo starts with no sections. Drag from 2:00 to 2:06 in *High Water* and
save the loop as *Solo*. Slow it to 85% and mute the lead guitar to play along.

With one hand on the guitar, you can do the rest with the mouse. Play stays
centred between Restart and Loop, even when you switch recordings.

1. **Find the phrase.** Drag across the waveform to loop it. Turn on Grid to
   snap to beats detected in the recording, even when the drummer speeds up.
   Click Fit to get a closer look, then drag either edge to fine-tune it.
2. **Slow it down.** Change speed from 25% to 110% without changing pitch.
   If your guitar is tuned down half a step, lower the recording a semitone too.
3. **Take the lead.** Drop in a backing track or stems from [Moises](https://moises.ai)
   or another splitter. Odeion lines them up with the original when it finds a
   match. Solo the guitar to hear the phrasing, then mute it and play the part yourself.
4. **Work back up to tempo.** Start the speed trainer and keep playing.
   By default it starts at 70%, adds five percentage points every two repeats
   and holds at 100%. You can change all four settings.

## Loop between any two pins

In Practice, click **Mark start** as you listen. Each click drops a pin above
the waveform, labelled A, B, C and so on. You can rename pins from their menu.

**Double-click a pin** to loop to the next one. The last pin loops to the end
of the song.

To loop from **C to G**, use the pins above the waveform or in the sidebar.

1. Right-click **C** and choose **Start loop here (A)**.
2. Right-click **G** and choose **Loop from A to here (B)**.

Playback starts at C, passes D, E and F, and jumps back to C when it reaches G.
The menu uses A and B for the loop edges, whichever pins you choose.

Each recording keeps its own sections, loop and marker. You can also export a
pass as MP3 or Ogg, as recorded or with your practice speed, pitch and stem mix.

## Get started

- **[Download for macOS](https://github.com/timvancann/odeion/releases/latest/download/Odeion-macOS.zip)**
  (macOS 13 or later, Apple silicon and Intel). Unzip and drag Odeion into Applications.
- **[Download for Windows](https://github.com/timvancann/odeion/releases/latest/download/Odeion-Windows.zip)**
  (trial build). Unzip and run `odeion.exe`. Windows may warn about an unknown publisher.

Choose your music folder when Odeion opens. Click a cover to play or pause,
or choose **Practice** on a song row to go straight to its waveform.
New songs open fully zoomed out with Follow off. When you reopen Odeion,
the last song is paused where you left it, with your zoom and Follow setting restored.

Odeion plays **MP3, FLAC, WAV, AIFF, M4A (AAC and ALAC) and Ogg**.
Listening and practising work offline, without an account.

## Keep a rehearsal set ready

![Library in light mode with High Water selected, three rehearsal playlists and three songs queued.](docs/readme/library.png)

Put the set in a playlist, queue a song to play next or search within an
album, artist or playlist. Add folders of jam tracks under **Backing tracks**
in Settings to keep them out of your main library.

You can sort by several fields, use a ten-band EQ and control playback with
media keys. Choose light or dark, blue or gold, and Mac or Vim keyboard controls.
Click the keyboard button for shortcuts or open the **Mouse guide** beside them.
It works offline. Search for *pins* to see how to loop between two sections.

## Check the fretboard while the song plays

Pick any key and one of 27 scales. The fretboard shows where the notes fall in
standard tuning. For seven-note scales, expand the row to see the seventh chords.
Click a chord to find the other scales it belongs to.

![A Dorian on the guitar neck, with roots in blue, the scale formula and the seven chords from Am7 to Gmaj7.](docs/readme/scales.png)

## Your files and privacy

Your music stays in its folders. Practice settings, sections and playlists live
in Odeion's data folder. You can change it in Settings. The defaults are
`~/Library/Application Support/odeion/` on macOS and `%APPDATA%\odeion` on Windows.

**Edit info** writes tags and cover art to the files when you save, so other
players see your changes too. You can edit one song or a whole album. The audio
stays untouched.

<details>
<summary>Optional lookups, audio identification and updates</summary>

Use [MusicBrainz](https://musicbrainz.org) to compare editions, review proposed
changes beside your own tags and preview covers. Edit suggestions or skip
individual tracks before saving. Adding missing IDs is optional. Conflicting
IDs stay untouched, and you can explicitly include sibling disc folders.

Odeion goes online only when you ask. Check for Updates asks GitHub for the latest
release and Install downloads it. Odeion installs only releases signed with its own key.
MusicBrainz receives the search terms or IDs you select. A cover request sends the
release or release group ID to the Cover Art Archive and fetches the image from the
Internet Archive. Opening Edit info, scanning and playing music stay offline.

Experimental audio identification requires an Odeion application key in the process
environment (`ODEION_ACOUSTID_APP_KEY`) and a personal [AcoustID](https://acoustid.org/)
key stored in macOS Keychain or Windows Credential Manager. Identify by audio lets you
connect or disconnect. Only confirming identification sends a fingerprint and the
song's duration to AcoustID, which can associate the request with you. The audio and
file path stay on your computer. Identification hasn't been verified against live hits.

</details>

## Build from source

On macOS, install [Rust](https://rustup.rs), [just](https://github.com/casey/just)
and [resvg](https://github.com/linebender/resvg) for the app icon. From the repository root, run

```sh
just run       # run from source
just install   # build and install Odeion.app into ~/Applications
```

## Inspiration

I used [Transcribe!](https://www.seventhstring.com) for years. Odeion began as a
quicker way to find a song and open it there. Little by little I added the tools
I used most, until I could learn a whole song inside the player.

[Moises](https://moises.ai) inspired the way the original, backing tracks and
stems sit together. The queue, playlists and EQ owe a lot to Winamp, the
keyboard controls to [Zed](https://zed.dev) and the folding sidebar to VS Code.

The name comes from the [odeion](https://en.wikipedia.org/wiki/Odeon_(building)),
a small concert hall in ancient Greece.

## Acknowledgements

<details>
<summary>Libraries, algorithms, design and credits</summary>

- [GPUI](https://www.gpui.rs), Zed's UI framework, through
  [gpui-pre](https://crates.io/crates/gpui-pre), its maintained snapshot on crates.io.
- [rodio](https://github.com/RustAudio/rodio) and
  [cpal](https://github.com/RustAudio/cpal) for playback,
  [Symphonia](https://github.com/pdeljanov/Symphonia) for decoding.
- [Signalsmith Stretch](https://signalsmith-audio.co.uk/code/stretch/) for changing
  speed and pitch.
- [Lofty](https://github.com/Serial-ATA/lofty-rs) for reading and writing tags and
  covers.
- [LAME](https://lame.sourceforge.io) for exporting MP3, through
  [mp3lame-encoder](https://github.com/DoumanAsh/mp3lame-encoder), and
  [libvorbis](https://xiph.org/vorbis/) with the aoTuV patches for exporting Ogg, through
  [vorbis-rs](https://github.com/ComunidadAylas/vorbis-rs).
- [RustFFT](https://github.com/ejmahler/RustFFT) for the spectra behind beat finding.
- [souvlaki](https://github.com/Sinono3/souvlaki) for media keys and Now Playing.
- [MusicBrainz](https://musicbrainz.org), the [Cover Art Archive](https://coverartarchive.org)
  and [AcoustID](https://acoustid.org) for metadata, artwork and audio identification.
  [rusty-chromaprint](https://crates.io/crates/rusty-chromaprint) computes fingerprints,
  [base64](https://crates.io/crates/base64) encodes them and [keyring](https://crates.io/crates/keyring)
  stores the user key. [uuid](https://crates.io/crates/uuid) validates IDs,
  [url](https://crates.io/crates/url) builds requests and [tempfile](https://crates.io/crates/tempfile)
  makes exclusive working copies for tag edits.
  [windows-sys](https://crates.io/crates/windows-sys) checks file identity on Windows.
- [ureq](https://github.com/algesten/ureq) for lookups and checking for updates, and
  [minisign-verify](https://github.com/jedisct1/rust-minisign-verify) for checking
  they're genuine. Installing them in place follows Zed's updater.
- Beat finding follows Böck and Widmer's SuperFlux onset detector and Dan Ellis's
  dynamic-programming beat tracker.
- The EQ's filters use Robert Bristow-Johnson's Audio EQ Cookbook.
- The scales reference and its music theory come from
  [ChordFlow](https://github.com/timvancann/chordflow), my chord practice app;
  [strum](https://github.com/Peternator7/strum) walks its enums.
- The default T3 colour scheme takes its greys and blue from
  [T3 Code](https://github.com/pingdotgg/t3code), whose clean look it follows.
- Icons from [Lucide](https://lucide.dev), fonts
  [JetBrains Mono](https://www.jetbrains.com/lp/mono/) and
  [Space Grotesk](https://fonts.google.com/specimen/Space+Grotesk); the wordmark is set in
  [Poppins](https://fonts.google.com/specimen/Poppins).

</details>

## Roadmap

- **Stems from Moises, in Odeion.** Split a song into stems through the
  [Moises API](https://music.ai) with
  your own key, and get them back lined up on the song, ready to mute and solo.

## Licence

[PolyForm Noncommercial 1.0.0](LICENSE): free to use, change and share for any
noncommercial purpose (personal use, study, teaching, hobby projects, charities). Selling
Odeion or using it in a commercial product needs the author's permission. The bundled
fonts and icons keep their own licences, beside them in `assets/`, and the music theory
copied from ChordFlow keeps its MIT licence, in `src/theory/LICENSE-ChordFlow`. LAME,
built into Odeion for MP3, is under the [LGPL](https://www.gnu.org/licenses/lgpl-3.0.html):
this source lets you build Odeion with another version of it.
