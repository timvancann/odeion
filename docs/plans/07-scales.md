# Plan 07: the scales reference

Asked for by Tim on 2026-12-01: ChordFlow's reference page, the part of ChordFlow he
likes most after its backing tracks, ported to Odeion. Pick a key and a scale family,
see every scale in it with its formula and notes, the chosen one drawn across the
neck, and each scale's seventh chords.

The source is ChordFlow (`~/repos/private/chordflow`, Tim's, MIT). Its Dioxus
reference screen is the one to copy (the table with rows that open, see Tim's
screenshot); its GPUI spike (`chordflow_gpui/src/reference.rs`) has a fretboard
already drawn in GPUI, on gpui 0.2.2, that carries over with small API changes.

Out of scope: sound (ChordFlow plays a chord through a SoundFont; Odeion has no
synth), the detachable reference window, ChordFlow's practice modes and backing
tracks, a song's key from its tags or detected from the audio (perhaps later).

## Decisions (Tim's answers)

- **A third view.** Library / Practice / Scales in the title bar switch, ⌘3. The song
  keeps playing and the now-playing card stays, so Space and the transport work as
  ever. Rejected: a sheet over any view (covers the waveform), a panel under the
  waveform (too little height for the board and the table).
- **A chord shows where it belongs, without sound.** A click on a chord opens a small
  sheet: its notes and "appears as" (`V of C ionian`, grouped by family). Rejected:
  bringing rustysynth and the SoundFont, leaving the click out.

## 1. The theory (`src/theory/`, pure, copied)

- Copy `chordflow_music_theory`'s `accidental`, `interval`, `note`, `quality`,
  `chord`, `scale`, `fretboard` and `roman` with their tests, as modules of Odeion,
  not a dependency: Odeion's public build must stand alone, and the crate pulls
  `color-eyre` and `rand` for things Odeion doesn't use. `util.rs` (random chords)
  stays behind.
- Keep the copied code as it is, except: drop what only ChordFlow's practice modes
  use, and replace `itertools` and `strum` with plain code where that is a line or
  two (a `const ALL` array per enum). If `strum` turns out to be woven through, keep
  it as a dependency instead of rewriting.
- README acknowledgements: the theory comes from ChordFlow.

## 2. The rules (`scales.rs`, pure)

- `Scales { root, family, selected, open }`, ported from ChordFlow's
  `ReferenceState` with its tests: G ionian at first (the poster's key), changing
  family selects its first scale and closes the open row, choosing a row draws it on
  the board and opens it, choosing it again closes it and leaves the board.
- `rows(family, root)`: one `Row` per scale (name, formula, notes, `Option` of seventh
  chords; none for the six scales that aren't heptatonic), ported from `rows.rs`.
- `appears_as(chord)`: the scales a chord is a degree of, grouped by family, empty
  families dropped (from `chord_popup.rs`'s `degree_groups`).
- Moving by key: next and previous key in the chips' order (C G D A E B F# Db Ab Eb Bb
  F, wrapping), next and previous scale in the family.
- Kept in `session.json`: the view, the key, the family and the scale.

## 3. The view

- `practice: bool` becomes a view of three, with `keys::Mode::Scales`. ⌘3 enters,
  ⌘1 ⌘2 go to the others, Esc goes back to where it came from. The title bar switch
  gets a third segment.
- Top to bottom as in the screenshot: the key chips, the family tabs, the board
  ("G ionian" above it), the table (scale, formula, notes in the key; the drawn row
  filled, an open row showing its seventh chords), the legend (chord qualities and
  degree notation). The table scrolls; the board stays.
- The board is the spike's: a `canvas` for frets, strings and inlays, degree dots as
  positioned elements, 14 frets and the open strings, roots filled, thirds and fifths
  ringed. Its geometry is fixed in pixels (about 860 px wide). If that doesn't fit
  beside an open sidebar, fret width follows the view's width down to a minimum.
- Chord symbols use ChordFlow's common notation (Cmaj7, Cm7b5), not the symbolic
  one in the screenshot (Tim, 2026-12-01).
- The chord sheet: symbol and quality in the header with its ×, the notes, then
  "appears as" by family. Esc or a click outside closes it.
- Colours are theme roles: `root` and `chord_tone` for each of Odeion's palettes (T3:
  its blue and amber; Gold: cyan and orange, as ChordFlow), held by the existing tests
  to 3:1 for marks and apart under red-green colour blindness. Editor themes take
  Gold's, as the practice marks do. `view.rs` only reads roles.

## 4. Keys (to settle by trying, like plan 01)

Shared by both keyboards unless noted, all on the Glove80 base layer:

- ↑ ↓ (Vim `j k`) the scale, drawn as it moves; Enter opens or closes its chords.
- ⇧← ⇧→ the key, one chip along. `1`–`4` the family (free here: they mute stems only
  in practice).
- Space, ← →, ⌥← and the ⌘ layer do what they do everywhere.
- Every chip, tab, row and chord is also clickable; tooltips from `keys::keys_for`.

Status (2026-12-01): built, all five steps. GPUI has no backdrop blur, so the sheets
can't blur what's behind them as ChordFlow's settings did.

## Build order

1. `src/theory/` copied, its tests passing in Odeion's `cargo test`.
2. `scales.rs` with the tests for §2.
3. The third view, the switch, ⌘3 and Esc, the session.
4. Chips, tabs, table and legend; then the board; then the chord sheet.
5. Theme roles and their tests, the keys and the ⌘? sheet, README and AGENTS.md.
