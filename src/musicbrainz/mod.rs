//! A lookup belongs to one frozen selection. Dropping its receiver discards even
//! a reply that raced cancellation. Nothing here writes a song.
mod acoustid;
mod api;
mod proposal;
mod sheet;
use crate::tags;
use api::Query;
use proposal::*;
use serde_json::Value;
pub use sheet::{Click, Line};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};
use uuid::Uuid;

#[derive(Clone)]
struct Art {
    id: Uuid,
    bytes: Arc<Vec<u8>>,
    image: Arc<gpui::Image>,
    source: String,
}
pub struct Change {
    pub path: PathBuf,
    pub stamp: tags::Stamp,
    pub edit: tags::Edit,
    pub cover: Option<Arc<Vec<u8>>>,
}
#[derive(Clone)]
enum Page {
    Search,
    Results(Query, Vec<Value>, Option<usize>),
    Recording(Value),
    Review,
    Pick,
    Audio,
    Hits(acoustid::Hits),
    Confirm,
}
#[derive(Clone)]
enum Action {
    Query(Query, usize),
    Search(bool),
    Input(usize),
    Include(usize),
    Toggle(usize),
    Expand(usize),
    Details,
    Use(usize, String),
    Assign(Option<usize>),
    Pick,
    Recording,
    File(usize),
    Cover(Uuid, bool),
    Art,
    Ids,
    Loss,
    Audio,
    Identify,
    Disconnect,
    Back,
    None,
}
enum Reply {
    Files(Vec<Local>),
    Added(usize, Vec<Local>),
    Data(Query, usize, Value),
    Art(Art),
    Hits(acoustid::Hits),
    Notice(String),
}
struct Job {
    stop: api::Cancel,
    rx: mpsc::Receiver<Result<Reply, String>>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed)
    }
}
pub struct Lookup {
    files: Vec<Local>,
    roots: Vec<PathBuf>,
    discs: Vec<(PathBuf, Vec<PathBuf>)>,
    tracks: Vec<Remote>,
    patches: Vec<Patch>,
    draft: [Option<String>; 6],
    manual_cover: bool,
    file: usize,
    terms: [String; 3],
    page: Page,
    history: Vec<(Page, usize)>,
    job: Option<Job>,
    art: Option<Art>,
    editing: Option<(usize, String)>,
    expanded: bool,
    details: bool,
    comparing: bool,
    saved: std::collections::HashMap<Uuid, (Vec<Remote>, Vec<Patch>)>,
    pub at: usize,
    pub message: String,
    pub close: bool,
    source: String,
}
fn summary(v: &Value) -> String {
    let mut parts = vec![
        text(&v["title"]),
        credit(v),
        text(&v["disambiguation"]),
        text(&v["country"]),
        text(&v["date"]),
        text(&v["barcode"]),
    ];
    for l in list(&v["label-info"]) {
        parts.extend([text(&l["label"]["name"]), text(&l["catalog-number"])])
    }
    for m in list(&v["media"]) {
        parts.push(format!("{} {} tracks", text(&m["format"]), m["track-count"]))
    }
    if let Some(len) = v["length"].as_u64() {
        parts.push(format!("{:.1}s", len as f64 / 1000.))
    }
    parts.retain(|s| !s.is_empty());
    parts.join(" · ")
}
fn visible(s: &str) -> &str {
    if s.is_empty() { "—" } else { s }
}
fn read_selection(paths: Vec<PathBuf>, roots: &[PathBuf], stop: &api::Cancel) -> Result<Vec<Local>, String> {
    paths
        .into_iter()
        .map(|p| {
            api::active(stop)?;
            inspect(&p, roots).map_err(|e| format!("{} · {e}", p.file_name().unwrap_or_default().to_string_lossy()))
        })
        .collect()
}

fn sibling_disc(a: &std::path::Path, b: &std::path::Path) -> bool {
    fn disc(folder: &std::path::Path) -> bool {
        let name = folder.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        ["cd", "disc", "disk"]
            .iter()
            .any(|prefix| name.strip_prefix(prefix).is_some_and(|s| s.trim().parse::<u16>().is_ok_and(|n| n > 0)))
    }
    matches!((a.parent(),b.parent()),(Some(x),Some(y)) if x!=y&&x.parent()==y.parent()&&disc(x)&&disc(y))
}

impl Lookup {
    pub fn new(sheet: &tags::Sheet, roots: Vec<PathBuf>) -> Self {
        let mut draft: [Option<String>; 6] = Default::default();
        for r in &sheet.rows {
            if r.changed() {
                draft[r.field as usize] = Some(r.value.clone())
            }
        }
        let mut s = Self {
            files: vec![],
            roots: roots.clone(),
            discs: vec![],
            tracks: vec![],
            patches: vec![],
            draft,
            manual_cover: sheet.cover.is_some(),
            file: 0,
            terms: Default::default(),
            page: Page::Search,
            history: vec![],
            job: None,
            art: None,
            editing: None,
            expanded: false,
            details: false,
            comparing: false,
            saved: Default::default(),
            at: 0,
            message: String::new(),
            close: false,
            source: String::new(),
        };
        let paths = sheet.songs.clone();
        s.run(move |stop| read_selection(paths, &roots, stop).map(Reply::Files));
        s
    }
    pub fn offer_discs(&mut self, first: &crate::library::Track, others: impl Iterator<Item = PathBuf>) {
        for path in others {
            let Some(folder) = path.parent() else { continue };
            if !sibling_disc(&first.path, &path) {
                continue;
            }
            if let Some((_, files)) = self.discs.iter_mut().find(|(d, _)| d == folder) {
                files.push(path)
            } else {
                self.discs.push((folder.into(), vec![path]))
            }
        }
    }
    fn run(&mut self, f: impl FnOnce(&api::Cancel) -> Result<Reply, String> + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        self.job = Some(Job { rx, stop: stop.clone() });
        self.message = "Working…   Esc cancels".into();
        std::thread::spawn(move || {
            let _ = tx.send(f(&stop));
        });
    }
    pub fn poll(&mut self) -> bool {
        let Some(job) = &self.job else { return false };
        let result = match job.rx.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(_) => Err("Lookup stopped".into()),
        };
        self.job = None;
        self.message.clear();
        if let Err(e) = result.and_then(|r| self.receive(r)) {
            self.message = e
        }
        self.at = self.at.min(self.actions().len().saturating_sub(1));
        true
    }
    fn push(&mut self, p: Page) {
        self.history.push((std::mem::replace(&mut self.page, p), self.at));
        self.at = 0;
    }
    pub fn back(&mut self) {
        self.message.clear();
        if self.editing.take().is_some() {
            return;
        }
        if self.job.take().is_some() && !self.files.is_empty() {
            return;
        }
        if self.comparing && self.reviewing() {
            self.comparing = false;
            return;
        }
        if self.reviewing() {
            self.remember()
        }
        if let Some((p, i)) = self.history.pop() {
            self.page = p;
            self.at = i
        } else {
            self.close = true
        }
    }
    fn receive(&mut self, r: Reply) -> Result<(), String> {
        match r {
            Reply::Files(files) => {
                let f = files.first().ok_or("Empty selection")?;
                let artist = if !f.artist.is_empty() {
                    f.artist.clone()
                } else if files.iter().all(|other| other.shown[1] == f.shown[1]) {
                    f.shown[1].clone()
                } else {
                    String::new()
                };
                self.terms = [f.shown[0].clone(), artist, f.shown[2].clone()];
                self.patches = vec![Patch::default(); files.len()];
                self.files = files;
            }
            Reply::Added(i, files) => {
                self.discs.remove(i);
                self.saved.clear();
                self.files.extend(files);
                self.patches.resize(self.files.len(), Patch::default());
                self.at = 0;
            }
            Reply::Notice(s) => self.message = s,
            Reply::Hits(h) => self.push(Page::Hits(h)),
            Reply::Art(a) => {
                self.art = Some(a);
                for p in &mut self.patches {
                    p.cover = false
                }
                if !matches!(self.page, Page::Review) {
                    self.tracks.clear();
                    self.patches.fill(Patch::default());
                    self.source = "Artwork only".into();
                    self.expanded = true;
                    self.push(Page::Review);
                    self.focus_file()
                }
                self.message = "Preview loaded. Select cover for each file.".into()
            }
            Reply::Data(Query::Release(_), _, v) => {
                let tracks = edition(&v)?;
                let switching = self.reviewing();
                if switching {
                    self.remember()
                }
                let id = tracks[0].ids.release.unwrap().0;
                self.patches = self
                    .saved
                    .remove(&id)
                    .filter(|(previous, _)| previous == &tracks)
                    .map(|(_, patches)| patches)
                    .unwrap_or_else(|| {
                        assign(&self.files, &tracks)
                            .into_iter()
                            .enumerate()
                            .map(|(i, j)| {
                                j.map(|j| Patch::new(&self.files[i], j, &tracks[j], &self.draft, true))
                                    .unwrap_or_default()
                            })
                            .collect()
                    });
                self.source = summary(&v);
                if self.files.iter().any(|l| !tracks.iter().any(|r| l.compatible(r))) {
                    self.message = "Some files have conflicting IDs. They remain unmatched.".into()
                }
                if switching && self.art.is_some() {
                    self.message.push_str(" Preview the cover for this edition before adding it.");
                }
                self.tracks = tracks;
                self.art = None;
                if !switching {
                    self.push(Page::Review);
                    self.expanded = false;
                    self.comparing = false
                }
                self.focus_file();
            }
            Reply::Data(Query::Recording(_), _, v) => {
                Remote::recording(&v)?;
                self.push(Page::Recording(v))
            }
            Reply::Data(q, offset, v) => {
                let key = if matches!(q, Query::Search(true, _)) { "recording" } else { "release" };
                let batch = v[format!("{key}s")].as_array().ok_or("Invalid result list")?;
                let mut all = if offset > 0
                    && let Page::Results(_, rows, _) = &self.page
                {
                    rows.clone()
                } else {
                    vec![]
                };
                let old = all.len();
                for item in batch {
                    if uuid(&item["id"]).is_some() && !all.iter().any(|a| a["id"] == item["id"]) {
                        all.push(item.clone())
                    }
                }
                if all.is_empty() {
                    return Err("No matches. Try removing the artist or changing the title.".into());
                }
                let total = v["count"].as_u64().or(v[format!("{key}-count")].as_u64()).unwrap_or(u64::MAX);
                let next = offset + batch.len();
                let more = (all.len() > old && (next as u64) < total).then_some(next);
                let p = Page::Results(q, all, more);
                if offset == 0 {
                    self.push(p)
                } else {
                    self.page = p;
                    self.at = old.saturating_sub(usize::from(more.is_none()))
                }
            }
        }
        Ok(())
    }
    pub fn heading(&self) -> String {
        let Some(f) = self.files.get(self.file) else { return "Reading tags".into() };
        let folder = f.path.parent().and_then(|p| p.file_name()).unwrap_or_default().to_string_lossy();
        let scope =
            format!("{} of {} · {folder}/{} · {:.1}s", self.file + 1, self.files.len(), f.name(), f.ms as f64 / 1000.);
        match &self.page {
            Page::Search => format!("{scope} · Edit search terms before sending them to MusicBrainz"),
            Page::Review | Page::Pick => {
                let n = self.patches.iter().filter(|p| p.row.is_some()).count();
                format!(
                    "{scope} · {n}/{} files matched · {n}/{} tracks used\n{}",
                    self.files.len(),
                    self.tracks.len(),
                    self.source
                )
            }
            Page::Audio => format!(
                "{scope}\nAcoustID receives a fingerprint and full duration and can associate this lookup with you. No audio or path is sent."
            ),
            Page::Confirm => format!(
                "Save changes to {} of {} files? Select a file to review it. Unselected manual drafts will be discarded on Save.",
                self.changes().map_or(0, |c| c.len()),
                self.files.len()
            ),
            Page::Results(_, items, _) => format!("{scope} · {} results", items.len()),
            Page::Recording(v) => summary(v),
            _ => format!("{scope} · Select a result to inspect it"),
        }
    }
    pub fn image(&self) -> Option<Arc<gpui::Image>> {
        self.art.as_ref().filter(|_| matches!(self.page, Page::Review)).map(|a| a.image.clone())
    }
    pub fn final_page(&self) -> bool {
        matches!(self.page, Page::Confirm)
    }
    #[cfg(test)]
    pub fn rows(&self) -> Vec<String> {
        self.actions().into_iter().map(|(s, _)| s).collect()
    }
    fn actions(&self) -> Vec<(String, Action)> {
        use Action::*;
        let mut rows = vec![];
        let mut add = |s: String, a| rows.push((s, a));
        if self.job.is_some() || self.files.is_empty() {
            return vec![("Back".into(), Back)];
        }
        let f = &self.files[self.file];
        let p = &self.patches[self.file];
        let query = |q| Action::Query(q, 0);
        match &self.page {
            Page::Search => {
                if !f.problem.is_empty() {
                    add(f.problem.clone(), None)
                }
                if self.files.iter().any(|other| {
                    other.ids.release.is_some() && f.ids.release.is_some() && other.ids.release != f.ids.release
                }) {
                    add("Different release IDs in this selection. Conflicting files will stay unmatched.".into(), None)
                }
                if let Some(id) = f.ids.release {
                    add(format!("Open release {}", id.0), query(api::Query::Release(id)));
                    add(format!("Find front cover only · {}", id.0), Cover(id.0, false))
                }
                if let Some(id) = f.ids.track {
                    add(format!("Find edition by release track {}", id.0), query(api::Query::Browse("track", id.0)))
                }
                if let Some(id) = f.ids.recording {
                    add(format!("Open recording {}", id.0), query(api::Query::Recording(id)))
                }
                if let Some(id) = f.ids.group {
                    add(format!("Browse release group {}", id.0), query(api::Query::Browse("release-group", id.0)))
                }
                for (i, label) in ["Song", "Artist", "Album"].iter().enumerate() {
                    add(format!("{label}    {}", visible(&self.terms[i])), Input(i))
                }
                add("Search editions by album and artist".into(), Search(false));
                add("Search recordings by song and artist".into(), Search(true));
                for (i, field) in ["isrc", "barcode"].iter().enumerate() {
                    let code = &f.codes[i];
                    if !code.is_empty() {
                        add(
                            format!("Search {field} · {code}"),
                            query(api::Query::Search(i == 0, api::term(field, code))),
                        )
                    }
                }
                add("Identify by audio…".into(), Audio);
                for (i, (folder, paths)) in self.discs.iter().enumerate() {
                    add(
                        format!(
                            "Include {} · {} more files",
                            folder.file_name().unwrap_or_default().to_string_lossy(),
                            paths.len()
                        ),
                        Include(i),
                    )
                }
                for (i, l) in self.files.iter().enumerate() {
                    add(format!("Inspect file {} · {}", i + 1, l.name()), File(i))
                }
            }
            Page::Results(q, items, more) => {
                for item in items {
                    let id = uuid(&item["id"]).unwrap();
                    let next = if matches!(q, api::Query::Search(true, _)) {
                        api::Query::Recording(RecordingId(id))
                    } else {
                        api::Query::Release(ReleaseId(id))
                    };
                    add(format!("{} · {id}", summary(item)), query(next))
                }
                if let Some(n) = more {
                    add("More results".into(), Action::Query(q.clone(), *n))
                }
            }
            Page::Recording(v) => {
                let id = uuid(&v["id"]).unwrap();
                add(format!("Review recording only · {id}"), Recording);
                add("Browse editions containing this recording".into(), query(api::Query::Browse("recording", id)))
            }
            Page::Review => {
                let album = self.files.len() > 1;
                if album {
                    for i in 0..self.files.len() {
                        add(self.files[i].name(), Expand(i));
                        if self.expanded && i == self.file {
                            break;
                        }
                    }
                    if !self.expanded {
                        return rows;
                    }
                }
                if !f.problem.is_empty() {
                    add(f.problem.clone(), None)
                }
                if !self.tracks.is_empty() {
                    let label = p
                        .row
                        .map(|j| self.tracks[j].label())
                        .unwrap_or_else(|| "Unmatched · choose a track or skip".into());
                    add(label, Pick);
                }
                if let Some(j) = p.row {
                    let r = &self.tracks[j];
                    for i in 0..6 {
                        add(LABELS[i].into(), Toggle(i));
                        if let Some(d) = &self.draft[i] {
                            add(format!("Use manual {} · {}", LABELS[i], visible(d)), Use(i, d.clone()))
                        }
                    }
                    if f.ids.all().iter().zip(r.ids.all()).any(|(old, new)| old.is_none() && new.is_some()) {
                        add("Add missing MusicBrainz IDs".into(), Ids);
                    }
                    add(if self.details { "Hide identifiers" } else { "Show identifiers" }.into(), Details);
                    if self.details {
                        for (name, id) in
                            ["Recording", "Release track", "Release", "Release group"].iter().zip(r.ids.all())
                        {
                            if let Some(id) = id {
                                add(format!("{name} · {id}"), None)
                            }
                        }
                    }
                }
                if let Some(r) = self.tracks.first() {
                    if let Some(id) = r.ids.release {
                        add("Preview front cover".into(), Cover(id.0, false))
                    }
                    if let Some(id) = r.ids.group {
                        add("Preview cover from another edition".into(), Cover(id.0, true))
                    }
                }
                if let Some(a) = &self.art {
                    add(format!("Cover · {} · {}", if f.art.is_empty() { "add front" } else { &f.art }, a.source), Art)
                }
                if self.manual_cover {
                    add("Manual cover pending · Back to Edit info to save it".into(), None)
                }
                let from = if f.secondary_only { "secondary tag" } else { "path" };
                for i in 0..6 {
                    if p.selected[i]
                        && (f.secondary_only || f.embedded[i].is_empty())
                        && p.values[i] == f.shown[i]
                        && !p.values[i].is_empty()
                        && p.row.is_none()
                    {
                        add(format!("Include {} from {from} · {}", LABELS[i], f.shown[i]), Toggle(i))
                    }
                }
                let losses = p.losses(f);
                if !losses.is_empty() {
                    add(format!("Allow these to disappear from the library display · {losses}"), Loss);
                    for i in 0..6 {
                        if !p.selected[i]
                            && (f.secondary_only || (i > 0 && f.embedded[i].is_empty()))
                            && !f.shown[i].is_empty()
                        {
                            add(
                                format!("Include {} from {from} · {}", LABELS[i], f.shown[i]),
                                Use(i, f.shown[i].clone()),
                            )
                        }
                    }
                }
                if album {
                    for i in self.file + 1..self.files.len() {
                        add(self.files[i].name(), Expand(i))
                    }
                }
            }
            Page::Pick => {
                add("Skip this file".into(), Assign(Option::None));
                for (j, r) in self.tracks.iter().enumerate() {
                    let issue = if !f.compatible(r) {
                        "Conflicting IDs"
                    } else if self.patches.iter().enumerate().any(|(i, p)| i != self.file && p.row == Some(j)) {
                        "Already assigned"
                    } else {
                        ""
                    };
                    add(format!("{}   {issue}", r.label()), if issue.is_empty() { Assign(Some(j)) } else { None })
                }
            }
            Page::Audio => {
                if acoustid::available() {
                    add("Identify this song now".into(), Identify);
                    add("Enter or paste user key · save in system credential store".into(), Input(6))
                } else {
                    add("Identification unavailable · requires Odeion app key and native credential store".into(), None)
                }
                add("Disconnect AcoustID".into(), Disconnect)
            }
            Page::Hits(h) => {
                for (id, s) in h {
                    add(s.clone(), query(api::Query::Recording(*id)))
                }
            }
            Page::Confirm => {
                for (i, (l, patch)) in self.files.iter().zip(&self.patches).enumerate() {
                    if patch.skipped {
                        add(format!("{} · Skipped", l.name()), File(i));
                        continue;
                    }
                    let mut fields = vec![];
                    for k in 0..6 {
                        if patch.selected[k] && (l.secondary_only || patch.values[k] != l.embedded[k]) {
                            fields.push(format!("{} {} → {}", LABELS[k], visible(&l.embedded[k]), patch.values[k]))
                        }
                    }
                    if patch.ids
                        && let Some(j) = patch.row
                    {
                        for ((name, old), id) in ["Recording", "Track", "Release", "Group"]
                            .iter()
                            .zip(l.ids.all())
                            .zip(self.tracks[j].ids.all())
                        {
                            if old.is_none()
                                && let Some(id) = id
                            {
                                fields.push(format!("{name} ID {id}"))
                            }
                        }
                    }
                    if patch.cover {
                        fields.push(format!("Cover {}", l.art))
                    }
                    let losses = patch.losses(l);
                    if fields.is_empty() {
                        fields.push("Skip".into())
                    } else if !losses.is_empty() {
                        fields.push(format!("Display loses {losses}"))
                    }
                    add(format!("{} · {}", l.name(), fields.join(" · ")), File(i))
                }
            }
        }
        if let Some((i, value)) = &self.editing
            && self.at < rows.len()
        {
            let label = if *i == 6 {
                "User key"
            } else if matches!(self.page, Page::Search) {
                ["Song", "Artist", "Album"][*i]
            } else {
                LABELS[*i]
            };
            rows[self.at].0 = format!("{label}    {}▏", if *i == 6 { "•".repeat(value.len()) } else { value.clone() })
        }
        rows
    }
    pub fn activate(&mut self, at: usize) {
        if self.editing.is_some() {
            self.finish();
            return;
        }
        let Some((_, a)) = self.actions().into_iter().nth(at) else { return };
        self.at = at;
        self.message.clear();
        let f = self.files.get(self.file);
        if matches!(a, Action::Toggle(_) | Action::Use(..) | Action::Ids | Action::Art) {
            self.patches[self.file].skipped = false;
        }
        match a {
            Action::Back => self.back(),
            Action::None => {}
            Action::Query(q, n) => self.run(move |stop| q.load(n, stop).map(|v| Reply::Data(q, n, v))),
            Action::Search(rec) => {
                let term = self.terms[if rec { 0 } else { 2 }].trim();
                if term.is_empty() {
                    self.message = "Enter a title first".into();
                    return;
                }
                if [term, self.terms[1].as_str()]
                    .iter()
                    .any(|v| v.starts_with('/') || v.starts_with("~/") || v.contains(":\\") || v.starts_with("\\"))
                {
                    self.message = "Remove file paths from search terms".into();
                    return;
                }
                let mut s = api::term(if rec { "recording" } else { "release" }, term);
                if !self.terms[1].trim().is_empty() {
                    s += &format!(" AND {}", api::term("artist", self.terms[1].trim()))
                }
                let q = Query::Search(rec, s);
                self.run(move |stop| q.load(0, stop).map(|v| Reply::Data(q, 0, v)))
            }
            Action::Include(i) => {
                let paths = self.discs[i].1.clone();
                let roots = self.roots.clone();
                self.run(move |stop| read_selection(paths, &roots, stop).map(|files| Reply::Added(i, files)))
            }
            Action::Expand(i) => {
                self.expanded = self.file != i || !self.expanded;
                self.file = i;
                self.details = false;
                self.focus_file();
            }
            Action::Details => self.details = !self.details,
            Action::File(i) => {
                if self.final_page() {
                    self.back()
                }
                self.file = i;
                self.at = 0;
                if self.reviewing() {
                    self.expanded = true;
                    self.focus_file()
                }
                if matches!(self.page, Page::Search) {
                    let l = &self.files[i];
                    self.terms = [l.shown[0].clone(), l.shown[1].clone(), l.shown[2].clone()]
                }
            }
            Action::Recording => {
                let Page::Recording(v) = &self.page else { return };
                let r = Remote::recording(v).unwrap();
                self.source = summary(v);
                self.expanded = true;
                self.patches.fill(Patch::default());
                let l = f.unwrap();
                if l.compatible(&r) {
                    self.patches[self.file] = Patch::new(l, 0, &r, &self.draft, l.ids.recording == r.ids.recording)
                } else {
                    self.message = "Conflicting IDs · recording cannot be applied".into()
                }
                self.tracks = vec![r];
                self.art = None;
                self.push(Page::Review);
                self.focus_file()
            }
            Action::Pick => self.push(Page::Pick),
            Action::Assign(row) => {
                self.patches[self.file] =
                    row.map(|j| Patch::new(f.unwrap(), j, &self.tracks[j], &self.draft, false)).unwrap_or_default();
                self.back()
            }
            Action::Input(i) => self.editing = Some((i, if i == 6 { String::new() } else { self.terms[i].clone() })),
            Action::Toggle(i) => {
                let p = &mut self.patches[self.file];
                if p.values[i].is_empty() {
                    self.editing = Some((i, String::new()))
                } else {
                    p.selected[i] = !p.selected[i];
                    p.acknowledge = false
                }
            }
            Action::Use(i, value) => self.set(i, value),
            Action::Cover(id, group) => self.run(move |stop| api::cover(id, group, stop).map(Reply::Art)),
            Action::Art => {
                let l = f.unwrap();
                if !l.problem.is_empty()
                    || (!self.tracks.is_empty() && !self.tracks.iter().any(|r| l.compatible(r)))
                    || self.tracks.is_empty() && l.ids.release.map(|id| id.0) != self.art.as_ref().map(|a| a.id)
                {
                    self.message = "Conflicting edition".into();
                    return;
                }
                let p = &mut self.patches[self.file];
                p.cover = !p.cover
            }
            Action::Ids => {
                let p = &mut self.patches[self.file];
                p.ids = !p.ids
            }
            Action::Loss => {
                let p = &mut self.patches[self.file];
                p.acknowledge = !p.acknowledge
            }
            Action::Audio => self.push(Page::Audio),
            Action::Identify => {
                let l = f.unwrap().clone();
                self.run(move |stop| acoustid::identify(&l, stop).map(Reply::Hits))
            }
            Action::Disconnect => self.run(|_| acoustid::change(None).map(Reply::Notice)),
        }
        if self.job.is_none() {
            self.at = self.at.min(self.actions().len().saturating_sub(1))
        }
    }
    fn set(&mut self, i: usize, value: String) {
        let p = &mut self.patches[self.file];
        p.skipped = false;
        p.values[i] = value.trim().to_owned();
        p.selected[i] = !p.values[i].is_empty();
        p.acknowledge = false
    }
    fn finish(&mut self) {
        if let Some((i, value)) = self.editing.take() {
            if i == 6 {
                self.run(move |_| acoustid::change(Some(value)).map(Reply::Notice))
            } else if matches!(self.page, Page::Search) {
                self.terms[i] = value
            } else {
                self.set(i, value)
            }
        }
    }
    pub fn key(&mut self, key: &str, typed: Option<String>) {
        if key == "escape" {
            return self.back();
        }
        if self.job.is_some() {
            return;
        }
        if self.editing.is_none() && self.reviewing() {
            match key {
                "space" => return self.click(Click::Check(self.at)),
                "left" | "right" if self.editions().len() > 1 => {
                    let choices = self.editions();
                    let at = choices.iter().position(|e| e.2).unwrap_or(0);
                    let next = if key == "left" { at.saturating_sub(1) } else { (at + 1).min(choices.len() - 1) };
                    return self.click(Click::Edition(next));
                }
                "enter" => return self.click(Click::Open(self.at)),
                _ => {}
            }
        }
        if key == "enter" {
            return self.activate(self.at);
        }
        if let Some((_, s)) = &mut self.editing {
            if key == "backspace" {
                s.pop();
            } else if let Some(t) = typed {
                s.push_str(&t)
            }
            return;
        }
        let rows = self.actions();
        let last = rows.len().saturating_sub(1);
        match key {
            "up" => self.at = self.at.saturating_sub(1),
            "down" | "tab" => self.at = (self.at + 1).min(last),
            "pageup" => self.at = self.at.saturating_sub(8),
            "pagedown" => self.at = (self.at + 8).min(last),
            _ => {
                if let Some((_, Action::Input(i) | Action::Toggle(i))) = rows.get(self.at)
                    && *i != 6
                {
                    if key == "backspace" {
                        self.editing = Some((*i, String::new()))
                    } else if let Some(t) = typed {
                        self.editing = Some((*i, t))
                    }
                }
            }
        }
    }
    pub fn changes(&self) -> Result<Vec<Change>, String> {
        let mut out = vec![];
        for (f, p) in self.files.iter().zip(&self.patches) {
            if p.skipped {
                continue;
            }
            let edit = p.edit(f, &self.tracks)?;
            if edit != tags::Edit::default() || p.cover {
                if !f.problem.is_empty() {
                    return Err(f.problem.clone());
                }
                let cover =
                    if p.cover { Some(self.art.as_ref().ok_or("Missing artwork")?.bytes.clone()) } else { None };
                out.push(Change { path: f.path.clone(), stamp: f.stamp.clone(), edit, cover })
            }
        }
        if out.is_empty() {
            return Err("Select at least one change".into());
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests;
