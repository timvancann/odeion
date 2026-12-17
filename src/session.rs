//! What odeion was showing when it closed, so it opens the same way: the song that was
//! playing (its recording, playhead and loops are in `resume.rs`), the highlighted
//! song, the view and the practice view's grid and zoom. Kept in `session.json` in the
//! data folder. Songs are named by path, so one that has gone is simply not restored.

use crate::queue::Queue;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::time::Duration;

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    /// The song that was playing (or paused).
    pub playing: Option<PathBuf>,
    /// The list it was started from (an album, an artist, a playlist, search results),
    /// as shown: what plays after it. Without it the reopened song was the last.
    pub list: Vec<PathBuf>,
    /// The highlighted song.
    pub selected: Option<PathBuf>,
    /// The practice view was open.
    pub practice: bool,
    /// The scales reference was open, over the library or practice.
    pub scales: bool,
    /// The key and scale the reference showed.
    pub scale: crate::scales::Saved,
    /// The album view was open, on the album of this song.
    pub album: Option<PathBuf>,
    /// The artist view was open, on the artist of this song.
    pub artist: Option<PathBuf>,
    /// A playlist's view was open, by its name.
    pub playlist: Option<String>,
    /// The backing tracks were open.
    pub backing: bool,
    /// The beat grid was on.
    pub grid: bool,
    /// Flattened so earlier sessions' top-level `span` still restores the zoom.
    #[serde(flatten)]
    pub waveform: crate::wave::View,
    /// The songs queued to play next.
    pub queue: Queue,
    /// The sidebar was collapsed to its icons. It's open the first time.
    pub sidebar_collapsed: bool,
    /// The practice view's list of sections was folded away. It's open the first time.
    pub sections_collapsed: bool,
}

impl Session {
    pub fn load(file: &Path) -> Session {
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

    #[test]
    fn waveform_defaults_to_held_and_preserves_old_zoom_and_explicit_follow() {
        let fresh: Session = serde_json::from_str("{}").unwrap();
        assert_eq!(fresh.waveform, crate::wave::View::default());
        let old: Session = serde_json::from_str(r#"{"span":{"secs":10,"nanos":0}}"#).unwrap();
        assert_eq!(old.waveform.span, Some(Duration::from_secs(10)));
        assert_eq!(old.waveform.panned, Some(Duration::ZERO));
        let mut saved = old;
        saved.waveform.panned = None;
        let restored: Session = serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        assert_eq!(restored, saved);
    }

    #[test]
    fn a_session_survives_a_save_and_a_missing_file_is_a_fresh_start() {
        let file = std::env::temp_dir().join(format!("odeion-session-{}.json", std::process::id()));
        let session = Session {
            playing: Some("/m/song.mp3".into()),
            list: vec!["/m/song.mp3".into(), "/m/after.mp3".into()],
            selected: Some("/m/other.mp3".into()),
            practice: true,
            scales: true,
            scale: crate::scales::Saved { key: "B♭".into(), scale: "lydian dominant".into() },
            album: None,
            artist: Some("/m/song.mp3".into()),
            playlist: Some("Gig".into()),
            backing: true,
            grid: true,
            waveform: crate::wave::View { span: Some(Duration::from_secs(8)), panned: Some(Duration::from_secs(30)) },
            queue: Queue::default(),
            sidebar_collapsed: true,
            sections_collapsed: true,
        };
        let mut session = session;
        session.queue.add(Path::new("/m/next.mp3"));
        session.store(&file).unwrap();
        assert_eq!(Session::load(&file), session);
        let _ = std::fs::remove_file(&file);
        assert_eq!(Session::load(&file), Session::default());
    }

    #[test]
    fn a_session_from_before_the_queue_loads_with_an_empty_one() {
        let old: Session = serde_json::from_str(r#"{"playing":"/m/a.mp3","grid":true}"#).unwrap();
        assert!(old.queue.is_empty());
        assert!(old.list.is_empty());
        assert!(old.grid);
    }
}
