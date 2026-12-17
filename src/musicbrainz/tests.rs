use super::*;
use crate::library::Track;
use serde_json::json;
fn id(i: u128) -> String {
    Uuid::from_u128(i).to_string()
}

#[test]
#[ignore = "requires local generated audio and fpcalc reference output"]
fn compare_fpcalc() {
    let root = PathBuf::from(std::env::var_os("ODEION_FP_FIXTURES").unwrap());
    for name in ["11025.wav", "44100.flac", "48000.mp3"] {
        let f = inspect(&root.join(name), std::slice::from_ref(&root)).unwrap();
        let fp = acoustid::fingerprint(&f, &Arc::default()).unwrap();
        let reference = std::fs::read_to_string(root.join(format!("{name}.txt"))).unwrap();
        let expected = reference.trim().strip_prefix("FINGERPRINT=").unwrap();
        println!("{name}: {} vs {} characters, identical {}", fp.len(), expected.len(), fp == expected);
        if name == "11025.wav" {
            assert_eq!(fp, expected)
        }
        assert!(fp.len().abs_diff(expected.len()) < 10);
    }
}
#[test]
#[ignore = "explicit network smoke test with public example only"]
fn public_example() {
    let stop = Arc::default();
    let results = Query::Search(false, "release:\"Holy Diver\" AND artist:\"Dio\"".into()).load(0, &stop).unwrap();
    let release = uuid(&results["releases"][0]["id"]).unwrap();
    let detail = Query::Release(ReleaseId(release)).load(0, &stop).unwrap();
    let tracks = edition(&detail).unwrap();
    assert!(!tracks.is_empty());
    let id = tracks[0].ids.recording.unwrap();
    let _ = Remote::recording(&Query::Recording(id).load(0, &stop).unwrap()).unwrap();
    let browse = Query::Browse("recording", id.0).load(0, &stop).unwrap();
    assert!(!list(&browse["releases"]).is_empty());
    api::cover(release, false, &stop).unwrap();
}
fn fixture() -> (tempfile::TempDir, Local) {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("Dio/Holy Diver/09 Rainbow in the Dark.wav");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, crate::tags::tests::wav(&[0; 16000])).unwrap();
    let l = inspect(&path, &[temp.path().into()]).unwrap();
    (temp, l)
}
fn release() -> Value {
    json!({"id":id(1),"title":"Holy Diver","date":"1983-05-25","release-group":{"id":id(2)},
        "artist-credit":[{"name":"Various Artists"}],"media":[{"position":1,"tracks":[
            {"id":id(3),"number":"B4","position":9,"length":1000,"title":"Rainbow in the Dark","artist-credit":[{"name":"Dio"}],
                "recording":{"id":id(4),"title":"Different","length":5000}}]}]})
}
#[test]
fn first_tag_requires_review_and_title_can_match_filename() {
    let (dir, f) = fixture();
    let tracks = edition(&release()).unwrap();
    assert_eq!(assign(std::slice::from_ref(&f), &tracks), [Some(0)]);
    let mut p = Patch::new(&f, 0, &tracks[0], &Default::default(), true);
    assert_eq!(p.edit(&f, &tracks).unwrap().title.as_deref(), Some("Rainbow in the Dark"));
    p.selected.fill(false);
    p.ids = true;
    assert!(p.edit(&f, &tracks).is_err());
    assert_eq!(p.losses(&f), "Artist Dio, Album Holy Diver, Track 9");
    p.acknowledge = true;
    tags::write_checked(&f.path, &f.stamp, &p.edit(&f, &tracks).unwrap()).unwrap();
    let after = crate::scan::reread(&[dir.path().to_owned()], &f.path, dir.path()).unwrap();
    assert_eq!((after.artist, after.album, after.number), (String::new(), String::new(), None));
    let local = inspect(&f.path, &[dir.path().to_owned()]).unwrap();
    assert_eq!(local.ids.all(), tracks[0].ids.all());
    assert!(tags::write_checked(&f.path, &f.stamp, &tags::Edit::default()).is_err());
}
#[test]
fn ambiguous_recording_weak_evidence_and_conflicts_are_unmatched() {
    let (_dir, mut f) = fixture();
    let mut rows = edition(&release()).unwrap();
    assert_eq!(rows[0].fields[1], "Dio");
    assert_eq!(rows[0].fields[5], "1983");
    assert_eq!(
        credit(&json!({"artist-credit":[{"name":"A","joinphrase":" feat. "},{"artist":{"name":"B"}}]})),
        "A feat. B"
    );
    let mut other = rows[0].clone();
    other.ids.track = Some(ReleaseTrackId(Uuid::from_u128(5)));
    rows.push(other);
    let matches = |l: &Local| assign(std::slice::from_ref(l), &rows)[0];
    f.ids.recording = rows[0].ids.recording;
    assert_eq!(matches(&f), None);
    f.ids.track = rows[1].ids.track;
    assert_eq!(matches(&f), Some(1));
    f.ids.release = Some(ReleaseId(Uuid::from_u128(20)));
    assert_eq!(matches(&f), None);
    f.ids = Ids::default();
    f.ms = 0;
    assert_eq!(assign(&[f.clone()], &rows[..1]), [None]);
    f.ms = 1000;
    f.shown[0] += " (live)";
    assert_eq!(assign(&[f.clone()], &rows[..1]), [None]);
    f.shown[0] = rows[0].fields[0].clone();
    assert_eq!(assign(&[f.clone(), f], &rows[..1]), [None, None]);
    assert!(uuid(&json!(id(0))).is_none());
    assert!(uuid(&json!("bogus")).is_none());
    assert!(tags::cover_bytes(vec![0; 30]).is_err());
}
#[test]
fn cancelled_worker_cannot_replace_a_new_review() {
    let (dir, f) = fixture();
    let track = Track::from_path(dir.path(), &f.path, 0, 0);
    let mut sheet = tags::Sheet::new(&[&track]).unwrap();
    sheet.type_text("My title");
    let mut l = Lookup::new(&sheet, vec![dir.path().to_owned()]);
    let old = l.job.as_ref().unwrap().stop.clone();
    l.job = None;
    assert!(api::active(&old).is_err());
    l.receive(Reply::Files(vec![f])).unwrap();
    let q = Query::Search(false, "album".into());
    let mut other = release();
    other["id"] = json!(id(7));
    l.receive(Reply::Data(q.clone(), 0, json!({"count":4,"releases":[release(),other]}))).unwrap();
    assert_eq!(l.rows().len(), 3);
    l.receive(Reply::Data(q, 2, json!({"count":4,"releases":[release()]}))).unwrap();
    assert_eq!(l.rows().len(), 2);
    l.receive(Reply::Data(Query::Release(ReleaseId(Uuid::from_u128(1))), 0, release())).unwrap();
    assert!(!l.patches[0].selected[0]);
    assert_eq!(l.changes().unwrap()[0].edit.title, None);
    assert!(l.rows().iter().any(|r| r.contains("My title")));
    l.back();
    assert!(matches!(l.page, Page::Results(..)));
}
#[test]
fn old_temp_name_is_never_touched() {
    let (_dir, f) = fixture();
    let sibling = f.path.with_file_name(format!(".{}.odeion", f.name()));
    std::fs::write(&sibling, b"mine").unwrap();
    let edit = tags::Edit { title: Some("Changed".into()), ..Default::default() };
    tags::write_checked(&f.path, &f.stamp, &edit).unwrap();
    assert_eq!(std::fs::read(sibling).unwrap(), b"mine");
}

#[test]
#[ignore = "explicit network test with the MusicBrainz API documentation example"]
fn known_release() {
    let stop = Arc::default();
    let release = ReleaseId(Uuid::parse_str("59211ea4-ffd2-4ad9-9a4e-941d3148024a").unwrap());
    let detail = Query::Release(release).load(0, &stop).unwrap();
    let tracks = edition(&detail).unwrap();
    assert!(tracks.iter().all(|t| t.ids.release == Some(release)));
}

#[test]
#[ignore = "explicit artwork request for the public documentation example"]
fn public_cover() {
    let id = Uuid::parse_str("59211ea4-ffd2-4ad9-9a4e-941d3148024a").unwrap();
    let art = api::cover(id, false, &Arc::default()).unwrap();
    assert!(!art.bytes.is_empty());
}

#[test]
fn disc_folders_must_be_siblings() {
    use std::path::Path;
    let a = Path::new("Album/CD1/01.wav");
    assert!(sibling_disc(a, Path::new("Album/Disc 2/02.wav")));
    for b in ["Album/CD1/02.wav", "Album/Demos/01.wav", "Another/CD2/02.wav"] {
        assert!(!sibling_disc(a, Path::new(b)));
    }
}

fn review(album: bool) -> (tempfile::TempDir, Lookup) {
    let (dir, f) = fixture();
    let track = Track::from_path(dir.path(), &f.path, 0, 0);
    let sheet = tags::Sheet::new(&[&track]).unwrap();
    let mut l = Lookup::new(&sheet, vec![dir.path().to_owned()]);
    l.job = None;
    let mut files = vec![f.clone()];
    if album {
        let mut second = f;
        second.path.set_file_name("02 Unknown.wav");
        second.shown[0] = "Unknown".into();
        files.push(second);
    }
    l.receive(Reply::Files(files)).unwrap();
    let mut other = release();
    other["id"] = json!(id(7));
    l.receive(Reply::Data(Query::Search(false, "album".into()), 0, json!({"count":2,"releases":[release(),other]})))
        .unwrap();
    l.receive(Reply::Data(Query::Release(ReleaseId(Uuid::from_u128(1))), 0, release())).unwrap();
    (dir, l)
}

#[test]
fn edit_inline_cancel_and_compare_without_losing_the_draft() {
    let (_dir, mut l) = review(false);
    let i = l.lines().iter().position(|row| matches!(row, Line::Field { name: "Title", .. })).unwrap();
    l.click(Click::Open(i));
    l.key("x", Some("x".into()));
    l.key("escape", None);
    assert_eq!(l.patches[0].values[0], "Rainbow in the Dark");
    l.key("x", Some("My version".into()));
    l.key("enter", None);
    assert_eq!(l.changes().unwrap()[0].edit.title.as_deref(), Some("My version"));
    l.key("space", None);
    assert!(!l.patches[0].selected[0]);
    l.key("space", None);
    l.click(Click::Compare);
    assert!(l.comparing());
    assert_eq!(l.editions().len(), 2);
    let mut other = release();
    other["id"] = json!(id(7));
    l.receive(Reply::Data(Query::Release(ReleaseId(Uuid::from_u128(7))), 0, other)).unwrap();
    assert_eq!(l.patches[0].values[0], "Rainbow in the Dark");
    l.receive(Reply::Data(Query::Release(ReleaseId(Uuid::from_u128(1))), 0, release())).unwrap();
    assert_eq!(l.changes().unwrap()[0].edit.title.as_deref(), Some("My version"));
    l.back();
    assert!(l.reviewing());
    l.click(Click::Review);
    assert!(l.final_page());
}

#[test]
fn album_expands_one_file_and_skips_without_forgetting() {
    let (_dir, mut l) = review(true);
    assert_eq!(l.lines().len(), 2);
    assert!(matches!(l.lines()[1], Line::Song { matched: false, included: false, .. }));
    l.click(Click::Open(0));
    assert!(l.lines().iter().any(|r| matches!(r, Line::Field { .. })));
    l.click(Click::Check(0));
    assert!(l.changes().is_err());
    l.click(Click::Check(0));
    assert_eq!(l.changes().unwrap().len(), 1);
    l.click(Click::Open(l.lines().len() - 1));
    assert_eq!(l.at, 1);
    assert_eq!(l.file, 1);
    assert!(!l.lines().iter().any(|r| matches!(r, Line::Field { .. })));
    l.click(Click::Review);
    assert!(l.final_page());
    l.click(Click::Open(0));
    assert!(matches!(l.lines()[0], Line::Song { open: true, .. }));
}
