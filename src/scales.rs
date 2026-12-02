//! The scales reference: which key and scale it shows, the table's rows, and where a
//! chord belongs. Ported from ChordFlow's reference screen; the theory is in
//! `theory/`. `view.rs` only draws what this gives it.

use crate::theory::{
    chord::Chord,
    note::{Note, NoteLetter, practical_keys},
    roman::roman_numeral,
    scale::{Scale, ScaleFamily, ScaleType, scale_degrees_of},
};
use serde::{Deserialize, Serialize};
use strum::IntoEnumIterator;

/// What the reference shows: the key, the family, the scale on the board and whether
/// its row is open on its chords. One row at most is open, and only the drawn one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scales {
    pub root: Note,
    pub family: ScaleFamily,
    pub selected: ScaleType,
    pub open: bool,
}

impl Default for Scales {
    /// G ionian, the key the Scales poster is printed in.
    fn default() -> Self {
        Scales {
            root: Note::new(NoteLetter::G, 0),
            family: ScaleFamily::Major,
            selected: ScaleType::Ionian,
            open: false,
        }
    }
}

impl Scales {
    /// The scale the board draws.
    pub fn scale(&self) -> Scale {
        Scale::new(self.root, self.selected)
    }

    /// Changing family draws its first scale, since the board always needs one and
    /// the one drawn belongs to the family left. Its row starts closed.
    pub fn select_family(&mut self, family: ScaleFamily) {
        if family == self.family {
            return;
        }
        self.family = family;
        self.selected = ScaleType::iter()
            .find(|t| t.family() == family)
            .expect("every family has a scale");
        self.open = false;
    }

    /// A row chosen (a click or Enter): another row is drawn and opens; the drawn row
    /// opens or closes, staying on the board.
    pub fn select_scale(&mut self, scale: ScaleType) {
        if scale == self.selected {
            self.open = !self.open;
        } else {
            self.selected = scale;
            self.family = scale.family();
            self.open = true;
        }
    }

    /// The next (or previous) scale in the family, wrapping. An open row stays open,
    /// so the chords can be read going down the table.
    pub fn step_scale(&mut self, forward: bool) {
        let all: Vec<ScaleType> = ScaleType::iter().filter(|t| t.family() == self.family).collect();
        let at = all.iter().position(|t| *t == self.selected).unwrap_or(0);
        self.selected = all[step(at, all.len(), forward)];
    }

    /// The next (or previous) key in the chips' order (C G D A E B F♯ D♭ A♭ E♭ B♭ F),
    /// wrapping.
    pub fn step_key(&mut self, forward: bool) {
        let keys = practical_keys();
        let at = keys.iter().position(|k| *k == self.root).unwrap_or(0);
        self.root = keys[step(at, keys.len(), forward)];
    }

    /// What `session.json` keeps.
    pub fn saved(&self) -> Saved {
        Saved { key: self.root.to_string(), scale: self.selected.display_name().to_string() }
    }

    /// From what `session.json` kept; anything it doesn't recognise is the default.
    pub fn from_saved(saved: &Saved) -> Scales {
        let mut scales = Scales::default();
        if let Some(root) = practical_keys().into_iter().find(|k| k.to_string() == saved.key) {
            scales.root = root;
        }
        if let Some(t) = ScaleType::iter().find(|t| t.display_name() == saved.scale) {
            scales.selected = t;
            scales.family = t.family();
        }
        scales
    }
}

fn step(at: usize, len: usize, forward: bool) -> usize {
    if forward { (at + 1) % len } else { (at + len - 1) % len }
}

/// The key and scale as `session.json` keeps them, by name.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub key: String,
    pub scale: String,
}

/// One line of the table, as text: the view lays it out and computes nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub scale: ScaleType,
    /// The poster's name, e.g. "lydian dominant".
    pub name: &'static str,
    /// The degrees, e.g. "R 2 3 ♯4 5 6 ♭7", one string each.
    pub formula: Vec<&'static str>,
    /// The degrees spelled in the key, e.g. "G A B C♯ D E F".
    pub notes: Vec<String>,
    /// The seventh chord on each degree, kept as chords so each can be looked up.
    /// Sevenths only: each contains its triad. `None` for the six scales that aren't
    /// heptatonic, where stacking thirds means nothing.
    pub sevenths: Option<Vec<Chord>>,
}

/// Every scale of a family in the poster's order, in `root`.
pub fn rows(family: ScaleFamily, root: Note) -> Vec<Row> {
    ScaleType::iter()
        .filter(|t| t.family() == family)
        .map(|t| {
            let scale = Scale::new(root, t);
            Row {
                scale: t,
                name: t.display_name(),
                formula: scale.intervals.iter().map(|i| i.degree_label()).collect(),
                notes: scale.notes().iter().map(|n| n.to_string()).collect(),
                sevenths: scale.diatonic_sevenths(),
            }
        })
        .collect()
}

/// One place a chord belongs: its numeral (`V`, `ii`) in a scale ("F ionian").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Degree {
    pub numeral: String,
    pub scale: Scale,
}

/// The scales a chord is the seventh chord of a degree of, grouped by family in the
/// poster's order; families without one are left out.
pub fn appears_as(chord: &Chord) -> Vec<(ScaleFamily, Vec<Degree>)> {
    let found = scale_degrees_of(chord);
    ScaleFamily::iter()
        .filter_map(|family| {
            let degrees: Vec<Degree> = found
                .iter()
                .filter(|(scale, _)| scale.scale_type.family() == family)
                .filter_map(|(scale, degree)| {
                    Some(Degree { numeral: roman_numeral(*degree, chord.quality)?, scale: scale.clone() })
                })
                .collect();
            (!degrees.is_empty()).then_some((family, degrees))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theory::quality::Quality;

    fn g() -> Note {
        Note::new(NoteLetter::G, 0)
    }

    #[test]
    fn opens_on_g_ionian_with_no_row_open() {
        let s = Scales::default();
        assert_eq!((s.root, s.family, s.selected, s.open), (g(), ScaleFamily::Major, ScaleType::Ionian, false));
    }

    #[test]
    fn changing_family_draws_its_first_scale_and_closes_the_row() {
        let mut s = Scales::default();
        s.select_scale(ScaleType::Dorian);
        s.select_family(ScaleFamily::Other);
        assert_eq!(s.selected, ScaleType::MajorBlues, "dorian isn't in Other, the board needs a scale");
        assert!(!s.open);
        for family in ScaleFamily::iter() {
            s.select_family(family);
            assert_eq!(s.selected.family(), family);
        }
    }

    #[test]
    fn the_same_family_again_changes_nothing() {
        let mut s = Scales::default();
        s.select_scale(ScaleType::Lydian);
        s.select_family(ScaleFamily::Major);
        assert_eq!((s.selected, s.open), (ScaleType::Lydian, true));
    }

    #[test]
    fn a_row_opens_and_again_closes_but_stays_drawn() {
        let mut s = Scales::default();
        s.select_scale(ScaleType::Dorian);
        assert_eq!((s.selected, s.open), (ScaleType::Dorian, true));
        s.select_scale(ScaleType::Dorian);
        assert_eq!((s.selected, s.open), (ScaleType::Dorian, false));
        // The drawn row, closed, opens again on a choose.
        s.select_scale(ScaleType::Dorian);
        assert!(s.open);
        // Another row moves the opening with it: one row open at most.
        s.select_scale(ScaleType::Lydian);
        assert_eq!((s.selected, s.open), (ScaleType::Lydian, true));
    }

    #[test]
    fn stepping_scales_wraps_in_the_family_and_keeps_the_row_open() {
        let mut s = Scales::default();
        s.step_scale(false);
        assert_eq!(s.selected, ScaleType::Locrian);
        s.step_scale(true);
        assert_eq!(s.selected, ScaleType::Ionian);
        s.select_scale(ScaleType::Ionian);
        s.step_scale(true);
        assert_eq!((s.selected, s.open), (ScaleType::Dorian, true));
        s.select_family(ScaleFamily::Other);
        s.step_scale(false);
        assert_eq!(s.selected, ScaleType::DiminishedWholeHalf);
    }

    #[test]
    fn stepping_keys_follows_the_chips_and_wraps() {
        let mut s = Scales::default();
        s.step_key(true);
        assert_eq!(s.root.to_string(), "D");
        s.step_key(false);
        s.step_key(false);
        s.step_key(false);
        assert_eq!(s.root.to_string(), "F");
    }

    #[test]
    fn the_session_keeps_key_and_scale_by_name() {
        let mut s = Scales::default();
        s.step_key(false); // C
        s.step_key(false); // F
        s.step_key(false); // B♭
        s.select_scale(ScaleType::LydianDominant);
        let back = Scales::from_saved(&s.saved());
        assert_eq!((back.root, back.family, back.selected), (s.root, ScaleFamily::MelodicMinor, ScaleType::LydianDominant));
        assert!(!back.open);
        let junk = Saved { key: "H".into(), scale: "nope".into() };
        assert_eq!(Scales::from_saved(&junk), Scales::default());
    }

    #[test]
    fn a_row_carries_formula_notes_and_chords() {
        let row = rows(ScaleFamily::Major, g()).into_iter().find(|r| r.scale == ScaleType::Dorian).unwrap();
        assert_eq!(row.name, "dorian");
        assert_eq!(row.formula.join(" "), "R 2 ♭3 4 5 6 ♭7");
        assert_eq!(row.notes.join(" "), "G A B♭ C D E F");
        let sevenths: Vec<String> = row.sevenths.unwrap().iter().map(|c| c.to_string()).collect();
        assert_eq!(sevenths, ["Gm7", "Am7", "B♭maj7", "C7", "Dm7", "Em7♭5", "Fmaj7"]);
    }

    #[test]
    fn rows_respell_per_key() {
        let first = |root| rows(ScaleFamily::Major, root).remove(0).notes.join(" ");
        assert_eq!(first(Note::new(NoteLetter::F, 1)), "F♯ G♯ A♯ B C♯ D♯ E♯");
        assert_eq!(first(Note::new(NoteLetter::D, -1)), "D♭ E♭ F G♭ A♭ B♭ C");
    }

    #[test]
    fn scales_that_arent_heptatonic_have_no_chords_but_a_formula() {
        for row in rows(ScaleFamily::Other, g()) {
            assert!(row.sevenths.is_none(), "{}", row.name);
            assert!(!row.formula.is_empty() && !row.notes.is_empty());
        }
    }

    #[test]
    fn the_families_split_the_catalogue_in_poster_order() {
        let counts: Vec<usize> = ScaleFamily::iter().map(|f| rows(f, g()).len()).collect();
        assert_eq!(counts, [7, 7, 7, 6]);
        let names: Vec<&str> = rows(ScaleFamily::Major, g()).iter().map(|r| r.name).collect();
        assert_eq!(names, ["ionian", "dorian", "phrygian", "lydian", "mixolydian", "aeolian", "locrian"]);
    }

    #[test]
    fn a_chord_appears_as_degrees_grouped_by_family() {
        let c7 = Chord::new(Note::new(NoteLetter::C, 0), Quality::Dominant);
        let groups = appears_as(&c7);
        let (family, major) = &groups[0];
        assert_eq!(*family, ScaleFamily::Major);
        let read: Vec<String> = major.iter().map(|d| format!("{} of {}", d.numeral, d.scale)).collect();
        assert_eq!(read[0], "V of F ionian");
        assert_eq!(read.len(), 7, "F major seen from each of its modes");
        assert!(groups.iter().all(|(_, d)| !d.is_empty()));
        assert!(groups.iter().all(|(f, _)| *f != ScaleFamily::Other), "no chords there");
    }
}
