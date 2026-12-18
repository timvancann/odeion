//! Sections of a song (called regions in the code and the data file): named starts and stretches,
//! saved per recording (`r` saves the loop as one, `n` `N` play the next or previous,
//! `dd` deletes, or a section's right-click menu). A section is not the loop: playing
//! one sets the loop to it, and after that the two are apart, so the loop can shrink
//! inside a section or leave it without changing it. Sections change by dragging their edges. Kept in `regions.json` in the
//! data folder, keyed by the recording's path, so nothing is written next to the music.

use crate::audio::Loop;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// A loop this close to a region's edges is that region.
const SAME: Duration = Duration::from_millis(5);
/// A section dragged shorter stops at this.
const MIN_LENGTH: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "StoredRegion", into = "StoredRegion")]
pub struct Region {
    pub name: String,
    pub start: Duration,
    /// Only saved loops have a fixed end. A named start runs to the next named start.
    pub end: Option<Duration>,
}

// 0.12 requires an end on every entry or it sets the entire file aside.
// Give it a short playable section. Only the pin flag matters to newer builds.
// Also accept the first development builds' pins, which omitted the end.
#[derive(Serialize, Deserialize)]
struct StoredRegion {
    name: String,
    start: Duration,
    end: Option<Duration>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pin: bool,
}

impl From<Region> for StoredRegion {
    fn from(Region { name, start, end }: Region) -> Self {
        Self { name, start, end: Some(end.unwrap_or_else(|| start.saturating_add(MIN_LENGTH))), pin: end.is_none() }
    }
}

impl From<StoredRegion> for Region {
    fn from(r: StoredRegion) -> Self {
        Self { name: r.name, start: r.start, end: if r.pin { None } else { r.end } }
    }
}

/// Move by the distance dragged, regardless of where the label was grabbed.
pub fn drag_pin(origin: Duration, delta: f64, from: Duration, to: Duration) -> Duration {
    Duration::from_secs_f64((origin.as_secs_f64() + delta).clamp(from.as_secs_f64(), to.as_secs_f64()))
}

/// Horizontal space around a pin. Keep the tip on its timestamp even at the
/// edge of the view. Crowded pins share the gap between them.
pub fn pin_layout(list: &[Region], i: usize, from: Duration, to: Duration, width: f32) -> (f32, f32) {
    let pin = &list[i];
    let scale = width / to.saturating_sub(from).as_secs_f32().max(0.001);
    let x = pin.start.saturating_sub(from).as_secs_f32() * scale;
    let prev = list[..i].iter().rev().find(|r| r.end.is_none() && r.start >= from);
    let next = list[i+1..].iter().find(|r| r.end.is_none() && r.start <= to);
    let left = prev.map_or(x, |r| (pin.start - r.start).as_secs_f32() * scale / 2.);
    let right = next.map_or(width - x, |r| (r.start - pin.start).as_secs_f32() * scale / 2.);
    let ideal = (pin.name.chars().count() as f32 * 8. + 10.).clamp(24., 100.);
    let half = (ideal / 2.).min(left).min(right);
    let w = if prev.is_none() || next.is_none() { ideal.min(left + right) } else { half * 2. };
    let w = w.max(1.);
    (w, (w / 2.).min(left).max(w - right).clamp(0., w))
}

impl Region {
    /// The name a region gets when none is typed: where it is.
    pub fn default_name(start: Duration, end: Duration) -> String {
        format!("{} to {}", crate::ui::clock(start), crate::ui::clock(end))
    }

    pub fn tip(&self, looping: Loop) -> String {
        let hint = if looping.end.is_none() && looping.start.is_some_and(|a| a < self.start) {
            "Right-click to loop from A to here (B)"
        } else {
            "Click to jump, double-click to loop, right-click to set A or B"
        };
        format!("{} · {hint}", self.name)
    }

    pub fn label(&self) -> String {
        self.end.map_or_else(|| crate::ui::clock(self.start), |end| Self::default_name(self.start, end))
    }

    fn is(&self, start: Duration, end: Option<Duration>) -> bool {
        self.start.abs_diff(start) <= SAME && match (self.end, end) {
            (None, None) => true,
            (Some(a), Some(b)) => a.abs_diff(b) <= SAME,
            _ => false,
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Regions(HashMap<PathBuf, Vec<Region>>);

impl Regions {
    pub fn of(&self, song: &Path) -> &[Region] {
        self.0.get(song).map_or(&[], |r| r.as_slice())
    }

    /// Saved phrases can overlap the song structure without splitting it.
    pub fn end(&self, song: &Path, region: &Region, duration: Duration) -> Duration {
        region.end.unwrap_or_else(|| {
            let list = self.of(song);
            let next = list.partition_point(|r| r.start <= region.start);
            list[next..].iter().find(|r| r.end.is_none()).map_or(duration, |r| r.start)
        }).min(duration)
    }

    /// Choose A and B independently. Intervening section starts do not matter.
    pub fn between(start: Duration, end: Duration) -> Option<Loop> {
        (end.saturating_sub(start) >= crate::audio::MIN_LOOP)
            .then_some(Loop { start: Some(start), end: Some(end), off: false })
    }

    /// Keep letters stable when a start is inserted earlier or dragged past another.
    fn next_letter(&self, song: &Path) -> String {
        let used: std::collections::HashSet<_> = self.of(song).iter().map(|r| r.name.as_str()).collect();
        for mut n in 1.. {
            let mut label = String::new();
            while n > 0 {
                n -= 1;
                label.insert(0, (b'A' + (n % 26) as u8) as char);
                n /= 26;
            }
            if !used.contains(label.as_str()) {
                return label;
            }
        }
        unreachable!()
    }

    /// A quick mark on an existing start keeps its name. A saved phrase at the
    /// same instant is independent.
    pub fn mark(&mut self, song: &Path, start: Duration, name: &str) -> String {
        let name = match name.trim() {
            "" => {
                if let Some(old) = self.of(song).iter().find(|r| r.is(start, None)) {
                    return old.name.clone();
                }
                self.next_letter(song)
            }
            name => name.to_owned(),
        };
        self.save(song, Region { name: name.clone(), start, end: None });
        name
    }

    /// The region a loop is, if it is one.
    pub fn matching(&self, song: &Path, looping: Loop) -> Option<&Region> {
        let end = looping.end?;
        let start = looping.start.unwrap_or_default();
        self.of(song).iter().find(|r| r.is(start, Some(end)))
    }

    /// Saves a region, in order of where it starts. The same stretch again is renamed.
    pub fn save(&mut self, song: &Path, region: Region) {
        let list = self.0.entry(song.to_path_buf()).or_default();
        list.retain(|r| !r.is(region.start, region.end));
        let at = list.partition_point(|r| r.start <= region.start);
        list.insert(at, region);
    }

    /// The section in play: the one the loop is, or else the shortest one holding the
    /// playhead (a solo inside a verse is the solo). Its place in the list.
    pub fn current(&self, song: &Path, looping: Loop, at: Duration) -> Option<usize> {
        let list = self.of(song);
        if let (Some(end), start) = (looping.end, looping.start.unwrap_or_default())
            && let Some(i) = list.iter().position(|r| r.is(start, Some(end)))
        {
            return Some(i);
        }
        (0..list.len())
            .filter(|&i| list[i].start <= at && list[i].end.is_some_and(|end| at < end))
            .min_by_key(|&i| list[i].end.unwrap() - list[i].start)
            .or_else(|| list.iter().rposition(|r| r.end.is_none() && r.start <= at))
    }

    /// Where "section start" plays from: the section in play's start, else the loop's
    /// start. The marker plays no part (that is `o`).
    pub fn restart(&self, song: &Path, looping: Loop, at: Duration) -> Option<Duration> {
        match self.current(song, looping, at) {
            Some(i) => Some(self.of(song)[i].start),
            None => looping.end.map(|_| looping.start.unwrap_or_default()),
        }
    }

    /// Moves section `i`'s start (or end) to `at`, keeping it at least `MIN_LENGTH` long
    /// and the list in song order. Returns where the section is in the list now.
    pub fn move_edge(&mut self, song: &Path, i: usize, start: bool, at: Duration) -> Option<usize> {
        let list = self.0.get_mut(song)?;
        if i >= list.len() || (!start && list[i].end.is_none()) {
            return None;
        }
        let mut region = list.remove(i);
        if start {
            region.start = region.end.map_or(at, |end| at.min(end.saturating_sub(MIN_LENGTH)));
        } else {
            region.end = Some(at.max(region.start + MIN_LENGTH));
        }
        let at = list.partition_point(|r| r.start <= region.start);
        list.insert(at, region);
        Some(at)
    }

    /// Renames section `i`; an empty name gives it one saying where it is. Returns the
    /// name it got.
    pub fn rename(&mut self, song: &Path, i: usize, name: &str) -> Option<String> {
        let region = self.0.get_mut(song)?.get_mut(i)?;
        region.name = match name.trim() {
            "" => region.label(),
            name => name.to_string(),
        };
        Some(region.name.clone())
    }

    /// Removes section `i`. Returns its name.
    pub fn remove(&mut self, song: &Path, i: usize) -> Option<String> {
        let list = self.0.get_mut(song)?;
        if i >= list.len() {
            return None;
        }
        let name = list.remove(i).name;
        if list.is_empty() {
            self.0.remove(song);
        }
        Some(name)
    }

    /// Where stepping to the next or previous section counts from. Next: the playhead,
    /// so a jump to a section inside a bigger loop goes on to the one after it. Previous:
    /// the loop's start while the playhead is in the loop with no section starting
    /// between them, so a section looped goes to the one before rather than to its own
    /// start; with a section starting in between (a bigger loop) the playhead, as without
    /// a loop. A loop left behind (the playhead moved before or past it) doesn't count.
    pub fn step_from(&self, song: &Path, looping: Loop, at: Duration, forward: bool) -> Duration {
        let (start, Some(end)) = (looping.start.unwrap_or_default(), looping.end) else { return at };
        let in_loop = start <= at + SAME && at <= end + SAME;
        let between = self.of(song).iter().any(|r| r.start > start + SAME && r.start <= at);
        if !forward && in_loop && !between { start } else { at }
    }

    /// The next region after `from` (see `step_from`), or the one before it.
    pub fn step(&self, song: &Path, from: Duration, forward: bool) -> Option<&Region> {
        let list = self.of(song);
        if forward {
            list.iter().find(|r| r.start > from + SAME)
        } else {
            list.iter().rev().find(|r| r.start + SAME < from)
        }
    }

    pub fn load(file: &Path) -> Regions {
        crate::state::load_json(file)
    }

    /// Saves through `state::write`, so not while a newer Odeion holds the data folder.
    pub fn store(&self, file: &Path) -> std::io::Result<()> {
        crate::state::write(file, &serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(secs: f64) -> Duration {
        Duration::from_secs_f64(secs)
    }

    fn region(name: &str, start: f64, end: f64) -> Region {
        Region { name: name.into(), start: s(start), end: Some(s(end)) }
    }

    fn looped(start: f64, end: f64) -> Loop {
        Loop { start: Some(s(start)), end: Some(s(end)), off: false }
    }

    #[test]
    fn only_a_later_section_prompts_for_the_second_edge() {
        let section = region("Bridge", 30., 45.);
        let mut looping = Loop::default();
        assert!(section.tip(looping).contains("set A or B"));
        looping.set_start(s(30.));
        assert!(section.tip(looping).contains("set A or B"));
        looping.set_start(s(10.));
        assert!(section.tip(looping).contains("loop from A to here"));
        looping.set_end(s(40.));
        assert!(section.tip(looping).contains("set A or B"));
    }

    #[test]
    fn dragging_anywhere_on_a_pin_moves_its_tip_by_the_same_distance() {
        let drag = |delta| drag_pin(s(12.), delta, s(10.), s(20.));
        assert_eq!(drag(0.), s(12.));
        assert_eq!(drag(-0.25), s(11.75));
        assert_eq!(drag(0.5), s(12.5));
        assert_eq!(drag(-5.), s(10.));
        assert_eq!(drag(10.), s(20.));
    }

    #[test]
    fn pin_tips_stay_on_their_times_at_edges_and_in_a_cluster() {
        let list = [0., 40., 43., 46., 100.].map(|at| Region { name: "A".into(), start: s(at), end: None });
        let layout = |i| pin_layout(&list, i, s(0.), s(100.), 400.);
        assert_eq!(layout(0), (24., 0.));
        assert_eq!(layout(2), (12., 6.));
        assert_eq!(layout(4), (24., 24.));
    }

    #[test]
    fn letters_survive_insertions_and_continue_past_z_per_recording() {
        let song = Path::new("song");
        let mut r = Regions::default();
        for i in 0..26 {
            assert_eq!(r.mark(song, s(30. - i as f64), ""), ((b'A' + i) as char).to_string());
        }
        assert_eq!(r.mark(song, s(31.), ""), "AA");
        assert_eq!(r.mark(song, s(30.), ""), "A");
        assert_eq!(r.mark(Path::new("other"), s(31.), ""), "A");
        r.rename(song, 0, "Bridge");
        assert_eq!(r.mark(song, s(32.), ""), "Z");
    }

    #[test]
    fn quick_marks_preserve_names_and_leave_other_recordings_alone() {
        let song = Path::new("song");
        let mut r = Regions::default();
        assert_eq!(r.mark(song, s(45.), ""), "A");
        assert_eq!(r.mark(song, s(45.), " Bridge "), "Bridge");
        assert_eq!(r.mark(song, s(45.002), ""), "Bridge");
        assert_eq!(r.of(song).len(), 1);
        assert!(r.of(Path::new("stems")).is_empty());
        assert_eq!(r.current(song, Loop::default(), s(44.)), None);
        assert_eq!(r.restart(song, Loop::default(), s(50.)), Some(s(45.)));
        assert_eq!(r.rename(song, 0, ""), Some("0:45".into()));
    }

    #[test]
    fn named_starts_follow_each_other_without_changing_saved_phrases() {
        let song = Path::new("song");
        let mut r = Regions::default();
        for (name, at) in [("Verse", 10.), ("Bridge", 30.), ("Solo", 50.)] {
            r.save(song, Region { name: name.into(), start: s(at), end: None });
        }
        r.save(song, region("Lick", 10., 14.));
        assert_eq!(r.end(song, &r.of(song)[0], s(60.)), s(30.));
        assert_eq!(r.end(song, &r.of(song)[3], s(60.)), s(60.));
        assert_eq!(r.current(song, Loop::default(), s(12.)), Some(1));
        assert_eq!(r.current(song, Loop::default(), s(30.)), Some(2));
        assert_eq!(Regions::between(r.of(song)[0].start, r.of(song)[3].start), Some(looped(10., 50.)));
        assert_eq!(Regions::between(s(50.), s(30.)), None);
        assert_eq!(Regions::between(s(10.), s(10.01)), None);
        assert_eq!(r.move_edge(song, 2, false, s(40.)), None);
        r.move_edge(song, 2, true, s(35.));
        assert_eq!(r.end(song, &r.of(song)[0], s(60.)), s(35.));
        r.remove(song, 2);
        assert_eq!(r.end(song, &r.of(song)[0], s(60.)), s(50.));
        assert_eq!(r.matching(song, looped(10., 14.)).unwrap().name, "Lick");
        let json = serde_json::to_value(&r).unwrap();
        assert_eq!(json["song"][0]["pin"], true);
        #[derive(Deserialize)]
        struct LegacyRegion {
            end: Duration,
        }
        let legacy: HashMap<PathBuf, Vec<LegacyRegion>> = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(legacy[song][0].end, s(10.) + MIN_LENGTH);
        assert_eq!(legacy[song][1].end, s(14.));
        let early: Region = serde_json::from_str(r#"{"name":"A","start":{"secs":10,"nanos":0}}"#).unwrap();
        assert_eq!(early.end, None);
        assert_eq!(json["song"][1]["end"]["secs"], 14);
        assert_eq!(serde_json::from_value::<Regions>(json).unwrap(), r);
    }

    #[test]
    fn regions_keep_song_order_and_the_same_stretch_is_renamed() {
        let song = Path::new("/m/song.mp3");
        let mut r = Regions::default();
        r.save(song, region("Solo", 90.0, 110.0));
        r.save(song, region("Intro", 0.0, 12.0));
        r.save(song, region("Verse", 12.0, 40.0));
        let names: Vec<&str> = r.of(song).iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["Intro", "Verse", "Solo"]);
        r.save(song, region("Outro solo", 90.002, 110.0));
        assert_eq!(r.of(song).len(), 3);
        assert_eq!(r.matching(song, looped(90.0, 110.0)).unwrap().name, "Outro solo");
        assert!(r.of(Path::new("/m/other.mp3")).is_empty());
    }

    #[test]
    fn a_section_renamed_keeps_its_stretch_and_an_empty_name_says_where() {
        let song = Path::new("/m/song.mp3");
        let mut r = Regions::default();
        r.save(song, region("Verse", 10.0, 20.0));
        assert_eq!(r.rename(song, 0, " Chorus "), Some("Chorus".into()));
        assert_eq!(r.of(song)[0], region("Chorus", 10.0, 20.0));
        assert_eq!(r.rename(song, 0, ""), Some(Region::default_name(s(10.0), s(20.0))));
        assert_eq!(r.rename(song, 1, "Gone"), None);
    }

    #[test]
    fn section_start_is_the_section_in_play_or_else_the_loop() {
        let song = Path::new("/m/song.mp3");
        let mut r = Regions::default();
        r.save(song, region("Verse", 10.0, 40.0));
        r.save(song, region("Lick", 20.0, 24.0));
        // The loop shrunk inside the verse: the verse, not where the loop starts.
        assert_eq!(r.restart(song, looped(30.0, 34.0), s(31.0)), Some(s(10.0)));
        assert_eq!(r.restart(song, Loop::default(), s(22.0)), Some(s(20.0)));
        assert_eq!(r.restart(song, looped(50.0, 60.0), s(55.0)), Some(s(50.0)));
        assert_eq!(r.restart(song, Loop::default(), s(55.0)), None);
    }

    #[test]
    fn a_loop_left_behind_doesnt_count_when_stepping() {
        let song = Path::new("/m/song.mp3");
        let mut r = Regions::default();
        for (name, a, b) in [("A", 10.0, 20.0), ("B", 20.0, 30.0)] {
            r.save(song, region(name, a, b));
        }
        // The loop is still A, the playhead back before it: next is A, not B.
        let from = r.step_from(song, looped(10.0, 20.0), s(4.0), true);
        assert_eq!(r.step(song, from, true).unwrap().name, "A");
        // In the loop: next is the one after the playhead, previous the one before the
        // loop's start, not A's own start.
        let from = r.step_from(song, looped(10.0, 20.0), s(19.0), true);
        assert_eq!(r.step(song, from, true).unwrap().name, "B");
        let from = r.step_from(song, looped(10.0, 20.0), s(19.0), false);
        assert!(r.step(song, from, false).is_none());
        assert_eq!(r.step_from(song, Loop::default(), s(25.0), false), s(25.0));
        // Jumped to B inside a bigger loop around both: next isn't B again.
        r.save(song, region("C", 30.0, 40.0));
        let from = r.step_from(song, looped(5.0, 35.0), s(20.0), true);
        assert_eq!(r.step(song, from, true).unwrap().name, "C");
        // And previous goes to A, not before the loop's start: just after B's start...
        let from = r.step_from(song, looped(5.0, 35.0), s(20.0), false);
        assert_eq!(r.step(song, from, false).unwrap().name, "A");
        // ...and partway into B it starts B again first, as without a loop.
        let from = r.step_from(song, looped(5.0, 35.0), s(25.0), false);
        assert_eq!(r.step(song, from, false).unwrap().name, "B");
    }

    #[test]
    fn stepping_goes_from_the_loop_or_playhead() {
        let song = Path::new("/m/song.mp3");
        let mut r = Regions::default();
        for (name, a, b) in [("A", 0.0, 10.0), ("B", 10.0, 20.0), ("C", 30.0, 40.0)] {
            r.save(song, region(name, a, b));
        }
        assert_eq!(r.step(song, s(10.0), true).unwrap().name, "C");
        assert_eq!(r.step(song, s(10.0), false).unwrap().name, "A");
        assert_eq!(r.step(song, s(25.0), false).unwrap().name, "B");
        assert!(r.step(song, s(30.0), true).is_none());
        assert!(r.step(song, s(0.0), false).is_none());
    }

    #[test]
    fn a_dragged_edge_keeps_the_name_the_order_and_a_length() {
        let song = Path::new("/m/song.mp3");
        let mut r = Regions::default();
        r.save(song, region("Verse", 10.0, 20.0));
        r.save(song, region("Solo", 30.0, 40.0));
        assert_eq!(r.move_edge(song, 1, true, s(5.0)), Some(0));
        let names: Vec<&str> = r.of(song).iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["Solo", "Verse"]);
        assert_eq!(r.of(song)[0], region("Solo", 5.0, 40.0));
        r.move_edge(song, 0, false, s(1.0));
        assert_eq!(r.of(song)[0], region("Solo", 5.0, 5.1));
        assert_eq!(r.move_edge(song, 7, true, s(1.0)), None);
    }

    #[test]
    fn the_current_section_is_the_loops_or_the_tightest_around_the_playhead() {
        let song = Path::new("/m/song.mp3");
        let mut r = Regions::default();
        r.save(song, region("Verse", 10.0, 40.0));
        r.save(song, region("Lick", 20.0, 24.0));
        r.save(song, region("Chorus", 40.0, 60.0));
        let none = Loop::default();
        assert_eq!(r.current(song, looped(40.0, 60.0), s(15.0)), Some(2));
        assert_eq!(r.current(song, looped(21.0, 22.0), s(21.5)), Some(1));
        assert_eq!(r.current(song, none, s(12.0)), Some(0));
        assert_eq!(r.current(song, none, s(70.0)), None);
    }

    #[test]
    fn removing_takes_one_section() {
        let song = Path::new("/m/song.mp3");
        let mut r = Regions::default();
        r.save(song, region("A", 0.0, 10.0));
        assert_eq!(r.remove(song, 3), None);
        assert_eq!(r.remove(song, 0), Some("A".into()));
        assert_eq!(r, Regions::default());
    }

    #[test]
    fn regions_survive_a_save() {
        let file = std::env::temp_dir().join(format!("odeion-regions-{}.json", std::process::id()));
        let mut r = Regions::default();
        r.save(Path::new("/m/a.mp3"), region("Solo", 1.5, 2.25));
        r.store(&file).unwrap();
        assert_eq!(Regions::load(&file), r);
        let _ = std::fs::remove_file(&file);
        assert_eq!(Region::default_name(s(20.0), s(24.0)), "0:20 to 0:24");
    }
}
