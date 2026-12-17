use super::*;
use crate::library::{Track, fold};
use lofty::{prelude::*, probe::Probe, tag::ItemKey};
use std::path::Path;

pub const LABELS: [&str; 6] = ["Title", "Artist", "Album", "Track", "Disc", "Year"];
type Fields = [String; 6];
pub fn uuid(v: &Value) -> Option<Uuid> {
    parse(v.as_str()?)
}
fn parse(s: &str) -> Option<Uuid> {
    Uuid::parse_str(s).ok().filter(|id| !id.is_nil() && s.len() == 36)
}
macro_rules! identity{
    ($($name:ident),*)=>{$(#[derive(Clone,Copy,Debug,PartialEq,Eq)]
        pub struct $name(pub Uuid);)*}
}
identity!(RecordingId, ReleaseTrackId, ReleaseId, ReleaseGroupId, AcoustId);
#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub struct Ids {
    pub recording: Option<RecordingId>,
    pub track: Option<ReleaseTrackId>,
    pub release: Option<ReleaseId>,
    pub group: Option<ReleaseGroupId>,
}
impl Ids {
    pub fn all(self) -> [Option<Uuid>; 4] {
        [self.recording.map(|v| v.0), self.track.map(|v| v.0), self.release.map(|v| v.0), self.group.map(|v| v.0)]
    }
}
#[derive(Clone)]
pub struct Local {
    pub path: PathBuf,
    pub stamp: tags::Stamp,
    pub ms: u64,
    pub embedded: Fields,
    pub shown: Fields,
    pub ids: Ids,
    pub problem: String,
    pub art: String,
    pub artist: String,
    pub codes: [String; 2],
    pub secondary: [bool; 6],
    pub secondary_only: bool,
}
fn number(n: Option<u32>) -> String {
    n.filter(|n| *n > 0).map(|n| n.to_string()).unwrap_or_default()
}
pub fn inspect(path: &Path, roots: &[PathBuf]) -> Result<Local, String> {
    let stamp = tags::stamp(path)?;
    let f = Probe::open(path).and_then(|p| p.read()).map_err(|e| e.to_string())?;
    let tag = f.primary_tag().or_else(|| f.first_tag());
    let hints = Track::from_path(crate::scan::root_of(roots, path), path, 0, 0);
    let mut embedded = Fields::default();
    let mut shown = [hints.title, hints.artist, hints.album, number(hints.number), String::new(), String::new()];
    let mut secondary = [false; 6];
    let mut artist = String::new();
    let mut codes = Default::default();
    let mut art = String::new();
    if let Some(t) = tag {
        let fields = |t: &lofty::tag::Tag| {
            [
                t.title().unwrap_or_default().into_owned(),
                t.artist().unwrap_or_default().into_owned(),
                t.album().unwrap_or_default().into_owned(),
                number(t.track()),
                number(t.disk()),
                t.date().map(|d| d.to_string()).unwrap_or_default(),
            ]
        };
        embedded = fields(t);
        for other in f.tags().iter().filter(|o| o.tag_type() != t.tag_type()) {
            for (i, s) in fields(other).iter().enumerate() {
                secondary[i] |= !s.is_empty() && s != &embedded[i];
            }
        }
        shown[1..].clone_from_slice(&embedded[1..]);
        if !embedded[0].is_empty() {
            shown[0] = embedded[0].clone()
        }
        artist = t.get_string(ItemKey::AlbumArtist).unwrap_or_default().into();
        codes = [ItemKey::Isrc, ItemKey::Barcode].map(|k| t.get_string(k).unwrap_or_default().to_owned());
        let pics = t.pictures();
        let count = |kind| pics.iter().filter(|p| p.pic_type() == kind).count();
        let front = count(lofty::picture::PictureType::CoverFront);
        let other = count(lofty::picture::PictureType::Other);
        if f.file_type() == lofty::file::FileType::Mp4 && !pics.is_empty() {
            art = format!("replaces all {} MP4 pictures", pics.len())
        } else if front + other > 0 {
            art = format!("replaces {front} Front and {other} Other")
        }
    }
    let mut problem = String::new();
    let [r, t, a, g] = tags::ID_KEYS.map(|key| {
        let mut value = None;
        for item in f.tags().iter().flat_map(|tag| tag.items()).filter(|i| i.key() == key) {
            let id = item.value().text().and_then(parse);
            if id.is_none() || value.is_some() && value != id {
                problem = format!("Invalid or conflicting {key:?}. Correct it before saving.")
            }
            value = id;
        }
        value
    });
    let ids = Ids {
        recording: r.map(RecordingId),
        track: t.map(ReleaseTrackId),
        release: a.map(ReleaseId),
        group: g.map(ReleaseGroupId),
    };
    if tags::stamp(path)? != stamp {
        return Err("File changed during inspection".into());
    }
    Ok(Local {
        path: path.into(),
        stamp,
        embedded,
        shown,
        ids,
        problem,
        ms: f.properties().duration().as_millis() as u64,
        artist,
        codes,
        art,
        secondary,
        secondary_only: tag.is_some() && f.primary_tag().is_none(),
    })
}

pub fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().trim().to_owned()
}
pub fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
pub fn credit(v: &Value) -> String {
    list(&v["artist-credit"])
        .iter()
        .map(|a| {
            let name = a["name"].as_str().or(a["artist"]["name"].as_str()).unwrap_or_default();
            format!("{}{}", name, a["joinphrase"].as_str().unwrap_or_default())
        })
        .collect::<String>()
        .trim()
        .into()
}
fn positive(v: &Value) -> String {
    number(v.as_u64().and_then(|n| n.try_into().ok()))
}
#[derive(Default, Clone, PartialEq)]
pub struct Remote {
    pub fields: Fields,
    pub ids: Ids,
    pub ms: u64,
    pub printed: String,
}
impl Remote {
    pub fn recording(v: &Value) -> Result<Self, String> {
        let id = uuid(&v["id"]).ok_or("Invalid recording ID")?;
        Ok(Self {
            fields: [text(&v["title"]), credit(v), String::new(), String::new(), String::new(), String::new()],
            ids: Ids { recording: Some(RecordingId(id)), ..Default::default() },
            ms: v["length"].as_u64().unwrap_or_default(),
            ..Default::default()
        })
    }
    pub fn label(&self) -> String {
        format!(
            "{} · {} {} — {} · {:.1}s",
            self.printed,
            self.fields[0],
            self.fields[1],
            self.fields[2],
            self.ms as f64 / 1000.
        )
    }
}
pub fn edition(v: &Value) -> Result<Vec<Remote>, String> {
    let release = ReleaseId(uuid(&v["id"]).ok_or("Invalid edition ID")?);
    let group = uuid(&v["release-group"]["id"]).map(ReleaseGroupId);
    let mut rows = vec![];
    let mut seen = std::collections::HashSet::new();
    for medium in list(&v["media"]) {
        for track in list(&medium["tracks"]) {
            let mut r = Remote::recording(&track["recording"])?;
            let id = uuid(&track["id"]).ok_or("Invalid release track ID")?;
            if !seen.insert(id) {
                return Err("Duplicate release track ID".into());
            }
            r.ids.track = Some(ReleaseTrackId(id));
            r.ids.release = Some(release);
            r.ids.group = group;
            for (i, s) in [text(&track["title"]), credit(track)].into_iter().enumerate() {
                if !s.is_empty() {
                    r.fields[i] = s
                }
            }
            r.fields[2] = text(&v["title"]);
            r.fields[3] = positive(&track["position"]);
            r.fields[4] = positive(&medium["position"]);
            r.fields[5] = number(text(&v["date"]).get(..4).and_then(|s| s.parse().ok()));
            r.ms = track["length"].as_u64().filter(|n| *n > 0).unwrap_or(r.ms);
            r.printed = format!("{} / {}", r.fields[4], text(&track["number"]));
            rows.push(r)
        }
    }
    if rows.is_empty() {
        return Err("No release tracks returned".into());
    }
    Ok(rows)
}
impl Local {
    pub fn compatible(&self, r: &Remote) -> bool {
        self.problem.is_empty()
            && self.ids.all().into_iter().zip(r.ids.all()).all(|(a, b)| {
                a.is_none() || a == b || r.ids.release.is_none() && b.is_none() && self.ids.recording == r.ids.recording
            })
    }
    pub fn plausible(&self, r: &Remote) -> bool {
        if !self.compatible(r) {
            return false;
        }
        if self.ids.track.is_some() {
            return self.ids.track == r.ids.track;
        }
        if self.ms > 0 && r.ms > 0 && self.ms.abs_diff(r.ms) > 2000 {
            return false;
        }
        if (3..=4).any(|i| !self.shown[i].is_empty() && self.shown[i] != r.fields[i]) {
            return false;
        }
        let length = self.ms > 0 && r.ms > 0;
        if self.ids.recording.is_some() {
            return length || !self.shown[3].is_empty();
        }
        length && (0..2).all(|i| !fold(&self.shown[i]).is_empty() && fold(&self.shown[i]) == fold(&r.fields[i]))
    }
    pub fn name(&self) -> String {
        self.path.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }
}
/// Only a sole candidate in both directions. No row order or nearest-duration tie break.
pub fn assign(files: &[Local], tracks: &[Remote]) -> Vec<Option<usize>> {
    let mut out = vec![None; files.len()];
    let mut used = vec![false; tracks.len()];
    for priority in 0..3 {
        let mut counts = vec![0; tracks.len()];
        let mut candidates = vec![];
        for (i, f) in files.iter().enumerate() {
            let rank = if f.ids.track.is_some() {
                0
            } else if f.ids.recording.is_some() {
                1
            } else {
                2
            };
            if rank != priority {
                continue;
            }
            let mut hits = vec![];
            for (j, r) in tracks.iter().enumerate() {
                if !used[j] && f.plausible(r) {
                    counts[j] += 1;
                    hits.push(j)
                }
            }
            if let [j] = hits.as_slice() {
                candidates.push((i, *j))
            }
        }
        for (i, j) in candidates {
            if counts[j] == 1 {
                out[i] = Some(j);
                used[j] = true
            }
        }
    }
    out
}

#[derive(Clone, Default)]
pub struct Patch {
    pub skipped: bool,
    pub row: Option<usize>,
    pub values: Fields,
    pub selected: [bool; 6],
    pub ids: bool,
    pub cover: bool,
    pub acknowledge: bool,
}
impl Patch {
    pub fn new(f: &Local, j: usize, r: &Remote, draft: &[Option<String>; 6], suggest: bool) -> Self {
        let selected = std::array::from_fn(|i| {
            suggest && f.embedded[i].is_empty() && !f.secondary[i] && draft[i].is_none() && !r.fields[i].is_empty()
        });
        Self { row: Some(j), values: r.fields.clone(), selected, ..Default::default() }
    }
    pub fn losses(&self, f: &Local) -> String {
        (0..=5)
            .filter(|&i| {
                !self.selected[i] && !f.shown[i].is_empty() && (f.secondary_only || (i > 0 && f.embedded[i].is_empty()))
            })
            .map(|i| format!("{} {}", LABELS[i], f.shown[i]))
            .collect::<Vec<_>>()
            .join(", ")
    }
    pub fn edit(&self, f: &Local, tracks: &[Remote]) -> Result<tags::Edit, String> {
        let mut edit = tags::Edit::default();
        for (i, s) in self.values.iter().enumerate() {
            let s = s.trim();
            if !self.selected[i] || s.is_empty() || !f.secondary_only && s == f.embedded[i] {
                continue;
            }
            match i {
                0 => edit.title = Some(s.into()),
                1 => edit.artist = Some(s.into()),
                2 => edit.album = Some(s.into()),
                _ => {
                    let n = s
                        .parse::<u32>()
                        .ok()
                        .filter(|n| *n > 0 && (i != 5 || *n <= 9999))
                        .ok_or("Expected a positive number")?;
                    if !f.secondary_only && f.embedded[i].parse::<u32>() == Ok(n) {
                        continue;
                    }
                    let dest = match i {
                        3 => &mut edit.track,
                        4 => &mut edit.disc,
                        _ => &mut edit.year,
                    };
                    *dest = Some(Some(n))
                }
            }
        }
        if let Some(j) = self.row {
            let r = &tracks[j];
            if !f.compatible(r) {
                return Err("Conflicting IDs".into());
            }
            if self.ids {
                let old = f.ids.all();
                let ids = r.ids.all();
                edit.ids = std::array::from_fn(|i| ids[i].filter(|_| old[i].is_none()))
            }
        }
        if (self.cover || edit != tags::Edit::default()) && !self.acknowledge && !self.losses(f).is_empty() {
            return Err(format!("Review display losses for {}", f.name()));
        }
        Ok(edit)
    }
}
