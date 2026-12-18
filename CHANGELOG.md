# Changelog

What changed in each release of Odeion, newest first. Each section becomes that
release's notes on GitHub.

## Unreleased

## 0.13.0 (2026-12-18)

Mark the verse, chorus and bridge as you listen. Then loop from the verse
straight through the chorus to the start of the bridge, or practise just one part.

**New**

- Open the **Mouse guide** in ⌘? for illustrated steps you can search offline,
  including how to loop between two pins.
- In Practice, press `s` to drop a lettered pin where a section starts. Rename it
  later, or loop to the next pin, any later section or the end of the song.
  Hover over a pin to see how to set the loop edges.
  `Shift+S` now switches between full speed and your practice speed.

**Fixed**

- Deleting a pin or section now asks for confirmation in a centred popup so the
  practice controls stay in place.
- Drag a pin anywhere on its label above the detail waveform. The tip stays
  the same distance from the pointer.

## 0.12.0 (2026-12-17)

Keep one hand on your instrument and use the other to switch sections, slow down
a solo or mute the part you want to play.

![Practice with the lead guitar muted](https://raw.githubusercontent.com/timvancann/odeion/v0.12.0/docs/readme/practice.png)

**New**

- Practice opens new songs fully zoomed out with Follow off. Reopening Odeion
  restores the last song’s zoom, view position and Follow setting.
- Play and pause in the same spot in every view. Restart from the marker,
  loop start or beginning, and change speed beside the player.
- Click a song’s cover to play or pause, or open Practice directly from its row.
- Choose recordings and sections on the left in Practice. Fit the loop with one
  click, see A and B to the millisecond, and adjust each stem with its own slider.
- Find a song or album on MusicBrainz, compare editions and preview a front cover.
  Edit suggestions beside your current tags, or expand individual tracks in an
  album to choose which changes and IDs to save. With AcoustID configured,
  you can also try identifying a song by its sound.

**Fixed**

- A trackpad swipe over the waveform now pans or zooms without switching
  between the two halfway through.
- Saving info leaves existing temporary files alone and stops if a reviewed song
  has changed on disk.

## 0.11.0 (2026-12-04)

Scales at hand while you practise, and settings that survive opening an older Odeion.

**New**

- A scales reference, a third view beside Library and Practice (`⌘3`, Esc goes back):
  pick a key and a family, and see every scale in it with its formula and notes, the
  one you choose drawn across the neck. The seven-note scales open on their seventh
  chords, and a click on a chord shows every scale it belongs to. The song plays on.

  ![The scales reference](https://raw.githubusercontent.com/timvancann/odeion/v0.11.0/docs/screenshots/scales.png)

- Opening an older Odeion after this one no longer loses settings it doesn't know
  about, such as backing-track folders or the sort order. It says it's older and keeps
  nothing you change until you update.

## 0.10.1 (2026-11-28)

Edit info, fixed: a cleared field stays cleared, and Enter edits instead of saving.

**Changed**

- In Edit info, Enter edits the highlighted field, as in a spreadsheet, and Enter
  again is done with it; Esc puts back what it held. Typing still replaces the field.
  Saving is `⌘S` or the Save button. The sheet is wider, and its fields look like
  fields.

**Fixed**

- A field cleared in Edit info stays cleared. Saving a file that had no tags failed,
  and an artist, album or track number taken out came back from the folder or file
  name. The folders and file name now only stand in for files without any tags.

## 0.10.0 (2026-11-28)

Your library your way: fix a song's info right in its files, sort the library by
dragging its fields, and settings in sections of their own.

**New**

- Edit a song's info: its title, artist, album, track and disc number, year and cover.
  Right-click the song and choose Edit info, or press `⌘I`; an album's or artist's
  header edits what all its songs share at once. A cover is an image you pick or drop
  on the sheet. It's saved into the files' own tags, so other players see it too, and
  the audio stays exactly as it was.
- Choose how the library sorts: Sort by in settings shows the fields it sorts by
  (artist, year, album, disc, track, title, as before). Drag them into another order,
  click a field's A–Z to turn it around (newest album first), take one out with its ×,
  or add genre, length, file name or folder. The list re-sorts as you go. Numbers sort
  as numbers, empty fields go last, an album stays together, and the sort names taggers
  write put "The Beatles" under B. Grouped, the list groups by the first field: by
  year, say, or by genre.

**Changed**

- Settings open as a page of their own, in place of the library, laid out in four
  sections: Library, Playback, Look, and Keys & data, picked in a rail on the left (or
  with `⌘1` to `⌘4`, or Tab). Each setting says in a line what it does. The song keeps
  playing in the card below; Esc goes back.

## 0.9.0 (2026-11-26)

Quieter jumps and easier playlists: seeking no longer clicks, and songs drag straight
onto a playlist.

**New**

- Playlists changed outside Odeion while it runs (by a script editing `playlists.json`,
  say) show up within a second, instead of being overwritten by Odeion's next save.
- Drag a song from the list onto a playlist in the sidebar to add it.

**Fixed**

- With backing tracks found but no songs yet, the library says why it's empty (still
  looking, a folder it can't read, no songs found) instead of showing nothing.
- Moving a song up or down in a playlist always moves it past the song you see next to
  it. With a song from the playlist gone from your library, it could swap places with
  that hidden song, so the move seemed to do nothing.
- Jumping to another spot (`o`, a section, the arrow keys, a click on the waveform) no
  longer clicks: the old spot blends into the new one over 5 ms, as a loop does.
- Loud songs keep their peaks when slowed down, with the EQ on or exported: the limiter
  that stops clipping now leaves everything alone up to 95% of full scale, where it
  started at 90%.
- In practice, ⌘D favourites the playing song, and ⌘A and ⇧⌘A leave practice for its
  album and artist, instead of acting on a song highlighted in the hidden list.
- The hints for a first song say to double-click it, as a single click only highlights.
- Odeion for Windows no longer says "this Mac" while it looks for music.

## 0.8.0 (2026-11-24)

Jam along without cluttering your library: backing tracks get a place of their own.

**New**

- Backing tracks that aren't songs, like jam tracks you bought or downloaded, get a place
  of their own. Add their folder under Backing tracks in settings: they stay out of the
  library, show under Backing tracks in the sidebar, and play and practise like any
  song. A search lists them after the songs. They can't be favourites, since the
  favourites head your library.

## 0.7.0 (2026-11-17)

Smoother practice: loops that no longer click, slow-down without the gap, and stems
that come back exactly as you left them.

**Changed**

- A click on a song only highlights it; a double-click plays it, as Enter does.
- A song you play starts from the top. Its loop, speed and stems still come back as you
  left them, and Odeion still reopens where you stopped.
- Stems you muted stay muted when you come back to the song, as their levels already
  did.

**Fixed**

- A loop no longer clicks each time it comes round: its end blends into its start over
  5 ms.
- Slowing down, or jumping around in a slowed-down song, no longer goes silent for a
  moment first, and going back to full speed no longer skips.
- Above 100% speed the playhead moves smoothly instead of lagging and jumping.
- A song whose stems you were playing comes back playing them, instead of paused.
- An exported MP3 now starts on its first note and keeps its last 40 ms, so an exported
  loop loops cleanly in other players too.
- Search finds names with accents however they're stored: "motorhead" finds a
  Motörhead file name, "dvorak" finds Dvořák.
- Moving up or down in an empty list (a search that finds nothing, an empty playlist)
  no longer quits Odeion.
- Odeion opens at the size you left it, also when it can't find the display it was on.
- A folder called riff that belongs to another app is no longer taken for Odeion's old
  data and moved.
- macOS lists Odeion under Music.

## 0.6.0 (2026-11-11)

**New**

- Export a section or the loop as an MP3 or Ogg file, one pass of it: right-click the
  section (or the loop bar), choose whether it keeps your speed and pitch and, with
  stems, whether it's the mix as you hear it, then where to save it.

  ![Export in a section's menu](https://raw.githubusercontent.com/timvancann/odeion/v0.6.0/docs/screenshots/export.png)

## 0.5.0 (2026-11-11)

**New**

- Check for Updates installs a new version itself: it downloads it in the background,
  checks it's genuine, puts it in place, and the title bar offers Restart to update.
  Getting this version is a download by hand one last time; the ones after it install
  themselves.
- The big waveform shows the sections above it, with their edges through the waveform,
  so a loop is easy to set inside one. Section edges are dragged there.
- A list of the song's sections beside the practice view to jump to them. It folds
  away to a button.

**Changed**

- A click on a section jumps to it, and `n` `N` and the previous and next buttons do the
  same, showing the section centred in the waveform, about two thirds of it, until the
  playhead leaves it; a double-click loops it. A loop you made stays: when the section is outside
  it, looping switches off and the loop button brings it back.
- Sections can no longer be resized in the lane over the whole song, where small ones
  were too narrow to grab.
- Tooltips over the waveforms and sections are shorter and wait longer.

## 0.4.0 (2026-11-10)

**New**

- Column headers over a playlist's songs sort it by title, artist, album or length.
  Click again to reverse, a third time for the playlist's own order. The songs play in
  the order shown; the playlist itself stays as it was.
- The gauge beside the speed is a button: full speed, and again back to the slowed
  speed.

**Changed**

- `s` and the gauge change only the speed. A pitch shift stays until you change it.
  A song you left at full speed with `s` while it had a pitch shift now opens with that
  shift; the pitch control's right-click menu puts it back to as recorded.

**Fixed**

- Left and right no longer swap after playing from the loop's start or the marker, or
  clicking around, in a slowed-down or pitch-shifted song, nor when the speed changes.
- The song Odeion reopens with goes on to the next one when it ends, through the list
  it was started from.
- Switching to a backing track or stems that start later than the song no longer
  crashes Odeion.
- Windows: the cover shows in the media controls when its path has a space.

## 0.3.0 (2026-11-10)

**New**

- Drag songs to put a playlist in a new order.
- Sort a playlist by artist or by title: right-click the playlist or its header.
- In an artist's view, the grouped list puts the songs under each album.
- The mouse's back button works like Esc: back out of an album, artist, playlist or
  practice.

**Fixed**

- On MP3s the beat grid and waveform no longer run 25 ms behind the music, so a loop
  snapped to a beat starts on the attack. Stems or a backing track added to an MP3
  before this keep their old alignment: remove them and add them again to line them up
  anew.
- Muting, soloing or changing the level of a stem no longer clicks.
- The queue is no longer lost when the library cache is deleted or damaged.
- Favourites are saved the way playlists are, so Odeion crashing while it saves no
  longer wipes them.
- Tooltips wait a moment before they show.
- Windows: the shortcut sheet no longer lists keys that can't work there, like
  "Ctrl+Ctrl+F".

## 0.2.1 (2026-11-08)

- The practice view's Follow button lights up while the view follows the playhead, and
  switches following off and on.
- Scrolling sideways over the waveform moves the view along the song.
- A view held in place zooms about its middle instead of its start.
- The overview shows the loop and the marker without letting them be dragged there.
- A paused playhead past the loop's end no longer jumps back by the loop's length.

## 0.2.0 (2026-11-08)

- Riff is now called Odeion. Your data moves to the new folder by itself.
- An Odeion menu in the menu bar, with Check for Updates.
- A first Windows build, as a trial: Ctrl does what ⌘ does, keys are spelled out
  (Ctrl+F, Alt+↑), and a crash leaves `crash.log` in the data folder.

## 0.1.0 (2026-11-08)

The first public release: a music player for your own library and a practice tool in
one, with loops, slow-down, pitch, sections, a marker, beats, stems and backing tracks.
