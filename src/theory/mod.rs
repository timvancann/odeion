//! Music theory for the scales reference: notes spelled correctly per key,
//! intervals, chord qualities, the 27 scales of the Scales poster, and where a
//! scale falls on a standard-tuned neck.
//!
//! Copied from ChordFlow's `chordflow_music_theory` (Tim's, MIT), not depended
//! on, so Odeion builds on its own. These files stay under ChordFlow's MIT licence,
//! in `LICENSE-ChordFlow` beside them. Pure: nothing here knows about the UI.

pub mod accidental;
pub mod chord;
pub mod fretboard;
pub mod interval;
pub mod note;
pub mod quality;
pub mod roman;
pub mod scale;
