//! Rows share their indices with the keyboard map, including the expanded file.
use super::*;

pub enum Line {
    Song {
        name: String,
        duration: String,
        changes: String,
        matched: bool,
        included: bool,
        open: bool,
    },
    Field {
        name: &'static str,
        current: String,
        value: String,
        checked: bool,
        editing: bool,
        warning: &'static str,
        first: bool,
    },
    Option(String, bool),
    Input(&'static str, String),
    Result(String, String),
    Text(String, bool),
}
#[derive(Clone, Copy)]
pub enum Click {
    Open(usize),
    Check(usize),
    Review,
    Compare,
    Edition(usize),
    Search,
    Back,
}

fn time(ms: u64) -> String {
    let seconds = (ms + 500) / 1000;
    if seconds == 0 { "—".into() } else { format!("{}:{:02}", seconds / 60, seconds % 60) }
}
impl Patch {
    fn count(&self, l: &Local) -> usize {
        if self.skipped {
            return 0;
        }
        (0..6).filter(|&i| self.selected[i] && (l.secondary_only || l.embedded[i] != self.values[i])).count()
            + usize::from(self.ids)
            + usize::from(self.cover)
    }
}
impl Lookup {
    pub fn reviewing(&self) -> bool {
        matches!(self.page, Page::Review) && self.job.is_none()
    }
    pub fn album(&self) -> bool {
        self.files.len() > 1
    }
    pub fn comparing(&self) -> bool {
        self.reviewing() && self.comparing
    }
    pub fn title(&self) -> &'static str {
        match self.page {
            Page::Review if self.album() => "Match album on MusicBrainz",
            Page::Review => "Edit info",
            Page::Confirm => "Review changes",
            Page::Pick => "Choose a track",
            Page::Audio => "Identify by audio",
            Page::Results(Query::Search(true, _), _, _) => "Choose a recording",
            Page::Results(..) => "Choose an edition",
            _ => "Find info on MusicBrainz",
        }
    }
    pub fn subtitle(&self) -> String {
        if !self.reviewing() {
            return self.heading();
        }
        let f = &self.files[self.file];
        if self.album() {
            let matched = self.patches.iter().filter(|p| p.row.is_some()).count();
            if self.tracks.is_empty() {
                return format!("{} files · Artwork only", self.files.len());
            }
            format!(
                "{} files · {matched} matched · {} unmatched · {matched}/{} release tracks used",
                self.files.len(),
                self.files.len() - matched,
                self.tracks.len()
            )
        } else {
            format!("{} · {} · {}", f.name(), time(f.ms), f.shown[1])
        }
    }
    pub fn source(&self) -> &str {
        &self.source
    }
    pub fn status(&self) -> String {
        if !self.reviewing() {
            return "↑ ↓ Move    Enter Select".into();
        }
        let n = self.patches.iter().zip(&self.files).map(|(p, f)| p.count(f)).filter(|n| *n > 0);
        if self.album() {
            format!("{} of {} files to change", n.count(), self.files.len())
        } else {
            let count = n.sum::<usize>();
            format!("{count} change{}", if count == 1 { "" } else { "s" })
        }
    }
    pub fn hint(&self) -> &'static str {
        if self.editing.is_some() {
            "Enter Done    Esc Undo"
        } else if self.reviewing() {
            "Space Select    Enter Open or edit"
        } else {
            ""
        }
    }
    pub fn path(&self) -> Option<&PathBuf> {
        self.files.get(self.file).map(|f| &f.path)
    }
    fn release(&self) -> Option<ReleaseId> {
        self.tracks.first()?.ids.release
    }
    pub fn editions(&self) -> Vec<(String, String, bool)> {
        if !self.reviewing() {
            return vec![];
        }
        let Some(id) = self.release() else { return vec![] };
        let Some((Page::Results(_, items, _), _)) = self.history.last() else { return vec![] };
        items
            .iter()
            .map(|v| {
                let title = format!("{}  {}", text(&v["date"]), text(&v["country"]));
                let info = summary(v);
                (if title.trim().is_empty() { text(&v["title"]) } else { title }, info, uuid(&v["id"]) == Some(id.0))
            })
            .collect()
    }
    // Preserve each edition's edits. A downloaded picture must be previewed again.
    pub(super) fn remember(&mut self) {
        if let Some(id) = self.release() {
            let mut patches = self.patches.clone();
            for p in &mut patches {
                p.cover = false
            }
            self.saved.insert(id.0, (self.tracks.clone(), patches));
        }
    }
    pub(super) fn focus_file(&mut self) {
        self.at = self.actions().iter().position(|(_, a)| matches!(a,Action::Expand(i) if *i==self.file)).unwrap_or(0)
    }
    pub fn lines(&self) -> Vec<Line> {
        self.actions()
            .into_iter()
            .enumerate()
            .map(|(at, (label, a))| {
                let editing = self.editing.as_ref().filter(|_| at == self.at);
                match a {
                    Action::Expand(i) => {
                        let f = &self.files[i];
                        let p = &self.patches[i];
                        let n = p.count(f);
                        let changes = if p.skipped {
                            "Skipped".into()
                        } else if n == 0 {
                            "—".into()
                        } else {
                            format!("{n} change{}", if n == 1 { "" } else { "s" })
                        };
                        Line::Song {
                            name: label,
                            duration: time(f.ms),
                            changes,
                            matched: p.row.is_some(),
                            included: !p.skipped && n > 0,
                            open: self.expanded && i == self.file,
                        }
                    }
                    Action::Toggle(i) if self.patches[self.file].row.is_some() => {
                        let f = &self.files[self.file];
                        let p = &self.patches[self.file];
                        let warning = if f.secondary[i] {
                            "Secondary tag differs"
                        } else if i == 5 && f.embedded[i].len() > 4 {
                            "Replaces full date"
                        } else {
                            ""
                        };
                        Line::Field {
                            name: LABELS[i],
                            current: visible(&f.embedded[i]).into(),
                            value: editing
                                .map(|(_, v)| format!("{v}▏"))
                                .unwrap_or_else(|| visible(&p.values[i]).into()),
                            checked: p.selected[i],
                            editing: editing.is_some(),
                            warning,
                            first: i == 0,
                        }
                    }
                    Action::Pick => {
                        let f = &self.files[self.file];
                        let evidence = match self.patches[self.file].row {
                            Some(_) if f.ids.track.is_some() => "Release track ID",
                            Some(_) if f.ids.recording.is_some() => "Recording ID",
                            Some(j) if f.plausible(&self.tracks[j]) => "Title, artist and duration",
                            Some(_) => "Manual match",
                            None => "Choose track",
                        };
                        Line::Result(label, evidence.into())
                    }
                    Action::Input(i) if i < 3 => Line::Input(
                        ["Song", "Artist", "Album"][i],
                        editing.map(|(_, v)| format!("{v}▏")).unwrap_or_else(|| self.terms[i].clone()),
                    ),
                    Action::Query(_, 0) if matches!(self.page, Page::Results(..)) => {
                        if let Page::Results(_, items, _) = &self.page {
                            let v = &items[at];
                            Line::Result(
                                format!("{}   {}", text(&v["title"]), credit(v)),
                                summary(v)
                                    .split(" · ")
                                    .skip(1 + usize::from(!credit(v).is_empty()))
                                    .collect::<Vec<_>>()
                                    .join(" · "),
                            )
                        } else {
                            unreachable!()
                        }
                    }
                    Action::Ids => Line::Option(label, self.patches[self.file].ids),
                    Action::Art => Line::Option(label, self.patches[self.file].cover),
                    Action::Loss => Line::Option(label, self.patches[self.file].acknowledge),
                    Action::Toggle(i) => Line::Option(label, self.patches[self.file].selected[i]),
                    _ => Line::Text(label, !matches!(a, Action::None)),
                }
            })
            .collect()
    }
    pub fn click(&mut self, click: Click) {
        if matches!(click, Click::Back) {
            return self.back();
        }
        if self.job.is_some() {
            return;
        }
        if self.editing.is_some() {
            self.finish();
            if !matches!(click, Click::Review) {
                return;
            }
        }
        match click {
            Click::Back => {}
            Click::Review if self.reviewing() => match self.changes() {
                Ok(_) => {
                    self.comparing = false;
                    self.push(Page::Confirm)
                }
                Err(e) => self.message = e,
            },
            Click::Compare => self.comparing = !self.comparing,
            Click::Search => {
                self.comparing = false;
                while !matches!(self.page, Page::Search) && !self.history.is_empty() {
                    self.back()
                }
            }
            Click::Edition(i) => {
                if let Some((Page::Results(_, items, _), _)) = self.history.last()
                    && let Some(id) = items.get(i).and_then(|v| uuid(&v["id"])).map(ReleaseId)
                    && Some(id) != self.release()
                {
                    self.run(move |stop| {
                        let q = Query::Release(id);
                        q.load(0, stop).map(|v| Reply::Data(q, 0, v))
                    })
                }
            }
            Click::Open(at) | Click::Check(at) => {
                if self.reviewing()
                    && let Some((_, a)) = self.actions().get(at)
                {
                    match a {
                        Action::Expand(i) if matches!(click, Click::Check(_)) => {
                            self.at = at;
                            let p = &mut self.patches[*i];
                            if p.skipped || p.count(&self.files[*i]) > 0 {
                                p.skipped = !p.skipped;
                                return;
                            }
                            self.message = "Choose a track or select changes to include this file.".into();
                            self.file = *i;
                            self.expanded = true;
                            self.focus_file();
                            return;
                        }
                        Action::Toggle(i) if matches!(click, Click::Open(_)) => {
                            self.at = at;
                            self.editing = Some((*i, self.patches[self.file].values[*i].clone()));
                            return;
                        }
                        _ => {}
                    }
                }
                self.activate(at)
            }
            _ => {}
        }
    }
}
