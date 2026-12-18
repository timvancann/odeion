//! The window: a search line, the library, and what's playing. Keyboard first; every
//! control can be clicked too.

// The entries of the macOS menu bar's Odeion menu, built in `main.rs`. They aren't bound
// to keys: Odeion's own key handling does ⌘, ⌘? ⌘H and ⌘Q, as before.
gpui::actions!(odeion, [Version, CheckForUpdates, OpenSettings, ShowKeys, HideOdeion, QuitOdeion]);

mod lookup;

use crate::audio::Audio;
use crate::beats::{self, Beats};
use crate::empty;
use crate::keys::{self, Action, Keyboard};
use crate::library::{self, Grouped, Kind, Track};
use crate::media::Media;
use crate::menu::{Menu, Outcome, Shown, Target};
use crate::order::{self, Field, Order};
use crate::prefs::{self, Row as Pref, Section};
use crate::playlist::Playlist;
use crate::playlists::Playlists;
use crate::queue::Queue;
use crate::regions::{Region, Regions};
use crate::scales::Scales;
use crate::session::Session;
use crate::theory::{chord::Chord, scale::ScaleFamily};
use strum::IntoEnumIterator;
use crate::resume::{Resume, Spot};
use crate::variations::{self, Variation, Variations};
use crate::scan;
use crate::state::{self, Favorites, ListView, Settings};
use crate::tags;
use crate::theme::{self, Theme};
use crate::ui::{self, *};
use crate::wave::{self, Wave};
use gpui::{
    Bounds, Context, Div, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    ExternalPaths, ObjectFit,
    PathPromptOptions, Pixels, PromptLevel, ScrollStrategy, Stateful, UniformListScrollHandle, Window, canvas,
    anchored, deferred, div, fill, img, point, prelude::*, px, relative, rgb, size, uniform_list,
};
use std::cell::Cell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Receiver;
use std::time::Duration;

/// A finished scan: the library, the tracks still to read tags from, and the listed
/// folders that couldn't be opened.
type Scanned = (Vec<Track>, Vec<Track>, Vec<scan::Unreadable>);

const POLL: Duration = Duration::from_millis(40);
/// How often the session is checked and, when it changed, saved.
const SESSION_EVERY: Duration = Duration::from_secs(1);
/// The scrollbar stays this long after the list stops moving, as in Zed.
const SCROLLBAR_LINGERS: Duration = Duration::from_secs(1);
/// How long a quit held back by a failed save waits for the second quit that goes ahead.
const QUIT_AGAIN: Duration = Duration::from_secs(10);
/// The note on the card while Check for Updates waits for GitHub.
const CHECKING: &str = "checking for updates…";
/// The note on the card while an update downloads.
const DOWNLOADING: &str = "downloading the update…";
/// The backing tracks' place: the sidebar, its header, the search's scope.
const BACKING: &str = "Backing tracks";
/// Said when a backing track is made a favourite.
const NO_BACKING_FAVOURITES: &str = "backing tracks can't be favourites; they're all under Backing tracks";
const ROW: f32 = 58.;
/// The transparent title bar's height, where the traffic lights sit.
const TITLEBAR: f32 = 40.;
const SEEK: f64 = 5.0;
/// A press this close to a strip's top grabs the marker by its flag.
const FLAG: f32 = 24.;
/// A click this close to a loop edge grabs it: 24 px across, an easy target.
const GRAB: f32 = 12.;
/// The least a press area is across, though what is drawn there may be thinner.
const HIT: f32 = 24.;
/// How long a scan's result stays in the search bar.
const RESULT_FOR: Duration = Duration::from_secs(8);
/// Theme names the picker shows at once.
const PICKER_ROWS: usize = 8;
/// Save the cache now and then while tags come in, so a quit mid-scan keeps most of it.
const SAVE_EVERY: usize = 250;


/// The ⌘, page: the open section and its highlighted row (an index into
/// `prefs::rows`), and the theme or output picker when one is open.
#[derive(Default)]
struct Prefs {
    section: prefs::Section,
    row: usize,
    picker: Option<Picker>,
    /// The first `d` of `dd` was pressed.
    delete: bool,
    /// The system's output and the chosen device's name when the sheet opened; asking
    /// every frame would be wasted.
    system: Option<crate::audio::Output>,
    chosen: Option<String>,
    /// The output picker, when open: the highlighted entry (0 the system's, then each
    /// device), the devices once listed, and the listing under way. Listing takes half
    /// a second, so it happens on a thread.
    choosing: Option<usize>,
    outputs: Vec<crate::audio::Output>,
    listing: Option<Receiver<Vec<crate::audio::Output>>>,
    /// The highlighted field on the sort order's row: the order's fields, then those
    /// that can be added.
    chip: usize,
}

/// A field of the sort order dragged to another place, or onto the ones to add to take
/// it out.
struct DraggedField(Field);

impl Prefs {
    fn new(chosen: Option<&str>) -> Prefs {
        Prefs {
            system: crate::audio::system_output(),
            chosen: chosen.and_then(crate::audio::name_of),
            ..Prefs::default()
        }
    }
}

/// Browsing themes, as in Jasmijn: typing filters, moving previews, Enter keeps, Esc
/// restores the saved one.
struct Picker {
    themes: Vec<Theme>,
    query: String,
    selected: usize,
    /// The wheel's movement not yet a whole row, see `ui::wheel_rows`.
    wheel: f32,
}

impl Picker {
    fn shown(&self) -> Vec<&Theme> {
        theme::filter(&self.themes, &self.query)
    }

    fn highlighted(&self) -> Option<&Theme> {
        self.shown().get(self.selected).copied()
    }
}

/// Something drawn along the song: the progress bar, and the practice view's overview
/// and detail. Painting records where it is and which stretch of the song it shows, so
/// clicks and drags can turn a position into a moment.
#[derive(Clone, Default)]
struct Strip(Rc<Cell<(Bounds<Pixels>, Duration, Duration)>>);

enum SectionShape {
    Bar(f32),
    Pin((f32, f32)),
}

impl Strip {
    /// The moment under `x`, and how many seconds a pixel there is.
    fn time_at(&self, x: Pixels) -> Option<(Duration, f64)> {
        let (bounds, from, to) = self.0.get();
        let width = f32::from(bounds.size.width);
        if width <= 0. || to <= from {
            return None;
        }
        let fraction = (f32::from(x - bounds.origin.x) / width).clamp(0., 1.) as f64;
        let span = (to - from).as_secs_f64();
        Some((from + Duration::from_secs_f64(span * fraction), span / width as f64))
    }

    fn set(&self, bounds: Bounds<Pixels>, from: Duration, to: Duration) {
        self.0.set((bounds, from, to));
    }
}

/// A song dragged from the list: onto a playlist in the sidebar, or in a playlist's view
/// to another place in it.
struct DraggedSong {
    song: PathBuf,
    /// Its row, so the row under the pointer can show which side it will land on.
    row: usize,
}

/// What a dragged song shows under the pointer: its title. GPUI places a drag's view where
/// the row was grabbed, so the title is moved over by `at` to sit at the pointer.
struct SongGhost {
    title: gpui::SharedString,
    at: gpui::Point<Pixels>,
}

impl Render for SongGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = t();
        div().pl(self.at.x + px(12.)).pt(px((f32::from(self.at.y) - 12.).max(0.))).child(
            div()
                .px_2()
                .py_1()
                .rounded_md()
                .bg(rgb(t.tooltip_bg))
                .border_1()
                .border_color(rgb(t.border))
                .font_family(UI)
                .text_sm()
                .text_color(rgb(t.tooltip_text))
                .child(self.title.clone()),
        )
    }
}

/// How long the pointer rests before a tooltip shows. GPUI's 500 ms put them up while it
/// was only passing over the buttons.
const TIP_DELAY: Duration = Duration::from_millis(1000);

/// The same for what the pointer rests on while practising (the waveforms, the
/// sections, the stems' lanes): a second put one up every time it stopped there (Tim,
/// 2026-11-11).
const SURFACE_TIP_DELAY: Duration = Duration::from_millis(2500);

/// Tooltips after Odeion's `TIP_DELAY`, or `SURFACE_TIP_DELAY`.
trait SlowTooltip: StatefulInteractiveElement {
    fn slow_tooltip(self, build: impl Fn(&mut Window, &mut gpui::App) -> gpui::AnyView + 'static) -> Self
    where
        Self: Sized,
    {
        self.tooltip(build).tooltip_show_delay(TIP_DELAY)
    }

    fn slower_tooltip(self, build: impl Fn(&mut Window, &mut gpui::App) -> gpui::AnyView + 'static) -> Self
    where
        Self: Sized,
    {
        self.tooltip(build).tooltip_show_delay(SURFACE_TIP_DELAY)
    }
}

impl<E: StatefulInteractiveElement> SlowTooltip for E {}

/// A tooltip: what a control does, and the keys that do the same, looked up from the
/// keymap so they stay right when keys change.
struct Tip {
    what: gpui::SharedString,
    keys: Vec<&'static str>,
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = t();
        div()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(rgb(t.tooltip_bg))
            .border_1()
            .border_color(rgb(t.border))
            .font_family(UI)
            .text_xs()
            .text_color(rgb(t.tooltip_text))
            .child(self.what.clone())
            .children(self.keys.iter().map(|k| {
                div()
                    .px_1()
                    .rounded_sm()
                    .border_1()
                    .border_color(tint(t.tooltip_text, 0x40))
                    .font_family(MONO)
                    .text_color(rgb(t.tooltip_key))
                    .child(k.to_string())
            }))
    }
}

/// A level that drags like a slider: the master volume, or a stem's.
#[derive(Clone, Copy, PartialEq)]
enum Slider {
    Volume,
    Stem(usize),
    /// The speed, from 25 to 110%.
    Speed,
}

/// A loop edge, being placed or dragged.
#[derive(Clone, Copy, PartialEq)]
enum Edge {
    Start,
    End,
    /// The marker, dragged like a loop edge.
    Marker,
}

/// A press in the overview's box: where the detail view started, the moment and
/// x pressed, whether ⌥ was held, and whether it has moved far enough to be a drag.
#[derive(Clone, Copy)]
struct Pan {
    from: Duration,
    at: Duration,
    x: Pixels,
    alt: bool,
    moved: bool,
}

/// A press on the detail waveform away from the loop's edges and the marker: the moment
/// and x pressed, the moment under the pointer now and how far it has moved, and whether
/// ⌥ is held. Let go, it seeks, or sets the loop if it was dragged (`Loop::swept`).
#[derive(Clone, Copy)]
struct Sweep {
    at: Duration,
    x: Pixels,
    to: Duration,
    moved: f32,
    alt: bool,
}

/// A press on a section's edge in the lane over the detail waveform: which section, its
/// start (or end), the x pressed, whether it was a double press, and whether it has moved
/// far enough to be a drag. One that never moves is a click on the section (a jump, or a
/// loop when double), so a narrow one under its grips still can be.
#[derive(Clone, Copy)]
struct Shaping {
    i: usize,
    pin: Option<Duration>,
    start: bool,
    x: Pixels,
    double: bool,
    moved: bool,
}

/// The export sheet: what it saves (the loop or a section, by name) and the highlighted
/// row. The choices themselves are in settings.
struct ExportSheet {
    start: Duration,
    end: Duration,
    part: String,
    at: usize,
}

/// Adding songs to a playlist: which songs (one, or a list's from a menu), the
/// highlighted row, and the name typed for a new playlist.
struct AddTo {
    songs: Vec<PathBuf>,
    at: usize,
    naming: Option<String>,
}

/// Songs whose new info is being written into their files: each arrives read afresh, or
/// as why it couldn't be saved.
struct SavingInfo {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    rx: Receiver<Result<Track, String>>,
    /// How many songs are being saved, so a thread that stops early isn't taken for done.
    songs: usize,
    saved: usize,
    failed: usize,
    errors: Vec<String>,
}

/// Where a sidebar entry takes the list.
#[derive(Clone, Copy)]
enum Place {
    Library,
    Favourites,
    Backing,
    Playing,
}

enum Row {
    /// A section: "Favourites", "Library".
    Header(String),
    /// An artist and how many songs follow, in the list grouped by artist.
    Artist(String, usize),
    /// An album and how many songs follow, in an artist's view when the list is grouped,
    /// or in the full list when the sort order starts with the album.
    Album(String, usize),
    /// Another group heading the grouped list (a year, a genre), by the sort order's
    /// first field, and how many songs follow.
    Group(String, usize),
    Track(usize),
    /// A playlist whose name matches the search; Enter or a click opens it.
    Playlist(usize),
}

/// What a group's row in the list heads, for its click and its menu.
#[derive(Clone, Copy)]
enum Head {
    Artist,
    Album,
    Other,
}

impl From<Grouped> for Row {
    fn from(g: Grouped) -> Row {
        match g {
            Grouped::Group(Field::Artist, name, n) => Row::Artist(name, n),
            Grouped::Group(Field::Album, name, n) | Grouped::Album(name, n) => Row::Album(name, n),
            Grouped::Group(_, name, n) => Row::Group(name, n),
            Grouped::Track(i) => Row::Track(i),
        }
    }
}

pub struct Odeion {
    focus: FocusHandle,
    tracks: Vec<Track>,
    by_path: HashMap<PathBuf, usize>,
    scanning: Option<Receiver<Scanned>>,
    /// The session to open as, held back until a scan finds songs when the cached library
    /// was empty (deleted or unreadable): restored against an empty list it would lose the
    /// queue and the playing song, and that would be saved within a second.
    restoring: Option<Session>,
    /// Songs the scan under way has found so far, counted on its thread.
    scan_found: Arc<AtomicUsize>,
    /// The count last drawn, so the list redraws only when it moves.
    scan_shown: usize,
    /// Listed folders the last scan couldn't open, and why.
    unreadable: Vec<scan::Unreadable>,
    tagging: Option<Receiver<Track>>,
    tags_left: usize,
    tags_total: usize,
    /// What the last scan changed, and since when it shows.
    scan_note: Option<(String, std::time::Instant)>,
    unsaved: usize,
    query: String,
    /// The search put aside while an album or artist is open over it, back when it closes.
    query_before: Option<String>,
    /// Whether keys type into the search (⌘P). Otherwise they control playback.
    searching: bool,
    /// The ⌘? sheet is open.
    help: bool,
    /// What's typed on the ⌘? sheet, to find keys by.
    help_query: String,
    mouse_guide: bool,
    settings: Settings,
    /// The ⌘, page, when open.
    prefs: Option<Prefs>,
    /// The first key of a two-key vim command (`gg`, `zz`, `dd`).
    pending: Option<char>,
    /// The loop edge being dragged, and on which strip.
    dragging: Option<(Edge, Strip)>,
    /// Practice mode: the practice view instead of the list, with its own keys.
    practice: bool,
    /// The scales reference is open, over the library or practice (`practice` says
    /// which, so Esc goes back there).
    scales_open: bool,
    /// What the scales reference shows, kept while it's closed.
    scales: Scales,
    /// The chord whose sheet is open: where it belongs.
    chord: Option<Chord>,
    /// The right-click menu, and where it opened.
    menu: Option<(Menu, gpui::Point<Pixels>)>,
    /// The playing song's waveform, once read; read for every song, shown or not.
    wave: Option<(PathBuf, Rc<Wave>)>,
    reading: Option<(PathBuf, Receiver<Result<Vec<Wave>, String>>)>,
    /// Each stem's waveform, when a stem set plays.
    stem_waves: Vec<Rc<Wave>>,
    /// Which stems are muted, and the one soloed.
    muted: Vec<bool>,
    /// Each stem set's levels, by its first file, like `loops`.
    levels: HashMap<PathBuf, Vec<f32>>,
    /// Each stem set's muted stems, by its first file, once one was muted or unmuted.
    mutes: HashMap<PathBuf, Vec<bool>>,
    /// A level being dragged, where its slider was drawn, and for a stem the x pressed
    /// and its level then: a stem's level moves with the drag, so a click leaves it.
    sliding: Option<(Slider, Rc<Cell<Bounds<Pixels>>>, Option<(Pixels, f32)>)>,
    solo: Option<usize>,
    /// The playing song's beats, found in the background like the waveform.
    beats: Option<(PathBuf, Rc<Beats>)>,
    finding: Option<(PathBuf, Receiver<Result<Beats, String>>)>,
    /// The beat grid (`g`): loop edges and steps follow the beats.
    grid: bool,
    /// Saved loops, per song.
    regions: Regions,
    /// The name being typed for the loop as a region (`r`).
    naming: Option<String>,
    /// The section being renamed from its menu.
    renaming: Option<usize>,
    /// Fixed when the naming sheet opens, even if playback moves to another song.
    marking: Option<(PathBuf, Duration)>,
    /// Other recordings per song, and which of the playing song's is on: 0 the song
    /// itself, n its n-th variation.
    variations: Variations,
    variation: usize,
    /// How fast the playing song plays, and the slowed speed it keeps.
    speed: crate::speed::Speed,
    /// The speed trainer, when on: the loop's wraps when it started.
    training: Option<u64>,
    /// The trainer's settings sheet, when open: the highlighted setting.
    trainer_sheet: Option<usize>,
    /// The export sheet, open on a loop or a section.
    export_sheet: Option<ExportSheet>,
    /// The EQ sheet, with its highlighted column: the preamp (0) or a band.
    eq_sheet: Option<usize>,
    /// A name being typed to save the EQ as a preset.
    eq_naming: Option<String>,
    /// The EQ column being dragged, and its track's bounds.
    eq_drag: Option<(usize, Rc<Cell<Bounds<Pixels>>>)>,
    /// Where each song was left, and when the playing one's was last kept.
    resume: Resume,
    kept: std::time::Instant,
    /// Each recording's loop while another plays, so switching back brings it back.
    loops: HashMap<PathBuf, crate::audio::Loop>,
    /// Each recording's marker, where `o` plays from (`m` drops it).
    marks: HashMap<PathBuf, Duration>,
    /// A section edge pressed in the section lane, maybe being dragged.
    shaping: Option<Shaping>,
    /// The section whose delete button or menu entry asked "for good?".
    deleting_section: Option<Region>,
    /// Files being made a variation of a song, in the background.
    adding: Option<(PathBuf, Receiver<Result<Variation, String>>)>,
    wave_error: Option<String>,
    waveform: wave::View,
    wave_scroll: wave::WaveScroll,
    /// Some while the held view is the one a jump to a section centred on it: it follows
    /// the playhead again once that has left it (`wave::Held`).
    section_held: Option<wave::Held>,
    /// A press in the overview's box: a drag moves the view, a click seeks on release.
    panning: Option<Pan>,
    /// A press on the detail waveform: a drag draws a loop, a click seeks on release.
    sweeping: Option<Sweep>,
    /// The playhead as the practice view draws it, and the clock that moves it.
    smooth: crate::audio::Smooth,
    started: std::time::Instant,
    overview: Strip,
    detail: Strip,
    /// When the window last moved or resized and that isn't saved yet.
    moved: Option<std::time::Instant>,
    rows: Vec<Row>,
    selected: usize,
    scroll: UniformListScrollHandle,
    audio: Audio,
    now: Option<Track>,
    favorites: Favorites,
    /// The album filter (⌘A), by one of its tracks.
    album: Option<Track>,
    /// The artist filter (⇧⌘A), by one of their tracks.
    artist: Option<Track>,
    /// What plays next and before: the list the song was started from.
    playlist: Playlist,
    /// Songs to play next, ahead of the list.
    queue: Queue,
    /// The sidebar is open; collapsed, only its icons show.
    sidebar: bool,
    /// The practice view's list of sections is folded away to a button.
    sections_collapsed: bool,
    /// The highlighted song in the queue, while the keyboard is in it (`Mode::Queue`).
    queue_at: Option<usize>,
    playlists: Playlists,
    /// When `playlists.json` last changed as Odeion knows it (read or saved): another
    /// time on disk means another program wrote it (`reload_playlists`).
    playlists_stamp: Option<std::time::SystemTime>,
    /// The playlist shown in the list, by its place.
    playlist_view: Option<usize>,
    /// The backing tracks are shown in the list, as a playlist would be.
    backing_view: bool,
    /// How the open playlist is sorted, from its column headers: shown and played in
    /// that order. Each playlist opens in its own.
    playlist_sort: library::Sorting,
    /// The playlist picker: the song to add and the highlighted row (the last is "New
    /// playlist…"), with the new playlist's name while it's typed.
    add_to: Option<AddTo>,
    /// The Edit info sheet, while it's open.
    info: Option<tags::Sheet>,
    lookup_scroll: gpui::ScrollHandle,
    lookup: Option<crate::musicbrainz::Lookup>,
    saving_info: Option<SavingInfo>,
    /// The library's sort order, read from `settings.sort` (while it's typed in settings,
    /// the last version that read).
    order: Order,
    /// The open playlist's new name, while it's typed in its header.
    renaming_playlist: Option<String>,
    /// The open playlist's delete button has asked "for good?".
    deleting_playlist: bool,
    /// The queue's clear has asked "all of it?".
    clearing_queue: bool,
    /// The variation `X` asked about, and when: a second `X` within a few seconds
    /// removes it, anything else in between keeps it.
    removing_variation: Option<(usize, std::time::Instant)>,
    shuffle: bool,
    /// The media keys and Now Playing, when macOS lets odeion have them.
    media: Option<Media>,
    message: Option<(String, bool)>,
    /// The message showing and since when, so it can go after a few seconds.
    message_since: Option<(String, std::time::Instant)>,
    bar: Strip,
    /// The letter rail beside the library, where it was last drawn.
    rail: Rc<Cell<Bounds<Pixels>>>,
    /// The letter under the pointer while it drags along the rail.
    scrubbing: Option<char>,
    /// A scroll in progress: from and to (list offsets) and when it began.
    glide: Option<(Pixels, Pixels, std::time::Instant)>,
    /// The list's scrollbar track, where it was last drawn.
    track: Rc<Cell<Bounds<Pixels>>>,
    /// Where the pointer holds the scrollbar's thumb, from its top, while dragging it.
    grab: Option<Pixels>,
    /// The pointer is over the scrollbar.
    over_track: bool,
    /// The list's scroll offset last drawn, and when it last changed: the scrollbar
    /// shows while the list moves and a moment after.
    seen_offset: Pixels,
    scrolled_at: Option<std::time::Instant>,
    /// The session as last saved, and when it was last checked.
    saved: Session,
    saved_at: std::time::Instant,
    /// The playhead as last kept in `resume.json`.
    kept_at: Duration,
    /// When a quit was held back because saving failed: another within `QUIT_AGAIN`
    /// quits anyway, a later one is held again.
    quit_held: Option<std::time::Instant>,
    /// Check for Updates is waiting for GitHub, or an update is downloading.
    checking: bool,
    /// An update put in place of this copy (`update::install`): its version and where,
    /// for the title bar's Restart to Update.
    updated: Option<(String, PathBuf)>,
}

fn cache_file() -> PathBuf {
    state::data_dir().join("library.json")
}

fn favorites_file() -> PathBuf {
    state::data_dir().join("favorites.json")
}

fn resume_file() -> PathBuf {
    state::data_dir().join("resume.json")
}

fn variations_file() -> PathBuf {
    state::data_dir().join("variations.json")
}

fn session_file() -> PathBuf {
    state::data_dir().join("session.json")
}

fn playlists_file() -> PathBuf {
    state::data_dir().join("playlists.json")
}

fn regions_file() -> PathBuf {
    state::data_dir().join("regions.json")
}

pub fn settings_file() -> PathBuf {
    state::data_dir().join("settings.json")
}

impl Odeion {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                if this.update(cx, |odeion, cx| odeion.poll(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        cx.observe_window_bounds(window, |odeion, window, cx| {
            let bounds = window.window_bounds().get_bounds();
            let Some(display) = window.display(cx).and_then(|d| d.uuid().ok()) else {
                return;
            };
            odeion.settings.window = Some(state::Placement {
                display: display.to_string(),
                x: bounds.origin.x.into(),
                y: bounds.origin.y.into(),
                width: bounds.size.width.into(),
                height: bounds.size.height.into(),
            });
            odeion.moved = Some(std::time::Instant::now());
        })
        .detach();

        // Closing the window quits odeion (`main` sets that), saving first as ⌘Q does.
        let this = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            this.update(cx, |odeion, cx| {
                let quit = odeion.save_for_quit();
                cx.notify();
                quit
            })
            .unwrap_or(true)
        });

        let settings = Settings::load(&settings_file());
        let order = Order::read(&settings.sort);
        let mut tracks = scan::load_cache(&cache_file());
        library::sort(&mut tracks, &order);
        let mut audio = Audio::new(settings.volume, settings.output.clone());
        audio.set_eq(settings.eq);

        // On Auto with odeion's own theme, macOS turning light or dark turns odeion too.
        cx.observe_window_appearance(window, |odeion, window, cx| {
            if theme::is_own(&odeion.settings.theme) && odeion.settings.appearance == theme::Appearance::Auto {
                let dark = system_dark(window.appearance());
                theme::set_active(theme::own(&odeion.settings.theme, theme::Appearance::Auto, dark));
                cx.notify();
            }
        })
        .detach();

        let mut odeion = Odeion {
            focus,
            tracks,
            by_path: HashMap::new(),
            scanning: None,
            restoring: None,
            scan_found: Arc::default(),
            scan_shown: 0,
            unreadable: Vec::new(),
            tagging: None,
            tags_left: 0,
            tags_total: 0,
            scan_note: None,
            unsaved: 0,
            query: String::new(),
            query_before: None,
            searching: false,
            help: false,
            help_query: String::new(),
            mouse_guide: false,
            settings,
            prefs: None,
            moved: None,
            pending: None,
            dragging: None,
            practice: false,
            scales_open: false,
            scales: Scales::default(),
            chord: None,
            menu: None,
            wave: None,
            reading: None,
            stem_waves: Vec::new(),
            muted: Vec::new(),
            levels: HashMap::new(),
            mutes: HashMap::new(),
            sliding: None,
            solo: None,
            beats: None,
            finding: None,
            grid: false,
            regions: Regions::load(&regions_file()),
            naming: None,
            renaming: None,
            marking: None,
            variations: Variations::load(&variations_file()),
            variation: 0,
            speed: Default::default(),
            training: None,
            trainer_sheet: None,
            export_sheet: None,
            eq_sheet: None,
            eq_naming: None,
            eq_drag: None,
            loops: HashMap::new(),
            marks: HashMap::new(),
            shaping: None,
            deleting_section: None,
            resume: Resume::load(&resume_file()),
            kept: std::time::Instant::now(),
            adding: None,
            wave_error: None,
            waveform: wave::View::default(),
            wave_scroll: Default::default(),
            section_held: None,
            panning: None,
            sweeping: None,
            smooth: Default::default(),
            started: std::time::Instant::now(),
            overview: Strip::default(),
            detail: Strip::default(),
            rows: Vec::new(),
            selected: 0,
            scroll: UniformListScrollHandle::new(),
            audio,
            now: None,
            favorites: Favorites::load(&favorites_file()),
            album: None,
            artist: None,
            playlist: Playlist::default(),
            queue: Queue::default(),
            sidebar: true,
            sections_collapsed: false,
            queue_at: None,
            playlists: Playlists::load(&playlists_file()),
            playlists_stamp: Playlists::stamp(&playlists_file()),
            playlist_view: None,
            backing_view: false,
            playlist_sort: None,
            add_to: None,
            info: None,
            lookup_scroll: gpui::ScrollHandle::new(),
            lookup: None,
            saving_info: None,
            order,
            renaming_playlist: None,
            deleting_playlist: false,
            clearing_queue: false,
            removing_variation: None,
            shuffle: false,
            media: Media::new(window),
            message: None,
            message_since: None,
            bar: Strip::default(),
            rail: Rc::default(),
            scrubbing: None,
            glide: None,
            track: Rc::default(),
            grab: None,
            over_track: false,
            seen_offset: Pixels::ZERO,
            scrolled_at: None,
            saved: Session::default(),
            saved_at: std::time::Instant::now(),
            kept_at: Duration::ZERO,
            quit_held: None,
            checking: false,
            updated: None,
        };
        odeion.apply_theme(cx);
        odeion.message = odeion.audio.error.clone().map(|e| (e, true));
        odeion.reindex(None);
        let session = Session::load(&session_file());
        if odeion.tracks.is_empty() {
            odeion.restoring = Some(session);
        } else {
            odeion.restore(session);
        }
        let aside: Vec<String> = state::take_set_aside().iter().map(|p| tilde(p)).collect();
        if let Some(note) = empty::set_aside(&aside) {
            odeion.message = Some((note, true));
        }
        if let Some(newer) = state::held() {
            odeion.message = Some((empty::held(state::VERSION, newer), true));
        }
        odeion.rescan();
        odeion
    }

    /// Walks the folders again in the background. The list stays as it was meanwhile.
    fn rescan(&mut self) {
        let roots = self.settings.roots();
        let (music, backing) = (self.settings.folders.clone(), self.settings.backing.clone());
        let cached = self.tracks.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let counted = Arc::new(AtomicUsize::new(0));
        (self.scan_found, self.scan_shown) = (counted.clone(), 0);
        std::thread::spawn(move || {
            // The first scan's count is of songs: the backing tracks stay out of it.
            let walked = scan::walk_all(&roots, &counted, &|p| !scan::is_backing(&music, &backing, p));
            let (tracks, todo) = scan::merge(&roots, walked.found, cached, &walked.missed);
            let _ = tx.send((tracks, todo, walked.unreadable));
        });
        self.scanning = Some(rx);
        // Tags still being read belong to the old list; the new merge queues them again.
        self.tagging = None;
    }

    fn save_settings(&mut self) {
        if let Err(e) = self.settings.save(&settings_file()) {
            self.message = Some((format!("couldn't save settings: {e}"), true));
        }
    }

    /// Asks macOS for folders to add, then scans them.
    fn pick_folders(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some("Add".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(folders))) = picked.await {
                let _ = this.update(cx, |odeion, cx| {
                    let (added, elsewhere) = odeion.settings.add_folders(folders);
                    odeion.added_folders(added, &elsewhere, "backing tracks");
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// After folders were picked: saves and scans when any were new, and names those left
    /// out for being listed as the other kind (`as_what`: "music", "backing tracks").
    fn added_folders(&mut self, added: bool, elsewhere: &[PathBuf], as_what: &str) {
        if added {
            self.save_settings();
            self.rescan();
        }
        if !elsewhere.is_empty() {
            let names: Vec<String> = elsewhere.iter().map(|f| tilde(f)).collect();
            let is = if names.len() == 1 { "is" } else { "are" };
            let said = format!("{} {is} already listed as {as_what}: a folder is music or backing tracks, not both", empty::and(&names));
            self.message = Some((said, false));
        }
    }

    /// Asks macOS for folders of backing tracks to add, then scans them.
    fn pick_backing(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some("Add".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(folders))) = picked.await {
                let _ = this.update(cx, |odeion, cx| {
                    let (added, elsewhere) = odeion.settings.add_backing(folders);
                    odeion.added_folders(added, &elsewhere, "music");
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Asks GitHub for the latest release in the background, then says what it found in
    /// a dialog: up to date, a newer version with a Download button, or why it couldn't.
    fn check_for_updates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // One check at a time: another click while it runs waits for the same answer.
        if self.checking {
            return;
        }
        self.checking = true;
        self.message = Some((CHECKING.into(), false));
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let found = cx.background_executor().spawn(async { crate::update::check() }).await;
            let _ = this.update_in(cx, |odeion, window, cx| odeion.show_update(found, window, cx));
        })
        .detach();
    }

    /// Clears the card's note `note`, never a message that came after it.
    fn clear_note(&mut self, note: &str) {
        if self.message.as_ref().is_some_and(|(m, _)| m == note) {
            self.message = None;
        }
    }

    fn show_update(&mut self, found: Result<crate::update::Found, String>, window: &mut Window, cx: &mut Context<Self>) {
        use crate::update::Found;
        self.checking = false;
        self.clear_note(CHECKING);
        cx.notify();
        match found {
            Ok(Found::Latest(latest)) => {
                let current = env!("CARGO_PKG_VERSION");
                let detail = if !crate::update::newer(&latest, current) {
                    format!("Odeion {current} is the newest release.")
                } else {
                    format!("You have Odeion {current}; the newest release is {latest}.")
                };
                let _ = window.prompt(PromptLevel::Info, "You're on the latest version", Some(&detail), &["OK"], cx);
            }
            Ok(Found::Newer(release)) if self.updated.as_ref().is_some_and(|(v, _)| *v == release.version) => {
                let title = format!("Odeion {} is installed", release.version);
                let detail = "Restart Odeion to use it.";
                let answer = window.prompt(PromptLevel::Info, &title, Some(detail), &["Restart", "Later"], cx);
                cx.spawn(async move |this, cx| {
                    if answer.await == Ok(0) {
                        let _ = this.update(cx, |odeion, cx| odeion.restart_to_update(cx));
                    }
                })
                .detach();
            }
            Ok(Found::Newer(release)) => {
                let title = format!("Odeion {} is out", release.version);
                let current = env!("CARGO_PKG_VERSION");
                // Installed in place when it can be, else downloaded by hand, saying why.
                let at = match (&release.signature, crate::update::installed()) {
                    (Some(_), Ok(at)) => Ok(at),
                    (None, _) => Err("This release can't install itself: download it instead.".to_string()),
                    (_, Err(why)) => Err(why),
                };
                let (detail, choices) = match &at {
                    Ok(_) => (
                        format!("You have {current}. Odeion downloads it and puts it in place; restart to use it."),
                        ["Install", "Later"],
                    ),
                    Err(why) => (format!("You have {current}. {why}"), ["Download", "Later"]),
                };
                let answer = window.prompt(PromptLevel::Info, &title, Some(&detail), &choices, cx);
                cx.spawn_in(window, async move |this, cx| {
                    if answer.await != Ok(0) {
                        return;
                    }
                    let _ = this.update_in(cx, |odeion, window, cx| match at {
                        Ok(at) => odeion.install_update(release, at, window, cx),
                        Err(_) => cx.open_url(&release.download),
                    });
                })
                .detach();
            }
            Err(why) => {
                let _ = window.prompt(PromptLevel::Warning, "Couldn't check for updates", Some(&why), &["OK"], cx);
            }
        }
    }

    /// Downloads `release` and puts it in place of the copy at `at` in the background
    /// (`update::install`); then the title bar offers Restart to Update. A failure says
    /// why and offers the download by hand.
    fn install_update(
        &mut self,
        release: crate::update::Release,
        at: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.checking {
            return;
        }
        self.checking = true;
        self.message = Some((DOWNLOADING.into(), false));
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let (done, release, at) = cx
                .background_executor()
                .spawn(async move { (crate::update::install(&release, &at), release, at) })
                .await;
            let failed = this
                .update(cx, |odeion, cx| {
                    odeion.checking = false;
                    odeion.clear_note(DOWNLOADING);
                    cx.notify();
                    match done {
                        Ok(version) => {
                            odeion.message = Some((format!("Odeion {version} is installed: restart to use it"), false));
                            odeion.updated = Some((version, at));
                            None
                        }
                        Err(why) => Some(why),
                    }
                })
                .ok()
                .flatten();
            if let Some(why) = failed {
                let answer =
                    cx.prompt(PromptLevel::Warning, "Couldn't install the update", Some(&why), &["Download", "OK"]);
                if answer.await == Ok(0) {
                    let _ = cx.update(|_, cx| cx.open_url(&release.download));
                }
            }
        })
        .detach();
    }

    /// Saves, then opens the copy an update put in place and quits this one.
    fn restart_to_update(&mut self, cx: &mut Context<Self>) {
        let Some((_, at)) = self.updated.clone() else { return };
        // A save that fails holds the restart back, as it does a quit.
        if !self.save_before_going("restart again to restart anyway") {
            cx.notify();
            return;
        }
        match crate::update::reopen(&at) {
            Ok(()) => cx.quit(),
            Err(e) => {
                self.message = Some((format!("couldn't reopen Odeion ({e}); open it again to use the update"), true));
                cx.notify();
            }
        }
    }

    /// Asks macOS for a folder to keep odeion's data in, then reopens odeion from it.
    fn pick_data_dir(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Use".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(mut dirs))) = picked.await
                && let Some(dir) = dirs.pop()
            {
                let _ = this.update(cx, |odeion, cx| odeion.switch_data_dir(Some(dir), cx));
            }
        })
        .detach();
    }

    /// Keeps odeion's data in `dir` (the default for `None`): saves where everything is in
    /// the folder used now, then reopens odeion from the new one.
    fn switch_data_dir(&mut self, dir: Option<PathBuf>, cx: &mut Context<Self>) {
        let default = state::default_data_dir();
        if dir.clone().unwrap_or_else(|| default.clone()) == state::data_dir() {
            return;
        }
        self.keep_spot();
        self.store_resume();
        self.save_session();
        if let Err(e) = state::choose_data_dir(&default, dir.as_deref()) {
            self.message = Some((format!("couldn't choose the data folder: {e}"), true));
            return cx.notify();
        }
        // From the app bundle, through `open`, so it comes back as the app; from source,
        // the same binary again.
        let exe = std::env::current_exe().unwrap_or_default();
        let bundle = exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app"));
        match crate::update::reopen(bundle.unwrap_or(&exe)) {
            Ok(_) => cx.quit(),
            Err(e) => {
                self.message = Some((format!("couldn't reopen Odeion ({e}); open it again to use the folder"), true));
                cx.notify();
            }
        }
    }

    fn remove_folder(&mut self, i: usize) {
        if i < self.settings.folders.len() {
            self.settings.folders.remove(i);
            self.save_settings();
            self.rescan();
        }
    }

    fn remove_backing(&mut self, i: usize) {
        if i < self.settings.backing.len() {
            self.settings.backing.remove(i);
            self.save_settings();
            self.rescan();
        }
    }

    /// Removes the folder `row` lists, a music or a backing-track folder; any other row is
    /// left alone. The highlight stays on the row now in its place.
    fn remove_folder_row(&mut self, row: Pref) {
        match row {
            Pref::Folder(i) => self.remove_folder(i),
            Pref::Backing(i) => self.remove_backing(i),
            _ => return,
        }
        let last = self.pref_rows().len().saturating_sub(1);
        if let Some(prefs) = &mut self.prefs {
            prefs.row = prefs.row.min(last);
        }
    }

    /// What decides the settings' rows now.
    fn pref_layout(&self) -> prefs::Layout {
        prefs::Layout {
            folders: self.settings.folders.len(),
            backing: self.settings.backing.len(),
            custom_data: custom_data_dir(),
        }
    }

    /// The open section's rows.
    fn pref_rows(&self) -> Vec<Pref> {
        let section = self.prefs.as_ref().map(|p| p.section).unwrap_or_default();
        prefs::rows(section, self.pref_layout())
    }

    /// The highlighted settings row, while no picker is open over it.
    fn pref_at(&self) -> Option<Pref> {
        let prefs = self.prefs.as_ref().filter(|p| p.picker.is_none() && p.choosing.is_none())?;
        self.pref_rows().get(prefs.row).copied()
    }

    /// Opens `section` of the settings at its first row, closing a theme picker (back to
    /// the saved theme) or output picker left open on the page before.
    fn pref_section(&mut self, section: Section) {
        let Some(prefs) = &mut self.prefs else { return };
        if let Some(picker) = prefs.picker.take()
            && let Some(t) = picker.themes.into_iter().find(|t| t.saved() == self.settings.theme)
        {
            theme::set_active(t);
        }
        (prefs.choosing, prefs.section, prefs.row) = (None, section, 0);
    }

    /// Highlights `row` in the settings, opening its section.
    fn pref_go(&mut self, row: Pref) {
        let section = prefs::Section::ALL
            .into_iter()
            .find(|&s| prefs::rows(s, self.pref_layout()).contains(&row))
            .unwrap_or_default();
        let at = prefs::rows(section, self.pref_layout()).iter().position(|&r| r == row).unwrap_or(0);
        if let Some(prefs) = &mut self.prefs {
            (prefs.section, prefs.row) = (section, at);
        }
    }

    /// Changes the sort order (by a drag, a click or a key on its settings row), keeps it
    /// and re-sorts the library at once, the highlighted song staying highlighted. The
    /// row's highlight goes to the field `change` returns.
    fn change_order(&mut self, change: impl FnOnce(&mut Order) -> usize) {
        let chip = change(&mut self.order);
        self.pref_go(Pref::Sort);
        if let Some(prefs) = &mut self.prefs {
            prefs.chip = chip.min(order::Field::ALL.len() - 1);
        }
        let text = self.order.text();
        if text != self.settings.sort {
            self.settings.sort = text;
            self.save_settings();
            let keep = self.selected_path();
            self.reindex(keep);
        }
    }

    /// Keys on the sort order's row: ← → (Vim `h l`) pick a field, with ⇧ move it, Enter
    /// or Space turns it the other way round or adds it, ⌫ (Vim `dd`) takes it out.
    /// Returns whether the key was one of these.
    fn sort_key(&mut self, k: &gpui::Keystroke, vim: bool, dd: bool) -> bool {
        let Some(chip) = self.prefs.as_ref().map(|p| p.chip) else { return false };
        let used = self.order.0.len();
        let all = used + self.order.unused().len();
        let shift = k.modifiers.shift;
        let left = k.key == "left" || (vim && k.key == "h");
        let right = k.key == "right" || (vim && k.key == "l");
        match k.key.as_str() {
            _ if left && shift && chip > 0 && chip < used => {
                let field = self.order.0[chip].field;
                self.change_order(|o| {
                    o.place(field, chip - 1);
                    chip - 1
                });
            }
            _ if right && shift && chip + 1 < used => {
                let field = self.order.0[chip].field;
                self.change_order(|o| {
                    o.place(field, chip + 1);
                    chip + 1
                });
            }
            _ if left || right => {
                let chip = if left { chip.saturating_sub(1) } else { (chip + 1).min(all - 1) };
                if let Some(prefs) = &mut self.prefs {
                    prefs.chip = chip;
                }
            }
            "enter" | "space" if chip < used => self.change_order(|o| {
                o.reverse(chip);
                chip
            }),
            "enter" | "space" => {
                if let Some(&field) = self.order.unused().get(chip - used) {
                    self.change_order(|o| {
                        o.place(field, used);
                        used
                    });
                }
            }
            _ if (dd || k.key == "backspace") && chip < used => self.change_order(|o| {
                o.remove(chip);
                chip.min(o.0.len() - 1)
            }),
            _ => return false,
        }
        true
    }

    /// Draws with the theme the settings choose: the editor theme when one is chosen and
    /// still installed, otherwise odeion's own for the Appearance (on Auto, as macOS is now).
    fn apply_theme(&self, cx: &gpui::App) {
        let editor = Some(self.settings.theme.as_str())
            .filter(|name| !theme::is_own(name))
            .and_then(|name| theme::editor(&theme::zed_dirs(), name));
        let t = editor.unwrap_or_else(|| {
            // Unforced first, so on Auto macOS's own appearance is what's read.
            if self.settings.appearance == theme::Appearance::Auto {
                cx.set_window_appearance(None);
            }
            theme::own(&self.settings.theme, self.settings.appearance, system_dark(cx.window_appearance()))
        });
        self.draw_with(t, cx);
    }

    /// Draws with `t`, the window's own chrome (its edge, the traffic lights) matching it.
    /// Odeion's own theme on Auto leaves the chrome to macOS, which is how it follows.
    fn draw_with(&self, t: Theme, cx: &gpui::App) {
        let follows = !t.editor && self.settings.appearance == theme::Appearance::Auto;
        let forced = if t.dark { gpui::WindowAppearance::Dark } else { gpui::WindowAppearance::Light };
        cx.set_window_appearance((!follows).then_some(forced));
        theme::set_active(t);
    }

    /// The settings row's next Appearance: Auto, Light, Dark. It means odeion's own schemes,
    /// so from an editor theme the first press goes back to Odeion as it was.
    fn next_appearance(&mut self, cx: &gpui::App) {
        if theme::is_own(&self.settings.theme) {
            self.settings.appearance = self.settings.appearance.next();
        } else {
            self.settings.theme.clear();
        }
        self.apply_theme(cx);
        self.save_settings();
    }

    fn open_picker(&mut self, cx: &gpui::App) {
        let owns = theme::owns(self.settings.appearance, system_dark(cx.window_appearance()));
        let themes = theme::available(&theme::zed_dirs(), owns);
        let selected = themes
            .iter()
            .position(|t| t.saved() == self.settings.theme)
            .unwrap_or(0);
        if let Some(prefs) = &mut self.prefs {
            prefs.picker = Some(Picker { themes, query: String::new(), selected, wheel: 0. });
        }
    }

    /// Keeps a theme: draws with it and saves it.
    fn keep_theme(&mut self, t: Theme, cx: &gpui::App) {
        self.settings.theme = t.saved();
        self.draw_with(t, cx);
        self.save_settings();
        if let Some(prefs) = &mut self.prefs {
            prefs.picker = None;
        }
    }

    /// Closes the ⌘, page, dropping a theme that was only being previewed.
    fn close_prefs(&mut self) {
        if let Some(Prefs { picker: Some(picker), .. }) = self.prefs.take()
            && let Some(t) = picker.themes.into_iter().find(|t| t.saved() == self.settings.theme)
        {
            theme::set_active(t);
        }
    }

    /// Opens the output picker, listing the devices on a thread.
    fn open_outputs(&mut self) {
        let Some(prefs) = &mut self.prefs else { return };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(crate::audio::outputs());
        });
        (prefs.choosing, prefs.listing) = (Some(0), Some(rx));
    }

    /// Plays through entry `i` of the picker (0 the system's), and keeps it.
    fn choose_output(&mut self, i: usize) {
        let Some(prefs) = &mut self.prefs else { return };
        let Some(chosen) = (match i {
            0 => Some(None),
            i => prefs.outputs.get(i - 1).map(|o| Some(o.clone())),
        }) else {
            return;
        };
        prefs.choosing = None;
        prefs.chosen = chosen.as_ref().map(|o| o.name.clone());
        self.settings.output = chosen.map(|o| o.id);
        self.audio.chosen = self.settings.output.clone();
        self.save_settings();
        if let Some(name) = self.audio.follow_output() {
            self.message = Some((format!("playing through {name}"), false));
        }
    }

    fn toggle_keyboard(&mut self) {
        self.settings.keyboard = match self.settings.keyboard {
            Keyboard::Mac => Keyboard::Vim,
            Keyboard::Vim => Keyboard::Mac,
        };
        self.pending = None;
        self.save_settings();
    }

    fn vim(&self) -> bool {
        self.settings.keyboard == Keyboard::Vim
    }

    /// Keys while the ⌘, page is open. `typed` is what the key types in the theme filter.
    /// ⌘1 to ⌘4 and Tab pick its sections here, not library and practice.
    fn prefs_key(&mut self, k: &gpui::Keystroke, typed: Option<String>, cx: &gpui::App) {
        let (cmd, ctrl) = keys::command_keys(k.modifiers.platform, k.modifiers.control);
        let vim = self.vim();
        let Some(prefs) = &mut self.prefs else { return };
        let vim = vim && prefs.picker.is_none() && !cmd && !ctrl;
        let up = k.key == "up" || (ctrl && k.key == "k") || (vim && k.key == "k");
        let down = k.key == "down" || (ctrl && k.key == "j") || (vim && k.key == "j");
        let dd = vim && k.key == "d" && std::mem::take(&mut prefs.delete);
        prefs.delete = vim && k.key == "d" && !dd;
        if let Some(picker) = &mut prefs.picker {
            let n = picker.shown().len();
            match k.key.as_str() {
                "escape" => {
                    // Back to the saved theme, from before browsing.
                    if let Some(t) = picker.themes.iter().find(|t| t.saved() == self.settings.theme) {
                        theme::set_active(t.clone());
                    }
                    prefs.picker = None;
                    return;
                }
                "enter" => {
                    if let Some(t) = picker.highlighted().cloned() {
                        self.keep_theme(t, cx);
                    }
                    return;
                }
                _ if up && n > 0 => picker.selected = (picker.selected + n - 1) % n,
                _ if down && n > 0 => picker.selected = (picker.selected + 1) % n,
                "backspace" => {
                    picker.query.pop();
                    picker.selected = 0;
                }
                _ => {
                    let Some(text) = typed else {
                        return;
                    };
                    picker.query.push_str(&text);
                    picker.selected = 0;
                }
            }
            if let Some(t) = picker.highlighted() {
                theme::set_active(t.clone());
            }
            return;
        }
        if let Some(at) = prefs.choosing {
            let last = prefs.outputs.len();
            match k.key.as_str() {
                "escape" => prefs.choosing = None,
                // Nothing to pick until the devices are listed.
                "enter" | "space" if prefs.listing.is_none() => self.choose_output(at),
                _ if up => prefs.choosing = Some(at.saturating_sub(1)),
                _ if down => prefs.choosing = Some((at + 1).min(last)),
                _ => {}
            }
            return;
        }
        // ⌘1 to ⌘4 open a section, Tab and ⇧Tab go round them.
        let section = match k.key.as_str() {
            digit if cmd => Section::numbered(digit),
            "tab" => Some(prefs.section.step(!k.modifiers.shift)),
            _ => None,
        };
        if let Some(section) = section {
            (prefs.section, prefs.row) = (section, 0);
            return;
        }
        let (row, last) = (prefs.row, self.pref_rows().len().saturating_sub(1));
        let at = self.pref_at();
        if at == Some(Pref::Sort) && !cmd && !ctrl && self.sort_key(k, vim, dd) {
            return;
        }
        let Some(prefs) = &mut self.prefs else { return };
        match (k.key.as_str(), at) {
            ("escape", _) => self.close_prefs(),
            _ if up => prefs.row = row.saturating_sub(1),
            _ if down => prefs.row = (row + 1).min(last),
            // The row after a removed folder takes its place, or the Add row below.
            (_, Some(at)) if dd || k.key == "backspace" => self.remove_folder_row(at),
            ("enter" | "space", Some(Pref::Appearance)) => self.next_appearance(cx),
            ("enter" | "space", Some(Pref::Theme)) => self.open_picker(cx),
            ("enter" | "space", Some(Pref::Keyboard)) => self.toggle_keyboard(),
            ("enter" | "space", Some(Pref::Output)) => self.open_outputs(),
            _ => {}
        }
    }

    fn poll(&mut self, cx: &mut Context<Self>) {
        let mut changed = self.audio.tick();
        if let Some(e) = self.audio.failed.take() {
            let title = self.now.as_ref().map_or("the song", |n| n.title.as_str());
            self.message = Some((empty::cant_play(title, &scan::plain(&e)), true));
        }
        // A message stays a few seconds, an error longer.
        match &self.message {
            Some((text, error)) => match &self.message_since {
                Some((shown, since)) if shown == text => {
                    if since.elapsed() > Duration::from_secs(if *error { 10 } else { 4 }) {
                        (self.message, self.message_since) = (None, None);
                        changed = true;
                    }
                }
                _ => self.message_since = Some((text.clone(), std::time::Instant::now())),
            },
            None => self.message_since = None,
        }
        // The trainer: the speed for how often the loop has come round since it began.
        if let Some(base) = self.training {
            let wraps = self.audio.wraps();
            // A recording opened anew counts from zero again.
            let base = if wraps < base { 0 } else { base };
            self.training = Some(base);
            let percent = self.settings.trainer.percent(wraps - base);
            if percent != self.speed.now() {
                self.speed.set(percent);
                self.apply_speed();
                changed = true;
            }
        }
        if let Some(prefs) = &mut self.prefs
            && let Some(outputs) = prefs.listing.as_ref().and_then(|rx| rx.try_recv().ok())
        {
            // The picker opens on what plays now.
            let now = self.settings.output.as_ref().and_then(|id| outputs.iter().position(|o| &o.id == id));
            prefs.choosing = Some(now.map_or(0, |i| i + 1));
            (prefs.outputs, prefs.listing) = (outputs, None);
            changed = true;
        }
        if self.saved_at.elapsed() > SESSION_EVERY {
            self.save_session();
            // The output device is checked as often: headphones plugged in, AirPods
            // connecting, or a device chosen in settings coming back.
            if let Some(name) = self.audio.follow_output() {
                self.message = Some((format!("playing through {name}"), false));
                changed = true;
            }
            // And the playlists, for another program writing them.
            changed |= self.reload_playlists();
        }
        if self.scrolled_at.is_some_and(|at| at.elapsed() > SCROLLBAR_LINGERS) {
            self.scrolled_at = None;
            changed = true;
        }
        // Where the playing song is, kept now and then, so a crash loses little.
        if self.audio.playing() && self.kept.elapsed() > Duration::from_secs(5) {
            self.keep_spot();
            self.store_resume();
        }
        if self.scan_note.as_ref().is_some_and(|(_, since)| since.elapsed() > RESULT_FOR)
            && self.tagging.is_none()
        {
            self.scan_note = None;
            changed = true;
        }
        // Saved once a drag or resize settles, not on every step of it.
        if self.moved.is_some_and(|m| m.elapsed() > Duration::from_millis(500)) {
            self.moved = None;
            self.save_settings();
        }
        if let Some((path, rx)) = &self.reading
            && let Ok(result) = rx.try_recv()
        {
            match result {
                Ok(parts) => {
                    self.wave = Some((path.clone(), Rc::new(wave::mix(&parts))));
                    if parts.len() > 1 {
                        self.stem_waves = parts.into_iter().map(Rc::new).collect();
                    }
                }
                Err(e) => self.wave_error = Some(e),
            }
            self.reading = None;
            changed = true;
        }
        if let Some((song, rx)) = &self.adding
            && let Some(result) = match rx.try_recv() {
                Ok(result) => Some(result),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    Some(Err("the reader stopped without an answer".into()))
                }
            }
        {
            let song = song.clone();
            self.adding = None;
            match result {
                Ok(v) => {
                    let how = match v.offset {
                        Some(o) if o.abs() < 0.002 => "lined up with the song".to_string(),
                        Some(o) => format!("lined up, {:+.3} s from the song", o),
                        None => "on its own timeline".to_string(),
                    };
                    let what = if v.files.len() > 1 { format!("{} stems", v.files.len()) } else { v.label.clone() };
                    // Said first, so a failure to store replaces it rather than hides.
                    self.message = Some((format!("added {what}, {how}; v switches"), false));
                    self.variations.add(&song, v);
                    self.store_variations();
                    let keep = self.selected_path();
                    self.rebuild_rows();
                    self.reindex(keep);
                }
                Err(e) => self.message = Some((format!("couldn't add that: {e}"), true)),
            }
            changed = true;
        }
        if let Some((path, rx)) = &self.finding
            && let Ok(result) = rx.try_recv()
        {
            // Without beats the grid simply stays off for this song; the waveform still
            // reports a song that can't be read.
            if let Ok(found) = result {
                self.beats = Some((path.clone(), Rc::new(found)));
            }
            self.finding = None;
            changed = true;
        }
        if self.audio.ended() && self.next_song() {
            changed = true;
        }
        let events: Vec<_> = self.media.iter().flat_map(|m| m.events.try_iter()).collect();
        for event in events {
            self.media_event(event);
            changed = true;
        }
        if let (Some(media), Some(now)) = (&mut self.media, &self.now) {
            media.show(now, self.audio.duration);
            media.status(self.audio.playing(), self.audio.position());
        }
        // The first scan's count, while the empty list shows it.
        if self.scanning.is_some() && self.tracks.is_empty() {
            let found = self.scan_found.load(Ordering::Relaxed);
            if found != self.scan_shown {
                self.scan_shown = found;
                changed = true;
            }
        }
        if let Some((tracks, todo, unreadable)) = self.scanning.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.scanning = None;
            let named: Vec<(String, String)> =
                unreadable.iter().map(|(path, why)| (tilde(path), why.clone())).collect();
            if let Some(note) = empty::cant_read(&named) {
                self.message = Some((note, true));
            }
            self.unreadable = unreadable;
            let keep = self.selected_path();
            let (new, gone) = scan::changes(&self.tracks, &tracks);
            self.scan_note = ui::scan_result(new, gone).map(|n| (n, std::time::Instant::now()));
            self.tracks = tracks;
            self.tags_left = todo.len();
            self.tags_total = todo.len();
            if !todo.is_empty() {
                self.tagging = Some(scan::tag_in_background(
                    todo,
                    state::data_dir().join("covers"),
                ));
            }
            self.reindex(keep);
            // Only once there are songs: a folder that couldn't be read gave none.
            if !self.tracks.is_empty()
                && let Some(session) = self.restoring.take()
            {
                self.restore(session);
            }
            scan::save_cache(&cache_file(), &self.tracks);
            changed = true;
        }
        changed |= self.saved_info();
        if let Some(l) = &mut self.lookup && l.poll() {
            self.lookup_scroll.scroll_to_item(l.at);
            changed = true;
        }
        if let Some(rx) = &self.tagging {
            let mut done = false;
            let mut tagged = Vec::new();
            loop {
                match rx.try_recv() {
                    Ok(track) => tagged.push(track),
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        done = true;
                        break;
                    }
                }
            }
            if !tagged.is_empty() {
                self.tags_left = self.tags_left.saturating_sub(tagged.len());
                self.unsaved += tagged.len();
                for track in tagged {
                    if let Some(&i) = self.by_path.get(&track.path) {
                        if self.now.as_ref().is_some_and(|n| n.path == track.path) {
                            self.now = Some(track.clone());
                        }
                        self.tracks[i] = track;
                    }
                }
                self.reindex(self.selected_path());
                changed = true;
            }
            if done || self.unsaved >= SAVE_EVERY {
                scan::save_cache(&cache_file(), &self.tracks);
                self.unsaved = 0;
            }
            if done {
                self.tagging = None;
                // The result shows once everything is read, not while the tags hide it.
                if let Some((_, since)) = &mut self.scan_note {
                    *since = std::time::Instant::now();
                }
                changed = true;
            }
        }
        if changed {
            cx.notify();
        }
    }

    fn selected_path(&self) -> Option<PathBuf> {
        self.selected_track().map(|t| t.path.clone())
    }

    /// Re-sorts, rebuilds the lookup and the rows, keeping `keep` selected. Take it before
    /// replacing the tracks: the selection is a row, which means nothing in a new list.
    fn reindex(&mut self, keep: Option<PathBuf>) {
        library::sort(&mut self.tracks, &self.order);
        self.by_path = self
            .tracks
            .iter()
            .enumerate()
            .map(|(i, t)| (t.path.clone(), i))
            .collect();
        let was = self.selected;
        self.rebuild_rows();
        // A favourite is listed twice; stay on the copy nearest the old cursor.
        if let Some(path) = keep
            && let Some(&i) = self.by_path.get(&path)
            && let Some(row) = (0..self.rows.len())
                .filter(|&r| matches!(self.rows[r], Row::Track(t) if t == i))
                .min_by_key(|&r| r.abs_diff(was))
        {
            self.selected = row;
        }
    }

    fn rebuild_rows(&mut self) {
        // A glide aimed at the old list would drag the new one along.
        self.glide = None;
        self.rows.clear();
        // An album, artist or playlist open: its songs in its order, the search finding
        // among them.
        let open = if let Some(of) = &self.album {
            // The album's header sits above the list, see `render_album`.
            Some(self.same_kind(library::album(&self.tracks, of), of))
        } else if let Some(of) = &self.artist {
            // Likewise the artist's, see `render_artist`.
            Some(self.same_kind(library::artist(&self.tracks, of), of))
        } else if self.backing_view {
            // The backing tracks, in library order; the header is `render_backing`.
            // One linked to a song as its variation plays from the song, as in the library.
            Some(
                (0..self.tracks.len())
                    .filter(|&i| self.is_backing(&self.tracks[i].path) && !self.variations.is_variation(&self.tracks[i].path))
                    .collect(),
            )
        } else {
            // In the playlist's order, or as its headers sort it; songs gone since a
            // rescan aren't listed.
            self.playlist_view.and_then(|i| self.playlists.get(i)).map(|named| {
                let mut songs: Vec<usize> = named.songs.iter().filter_map(|p| self.by_path.get(p).copied()).collect();
                if let Some((column, reversed)) = self.playlist_sort {
                    library::sort_by(&self.tracks, &mut songs, column, reversed);
                }
                songs
            })
        };
        if let Some(songs) = open {
            let songs = library::filter(&self.tracks, &songs, &self.query);
            // An artist's songs in the grouped view sit under each album.
            if self.artist.is_some() && self.grouped() {
                self.rows.extend(library::by_album(&self.tracks, &songs).into_iter().map(Row::from));
            } else if self.backing_view && self.album.is_none() && self.artist.is_none() && self.grouped() {
                // The backing tracks group as the full list does, under each artist (or
                // the folder that stands for one).
                let rows = self.list_rows(&songs);
                self.rows.extend(rows);
            } else {
                self.rows.extend(songs.into_iter().map(Row::Track));
            }
        } else if self.query.trim().is_empty() {
            // Library order, since the tracks are sorted.
            let favorites = self.favourite_songs();
            // Backing tracks have a place of their own, never the library.
            let songs: Vec<usize> = (0..self.tracks.len())
                .filter(|&i| !self.variations.is_variation(&self.tracks[i].path) && !self.is_backing(&self.tracks[i].path))
                .collect();
            if !favorites.is_empty() {
                self.rows.push(Row::Header("Favourites".into()));
                let rows = self.list_rows(&favorites);
                self.rows.extend(rows);
                self.rows.push(Row::Header("Library".into()));
            }
            let rows = self.list_rows(&songs);
            self.rows.extend(rows);
        } else {
            // Playlists by name first, then songs, each its own run.
            let playlists: Vec<usize> = (0..self.playlists.all().len())
                .filter(|&i| library::named(&self.playlists.all()[i].name, &self.query))
                .collect();
            // Backing tracks after the songs, under their own header.
            let (backing, songs): (Vec<usize>, Vec<usize>) = library::search(&self.tracks, &self.query)
                .into_iter()
                .filter(|&i| !self.variations.is_variation(&self.tracks[i].path))
                .partition(|&i| self.is_backing(&self.tracks[i].path));
            if !playlists.is_empty() {
                self.rows.push(Row::Header("Playlists".into()));
                self.rows.extend(playlists.into_iter().map(Row::Playlist));
            }
            if !songs.is_empty() && (!self.rows.is_empty() || !backing.is_empty()) {
                self.rows.push(Row::Header("Songs".into()));
            }
            self.rows.extend(songs.into_iter().map(Row::Track));
            if !backing.is_empty() {
                self.rows.push(Row::Header("Backing tracks".into()));
                self.rows.extend(backing.into_iter().map(Row::Track));
            }
        }
        self.selected = self.first_track_row(0, 1).unwrap_or(0);
    }

    /// Whether the list shows the backing tracks (not an album or artist opened from them).
    fn backing_shown(&self) -> bool {
        self.backing_view && self.album.is_none() && self.artist.is_none()
    }

    /// Whether a file is a backing track, by the folders listed (`scan::is_backing`).
    fn is_backing(&self, path: &std::path::Path) -> bool {
        scan::is_backing(&self.settings.folders, &self.settings.backing, path)
    }

    /// Whether a file can be a favourite: songs can, backing tracks can't (they have a
    /// place of their own, and the favourites head the library).
    fn can_favorite(&self, path: &std::path::Path) -> bool {
        !self.is_backing(path)
    }

    /// The favourites in library order, without backing tracks favourited before they
    /// couldn't be.
    fn favourite_songs(&self) -> Vec<usize> {
        let mut favorites: Vec<usize> = self
            .favorites
            .0
            .iter()
            .filter_map(|p| self.by_path.get(p).copied())
            .filter(|&i| self.can_favorite(&self.tracks[i].path))
            .collect();
        favorites.sort();
        favorites
    }

    /// `songs` (an album's or artist's) of the same kind as `of`: a backing track's are
    /// backing tracks, a song's are songs.
    fn same_kind(&self, songs: Vec<usize>, of: &Track) -> Vec<usize> {
        let backing = self.is_backing(&of.path);
        songs.into_iter().filter(|&i| self.is_backing(&self.tracks[i].path) == backing).collect()
    }

    /// The full list's songs as rows: grouped under each artist when that's the view.
    fn list_rows(&self, songs: &[usize]) -> Vec<Row> {
        match self.settings.list {
            ListView::Columns => songs.iter().map(|&i| Row::Track(i)).collect(),
            ListView::Grouped => {
                library::grouped(&self.tracks, songs, self.order.first().field).into_iter().map(Row::from).collect()
            }
        }
    }

    /// Whether the rows are grouped in the grouped view: the full list under artists, an
    /// artist's songs under albums (an artist opened from a playlist shows over it).
    fn grouped(&self) -> bool {
        self.settings.list == ListView::Grouped
            && (self.playlist_view.is_none() || self.artist.is_some())
            && self.album.is_none()
            && self.query.trim().is_empty()
    }

    /// The first row from `from` that can be highlighted (a song or a playlist),
    /// stepping by `step`.
    fn first_track_row(&self, from: usize, step: isize) -> Option<usize> {
        let mut i = from as isize;
        while i >= 0 && (i as usize) < self.rows.len() {
            if matches!(self.rows[i as usize], Row::Track(_) | Row::Playlist(_)) {
                return Some(i as usize);
            }
            i += step;
        }
        None
    }

    fn selected_track(&self) -> Option<&Track> {
        match self.rows.get(self.selected)? {
            Row::Track(i) => self.tracks.get(*i),
            Row::Header(_) | Row::Artist(..) | Row::Album(..) | Row::Group(..) | Row::Playlist(_) => None,
        }
    }

    fn move_selection(&mut self, by: isize) {
        self.glide = None;
        // An empty list (a search finding nothing, an empty playlist) has nowhere to go.
        if self.rows.is_empty() {
            return;
        }
        let target = (self.selected as isize + by).clamp(0, self.rows.len() as isize - 1);
        let step = if by < 0 { -1 } else { 1 };
        if let Some(row) = self
            .first_track_row(target.max(0) as usize, step)
            .or_else(|| self.first_track_row(target.max(0) as usize, -step))
        {
            self.selected = row;
            // A row off screen is brought in at the edge it comes from: one row's
            // scroll, not a page's (always `Top` threw a row below the view to the top).
            let edge = if by > 0 { ScrollStrategy::Bottom } else { ScrollStrategy::Top };
            self.scroll.scroll_to_item(row, edge);
        }
    }

    /// Plays a song as it was left: its recording, slow-down and loops, and, when Odeion
    /// reopens on it (`pick`), its playhead. Played any other way it starts from the top.
    fn play(&mut self, track: Track, pick: bool) {
        self.keep_spot();
        (self.shaping, self.dragging, self.panning, self.section_held) = (None, None, None, None);
        self.waveform = wave::View::default();
        (self.sweeping, self.deleting_section) = (None, None);
        self.store_resume();
        self.variation = 0;
        self.muted.clear();
        self.solo = None;
        let spot = self.resume.of(&track.path).cloned().unwrap_or_default();
        self.loops.extend(spot.loops.clone());
        self.marks.extend(spot.marks.clone());
        self.levels.extend(spot.levels.clone());
        self.mutes.extend(spot.muted.clone());
        self.speed = spot.pace();
        self.training = None;
        self.audio.set_speed(self.speed.factor());
        self.audio.set_pitch(self.speed.pitch());
        let at = if pick { spot.start(track.seconds.map(Duration::from_secs)) } else { Duration::ZERO };
        let variations = self.variations.of(&track.path).len();
        self.audio.play(std::slice::from_ref(&track.path), &[1.0]);
        if self.wave.as_ref().is_none_or(|(p, _)| *p != track.path) {
            self.read_wave(vec![track.path.clone()]);
        }
        if self.beats.as_ref().is_none_or(|(p, _)| *p != track.path) {
            let (tx, rx) = std::sync::mpsc::channel();
            let (path, size, modified) = (track.path.clone(), track.size, track.modified);
            std::thread::spawn(move || {
                let dir = state::data_dir().join("beats");
                let _ = tx.send(beats::cached(&path, size, modified, &dir));
            });
            self.finding = Some((track.path.clone(), rx));
            self.beats = None;
        }
        let path = track.path.clone();
        self.now = Some(track);
        self.message = None;
        if (1..=variations).contains(&spot.variation) {
            self.open_recording(spot.variation, at);
        } else {
            self.audio.looping = self.loops.get(&path).copied().unwrap_or_default();
            self.audio.resume_at(at);
        }
    }

    /// What odeion shows now, as the next start should show it.
    fn session(&self) -> Session {
        Session {
            playing: self.now.as_ref().map(|n| n.path.clone()),
            list: self.playlist.list().to_vec(),
            selected: self.selected_path(),
            practice: self.practice,
            scales: self.scales_open,
            scale: self.scales.saved(),
            album: self.album.as_ref().map(|t| t.path.clone()),
            artist: self.artist.as_ref().map(|t| t.path.clone()),
            playlist: self.playlist_view.and_then(|i| self.playlists.get(i)).map(|p| p.name.clone()),
            backing: self.backing_view,
            grid: self.grid,
            waveform: self.waveform,
            queue: self.queue.clone(),
            sidebar_collapsed: !self.sidebar,
            sections_collapsed: self.sections_collapsed,
        }
    }

    /// Saves the session when it changed, and the paused playhead when it moved (while
    /// playing, `poll` keeps it every few seconds), so closing the window loses nothing.
    /// Saves what odeion shows, when it changed. Returns whether that worked.
    fn save_session(&mut self) -> bool {
        self.saved_at = std::time::Instant::now();
        // Not restored yet: the file still holds the session to open as.
        if self.restoring.is_some() {
            return true;
        }
        let session = self.session();
        let mut saved = true;
        if session != self.saved {
            match session.store(&session_file()) {
                // Kept as saved only once written, so a failed save is tried again.
                Ok(()) => self.saved = session,
                Err(e) => {
                    self.message = Some((format!("couldn't save the session: {e}"), true));
                    saved = false;
                }
            }
        }
        if self.now.is_some()
            && !self.audio.playing()
            && !self.audio.loading()
            && self.audio.position() != self.kept_at
        {
            self.keep_spot();
            saved &= self.store_resume();
        }
        saved
    }

    /// Opens as odeion was left: the song that was playing, paused where it was (in its
    /// recording, with its loops), the view, the grid and zoom, and the highlighted song.
    fn restore(&mut self, session: Session) {
        let track = |odeion: &Self, path: &Option<PathBuf>| {
            path.as_ref().and_then(|p| odeion.by_path.get(p)).map(|&i| odeion.tracks[i].clone())
        };
        self.grid = session.grid;
        self.queue = session.queue.clone();
        self.sidebar = !session.sidebar_collapsed;
        self.sections_collapsed = session.sections_collapsed;
        self.queue.retain(|p| self.by_path.contains_key(p));
        if let Some(song) = track(self, &session.playing) {
            self.play(song, true);
            self.waveform = session.waveform;
            self.audio.open_paused();
        }
        self.album = track(self, &session.album);
        self.artist = track(self, &session.artist).filter(|_| self.album.is_none());
        self.playlist_view = session.playlist.as_deref().and_then(|name| self.playlists.find(name));
        self.backing_view = session.backing && self.playlist_view.is_none();
        self.practice = session.practice;
        self.scales_open = session.scales;
        self.scales = Scales::from_saved(&session.scale);
        self.reindex(session.selected.clone());
        self.scroll.scroll_to_item(self.selected, ScrollStrategy::Center);
        // The reopened song plays on through the list it was started from.
        if let Some(path) = self.now.as_ref().map(|n| n.path.clone()) {
            let row = if self.selected_path().as_ref() == Some(&path) {
                Some(self.selected)
            } else {
                self.rows.iter().position(|r| matches!(r, Row::Track(i) if self.tracks[*i].path == path))
            };
            let shown = row.map(|r| self.run_around(r)).unwrap_or_default();
            let list = Playlist::reopened(session.list.clone(), shown, &path);
            self.playlist = Playlist::new(list, &path, self.seed());
        }
        self.saved = session;
    }

    /// Notes where the playing song is: its recording, slow-down, playhead and loops.
    fn keep_spot(&mut self) {
        let Some(now) = self.now.clone() else { return };
        self.kept_at = self.audio.position();
        if let Some(recording) = self.recording() {
            self.loops.insert(recording, self.audio.looping);
        }
        let recordings = std::iter::once(now.path.clone())
            .chain(self.variations.of(&now.path).iter().filter_map(|v| v.files.first().cloned()));
        let loops = recordings
            .filter_map(|r| self.loops.get(&r).map(|l| (r, *l)))
            .filter(|(_, l)| l.start.is_some() || l.end.is_some())
            .collect();
        let marks = std::iter::once(now.path.clone())
            .chain(self.variations.of(&now.path).iter().filter_map(|v| v.files.first().cloned()))
            .filter_map(|r| self.marks.get(&r).map(|m| (r, *m)))
            .collect();
        let levels = self
            .variations
            .of(&now.path)
            .iter()
            .filter_map(|v| v.files.first())
            .filter_map(|r| self.levels.get(r).map(|l| (r.clone(), l.clone())))
            .filter(|(_, l)| l.iter().any(|l| *l != 1.0))
            .collect();
        let muted = self
            .variations
            .of(&now.path)
            .iter()
            .filter_map(|v| v.files.first())
            .filter_map(|r| self.mutes.get(r).map(|m| (r.clone(), m.clone())))
            .collect();
        let spot = Spot {
            variation: self.variation,
            pace: Some(self.speed),
            at: self.audio.position(),
            loops,
            marks,
            levels,
            muted,
            ..Spot::default()
        };
        self.resume.keep(&now.path, spot);
        self.kept = std::time::Instant::now();
    }

    /// Everything kept before odeion goes: where the song is, and the session.
    /// Saves before quitting, and says whether to quit: when a save fails the first quit
    /// is held back with the error showing, so it isn't lost as the window goes; quitting
    /// again quits.
    fn save_for_quit(&mut self) -> bool {
        self.save_before_going("quit again to quit anyway")
    }

    /// `save_for_quit` for any way out (quitting, restarting to update), `again` saying
    /// how to go anyway.
    fn save_before_going(&mut self, again: &str) -> bool {
        self.keep_spot();
        let saved = self.store_resume() & self.save_session();
        if saved || self.quit_held.is_some_and(|at| at.elapsed() < QUIT_AGAIN) {
            return true;
        }
        self.quit_held = Some(std::time::Instant::now());
        if let Some((note, _)) = &self.message {
            self.message = Some((format!("{note}; {again}"), true));
        }
        false
    }

    /// Saves where songs were left. Returns whether that worked.
    fn store_resume(&mut self) -> bool {
        let result = self.resume.store(&resume_file());
        if let Err(e) = &result {
            self.message = Some((format!("couldn't save where songs were: {e}"), true));
        }
        result.is_ok()
    }

    /// Reads the waveform of what plays (stems summed), keyed by its first file.
    fn read_wave(&mut self, files: Vec<PathBuf>) {
        let (tx, rx) = std::sync::mpsc::channel();
        let key = files[0].clone();
        std::thread::spawn(move || {
            let _ = tx.send(files.iter().map(|f| wave::read(f)).collect());
        });
        self.reading = Some((key, rx));
        self.wave = None;
        self.wave_error = None;
        self.stem_waves.clear();
    }

    /// The speed: slower and faster by 5%, and what plays now, lit when it isn't full
    /// speed (a click there is `S`). Right-click or the chevron for presets and the
    /// trainer.
    fn speed_control(&self, narrow: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let t = t();
        let on = self.speed.on;
        let label = format!("{}%", self.speed.now());
        // What `S` does from here: to full speed, or back to the kept speed.
        let switch = match (on, self.speed.percent) {
            (true, kept) => format!("Full speed, again back to {kept}%"),
            (false, 100) => "Full speed; − slows it down".to_string(),
            (false, kept) => format!("Back to {kept}%, again full speed"),
        };
        div()
            .id("speed")
            .flex()
            .items_center()
            .h(px(46.))
            .p(px(3.))
            .gap(px(2.))
            .rounded_md()
            .bg(rgb(t.raised))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|odeion, e: &MouseDownEvent, _, cx| {
                    // Not also the now-playing card's menu around it.
                    cx.stop_propagation();
                    odeion.menu = Some((Menu::speed(), e.position));
                    cx.notify();
                }),
            )
            .child(self.tool("slower", "minus", "5% slower, pitch kept", Action::Speed(false), false, cx).w(px(if narrow { 28. } else { 38. })).h(px(38.)))
            .child(
                div()
                    .id("speed-now")
                    .h_full()
                    .w(px(if narrow { 54. } else { 66. }))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .text_xl().when(narrow, |d| d.text_base())
                    .cursor_pointer()
                    .map(|d| lit_cues(d, on))
                    .when(on, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                    .hover(|d| d.bg(rgb(t.hover)))
                    .text_color(rgb(if on { t.accent_text } else { t.text_dim }))
                    .slow_tooltip(self.tip(
                        format!("{switch}; the chevron or a right-click for presets and the trainer"),
                        &[Action::Slow],
                    ))
                    .child(label)
                    .on_click(cx.listener(|odeion, _, _, cx| odeion.act(Action::Slow, cx))),
            )
            .child(self.tool("faster", "plus", "5% faster, pitch kept", Action::Speed(true), false, cx).w(px(if narrow { 28. } else { 38. })).h(px(38.)))
            // The right-click menu by a plain click too.
            .child(
                self.button("speed-menu", "chevron-down", "Speed presets and the trainer's settings", &[], false, cx, |odeion, e, _| {
                    odeion.menu = Some((Menu::speed(), e.position()));
                })
                .w(px(28.)).h(px(38.)),
            )
    }

    /// The pitch: down and up a semitone, and what plays now, lit when shifted. The
    /// wheel over it moves 5 cents; right-click for cents and back to as recorded.
    fn pitch_control(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = t();
        let cents = self.speed.pitch();
        let on = cents != 0;
        pill()
            .id("pitch")
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|odeion, e: &MouseDownEvent, _, cx| {
                    odeion.menu = Some((Menu::pitch(), e.position));
                    cx.notify();
                }),
            )
            .on_scroll_wheel(cx.listener(|odeion, e: &gpui::ScrollWheelEvent, _, cx| {
                let dy = f32::from(e.delta.pixel_delta(px(20.)).y);
                if dy != 0. {
                    odeion.act(Action::Pitch(if dy < 0. { 5 } else { -5 }), cx);
                }
            }))
            .child(self.tool("pitch-down", "minus", "Down a semitone, speed kept", Action::Pitch(-100), false, cx))
            .child(
                div()
                    .id("pitch-now")
                    .h(px(28.))
                    .min_w(px(64.))
                    .px_2()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_1()
                    .rounded_md()
                    .font_family(MONO)
                    .text_xs()
                    .map(|d| lit_cues(d, on))
                    .when(on, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                    .text_color(rgb(if on { t.accent_text } else { t.text_dim }))
                    .slow_tooltip(self.tip("Pitch: scroll for 5 cents; right-click for more", &[Action::Pitch(5), Action::Pitch(-5)]))
                    .child(ui::icon("music", 12., if on { t.accent } else { t.text_dim }))
                    .child(crate::speed::pitch_label(cents)),
            )
            .child(self.tool("pitch-up", "plus", "Up a semitone, speed kept", Action::Pitch(100), false, cx))
    }

    /// The master volume: an icon and a bar filled to the level, dragged or scrolled.
    fn volume_slider(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = t();
        let volume = self.audio.volume();
        div()
            .flex()
            .items_center()
            .gap_2()
            .h(px(28.))
            .px_2()
            .rounded_md()
            .bg(rgb(t.raised))
            .child(ui::icon(if volume == 0.0 { "volume-x" } else { "volume-2" }, 16., t.text_dim))
            .child(
                self.level_area("volume", Slider::Volume, gpui::rgb(t.accent), cx)
                    .slow_tooltip(self.tip(format!("Volume {:.0}%: drag or scroll", volume * 100.), &[Action::Volume(true), Action::Volume(false)]))
                    .w(px(72.))
                    .h(px(HIT)),
            )
    }

    /// The title bar's switch between the library, practice and the scales reference,
    /// centred and large, the current one raised: they are different
    /// places.
    fn mode_switch(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = t();
        let in_prefs = self.prefs.is_some();
        let segment = |id: &'static str, icon: &'static str, label: &'static str, on: bool, action: Action| {
            div()
                .id(id)
                .h(px(28.))
                .px_4()
                .flex()
                .items_center()
                .gap_2()
                .rounded_md()
                .text_sm()
                .font_weight(gpui::FontWeight::MEDIUM)
                .when(on, |d| d.bg(rgb(t.surface)).shadow_sm())
                .when(!on, |d| d.cursor_pointer().hover(|d| d.bg(rgb(t.hover))))
                .text_color(rgb(if on { t.accent_text } else { t.text_dim }))
                .child(ui::icon(icon, 16., if on { t.accent_text } else { t.text_dim }))
                .child(label)
                .when(!on, |d| {
                    d.slow_tooltip(self.tip(format!("{label} mode"), &[action])).on_click(cx.listener(
                        move |odeion, _, _, cx| {
                            // Not also a click on the title bar.
                            cx.stop_propagation();
                            // Out of the settings page too, into the mode clicked.
                            odeion.close_prefs();
                            odeion.act(action, cx);
                        },
                    ))
                })
                // On the settings page the lit mode is the way back to it.
                .when(on && in_prefs, |d| {
                    d.cursor_pointer().on_click(cx.listener(|odeion, _, _, cx| {
                        cx.stop_propagation();
                        odeion.close_prefs();
                        cx.notify();
                    }))
                })
        };
        let (practice, scales) = (self.practice && !self.scales_open, self.scales_open);
        pill()
            .p(px(2.))
            .child(segment("mode-library", "music", "Library", !practice && !scales, Action::SetPractice(false)))
            .child(segment("mode-practice", "audio-waveform", "Practice", practice, Action::SetPractice(true)))
            .child(segment("mode-scales", "guitar", "Scales", scales, Action::Scales(true)))
    }

    /// The list's view, in the library's title bar: columns, or grouped by artist.
    fn list_switch(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = t();
        let segment = |id: &'static str, icon: &'static str, what: String, on: bool| {
            div()
                .id(id)
                .h(px(HIT))
                .w(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .map(|d| lit_cues(d, on))
                .when(!on, |d| d.cursor_pointer().hover(|d| d.bg(rgb(t.hover))))
                .child(ui::icon(icon, 14., if on { t.accent } else { t.text_dim }))
                .slow_tooltip(self.tip(what, &[Action::ListView]))
                .when(!on, |d| {
                    d.on_click(cx.listener(|odeion, _, _, cx| {
                        cx.stop_propagation();
                        odeion.act(Action::ListView, cx);
                    }))
                })
        };
        let grouped = self.settings.list == ListView::Grouped;
        pill()
            .p(px(2.))
            .mr_2()
            .child(segment("list-columns", "columns-3", "Columns: artist, title, album".into(), !grouped))
            .child(segment("list-grouped", "list-tree", format!("Grouped by {}", self.order.first().field.name()), grouped))
    }

    /// An action from a click, done exactly as its key would do it.
    fn act(&mut self, action: Action, cx: &mut Context<Self>) {
        match action {
            // With no music yet, Enter adds the folder it's in, as the empty list offers;
            // in the backing tracks with no folder for them, theirs.
            Action::Play if self.backing_shown() && self.settings.backing.is_empty() && !self.practice => {
                self.pick_backing(cx)
            }
            Action::Play if self.settings.folders.is_empty() && !self.backing_shown() => self.pick_folders(cx),
            Action::Settings => {
                if self.prefs.is_some() {
                    self.close_prefs();
                } else {
                    self.prefs = Some(Prefs::new(self.settings.output.as_deref()));
                }
            }
            Action::AddVariation => {
                if let Some(song) = self.now.as_ref().map(|n| n.path.clone()) {
                    self.pick_variation(song, cx);
                }
            }
            Action::Hide => cx.hide(),
            _ => {
                self.perform(action);
            }
        }
        cx.notify();
    }

    /// An icon button doing `action`, lit while it is on; its tooltip says what it does
    /// and its keys.
    fn tool(
        &self,
        id: impl Into<gpui::ElementId>,
        icon: &'static str,
        what: &str,
        action: Action,
        lit: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.button(id, icon, what, &[action], lit, cx, move |odeion, _, cx| odeion.act(action, cx))
    }

    /// An icon button like `tool` that does `click` rather than an action: a sheet's ×,
    /// a menu opened from it, a delete that asks first. Its tooltip has the keys for
    /// `keys`, the keyboard's way to the same.
    #[allow(clippy::too_many_arguments)]
    fn button(
        &self,
        id: impl Into<gpui::ElementId>,
        icon: &'static str,
        what: &str,
        keys: &[Action],
        lit: bool,
        cx: &mut Context<Self>,
        click: impl Fn(&mut Odeion, &gpui::ClickEvent, &mut Context<Odeion>) + 'static,
    ) -> Stateful<Div> {
        let t = t();
        div()
            .id(id)
            .w(px(32.))
            .h(px(28.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .cursor_pointer()
            .map(|d| lit_cues(d, lit))
            .hover(|d| d.bg(rgb(t.hover)))
            .child(ui::icon(icon, 16., if lit { t.accent } else { t.text }))
            .slow_tooltip(self.tip(what.to_string(), keys))
            .on_click(cx.listener(move |odeion, e, _, cx| {
                // Not also a click on what it sits on (a row, the title bar).
                cx.stop_propagation();
                click(odeion, e, cx);
                cx.notify();
            }))
    }

    /// A sheet's header: its icon and name, and its × on the right.
    fn sheet_header(&self, icon: &'static str, title: &str, close: Stateful<Div>) -> Div {
        let t = t();
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(ui::icon(icon, 16., t.accent))
            .child(div().flex_1().text_color(rgb(t.text)).child(title.to_string()))
            .child(close)
    }

    /// A small button with its name written out, for a dialog's or a field's choices
    /// (Save, Cancel, Delete for good); the key that does the same beside the name.
    fn choice(
        &self,
        id: impl Into<gpui::ElementId>,
        label: &str,
        key: &'static str,
        colour: u32,
        cx: &mut Context<Self>,
        click: impl Fn(&mut Odeion) + 'static,
    ) -> Stateful<Div> {
        let t = t();
        div()
            .id(id)
            .flex_none()
            .h(px(28.))
            .px_2()
            .flex()
            .items_center()
            .gap_2()
            .rounded_md()
            .cursor_pointer()
            .bg(rgb(t.raised))
            .border_1()
            .border_color(rgb(t.border))
            .hover(|d| d.bg(rgb(t.hover)))
            .text_sm()
            .text_color(rgb(colour))
            .child(label.to_string())
            .when(!key.is_empty(), |d| d.child(div().font_family(MONO).text_xs().text_color(rgb(t.text_dim)).child(key)))
            .on_click(cx.listener(move |odeion, _, _, cx| {
                cx.stop_propagation();
                click(odeion);
                cx.notify();
            }))
    }

    /// The title bar's Restart to Update, once an update is in place, as in Zed.
    fn restart_button(&self, version: &str, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = t();
        div()
            .id("restart-to-update")
            .flex_none()
            .h(px(28.))
            .px_2()
            .mr_1()
            .flex()
            .items_center()
            .rounded_md()
            .cursor_pointer()
            .bg(rgb(t.raised))
            .border_1()
            .border_color(rgb(t.border))
            .hover(|d| d.bg(rgb(t.hover)))
            .text_sm()
            .text_color(rgb(t.accent_text))
            .child("Restart to update")
            .slow_tooltip(self.tip(format!("Odeion {version} is installed: this reopens Odeion with it"), &[]))
            .on_click(cx.listener(|odeion, _, _, cx| {
                // Not also a click on the title bar.
                cx.stop_propagation();
                odeion.restart_to_update(cx);
            }))
    }

    /// Labelled controls beside Play. Their equal widths keep Play centred.
    fn big(
        &self,
        id: impl Into<gpui::ElementId>,
        icon: &'static str,
        label: &str,
        what: &str,
        action: Action,
        lit: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let t = t();
        div()
            .id(id)
            .h(px(44.))
            .px_3()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .gap_2()
            .rounded_lg()
            .cursor_pointer()
            .bg(rgb(t.raised))
            .map(|d| lit_cues(d, lit))
            .hover(|d| d.bg(rgb(t.hover)))
            .text_sm()
            .when(lit, |d| d.font_weight(gpui::FontWeight::MEDIUM))
            .text_color(rgb(if lit { t.accent_text } else { t.text }))
            .child(ui::icon(icon, 20., if lit { t.accent } else { t.text }))
            .child(label.to_string())
            .slow_tooltip(self.tip(what.to_string(), &[action]))
            .on_click(cx.listener(move |odeion, _, _, cx| {
                cx.stop_propagation();
                odeion.act(action, cx);
            }))
    }

    /// A tooltip for a control doing `what`, with the keys for `actions`.
    fn tip(
        &self,
        what: impl Into<gpui::SharedString>,
        actions: &[Action],
    ) -> impl Fn(&mut Window, &mut gpui::App) -> gpui::AnyView + 'static {
        let what = what.into();
        let keys: Vec<&'static str> =
            actions.iter().flat_map(|a| keys::keys_for(*a, self.mode(), self.settings.keyboard)).collect();
        move |_, cx| cx.new(|_| Tip { what: what.clone(), keys: keys.clone() }).into()
    }

    /// Hands the speed to the audio and says it. Kept with the song by `keep_levels`,
    /// so a slider drag doesn't write the file at every step.
    fn apply_speed(&mut self) {
        self.audio.set_speed(self.speed.factor());
        self.audio.set_pitch(self.speed.pitch());
        let pitch = crate::speed::pitch_label(self.speed.pitch());
        self.message = Some((
            match (self.speed.now(), self.speed.pitch()) {
                (100, 0) => "as recorded".to_string(),
                (p, 0) => format!("{p}% speed, pitch kept"),
                (100, _) => format!("pitch {pitch}, speed kept"),
                (p, _) => format!("{p}% speed, pitch {pitch}"),
            },
            false,
        ));
    }

    /// Each stem's gain: its level, the soloed one alone, the muted ones silent.
    fn gains(&self) -> Vec<f32> {
        crate::audio::stem_gains(&self.stem_levels(), &self.muted, self.solo)
    }

    /// The playing stem set's levels.
    fn stem_levels(&self) -> Vec<f32> {
        self.recording().and_then(|r| self.levels.get(&r).cloned()).unwrap_or_default()
    }

    /// Sets a level: the volume, or a stem's (heard at once, kept by `keep_levels`).
    fn set_level(&mut self, slider: Slider, level: f32) {
        match slider {
            Slider::Volume => {
                self.audio.set_volume(level);
                self.settings.volume = self.audio.volume();
                self.message = Some((format!("volume {:.0}%", self.audio.volume() * 100.), false));
            }
            Slider::Stem(i) if i < self.muted.len() => {
                let (Some(recording), n) = (self.recording(), self.muted.len()) else { return };
                let levels = self.levels.entry(recording).or_insert_with(|| vec![1.0; n]);
                levels.resize(n, 1.0);
                levels[i] = level.clamp(0.0, 1.0);
                self.audio.set_gains(&self.gains());
            }
            Slider::Stem(_) => {}
            Slider::Speed => {
                use crate::speed::{FASTEST, SLOWEST};
                // The trainer gives way to a hand on the speed.
                self.training = None;
                self.speed.set(SLOWEST + (level * (FASTEST - SLOWEST) as f32).round() as u16);
                self.apply_speed();
            }
        }
    }

    /// Keeps the levels: the volume in settings, a stem set's with the song.
    fn keep_levels(&mut self, slider: Slider) {
        match slider {
            Slider::Volume => self.save_settings(),
            Slider::Stem(_) | Slider::Speed => {
                self.keep_spot();
                self.store_resume();
            }
        }
    }

    /// The level a slider shows.
    fn level(&self, slider: Slider) -> f32 {
        match slider {
            Slider::Volume => self.audio.volume(),
            Slider::Stem(i) => self.stem_levels().get(i).copied().unwrap_or(1.0),
            Slider::Speed => {
                use crate::speed::{FASTEST, SLOWEST};
                (self.speed.now().clamp(SLOWEST, FASTEST) - SLOWEST) as f32 / (FASTEST - SLOWEST) as f32
            }
        }
    }

    /// A slider's level from the pointer's place along it.
    fn slide(&mut self, slider: Slider, bounds: Bounds<Pixels>, x: Pixels) {
        let width = f32::from(bounds.size.width);
        if width > 0. {
            self.set_level(slider, crate::audio::level_at(f32::from(x - bounds.origin.x) / width));
        }
    }

    /// A slider's level moved by how far the pointer went since `from` (x and level).
    fn slide_by(&mut self, slider: Slider, bounds: Bounds<Pixels>, x: Pixels, from: (Pixels, f32)) {
        let width = f32::from(bounds.size.width);
        if width > 0. {
            self.set_level(slider, crate::audio::level_at(from.1 + f32::from(x - from.0) / width));
        }
    }

    /// An area that sets `slider`'s level: a drag across it, or the wheel over it. Its
    /// level shows as a fill from the left; the caller sizes it and adds what it shows.
    /// Keep a generous hit area around the narrow track. A press on volume or
    /// speed jumps there. Stem levels change only when dragged or scrolled.
    fn level_area(
        &self,
        id: impl Into<gpui::ElementId>,
        slider: Slider,
        fill: gpui::Rgba,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let bounds: Rc<Cell<Bounds<Pixels>>> = Rc::default();
        let (drawn, pressed) = (bounds.clone(), bounds);
        let level = div().absolute().top_0().left_0().h_full().w(relative(self.level(slider))).bg(fill);
        let area = div()
            .id(id)
            .relative()
            .cursor(gpui::CursorStyle::ResizeLeftRight)
            .child(canvas(move |b, _, _| drawn.set(b), |_, _, _, _| {}).absolute().size_full());
        area.flex().items_center()
            .child(div().relative().w_full().h(px(8.)).rounded_full().overflow_hidden().bg(rgb(t().track)).child(level))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |odeion, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let from = match slider {
                        Slider::Stem(_) => Some((e.position.x, odeion.level(slider))),
                        Slider::Volume | Slider::Speed => {
                            odeion.slide(slider, pressed.get(), e.position.x);
                            None
                        }
                    };
                    odeion.sliding = Some((slider, pressed.clone(), from));
                    cx.notify();
                }),
            )
            .on_scroll_wheel(cx.listener(move |odeion, e: &gpui::ScrollWheelEvent, _, cx| {
                let dy = f32::from(e.delta.pixel_delta(px(20.)).y);
                if dy != 0. {
                    // A notch is a 5% step, as ⌥↑ ⌥↓ are for the volume.
                    let level = odeion.level(slider) - dy / 20. * crate::audio::VOLUME_STEP;
                    odeion.set_level(slider, crate::audio::level_at(level));
                    odeion.keep_levels(slider);
                    cx.notify();
                }
            }))
    }

    /// Lets go of a level being dragged, keeping it.
    fn drop_slider(&mut self) -> bool {
        let Some((slider, ..)) = self.sliding.take() else { return false };
        self.keep_levels(slider);
        true
    }

    /// The playing variation, if one is on rather than the song itself.
    fn current_variation(&self) -> Option<&Variation> {
        let now = self.now.as_ref()?;
        self.variations.of(&now.path).get(self.variation.checked_sub(1)?)
    }

    /// Seconds from the song's timeline to what plays: 0 for the song, a variation's
    /// offset, or none for a variation on a timeline of its own.
    fn offset(&self) -> Option<f64> {
        match self.current_variation() {
            None => Some(0.0),
            Some(v) => v.offset,
        }
    }

    /// The next recording of the playing song: the song, then each variation. Position
    /// and loop carry over between recordings that line up; one on its own timeline
    /// starts from its beginning.
    fn next_variation(&mut self) {
        let Some(now) = self.now.clone() else { return };
        let list = self.variations.of(&now.path).to_vec();
        if list.is_empty() {
            self.message = Some(("no variations: drop files on the song, or V to pick".into(), false));
            return;
        }
        self.select_recording((self.variation + 1) % (list.len() + 1));
    }

    /// Plays recording `target` of the song (0 the song, n its n-th variation), from the
    /// same moment where the two line up.
    fn select_recording(&mut self, target: usize) {
        let Some(now) = self.now.clone() else { return };
        let list = self.variations.of(&now.path).to_vec();
        if target == self.variation || target > list.len() {
            return;
        }
        let into = if target == 0 { Some(0.0) } else { list[target - 1].offset };
        // Each recording keeps its own loop: this one's is put away, the next one's
        // comes back. The position carries over where the two line up.
        if let Some(leaving) = self.recording() {
            self.loops.insert(leaving, self.audio.looping);
        }
        let at = match (self.offset(), into) {
            (Some(from), Some(to)) => {
                Duration::from_secs_f64((self.audio.position().as_secs_f64() + to - from).max(0.0))
            }
            _ => Duration::ZERO,
        };
        self.open_recording(target, at);
        self.keep_spot();
        self.store_resume();
    }

    /// Plays recording `target` of the song (0 the song, n its n-th variation) from
    /// `at`, with that recording's own loop.
    fn open_recording(&mut self, target: usize, at: Duration) {
        let Some(now) = self.now.clone() else { return };
        let list = self.variations.of(&now.path).to_vec();
        if target > list.len() {
            return;
        }
        let into = if target == 0 { Some(0.0) } else { list[target - 1].offset };
        let (files, muted, label) = match target {
            0 => (vec![now.path.clone()], Vec::new(), "the song".to_string()),
            n => {
                let v = &list[n - 1];
                let kept = v.files.first().and_then(|r| self.mutes.get(r)).map(Vec::as_slice);
                (v.files.clone(), variations::muted(v, kept), v.label.clone())
            }
        };
        self.variation = target;
        // A drag belongs to the recording it started on, as does a delete asked about.
        (self.shaping, self.dragging, self.deleting_section) = (None, None, None);
        let looping = self.recording().and_then(|r| self.loops.get(&r).copied()).unwrap_or_default();
        // Stems muted as they were left (at first only the metronome); one recording has
        // no stems to mute.
        self.muted = if files.len() > 1 { muted } else { Vec::new() };
        self.solo = None;
        // Each stem at the level it was left at.
        let gains = if files.len() > 1 { self.gains() } else { vec![1.0] };
        self.audio.switch(&files, &gains, at, looping);
        if looping.active() && self.waveform.span.is_some() {
            self.frame_loop();
        }
        if self.wave.as_ref().is_none_or(|(p, _)| *p != files[0]) {
            self.read_wave(files.clone());
        }
        if into.is_some() {
            self.song_beats();
        }
        if into.is_none() && self.beats.as_ref().is_none_or(|(p, _)| *p != files[0]) {
            // On its own timeline the song's beats don't apply; find this one's.
            let (tx, rx) = std::sync::mpsc::channel();
            let key = files[0].clone();
            std::thread::spawn(move || {
                let _ = tx.send(beats::read_mix(&files));
            });
            self.finding = Some((key, rx));
        }
        let timeline = if into.is_none() { ", its own timeline" } else { "" };
        self.message = Some((format!("playing {label}{timeline}"), false));
    }

    /// The song's own beats again, after a recording with a timeline of its own had them
    /// replaced (from the cache, so at once).
    fn song_beats(&mut self) {
        let Some(now) = self.now.clone() else { return };
        if self.beats.as_ref().is_some_and(|(p, _)| *p == now.path) {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let (path, size, modified) = (now.path.clone(), now.size, now.modified);
        std::thread::spawn(move || {
            let dir = state::data_dir().join("beats");
            let _ = tx.send(beats::cached(&path, size, modified, &dir));
        });
        self.finding = Some((now.path, rx));
    }

    /// Makes dropped or picked files a variation of `song`, in the background: reading
    /// and aligning takes a moment.
    fn add_variation(&mut self, song: PathBuf, dropped: Vec<PathBuf>) {
        let (tx, rx) = std::sync::mpsc::channel();
        let path = song.clone();
        let names: Vec<String> = dropped
            .iter()
            .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .collect();
        std::thread::spawn(move || {
            // A panic becomes an error to show, not a reader that silently never answers.
            let built = std::panic::catch_unwind(|| variations::build(&path, &dropped))
                .unwrap_or_else(|panic| {
                    let why = panic
                        .downcast_ref::<String>()
                        .cloned()
                        .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                        .unwrap_or_else(|| "it crashed".into());
                    Err(format!("reading failed: {why}"))
                });
            let _ = tx.send(built);
        });
        self.adding = Some((song, rx));
        self.message = Some((format!("reading {}…", names.join(", ")), false));
    }

    /// Asks for files to add as a variation of `song`.
    fn pick_variation(&mut self, song: PathBuf, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: true,
            prompt: Some("Add as variation".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(files))) = picked.await {
                let _ = this.update(cx, |odeion, cx| {
                    odeion.add_variation(song, files);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn store_variations(&mut self) {
        if let Err(e) = self.variations.store(&variations_file()) {
            self.message = Some((format!("couldn't save variations: {e}"), true));
        }
    }

    /// Plays the selected song. The rest of its list follows: the album, the favourites,
    /// the search results or the library, whichever it was picked from.
    fn play_selected(&mut self) {
        let Some(track) = self.selected_track().cloned() else {
            return;
        };
        self.playlist = Playlist::new(self.run_around(self.selected), &track.path, self.seed());
        self.play(track, false);
    }

    /// The songs in the run of rows between the section headers around `row`: the list
    /// a song there plays on through. Artist rows are part of it.
    fn run_around(&self, row: usize) -> Vec<PathBuf> {
        let is_track = |r: &usize| !matches!(self.rows[*r], Row::Header(_));
        let start = (0..row).rev().take_while(is_track).last().unwrap_or(row);
        (start..self.rows.len())
            .take_while(is_track)
            .filter_map(|r| match self.rows[r] {
                Row::Track(i) => Some(self.tracks[i].path.clone()),
                Row::Header(_) | Row::Artist(..) | Row::Album(..) | Row::Group(..) | Row::Playlist(_) => None,
            })
            .collect()
    }

    /// A fresh shuffle when shuffling, none otherwise.
    fn seed(&self) -> Option<u64> {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        self.shuffle.then(|| now.map_or(1, |d| d.as_nanos() as u64))
    }

    fn track_at(&self, path: &PathBuf) -> Option<Track> {
        self.by_path.get(path).map(|&i| self.tracks[i].clone())
    }

    /// Plays the next song: the queue's first, else the list's. Returns whether there
    /// was one.
    fn next_song(&mut self) -> bool {
        // A song gone since a rescan is skipped.
        while let Some(path) = self.playlist.next(&mut self.queue) {
            if let Some(track) = self.track_at(&path) {
                self.play(track, false);
                return true;
            }
        }
        false
    }

    /// The highlighted queue row, kept inside the queue as it shrinks.
    fn queued_at(&self) -> Option<usize> {
        let at = self.queue_at?;
        (!self.queue.is_empty()).then(|| at.min(self.queue.len() - 1))
    }

    /// The `i`-th queued song, now: it leaves the queue and the list stays where it was.
    fn play_queued(&mut self, i: usize) {
        let Some(path) = self.queue.take(i) else { return };
        if self.queue.is_empty() {
            self.queue_at = None;
        }
        if let Some(track) = self.track_at(&path) {
            self.playlist.play_queued(&path);
            self.play(track, false);
        }
    }

    /// A sidebar entry: the full list (scrolled to its favourites, or to the playing
    /// song), leaving practice, search, and the album or artist view.
    fn go_to(&mut self, place: Place) {
        (self.practice, self.searching, self.queue_at, self.scales_open) = (false, false, None, false);
        self.set_query(String::new());
        match place {
            Place::Library => {}
            Place::Favourites => {
                if let Some(row) = self.rows.iter().position(|r| matches!(r, Row::Header(h) if h == "Favourites")) {
                    self.selected = self.first_track_row(row, 1).unwrap_or(row);
                    self.scroll.scroll_to_item(row, ScrollStrategy::Top);
                } else {
                    let key = self.first_key(Action::Favorite, keys::Mode::Library);
                    self.message = Some((empty::no_favourites(key), false));
                }
            }
            Place::Backing => self.open_backing(),
            Place::Playing => self.to_playing(),
        }
    }

    /// The song before, or this one from the start when it is well underway.
    fn previous_song(&mut self) {
        let Some(path) = self.playlist.previous(self.audio.position()).cloned() else {
            return;
        };
        let current = self.now.as_ref().is_some_and(|n| n.path == path);
        if current && !self.audio.ended() {
            // Seeking keeps the A/B loop, which starting the song again would clear.
            self.audio.seek(Duration::ZERO);
        } else if let Some(track) = self.track_at(&path) {
            self.play(track, false);
        }
    }

    fn toggle_shuffle(&mut self) {
        self.shuffle = !self.shuffle;
        if let Some(now) = self.now.clone() {
            let seed = self.seed();
            self.playlist.reorder(&now.path, seed);
        }
    }

    fn media_event(&mut self, event: souvlaki::MediaControlEvent) {
        use souvlaki::{MediaControlEvent as E, SeekDirection};
        match event {
            E::Toggle => self.audio.toggle(),
            E::Play if !self.audio.playing() => self.audio.toggle(),
            E::Pause | E::Stop => self.audio.pause(),
            E::Next => {
                self.next_song();
            }
            E::Previous => self.previous_song(),
            E::SetPosition(at) => self.audio.seek(at.0),
            E::Seek(SeekDirection::Forward) => self.audio.seek_by(SEEK),
            E::Seek(SeekDirection::Backward) => self.audio.seek_by(-SEEK),
            E::SeekBy(SeekDirection::Forward, by) => self.audio.seek_by(by.as_secs_f64()),
            E::SeekBy(SeekDirection::Backward, by) => self.audio.seek_by(-by.as_secs_f64()),
            _ => {}
        }
    }

    fn toggle_favorite(&mut self) {
        let Some(path) = self.selected_path() else { return };
        if !self.can_favorite(&path) {
            self.message = Some((NO_BACKING_FAVOURITES.into(), false));
            return;
        }
        self.favorites.toggle(&path);
        self.store_favorites();
        self.reindex(Some(path));
        self.scroll.scroll_to_item(self.selected, ScrollStrategy::Center);
    }

    /// ⌘A: show only the selected song's album, or go back to what was shown before.
    fn toggle_album(&mut self) {
        let keep = self.selected_path();
        self.album = match self.album {
            Some(_) => None,
            None => self.selected_track().cloned(),
        };
        self.artist = None;
        self.put_query_aside();
        self.reindex(keep);
        self.scroll.scroll_to_item(self.selected, ScrollStrategy::Center);
    }

    /// ⇧⌘A: everything by the selected song's artist, or back to what was shown before.
    fn toggle_artist(&mut self) {
        let keep = self.selected_path();
        self.artist = match self.artist {
            Some(_) => None,
            None => self.selected_track().cloned(),
        };
        self.album = None;
        self.put_query_aside();
        self.reindex(keep);
        self.scroll.scroll_to_item(self.selected, ScrollStrategy::Center);
    }

    /// An album or artist opened puts the search aside, so it shows all its songs; closed,
    /// the search comes back with what it found.
    fn put_query_aside(&mut self) {
        if self.album.is_some() || self.artist.is_some() {
            if self.query_before.is_none() {
                self.query_before = Some(std::mem::take(&mut self.query));
            } else {
                self.query.clear();
            }
        } else if let Some(query) = self.query_before.take() {
            self.query = query;
        }
    }

    /// The album or artist of `track` (the playing song, from its card), with `track`
    /// highlighted.
    fn show(&mut self, track: Track, artist: bool) {
        let keep = Some(track.path.clone());
        (self.album, self.artist) = if artist { (None, Some(track)) } else { (Some(track), None) };
        self.query.clear();
        self.query_before = None;
        self.searching = false;
        self.practice = false;
        self.scales_open = false;
        self.reindex(keep);
        self.scroll.scroll_to_item(self.selected, ScrollStrategy::Center);
    }

    /// Which keys apply now: the queue, the scales, practice, searching, or the library.
    fn mode(&self) -> keys::Mode {
        if self.queue_at.is_some() {
            keys::Mode::Queue
        } else if self.scales_open {
            keys::Mode::Scales
        } else if self.practice {
            keys::Mode::Practice
        } else if self.searching {
            keys::Mode::Search
        } else {
            keys::Mode::Library
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        let (cmd, ctrl) = keys::command_keys(k.modifiers.platform, k.modifiers.control);
        let press = keys::Press {
            key: &k.key,
            cmd,
            ctrl,
            shift: k.modifiers.shift,
            alt: k.modifiers.alt,
        };
        let typed = typed(k, press, cx);
        // Esc lets go of a loop being drawn on the waveform, leaving the loop as it was.
        if self.sweeping.is_some() && k.key == "escape" {
            self.sweeping = None;
            return cx.notify();
        }
        // An open menu takes every key until it closes.
        if let Some((menu, _)) = &mut self.menu {
            match menu.key(&k.key) {
                Some(Outcome::Close) => self.menu = None,
                Some(Outcome::Choose(action)) => self.choose(action, cx),
                None => {}
            }
            return cx.notify();
        }
        let global = keys::anywhere(press);
        // The sheets swallow every key but their own toggles and ⌘Q.
        match global {
            // The menu bar's entries aren't bound to keys, so ⌘Q and the rest are
            // handled here; macOS doesn't do these for Odeion.
            Some(Action::Minimize) => return window.minimize_window(),
            Some(Action::FullScreen) => return window.toggle_fullscreen(),
            Some(Action::Hide) => return cx.hide(),
            Some(Action::Quit) => {
                if self.save_for_quit() {
                    return cx.quit();
                }
                cx.notify();
                return;
            }
            _ if self.deleting_section.is_some() => {
                match keys::section_delete(press, event.is_held) {
                    Some(true) => self.confirm_section_delete(),
                    Some(false) => self.deleting_section = None,
                    None => {}
                }
                return cx.notify();
            }
            // The Edit info sheet keeps its typing: nothing opens over it.
            Some(Action::Help) if self.info.is_none() => {
                self.help = !self.help;
                cx.notify();
                return;
            }
            Some(Action::EqSheet) if !self.help && self.prefs.is_none() && self.info.is_none() => {
                self.toggle_eq_sheet();
                return cx.notify();
            }
            Some(Action::Settings) if !self.help && self.info.is_none() => {
                if self.prefs.is_some() {
                    self.close_prefs();
                } else {
                    self.prefs = Some(Prefs::new(self.settings.output.as_deref()));
                }
                cx.notify();
                return;
            }
            _ => {}
        }
        if self.prefs.is_some() {
            // Opening a folder dialog or reopening odeion needs the context, so Enter on "add
            // folder" and the data folder's rows is here.
            let enter = matches!(k.key.as_str(), "enter" | "space");
            match self.pref_at() {
                Some(Pref::AddFolder) if enter => self.pick_folders(cx),
                Some(Pref::AddBacking) if enter => self.pick_backing(cx),
                Some(Pref::DataFolder) if enter => self.pick_data_dir(cx),
                Some(Pref::DefaultDataFolder) if enter => self.switch_data_dir(None, cx),
                _ => self.prefs_key(k, typed, cx),
            }
            cx.notify();
            return;
        }
        if let Some(lookup) = &mut self.lookup {
            if press.cmd && matches!(press.key, "s" | "enter") && lookup.final_page() {
                self.save_lookup();
            } else {
                if press.cmd && matches!(press.key, "s" | "enter") && lookup.reviewing() {
                    lookup.click(crate::musicbrainz::Click::Review);
                } else {
                    lookup.key(press.key, typed);
                }
                self.lookup_scroll.scroll_to_item(lookup.at);
                if lookup.close { self.lookup = None; }
            }
            return cx.notify();
        }
        if self.info.is_some() {
            self.info_key(k, press, typed, cx);
            return cx.notify();
        }
        if self.add_to.is_some() {
            self.picker_key(k, typed);
            return cx.notify();
        }
        if self.renaming_playlist.is_some() {
            self.rename_key(k, typed);
            return cx.notify();
        }
        if let Some(at) = self.eq_sheet {
            self.eq_key(at, k, press, typed);
            return cx.notify();
        }
        if let Some(sheet) = &self.export_sheet {
            let (rows, at) = (self.export_rows(), sheet.at);
            match k.key.as_str() {
                "escape" => self.export_sheet = None,
                "enter" => self.start_export(cx),
                "up" | "k" => self.export_at(at.saturating_sub(1)),
                "down" | "j" => self.export_at((at + 1).min(rows.len().saturating_sub(1))),
                "left" | "right" | "h" | "l" | "space" => {
                    if let Some(&row) = rows.get(at) {
                        let on = self.settings.export.get(row);
                        self.settings.export.set(row, !on);
                    }
                }
                _ => {}
            }
            return cx.notify();
        }
        if let Some(at) = self.trainer_sheet {
            let field = crate::trainer::FIELDS[at];
            match k.key.as_str() {
                "escape" | "enter" => self.trainer_sheet = None,
                "up" | "k" => self.trainer_sheet = Some(at.saturating_sub(1)),
                "down" | "j" => self.trainer_sheet = Some((at + 1).min(crate::trainer::FIELDS.len() - 1)),
                "left" | "h" | "-" | "," => self.nudge_trainer(field, false),
                "right" | "l" | "=" | "." => self.nudge_trainer(field, true),
                _ => {}
            }
            return cx.notify();
        }
        // The chord sheet only closes; Space still pauses under it.
        if self.chord.is_some() && !matches!(k.key.as_str(), "space") {
            if matches!(k.key.as_str(), "escape" | "enter") {
                self.chord = None;
            }
            return cx.notify();
        }
        if let Some(name) = &mut self.naming {
            match k.key.as_str() {
                "enter" => self.name_region(),
                // A dialog's Esc: nothing saved.
                "escape" => (self.naming, self.renaming, self.marking) = (None, None, None),
                "backspace" => {
                    name.pop();
                }
                _ => {
                    if let Some(text) = typed {
                        name.push_str(&text);
                    }
                }
            }
            cx.notify();
            return;
        }
        if self.help {
            // Typing finds keys; Esc clears what's typed, then closes, as ⌘? and ? do.
            let mut pending = None;
            let closes = keys::press(self.mode(), press, self.settings.keyboard, &mut pending) == Some(Action::Help);
            match k.key.as_str() {
                "escape" if !self.help_query.is_empty() => self.help_query.clear(),
                "escape" => self.help = false,
                _ if closes => self.help = false,
                "backspace" => {
                    self.help_query.pop();
                }
                _ => {
                    if let Some(text) = typed {
                        self.help_query.push_str(&text);
                    }
                }
            }
            if !self.help {
                self.help_query.clear();
            }
            return cx.notify();
        }
        let mode = self.mode();
        let action = keys::press(mode, press, self.settings.keyboard, &mut self.pending);
        // With the Mac keys a letter starts a search with it; ⌘V pastes into a new one.
        if action.is_none() && keys::starts_search(press, mode, self.settings.keyboard) {
            if let Some(text) = typed {
                self.searching = true;
                self.type_query(text);
            }
            return cx.notify();
        }
        // While searching, what isn't a key types into the query.
        if self.searching && !self.practice && action.is_none() {
            if k.key == "backspace" && self.query.is_empty() {
                // Out of the album, artist or playlist, to search everything.
                self.widen_search();
            } else if k.key == "backspace" {
                let mut q = self.query.clone();
                q.pop();
                self.type_query(q);
            } else if let Some(text) = typed {
                let q = format!("{}{text}", self.query);
                self.type_query(q);
            }
            return cx.notify();
        }
        if let Some(action) = action {
            self.act(action, cx);
        }
    }

    fn perform(&mut self, action: Action) {
        let song = self.audio.duration;
        let removing = self.removing_variation.take();
        // A delete that asked "for good?" is let go by anything else done meanwhile.
        (self.deleting_section, self.clearing_queue) = (None, false);
        match action {
            Action::Move(by) if self.queue_at.is_some() => {
                let last = self.queue.len().saturating_sub(1);
                let at = self.queued_at().unwrap_or(0) as isize + by;
                self.queue_at = Some(at.clamp(0, last as isize) as usize);
            }
            Action::Move(by) => self.move_selection(by),
            Action::Queue(top) => {
                let Some(path) = self.selected_path() else { return };
                let place = match top {
                    true => {
                        self.queue.add_top(&path);
                        Some(0)
                    }
                    false => self.queue.add(&path),
                };
                self.message = Some((crate::queue::said(place), false));
            }
            Action::QueueFocus if self.queue_at.is_some() => self.queue_at = None,
            Action::QueueFocus if self.queue.is_empty() => {
                let key = self.first_key(Action::Queue(false), keys::Mode::Library);
                self.message = Some((empty::no_queue(key), false));
            }
            Action::QueueFocus => (self.sidebar, self.queue_at) = (true, Some(0)),
            Action::EqSheet => self.toggle_eq_sheet(),
            Action::AddToPlaylist => {
                let song = match self.practice || self.scales_open {
                    true => self.now.as_ref().map(|n| n.path.clone()),
                    false => self.selected_path(),
                };
                if let Some(song) = song {
                    self.add_to = Some(AddTo { songs: vec![song], at: 0, naming: None });
                }
            }
            Action::EditInfo | Action::FindInfo => {
                let song = match self.practice || self.scales_open {
                    true => self.now.as_ref().map(|n| n.path.clone()),
                    false => self.selected_path(),
                };
                self.open_info(song.into_iter().collect());
                if action == Action::FindInfo { self.find_info(); }
            }
            Action::PlaylistRemove => {
                let (Some(i), Some(song)) = (self.playlist_view, self.selected_path()) else { return };
                self.playlists.remove(i, &song);
                self.store_playlists();
                let was = self.selected;
                self.rebuild_rows();
                self.selected = self.first_track_row(was.min(self.rows.len().saturating_sub(1)), -1).unwrap_or(0);
            }
            Action::PlaylistMove(up) => {
                let (Some(i), Some(song)) = (self.playlist_view, self.selected_path()) else { return };
                if self.playlist_sort.is_some() {
                    let how = "songs move in the playlist's own order: click the sorted column until its arrow goes";
                    self.message = Some((how.into(), false));
                    return;
                }
                let listed = |p: &std::path::Path| self.rows.iter().any(|r| matches!(r, Row::Track(t) if self.tracks[*t].path == p));
                if self.playlists.shift(i, &song, up, listed) {
                    self.store_playlists();
                    self.reindex(Some(song));
                    self.scroll.scroll_to_item(self.selected, ScrollStrategy::Center);
                }
            }
            // The songs listed: the open album, artist or playlist's, from its header.
            Action::PlayAll | Action::ShuffleAll | Action::QueueAll | Action::AddAllToPlaylist | Action::EditAllInfo | Action::FindAlbumInfo => {
                let songs = self.songs_for(Target::Shown);
                self.songs_action(songs, action);
            }
            Action::OpenPlaylist => {
                if let Some(&Row::Playlist(i)) = self.rows.get(self.selected) {
                    self.open_playlist(i);
                }
            }
            Action::RenamePlaylist => {
                self.renaming_playlist = self.playlist_view.and_then(|i| self.playlists.get(i)).map(|p| p.name.clone());
            }
            Action::DeletePlaylist => self.deleting_playlist = self.playlist_view.is_some(),
            Action::SortPlaylist(by) => {
                if let Some(i) = self.playlist_view {
                    self.sort_playlist(i, by);
                }
            }
            Action::ListView => {
                self.settings.list = match self.settings.list {
                    ListView::Columns => ListView::Grouped,
                    ListView::Grouped => ListView::Columns,
                };
                self.save_settings();
                let keep = self.selected_path();
                self.reindex(keep);
                self.scroll.scroll_to_item(self.selected, ScrollStrategy::Center);
            }
            Action::Sidebar => {
                self.sidebar = !self.sidebar;
                if !self.sidebar {
                    self.queue_at = None;
                }
            }
            Action::QueuePlay => {
                if let Some(i) = self.queued_at() {
                    self.play_queued(i);
                }
            }
            Action::QueueTop => {
                if let Some(i) = self.queued_at() {
                    self.queue.to_top(i);
                    self.queue_at = Some(0);
                }
            }
            Action::QueueRemove => {
                if let Some(i) = self.queued_at() {
                    self.queue.remove(i);
                    // Kept inside the queue; an empty one hands the keyboard back.
                    self.queue_at = self.queued_at();
                }
            }
            Action::Top => self.move_selection(-(self.rows.len() as isize)),
            Action::Bottom => self.move_selection(self.rows.len() as isize),
            Action::ToPlaying => self.to_playing(),
            // From practice, search goes back to the library to type.
            Action::Search if self.practice || self.scales_open => {
                (self.practice, self.searching, self.scales_open) = (false, true, false)
            }
            Action::Search => self.searching = !self.searching,
            // Into the search to type, from practice too; already typing, it stays.
            Action::Find => (self.practice, self.searching, self.scales_open) = (false, true, false),
            // Esc in an album, artist or playlist clears its search first, then leaves it.
            Action::Clear if self.scope().is_some() && !self.query.is_empty() => self.type_query(String::new()),
            Action::Clear | Action::ClearSearch => self.set_query(String::new()),
            Action::Play => {
                self.searching = false;
                match self.rows.get(self.selected) {
                    Some(&Row::Playlist(i)) => self.open_playlist(i),
                    _ => self.play_selected(),
                }
            }
            Action::Toggle => self.audio.toggle(),
            Action::Seek(by) => match self.grid() {
                // Back restarts the beat you're in first, like previous song.
                Some(b) => {
                    let at = self.audio.position();
                    let to = if by < 0. { b.previous(at) } else { b.next(at) };
                    if let Some(to) = to {
                        self.audio.seek(to);
                    }
                }
                None => self.audio.seek_by(by),
            },
            Action::ToStart => self.audio.seek(Duration::ZERO),
            Action::FromLoopStart => {
                self.waveform.panned = None;
                self.audio.play_from(crate::audio::replay_from(self.marker(), self.audio.looping));
            }
            Action::Marker => {
                let at = self.snap(self.audio.position());
                self.set_marker(crate::audio::place_marker(self.marker(), at));
            }
            Action::Previous => self.previous_song(),
            Action::Next => {
                self.next_song();
            }
            Action::Shuffle => self.toggle_shuffle(),
            // In practice and the scales the list is hidden, so they mean the playing
            // song, as ⌘N does.
            Action::Favorite | Action::Album | Action::Artist if self.practice || self.scales_open => {
                if let Some(song) = self.now.as_ref().map(|n| n.path.clone()) {
                    self.on_song(song, action);
                }
            }
            Action::Favorite => self.toggle_favorite(),
            Action::Album => self.toggle_album(),
            Action::Artist => self.toggle_artist(),
            // Bare `?` arrives here; ⌘? is handled first in `key`, as are ⌘, and ⌘Q.
            Action::Help => self.help = !self.help,
            Action::Settings | Action::Quit | Action::Minimize | Action::FullScreen | Action::Hide => {}
            Action::LoopStart => self.audio.looping.set_start(self.snap(self.audio.position())),
            Action::LoopEnd => self.loop_end(self.snap(self.audio.position())),
            Action::LoopClear => self.audio.looping = Default::default(),
            // Without a loop there is nothing to switch: say how to make one.
            Action::LoopSwitch if !self.audio.looping.active() => self.message = Some((self.no_loop(), false)),
            Action::LoopSwitch => self.audio.looping.switch(),
            // On the grid, an edge moves a whole beat and the loop slides in
            // beats, so it stays on the music as the band drifts.
            Action::NudgeStart(by) => {
                let grid = self.grid();
                let looping = &mut self.audio.looping;
                match grid {
                    Some(b) => {
                        let from = looping.start.unwrap_or_default();
                        if let Some(to) = b.step(from, if by < 0. { -1 } else { 1 }) {
                            looping.move_start(to);
                        }
                    }
                    None => looping.nudge_start(by),
                }
            }
            Action::NudgeEnd(by) => {
                let grid = self.grid();
                let looping = &mut self.audio.looping;
                match (grid, looping.end) {
                    (Some(b), Some(end)) => {
                        if let Some(to) = b.step(end, if by < 0. { -1 } else { 1 }) {
                            looping.move_end(to, song);
                        }
                    }
                    _ => looping.nudge_end(by, song),
                }
            }
            Action::Slide(forward) => {
                let grid = self.grid();
                let looping = &mut self.audio.looping;
                match (grid, looping.end) {
                    (Some(b), Some(end)) => {
                        let start = looping.start.unwrap_or_default();
                        if let Some((a, z)) = b.slide(start, end, forward) {
                            (looping.start, looping.end) = (Some(a), Some(z));
                        }
                    }
                    _ => looping.slide(forward, song),
                }
            }
            Action::Grid => self.grid = !self.grid,
            Action::MarkSection => {
                if let Some(recording) = self.recording() {
                    self.mark_section(&recording, self.audio.position(), "");
                }
            }
            Action::LoopToEnd => {} // Only in a section's menu.
            Action::SaveRegion => {
                let Some(recording) = self.recording() else { return };
                if self.audio.looping.active() {
                    let known = self.regions.matching(&recording, self.audio.looping);
                    self.naming = Some(known.map(|r| r.name.clone()).unwrap_or_default());
                } else {
                    self.marking = Some((recording, self.audio.position()));
                    self.naming = Some(String::new());
                }
            }
            Action::Region(forward) => {
                let Some(recording) = self.recording() else { return };
                let from = self.regions.step_from(&recording, self.audio.looping, self.audio.position(), forward);
                if let Some(region) = self.regions.step(&recording, from, forward).cloned() {
                    self.jump_to_region(&region);
                }
            }
            Action::SectionStart => {
                let Some(recording) = self.recording() else { return };
                match self.regions.restart(&recording, self.audio.looping, self.audio.position()) {
                    Some(start) => {
                        self.waveform.panned = None;
                        self.audio.play_from(start);
                    }
                    None => self.message = Some(("no section or loop here".into(), false)),
                }
            }
            // Follow on or off: off holds the view where it is now.
            Action::Follow => {
                self.section_held = None;
                self.waveform.panned = match self.waveform.panned {
                    Some(_) => None,
                    None => Some(self.detail.0.get().1),
                }
            }
            // A hand on the speed stops the trainer.
            Action::Slow | Action::Speed(_) | Action::SetSpeed(_) | Action::Pitch(_) | Action::SetPitch(_) => {
                match action {
                    Action::Slow => self.speed.toggle(),
                    Action::Speed(faster) => self.speed.step(faster),
                    Action::SetSpeed(percent) => self.speed.set(percent),
                    Action::Pitch(by) => self.speed.shift(by),
                    Action::SetPitch(cents) => self.speed.set_pitch(cents),
                    _ => {}
                }
                // The trainer keeps going through a change of pitch, not of speed.
                if !matches!(action, Action::Pitch(_) | Action::SetPitch(_)) {
                    self.training = None;
                }
                self.apply_speed();
                self.keep_levels(Slider::Speed);
            }
            Action::Trainer => match self.training {
                Some(_) => {
                    self.training = None;
                    self.message = Some((format!("trainer off, staying at {}%", self.speed.now()), false));
                }
                None if !self.audio.looping.looping() => {
                    self.message = Some(("The trainer needs a loop. Drag across the waveform in Practice.".into(), false));
                }
                None => {
                    self.training = Some(self.audio.wraps());
                    let t = self.settings.trainer;
                    self.speed.set(t.from);
                    self.apply_speed();
                    self.message = Some((
                        format!("trainer: {}% to {}%, {}% faster every {} repeats", t.from, t.to, t.step, t.every),
                        false,
                    ));
                }
            },
            Action::TrainerSettings => self.trainer_sheet = Some(0),
            Action::Variation => self.next_variation(),
            Action::Mute(n) if n < self.muted.len() => {
                self.muted[n] = !self.muted[n];
                self.audio.set_gains(&self.gains());
                // Kept with the song, as a level is.
                if let Some(recording) = self.recording() {
                    self.mutes.insert(recording, self.muted.clone());
                }
                self.keep_spot();
                self.store_resume();
            }
            Action::Solo(n) if n < self.muted.len() => {
                self.solo = if self.solo == Some(n) { None } else { Some(n) };
                self.audio.set_gains(&self.gains());
            }
            Action::Mute(_) | Action::Solo(_) => {}
            Action::Level(i, percent) => {
                self.set_level(Slider::Stem(i), percent as f32 / 100.);
                self.keep_levels(Slider::Stem(i));
            }
            Action::Volume(up) => {
                self.set_level(Slider::Volume, crate::audio::step_volume(self.audio.volume(), up));
                self.keep_levels(Slider::Volume);
            }
            // Needs the context for the file dialog, so it is handled in `act`.
            Action::AddVariation => {}
            Action::RemoveVariation => self.remove_variation(removing, false),
            Action::RemoveRegion => {
                if let Some(i) = self.region_in_play() {
                    self.remove_region(i);
                }
            }
            Action::LoopRegion => {
                if let Some(i) = self.region_in_play() {
                    self.loop_region(i);
                }
            }
            Action::Export => self.open_export(None),
            Action::Practice => {
                self.practice = !self.practice;
                self.queue_at = None;
                self.searching &= !self.practice;
                self.scales_open = false;
            }
            Action::SetPractice(on) => {
                self.practice = on;
                self.queue_at = None;
                self.searching &= !on;
                self.scales_open = false;
            }
            Action::Scales(open) => {
                self.scales_open = open;
                self.searching &= !open;
                // The queue's keys come first (`mode`), so they'd go on taking the scales'.
                if open {
                    self.queue_at = None;
                }
                self.chord = None;
            }
            Action::ScaleStep(forward) => self.scales.step_scale(forward),
            Action::ScaleChords => self.scales.select_scale(self.scales.selected),
            Action::KeyStep(forward) => self.scales.step_key(forward),
            Action::Family(n) => {
                if let Some(family) = ScaleFamily::iter().nth(n) {
                    self.scales.select_family(family);
                }
            }
            Action::Zoom(factor) => {
                let Some(song) = song else { return };
                let before = self.waveform.span(song);
                let span = before.mul_f64(factor).clamp(Duration::from_millis(500).min(song), song);
                // A view held away from the playhead zooms about its middle, not its start.
                if let Some(from) = self.waveform.panned {
                    self.waveform.panned = Some(wave::zoomed(from, before, span, song));
                }
                self.waveform.span = (span < song).then_some(span);
            }
            Action::ZoomFit => {
                let Some(song) = song else { return };
                let (span, from) = wave::zoom_fit(self.audio.position(), self.audio.looping, song);
                self.waveform = wave::View { span: (span < song).then_some(span), panned: from };
                self.section_held = None;
            }
        }
    }

    /// Removes the playing variation, asking first: the same key or button again within
    /// a few seconds (`removing`, what was asked and when) removes it. `clicked` says
    /// which, so the question names the right one.
    fn remove_variation(&mut self, removing: Option<(usize, std::time::Instant)>, clicked: bool) {
        let Some(now) = self.now.clone() else { return };
        let Some(i) = self.variation.checked_sub(1) else {
            self.message = Some(("the song itself can't be removed; v to a variation".into(), false));
            return;
        };
        let asked =
            removing.is_some_and(|(at, since)| at == self.variation && since.elapsed() < Duration::from_secs(4));
        if !asked {
            let Some(label) = self.variations.of(&now.path).get(i).map(|v| v.label.clone()) else { return };
            let keys = keys::keys_for(Action::RemoveVariation, self.mode(), self.settings.keyboard);
            let again = match keys.first() {
                _ if clicked => "click again".to_string(),
                Some(k) => format!("{k} again"),
                None => "again".to_string(),
            };
            self.removing_variation = Some((self.variation, std::time::Instant::now()));
            self.message = Some((format!("remove {label}? {again}; its files stay on disk"), false));
            return;
        }
        if let Some(gone) = self.variations.remove(&now.path, i) {
            // Back to the song itself, from the variation that's gone, with its loop
            // and beats.
            self.variation = 0;
            self.muted.clear();
            self.solo = None;
            let looping = self.loops.get(&now.path).copied().unwrap_or_default();
            self.audio.switch(std::slice::from_ref(&now.path), &[1.0], Duration::ZERO, looping);
            self.read_wave(vec![now.path.clone()]);
            self.song_beats();
            self.message = Some((format!("removed {}", gone.label), false));
            self.store_variations();
            let keep = self.selected_path();
            self.rebuild_rows();
            self.reindex(keep);
        }
    }

    /// The loop ends at `at`. The playhead carries on; o plays from the loop's start.
    fn loop_end(&mut self, at: Duration) {
        self.audio.looping.set_end(at);
        self.frame_loop();
    }

    /// The playing recording's marker at `at`, or none.
    fn set_marker(&mut self, at: Option<Duration>) {
        let Some(recording) = self.recording() else { return };
        match at {
            Some(m) => {
                self.marks.insert(recording, m);
                self.message = Some((format!("marker at {}, o plays from it", ui::clock(m)), false));
            }
            None => {
                self.marks.remove(&recording);
                self.message = Some(("marker cleared".into(), false));
            }
        }
    }

    /// The section in play, by its place in the playing recording's list.
    fn region_in_play(&self) -> Option<usize> {
        let recording = self.recording()?;
        self.regions.current(&recording, self.audio.looping, self.audio.position())
    }

    fn mark_section(&mut self, recording: &std::path::Path, at: Duration, name: &str) {
        let saved = self.regions.mark(recording, at, name);
        self.message = Some((format!("marked {saved}"), false));
        self.sections_collapsed = false;
        self.store_regions();
    }

    fn section_end(&self, region: &Region) -> Option<Duration> {
        Some(self.regions.end(&self.recording()?, region, self.audio.duration?))
    }

    fn loop_region(&mut self, i: usize) {
        let Some(recording) = self.recording() else { return };
        if let Some(region) = self.regions.of(&recording).get(i).cloned() {
            self.play_region(&region);
        }
    }

    /// Opens the export sheet on section `i`, or on the loop.
    fn open_export(&mut self, section: Option<usize>) {
        let part = match section {
            Some(i) => self.recording()
                .and_then(|r| self.regions.of(&r).get(i).cloned())
                .and_then(|r| Some((r.start, self.section_end(&r)?, r.name))),
            None => {
                let looping = self.audio.looping;
                looping.end.map(|end| {
                    let start = looping.start.unwrap_or_default();
                    (start, end, format!("loop {}", ui::clock(start).replace(':', ".")))
                })
            }
        };
        match part {
            Some((start, end, part)) => self.export_sheet = Some(ExportSheet { start, end, part, at: 0 }),
            None => self.message = Some(("no loop to export".into(), false)),
        }
    }

    /// The export sheet's rows for what plays now (`export::rows`).
    fn export_rows(&self) -> Vec<crate::export::Row> {
        crate::export::rows(self.speed.now() != 100, self.speed.pitch() != 0, self.audio.files.len() > 1)
    }

    fn export_at(&mut self, at: usize) {
        if let Some(sheet) = &mut self.export_sheet {
            sheet.at = at;
        }
    }

    /// Exports what the sheet is open on, as it says: asks where to save it, then
    /// renders and encodes on a thread while the song plays on, saying when it's done.
    fn start_export(&mut self, cx: &mut Context<Self>) {
        use crate::export::{Job, file_name};
        let Some(sheet) = self.export_sheet.take() else { return };
        self.save_settings();
        let rows = self.export_rows();
        let choices = self.settings.export;
        let on = |row| rows.contains(&row) && choices.get(row);
        let files = self.audio.files.clone();
        let gains = if on(crate::export::Row::Stems) { self.gains() } else { vec![1.0; files.len()] };
        let job = Job {
            files,
            gains,
            start: sheet.start,
            end: sheet.end,
            speed: if on(crate::export::Row::Speed) { self.speed.factor() } else { 1.0 },
            semitones: if on(crate::export::Row::Pitch) { self.speed.pitch() as f32 / 100.0 } else { 0.0 },
            format: choices.format,
        };
        let song = self.now.as_ref().map(|n| n.title.clone()).unwrap_or_default();
        let name = file_name(&song, &sheet.part, job.format);
        let home = std::env::home_dir().unwrap_or_default();
        let folder = self.settings.export_folder.clone().filter(|f| f.is_dir()).unwrap_or_else(|| home.join("Downloads"));
        let picked = cx.prompt_for_new_path(&folder, Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(mut path))) = picked.await else { return };
            // The file is what the sheet said, whatever the name typed ends in.
            let extension = job.format.extension();
            if path.extension().is_none_or(|e| !e.eq_ignore_ascii_case(extension)) {
                let mut name = path.file_name().unwrap_or_default().to_os_string();
                name.push(format!(".{extension}"));
                path.set_file_name(name);
            }
            let saved = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let _ = this.update(cx, |odeion, cx| {
                odeion.settings.export_folder = path.parent().map(std::path::Path::to_path_buf);
                odeion.save_settings();
                odeion.message = Some((format!("exporting {saved}…"), false));
                cx.notify();
            });
            let done = cx.background_executor().spawn(async move { crate::export::export(&job, &path) }).await;
            let _ = this.update(cx, |odeion, cx| {
                odeion.message = Some(match done {
                    Ok(()) => (format!("exported {saved}"), false),
                    Err(e) => (format!("couldn't export {saved}: {e}"), true),
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn remove_region(&mut self, i: usize) {
        let Some(recording) = self.recording() else { return };
        if let Some(name) = self.regions.remove(&recording, i) {
            // Said first, so a failure to store replaces it rather than hides.
            self.message = Some((format!("removed {name}"), false));
            self.store_regions();
        }
    }

    /// Right-click on a waveform strip: on the marker, its menu; elsewhere the menu for
    /// the moment under the pointer, with the loop's entries inside the loop.
    fn strip_menu(&mut self, strip: &Strip, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let Some((at, _)) = strip.time_at(event.position.x) else { return };
        let menu = match self.grabbed(strip, event) {
            Some(Edge::Marker) => Menu::marker(),
            _ => {
                let looping = self.audio.looping;
                let inside = looping.end.is_some_and(|end| looping.start.unwrap_or_default() <= at && at <= end);
                Menu::waveform(at, inside)
            }
        };
        self.menu = Some((menu, event.position));
        cx.notify();
    }

    /// A menu entry chosen: its action, done on what the menu was opened on.
    fn choose(&mut self, action: Action, cx: &mut Context<Self>) {
        let Some((menu, _)) = self.menu.take() else { return };
        match (menu.target, action) {
            (Target::Moment(at), Action::LoopStart) => self.audio.looping.set_start(self.snap(at)),
            (Target::Moment(at), Action::LoopEnd) => self.loop_end(self.snap(at)),
            // Moves the marker there; it never clears from a menu.
            (Target::Moment(at), Action::Marker) => self.set_marker(Some(self.snap(at))),
            (Target::Moment(at), Action::MarkSection) => {
                if let Some(recording) = self.recording() {
                    self.mark_section(&recording, self.snap(at), "");
                }
            }
            (Target::Section(i), Action::LoopStart | Action::LoopEnd | Action::LoopToEnd) => {
                let Some(recording) = self.recording() else { return };
                let Some(at) = self.regions.of(&recording).get(i).map(|r| r.start) else { return };
                if action == Action::LoopStart {
                    self.audio.looping = crate::audio::Loop { start: Some(at), ..Default::default() };
                    self.message = Some(("A set. Right-click a later section to choose B.".into(), false));
                } else if action == Action::LoopToEnd {
                    if let Some(end) = self.audio.duration {
                        self.play_range(at, end);
                    }
                } else if let Some(start) = self.audio.looping.start {
                    self.play_range(start, at);
                } else {
                    self.message = Some(("Choose Start loop here (A) on an earlier section first.".into(), false));
                }
            }
            (Target::Section(i), Action::LoopRegion) => self.loop_region(i),
            (Target::Section(i), Action::Export) => self.open_export(Some(i)),
            // The popup confirms the clicked section even if playback moves on.
            (Target::Section(i), Action::RemoveRegion) => self.ask_delete_section(Some(i)),
            (Target::Section(i), Action::SaveRegion) => {
                let name = self.recording().and_then(|r| self.regions.of(&r).get(i).map(|s| s.name.clone()));
                if let Some(name) = name {
                    (self.naming, self.renaming) = (Some(name), Some(i));
                }
            }
            (Target::Queued(i), Action::QueuePlay) => self.play_queued(i),
            (Target::Queued(i), Action::QueueTop) => self.queue.to_top(i),
            (Target::Queued(i), Action::QueueRemove) => {
                self.queue.remove(i);
            }
            // The marker's own menu and the card's clear it, wherever the playhead is.
            (Target::Marker | Target::Playing, Action::Marker) => self.set_marker(None),
            // A queued or the playing song, not the highlighted one.
            (
                Target::Queued(_) | Target::Playing,
                Action::Album
                | Action::Artist
                | Action::AddToPlaylist
                | Action::Favorite
                | Action::AddVariation
                | Action::EditInfo | Action::FindInfo,
            ) => {
                let song = match menu.target {
                    Target::Queued(i) => self.queue.songs().get(i).cloned(),
                    _ => self.now.as_ref().map(|n| n.path.clone()),
                };
                if let Some(song) = song {
                    self.song_action(song, action, cx);
                }
            }
            (Target::Playlist(i), Action::OpenPlaylist) => self.open_playlist(i),
            (Target::Playlist(i), Action::SortPlaylist(by)) => self.sort_playlist(i, by),
            // Renaming and deleting happen in its header, which asks for the name or "for good".
            (Target::Playlist(i), Action::RenamePlaylist | Action::DeletePlaylist) => {
                self.open_playlist(i);
                self.act(action, cx);
            }
            (Target::Artist(row), Action::Artist) | (Target::AlbumRow(row), Action::Album) => {
                self.selected = row + 1;
                self.act(action, cx);
            }
            (
                target @ (Target::Playlist(_)
                | Target::Favourites
                | Target::Artist(_)
                | Target::AlbumRow(_)
                | Target::Group(_)),
                Action::PlayAll | Action::ShuffleAll | Action::QueueAll | Action::AddAllToPlaylist | Action::EditAllInfo | Action::FindAlbumInfo,
            ) => {
                let songs = self.songs_for(target);
                self.songs_action(songs, action);
            }
            (Target::Song(row), Action::AddVariation) => {
                self.selected = row;
                if let Some(song) = self.selected_path() {
                    self.pick_variation(song, cx);
                }
            }
            (Target::Song(row), action) => {
                self.selected = row;
                self.act(action, cx);
            }
            (_, action) => self.act(action, cx),
        }
        cx.notify();
    }

    /// A song's menu entry done on `song` (a queued or the playing song) rather than the
    /// highlighted one.
    fn song_action(&mut self, song: PathBuf, action: Action, cx: &mut Context<Self>) {
        match action {
            Action::AddVariation => self.pick_variation(song, cx),
            action => self.on_song(song, action),
        }
    }

    /// `song_action` for the entries that need no window.
    fn on_song(&mut self, song: PathBuf, action: Action) {
        match action {
            Action::Album | Action::Artist => {
                if let Some(track) = self.track_at(&song) {
                    self.show(track, action == Action::Artist);
                }
            }
            Action::AddToPlaylist => self.add_to = Some(AddTo { songs: vec![song], at: 0, naming: None }),
            Action::EditInfo => self.open_info(vec![song]),
            Action::FindInfo => { self.open_info(vec![song]); self.find_info(); }
            Action::Favorite if !self.can_favorite(&song) => self.message = Some((NO_BACKING_FAVOURITES.into(), false)),
            Action::Favorite => {
                self.favorites.toggle(&song);
                self.store_favorites();
                let keep = self.selected_path();
                self.reindex(keep);
            }
            _ => {}
        }
    }

    /// Plays, shuffles, queues or adds to a playlist a list of songs.
    fn songs_action(&mut self, songs: Vec<PathBuf>, action: Action) {
        match action {
            Action::PlayAll => self.play_songs(songs, false),
            Action::ShuffleAll => self.play_songs(songs, true),
            Action::QueueAll => {
                let added = songs.iter().filter(|s| self.queue.add(s).is_some()).count();
                let said = match added {
                    0 => "already queued".to_string(),
                    1 => "queued 1 song".to_string(),
                    n => format!("queued {n} songs"),
                };
                self.message = Some((said, false));
            }
            Action::AddAllToPlaylist if !songs.is_empty() => self.add_to = Some(AddTo { songs, at: 0, naming: None }),
            Action::EditAllInfo => self.open_info(songs),
            Action::FindAlbumInfo => { self.open_info(songs); self.find_info(); }
            _ => {}
        }
    }

    /// Opens the Edit info sheet on `songs`.
    fn open_info(&mut self, songs: Vec<PathBuf>) {
        let tracks: Vec<&Track> = songs.iter().filter_map(|s| self.by_path.get(s).map(|&i| &self.tracks[i])).collect();
        if let Some(sheet) = tags::Sheet::new(&tracks) {
            self.info = Some(sheet);
        }
    }

    /// A key on the Edit info sheet: typing goes into the highlighted field, Tab ↑ ↓ move,
    /// Enter edits, ⌘S saves, ⌘F opens MusicBrainz, Esc cancels.
    fn info_key(&mut self, k: &gpui::Keystroke, press: keys::Press, typed: Option<String>, cx: &mut Context<Self>) {
        let Some(sheet) = &mut self.info else { return };
        match k.key.as_str() {
            // Esc puts back the field being edited, and only then closes the sheet.
            "escape" => {
                if !sheet.cancel() {
                    self.info = None;
                }
            }
            "s" | "enter" if press.cmd => self.save_info(),
            "f" if press.cmd => self.find_info(),
            "enter" if sheet.on_cover() => self.pick_cover(cx),
            // Enter edits the field, as in a spreadsheet; again, it's done.
            "enter" => {
                if !sheet.finish() {
                    sheet.start();
                }
            }
            "tab" => sheet.step(!press.shift),
            "down" => sheet.step(true),
            "up" => sheet.step(false),
            "backspace" => sheet.backspace(),
            _ => {
                if let Some(text) = typed {
                    sheet.type_text(&text);
                }
            }
        }
    }

    /// Asks for an image to become the cover on the Edit info sheet.
    fn pick_cover(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Use as cover".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(files))) = picked.await {
                let _ = this.update(cx, |odeion, cx| {
                    if let Some(sheet) = &mut odeion.info {
                        sheet.cover = files.into_iter().next();
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Writes the sheet's changes into the songs' files in the background; each song
    /// comes back read afresh (`poll`). Nothing changed just closes it.
    fn save_info(&mut self) {
        let Some(sheet) = self.info.take() else { return };
        if !sheet.changes() {
            return;
        }
        if self.saving_info.is_some() {
            self.message = Some(("still saving the last change, a moment".into(), true));
            self.info = Some(sheet);
            return;
        }
        let count = sheet.songs.len();
        self.write_info(count, move || {
            let cover = sheet.cover.as_deref().map(tags::cover).transpose()?.map(std::sync::Arc::new);
            let edit = sheet.edit(None);
            sheet.songs.into_iter().map(|path| {
                let stamp = tags::stamp(&path).map_err(|e| format!("{} · {e}", path.display()))?;
                Ok(crate::musicbrainz::Change { path, stamp, edit: edit.clone(), cover: cover.clone() })
            }).collect()
        });
    }

    fn find_info(&mut self) {
        let Some(sheet) = &self.info else { return };
        let Some(first) = sheet.songs.first().and_then(|p| self.track_at(p)) else { return };
        if sheet.songs.len() > 1 && sheet.songs.iter().any(|p| {
            self.is_backing(p) || self.variations.is_variation(p) || p.parent() != first.path.parent()
                || self.track_at(p).is_none_or(|t| library::fold(&t.album) != library::fold(&first.album))
        }) {
            self.message = Some(("Choose one album in one folder for MusicBrainz".into(), true));
            return;
        }
        let mut lookup = crate::musicbrainz::Lookup::new(sheet, self.settings.roots());
        if !first.album.is_empty() && !self.is_backing(&first.path) {
            let album = library::fold(&first.album);
            lookup.offer_discs(&first, self.tracks.iter()
                .filter(|t| library::fold(&t.album) == album && !self.is_backing(&t.path) && !self.variations.is_variation(&t.path))
                .map(|t| t.path.clone()));
        }
        self.lookup = Some(lookup);
    }

    fn save_lookup(&mut self) {
        let Some(lookup) = &mut self.lookup else { return };
        if !lookup.final_page() { return; }
        if self.saving_info.is_some() {
            lookup.message = "Still saving the previous changes".into();
            return;
        }
        match lookup.changes() {
            Err(e) => lookup.message = e,
            Ok(changes) => {
                self.lookup = None;
                self.info = None;
                self.write_info(changes.len(), move || Ok(changes));
            }
        }
    }

    fn write_info(&mut self, songs: usize, prepare: impl FnOnce() -> Result<Vec<crate::musicbrainz::Change>, String> + Send + 'static) {
        let (roots, covers) = (self.settings.roots(), state::data_dir().join("covers"));
        self.message = Some((format!("saving {songs}…"), false));
        let (tx, rx) = std::sync::mpsc::channel();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.saving_info = Some(SavingInfo { stop: stop.clone(), rx, songs, saved: 0, failed: 0, errors: vec![] });
        std::thread::spawn(move || {
            let changes = match prepare() {
                Ok(changes) => changes,
                Err(e) => { let _ = tx.send(Err(e)); return; }
            };
            let mut seen = std::collections::HashSet::new();
            for c in &changes {
                if !seen.insert(&c.path) || tags::stamp(&c.path).as_ref().ok() != Some(&c.stamp) {
                    let _ = tx.send(Err(format!("{} changed, review again. Nothing saved.", c.path.display())));
                    return;
                }
            }
            for mut c in changes {
                if stop.load(std::sync::atomic::Ordering::Relaxed) { break; }
                let song = &c.path;
                let name = song.file_name().unwrap_or_default().to_string_lossy();
                c.edit.cover = c.cover.as_deref().cloned();
                let result = std::panic::catch_unwind(|| tags::write_checked(song, &c.stamp, &c.edit))
                    .unwrap_or_else(|_| Err("writing crashed".into()))
                    .map_err(|e| format!("couldn't save {name}: {e}"))
                    .and_then(|()| std::panic::catch_unwind(|| scan::reread(&roots, song, &covers))
                        .unwrap_or_else(|_| Err("reading crashed".into()))
                        .map_err(|e| format!("saved {name}, couldn't refresh: {e}")));
                if tx.send(result).is_err() { break; }
            }
        });
    }

    /// Songs written by `save_info` take their place in the library as they arrive.
    fn saved_info(&mut self) -> bool {
        let Some(mut saving) = self.saving_info.take() else { return false };
        let mut done = false;
        let mut saved = Vec::new();
        loop {
            match saving.rx.try_recv() {
                Ok(Ok(track)) => saved.push(track),
                Ok(Err(e)) => {
                    saving.failed += 1;
                    saving.errors.push(e.clone());
                    self.message = Some((e, true));
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    done = true;
                    break;
                }
            }
        }
        let last = saved.last().map(|t| t.title.clone());
        let changed = !saved.is_empty() || done;
        if !saved.is_empty() {
            saving.saved += saved.len();
            for track in saved {
                if let Some(&i) = self.by_path.get(&track.path) {
                    if self.now.as_ref().is_some_and(|n| n.path == track.path) {
                        self.now = Some(track.clone());
                    }
                    self.tracks[i] = track;
                }
            }
            self.reindex(self.selected_path());
            scan::save_cache(&cache_file(), &self.tracks);
        }
        if !done {
            self.saving_info = Some(saving);
        } else if saving.failed == 0 && saving.saved < saving.songs {
            // The thread ended without a word about some songs: it crashed outside the
            // writing itself (reading a song back, say).
            let said = format!("saving stopped after {} of {} songs", saving.saved, saving.songs);
            self.message = Some((said, true));
        } else if saving.failed == 0 {
            let said = match (saving.saved, last) {
                (1, Some(title)) => format!("saved {title}"),
                (n, _) => format!("saved {n} songs"),
            };
            self.message = Some((said, false));
        } else {
            let why = saving.errors.join(" · ");
            self.message = Some((format!("saved {} of {} · {why}", saving.saved, saving.songs), true));
        }
        changed
    }

    /// The songs a list's menu acts on: a playlist's, the favourites, an artist's (from
    /// their row in the grouped list), or else those listed.
    fn songs_for(&self, target: Target) -> Vec<PathBuf> {
        let path = |i: usize| self.tracks[i].path.clone();
        match target {
            Target::Playlist(i) => self
                .playlists
                .get(i)
                .map(|p| p.songs.iter().filter(|s| self.by_path.contains_key(*s)).cloned().collect())
                .unwrap_or_default(),
            // In library order, as listed.
            Target::Favourites => self.favourite_songs().into_iter().map(path).collect(),
            Target::Artist(row) => match self.rows.get(row + 1) {
                Some(&Row::Track(i)) => {
                    let of = &self.tracks[i];
                    self.same_kind(library::artist(&self.tracks, of), of).into_iter().map(path).collect()
                }
                _ => Vec::new(),
            },
            Target::AlbumRow(row) => match self.rows.get(row + 1) {
                Some(&Row::Track(i)) => {
                    let of = &self.tracks[i];
                    self.same_kind(library::album(&self.tracks, of), of).into_iter().map(path).collect()
                }
                _ => Vec::new(),
            },
            // The songs listed under it, up to the next group or section.
            Target::Group(row) => self.rows[(row + 1).min(self.rows.len())..]
                .iter()
                .map_while(|r| if let Row::Track(i) = r { Some(path(*i)) } else { None })
                .collect(),
            _ => self.rows.iter().filter_map(|r| if let Row::Track(i) = r { Some(path(*i)) } else { None }).collect(),
        }
    }

    /// `songs` as the list playing, from the first or, with `shuffle`, from a random one
    /// with shuffle switched on for what follows. Each starts from the top.
    fn play_songs(&mut self, songs: Vec<PathBuf>, shuffle: bool) {
        self.shuffle |= shuffle;
        let first = match self.seed() {
            Some(seed) if shuffle => songs.get(seed as usize % songs.len().max(1)),
            _ => songs.first(),
        };
        let Some(track) = first.and_then(|p| self.track_at(p)) else {
            self.message = Some(("no songs to play here".into(), false));
            return;
        };
        self.playlist = Playlist::new(songs, &track.path, self.seed());
        self.play(track, false);
    }

    /// The loop becomes a region, under the typed name or, without one, a name saying
    /// where it is. From a section's menu, that section is renamed instead.
    fn name_region(&mut self) {
        let Some(name) = self.naming.take() else { return };
        if let Some((recording, start)) = self.marking.take() {
            self.mark_section(&recording, start, &name);
            return;
        }
        if let Some(i) = self.renaming.take() {
            let Some(recording) = self.recording() else { return };
            if let Some(name) = self.regions.rename(&recording, i, name.trim()) {
                self.message = Some((format!("renamed to {name}"), false));
                self.store_regions();
            }
            return;
        }
        let looping = self.audio.looping;
        let (Some(recording), Some(end)) = (self.recording(), looping.end) else { return };
        let start = looping.start.unwrap_or_default();
        let name = Some(name.trim().to_string())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| Region::default_name(start, end));
        self.message = Some((format!("saved {name}"), false));
        let region = Region { name, start, end: Some(end) };
        self.regions.save(&recording, region);
        self.store_regions();
    }

    fn store_regions(&mut self) {
        if let Err(e) = self.regions.store(&regions_file()) {
            self.message = Some((format!("couldn't save sections: {e}"), true));
        }
    }

    /// A section as the loop, framed and playing from its start. From then on the loop
    /// is its own: changing it leaves the section as it is.
    fn play_region(&mut self, region: &Region) {
        if let Some(end) = self.section_end(region) {
            self.play_range(region.start, end);
        }
    }

    fn play_range(&mut self, start: Duration, end: Duration) {
        let Some(looping) = Regions::between(start, end) else {
            self.message = Some(("Choose an end at least 0.1 s after A.".into(), false));
            return;
        };
        self.waveform.panned = None;
        self.audio.looping = looping;
        self.frame_loop();
        self.audio.play_from(start);
        self.message = Some((format!("Looping {} to {}", ui::clock(start), ui::clock(end)), false));
    }

    /// To a section's start, playing or paused as it was (Tim, 2026-11-11: a click on a
    /// section is mostly to go there; a double-click loops it). The view holds the
    /// section centred, about two thirds of it, until the playhead leaves it. The loop
    /// stays, switched off when the section starts outside it (`Loop::jumped`).
    fn jump_to_region(&mut self, region: &Region) {
        (self.waveform.panned, self.section_held) = (None, None);
        if self.audio.looping.jumped(region.start) {
            let again = match self.first_key(Action::LoopSwitch, keys::Mode::Practice) {
                Some(key) => format!("{key} brings it back"),
                None => "the loop button brings it back".into(),
            };
            self.message = Some((format!("{}: loop off, {again}", region.name), false));
        }
        // A loop still on stays framed (`wave::fit`), so only a section without one is.
        if let Some(song) = self.audio.duration.filter(|_| !self.audio.looping.looping()) {
            let Some(end) = self.section_end(region) else { return };
            let (span, from) = wave::section_view(region.start, end, song);
            self.waveform = wave::View { span: Some(span), panned: Some(from) };
            self.section_held = Some(wave::Held::Waiting);
        }
        if self.audio.ended() {
            self.audio.play_from(region.start);
        } else {
            self.audio.seek(region.start);
        }
    }

    /// Section `i` of the playing recording: a click jumps to it, a double-click loops it.
    fn pick_region(&mut self, i: usize, double: bool) {
        let Some(recording) = self.recording() else { return };
        let Some(region) = self.regions.of(&recording).get(i).cloned() else { return };
        match double {
            true => self.play_region(&region),
            false => self.jump_to_region(&region),
        }
    }

    /// The playing recording's marker.
    fn marker(&self) -> Option<Duration> {
        self.recording().and_then(|r| self.marks.get(&r).copied())
    }

    /// The recording that plays, as regions and loops know it: the song's file, or a
    /// variation's first. Each recording has regions and a loop of its own.
    fn recording(&self) -> Option<PathBuf> {
        match self.current_variation() {
            Some(v) => v.files.first().cloned(),
            None => self.now.as_ref().map(|n| n.path.clone()),
        }
    }

    /// The beats of what plays: the song's, moved by a variation's offset, or a
    /// variation's own when it has its own timeline.
    fn beats_now(&self) -> Option<Rc<Beats>> {
        let now = self.now.as_ref()?;
        let key = match self.offset() {
            Some(_) => &now.path,
            None => self.audio.files.first()?,
        };
        let beats = self.beats.as_ref().filter(|(p, _)| p == key).map(|(_, b)| b.clone())?;
        match self.offset() {
            Some(o) if o != 0.0 => Some(Rc::new(Beats {
                times: beats
                    .times
                    .iter()
                    // A recording that starts later (o < 0) has no beats before it starts.
                    .map(|t| t.as_secs_f64() + o)
                    .filter(|&t| t > 0.0)
                    .map(Duration::from_secs_f64)
                    .collect(),
            })),
            _ => Some(beats),
        }
    }

    /// The beats of what plays while the grid is on.
    fn grid(&self) -> Option<Rc<Beats>> {
        self.beats_now().filter(|_| self.grid)
    }

    /// A moment on the grid: the nearest beat while it is on, otherwise itself.
    fn snap(&self, at: Duration) -> Duration {
        self.grid().and_then(|b| b.nearest(at)).unwrap_or(at)
    }

    /// Zooms the practice view to a loop just completed. Afterwards the zoom is the
    /// player's own (`wave::fit`).
    fn frame_loop(&mut self) {
        self.waveform.frame_loop(self.audio.looping, self.audio.duration);
    }

    /// The whole library is listed (no search, album or artist), so the letter rail shows.
    fn browsing(&self) -> bool {
        !self.practice
            && self.album.is_none()
            && self.artist.is_none()
            && self.playlist_view.is_none()
            && !self.backing_view
            && self.query.trim().is_empty()
    }

    /// Where each letter begins in the list, below the favourites: by the sort order's
    /// first field (an artist by their sort name). None when that field is a number.
    fn rail_letters(&self) -> Vec<(char, usize)> {
        let from = self.rows.iter().position(|r| matches!(r, Row::Header(h) if h == "Library")).map_or(0, |h| h + 1);
        let filed: Vec<(usize, String)> = (from..self.rows.len())
            .filter_map(|r| match self.rows[r] {
                Row::Track(i) => self.order.filing(&self.tracks[i]).map(|text| (r, text)),
                Row::Header(_) | Row::Artist(..) | Row::Album(..) | Row::Group(..) | Row::Playlist(_) => None,
            })
            .collect();
        library::letters(filed.iter().map(|(r, text)| (*r, text.as_str())))
    }

    /// The pointer at `y` on the rail: glides to that letter's first song and highlights it.
    fn scrub(&mut self, y: Pixels) {
        let bounds = self.rail.get();
        let height = f32::from(bounds.size.height);
        if height <= 0. {
            return;
        }
        let count = library::ALPHABET.len();
        let slot = ((f32::from(y - bounds.origin.y) / height * count as f32) as usize).min(count - 1);
        let letter = library::ALPHABET.as_bytes()[slot] as char;
        if self.scrubbing == Some(letter) {
            return;
        }
        self.scrubbing = Some(letter);
        if let Some(row) = library::jump(&self.rail_letters(), letter) {
            self.selected = row;
            self.glide_to(row);
        }
    }

    /// Scrolls smoothly until `row` is at the top of the list (or the list's end shows).
    fn glide_to(&mut self, row: usize) {
        let Some((content, _, _)) = self.list_extent() else { return };
        self.glide_by(content * (row as f32 / self.rows.len() as f32));
    }

    /// Scrolls smoothly until the list is `down` from its top (as far as it goes).
    fn glide_by(&mut self, down: Pixels) {
        let Some((content, view, from)) = self.list_extent() else { return };
        let to = -down.min(content - view).max(Pixels::ZERO);
        self.glide = Some((from, to, std::time::Instant::now()));
    }

    /// The list's full height, how much of it shows, and its scroll offset (zero or
    /// less), once it has been laid out.
    fn list_extent(&self) -> Option<(Pixels, Pixels, Pixels)> {
        let state = self.scroll.0.borrow();
        let size = state.last_item_size.filter(|_| !self.rows.is_empty())?;
        Some((size.contents.height, size.item.height, state.base_handle.offset().y))
    }

    /// The scrollbar's thumb on a track `track` high: its top and height. None when
    /// the whole list fits.
    fn thumb(&self, track: Pixels) -> Option<(Pixels, Pixels)> {
        let (content, view, offset) = self.list_extent()?;
        if content <= view || track <= Pixels::ZERO {
            return None;
        }
        let height = (track * (view / content)).max(px(28.)).min(track);
        let travel = (-offset / (content - view)).clamp(0., 1.);
        Some(((track - height) * travel, height))
    }

    /// The thumb dragged so its top is at `top` (window coordinates): the list follows
    /// directly, no glide.
    fn drag_thumb(&mut self, top: Pixels) {
        let bounds = self.track.get();
        let (Some((content, view, _)), Some((_, height))) =
            (self.list_extent(), self.thumb(bounds.size.height))
        else {
            return;
        };
        let room = bounds.size.height - height;
        let travel = if room > Pixels::ZERO { ((top - bounds.origin.y) / room).clamp(0., 1.) } else { 0. };
        self.glide = None;
        let base = &self.scroll.0.borrow().base_handle;
        base.set_offset(gpui::point(base.offset().x, -(content - view) * travel));
    }

    /// A press on the scrollbar: on the thumb it grabs it, elsewhere the list glides so
    /// the thumb centres there.
    fn track_down(&mut self, y: Pixels) {
        let bounds = self.track.get();
        let Some((top, height)) = self.thumb(bounds.size.height) else { return };
        let at = y - bounds.origin.y;
        if at >= top && at <= top + height {
            self.grab = Some(at - top);
        } else if let Some((content, view, _)) = self.list_extent() {
            let room = bounds.size.height - height;
            let travel = if room > Pixels::ZERO { ((at - height / 2.) / room).clamp(0., 1.) } else { 0. };
            self.glide_by((content - view) * travel);
        }
    }

    /// The scrollbar over the list's right edge: a thin thumb, shown while the list
    /// moves (and a second after), while dragged, or with the pointer on it.
    fn render_scrollbar(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = t();
        let bounds = self.track.get();
        let thumb = self.thumb(bounds.size.height);
        let shown = self.grab.is_some() || self.over_track || self.scrolled_at.is_some();
        let strong = self.grab.is_some() || self.over_track;
        let track = self.track.clone();
        div()
            .id("scrollbar")
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .w(px(14.))
            .when(thumb.is_some(), |d| {
                d.on_hover(cx.listener(|odeion, hovered: &bool, _, cx| {
                    odeion.over_track = *hovered;
                    cx.notify();
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|odeion, e: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        odeion.track_down(e.position.y);
                        cx.notify();
                    }),
                )
            })
            .child(canvas(move |bounds, _, _| track.set(bounds), |_, _, _, _| {}).absolute().size_full())
            .children(thumb.filter(|_| shown).map(|(top, height)| {
                div()
                    .absolute()
                    .top(top)
                    .h(height)
                    .right(px(3.))
                    .w(px(if strong { 8. } else { 6. }))
                    .rounded_full()
                    .bg(rgb(if strong { t.text_dim } else { t.track }))
            }))
            .into_any_element()
    }

    /// The letter rail: `#` and A to Z, the one at the top of the list lit, letters
    /// without artists faint. Click or drag along it to glide there.
    fn render_rail(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = t();
        let letters = self.rail_letters();
        let state = self.scroll.0.borrow();
        let top = state.last_item_size.filter(|_| !self.rows.is_empty()).map(|size| {
            let row_height = f32::from(size.contents.height) / self.rows.len() as f32;
            (-f32::from(state.base_handle.offset().y) / row_height.max(1.)).round() as usize
        });
        drop(state);
        let here = self
            .scrubbing
            .or_else(|| top.and_then(|top| letters.iter().filter(|&&(_, at)| at <= top).last().map(|&(l, _)| l)));
        let rail = self.rail.clone();
        div()
            .id("rail")
            .relative()
            .flex_none()
            .w(px(HIT))
            .py_1()
            .flex()
            .flex_col()
            .rounded_md()
            .cursor_pointer()
            .hover(|d| d.bg(rgb(t.hover)))
            .font_family(MONO)
            .text_size(px(10.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|odeion, e: &MouseDownEvent, _, cx| {
                    odeion.scrub(e.position.y);
                    cx.notify();
                }),
            )
            .child(canvas(move |bounds, _, _| rail.set(bounds), |_, _, _, _| {}).absolute().size_full())
            .children(library::ALPHABET.chars().map(|letter| {
                let has = letters.iter().any(|&(l, _)| l == letter);
                let lit = here == Some(letter);
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(lit, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                    .text_color(rgb(if lit {
                        t.accent_text
                    } else if has {
                        t.text_dim
                    } else {
                        t.text_disabled
                    }))
                    .child(letter.to_string())
            }))
            .into_any_element()
    }

    /// Highlights the playing song, nearest the cursor when it is listed twice.
    fn to_playing(&mut self) {
        let Some(path) = self.now.as_ref().map(|n| n.path.clone()) else { return };
        let Some(&i) = self.by_path.get(&path) else { return };
        let was = self.selected;
        if let Some(row) = (0..self.rows.len())
            .filter(|&r| matches!(self.rows[r], Row::Track(t) if t == i))
            .min_by_key(|&r| r.abs_diff(was))
        {
            self.selected = row;
            self.scroll.scroll_to_item(row, ScrollStrategy::Center);
        }
    }

    /// A new search over the whole library, leaving any album, artist or playlist.
    fn set_query(&mut self, query: String) {
        self.query_before = None;
        if query != self.query
            || self.album.is_some()
            || self.artist.is_some()
            || self.playlist_view.is_some()
            || self.backing_view
        {
            self.query = query;
            self.album = None;
            self.artist = None;
            self.backing_view = false;
            self.leave_playlist();
            self.rebuild_rows();
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
    }

    /// The search typed: inside the album, artist or playlist when one is open.
    fn type_query(&mut self, query: String) {
        if query != self.query {
            self.query = query;
            self.rebuild_rows();
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
    }

    /// The search leaves the album, artist or playlist it was in and finds in everything.
    fn widen_search(&mut self) {
        if self.scope().is_some() {
            let query = self.query.clone();
            self.set_query(query);
        }
    }

    /// What the search finds in, when not the whole library: the open album, artist or
    /// playlist, by name.
    fn scope(&self) -> Option<String> {
        if let Some(of) = &self.album {
            Some(of.album.clone())
        } else if let Some(of) = &self.artist {
            Some(of.artist.clone())
        } else if self.backing_view {
            Some(BACKING.to_string())
        } else {
            self.playlist_view.and_then(|i| self.playlists.get(i)).map(|p| p.name.clone())
        }
    }

    /// A click on a strip: grabs a loop edge near it (the loop's only, never a
    /// section's), sets the loop's end with shift, and otherwise seeks.
    fn strip_down(&mut self, strip: &Strip, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let Some((at, _)) = strip.time_at(event.position.x) else { return };
        if let Some(edge) = self.grabbed(strip, event) {
            self.dragging = Some((edge, strip.clone()));
        } else if event.modifiers.shift {
            self.audio.looping.set_end(self.snap(at));
            self.frame_loop();
        } else {
            // On the grid the playhead lands on the nearest beat; ⌥ places it freely.
            self.audio.seek(if event.modifiers.alt { at } else { self.snap(at) });
        }
        cx.notify();
    }

    /// The loop edge or marker a press on a strip grabs, if it is near one.
    fn grabbed(&self, strip: &Strip, event: &MouseDownEvent) -> Option<Edge> {
        let (at, per_px) = strip.time_at(event.position.x)?;
        let looping = self.audio.looping;
        let near = |edge: Option<Duration>| {
            edge.is_some_and(|e| (e.as_secs_f64() - at.as_secs_f64()).abs() <= GRAB as f64 * per_px)
        };
        // The marker by its flag (the strip's top), so it can be grabbed even on a loop
        // edge; anywhere else along it only where no loop edge is.
        let by_flag = f32::from(event.position.y - strip.0.get().0.origin.y) <= FLAG;
        if near(self.marker()) && (by_flag || !(near(looping.start) || near(looping.end))) {
            Some(Edge::Marker)
        } else if near(looping.end) {
            Some(Edge::End)
        } else if near(looping.start) {
            Some(Edge::Start)
        } else {
            None
        }
    }

    /// A press on the overview: inside the box showing the detail's stretch it may
    /// become a drag of that view; anywhere else it seeks. The loop and the marker are
    /// only shown here, never grabbed or set (Tim, 2026-11-08): that is the detail's job.
    fn overview_down(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let overview = self.overview.clone();
        let (_, from, to) = self.detail.0.get();
        let Some((at, _)) = overview.time_at(event.position.x) else { return };
        if !(from <= at && at <= to) {
            // On the grid the playhead lands on the nearest beat; ⌥ places it freely.
            self.audio.seek(if event.modifiers.alt { at } else { self.snap(at) });
            return cx.notify();
        }
        self.panning = Some(Pan { from, at, x: event.position.x, alt: event.modifiers.alt, moved: false });
    }

    /// A sideways scroll over a waveform, `dx` pixels: the detail view moves along the
    /// song by as much time as that many of its pixels show, and stops following.
    fn scroll_view(&mut self, dx: f64) {
        let Some(song) = self.audio.duration else { return };
        let (bounds, from, to) = self.detail.0.get();
        let width = f64::from(f32::from(bounds.size.width)).max(1.0);
        let per_px = (to - from).as_secs_f64() / width;
        let from = self.waveform.panned.unwrap_or(from);
        // Content follows the fingers, as in a list: a swipe to the left goes on in time.
        self.waveform.panned = Some(wave::scrolled(from, -dx * per_px, self.waveform.span(song), song));
        self.section_held = None;
    }

    /// A press on the detail waveform: on a loop edge or the marker it grabs it and
    /// shift sets the loop's end, as on any strip; elsewhere it may become a drag that
    /// draws a loop, and is a click (a seek) if it doesn't.
    fn detail_down(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let detail = self.detail.clone();
        if event.modifiers.shift || self.grabbed(&detail, event).is_some() {
            return self.strip_down(&detail, event, cx);
        }
        let Some((at, _)) = detail.time_at(event.position.x) else { return };
        self.sweeping = Some(Sweep { at, x: event.position.x, to: at, moved: 0., alt: event.modifiers.alt });
        cx.notify();
    }

    /// The loop a drag on the detail waveform draws so far, on the grid unless ⌥ is held.
    fn swept(&self, sweep: Sweep) -> Option<crate::audio::Loop> {
        let snap = |at| if sweep.alt { at } else { self.snap(at) };
        crate::audio::Loop::swept(sweep.at, sweep.to, sweep.moved, self.audio.duration, snap)
    }

    /// Lets go of the detail waveform: a drag sets the loop (the playhead carries on, as
    /// with any loop change), anything shorter seeks to where it was pressed.
    fn drop_sweep(&mut self) -> bool {
        let Some(sweep) = self.sweeping.take() else { return false };
        match self.swept(sweep) {
            Some(drawn) => self.audio.looping = drawn,
            None => self.audio.seek(if sweep.alt { sweep.at } else { self.snap(sweep.at) }),
        }
        true
    }

    /// The overview's box dragged: the detail view moves with it, the playhead stays.
    fn pan_to(&mut self, x: Pixels) {
        let (Some(mut pan), Some(song)) = (self.panning, self.audio.duration) else { return };
        pan.moved |= f32::from(x - pan.x).abs() > 3.;
        if pan.moved
            && let Some((now, _)) = self.overview.time_at(x)
        {
            self.waveform.panned = Some(wave::pan(pan.from, pan.at, now, self.waveform.span(song), song));
            self.section_held = None;
        }
        self.panning = Some(pan);
    }

    /// Lets go of the overview's box: a press that never moved was a click, and seeks.
    fn drop_pan(&mut self) -> bool {
        let Some(pan) = self.panning.take() else { return false };
        if !pan.moved {
            self.audio.seek(if pan.alt { pan.at } else { self.snap(pan.at) });
        }
        true
    }

    fn drag(&mut self, event: &MouseMoveEvent, _w: &mut Window, cx: &mut Context<Self>) {
        if let Some((at, bounds)) = self.eq_drag.clone() {
            if event.pressed_button == Some(MouseButton::Left) {
                self.eq_drag_to(at, bounds.get(), event.position.y, false);
            } else {
                self.eq_drag = None;
                self.save_settings();
            }
            return cx.notify();
        }
        if let Some((slider, bounds, from)) = self.sliding.clone() {
            if event.pressed_button == Some(MouseButton::Left) {
                match from {
                    Some(from) => self.slide_by(slider, bounds.get(), event.position.x, from),
                    None => self.slide(slider, bounds.get(), event.position.x),
                }
            } else {
                self.drop_slider();
            }
            return cx.notify();
        }
        if let Some(grab) = self.grab {
            if event.pressed_button == Some(MouseButton::Left) {
                self.drag_thumb(event.position.y - grab);
            } else {
                self.grab = None;
            }
            return cx.notify();
        }
        if self.scrubbing.is_some() {
            if event.pressed_button == Some(MouseButton::Left) {
                self.scrub(event.position.y);
            } else {
                self.scrubbing = None;
            }
            return cx.notify();
        }
        if self.panning.is_some() {
            if event.pressed_button == Some(MouseButton::Left) {
                self.pan_to(event.position.x);
            } else {
                self.drop_pan();
            }
            return cx.notify();
        }
        if let Some(sweep) = &mut self.sweeping {
            if event.pressed_button != Some(MouseButton::Left) {
                self.drop_sweep();
                return cx.notify();
            }
            // The farthest it got: back over the press is still a drag, not a click.
            sweep.moved = sweep.moved.max(f32::from(event.position.x - sweep.x).abs());
            sweep.alt = event.modifiers.alt;
            if let Some((at, _)) = self.detail.time_at(event.position.x) {
                sweep.to = at;
            }
            return cx.notify();
        }
        if let Some(mut shape) = self.shaping {
            if event.pressed_button != Some(MouseButton::Left) {
                return self.drop_edge(cx);
            }
            shape.moved |= f32::from(event.position.x - shape.x).abs() > 3.;
            self.shaping = Some(shape);
            // The lane sits flush over the detail, as wide, so the detail's scale is its.
            let (true, Some(recording), Some((at, seconds_per_pixel))) =
                (shape.moved, self.recording(), self.detail.time_at(event.position.x))
            else {
                return;
            };
            let at = match shape.pin {
                Some(origin) => {
                    let (_, from, to) = self.detail.0.get();
                    let delta = f32::from(event.position.x - shape.x) as f64 * seconds_per_pixel;
                    crate::regions::drag_pin(origin, delta, from, to)
                }
                None => at,
            };
            let at = if event.modifiers.alt { at } else { self.snap(at) };
            self.deleting_section = None;
            self.shaping = self.regions.move_edge(&recording, shape.i, shape.start, at).map(|i| Shaping { i, ..shape });
            return cx.notify();
        }
        let Some((edge, strip)) = &self.dragging else { return };
        if event.pressed_button != Some(MouseButton::Left) {
            return self.drop_edge(cx);
        }
        let Some((at, _)) = strip.time_at(event.position.x) else { return };
        // On the grid an edge snaps to beats; ⌥ drags it freely.
        let at = if event.modifiers.alt { at } else { self.snap(at) };
        let song = self.audio.duration;
        match edge {
            Edge::Start => self.audio.looping.move_start(at),
            Edge::End => self.audio.looping.move_end(at, song),
            Edge::Marker => {
                if let Some(recording) = self.recording() {
                    self.marks.insert(recording, at);
                }
            }
        }
        cx.notify();
    }

    /// Lets go of a dragged edge: a section's is saved; the loop's and the marker just
    /// stay where they landed, the playhead carrying on (o plays from them). A section's
    /// edge pressed without moving was a click on the section: a jump, or a loop.
    fn drop_edge(&mut self, cx: &mut Context<Self>) {
        if let Some(shape) = self.shaping.take() {
            match shape.moved {
                true => self.store_regions(),
                false => self.pick_region(shape.i, shape.double),
            }
            cx.notify();
        }
        if self.dragging.take().is_some() {
            cx.notify();
        }
    }

    /// An artist over its songs in the grouped list, or an album in an artist's, or what
    /// else the sort order starts with (a year, a genre); also pinned on top of the list.
    /// A click opens the artist's or the album's view, or highlights another group's
    /// first song.
    fn render_group_row(
        &self,
        ix: usize,
        name: &str,
        songs: usize,
        head: Head,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let (action, tip) = match head {
            Head::Album => (Some(Action::Album), "Only this album; right-click to play or queue it"),
            Head::Artist => (Some(Action::Artist), "Only this artist; right-click to play or queue them all"),
            Head::Other => (None, "Right-click to play or queue these songs"),
        };
        div()
            .id(("group-row", ix))
            .w_full()
            .h(px(ROW))
            .px_3()
            .flex()
            .items_end()
            .pb_1p5()
            .gap_3()
            .bg(rgb(t().bg))
            .cursor_pointer()
            .child(
                div()
                    .truncate()
                    .text_lg()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(t().text))
                    .child(name.to_string()),
            )
            .child(
                div()
                    .flex_none()
                    .pb(px(3.))
                    .font_family(MONO)
                    .text_xs()
                    .text_color(rgb(t().text_dim))
                    .child(if songs == 1 { "1 song".to_string() } else { format!("{songs} songs") }),
            )
            .slow_tooltip(self.tip(tip, action.as_slice()))
            .on_click(cx.listener(move |odeion, _, _, cx| {
                odeion.selected = ix + 1;
                match action {
                    Some(action) => odeion.act(action, cx),
                    None => cx.notify(),
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                opens_menu(
                    move || match head {
                        Head::Album => Menu::album_row(ix),
                        Head::Artist => Menu::artist(ix),
                        Head::Other => Menu::group(ix),
                    },
                    cx,
                ),
            )
            .into_any_element()
    }

    /// The grouped list's artist pinned on top, until the next one pushes it off.
    fn render_pinned(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if !self.grouped() || self.rows.is_empty() {
            return None;
        }
        let (content, _, offset) = self.list_extent()?;
        let row = content / self.rows.len() as f32;
        let kinds: Vec<Kind> = self
            .rows
            .iter()
            .map(|r| match r {
                Row::Header(_) | Row::Playlist(_) => Kind::Section,
                Row::Artist(..) | Row::Album(..) | Row::Group(..) => Kind::Artist,
                Row::Track(_) => Kind::Track,
            })
            .collect();
        let (head, push) = library::pinned(&kinds, -offset / row)?;
        let (name, songs, kind) = match &self.rows[head] {
            Row::Artist(name, songs) => (name, *songs, Head::Artist),
            Row::Album(name, songs) => (name, *songs, Head::Album),
            Row::Group(name, songs) => (name, *songs, Head::Other),
            _ => return None,
        };
        Some(
            div()
                .absolute()
                .top(-row * push)
                .left_0()
                .right(px(14.))
                .child(self.render_group_row(head, name, songs, kind, cx))
                .into_any_element(),
        )
    }

    fn row_shortcut(&mut self, ix: usize, practice: bool, cx: &mut Context<Self>) {
        self.selected = ix;
        self.queue_at = None;
        let Some(track) = self.selected_track() else { return };
        let current = self.now.as_ref().is_some_and(|n| n.path == track.path);
        match library::row_playback(current, practice) {
            library::RowPlayback::Start => self.play_selected(),
            library::RowPlayback::Toggle => self.perform(Action::Toggle),
            library::RowPlayback::Keep => {}
        }
        if practice {
            self.perform(Action::SetPractice(true));
        }
        cx.notify();
    }

    fn render_row(&self, ix: usize, compact: bool, cx: &mut Context<Self>) -> gpui::AnyElement {
        match &self.rows[ix] {
            Row::Header(label) => div()
                .h(px(ROW))
                .px_3()
                .flex()
                .items_end()
                .pb_2()
                .gap_2()
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rgb(t().text))
                .child(label.clone())
                .into_any_element(),
            Row::Artist(name, songs) => self.render_group_row(ix, name, *songs, Head::Artist, cx),
            Row::Album(name, songs) => self.render_group_row(ix, name, *songs, Head::Album, cx),
            Row::Group(name, songs) => self.render_group_row(ix, name, *songs, Head::Other, cx),
            Row::Playlist(i) => {
                let i = *i;
                let selected = ix == self.selected;
                let named = &self.playlists.all()[i];
                let songs = named.songs.iter().filter(|p| self.by_path.contains_key(*p)).count();
                div()
                    .id(("playlist-row", ix))
                    .w_full()
                    .h(px(ROW))
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_3()
                    .rounded_md()
                    .map(|d| selected_cues(d, selected))
                    .when(!selected, |d| d.hover(|d| d.bg(rgb(t().hover))))
                    .cursor_pointer()
                    .child(div().w(px(30.)).flex().justify_center().child(ui::icon("list-music", 16., t().text_dim)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .when(selected, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                            .text_color(rgb(t().text))
                            .child(named.name.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .font_family(MONO)
                            .text_xs()
                            .text_color(rgb(t().text_dim))
                            .child(if songs == 1 { "1 song".to_string() } else { format!("{songs} songs") }),
                    )
                    .on_click(cx.listener(move |odeion, _, _, cx| {
                        odeion.open_playlist(i);
                        cx.notify();
                    }))
                    .on_mouse_down(MouseButton::Right, opens_menu(move || Menu::playlist(i), cx))
                    .into_any_element()
            }
            Row::Track(i) => {
                let track = &self.tracks[*i];
                let selected = ix == self.selected;
                let playing = self.now.as_ref().is_some_and(|n| n.path == track.path);
                let button = if compact { 26. } else { 32. };
                let pause = playing && self.audio.playing();
                let favorite = self.favorites.contains(&track.path);
                // A backing track can't be a favourite: no star, no menu entry.
                let can_favorite = self.can_favorite(&track.path);
                let in_group = self.grouped();
                // The album view's header already names the album, and so does an album's
                // row over its songs in an artist's grouped view.
                let album = (self.album.is_none() && !(in_group && self.artist.is_some())).then(|| track.album.clone());
                let variations = self.variations.of(&track.path).len();
                let queued = self.queue.songs().contains(&track.path);
                let show_artist = !in_group && self.album.is_none() && self.artist.is_none();
                let in_playlist = self.playlist_view.is_some() && self.album.is_none() && self.artist.is_none();
                // In a playlist's view: moving and removing the song, shown like the
                // queue buttons on the highlighted row or under the pointer.
                let listed = |id: &'static str, icon: &'static str, what: &'static str, action: Action| {
                    div()
                        .id((id, ix))
                        .size(px(button))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_md()
                        .cursor_pointer()
                        .hover(|d| d.bg(rgb(t().hover)))
                        .when(!selected, |d| d.opacity(0.).group_hover("song-row", |s| s.opacity(1.)))
                        .child(ui::icon(icon, 16., t().text_dim))
                        .slow_tooltip(self.tip(what, &[action]))
                        .on_click(cx.listener(move |odeion, _, _, cx| {
                            cx.stop_propagation();
                            odeion.selected = ix;
                            odeion.act(action, cx);
                        }))
                };
                div()
                    .id(("row", ix))
                    .group("song-row")
                    .w_full()
                    .h(px(ROW))
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_3()
                    .rounded_md()
                    .map(|d| selected_cues(d, selected))
                    .when(!selected, |d| d.hover(|d| d.bg(rgb(t().hover))))
                    // A click highlights the song, a double-click plays it, as Enter does.
                    .on_click(cx.listener(move |odeion, e: &gpui::ClickEvent, _, cx| {
                        odeion.selected = ix;
                        // Exactly two: a third click would start it from the top again.
                        if e.click_count() == 2 {
                            odeion.play_selected();
                        }
                        cx.notify();
                    }))
                    // Right-click highlights the song and opens its menu.
                    .on_mouse_down(MouseButton::Right, {
                        let (album, artist) = (self.album.is_some(), self.artist.is_some());
                        let in_playlist = self.playlist_view.is_some() && !album && !artist;
                        cx.listener(move |odeion, e: &MouseDownEvent, _, cx| {
                            odeion.selected = ix;
                            let favorite = can_favorite.then_some(favorite);
                            odeion.menu = Some((Menu::song(ix, favorite, album, artist, in_playlist), e.position));
                            cx.notify();
                        })
                    })
                    // Files dropped on a song become a variation of it.
                    .drag_over::<ExternalPaths>(|style, _, _, _| style.bg(rgb(t().accent_soft)).border_color(rgb(t().focus)))
                    .on_drop({
                        let song = track.path.clone();
                        cx.listener(move |odeion, dropped: &ExternalPaths, _, cx| {
                            odeion.add_variation(song.clone(), dropped.paths().to_vec());
                            cx.notify();
                        })
                    })
                    // Every song drags onto a playlist in the sidebar, which adds it.
                    .on_drag(DraggedSong { song: track.path.clone(), row: ix }, {
                        let title = gpui::SharedString::from(track.title.clone());
                        move |_, at, _, cx| {
                            let title = title.clone();
                            cx.new(|_| SongGhost { title, at })
                        }
                    })
                    // In a playlist's view a song also drags to another place: the row
                    // under the pointer shows a line on the side it lands, and a drop
                    // puts it in that row's place (`Playlists::place`). Only in the
                    // playlist's own order: in a sorted view the line wouldn't say where
                    // it lands.
                    .when(in_playlist && self.playlist_sort.is_none(), |d| {
                        d.drag_over::<DraggedSong>(move |style, dragged, _, _| {
                            let line = rgb(t().focus);
                            match dragged.row.cmp(&ix) {
                                std::cmp::Ordering::Less => style.border_b_2().border_color(line),
                                std::cmp::Ordering::Greater => style.border_t_2().border_color(line),
                                std::cmp::Ordering::Equal => style,
                            }
                        })
                        .on_drop({
                            let onto = track.path.clone();
                            cx.listener(move |odeion, dragged: &DraggedSong, _, cx| {
                                odeion.drop_song(&dragged.song, &onto);
                                cx.notify();
                            })
                        })
                    })
                    // Album numbers and missing covers get the same playback target.
                    .child(
                        div()
                            .id(("artwork", ix))
                            .relative()
                            .size(px(40.))
                            .flex_none()
                            .when(in_group, |d| d.ml_4())
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .when(self.album.is_some(), |d| {
                                d.font_family(MONO).text_sm().text_color(rgb(t().text_dim))
                                    .children(track.number.map(|n| n.to_string()))
                            })
                            .when(self.album.is_none(), |d| d.child(cover(track.cover.clone(), 40.)))
                            .child(
                                div()
                                    .absolute()
                                    .size_full()
                                    .rounded_md()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(tint(t().accent_fill, 230))
                                    .when(!playing && !selected, |d| d.opacity(0.).group_hover("song-row", |s| s.opacity(1.)))
                                    .child(ui::icon(if pause { "pause" } else { "play" }, 20., t().on_accent)),
                            )
                            .slow_tooltip(self.tip(if pause { "Pause" } else { "Play" }, &[if playing { Action::Toggle } else { Action::Play }]))
                            .on_click(cx.listener(move |odeion, e: &gpui::ClickEvent, _, cx| {
                                cx.stop_propagation();
                                if e.click_count() == 1 {
                                    odeion.row_shortcut(ix, false, cx);
                                }
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .line_height(relative(1.3))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(rgb(if playing { t().accent_text } else { t().text }))
                                            .child(track.title.clone()),
                                    )
                                    .children((variations > 0).then(|| {
                                        div().flex_none().font_family(MONO).text_xs().text_color(rgb(t().text_dim))
                                            .child(format!("+{variations}"))
                                    })),
                            )
                            .when(show_artist, |d| d.child(
                                div().flex().min_w_0().child(
                                    div()
                                        .id(("artist", ix))
                                        .truncate()
                                        .text_sm()
                                        .text_color(rgb(t().text_dim))
                                        .cursor_pointer()
                                        .hover(|d| d.text_color(rgb(t().accent_text)).underline())
                                        .slow_tooltip(self.tip("Only this artist", &[Action::Artist]))
                                        .on_click(cx.listener(move |odeion, _, _, cx| {
                                            cx.stop_propagation();
                                            odeion.selected = ix;
                                            odeion.act(Action::Artist, cx);
                                        }))
                                        .child(track.artist.clone()),
                                ),
                            )),
                    )
                    // The album name opens the album view, as ⌘A does.
                    .children(album.map(|album| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .child(
                                div()
                                    .id(("album", ix))
                                    .truncate()
                                    .text_sm()
                                    .text_color(rgb(t().text_dim))
                                    .cursor_pointer()
                                    .hover(|d| d.text_color(rgb(t().accent_text)).underline())
                                    .slow_tooltip(self.tip("Only this album", &[Action::Album]))
                                    .on_click(cx.listener(move |odeion, _, _, cx| {
                                        cx.stop_propagation();
                                        odeion.selected = ix;
                                        odeion.act(Action::Album, cx);
                                    }))
                                    .child(album),
                            )
                    }))
                    .child(
                        div()
                            .id(("practice-song", ix))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_1()
                            .h(px(38.))
                            .w(px(if in_playlist || compact { 36. } else { 96. }))
                            .rounded_md()
                            .cursor_pointer()
                            .text_sm()
                            .text_color(rgb(t().accent_text))
                            .hover(|d| d.bg(rgb(t().accent_soft)))
                            .when(!playing && !selected, |d| d.opacity(0.).group_hover("song-row", |s| s.opacity(1.)))
                            .child(ui::icon("audio-waveform", 16., t().accent))
                            .when(!in_playlist && !compact, |d| d.child("Practice"))
                            .slow_tooltip(self.tip(if playing { "Open Practice" } else { "Play and open Practice" }, &[]))
                            .on_click(cx.listener(move |odeion, _, _, cx| {
                                cx.stop_propagation();
                                odeion.row_shortcut(ix, true, cx);
                            })),
                    )
                    .child(
                        div()
                            .w(px(52.))
                            .flex_none()
                            .flex()
                            .justify_end()
                            .font_family(MONO)
                            .text_sm()
                            .text_color(rgb(t().text_dim))
                            .children(track.seconds.map(|s| ui::clock(Duration::from_secs(s)))),
                    )
                    // A fixed width, so the columns line up with or without icons.
                    .child(
                        div()
                            .w(px((button + 4.) * if in_playlist { 6. } else { 3. } - 4.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap_1()
                            // Songs move only in the playlist's own order, not a sorted one.
                            .when(in_playlist && self.playlist_sort.is_none(), |d| {
                                d.child(listed("playlist-up", "chevron-up", "Move up", Action::PlaylistMove(true)))
                                    .child(listed("playlist-down", "chevron-down", "Move down", Action::PlaylistMove(false)))
                            })
                            .when(in_playlist, |d| {
                                d.child(listed("playlist-remove", "x", "Remove from the playlist", Action::PlaylistRemove))
                            })
                            // Queue and favourite stay visible while browsing.
                            .child(
                                div()
                                    .id(("queue", ix))
                                    .size(px(button))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .hover(|d| d.bg(rgb(t().hover)))
                                    .child(ui::icon("list-plus", 16., if queued { t().accent } else { t().text_dim }))
                                    .slow_tooltip(self.tip(if queued { "Queued" } else { "Queue it" }, &[Action::Queue(false)]))
                                    .on_click(cx.listener(move |odeion, _, _, cx| {
                                        cx.stop_propagation();
                                        odeion.selected = ix;
                                        odeion.act(Action::Queue(false), cx);
                                    })),
                            )
                            // Queue next, at the top of the queue: as the queue button,
                            // shown on the highlighted row or under the pointer.
                            .child(
                                div()
                                    .id(("queue-next", ix))
                                    .size(px(button))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .hover(|d| d.bg(rgb(t().hover)))
                                    .when(!selected, |d| d.opacity(0.).group_hover("song-row", |s| s.opacity(1.)))
                                    .child(ui::icon("arrow-up-to-line", 14., t().text_dim))
                                    .slow_tooltip(self.tip("Queue it next", &[Action::Queue(true)]))
                                    .on_click(cx.listener(move |odeion, _, _, cx| {
                                        cx.stop_propagation();
                                        odeion.selected = ix;
                                        odeion.act(Action::Queue(true), cx);
                                    })),
                            )
                            // Reserve the same space on backing tracks, which have no star.
                            .when(!can_favorite, |d| d.child(div().size(px(button)).flex_none()))
                            .when(can_favorite, |d| d.child(
                                div()
                                    .id(("star", ix))
                                    .size(px(button))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .hover(|d| d.bg(rgb(t().hover)))
                                    .child(ui::icon(
                                        "star",
                                        16.,
                                        if favorite { t().accent } else { t().text_dim },
                                    ))
                                    .slow_tooltip(self.tip(
                                        if favorite { "Not a favourite" } else { "Favourite" },
                                        &[Action::Favorite],
                                    ))
                                    .on_click(cx.listener(move |odeion, _, _, cx| {
                                        cx.stop_propagation();
                                        odeion.selected = ix;
                                        odeion.act(Action::Favorite, cx);
                                    })),
                            )),
                    )
                    .into_any_element()
            }
        }
    }

    fn render_search(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let scope = self.scope().filter(|_| !self.practice);
        // The library's songs: the backing tracks aren't part of it.
        let songs = format!("{} songs", ui::count(self.tracks.iter().filter(|t| !self.is_backing(&t.path)).count()));
        let read = self.tags_total.saturating_sub(self.tags_left);
        let status = if self.scanning.is_some() {
            "looking for music…".to_string()
        } else if self.tagging.is_some() {
            format!("reading tags {} / {}", ui::count(read), ui::count(self.tags_total))
        } else if let Some((note, _)) = &self.scan_note {
            format!("{songs}, {note}")
        } else {
            songs
        };
        let progress = (self.tagging.is_some() && self.tags_total > 0)
            .then(|| read as f32 / self.tags_total as f32);
        let search = div()
            .id("search")
            .flex_1()
            .min_w_0()
            .relative()
            .flex()
            .items_center()
            .gap_3()
            .h(px(48.))
            .px_4()
            .rounded_lg()
            .bg(rgb(t().surface))
            .cursor_text()
            .when(self.searching, |d| d.border_1().border_color(rgb(t().focus)))
            .when(!self.searching, |d| d.slow_tooltip(self.tip("Search", &[Action::Find, Action::Search])))
            // Typing goes to the search in the library, so a click there leaves practice.
            .on_click(cx.listener(|odeion, _, _, cx| {
                (odeion.practice, odeion.searching, odeion.scales_open) = (false, true, false);
                cx.notify();
            }))
            .child(ui::icon("search", 16., if self.searching { t().accent } else { t().text_dim }))
            // Inside an album, artist or playlist the search finds only there; × or ⌫ on
            // an empty search widens it to everything.
            .children(scope.clone().map(|name| {
                div()
                    .id("search-scope")
                    .flex_none()
                    .max_w(px(220.))
                    .flex()
                    .items_center()
                    .gap_1()
                    .pl_2()
                    .rounded_md()
                    .bg(rgb(t().raised))
                    .text_sm()
                    .text_color(rgb(t().text_dim))
                    .child(div().truncate().child(format!("in {name}")))
                    .child(
                        div()
                            .id("search-everything")
                            .size(px(HIT))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_sm()
                            .cursor_pointer()
                            .hover(|d| d.bg(rgb(t().hover)))
                            .child(ui::icon("x", 12., t().text_dim))
                            .slow_tooltip(self.tip("Search everything", &[]))
                            .on_click(cx.listener(|odeion, _, _, cx| {
                                cx.stop_propagation();
                                odeion.widen_search();
                                cx.notify();
                            })),
                    )
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .font_family(MONO)
                    .text_color(rgb(t().text))
                    .child(self.query.clone())
                    .when(self.searching, |d| {
                        d.child(div().ml(px(1.)).w(px(2.)).h(px(20.)).bg(rgb(t().accent)))
                    })
                    .when(self.query.is_empty(), |d| {
                        d.child(
                            div()
                                .when(self.searching, |d| d.ml_2())
                                .font_family(UI)
                                .text_color(rgb(t().text_dim))
                                .child(match (self.searching, scope.is_some()) {
                                    (true, true) => "type to find a song here".to_string(),
                                    (true, false) => "type to find a song or playlist".to_string(),
                                    (false, _) if self.vim() => {
                                        let keys = keys::keys_for(Action::Search, keys::Mode::Library, Keyboard::Vim);
                                        format!("{} to search", keys.join(" "))
                                    }
                                    (false, _) => match self.first_key(Action::Find, keys::Mode::Library) {
                                        Some(key) => format!("type or {key} to search"),
                                        None => "type to search".to_string(),
                                    },
                                }),
                        )
                    }),
            )
            // Clears what's typed; in an album, artist or playlist it stays there, as Esc does.
            .when(!self.query.is_empty(), |d| d.child(self.tool("search-clear", "x", "Clear the search", Action::Clear, false, cx)))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(rgb(t().text_dim))
                    .child(status),
            )
            // How far the tags are read: a thin line along the bottom, inside the corners.
            .children(progress.map(|done| {
                div()
                    .absolute()
                    .bottom_0()
                    .left(px(12.))
                    .right(px(12.))
                    .h(px(2.))
                    .child(div().h_full().w(relative(done)).rounded_full().bg(rgb(t().accent)))
            }));
        div().flex().items_center().gap_2().flex_none().child(search).child(
            self.tool("library-shuffle", "shuffle", "Shuffle", Action::Shuffle, self.shuffle, cx)
                .w_auto()
                .h(px(44.))
                .px_3()
                .gap_2()
                .text_sm()
                .text_color(rgb(if self.shuffle { t().accent_text } else { t().text }))
                .child("Shuffle"),
        )
    }

    fn render_now(&self, width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let position = self.audio.position();
        let duration = self.audio.duration;
        let fraction = |d: Duration| match duration {
            Some(total) if !total.is_zero() => (d.as_secs_f32() / total.as_secs_f32()).min(1.),
            _ => 0.,
        };
        let looping = self.audio.looping;
        let (title, artist) = match &self.now {
            Some(t) => (t.title.clone(), format!("{}, {}", t.artist, t.album)),
            None => {
                let library = keys::Mode::Library;
                let steps = empty::first_steps(
                    self.first_key(Action::Play, library),
                    self.first_key(Action::Practice, library),
                    self.first_key(Action::Help, library),
                );
                ("Nothing playing".to_string(), steps)
            }
        };
        let bar = self.bar.clone();
        let playing = self.audio.playing();
        let play_action = if self.now.is_some() { Action::Toggle } else { Action::Play };
        let recording = self.current_variation().map_or("Original song", |v| v.label.as_str());
        let recording = match self.speed.pitch() {
            0 => recording.to_owned(),
            cents => format!("{recording} · {}", crate::speed::pitch_label(cents)),
        };
        let restart = match (self.marker(), looping.start) {
            (Some(_), _) => "Play from the marker",
            (_, Some(_)) => "Play from the loop start",
            _ => "Play from the beginning",
        };
        let loop_label = match (looping.start, looping.end) {
            (_, Some(end)) => format!(
                "loop {} to {}{}",
                ui::clock(looping.start.unwrap_or_default()),
                ui::clock(end),
                if looping.off { ", off" } else { "" }
            ),
            (Some(start), None) => format!("loop from {}", ui::clock(start)),
            (None, None) => String::new(),
        };

        let progress = div()
            .id("progress")
            .slower_tooltip(self.tip("Click to jump, drag a loop edge or the marker", &[]))
            .children(duration.map(|d| edge_grips(looping, self.marker(), Duration::ZERO, d, false)).into_iter().flatten())
            .relative()
            .h(px(32.))
            .flex()
            .items_center()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, {
                let bar = self.bar.clone();
                cx.listener(move |odeion, e, _, cx| odeion.strip_down(&bar, e, cx))
            })
            .on_mouse_down(MouseButton::Right, {
                let bar = self.bar.clone();
                cx.listener(move |odeion, e, _, cx| {
                    // Not also the card's menu around it.
                    cx.stop_propagation();
                    odeion.strip_menu(&bar, e, cx)
                })
            })
            .child(
                canvas(
                    move |bounds, _, _| bar.set(bounds, Duration::ZERO, duration.unwrap_or_default()),
                    |_, _, _, _| {},
                )
                    .absolute()
                    .size_full(),
            )
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(4.))
                    .rounded_full()
                    .bg(rgb(t().track))
                    // Played first, the loop over it: drawn the other way round, the
                    // played gold hid the loop region and only its start showed.
                    .child(
                        div()
                            .absolute()
                            .h_full()
                            .rounded_full()
                            .bg(rgb(t().accent))
                            .w(relative(fraction(position))),
                    )
                    .children(looping.end.map(|end| {
                        let start = fraction(looping.start.unwrap_or_default());
                        div()
                            .absolute()
                            .top(px(-2.))
                            .h(px(8.))
                            .left(relative(start))
                            .w(relative(fraction(end) - start))
                            .rounded_sm()
                            .bg(rgb(t().loops))
                            .opacity(if looping.off { 0.15 } else { 0.45 })
                    }))
                    .when(duration.is_some(), |d| d.child(
                        div().absolute().left(relative(fraction(position))).ml(px(-5.)).top(px(-3.))
                            .size(px(10.)).rounded_full().bg(rgb(t().accent_fill)),
                    ))
                    // The marker, where o plays from: a line with a small flag.
                    .children(self.marker().into_iter().flat_map(|m| {
                        let at = || div().absolute().top(px(-5.)).left(relative(fraction(m))).bg(rgb(t().marker));
                        [at().w(px(2.)).h(px(14.)), at().ml(px(2.)).w(px(5.)).h(px(4.))]
                    }))
                    .children([looping.start, looping.end].into_iter().flatten().map(|edge| {
                        div()
                            .absolute()
                            .top(px(-4.))
                            .left(relative(fraction(edge)))
                            .w(px(2.))
                            .h(px(12.))
                            .bg(rgb(t().loops))
                            .opacity(if looping.off { 0.5 } else { 1.0 })
                    })),
            );

        // A backing track can't be a favourite (`None`).
        let favorite = self.now.as_ref().map(|n| self.can_favorite(&n.path).then(|| self.favorites.contains(&n.path)));
        let (favorite, marker) = (favorite.flatten(), self.marker().is_some());
        // Equal flexible wings keep Play at the window centre even with long tags.
        let wing = || div().flex_1().min_w_0().flex().items_center().gap_2().overflow_hidden();
        let compact = width < 800.;
        let side = |id, icon, label, tip, action, lit, cx: &mut Context<Self>| {
            self.big(id, icon, label, tip, action, lit, cx)
                .flex_col().gap_1().px_0().w(px(if compact { 68. } else { 92. })).h(px(58.))
        };
        let transport = div().flex().flex_none().items_center().gap_2()
            .child(side("restart", "rotate-ccw", "Restart", restart, Action::FromLoopStart, false, cx))
            .child(
                div().id("toggle").size(px(68.)).flex_none().rounded_full()
                    .flex().items_center().justify_center().cursor_pointer()
                    .bg(rgb(t().accent_fill))
                    .hover(|d| d.shadow_md())
                    .active(|d| d.opacity(0.8))
                    .child(ui::icon(if playing { "pause-solid" } else { "play-solid" }, 32., t().on_accent))
                    .slow_tooltip(self.tip(if playing { "Pause" } else { "Play" }, &[play_action]))
                    .on_click(cx.listener(move |odeion, _, _, cx| odeion.act(play_action, cx))),
            )
            .child(side("loop", "repeat", if looping.looping() { "Loop on" } else { "Loop off" },
                "Loop on or off, keeping its edges", Action::LoopSwitch, looping.looping(), cx));
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_1()
            .px_4()
            .py_2()
            .rounded_lg()
            .bg(rgb(t().surface))
            // Right-click: the playing song's menu, with its loop and marker.
            .when(self.now.is_some(), |d| {
                d.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |odeion, e: &MouseDownEvent, _, cx| {
                        let menu = Menu::playing(favorite, looping.active(), looping.looping(), marker);
                        odeion.menu = Some((menu, e.position));
                        cx.notify();
                    }),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(72.))
                    .child(wing()
                        .when(!compact, |d| d.child(cover(self.now.as_ref().and_then(|t| t.cover.clone()), 60.)))
                        .child(div().flex_1().min_w_0().flex().flex_col()
                            .child(div().truncate().text_lg().font_weight(gpui::FontWeight::MEDIUM).child(title))
                            .child(self.now_subtitle(artist, cx))
                            .when(self.now.is_some(), |d| d.child(div().truncate().text_xs().text_color(rgb(t().text_dim)).child(recording)))))
                    .child(transport)
                    .child(wing().justify_end()
                        .child(self.speed_control(width < 680., cx))
                        .when(width >= 760., |d| d.child(self.tool("trainer", "trending-up",
                            "Speed trainer · right-click for settings", Action::Trainer, self.training.is_some(), cx)
                            .size(px(42.))
                            .when(width >= 920., |d| d.w_auto().px_2().gap_2().text_sm().child("Trainer"))
                            .on_mouse_down(MouseButton::Right, opens_menu(Menu::speed, cx))))),
            )
            .child(div().flex().items_center().gap_2().font_family(MONO).text_xs().text_color(rgb(t().text_dim))
                .child(self.tool("previous", "skip-back", "Previous song", Action::Previous, false, cx))
                .child(self.tool("next", "skip-forward", "Next song", Action::Next, false, cx))
                .child(self.tool("shuffle", "shuffle", "Shuffle", Action::Shuffle, self.shuffle, cx))
                .child(if self.audio.loading() { "opening…".into() } else { ui::clock(position) })
                .child(progress.flex_1())
                .child(duration.map_or_else(|| "–".to_string(), ui::clock))
                .child(self.volume_slider(cx)))
            .child(div().flex().items_center().gap_2().text_xs().text_color(rgb(t().text_dim))
                .child(self.tool("add-to-playlist", "list-music",
                    if self.practice || self.scales_open { "Add the playing song to a playlist" } else { "Add the highlighted song to a playlist" },
                    Action::AddToPlaylist, false, cx))
                .when(width < 760., |d| d.child(self.tool("trainer-compact", "trending-up", "Speed trainer", Action::Trainer, self.training.is_some(), cx)))
                .child(div().flex_1().min_w_0().flex().items_center().gap_1()
                    .when_some(self.message.as_ref(), |d, (text, error)| {
                        d.text_color(rgb(if *error { t().danger } else { t().accent_text }))
                            .when(*error, |d| d.child(ui::icon("circle-alert", 12., t().danger)))
                            .child(div().id("player-message").truncate().child(text.clone())
                                .slow_tooltip(self.tip(text.clone(), &[])))
                    }))
                .child(div().font_family(MONO).text_color(rgb(if looping.looping() { t().loop_text } else { t().text_dim })).child(loop_label))
                .child(self.tool("loop-start", "loop-start", "Loop starts here", Action::LoopStart, false, cx))
                .child(self.tool("loop-end", "loop-end", "Loop ends here", Action::LoopEnd, false, cx)))

    }
}

/// What a key types into a search or a name: its character, or for ⌘V the clipboard's
/// text as one line.
fn typed(k: &gpui::Keystroke, press: keys::Press, cx: &gpui::App) -> Option<String> {
    if keys::pastes(press) {
        let text = cx.read_from_clipboard().and_then(|c| c.text()).map(|t| keys::one_line(&t));
        return text.filter(|t| !t.is_empty());
    }
    k.key_char.clone().filter(|_| !press.cmd && !press.ctrl)
}

/// A right-click listener opening the menu `make` builds at the pointer, and not also
/// a menu of what it sits on.
fn opens_menu(
    make: impl Fn() -> Menu + 'static,
    cx: &mut Context<Odeion>,
) -> impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static {
    cx.listener(move |odeion, e: &MouseDownEvent, _, cx| {
        cx.stop_propagation();
        odeion.menu = Some((make(), e.position));
        cx.notify();
    })
}

/// A rounded group of tools that belong together.
fn pill() -> Div {
    div().flex().items_center().gap(px(2.)).p(px(3.)).rounded_lg().bg(rgb(t().raised))
}

/// A cover thumbnail, or a quiet placeholder.
fn cover(path: Option<PathBuf>, size: f32) -> gpui::AnyElement {
    let placeholder = move || {
        div()
            .size(px(size))
            .flex_none()
            .rounded_md()
            .bg(rgb(t().raised))
            .flex()
            .items_center()
            .justify_center()
            .child(ui::icon("music", size * 0.4, t().text_disabled))
            .into_any_element()
    };
    match path {
        Some(path) => img(path)
            .size(px(size))
            .flex_none()
            .rounded_md()
            .object_fit(ObjectFit::Cover)
            .with_fallback(placeholder)
            .into_any_element(),
        None => placeholder(),
    }
}

impl Odeion {
    fn mouse_topic(topic: &crate::guide::Topic) -> Div {
        let t = t();
        let text = div().flex_1().min_w_0().flex().flex_col().gap_1()
            .child(div().text_color(rgb(t.text)).font_weight(gpui::FontWeight::MEDIUM).child(topic.title))
            .children(topic.steps.iter().map(|&step| div().text_sm().text_color(rgb(t.text_dim)).child(step)));
        div().flex().flex_none().gap_3().py_2()
            .child(div().size(px(34.)).flex_none().rounded_lg().bg(rgb(t.accent_soft))
                .flex().items_center().justify_center().child(ui::icon(topic.icon, 19., t.accent_text)))
            .child(text.when(topic.pin_example, |d| {
                let pin = |name, edge| div().flex().flex_col().items_center().gap_1()
                    .child(div().w(px(25.)).h(px(21.)).rounded_sm().border_1().border_color(rgb(t.section))
                        .bg(rgb(t.surface)).text_sm().text_color(rgb(t.text)).flex().items_center().justify_center().child(name))
                    .child(div().font_family(MONO).text_xs().text_color(rgb(t.loop_text)).child(edge));
                d.child(div().mt_2().px_3().py_2().rounded_md().bg(tint(t.loops, 0x16))
                    .border_l_2().border_r_2().border_color(rgb(t.loops))
                    .flex().items_center().justify_between()
                    .child(pin("C", "A · start"))
                    .child(pin("D", ""))
                    .child(pin("E", ""))
                    .child(pin("F", ""))
                    .child(pin("G", "B · end")))
            }))
    }

    /// The ⌘? sheet: every key, over a dimmed window. Esc, ⌘? or a click closes it.
    fn render_help(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let keyboard = self.settings.keyboard;
        let query = self.help_query.as_str();
        let group = |keys::Group { title, lines, .. }: &keys::Group| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .pb_1()
                        .font_family(MONO)
                        .text_xs()
                        .text_color(rgb(t().text_dim))
                        .child(title.to_string()),
                )
                // Lines with no keys on this keyboard go; so do lines the typed words
                // don't find.
                .children(lines.iter().filter(|&&l| keys::found(title, l, keyboard, query)).filter_map(|&line| {
                    let caps: Vec<&str> = keys::caps(line, keyboard).map(keys::shown).collect();
                    (!caps.is_empty()).then_some((caps, line.3))
                }).map(|(caps, what)| {
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .w(px(190.))
                                .flex_none()
                                .flex()
                                .gap_1()
                                .font_family(MONO)
                                .text_sm()
                                .text_color(rgb(t().accent_text))
                                .children(caps.into_iter().map(|cap| {
                                    div()
                                        .px_1p5()
                                        .rounded_sm()
                                        .bg(rgb(t().raised))
                                        .border_1()
                                        .border_color(rgb(t().border))
                                        .child(cap.to_string())
                                })),
                        )
                        .child(div().text_sm().text_color(rgb(t().text)).child(what.to_string()))
                }))
        };
        // Each group goes to the shorter column, so the two stay even as groups grow.
        let (mut left, mut right) = (Vec::new(), Vec::new());
        let shown = |g: &keys::Group| {
            let has_keys = |&l: &keys::Line| keys::caps(l, keyboard).next().is_some();
            g.lines.iter().filter(|&&l| has_keys(&l) && keys::found(g.title, l, keyboard, query)).count()
        };
        let lines = |col: &Vec<&keys::Group>| col.iter().map(|g| shown(g) + 2).sum::<usize>();
        for g in keys::sheet(self.mode()).filter(|g| shown(g) > 0) {
            if lines(&left) <= lines(&right) { left.push(g) } else { right.push(g) }
        }
        let topics: Vec<_> = crate::guide::topics(query).collect();
        let mouse = self.mouse_guide || (!query.is_empty() && left.is_empty() && !topics.is_empty());
        let tab = |id: &'static str, icon, label: &'static str, guide: bool, cx: &mut Context<Self>| {
            let active = guide == mouse;
            let color = if active { t().accent_text } else { t().text_dim };
            div().id(id).flex().items_center().gap_2().px_3().py_1().rounded_md()
                .text_sm().text_color(rgb(color)).cursor_pointer()
                .when(active, |d| d.bg(rgb(t().accent_soft)))
                .when(!active, |d| d.hover(|d| d.bg(rgb(t().hover))))
                .child(ui::icon(icon, 16., color)).child(label)
                .on_click(cx.listener(move |o, _, _, cx| {
                    cx.stop_propagation();
                    o.mouse_guide = guide;
                    o.help_query.clear();
                    cx.notify();
                }))
        };
        overlay("help")
            .on_click(cx.listener(|odeion, _, _, cx| {
                odeion.help = false;
                odeion.help_query.clear();
                cx.notify();
            }))
            .child(
                div()
                    .id("keys-sheet")
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .when(mouse, |d| d.w(px(720.)).max_w(relative(0.96)))
                    .max_h(relative(0.94))
                    .flex()
                    .flex_col()
                    .gap_4()
                    .p_5()
                    .rounded_lg()
                    .bg(rgb(t().surface))
                    .border_1()
                    .border_color(rgb(t().border))
                    // Keep both tabs and the search field above the scrolling results.
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_4()
                            .flex_none()
                            .child(tab("key-tab", "keyboard", match self.mode() {
                                keys::Mode::Library => "Library keys",
                                keys::Mode::Search => "Search keys",
                                keys::Mode::Practice => "Practice keys",
                                keys::Mode::Queue => "Queue keys",
                                keys::Mode::Scales => "Scales keys",
                            }, false, cx))
                            .child(tab("mouse-tab", "mouse", "Mouse guide", true, cx))
                            .child(
                                div()
                                    .flex_1()
                                    .px_2()
                                    .py_0p5()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .rounded_md()
                                    .bg(rgb(t().raised))
                                    .text_sm()
                                    .child(ui::icon("search", 13., t().text_dim))
                                    .child(if query.is_empty() {
                                        div().text_color(rgb(t().text_dim)).child("type to search help")
                                    } else {
                                        div().text_color(rgb(t().text)).child(query.to_string())
                                    }),
                            )
                            .child(self.button("help-close", "x", "Close", &[Action::Help], false, cx, |odeion, _, _| {
                                odeion.help = false;
                                odeion.help_query.clear();
                            })),
                    )
                    .child(
                        div()
                            .id(if mouse { "guide-results" } else { "shortcut-results" })
                            .min_h_0()
                            .overflow_y_scroll()
                            .when(if mouse { topics.is_empty() } else { left.is_empty() }, |d| {
                                d.child(div().text_sm().text_color(rgb(t().text_dim)).child("No matches"))
                            })
                            .when(mouse, |d| d.child(div().flex().flex_col().children(topics.into_iter().map(Self::mouse_topic))))
                            .when(!mouse, |d| d.child(
                                div()
                                    .flex()
                                    .gap_6()
                                    .child(div().flex().flex_col().gap_5().children(left.into_iter().map(group)))
                                    .child(div().flex().flex_col().gap_5().children(right.into_iter().map(group))),
                            ))
                    )
            )
    }

    /// The right-click menu at the pointer, over a clear layer that closes it on a click
    /// anywhere else (that click does nothing more). Each entry shows its keys.
    fn render_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let t = t();
        let (menu, at) = self.menu.as_ref()?;
        let close = |odeion: &mut Odeion, _: &MouseDownEvent, _: &mut Window, cx: &mut Context<Odeion>| {
            odeion.menu = None;
            cx.notify();
        };
        let entries = menu.entries.iter().enumerate().map(|(i, &(label, action))| {
            let lit = i == menu.row;
            // A thin line above an entry that starts a group.
            let line = menu.breaks.contains(&i).then(|| div().my_1().mx_2().h(px(1.)).bg(rgb(t.border)));
            let entry = div()
                .id(("menu-entry", i))
                .h(px(28.))
                .px_2()
                .flex()
                .items_center()
                .gap_4()
                .rounded_md()
                .cursor_pointer()
                .map(|d| selected_cues(d, lit))
                .text_sm()
                .text_color(rgb(t.text))
                .child(div().flex_1().child(label))
                .child(
                    div()
                        .font_family(MONO)
                        .text_xs()
                        .text_color(rgb(t.text_dim))
                        .child(keys::keys_for(action, self.mode(), self.settings.keyboard).join(" ")),
                )
                .on_hover(cx.listener(move |odeion, hovered: &bool, _, cx| {
                    if let Some((menu, _)) = odeion.menu.as_mut().filter(|_| *hovered) {
                        menu.row = i;
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |odeion, _, _, cx| odeion.choose(action, cx)));
            div().flex().flex_col().children(line).child(entry)
        });
        Some(deferred(
            div()
                .id("menu-layer")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(close))
                .on_mouse_down(MouseButton::Right, cx.listener(close))
                .child(
                    anchored().position(*at).snap_to_window_with_margin(px(8.)).child(
                        div()
                            .id("menu")
                            .occlude()
                            .min_w(px(220.))
                            .p_1()
                            .flex()
                            .flex_col()
                            .rounded_lg()
                            .bg(rgb(t.surface))
                            .border_1()
                            .border_color(rgb(t.border))
                            .font_family(UI)
                            // A press inside the menu is not a press outside it.
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                            .children(entries),
                    ),
                ),
        ))
    }

    /// The practice view: the whole song as a loudness contour with the shown stretch
    /// boxed, and below it that stretch in detail, the loop on it. Both take clicks and
    /// drags like the progress bar.
    fn render_practice(&self, at: Duration, width: f32, height: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let t = t();
        let looping = self.audio.looping;
        let wave = self
            .wave
            .as_ref()
            .filter(|(p, _)| self.audio.files.first() == Some(p))
            .map(|(_, w)| w.clone());
        let song = self.audio.duration.or(wave.as_ref().map(|w| w.length()));
        let detail_dragged = self.sweeping.is_some()
            || self.shaping.is_some()
            || self.dragging.as_ref().is_some_and(|(_, strip)| Rc::ptr_eq(&strip.0, &self.detail.0));
        // A loop being drawn shows as the loop until it's let go.
        let looping = self.sweeping.and_then(|s| self.swept(s)).unwrap_or(looping);
        // While an edge is dragged or a loop drawn here, the view holds still so it stays
        // under the pointer.
        let (from, to) = match song {
            _ if detail_dragged => {
                let (_, from, to) = self.detail.0.get();
                (from, to)
            }
            Some(song) => self.waveform.bounds(at, looping, song),
            None => (Duration::ZERO, Duration::ZERO),
        };
        let status = empty::waveform(
            wave.is_some(),
            self.wave_error.as_deref().map(scan::plain).as_deref(),
            self.now.is_some(),
            self.first_key(Action::Practice, keys::Mode::Practice),
            self.first_key(Action::Play, keys::Mode::Library),
        );
        let beats = self.beats_now();
        // Queue focus temporarily borrows the Library sidebar for its keyboard cursor.
        let sidebar = if self.queue_at.is_some() {
            260.
        } else if !self.sidebar {
            48.
        } else if width < 960. {
            190.
        } else {
            216.
        };
        let current = self.region_in_play();
        let title = self.recording().and_then(|r| self.regions.of(&r).get(current?).map(|s| s.name.clone()))
            .unwrap_or_else(|| if looping.active() { "Loop" } else { "Practice" }.to_string());
        let mut about = Vec::new();
        if let (Some(end), Some(b)) = (looping.end, beats.as_ref()) {
            let start = looping.start.unwrap_or_default();
            let count = b.times.iter().filter(|&&x| x >= start && x < end).count();
            if count > 0 {
                about.push(format!("{count} beats"));
            }
        }
        if let Some(bpm) = beats.as_ref().and_then(|b| b.tempo_at(at)) {
            about.push(format!("{bpm:.0} BPM"));
        } else if self.grid && beats.is_none() && song.is_some() {
            about.push("Finding beats…".into());
        }
        if self.current_variation().is_some_and(|v| v.offset.is_none()) {
            about.push("Own timeline".into());
        }
        about.push(format!("{:.1} s shown", (to - from).as_secs_f64()));
        let toolbar = self.practice_toolbar(title, about.join(" · "), width - sidebar - 48., cx);
        // Both strips fill the column. Use this frame's width even on the first
        // draw, before GPUI has reported the strips' bounds.
        let lane_width = (width - sidebar - 38.).max(1.);
        let lane = self.region_lane(song.unwrap_or_default(), lane_width, cx);
        let detail_lane = self.detail_lane(from, to, lane_width, cx);
        let panel = if self.queue_at.is_some() {
            self.render_sidebar(cx).into_any_element()
        } else {
            self.section_panel(sidebar, current, cx)
        };
        let edges: Vec<Duration> = self
            .recording()
            .map(|r| self.regions.of(&r).iter().flat_map(|s| std::iter::once(s.start).chain(s.end)).collect())
            .unwrap_or_default();
        let loop_bar = self.loop_bar(width - sidebar - 48., cx);
        let lanes = self.stem_lanes(song.unwrap_or_default(), at, height, cx);
        // The overview's box, what the detail shows, is grabbed to move that view.
        let boxed = |view: &Painting| {
            let (song, (from, to)) = (view.to.as_secs_f64().max(1e-3), view.boxed?);
            Some(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(relative((from.as_secs_f64() / song) as f32))
                    .w(relative(((to - from).as_secs_f64() / song) as f32))
                    .cursor(if self.panning.is_some_and(|p| p.moved) {
                        gpui::CursorStyle::ClosedHand
                    } else {
                        gpui::CursorStyle::OpenHand
                    }),
            )
        };
        let strip = |id: &'static str, strip: &Strip, view: Painting| {
            let right = strip.clone();
            let overview = view.boxed.is_some();
            let grips = (!overview).then(|| edge_grips(view.looping, view.marker, view.from, view.to, true));
            div()
                .id(id)
                .slower_tooltip(self.tip(
                    if overview { "Drag the box to look elsewhere, click to jump" } else { "Click to jump, drag across to loop" },
                    &[],
                ))
                .children(boxed(&view))
                // Up and down zooms, as - and = do: a mouse notch is about one step, and a
                // trackpad's many small deltas add up to the same. Sideways moves the view
                // along the song and stops it following.
                .on_scroll_wheel(cx.listener(|odeion, e: &gpui::ScrollWheelEvent, _, cx| {
                    let delta = e.delta.pixel_delta(px(20.));
                    let (dx, dy) = (f32::from(delta.x) as f64, f32::from(delta.y) as f64);
                    let phase = matches!(e.delta, gpui::ScrollDelta::Pixels(_)).then_some(e.touch_phase);
                    match odeion.wave_scroll.push(phase, dx, dy, std::time::Instant::now()) {
                        Some(wave::Scroll::Pan(x)) => odeion.scroll_view(x),
                        Some(wave::Scroll::Zoom(y)) => odeion.perform(Action::Zoom(keys::ZOOM.powf(-y / 20.))),
                        None => return,
                    }
                    cx.notify();
                }))
                .relative()
                .rounded_lg()
                .bg(rgb(t.surface))
                .overflow_hidden()
                // The detail is dragged across to draw a loop, like selecting text.
                .cursor(if overview { gpui::CursorStyle::PointingHand } else { gpui::CursorStyle::IBeam })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |odeion, e, _, cx| match overview {
                        true => odeion.overview_down(e, cx),
                        false => odeion.detail_down(e, cx),
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |odeion, e, _, cx| odeion.strip_menu(&right, e, cx)),
                )
                .child(paint_wave(strip.clone(), view).absolute().size_full())
                .children(grips.into_iter().flatten())
        };
        let common = Painting {
            wave: wave.clone(),
            from: Duration::ZERO,
            to: song.unwrap_or_default(),
            at,
            looping,
            boxed: None,
            contour: true,
            beats: None,
            grid: self.grid,
            marker: self.marker(),
            sections: Rc::default(),
        };
        let column = div()
            .id("practice")
            .flex_1()
            .min_w_0()
            // Files dropped here become a variation of the playing song.
            .rounded_lg()
            .border_1()
            .border_color(gpui::transparent_black())
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(rgb(t.accent_soft)).border_color(rgb(t.focus)))
            .on_drop(cx.listener(|odeion, dropped: &ExternalPaths, _, cx| {
                if let Some(song) = odeion.now.as_ref().map(|n| n.path.clone()) {
                    odeion.add_variation(song, dropped.paths().to_vec());
                }
                cx.notify();
            }))
            .flex()
            .flex_col()
            .gap_2()
            .child(toolbar)
            .children(lane)
            .child(strip("overview", &self.overview, Painting { boxed: Some((from, to)), ..common.clone() }).h(px(40.)))
            // Flush on the detail, as wide: section edges drag on the detail's scale.
            .child(
                div().flex_1().min_h_0().flex().flex_col().gap(px(2.)).children(detail_lane).child(
                strip("detail", &self.detail, Painting { from, to, contour: false, beats, sections: Rc::new(edges), ..common })
                    .flex_1()
                    .children(status.map(|s| {
                        div()
                            .absolute()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_sm()
                            .text_color(rgb(t.text_dim))
                            .child(s)
                    })),
            ))
            .child(loop_bar)
            .children(lanes);
        div().flex_1().min_h_0().flex().gap_3().child(panel).child(column)
    }

    /// Recordings and sections share one scrolling list. Leave the sidebar toggle
    /// and Save section in reach even with many variations or a long set of sections.
    fn section_panel(&self, width: f32, current: Option<usize>, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = t();
        let toggle = self.tool("practice-sidebar", "panel-left",
            if self.sidebar { "Collapse the sidebar" } else { "Show recordings and sections" },
            Action::Sidebar, false, cx).h(px(36.));
        let panel = div().w(px(width)).flex_none().flex().flex_col().p_2().rounded_lg().bg(rgb(t.surface));
        let navigation = div().flex().flex_none().items_center().justify_center().gap_1()
            .when(!self.sidebar, |d| d.flex_col())
            .child(self.tool("section-prev", "region-prev", "Previous section", Action::Region(false), false, cx).h(px(38.)))
            .child(self.tool("section-start", "rotate-ccw", "Play from the start of this section (or the loop)", Action::SectionStart, false, cx)
                .h(px(38.)).when(self.sidebar, |d| d.w_auto().px_2().gap_1().text_sm().child("Start")))
            .child(self.tool("section-next", "region-next", "Next section", Action::Region(true), false, cx).h(px(38.)));
        if !self.sidebar {
            return panel.child(toggle).child(navigation).into_any_element();
        }
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .child(toggle)
            .child(div().flex_1().text_xs().text_color(rgb(t.text_dim)).child("Recording"))
            .child(self.tool("add-variation", "layers-plus", "Add a variation (or drop files here)", Action::AddVariation, false, cx))
            .when(self.variation > 0, |d| {
                d.child(self.button(
                    "remove-variation", "x", "Remove the playing variation (asks first)",
                    &[Action::RemoveVariation], false, cx,
                    |odeion, _, _| {
                        let removing = odeion.removing_variation.take();
                        odeion.remove_variation(removing, true);
                    },
                ))
            });
        let recordings = std::iter::once(("Original song", 0))
            .chain(self.now.iter().flat_map(|song| self.variations.of(&song.path))
                .map(|v| (v.label.as_str(), v.stems.len())));
        let recording_rows = recordings.enumerate().map(|(i, (name, stems))| {
            let lit = self.variation == i;
            div()
                .id(("recording", i))
                .h(px(40.))
                .flex_none()
                .px_2()
                .flex()
                .items_center()
                .gap_2()
                .rounded_md()
                .cursor_pointer()
                .map(|d| lit_cues(d, lit))
                .hover(|d| d.bg(rgb(t.hover)))
                .text_sm()
                .when(lit, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                .text_color(rgb(if lit { t.accent_text } else { t.text_dim }))
                .child(ui::icon(if i == 0 { "music" } else { "layers" }, 14., if lit { t.accent } else { t.text_dim }))
                .child(div().min_w_0().flex_1().truncate().child(name.to_string()))
                .when(stems > 1, |d| d.child(div().text_xs().child(stems.to_string())))
                .slow_tooltip(self.tip(format!("Play {name}"), &[Action::Variation]))
                .on_click(cx.listener(move |odeion, _, _, cx| {
                    odeion.select_recording(i);
                    cx.notify();
                }))
        });
        let list = self.recording().map(|r| self.regions.of(&r)).unwrap_or_default();
        let folded = self.sections_collapsed;
        let sections = div()
            .id("sections-fold")
            .flex_none()
            .mt_3()
            .h(px(36.))
            .px_2()
            .flex()
            .items_center()
            .justify_between()
            .rounded_md()
            .cursor_pointer()
            .hover(|d| d.bg(rgb(t.hover)))
            .child(div().text_xs().text_color(rgb(t.text_dim)).child("Sections"))
            .child(ui::icon(if folded { "chevron-right" } else { "chevron-down" }, 16., t.text_dim))
            .on_click(cx.listener(|odeion, _, _, cx| {
                odeion.sections_collapsed = !odeion.sections_collapsed;
                cx.notify();
            }));
        let rows = list.iter().enumerate().map(|(i, region)| {
            let lit = current == Some(i);
            div()
                .id(("section-row", i))
                .flex_none()
                .h(px(40.))
                .px_2()
                .flex()
                .items_center()
                .gap_2()
                .rounded_md()
                .cursor_pointer()
                .map(|d| lit_cues(d, lit))
                .slower_tooltip(self.tip(region.tip(self.audio.looping), &[]))
                .hover(|d| d.bg(rgb(t.hover)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .when(lit, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                        .text_color(rgb(if lit { t.accent_text } else { t.text }))
                        .child(region.name.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .font_family(MONO)
                        .text_xs()
                        .text_color(rgb(if lit { t.accent_text } else { t.text_dim }))
                        .child(ui::clock(region.start)),
                )
                .on_click(cx.listener(move |odeion, e: &gpui::ClickEvent, _, cx| {
                    odeion.pick_region(i, e.click_count() >= 2);
                    cx.notify();
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |odeion, e: &MouseDownEvent, _, cx| {
                        odeion.menu = Some((Menu::section(i), e.position));
                        cx.notify();
                    }),
                )
        });
        panel
            .child(header)
            .child(
                div()
                    .id("sections")
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .children(recording_rows)
                    .child(sections)
                    .when(!folded, |d| d.children(rows))
                    .when(!folded && list.is_empty(), |d| {
                        d.child(div().px_2().text_xs().text_color(rgb(t.text_dim)).child("Mark a start or save a loop as a section."))
                    }),
            )
            .child(navigation)
            .child(self.tool("mark-section", "plus", "Mark a section start now, name it later", Action::MarkSection, false, cx)
                .w_full().h(px(32.)).gap_2().text_sm().text_color(rgb(t.accent_text)).child("Mark start"))
            .child(self.tool("save-section", "bookmark-plus", "Save the loop as a section, or rename it", Action::SaveRegion, false, cx)
                .w_full().h(px(40.)).gap_2().text_sm().text_color(rgb(t.accent_text)).child("Save section"))
            .into_any_element()
    }

    /// Short labels keep the mixer columns aligned and leave space for the waveform.
    fn stem_switch(&self, i: usize, name: &str, action: Action, lit: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = t();
        let (id, letter, verb) = if matches!(action, Action::Mute(_)) {
            ("mute", "M", "Mute")
        } else {
            ("solo", "S", "Solo")
        };
        div()
            .id((id, i))
            .flex_none()
            .size(px(34.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .cursor_pointer()
            .text_sm()
            .font_weight(gpui::FontWeight::MEDIUM)
            .bg(rgb(t.raised))
            .text_color(rgb(if lit { t.accent_text } else { t.text_dim }))
            .map(|d| lit_cues(d, lit))
            .hover(|d| d.bg(rgb(t.hover)))
            .child(letter)
            .slow_tooltip(self.tip(format!("{verb} {name}"), &[action]))
            .on_click(cx.listener(move |odeion, _, _, cx| odeion.act(action, cx)))
    }

    /// A stem set's stems, a lane each: number, name, mute and solo buttons, and the
    /// stem's waveform over the whole song, so a part can be found anywhere in it
    /// (the overview above already boxes the detail's stretch). A click in a lane moves the playhead there, like
    /// the overview. Dimmed when the stem isn't heard.
    fn stem_lanes(&self, song: Duration, at: Duration, height: f32, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let t = t();
        let variation = self.current_variation()?;
        if self.stem_waves.len() < 2 || self.stem_waves.len() != variation.stems.len() {
            return None;
        }
        let gains = self.gains();
        let lanes = variation.stems.iter().zip(&self.stem_waves).enumerate().map(|(i, (name, wave))| {
            let heard = gains.get(i).is_some_and(|g| *g > 0.0);
            let (soloed, muted) = (self.solo == Some(i), self.muted.get(i) == Some(&true));
            div()
                .flex()
                .items_center()
                .gap_2()
                .h(px(39.))
                .flex_none()
                .child(
                    div()
                        .id(("stem", i))
                        .w(px(296.))
                        .flex_none()
                        .flex()
                        .gap_1()
                        .pr_1()
                        .h_full()
                        .items_center()
                        .rounded_md()
                        .overflow_hidden()
                        .bg(rgb(t.surface))
                        .text_sm()
                        .text_color(rgb(if muted {
                            t.text_disabled
                        } else if heard {
                            t.text
                        } else {
                            t.text_dim
                        }))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |odeion, e: &MouseDownEvent, _, cx| {
                                odeion.menu = Some((Menu::stem(i, muted, soloed), e.position));
                                cx.notify();
                            }),
                        )
                        .child(div().pl_2().font_family(MONO).text_xs().text_color(rgb(t.text_dim)).child((i + 1).to_string()))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .when(soloed, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                                .child(name.clone()),
                        )
                        .child(
                            div()
                                .w(px(84.))
                                .flex_none()
                                .mr_1()
                                // Scrolling a level must not also move the mixer under the mouse.
                                .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                                .child(
                                    self.level_area(("stem-level", i), Slider::Stem(i), rgb(t.accent), cx)
                                        .slow_tooltip(self.tip(
                                            format!("{name} at {:.0}%: drag or scroll to change; right-click for more", self.level(Slider::Stem(i)) * 100.),
                                            &[],
                                        ))
                                        .h(px(34.))
                                        .rounded_md()
                                        .hover(|d| d.bg(rgb(t.level)))
                                        .opacity(if heard { 1. } else { 0.55 })
                                        .child(
                                            div().absolute().top(px(10.)).left(relative(self.level(Slider::Stem(i))))
                                                .ml(px(-7.)).size(px(14.)).rounded_full().bg(rgb(t.accent)),
                                        ),
                                ),
                        )
                        .child(self.stem_switch(i, name, Action::Mute(i), muted, cx))
                        .child(self.stem_switch(i, name, Action::Solo(i), soloed, cx)),
                )
                .child({
                    let strip = Strip::default();
                    let (down, right) = (strip.clone(), strip.clone());
                    div()
                        .id(("stem-wave", i))
                        .slower_tooltip(self.tip("Click to jump", &[]))
                        .children(edge_grips(self.audio.looping, self.marker(), Duration::ZERO, song, false))
                        .flex_1()
                        .h_full()
                        .relative()
                        .rounded_md()
                        .overflow_hidden()
                        .bg(rgb(t.surface))
                        .cursor_pointer()
                        .opacity(if heard { 1.0 } else { 0.35 })
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |odeion, e, _, cx| odeion.strip_down(&down, e, cx)),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |odeion, e, _, cx| odeion.strip_menu(&right, e, cx)),
                        )
                        .child(
                            paint_wave(
                                strip,
                                Painting {
                                    wave: Some(wave.clone()),
                                    from: Duration::ZERO,
                                    to: song,
                                    at,
                                    looping: self.audio.looping,
                                    boxed: None,
                                    contour: false,
                                    beats: None,
                                    grid: false,
                                    marker: self.marker(),
                                    sections: Rc::default(),
                                },
                            )
                            .absolute()
                            .size_full(),
                        )
                })
        });
        // Even a large stem set leaves room to grab the loop in the detail view.
        Some(
            div()
                .id("stem-mixer")
                .max_h(px((height - 550.).clamp(78., height.max(780.) * 0.4)))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .children(lanes)
                .into_any_element(),
        )
    }

    /// Only saved loops occupy a span. A start has a compact label whose tip
    /// stays on the timestamp, even when its text needs to sit to one side.
    fn section_block(&self, id: (&'static str, usize), region: &Region, left: f32, wide: SectionShape, lit: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = t();
        let i = id.1;
        let label = div()
            .px_1()
            .flex()
            .items_center()
            .overflow_hidden()
            .rounded_sm()
            .bg(tint(t.section, if lit { t.section_fill_lit } else { t.section_fill }))
            .border_color(rgb(t.section))
            .when(lit, |d| d.font_weight(gpui::FontWeight::MEDIUM))
            .text_color(rgb(if lit { t.text } else { t.text_dim }))
            .child(div().truncate().child(region.name.clone()));
        div()
            .id(id)
            .slower_tooltip(self.tip(region.tip(self.audio.looping), &[]))
            .absolute()
            .top_0()
            .h_full()
            .left(relative(left))
            .cursor_pointer()
            .text_xs()
            .map(|d| match wide {
                SectionShape::Bar(width) => d.w(relative(width)).overflow_hidden()
                    .child(label.size_full().border_l_1().border_r_1()),
                SectionShape::Pin((width, offset)) => {
                    d.w(px(width)).ml(px(-offset)).flex().flex_col().justify_end()
                        .when(width >= 10., |d| d.child(label.w_full().h(px(18.)).justify_center()
                            .when(width >= 20., |l| l.border_1())
                            .when(width < 20., |l| l.px_0().text_size(px(10.)))))
                        .children([9., 7., 5., 3., 1.].into_iter().map(|w| {
                            div().flex_none().ml(px(offset - w / 2.)).w(px(w)).h(px(1.)).bg(rgb(t.section))
                        }))
                }
            })
            .on_click(cx.listener(move |odeion, e: &gpui::ClickEvent, _, cx| {
                odeion.pick_region(i, e.click_count() >= 2);
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |odeion, e: &MouseDownEvent, _, cx| {
                    odeion.menu = Some((Menu::section(i), e.position));
                    cx.notify();
                }),
            )
    }

    /// The sections over the detail waveform, at its scale: where each starts and ends
    /// in the stretch shown, for setting a loop inside one. Their edges drag here
    /// (snapping to beats on the grid, ⌥ freely), by grips inside each section. Nothing
    /// when the recording has none.
    fn detail_lane(&self, from: Duration, to: Duration, width: f32, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let recording = self.recording()?;
        let list = self.regions.of(&recording).to_vec();
        let span = to.saturating_sub(from).as_secs_f64();
        if list.is_empty() || span <= 0. {
            return None;
        }
        let current = self.regions.current(&recording, self.audio.looping, self.audio.position());
        // A grip inside the section at an edge that's in view, wide enough to hit. A
        // press that doesn't move is a click on the section.
        let handle = |i: usize, start: bool, cx: &mut Context<Self>| {
            let pin = list[i].end.is_none().then_some(list[i].start);
            div()
                .absolute()
                .top_0()
                .h_full()
                .map(|d| if pin.is_some() { d.w_full() } else { d.w(px(HIT)) })
                .when(start, |d| d.left_0())
                .when(!start, |d| d.right_0())
                .cursor(gpui::CursorStyle::ResizeLeftRight)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |odeion, e: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        let double = e.click_count >= 2;
                        odeion.shaping = Some(Shaping { i, pin, start, x: e.position.x, double, moved: false });
                        cx.notify();
                    }),
                )
        };
        let mut blocks = Vec::new();
        let mut pins = Vec::new();
        for (i, region) in list.iter().enumerate() {
            let Some(end) = region.end else {
                if (from..=to).contains(&region.start) {
                    let x = ((region.start - from).as_secs_f64() / span) as f32;
                    let layout = crate::regions::pin_layout(&list, i, from, to, width);
                    pins.push(self.section_block(("detail-region", i), region, x, SectionShape::Pin(layout), current == Some(i), cx)
                        .child(handle(i, true, cx)));
                }
                continue;
            };
            if end <= from || region.start >= to || end <= region.start {
                continue;
            }
            // Cut to the stretch shown; a cut edge has no grip.
            let (a, b) = (region.start.max(from), end.min(to));
            let left = ((a - from).as_secs_f64() / span) as f32;
            let wide = ((b - a).as_secs_f64() / span) as f32;
            let mut block = self.section_block(("detail-region", i), region, left, SectionShape::Bar(wide), current == Some(i), cx);
            if region.start >= from {
                block = block.child(handle(i, true, cx));
            }
            if end <= to {
                block = block.child(handle(i, false, cx));
            }
            blocks.push(block);
        }
        Some(div().relative().h(px(24.)).overflow_hidden().children(blocks).children(pins).into_any_element())
    }

    /// Pins and saved loops along the whole song. They move on the detail lane:
    /// here they'd be too narrow to grab (Tim, 2026-11-11).
    fn region_lane(&self, song: Duration, width: f32, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let t = t();
        let recording = self.recording()?;
        let list = self.regions.of(&recording).to_vec();
        let current = self.regions.current(&recording, self.audio.looping, self.audio.position());
        let length = song.as_secs_f64().max(1e-3);
        let empty = list.is_empty();
        let lane = div().w_full().flex_none().relative().h(px(26.)).when(empty, |d| {
            d.flex().items_center().px_2().text_xs().text_color(rgb(t.text_dim)).child("Mark a section start or save a loop")
        });
        let mut order: Vec<_> = list.iter().enumerate().collect();
        order.sort_by_key(|(_, region)| region.end.is_none());
        let lane = lane.overflow_hidden().children(order.into_iter().map(|(i, region)| {
            let left = (region.start.as_secs_f64() / length) as f32;
            let wide = match region.end {
                Some(end) => SectionShape::Bar((end.saturating_sub(region.start).as_secs_f64() / length) as f32),
                None => SectionShape::Pin(crate::regions::pin_layout(&list, i, Duration::ZERO, song, width)),
            };
            self.section_block(("region", i), region, left, wide, current == Some(i), cx)
        }));
        Some(lane.into_any_element())
    }

    // Keep controls outside the timeline so both lanes align with the waveforms.
    fn section_tools(&self, cx: &mut Context<Self>) -> Div {
        pill()
            .child(self.tool("region-save", "bookmark-plus", "Save the loop or name a start at the playhead", Action::SaveRegion, false, cx))
            .child(self.button(
                "region-delete",
                "bookmark-minus",
                "Delete the section playing (asks first)",
                &[Action::RemoveRegion],
                false,
                cx,
                |odeion, _, _| odeion.ask_delete_section(odeion.region_in_play()),
            ))
    }

    fn confirm_section_delete(&mut self) {
        let Some(asked) = self.deleting_section.take() else { return };
        let Some(recording) = self.recording() else { return };
        if let Some(i) = self.regions.of(&recording).iter().position(|r| r == &asked) {
            self.remove_region(i);
        }
    }

    fn render_section_delete(&self, section: &Region, cx: &mut Context<Self>) -> impl IntoElement {
        let t = t();
        let title = if section.end.is_some() { "Delete section?" } else { "Delete pin?" };
        overlay("section-delete-overlay")
            .on_click(cx.listener(|odeion, _, _, cx| {
                odeion.deleting_section = None;
                cx.notify();
            }))
            .child(
                div()
                    .id("section-delete-dialog")
                    .w(px(380.))
                    .p_5()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .rounded_lg()
                    .bg(rgb(t.surface))
                    .border_1()
                    .border_color(rgb(t.border))
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(self.sheet_header(
                        "bookmark-minus",
                        title,
                        self.button("section-delete-close", "x", "Cancel", &[], false, cx, |o, _, _| o.deleting_section = None),
                    ))
                    .child(div().flex().items_center().gap_2()
                        .child(div().flex_1().min_w_0().truncate().text_color(rgb(t.text)).child(section.name.clone()))
                        .child(div().font_family(MONO).text_sm().text_color(rgb(t.text_dim)).child(section.label())))
                    .child(div().flex().justify_end().gap_2().pt_2()
                        .child(self.choice("section-keep", "Cancel", "Esc", t.text, cx, |o| o.deleting_section = None))
                        .child(self.choice("section-delete-confirm", "Delete", "Enter", t.danger, cx, Self::confirm_section_delete))),
            )
    }

    /// Asks "for good?" before deleting section `i` of the playing recording.
    fn ask_delete_section(&mut self, i: Option<usize>) {
        let section = self.recording().zip(i).and_then(|(r, i)| self.regions.of(&r).get(i).cloned());
        match section {
            Some(s) => self.deleting_section = Some(s),
            None => self.message = Some(("no section here to delete".into(), false)),
        }
    }

    /// Keep a full-size slider for fine speed changes. On narrow windows the
    /// named grid and follow controls lose their labels before the zoom tools move.
    fn practice_toolbar(&self, title: String, about: String, width: f32, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = t();
        let compact = width < 720.;
        let info = div().id("practice-info").flex_1().min_w_0().flex().flex_col()
            .slow_tooltip(self.tip(format!("{title} · {about}"), &[]))
            .child(div().truncate().text_lg().font_weight(gpui::FontWeight::MEDIUM).child(title))
            .child(div().truncate().text_xs().text_color(rgb(t.text_dim)).child(about));
        div()
            .flex()
            .flex_none()
            .items_center()
            .flex_wrap()
            .gap_2()
            .child(info.min_w(px(80.)))
            .child(self.section_tools(cx))
            // Any speed from 25 to 110%. Right-click for presets.
            .child(
                pill()
                    .id("speed-slider")
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|odeion, e: &MouseDownEvent, _, cx| {
                            odeion.menu = Some((Menu::speed(), e.position));
                            cx.notify();
                        }),
                    )
                    .child(div().pl_1().font_family(MONO).text_xs().text_color(rgb(t.text_dim)).child("25"))
                    .child(
                        self.level_area("speed-level", Slider::Speed, gpui::rgb(if self.speed.on { t.accent } else { t.text_dim }), cx)
                            .slow_tooltip(self.tip(
                                format!("{}% speed: drag or scroll for any speed; right-click for presets", self.speed.now()),
                                &[Action::Speed(false), Action::Speed(true)],
                            ))
                            .w(px(if compact { 92. } else { 134. }))
                            .h(px(HIT))
                            .mx_1(),
                    )
                    .child(div().font_family(MONO).text_xs().text_color(rgb(t.text_dim)).child("110"))
            )
            .child(self.tool("grid", "beats", "Beat grid: loops and steps follow the beats", Action::Grid, self.grid, cx)
                .h(px(38.)).w(px(38.)).text_sm().gap_1()
                .text_color(rgb(if self.grid { t.accent_text } else { t.text }))
                .when(!compact, |d| d.w_auto().px_2().child("Grid")))
            .child(
                self.tool(
                    "follow",
                    "crosshair",
                    if self.waveform.panned.is_some() {
                        "Follow the playhead again"
                    } else {
                        "Following the playhead; click to hold the view here (scrolling sideways or dragging the overview's box does too)"
                    },
                    Action::Follow,
                    self.waveform.panned.is_none(),
                    cx,
                )
                .h(px(38.)).w(px(38.)).text_sm().gap_1()
                .text_color(rgb(if self.waveform.panned.is_none() { t.accent_text } else { t.text }))
                .when(!compact, |d| d.w_auto().px_2().child("Follow")),
            )
            .child(
                pill()
                    .child(self.tool("zoom-out", "zoom-out", "Zoom out", Action::Zoom(keys::ZOOM), false, cx).w(px(36.)).h(px(34.)))
                    .child(self.choice("zoom-fit", "Fit", "", t.text, cx, |odeion| odeion.perform(Action::ZoomFit)).h(px(34.))
                        .slow_tooltip(self.tip("Fit the loop or the entire song", &[Action::ZoomFit])))
                    .child(self.tool("zoom-in", "zoom-in", "Zoom in", Action::Zoom(1.0 / keys::ZOOM), false, cx).w(px(36.)).h(px(34.))),
            )
            .into_any_element()
    }

    /// The A/B readouts also place each edge at the playhead.
    fn loop_bar(&self, width: f32, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = t();
        let looping = self.audio.looping;
        let edge = |id: &'static str, label: &'static str, at: Option<Duration>, action: Action, tip: &str, cx: &mut Context<Self>| {
            div()
                .id(id)
                .h(px(40.))
                .min_w(px(102.))
                .px_2()
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .gap_2()
                .rounded_lg()
                .bg(rgb(t.raised))
                .cursor_pointer()
                .hover(|d| d.bg(rgb(t.hover)))
                .child(div().font_weight(gpui::FontWeight::MEDIUM).text_color(rgb(t.loop_text)).child(label))
                .child(div().text_xs().font_family(MONO).text_color(rgb(t.text)).child(at.map(ui::loop_time).unwrap_or_else(|| "–:––.–––".into())))
                .slow_tooltip(self.tip(tip.to_string(), &[action]))
                .on_click(cx.listener(move |odeion, _, _, cx| odeion.act(action, cx)))
        };
        let nudge = keys::NUDGE;
        let marker = self.marker().is_some();
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            // Right-click anywhere along it: the loop's menu.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |odeion, e: &MouseDownEvent, _, cx| {
                    let edges = looping.start.is_some() || looping.end.is_some();
                    odeion.menu = Some((Menu::looping(looping.active(), looping.looping(), edges, marker), e.position));
                    cx.notify();
                }),
            )
            .child(edge("bar-loop-start", "A", looping.start.or(looping.end.map(|_| Duration::ZERO)), Action::LoopStart, "Loop starts here", cx))
            .child(edge("bar-loop-end", "B", looping.end, Action::LoopEnd, "Loop ends here", cx))
            .when(width < 800., |d| d.child(
                self.button("adjust-loop", "chevron-down", "Adjust loop edges", &[], false, cx, |odeion, e, _| {
                    odeion.menu = Some((Menu::adjust_loop(), e.position()));
                }).h(px(38.)).when(width >= 690., |d| d.w_auto().px_2().text_sm().child("Adjust"))
            ))
            .when(width >= 800., |d| d.child(
                pill()
                    .child(self.tool("widen-start", "widen-start", "Widen at the start", Action::NudgeStart(-nudge), false, cx))
                    .child(self.tool("narrow-start", "narrow-start", "Narrow at the start", Action::NudgeStart(nudge), false, cx))
                    .child(self.tool("narrow-end", "narrow-end", "Narrow at the end", Action::NudgeEnd(-nudge), false, cx))
                    .child(self.tool("widen-end", "widen-end", "Widen at the end", Action::NudgeEnd(nudge), false, cx)),
            ))
            .child(
                pill()
                    .child(self.tool("slide-back", "slide-back", "Slide back by its length", Action::Slide(false), false, cx))
                    .child(self.tool("slide-on", "slide-on", "Slide on by its length", Action::Slide(true), false, cx)),
            )
            .child(self.tool("marker", "flag", "Marker here, again to clear it", Action::Marker, marker, cx)
                .size(px(38.)).when(width >= 660., |d| d.w_auto().px_2().gap_2().text_sm().child("Marker")))
            .child(self.tool("loop-clear", "loop-clear", "Clear the loop", Action::LoopClear, false, cx).size(px(36.)))
            .child(div().flex_1())
            .child(self.pitch_control(cx))
            .into_any_element()
    }

    /// The album view's header: the cover large, the album's name and what's on it, so
    /// it's plain that only this album is listed.
    fn render_album(&self, of: &Track, cx: &mut Context<Self>) -> impl IntoElement {
        let t = t();
        let songs = self.same_kind(library::album(&self.tracks, of), of);
        let seconds = songs
            .iter()
            .map(|&i| self.tracks[i].seconds)
            .sum::<Option<u64>>();
        let mut about = vec![];
        if !of.artist.is_empty() {
            about.push(of.artist.clone());
        }
        if let Some(year) = songs.iter().filter_map(|&i| self.tracks[i].year).min() {
            about.push(year.to_string());
        }
        about.push(ui::album_stats(songs.len(), seconds));
        div()
            .flex()
            .items_end()
            .gap_5()
            .p_4()
            .rounded_lg()
            .bg(rgb(t.surface))
            .on_mouse_down(MouseButton::Right, opens_menu(|| Menu::shown(Shown::Album), cx))
            .child(cover(of.cover.clone(), 140.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .font_family(MONO)
                            .text_xs()
                            .text_color(rgb(t.text_dim))
                            .child("Album"),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_3xl()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rgb(t.text))
                            .child(if of.album.is_empty() { "Unknown album".into() } else { of.album.clone() }),
                    )
                    .child(div().truncate().text_sm().text_color(rgb(t.text_dim)).child(about.join(", "))),
            )
            .child(
                div()
                    .flex_none()
                    .font_family(MONO)
                    .text_xs()
                    .text_color(rgb(t.text_dim))
                    .child(format!("{} back", keys::keys_for(Action::Album, keys::Mode::Library, Keyboard::Mac).join(" "))),
            )
    }

    /// Under the playing song's title: its artist and album, each opening its view, or
    /// a hint when nothing plays.
    fn now_subtitle(&self, fallback: String, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = t();
        let Some(now) = self.now.clone() else {
            return div().id("first-steps").truncate().text_sm().text_color(rgb(t.text_dim))
                .slow_tooltip(self.tip(fallback.clone(), &[])).child(fallback).into_any_element();
        };
        let link = |id: &'static str, text: String, what: &str, action: Action, artist: bool| {
            let track = now.clone();
            div()
                .id(id)
                .flex_none()
                .cursor_pointer()
                .hover(|d| d.text_color(rgb(t.accent_text)).underline())
                .slow_tooltip(self.tip(what.to_string(), &[action]))
                .on_click(cx.listener(move |odeion, _, _, cx| {
                    odeion.show(track.clone(), artist);
                    cx.notify();
                }))
                .child(text)
        };
        div()
            .flex()
            .min_w_0()
            .overflow_hidden()
            .text_sm()
            .text_color(rgb(t.text_dim))
            .child(link("now-artist", now.artist.clone(), "Everything by this artist", Action::Artist, true))
            .child(div().flex_none().child(", "))
            .child(link("now-album", now.album.clone(), "This album", Action::Album, false))
            .into_any_element()
    }

    /// One trainer setting up or down a notch, kept in settings.
    fn store_playlists(&mut self) {
        let file = playlists_file();
        match self.playlists.store(&file) {
            Ok(()) => self.playlists_stamp = Playlists::stamp(&file),
            Err(e) => self.message = Some((format!("couldn't save the playlists: {e}"), true)),
        }
    }

    /// Takes up `playlists.json` when another program changed it (a script putting a
    /// rehearsal's songs on top, say): read only at start, Odeion's next save wrote over
    /// the change. Checked every second by the file's time; a file that can't be read
    /// yet is tried again. The open playlist stays open by name. Returns whether the
    /// playlists changed.
    fn reload_playlists(&mut self) -> bool {
        let file = playlists_file();
        let stamp = Playlists::stamp(&file);
        if stamp == self.playlists_stamp {
            return false;
        }
        let Some(read) = Playlists::reload(&file) else { return false };
        self.playlists_stamp = stamp;
        if read == self.playlists {
            return false;
        }
        let open = self.playlist_view.and_then(|i| self.playlists.get(i)).map(|p| p.name.clone());
        // The picker's highlight is a place too: keep it on the same playlist, or on
        // "New playlist…" (just past the last).
        let picked = self.add_to.as_ref().map(|a| self.playlists.get(a.at).map(|p| p.name.clone()));
        self.playlists = read;
        self.playlist_view = open.as_deref().and_then(|name| self.playlists.find(name));
        if open.is_some() && self.playlist_view.is_none() {
            self.leave_playlist();
        }
        if let (Some(picker), Some(picked)) = (&mut self.add_to, picked) {
            let new = self.playlists.all().len();
            picker.at = match picked {
                Some(name) => self.playlists.find(&name).unwrap_or(new),
                None => new,
            };
        }
        let keep = self.selected_path();
        self.reindex(keep);
        true
    }

    /// Sorts playlist `i` once, saving the order: by artist as the library is (its
    /// tracks are kept in that order), or by title.
    fn sort_playlist(&mut self, i: usize, by: crate::playlists::SortBy) {
        let keep = self.selected_path();
        let (by_path, tracks) = (&self.by_path, &self.tracks);
        let moved = match by {
            crate::playlists::SortBy::Artist => self.playlists.sort_by(i, |p| by_path.get(p).copied()),
            crate::playlists::SortBy::Title => self.playlists.sort_by(i, |p| {
                by_path.get(p).map(|&t| (library::fold(&tracks[t].title), library::fold(&tracks[t].artist)))
            }),
        };
        if moved {
            self.store_playlists();
            if self.playlist_view == Some(i) {
                self.reindex(keep);
            }
        }
    }

    /// Puts a song dragged in the open playlist in the place it was dropped on.
    fn drop_song(&mut self, song: &std::path::Path, onto: &std::path::Path) {
        let Some(i) = self.playlist_view else { return };
        if self.playlists.place(i, song, onto) {
            self.store_playlists();
            self.reindex(Some(song.to_path_buf()));
        }
    }

    fn store_favorites(&mut self) {
        if let Err(e) = self.favorites.store(&favorites_file()) {
            self.message = Some((format!("couldn't save the favourites: {e}"), true));
        }
    }

    /// Shows playlist `i` in the list, leaving practice, search and other views.
    fn open_playlist(&mut self, i: usize) {
        (self.practice, self.searching, self.queue_at, self.scales_open) = (false, false, None, false);
        self.set_query(String::new());
        (self.playlist_view, self.playlist_sort) = (Some(i), None);
        self.rebuild_rows();
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    /// Shows the backing tracks in the list, leaving practice, search and other views.
    fn open_backing(&mut self) {
        (self.practice, self.searching, self.queue_at) = (false, false, None);
        self.set_query(String::new());
        self.backing_view = true;
        self.rebuild_rows();
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    /// A click on a column header of the open playlist: sorted by it, reversed, then the
    /// playlist's own order. The highlighted song stays highlighted.
    fn sort_view(&mut self, column: library::Column) {
        let keep = self.selected_path();
        self.playlist_sort = library::next_sorting(self.playlist_sort, column);
        self.reindex(keep);
        self.scroll.scroll_to_item(self.selected, ScrollStrategy::Center);
        // A song playing from this playlist goes on in the order now shown.
        if let Some(now) = self.now.as_ref().map(|n| n.path.clone())
            && let Some(row) = self.rows.iter().position(|r| matches!(r, Row::Track(i) if self.tracks[*i].path == now))
        {
            let shown = self.run_around(row);
            if self.playlist.same_songs(&shown) {
                self.playlist = Playlist::new(shown, &now, self.seed());
            }
        }
    }

    fn leave_playlist(&mut self) {
        (self.playlist_view, self.playlist_sort) = (None, None);
        (self.renaming_playlist, self.deleting_playlist) = (None, false);
    }

    /// The picker's highlighted row chosen: a playlist gets the song, "New playlist…"
    /// asks for a name.
    fn pick_playlist(&mut self, at: usize) {
        let Some(picker) = &mut self.add_to else { return };
        if at >= self.playlists.all().len() {
            (picker.at, picker.naming) = (at, Some(String::new()));
            return;
        }
        let songs = std::mem::take(&mut picker.songs);
        self.add_to = None;
        self.add_songs(at, &songs);
    }

    /// Adds `songs` to playlist `at` (from the picker, or dropped on it in the sidebar),
    /// saying how many went in or that they were there already.
    fn add_songs(&mut self, at: usize, songs: &[PathBuf]) {
        let name = self.playlists.get(at).map(|p| p.name.clone()).unwrap_or_default();
        let added = songs.iter().filter(|song| self.playlists.add(at, song)).count();
        if added > 0 {
            let what = if songs.len() == 1 { String::new() } else { format!("{added} songs ") };
            self.message = Some((format!("added {what}to {name}"), false));
            self.store_playlists();
            if self.playlist_view == Some(at) {
                let keep = self.selected_path();
                self.reindex(keep);
            }
        } else {
            self.message = Some((format!("already in {name}"), false));
        }
    }

    /// A new playlist from the picker, with the song in it.
    fn create_playlist(&mut self, name: &str) {
        let Some(picker) = &self.add_to else { return };
        let songs = picker.songs.clone();
        match self.playlists.create(name) {
            Ok(i) => {
                for song in &songs {
                    self.playlists.add(i, song);
                }
                self.add_to = None;
                self.message = Some((format!("added to {}", name.trim()), false));
                self.store_playlists();
            }
            Err(e) => self.message = Some((e, true)),
        }
    }

    /// A key on the playlist picker: `j k` / ↑ ↓ and Enter, Esc closes; while naming a
    /// new playlist, typing, Enter creates it, Esc goes back.
    fn picker_key(&mut self, k: &gpui::Keystroke, typed: Option<String>) {
        let rows = self.playlists.all().len() + 1;
        let Some(picker) = &mut self.add_to else { return };
        if let Some(name) = &mut picker.naming {
            match k.key.as_str() {
                "enter" => {
                    let name = name.clone();
                    self.create_playlist(&name);
                }
                "escape" => picker.naming = None,
                "backspace" => {
                    name.pop();
                }
                _ => {
                    if let Some(text) = typed {
                        name.push_str(&text);
                    }
                }
            }
            return;
        }
        match k.key.as_str() {
            "escape" => self.add_to = None,
            "down" | "j" => picker.at = (picker.at + 1).min(rows - 1),
            "up" | "k" => picker.at = picker.at.saturating_sub(1),
            "enter" | "space" => {
                let at = picker.at;
                self.pick_playlist(at);
            }
            _ => {}
        }
    }

    /// Typing the open playlist's new name in its header: Enter keeps, Esc cancels.
    fn rename_key(&mut self, k: &gpui::Keystroke, typed: Option<String>) {
        let Some(name) = &mut self.renaming_playlist else { return };
        match k.key.as_str() {
            "enter" => self.rename_playlist(),
            "escape" => self.renaming_playlist = None,
            "backspace" => {
                name.pop();
            }
            _ => {
                if let Some(text) = typed {
                    name.push_str(&text);
                }
            }
        }
    }

    /// The open playlist takes the name typed in its header.
    fn rename_playlist(&mut self) {
        let (Some(name), Some(i)) = (self.renaming_playlist.clone(), self.playlist_view) else { return };
        match self.playlists.rename(i, &name) {
            Ok(()) => {
                self.renaming_playlist = None;
                self.store_playlists();
            }
            Err(e) => self.message = Some((e, true)),
        }
    }

    fn delete_playlist(&mut self) {
        let Some(i) = self.playlist_view else { return };
        if let Some(gone) = self.playlists.delete(i) {
            self.message = Some((format!("deleted the playlist {}", gone.name), false));
            self.store_playlists();
        }
        self.leave_playlist();
        self.rebuild_rows();
    }

    /// The Edit info sheet: a row per field, typed into in place, then the cover (an
    /// image picked or dropped on the sheet), and Save and Cancel.
    fn render_info_sheet(&self, sheet: &tags::Sheet, cx: &mut Context<Self>) -> impl IntoElement {
        let t = t();
        let tracks: Vec<Track> = sheet.songs.iter().filter_map(|s| self.track_at(s)).collect();
        let title = match tracks.as_slice() {
            [one] => one.title.clone(),
            many => format!("{} songs", ui::count(many.len())),
        };
        let row = |id: (&'static str, usize), lit: bool| {
            div()
                .id(id)
                .min_h(px(44.))
                .px_3()
                .py_1p5()
                .flex()
                .items_center()
                .gap_4()
                .rounded_md()
                .cursor_pointer()
                .when(lit, |d| d.bg(rgb(t.selection)))
                .when(!lit, |d| d.hover(|d| d.bg(rgb(t.hover))))
        };
        let label = |text: &'static str, changed: bool| {
            div()
                .w(px(72.))
                .flex_none()
                .text_sm()
                .text_color(rgb(if changed { t.accent_text } else { t.text_dim }))
                .child(text)
        };
        let editing = sheet.editing.is_some();
        let fields: Vec<_> = sheet
            .rows
            .iter()
            .enumerate()
            .map(|(i, entry)| {
                let lit = sheet.at == i;
                let being_edited = lit && editing;
                let shown = match (entry.value.is_empty(), entry.mixed()) {
                    // Songs that differ here keep their own unless something is typed.
                    (true, true) => div().text_color(rgb(t.text_dim)).child("mixed, each keeps its own"),
                    // Being edited: the caret at the end.
                    _ if being_edited => div().flex().child(entry.value.clone()).child(div().text_color(rgb(t.accent)).child("▏")),
                    // Highlighted, not edited: selected whole, so typing replaces it.
                    _ if lit && !entry.value.is_empty() => {
                        div().child(div().px_0p5().rounded_sm().bg(rgb(t.accent_soft)).child(entry.value.clone()))
                    }
                    _ => div().child(entry.value.clone()),
                };
                // A field drawn as one, so it reads as editable; lit while being edited.
                let field = div()
                    .flex_1()
                    .min_w_0()
                    .h(px(32.))
                    .px_2()
                    .flex()
                    .items_center()
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(if being_edited { t.focus } else { t.border }))
                    .bg(rgb(t.bg))
                    .text_sm()
                    .text_color(rgb(t.text))
                    .when(entry.field.digits().is_some(), |d| d.max_w(px(120.)).font_family(MONO))
                    .child(shown.truncate());
                row(("info-field", i), lit)
                    .child(label(entry.field.label(), entry.changed()))
                    .child(field)
                    .on_click(cx.listener(move |odeion, _, _, cx| {
                        // A click on the highlighted field edits it, as Enter does.
                        if let Some(sheet) = &mut odeion.info {
                            if sheet.at == i && sheet.editing.is_none() {
                                sheet.start();
                            } else if sheet.at != i {
                                sheet.select(i);
                            }
                        }
                        cx.notify();
                    }))
            })
            .collect();
        // The cover the songs share now, unless one was picked.
        let first = tracks.first().and_then(|t| t.cover.clone());
        let shared = tracks.iter().all(|t| t.cover == first);
        let shown = sheet.cover.clone().or(if shared { first } else { None });
        let what = match &sheet.cover {
            Some(picked) => picked.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            None if shared => "Choose an image, or drop one here".to_string(),
            None => "Each keeps its own; choose an image, or drop one here".to_string(),
        };
        let at_cover = sheet.on_cover();
        let cover_row = row(("info-cover", 0), at_cover)
            .py_2()
            .child(label("Cover", sheet.cover.is_some()))
            .child(cover(shown, 48.))
            .child(div().flex_1().min_w_0().text_sm().text_color(rgb(t.text_dim)).child(what))
            .child(
                div()
                    .id("info-choose")
                    .flex_none()
                    .h(px(28.))
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_md()
                    .bg(rgb(t.raised))
                    .border_1()
                    .border_color(rgb(t.border))
                    .hover(|d| d.bg(rgb(t.hover)))
                    .text_sm()
                    .text_color(rgb(t.text))
                    .child("Choose…")
                    .when(at_cover, |d| d.child(div().font_family(MONO).text_xs().text_color(rgb(t.text_dim)).child("Enter")))
                    .on_click(cx.listener(|odeion, _, _, cx| {
                        cx.stop_propagation();
                        odeion.pick_cover(cx);
                    })),
            )
            .on_click(cx.listener(|odeion, _, _, cx| {
                if let Some(sheet) = &mut odeion.info {
                    sheet.select(sheet.rows.len());
                }
                cx.notify();
            }));
        overlay("info-sheet")
            .on_click(cx.listener(|odeion, _, _, cx| {
                odeion.info = None;
                cx.notify();
            }))
            .child(
                div()
                    .id("info")
                    .w(px(640.))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_5()
                    .rounded_lg()
                    .bg(rgb(t.surface))
                    .border_1()
                    .border_color(rgb(t.border))
                    .on_click(|_, _, cx| cx.stop_propagation())
                    // An image dropped anywhere on the sheet becomes the cover.
                    .drag_over::<ExternalPaths>(move |style, _, _, _| style.border_color(rgb(t.focus)))
                    .on_drop(cx.listener(|odeion, dropped: &ExternalPaths, _, cx| {
                        if let Some(sheet) = &mut odeion.info {
                            sheet.cover = dropped.paths().first().cloned();
                            sheet.select(sheet.rows.len());
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .pb_2()
                            .flex()
                            .items_start()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(div().text_color(rgb(t.text)).child("Edit info"))
                                    .child(div().truncate().text_sm().text_color(rgb(t.text_dim)).child(title)),
                            )
                            .child(self.button("info-close", "x", "Close", &[], false, cx, |odeion, _, _| odeion.info = None)),
                    )
                    .children(fields)
                    .child(cover_row)
                    .child(
                        div()
                            .pt_4()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(rgb(t.text_dim))
                                    .child("Saved into the files, so other players see it too."),
                            )
                            .child(self.choice("info-find", "MusicBrainz…", "⌘F", t.accent_text, cx, |o| o.find_info()))
                            .child(self.choice("info-cancel", "Cancel", "", t.text, cx, |odeion| odeion.info = None))
                            .child(self.choice("info-save", "Save", "⌘S", t.accent_text, cx, |odeion| odeion.save_info())),
                    )
                    .child(
                        div()
                            .pt_3()
                            .flex()
                            .flex_wrap()
                            .gap_x_4()
                            .gap_y_1()
                            .font_family(MONO)
                            .text_xs()
                            .text_color(rgb(t.text_dim))
                            .children(
                                match editing {
                                    true => ["Enter done", "Esc puts it back", "Tab next field", "⌘S save"],
                                    false if at_cover => ["Enter choose an image", "↑ ↓ move", "⌘S save", "Esc close"],
                                    false => ["Enter edit", "type to replace", "↑ ↓ Tab move", "⌘S save"],
                                }
                                .map(|hint| div().child(keys::on_this_system(hint).into_owned())),
                            ),
                    ),
            )
    }

    /// The playlist picker: every playlist (a check where the song is in it already)
    /// and "New playlist…", whose name is typed in place.
    fn render_picker(&self, picker: &AddTo, cx: &mut Context<Self>) -> impl IntoElement {
        let t = t();
        let title = match picker.songs.as_slice() {
            [song] => self.track_at(song).map(|t| t.title).unwrap_or_default(),
            songs => format!("{} songs", ui::count(songs.len())),
        };
        let rows = self.playlists.all().iter().enumerate().map(|(i, p)| {
            let lit = picker.at == i && picker.naming.is_none();
            let has = !picker.songs.is_empty() && picker.songs.iter().all(|s| self.playlists.has(i, s));
            div()
                .id(("pick", i))
                .h(px(34.))
                .px_3()
                .flex()
                .items_center()
                .gap_2()
                .rounded_md()
                .cursor_pointer()
                .map(|d| selected_cues(d, lit))
                .when(!lit, |d| d.hover(|d| d.bg(rgb(t.hover))))
                .child(ui::icon("list-music", 14., if lit { t.accent } else { t.text_dim }))
                .child(
                    div()
                        .flex_1()
                        .truncate()
                        .text_sm()
                        .when(lit, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                        .text_color(rgb(t.text))
                        .child(p.name.clone()),
                )
                .when(has, |d| d.child(ui::icon("check", 14., t.text_dim)))
                .on_click(cx.listener(move |odeion, _, _, cx| {
                    odeion.pick_playlist(i);
                    cx.notify();
                }))
        });
        let rows: Vec<_> = rows.collect();
        let new_at = self.playlists.all().len();
        let new_row = match &picker.naming {
            // Cancel, Esc or a click anywhere else goes back to the list.
            Some(name) => div()
                .h(px(34.))
                .pl_3()
                .pr_1()
                .flex()
                .items_center()
                .gap_2()
                .rounded_md()
                .bg(rgb(t.raised))
                .on_mouse_down_out(cx.listener(|odeion, _, _, cx| {
                    if let Some(picker) = &mut odeion.add_to {
                        picker.naming = None;
                    }
                    cx.notify();
                }))
                .child(ui::icon("plus", 14., t.accent))
                .child(div().flex_1().min_w_0().truncate().text_sm().text_color(rgb(t.text)).child(format!("{name}▏")))
                .child(self.choice("new-playlist-cancel", "Cancel", "Esc", t.text, cx, |odeion| {
                    if let Some(picker) = &mut odeion.add_to {
                        picker.naming = None;
                    }
                }))
                .child(self.choice("new-playlist-create", "Create", "Enter", t.accent_text, cx, |odeion| {
                    let name = odeion.add_to.as_ref().and_then(|p| p.naming.clone()).unwrap_or_default();
                    odeion.create_playlist(&name);
                }))
                .into_any_element(),
            None => {
                let lit = picker.at == new_at;
                div()
                    .id("pick-new")
                    .h(px(34.))
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_md()
                    .cursor_pointer()
                    .map(|d| selected_cues(d, lit))
                    .when(!lit, |d| d.hover(|d| d.bg(rgb(t.hover))))
                    .child(ui::icon("plus", 14., if lit { t.accent } else { t.text_dim }))
                    .child(
                        div()
                            .text_sm()
                            .when(lit, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                            .text_color(rgb(t.text))
                            .child("New playlist…"),
                    )
                    .on_click(cx.listener(move |odeion, _, _, cx| {
                        odeion.pick_playlist(new_at);
                        cx.notify();
                    }))
                    .into_any_element()
            }
        };
        overlay("add-to")
            .on_click(cx.listener(|odeion, _, _, cx| {
                odeion.add_to = None;
                cx.notify();
            }))
            .child(
                div()
                    .id("picker-sheet")
                    .w(px(380.))
                    .max_h(relative(0.8))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_4()
                    .rounded_lg()
                    .bg(rgb(t.surface))
                    .border_1()
                    .border_color(rgb(t.border))
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .pb_2()
                            .flex()
                            .items_start()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(div().text_color(rgb(t.text)).child("Add to a playlist"))
                                    .child(div().truncate().text_sm().text_color(rgb(t.text_dim)).child(title)),
                            )
                            .child(self.button("picker-close", "x", "Close", &[], false, cx, |odeion, _, _| odeion.add_to = None)),
                    )
                    .children(rows)
                    .child(new_row)
                    .child(
                        div()
                            .pt_2()
                            .font_family(MONO)
                            .text_xs()
                            .text_color(rgb(t.text_dim))
                            .child("j k move   Enter or a click adds   Esc closes"),
                    ),
            )
    }

    /// The open playlist's header: its name (renamed in place), how many songs and how
    /// long, and rename and delete buttons; delete asks once more.
    fn render_playlist(&self, i: usize, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let t = t();
        let named = self.playlists.get(i)?;
        let songs: Vec<&Track> = named.songs.iter().filter_map(|p| self.by_path.get(p).map(|&j| &self.tracks[j])).collect();
        let seconds = songs.iter().map(|t| t.seconds).sum::<Option<u64>>();
        let small = |id: &'static str, icon: &'static str, what: &'static str, act: fn(&mut Odeion)| {
            div()
                .id(id)
                .size(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .cursor_pointer()
                .hover(|d| d.bg(rgb(t.hover)))
                .child(ui::icon(icon, 14., t.text))
                .slow_tooltip(self.tip(what, &[]))
                .on_click(cx.listener(move |odeion, _, _, cx| {
                    act(odeion);
                    cx.notify();
                }))
        };
        let name = match &self.renaming_playlist {
            Some(typed) => div()
                .px_2()
                .rounded_md()
                .bg(rgb(t.raised))
                .text_3xl()
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rgb(t.text))
                .child(format!("{typed}▏")),
            None => div()
                .truncate()
                .text_3xl()
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rgb(t.text))
                .child(named.name.clone()),
        };
        let renaming = self.renaming_playlist.is_some();
        let actions = if renaming {
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(self.choice("playlist-rename-cancel", "Cancel", "Esc", t.text, cx, |odeion| odeion.renaming_playlist = None))
                .child(self.choice("playlist-rename-save", "Save", "Enter", t.accent_text, cx, |odeion| odeion.rename_playlist()))
        } else if self.deleting_playlist {
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .id("delete-for-good")
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .cursor_pointer()
                        .bg(rgb(t.danger_soft))
                        .text_sm()
                        .text_color(rgb(t.danger))
                        .hover(|d| d.bg(rgb(t.hover)))
                        .child("Delete for good")
                        .on_click(cx.listener(|odeion, _, _, cx| {
                            odeion.delete_playlist();
                            cx.notify();
                        })),
                )
                .child(small("delete-cancel", "x", "Keep it", |odeion| odeion.deleting_playlist = false))
        } else {
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(small("playlist-rename", "pencil", "Rename the playlist", |odeion| {
                    let name = odeion.playlist_view.and_then(|i| odeion.playlists.get(i)).map(|p| p.name.clone());
                    odeion.renaming_playlist = name;
                }))
                .child(small("playlist-delete", "trash-2", "Delete the playlist", |odeion| odeion.deleting_playlist = true))
        };
        Some(
            div()
                .flex()
                .items_end()
                .gap_5()
                .p_4()
                .rounded_lg()
                .bg(rgb(t.surface))
                .when(!renaming, |d| d.on_mouse_down(MouseButton::Right, opens_menu(|| Menu::shown(Shown::Playlist), cx)))
                // While renaming, a click anywhere else cancels, as Esc does.
                .when(renaming, |d| {
                    d.on_mouse_down_out(cx.listener(|odeion, _, _, cx| {
                        odeion.renaming_playlist = None;
                        cx.notify();
                    }))
                })
                .child(
                    div()
                        .size(px(88.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_md()
                        .bg(rgb(t.raised))
                        .child(ui::icon("list-music", 36., t.accent)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().font_family(MONO).text_xs().text_color(rgb(t.text_dim)).child("Playlist"))
                        .child(name)
                        .child(div().truncate().text_sm().text_color(rgb(t.text_dim)).child(ui::album_stats(songs.len(), seconds))),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_end()
                        .gap_2()
                        .child(actions)
                        .child(div().font_family(MONO).text_xs().text_color(rgb(t.text_dim)).child("Esc back")),
                ),
        )
    }

    /// The backing tracks' header, over their list: how many, how long, and the folders
    /// they come from.
    fn render_backing(&self) -> impl IntoElement {
        let t = t();
        let songs: Vec<&Track> =
            self.tracks.iter().filter(|t| self.is_backing(&t.path) && !self.variations.is_variation(&t.path)).collect();
        let seconds = songs.iter().map(|t| t.seconds).sum::<Option<u64>>();
        let folders: Vec<String> = self.settings.backing.iter().map(|f| tilde(f)).collect();
        // Without a folder the list below says how to add one.
        let from = (!folders.is_empty()).then(|| format!("From {}", empty::and(&folders)));
        div()
            .flex()
            .items_end()
            .gap_5()
            .p_4()
            .rounded_lg()
            .bg(rgb(t.surface))
            .child(
                div()
                    .size(px(88.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_md()
                    .bg(rgb(t.raised))
                    .child(ui::icon("audio-lines", 36., t.accent)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().truncate().text_3xl().font_weight(gpui::FontWeight::MEDIUM).text_color(rgb(t.text)).child(BACKING))
                    .child(div().truncate().text_sm().text_color(rgb(t.text_dim)).child(ui::album_stats(songs.len(), seconds)))
                    .children(from.map(|from| div().truncate().text_xs().text_color(rgb(t.text_dim)).child(from))),
            )
            .child(div().font_family(MONO).text_xs().text_color(rgb(t.text_dim)).child("Esc back"))
    }

    /// The open playlist's column headers, over its songs and lined up with their
    /// columns: a click sorts by one, again reverses, a third time back to the playlist's
    /// own order.
    fn render_columns(&self, compact: bool, cx: &mut Context<Self>) -> impl IntoElement {
        use library::Column;
        let t = t();
        let header = |column: Column, label: &'static str| {
            let sorted = self.playlist_sort.filter(|(c, _)| *c == column).map(|(_, reversed)| reversed);
            let tip = match sorted {
                None => format!("Sort by {}", label.to_lowercase()),
                Some(false) => "Reverse the order".into(),
                Some(true) => "Back to the playlist's own order".into(),
            };
            div()
                .id(("column", column as usize))
                .flex()
                .items_center()
                .gap_1()
                .cursor_pointer()
                .font_family(MONO)
                .text_xs()
                .text_color(rgb(if sorted.is_some() { t.text } else { t.text_dim }))
                .hover(|d| d.text_color(rgb(t.text)))
                .child(label)
                .children(sorted.map(|reversed| ui::icon(if reversed { "chevron-down" } else { "chevron-up" }, 12., t.accent)))
                .slow_tooltip(self.tip(&tip, &[]))
                .on_click(cx.listener(move |odeion, _, _, cx| {
                    odeion.sort_view(column);
                    cx.notify();
                }))
        };
        // The same widths as a playlist's song row, see `render_row`.
        div()
            .w_full()
            .h(px(24.))
            .flex_none()
            .px_3()
            .flex()
            .items_center()
            .gap_3()
            .child(div().w(px(40.)).flex_none())
            .child(div().flex_1().min_w_0().flex().gap_2().child(header(Column::Title, "Title")).child(header(Column::Artist, "Artist")))
            .child(div().flex_1().min_w_0().flex().child(header(Column::Album, "Album")))
            .child(div().w(px(36.)).flex_none())
            .child(div().w(px(52.)).flex_none().flex().justify_end().child(header(Column::Time, "Time")))
            .child(div().w(px(if compact { 176. } else { 212. })).flex_none())
    }

    fn toggle_eq_sheet(&mut self) {
        self.eq_naming = None;
        self.eq_sheet = match self.eq_sheet {
            Some(_) => None,
            None => Some(1),
        };
    }

    /// Changes the EQ and hands it to the audio; `keep` also saves it (a drag saves
    /// when it lets go).
    fn change_eq(&mut self, keep: bool, change: impl FnOnce(&mut crate::eq::Eq)) {
        change(&mut self.settings.eq);
        self.audio.set_eq(self.settings.eq);
        if keep {
            self.save_settings();
        }
    }

    /// Sets column `at` (preamp or band) to `db`; touching a band switches the EQ on.
    fn set_eq_column(&mut self, at: usize, db: i8, keep: bool) {
        self.change_eq(keep, |eq| {
            eq.on = true;
            eq.set(at, db);
        });
    }

    fn nudge_eq(&mut self, at: usize, by: i8) {
        self.change_eq(true, |eq| {
            eq.on = true;
            eq.nudge(at, by);
        });
    }

    fn eq_step(&mut self, forward: bool) {
        let preset = crate::eq::step(&self.settings.eq, &self.settings.eq_presets, forward);
        self.change_eq(true, |eq| eq.apply(&preset));
    }

    fn save_eq(&mut self, name: &str) {
        let eq = self.settings.eq;
        match crate::eq::save(&mut self.settings.eq_presets, name, &eq) {
            Ok(()) => {
                self.message = Some((format!("saved EQ preset {}", name.trim()), false));
                self.save_settings();
            }
            Err(e) => self.message = Some((e, true)),
        }
    }

    /// Saves the EQ under the name typed for it.
    fn save_eq_named(&mut self) {
        if let Some(name) = self.eq_naming.take() {
            self.save_eq(&name);
        }
    }

    fn remove_eq_preset(&mut self) {
        let eq = self.settings.eq;
        if let Some(name) = crate::eq::remove(&mut self.settings.eq_presets, &eq) {
            self.message = Some((format!("removed EQ preset {name}"), false));
            self.save_settings();
        }
    }

    /// A key on the EQ sheet: `h l` pick a column, `k j` move it a dB, `0` resets it,
    /// `n N` step through the presets, `e` on or off, `w` or ⌘S saves (typing a name,
    /// which ⌘S saves too), `x` removes a saved preset, Esc or Enter close.
    fn eq_key(&mut self, at: usize, k: &gpui::Keystroke, press: keys::Press, typed: Option<String>) {
        let save = press.cmd && k.key == "s";
        if let Some(name) = &mut self.eq_naming {
            match k.key.as_str() {
                "enter" => self.save_eq_named(),
                _ if save => self.save_eq_named(),
                "escape" => self.eq_naming = None,
                "backspace" => {
                    name.pop();
                }
                _ => {
                    if let Some(text) = typed {
                        name.push_str(&text);
                    }
                }
            }
            return;
        }
        if save {
            return self.name_eq_preset();
        }
        match (k.key.as_str(), press.shift) {
            ("escape" | "enter", _) => self.eq_sheet = None,
            ("left" | "h", _) => self.eq_sheet = Some(at.saturating_sub(1)),
            ("right" | "l", _) => self.eq_sheet = Some((at + 1).min(crate::eq::BANDS.len())),
            ("up" | "k", _) => self.nudge_eq(at, 1),
            ("down" | "j", _) => self.nudge_eq(at, -1),
            ("0", _) => self.set_eq_column(at, 0, true),
            ("n", shift) => self.eq_step(!shift),
            ("e", false) => self.change_eq(true, |eq| eq.on = !eq.on),
            ("w", false) => self.name_eq_preset(),
            ("x", false) => self.remove_eq_preset(),
            _ => {}
        }
    }

    /// Asks for the name to save the EQ under: the preset's own when it is a saved one.
    fn name_eq_preset(&mut self) {
        let name = crate::eq::name_of(&self.settings.eq, &self.settings.eq_presets);
        let saved = self.settings.eq_presets.iter().any(|p| p.name == name);
        self.eq_naming = Some(if saved { name } else { String::new() });
    }

    /// The EQ column at `y` on its track, in whole dB: the top is +12, the bottom -12.
    fn eq_drag_to(&mut self, at: usize, bounds: Bounds<Pixels>, y: Pixels, keep: bool) {
        let height = f32::from(bounds.size.height);
        if height > 0. {
            let fraction = (f32::from(y - bounds.origin.y) / height).clamp(0., 1.);
            let range = crate::eq::RANGE as f32;
            self.set_eq_column(at, (range - fraction * 2. * range).round() as i8, keep);
        }
    }

    /// The EQ: on or off, the preset by name (stepped with the arrows, saved, removed),
    /// and a vertical slider each for the preamp and the ten bands.
    fn render_eq_sheet(&self, at: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let t = t();
        let eq = self.settings.eq;
        let name = crate::eq::name_of(&eq, &self.settings.eq_presets);
        let saved = self.settings.eq_presets.iter().any(|p| p.name == name);
        let button = |id: &'static str, icon: &'static str, what: &'static str, act: fn(&mut Odeion)| {
            div()
                .id(id)
                .size(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .cursor_pointer()
                .hover(|d| d.bg(rgb(t.hover)))
                .child(ui::icon(icon, 14., t.text))
                .slow_tooltip(self.tip(what, &[]))
                .on_click(cx.listener(move |odeion, _, _, cx| {
                    act(odeion);
                    cx.notify();
                }))
        };
        let label = |i: usize| match i {
            0 => "pre".to_string(),
            n => {
                let hz = crate::eq::BANDS[n - 1];
                if hz >= 1000. { format!("{}k", hz / 1000.) } else { format!("{hz}") }
            }
        };
        let columns = (0..=crate::eq::BANDS.len()).map(|i| {
            let db = eq.get(i);
            let lit = i == at;
            let bounds: Rc<Cell<Bounds<Pixels>>> = Rc::default();
            let (drawn, pressed) = (bounds.clone(), bounds);
            let colour = if !eq.on { t.text_dim } else if lit { t.accent } else { t.text };
            // The fill runs from the middle (0 dB) to the value.
            let half = db.unsigned_abs() as f32 / crate::eq::RANGE as f32 / 2.;
            let fill = div().absolute().left(px(10.)).w(px(4.)).rounded_full().bg(rgb(colour)).h(relative(half));
            let fill = if db >= 0 { fill.bottom(relative(0.5)) } else { fill.top(relative(0.5)) };
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap_1()
                .when(i == 1, |d| d.ml_3())
                .child(
                    div()
                        .font_family(MONO)
                        .text_xs()
                        .text_color(rgb(if lit { t.accent_text } else { t.text_dim }))
                        .child(if db > 0 { format!("+{db}") } else { db.to_string() }),
                )
                .child(
                    div()
                        .id(("eq-track", i))
                        .relative()
                        .w(px(24.))
                        .h(px(160.))
                        .rounded_md()
                        .when(lit, |d| d.bg(rgb(t.selection)))
                        .cursor(gpui::CursorStyle::ResizeUpDown)
                        .child(canvas(move |b, _, _| drawn.set(b), |_, _, _, _| {}).absolute().size_full())
                        .child(div().absolute().left(px(11.)).top_0().bottom_0().w(px(2.)).bg(rgb(t.track)))
                        .child(div().absolute().left(px(4.)).w(px(16.)).h(px(1.)).top(relative(0.5)).bg(rgb(t.text_dim)))
                        .child(fill)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |odeion, e: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                odeion.eq_sheet = Some(i);
                                if e.click_count == 2 {
                                    // A double click puts it back to 0.
                                    odeion.set_eq_column(i, 0, true);
                                } else {
                                    odeion.eq_drag_to(i, pressed.get(), e.position.y, false);
                                    odeion.eq_drag = Some((i, pressed.clone()));
                                }
                                cx.notify();
                            }),
                        )
                        .on_scroll_wheel(cx.listener(move |odeion, e: &gpui::ScrollWheelEvent, _, cx| {
                            let dy = f32::from(e.delta.pixel_delta(px(20.)).y);
                            if dy != 0. {
                                odeion.nudge_eq(i, if dy < 0. { 1 } else { -1 });
                                cx.notify();
                            }
                        })),
                )
                .child(
                    div()
                        .font_family(MONO)
                        .text_xs()
                        .when(lit, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                        .text_color(rgb(if lit { t.accent_text } else { t.text_dim }))
                        .child(label(i)),
                )
        });
        let columns: Vec<_> = columns.collect();
        let preset_row = match &self.eq_naming {
            // A click anywhere else cancels, as Esc does.
            Some(typed) => div()
                .flex()
                .items_center()
                .gap_2()
                .on_mouse_down_out(cx.listener(|odeion, _, _, cx| {
                    odeion.eq_naming = None;
                    cx.notify();
                }))
                .child(div().text_sm().text_color(rgb(t.text_dim)).child("Save as"))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(rgb(t.raised))
                        .text_sm()
                        .text_color(rgb(t.text))
                        .child(format!("{typed}▏")),
                )
                .child(self.choice("eq-name-cancel", "Cancel", "Esc", t.text, cx, |odeion| odeion.eq_naming = None))
                .child(self.choice("eq-name-save", "Save", "Enter", t.accent_text, cx, |odeion| odeion.save_eq_named())),
            None => div()
                .flex()
                .items_center()
                .gap_1()
                .child(button("eq-prev", "chevron-left", "Previous preset", |odeion| odeion.eq_step(false)))
                .child(
                    div()
                        .w(px(150.))
                        .flex()
                        .justify_center()
                        .text_sm()
                        .text_color(rgb(if eq.on { t.text } else { t.text_dim }))
                        .child(name.clone()),
                )
                .child(button("eq-next", "chevron-right", "Next preset", |odeion| odeion.eq_step(true)))
                .child(div().flex_1())
                .child(button("eq-save", "bookmark-plus", "Save as a preset", |odeion| {
                    let name = crate::eq::name_of(&odeion.settings.eq, &odeion.settings.eq_presets);
                    let saved = odeion.settings.eq_presets.iter().any(|p| p.name == name);
                    odeion.eq_naming = Some(if saved { name } else { String::new() });
                }))
                .when(saved, |d| {
                    d.child(button("eq-remove", "bookmark-minus", "Remove this preset", |odeion| odeion.remove_eq_preset()))
                }),
        };
        overlay("eq-sheet")
            .on_click(cx.listener(|odeion, _, _, cx| {
                (odeion.eq_sheet, odeion.eq_naming) = (None, None);
                cx.notify();
            }))
            .child(
                div()
                    .id("eq")
                    .flex()
                    .flex_col()
                    .gap_4()
                    .p_5()
                    .rounded_lg()
                    .bg(rgb(t.surface))
                    .border_1()
                    .border_color(rgb(t.border))
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(ui::icon("sliders-vertical", 16., t.accent))
                            .child(div().flex_1().text_color(rgb(t.text)).child("EQ"))
                            .child(
                                div()
                                    .id("eq-on")
                                    .h(px(HIT))
                                    .min_w(px(36.))
                                    .px_2()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .font_family(MONO)
                                    .text_xs()
                                    .bg(rgb(t.raised))
                                    .map(|d| lit_cues(d, eq.on))
                                    .when(eq.on, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                                    .text_color(rgb(if eq.on { t.accent_text } else { t.text_dim }))
                                    .hover(|d| d.bg(rgb(t.hover)))
                                    .child(if eq.on { "on" } else { "off" })
                                    .slow_tooltip(self.tip("EQ on or off (e)", &[]))
                                    .on_click(cx.listener(|odeion, _, _, cx| {
                                        odeion.change_eq(true, |eq| eq.on = !eq.on);
                                        cx.notify();
                                    })),
                            )
                            .child(self.tool("eq-close", "x", "Close", Action::EqSheet, false, cx)),
                    )
                    .child(preset_row)
                    .child(div().flex().items_end().gap_2().children(columns))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .font_family(MONO)
                            .text_xs()
                            .text_color(rgb(t.text_dim))
                            .child("drag or scroll a band, double-click it for 0, click outside to close")
                            .child(keys::on_this_system(match self.vim() {
                                true => "h l band   k j ±1 dB   0 reset   n N preset   e on/off   w save   x remove   Esc close",
                                false => "← → band   ↑ ↓ ±1 dB   0 reset   n N preset   e on/off   ⌘S save   x remove   Esc close",
                            }).into_owned()),
                    ),
            )
    }

    fn nudge_trainer(&mut self, field: crate::trainer::Field, up: bool) {
        self.settings.trainer.nudge(field, up);
        self.save_settings();
    }

    /// The trainer's settings: from, to, step and how many repeats between steps, each
    /// with − and + buttons. `j k` pick one, `h l` change it, Enter or Esc close.
    fn render_trainer_sheet(&self, at: usize, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::trainer::{FIELDS, Field};
        let t = t();
        let trainer = self.settings.trainer;
        let rows = FIELDS.iter().enumerate().map(|(i, &field)| {
            let (label, value) = match field {
                Field::From => ("Start at", format!("{}%", trainer.get(field))),
                Field::To => ("Speed up to", format!("{}%", trainer.get(field))),
                Field::Step => ("Faster by", format!("{}%", trainer.get(field))),
                Field::Every => ("Every", format!("{} repeats", trainer.get(field))),
            };
            let button = |id: &'static str, icon: &'static str, up: bool| {
                div()
                    .id((id, i))
                    .size(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(t.hover)))
                    .child(ui::icon(icon, 14., t.text))
                    .on_click(cx.listener(move |odeion, _, _, cx| {
                        odeion.trainer_sheet = Some(i);
                        odeion.nudge_trainer(field, up);
                        cx.notify();
                    }))
            };
            div()
                .h(px(36.))
                .px_3()
                .flex()
                .items_center()
                .gap_2()
                .rounded_md()
                .map(|d| selected_cues(d, i == at))
                .child(
                    div()
                        .flex_1()
                        .text_sm()
                        .when(i == at, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                        .text_color(rgb(t.text))
                        .child(label),
                )
                .child(button("trainer-down", "minus", false))
                .child(div().w(px(84.)).flex().justify_center().font_family(MONO).text_sm().child(value))
                .child(button("trainer-up", "plus", true))
        });
        let rows: Vec<_> = rows.collect();
        overlay("trainer-sheet")
            .on_click(cx.listener(|odeion, _, _, cx| {
                odeion.trainer_sheet = None;
                cx.notify();
            }))
            .child(
                div()
                    .id("trainer-settings")
                    .w(px(400.))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_5()
                    .rounded_lg()
                    .bg(rgb(t.surface))
                    .border_1()
                    .border_color(rgb(t.border))
                    // A click inside the sheet is not a click outside it.
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        self.sheet_header(
                            "trending-up",
                            "Speed trainer",
                            self.button("trainer-close", "x", "Close", &[], false, cx, |odeion, _, _| odeion.trainer_sheet = None),
                        )
                        .pb_3(),
                    )
                    .children(rows)
                    .child(
                        div()
                            .pt_3()
                            .font_family(MONO)
                            .text_xs()
                            .text_color(rgb(t.text_dim))
                            .child(match self.vim() {
                                true => "j k pick   h l or − + change   Enter, Esc or a click outside close   t starts the trainer",
                                false => "↑ ↓ pick   ← → or − + change   Enter, Esc or a click outside close   t starts the trainer",
                            }),
                    ),
            )
    }

    /// The export sheet: a choice per row that applies (speed and pitch while they differ
    /// from the recording, stems for a stem set, the format), each a pair to pick from;
    /// Export asks where to save it.
    fn render_export_sheet(&self, sheet: &ExportSheet, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::export::{Format, Row};
        let t = t();
        let choices = self.settings.export;
        let rows: Vec<_> = self.export_rows().into_iter().enumerate().map(|(i, row)| {
            let (off, on) = match row {
                Row::Speed => ("As recorded".to_string(), format!("{}%, as you play it", self.speed.now())),
                Row::Pitch => ("As recorded".to_string(), crate::speed::pitch_label(self.speed.pitch())),
                Row::Stems => ("All at full level".to_string(), "As you hear them".to_string()),
                Row::Format => (Format::Mp3.name().to_string(), Format::Ogg.name().to_string()),
            };
            let picked = choices.get(row);
            let option = |label: String, value: bool| {
                let lit = picked == value;
                div()
                    .id(("export-option", i * 2 + value as usize))
                    .h(px(28.))
                    .px_3()
                    .flex()
                    .items_center()
                    .rounded_md()
                    .text_sm()
                    .map(|d| lit_cues(d, lit))
                    .when(!lit, |d| d.cursor_pointer().hover(|d| d.bg(rgb(t.hover))))
                    .text_color(rgb(if lit { t.accent_text } else { t.text_dim }))
                    .child(label)
                    .on_click(cx.listener(move |odeion, _, _, cx| {
                        odeion.export_at(i);
                        odeion.settings.export.set(row, value);
                        cx.notify();
                    }))
            };
            div()
                .h(px(40.))
                .px_3()
                .flex()
                .items_center()
                .gap_2()
                .rounded_md()
                .map(|d| selected_cues(d, i == sheet.at))
                .child(
                    div()
                        .flex_1()
                        .text_sm()
                        .when(i == sheet.at, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                        .text_color(rgb(t.text))
                        .child(row.label()),
                )
                .child(option(off, false))
                .child(option(on, true))
        }).collect();
        let what = format!("{} to {}, once", ui::clock(sheet.start), ui::clock(sheet.end));
        overlay("export-sheet")
            .on_click(cx.listener(|odeion, _, _, cx| {
                odeion.export_sheet = None;
                cx.notify();
            }))
            .child(
                div()
                    .id("export")
                    .w(px(480.))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_5()
                    .rounded_lg()
                    .bg(rgb(t.surface))
                    .border_1()
                    .border_color(rgb(t.border))
                    // A click inside the sheet is not a click outside it.
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        self.sheet_header(
                            "audio-waveform",
                            &format!("Export {}", sheet.part),
                            self.button("export-close", "x", "Close", &[], false, cx, |odeion, _, _| odeion.export_sheet = None),
                        )
                        .pb_1(),
                    )
                    .child(div().pb_3().text_sm().text_color(rgb(t.text_dim)).child(what))
                    .children(rows)
                    .child(
                        div()
                            .pt_4()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .font_family(MONO)
                                    .text_xs()
                                    .text_color(rgb(t.text_dim))
                                    .child(if self.vim() { "j k pick   h l change" } else { "↑ ↓ pick   ← → change" }),
                            )
                            .child(self.choice("export-cancel", "Cancel", "Esc", t.text, cx, |odeion| odeion.export_sheet = None))
                            .child(
                                self.choice("export-go", "Export…", "Enter", t.accent_text, cx, |_| {})
                                    .on_click(cx.listener(|odeion, _, _, cx| odeion.start_export(cx))),
                            ),
                    ),
            )
    }

    /// The dialog naming the loop as a region (`r`), or renaming a section from its menu:
    /// typing goes to the name, Enter saves (an empty name saves one saying where it is),
    /// Esc or a click outside cancels.
    fn render_naming(&self, name: String, cx: &mut Context<Self>) -> impl IntoElement {
        let t = t();
        let looping = self.audio.looping;
        // From a section's menu, that section; otherwise the loop, maybe a section already.
        let section = self.renaming.zip(self.recording()).and_then(|(i, r)| self.regions.of(&r).get(i).cloned());
        let where_ = match (&section, &self.marking) {
            (_, Some((_, at))) => ui::clock(*at),
            (Some(s), _) => s.label(),
            _ => looping
                .end
                .map(|end| Region::default_name(looping.start.unwrap_or_default(), end))
                .unwrap_or_default(),
        };
        let renaming = section.is_some()
            || (self.marking.is_none() && self.recording().is_some_and(|r| self.regions.matching(&r, looping).is_some()));
        let action = |id: &'static str, label: &'static str, key: &'static str, primary: bool| {
            div()
                .id(id)
                .h(px(34.))
                .px_3()
                .flex()
                .items_center()
                .gap_2()
                .rounded_md()
                .cursor_pointer()
                .bg(rgb(t.raised))
                .map(|d| lit_cues(d, primary))
                .hover(|d| d.bg(rgb(t.hover)))
                .text_sm()
                .when(primary, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                .text_color(rgb(if primary { t.accent_text } else { t.text }))
                .child(label)
                .child(div().font_family(MONO).text_xs().text_color(rgb(t.text_dim)).child(key))
        };
        overlay("naming")
            .on_click(cx.listener(|odeion, _, _, cx| {
                (odeion.naming, odeion.renaming, odeion.marking) = (None, None, None);
                cx.notify();
            }))
            .child(
                div()
                    .id("naming-sheet")
                    .w(px(440.))
                    .flex()
                    .flex_col()
                    .gap_4()
                    .p_5()
                    .rounded_lg()
                    .bg(rgb(t.surface))
                    .border_1()
                    .border_color(rgb(t.border))
                    // A click inside the dialog is not a click outside it.
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(ui::icon("bookmark-plus", 16., t.section))
                            .child(div().text_color(rgb(t.text)).child(if renaming { "Rename this section" } else if self.marking.is_some() { "Name this section start" } else { "Name this section" }))
                            .child(div().flex_1())
                            .child(div().font_family(MONO).text_xs().text_color(rgb(t.loop_text)).child(where_.clone())),
                    )
                    .child(
                        div()
                            .h(px(40.))
                            .px_3()
                            .flex()
                            .items_center()
                            .rounded_md()
                            .bg(rgb(t.bg))
                            .border_1()
                            .border_color(rgb(t.focus))
                            .text_color(rgb(t.text))
                            .child(name.clone())
                            .child(div().ml(px(1.)).w(px(2.)).h(px(20.)).bg(rgb(t.accent)))
                            .when(name.is_empty(), |d| {
                                d.child(div().ml_2().text_color(rgb(t.text_dim)).child(where_.clone()))
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(action("naming-cancel", "Cancel", "Esc", false).on_click(cx.listener(|odeion, _, _, cx| {
                                (odeion.naming, odeion.renaming, odeion.marking) = (None, None, None);
                                cx.notify();
                            })))
                            .child(action("naming-save", "Save", "Enter", true).on_click(cx.listener(|odeion, _, _, cx| {
                                odeion.name_region();
                                cx.notify();
                            }))),
                    ),
            )
    }

    /// The artist view's header: their albums' covers, their name, and how much there is.
    /// The sidebar: places in the list (the mouse's way out of an album or artist view)
    /// and the queue. Collapsed, as in VS Code, only their icons stay.
    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = t();
        let open = self.sidebar;
        let full = self.browsing();
        let backing = self.backing_view && !self.practice && self.album.is_none() && self.artist.is_none();
        let place = |id: &'static str,
                     icon: &'static str,
                     label: &'static str,
                     lit: bool,
                     to: Place,
                     tip: &[Action],
                     cx: &mut Context<Self>| {
            div()
                .id(id)
                .h(px(38.))
                .px_2()
                .flex()
                .items_center()
                .when(!open, |d| d.justify_center())
                .gap_2()
                .rounded_md()
                .cursor_pointer()
                .text_sm()
                .when(lit, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                .text_color(rgb(if lit { t.accent_text } else { t.text }))
                .map(|d| lit_cues(d, lit))
                .hover(|d| d.bg(rgb(t.hover)))
                .child(ui::icon(icon, 16., if lit { t.accent } else { t.text_dim }))
                .when(open, |d| d.child(div().truncate().child(label)))
                .slow_tooltip(self.tip(
                    match to {
                        Place::Library => "The full list",
                        Place::Favourites => "The favourites; right-click to play or shuffle them",
                        Place::Backing => "Backing tracks, kept out of the library: their folders are in settings",
                        Place::Playing => "The playing song",
                    },
                    tip,
                ))
                .on_click(cx.listener(move |odeion, _, _, cx| {
                    odeion.go_to(to);
                    cx.notify();
                }))
        };
        // The open album or artist view, under Library, with an × that leaves it.
        let view = |id: &'static str, label: String, leave: Action, cx: &mut Context<Self>| {
            div()
                .h(px(28.))
                .pl(px(30.))
                .pr_1()
                .flex()
                .items_center()
                .gap_1()
                .rounded_md()
                .text_sm()
                .bg(rgb(t.accent_soft))
                .text_color(rgb(t.accent_text))
                .child(div().flex_1().min_w_0().truncate().child(label))
                .child(self.tool(id, "x", "Back to the full list", leave, false, cx).h(px(HIT)).w(px(HIT)))
        };
        let toggle = self
            .tool("sidebar", "panel-left", if open { "Collapse the sidebar" } else { "Open the sidebar" }, Action::Sidebar, false, cx)
            .h(px(26.));
        if !open {
            // The queue's icon opens the sidebar, with its count beside it.
            let queue = div()
                .id("open-queue")
                .h(px(38.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .rounded_md()
                .cursor_pointer()
                .hover(|d| d.bg(rgb(t.hover)))
                .child(ui::icon("list-plus", 14., if self.queue.is_empty() { t.text_dim } else { t.accent }))
                .when(!self.queue.is_empty(), |d| {
                    d.child(div().font_family(MONO).text_xs().text_color(rgb(t.accent_text)).child(self.queue.len().to_string()))
                })
                .slow_tooltip(self.tip("The queue", &[Action::QueueFocus]))
                .on_click(cx.listener(|odeion, _, _, cx| {
                    odeion.sidebar = true;
                    cx.notify();
                }));
            return div()
                .w(px(44.))
                .flex_none()
                .flex()
                .flex_col()
                .items_center()
                .gap_1()
                .p_1()
                .rounded_lg()
                .bg(rgb(t.surface))
                .child(toggle)
                .child(div().w_full().flex().flex_col().gap_0p5().children([
                    place("go-library", "music", "Library", full, Place::Library, &[Action::Clear], cx),
                    place("go-favourites", "star", "Favourites", false, Place::Favourites, &[], cx)
                        .on_mouse_down(MouseButton::Right, opens_menu(Menu::favourites, cx)),
                    place("go-backing", "audio-lines", BACKING, backing, Place::Backing, &[], cx),
                    place("go-playing", "audio-waveform", "Now playing", false, Place::Playing, &[Action::ToPlaying], cx),
                ]))
                .child(div().w_full().h(px(1.)).bg(rgb(t.border)))
                .child(
                    div()
                        .id("open-playlists")
                        .w_full()
                        .h(px(38.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_md()
                        .cursor_pointer()
                        .hover(|d| d.bg(rgb(t.hover)))
                        .child(ui::icon("list-music", 16., if self.playlist_view.is_some() { t.accent } else { t.text_dim }))
                        .slow_tooltip(self.tip("Playlists", &[]))
                        .on_click(cx.listener(|odeion, _, _, cx| {
                            odeion.sidebar = true;
                            cx.notify();
                        })),
                )
                .child(div().w_full().child(queue))
                .into_any_element();
        }
        let open_list = self.playlist_view.filter(|_| !self.practice && self.album.is_none() && self.artist.is_none());
        let lists: Vec<_> = self
            .playlists
            .all()
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let on = open_list == Some(i);
                let count = p.songs.iter().filter(|s| self.by_path.contains_key(*s)).count();
                div()
                    .id(("playlist", i))
                    .h(px(38.))
                    .flex_none()
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_md()
                    .cursor_pointer()
                    .text_sm()
                    .when(on, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                    .text_color(rgb(if on { t.accent_text } else { t.text }))
                    .map(|d| lit_cues(d, on))
                    .hover(|d| d.bg(rgb(t.hover)))
                    .child(ui::icon("list-music", 16., if on { t.accent } else { t.text_dim }))
                    .child(div().flex_1().min_w_0().truncate().child(p.name.clone()))
                    .child(div().font_family(MONO).text_xs().text_color(rgb(t.text_dim)).child(count.to_string()))
                    .slow_tooltip(self.tip("Open it, or drop songs on it to add them; right-click to play, rename or delete it", &[]))
                    .on_click(cx.listener(move |odeion, _, _, cx| {
                        odeion.open_playlist(i);
                        cx.notify();
                    }))
                    // A song dragged from the list and dropped here goes in.
                    .drag_over::<DraggedSong>(move |style, _, _, _| style.bg(rgb(t.accent_soft)).border_1().border_color(rgb(t.focus)))
                    .on_drop(cx.listener(move |odeion, dragged: &DraggedSong, _, cx| {
                        odeion.add_songs(i, std::slice::from_ref(&dragged.song));
                        cx.notify();
                    }))
                    .on_mouse_down(MouseButton::Right, opens_menu(move || Menu::playlist(i), cx))
            })
            .collect();
        let lit = self.queued_at();
        let keyboard = self.settings.keyboard;
        let rows: Vec<_> = self
            .queue
            .songs()
            .iter()
            .enumerate()
            .filter_map(|(i, path)| {
                let track = self.track_at(path)?;
                let on = lit == Some(i);
                let button = |id: &'static str, icon: &'static str, what: &'static str, act: fn(&mut Odeion, usize)| {
                    div()
                        .id((id, i))
                        .size(px(HIT))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_md()
                        .cursor_pointer()
                        .hover(|d| d.bg(rgb(t.hover)))
                        .child(ui::icon(icon, 13., t.text))
                        .slow_tooltip(self.tip(what, &[]))
                        .on_click(cx.listener(move |odeion, _, _, cx| {
                            cx.stop_propagation();
                            act(odeion, i);
                            cx.notify();
                        }))
                };
                Some(
                    div()
                        .id(("queued", i))
                        .group("queue-row")
                        .relative()
                        .px_1()
                        .py_1()
                        .flex()
                        .items_center()
                        .gap_2()
                        .rounded_md()
                        .cursor_pointer()
                        .map(|d| selected_cues(d, on))
                        .when(!on, |d| d.hover(|d| d.bg(rgb(t.hover))))
                        // Its buttons show only under the pointer, so the tooltip says so.
                        .slow_tooltip(self.tip("Click to play it now; to the top and remove at its right; right-click for more", &[]))
                        .on_click(cx.listener(move |odeion, _, _, cx| {
                            odeion.play_queued(i);
                            cx.notify();
                        }))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |odeion, e: &MouseDownEvent, _, cx| {
                                odeion.menu = Some((Menu::queued(i), e.position));
                                cx.notify();
                            }),
                        )
                        .child(cover(track.cover.clone(), 34.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .line_height(relative(1.3))
                                .child(
                                    div()
                                        .truncate()
                                        .text_sm()
                                        .when(on, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                                        .text_color(rgb(t.text))
                                        .child(track.title.clone()),
                                )
                                .child(div().truncate().text_xs().text_color(rgb(t.text_dim)).child(track.artist.clone())),
                        )
                        // Over the text's end, only while hovered or highlighted, so
                        // titles use the whole width otherwise.
                        .child(
                            div()
                                .absolute()
                                .right_1()
                                .top_0()
                                .bottom_0()
                                .flex()
                                .items_center()
                                .gap_0p5()
                                .pl_2()
                                .bg(rgb(if on { t.selection } else { t.hover }))
                                .when(!on, |d| d.opacity(0.).group_hover("queue-row", |s| s.opacity(1.)))
                                .child(button("queue-top", "arrow-up-to-line", "To the top", |odeion, i| odeion.queue.to_top(i)))
                                .child(button("queue-remove", "x", "Remove from the queue", |odeion, i| {
                                    odeion.queue.remove(i);
                                })),
                        ),
                )
            })
            .collect();
        div()
            .w(px(260.))
            .flex_none()
            .flex()
            .flex_col()
            .gap_4()
            .p_2()
            .rounded_lg()
            .bg(rgb(t.surface))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(div().flex().items_center().justify_between().px_1().text_sm().text_color(rgb(t.text_dim)).child("Collection").child(toggle))
                    .child(place("go-library", "music", "Library", full, Place::Library, &[Action::Clear], cx))
                    .children(self.album.as_ref().filter(|_| !self.practice).map(|a| {
                        let name = if a.album.is_empty() { "Unknown album".into() } else { a.album.clone() };
                        view("leave-album", name, Action::Album, cx)
                    }))
                    .children(
                        self.artist
                            .as_ref()
                            .filter(|_| !self.practice)
                            .map(|a| view("leave-artist", a.artist.clone(), Action::Artist, cx)),
                    )
                    .child(
                        place("go-favourites", "star", "Favourites", false, Place::Favourites, &[], cx)
                            .on_mouse_down(MouseButton::Right, opens_menu(Menu::favourites, cx)),
                    )
                    .child(place("go-backing", "audio-lines", BACKING, backing, Place::Backing, &[], cx))
                    .when(self.now.is_some(), |d| {
                        d.child(place("go-playing", "audio-waveform", "Now playing", false, Place::Playing, &[Action::ToPlaying], cx))
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .h(px(24.))
                            .px_1()
                            .flex()
                            .items_center()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_sm()
                            .text_color(rgb(t.text_dim))
                            .child("Playlists"),
                    )
                    .when(lists.is_empty(), |d| {
                        d.child(div().px_1().text_xs().text_color(rgb(t.text_dim)).child(format!(
                            "{} adds the highlighted song to one",
                            keys::keys_for(Action::AddToPlaylist, keys::Mode::Library, keyboard).join(" ")
                        )))
                    })
                    .id("sidebar-playlists")
                    .max_h(relative(0.32))
                    .overflow_y_scroll()
                    .children(lists),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .h(px(24.))
                            .px_1()
                            .flex()
                            .items_center()
                            .gap_2()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_sm()
                            .text_color(rgb(if self.queue_at.is_some() { t.accent_text } else { t.text_dim }))
                            .child(div().flex_1().child(match self.queue.len() {
                                0 => "Queue".to_string(),
                                n => format!("Queue  {n}"),
                            }))
                            // Clearing asks once more: "clear all", or keep it.
                            .when(!self.queue.is_empty(), |d| {
                                let text = |id: &'static str, label: &'static str, colour: u32, click: fn(&mut Odeion)| {
                                    div()
                                        .id(id)
                                        .h(px(HIT))
                                        .px_1()
                                        .flex()
                                        .items_center()
                                        .rounded_md()
                                        .cursor_pointer()
                                        .text_color(rgb(colour))
                                        .hover(|d| d.bg(rgb(t.hover)))
                                        .child(label)
                                        .on_click(cx.listener(move |odeion, _, _, cx| {
                                            click(odeion);
                                            cx.notify();
                                        }))
                                };
                                match self.clearing_queue {
                                    true => d
                                        .child(text("queue-clear-all", "clear all", t.danger, |odeion| {
                                            (odeion.queue, odeion.queue_at, odeion.clearing_queue) = (Queue::default(), None, false);
                                        }))
                                        .child(text("queue-keep", "keep", t.text, |odeion| odeion.clearing_queue = false)),
                                    false => d.child(text("queue-clear", "clear", t.text_dim, |odeion| odeion.clearing_queue = true)),
                                }
                            }),
                    )
                    .when(self.queue.is_empty(), |d| {
                        d.child(
                            div()
                                .px_1()
                                .text_xs()
                                .text_color(rgb(t.text_dim))
                                .child(empty::queue_hint(self.first_key(Action::Queue(false), keys::Mode::Library))),
                        )
                    })
                    .child(div().id("queue").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().children(rows)),
            )
            .into_any_element()
    }

    fn render_artist(&self, of: &Track, cx: &mut Context<Self>) -> impl IntoElement {
        let t = t();
        let songs = self.same_kind(library::artist(&self.tracks, of), of);
        let seconds = songs.iter().map(|&i| self.tracks[i].seconds).sum::<Option<u64>>();
        // One cover per album, oldest first, as the rows below list them.
        let mut albums: Vec<&Track> = Vec::new();
        for &i in &songs {
            let t = &self.tracks[i];
            if albums.last().is_none_or(|a| a.album != t.album || a.path.parent() != t.path.parent()) {
                albums.push(t);
            }
        }
        let count = if albums.len() == 1 { "1 album".to_string() } else { format!("{} albums", albums.len()) };
        let about = format!("{count}, {}", ui::album_stats(songs.len(), seconds));
        div()
            .flex()
            .items_end()
            .gap_5()
            .p_4()
            .rounded_lg()
            .bg(rgb(t.surface))
            .on_mouse_down(MouseButton::Right, opens_menu(|| Menu::shown(Shown::Artist), cx))
            .child(div().flex().gap_2().children(albums.iter().take(4).map(|a| cover(a.cover.clone(), 96.))))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().font_family(MONO).text_xs().text_color(rgb(t.text_dim)).child("Artist"))
                    .child(
                        div()
                            .truncate()
                            .text_3xl()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rgb(t.text))
                            .child(if of.artist.is_empty() { "Unknown artist".into() } else { of.artist.clone() }),
                    )
                    .child(div().truncate().text_sm().text_color(rgb(t.text_dim)).child(about)),
            )
            .child(
                div()
                    .flex_none()
                    .font_family(MONO)
                    .text_xs()
                    .text_color(rgb(t.text_dim))
                    .child(format!("{} back", keys::keys_for(Action::Artist, keys::Mode::Library, Keyboard::Mac).join(" "))),
            )
    }

    /// The sort order's settings row: its fields as chips in order, each dragged to
    /// another place, turned around by a click on its A–Z, taken out by its ×; below
    /// them the fields to add, by a click or a drag into place (and a field dragged there
    /// is taken out). Every change sorts the library at once and is kept.
    fn render_sort_row(&self, prefs: &Prefs, lit: bool, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = t();
        let used = self.order.0.len();
        let unused = self.order.unused();
        let fields: Vec<Field> = self.order.0.iter().map(|k| k.field).collect();
        let fields_now = fields.clone();
        let (focus, soft) = (t.focus, t.accent_soft);
        let picked = |chip: usize| lit && prefs.chip == chip;
        let caption = |text: &'static str| div().flex_none().text_xs().text_color(rgb(t.text_dim)).child(text);
        let chip = |id: (&'static str, usize), on: bool| {
            div()
                .id(id)
                .h(px(28.))
                .flex()
                .items_center()
                .gap_1()
                .rounded_md()
                .border_1()
                .border_color(rgb(if on { t.accent } else { t.border }))
                .cursor(gpui::CursorStyle::OpenHand)
        };
        let chips = self.order.0.iter().enumerate().map(|(i, &key)| {
            let fields = fields.clone();
            chip(("sort-field", i), picked(i))
                .pl_2()
                .pr_1()
                .bg(rgb(if picked(i) { t.accent_soft } else { t.raised }))
                .child(div().text_sm().text_color(rgb(t.text)).child(key.field.label()))
                .child(
                    div()
                        .id(("sort-way", i))
                        .px_1()
                        .rounded_sm()
                        .cursor_pointer()
                        .hover(|d| d.bg(rgb(t.hover)))
                        .font_family(MONO)
                        .text_xs()
                        .text_color(rgb(if key.reversed { t.accent_text } else { t.text_dim }))
                        .child(key.way())
                        .slow_tooltip(self.tip(format!("{}; click to turn it around", key.way_in_words()), &[]))
                        .on_click(cx.listener(move |odeion, _, _, cx| {
                            cx.stop_propagation();
                            odeion.change_order(|o| {
                                o.reverse(i);
                                i
                            });
                            cx.notify();
                        })),
                )
                .when(used > 1, |d| {
                    d.child(
                        div()
                            .id(("sort-remove", i))
                            .size(px(20.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_sm()
                            .cursor_pointer()
                            .hover(|d| d.bg(rgb(t.hover)))
                            .child(ui::icon("x", 12., t.text_dim))
                            .slow_tooltip(self.tip("Stop sorting by this", &[]))
                            .on_click(cx.listener(move |odeion, _, _, cx| {
                                cx.stop_propagation();
                                odeion.change_order(|o| {
                                    o.remove(i);
                                    i.min(o.0.len() - 1)
                                });
                                cx.notify();
                            })),
                    )
                })
                .on_click(cx.listener(move |odeion, _, _, cx| {
                    odeion.pref_go(Pref::Sort);
                    if let Some(prefs) = &mut odeion.prefs {
                        prefs.chip = i;
                    }
                    cx.notify();
                }))
                .on_drag(DraggedField(key.field), move |_, at, _, cx| {
                    cx.new(|_| SongGhost { title: key.field.label().into(), at })
                })
                // A line on the side it lands: after this field when it comes from the
                // left, before it otherwise.
                .drag_over::<DraggedField>(move |style, dragged, _, _| {
                    let line = rgb(focus);
                    match fields.iter().position(|f| *f == dragged.0) {
                        Some(from) if from == i => style,
                        Some(from) if from < i => style.border_r_2().border_color(line),
                        _ => style.border_l_2().border_color(line),
                    }
                })
                .on_drop(cx.listener(move |odeion, dragged: &DraggedField, _, cx| {
                    cx.stop_propagation();
                    let field = dragged.0;
                    odeion.change_order(|o| {
                        o.place(field, i);
                        i
                    });
                    cx.notify();
                }))
        });
        let adds = unused.iter().enumerate().map(|(j, &field)| {
            let at = used + j;
            chip(("sort-add", j), picked(at))
                .px_2()
                .when(picked(at), |d| d.bg(rgb(t.accent_soft)))
                .hover(|d| d.bg(rgb(t.hover)))
                .child(ui::icon("plus", 12., t.text_dim))
                .child(div().text_sm().text_color(rgb(t.text_dim)).child(field.label()))
                .slow_tooltip(self.tip("Sort by this too: click, or drag it into place", &[]))
                .on_click(cx.listener(move |odeion, _, _, cx| {
                    odeion.change_order(|o| {
                        o.place(field, usize::MAX);
                        o.0.len() - 1
                    });
                    cx.notify();
                }))
                .on_drag(DraggedField(field), move |_, at, _, cx| cx.new(|_| SongGhost { title: field.label().into(), at }))
        });
        let order_line = div()
            .id("sort-fields")
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1p5()
            .children(chips)
            // Dropped beside the fields rather than on one: last.
            .on_drop(cx.listener(|odeion, dragged: &DraggedField, _, cx| {
                let field = dragged.0;
                odeion.change_order(|o| {
                    o.place(field, usize::MAX);
                    o.0.len() - 1
                });
                cx.notify();
            }));
        let add_line = div()
            .id("sort-unused")
            .w_full()
            .flex()
            .items_center()
            .gap_3()
            .rounded_md()
            .child(caption("Add"))
            .child(div().flex_1().min_w_0().flex().flex_wrap().items_center().gap_1p5().children(adds))
            .drag_over::<DraggedField>(move |style, dragged, _, _| match used > 1 && fields_now.contains(&dragged.0) {
                true => style.bg(rgb(soft)),
                false => style,
            })
            // A field of the order dropped here is taken out.
            .on_drop(cx.listener(|odeion, dragged: &DraggedField, _, cx| {
                let field = dragged.0;
                odeion.change_order(|o| {
                    if let Some(i) = o.0.iter().position(|k| k.field == field) {
                        o.remove(i);
                    }
                    0
                });
                cx.notify();
            }));
        pref_row("pref-sort", lit)
            .flex_col()
            .items_start()
            .gap_3()
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_start()
                    .gap_3()
                    .child(pref_words(Pref::Sort, lit))
                    .when(self.order != Order::default(), |d| {
                        d.child(self.choice("sort-default", "Default", "", t.text, cx, |odeion| {
                            odeion.change_order(|o| {
                                *o = Order::default();
                                0
                            })
                        }))
                    }),
            )
            .child(order_line)
            .when(!unused.is_empty(), |d| d.child(add_line))
            .on_click(cx.listener(|odeion, _, _, cx| {
                odeion.pref_go(Pref::Sort);
                cx.notify();
            }))
            .into_any_element()
    }

    /// The ⌘, page, in place of the sidebar and the list: a rail of sections beside the
    /// open one's page, a card of rows per group, each row its name and a line about it
    /// with its control on the right (`prefs.rs` says what's where). Esc or ⌘, leaves it.
    fn render_prefs(&self, prefs: &Prefs, cx: &mut Context<Self>) -> impl IntoElement {
        let t = t();
        let rows = self.pref_rows();
        let picked = rows.get(prefs.row).copied().filter(|_| prefs.picker.is_none() && prefs.choosing.is_none());
        // A song counts for the deepest folder holding it, so a backing-track folder
        // inside the music folder takes its own.
        let counts = scan::per_root(&self.settings.roots(), &self.tracks);
        let mut page: Vec<gpui::AnyElement> = Vec::new();
        let mut n = 0;
        for group in prefs::groups(prefs.section, self.pref_layout()) {
            let mut card = div().flex().flex_col().rounded_lg().border_1().border_color(rgb(t.border)).overflow_hidden();
            for (r, &row) in group.rows.iter().enumerate() {
                let el = self.render_pref(row, n, picked == Some(row), prefs, &counts, cx);
                card = card.child(div().when(r > 0, |d| d.border_t_1().border_color(rgb(t.border))).child(el));
                n += 1;
            }
            page.push(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(t.text))
                                    .child(group.heading),
                            )
                            .when(!group.about.is_empty(), |d| {
                                d.child(div().text_xs().text_color(rgb(t.text_dim)).child(group.about))
                            }),
                    )
                    .child(card)
                    .into_any_element(),
            );
        }
        let rail = div()
            .w(px(184.))
            .flex_none()
            .flex()
            .flex_col()
            .gap_0p5()
            .p_3()
            .bg(rgb(t.bg))
            .border_r_1()
            .border_color(rgb(t.border))
            .child(
                div()
                    .px_2()
                    .pt_1()
                    .pb_3()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(t.text))
                    .child("Settings"),
            )
            .children(Section::ALL.iter().enumerate().map(|(i, &section)| {
                let on = section == prefs.section;
                div()
                    .id(("pref-section", i))
                    .h(px(32.))
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_md()
                    .cursor_pointer()
                    .when(on, |d| d.bg(rgb(t.raised)))
                    .when(!on, |d| d.hover(|d| d.bg(rgb(t.hover))))
                    .child(ui::icon(section.icon(), 14., if on { t.accent } else { t.text_dim }))
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .when(on, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                            .text_color(rgb(if on { t.text } else { t.text_dim }))
                            .child(section.label()),
                    )
                    .child(
                        div()
                            .font_family(MONO)
                            .text_xs()
                            .text_color(rgb(t.text_dim))
                            .child(keys::on_this_system(&format!("⌘{}", i + 1)).into_owned()),
                    )
                    .on_click(cx.listener(move |odeion, _, _, cx| {
                        odeion.pref_section(section);
                        cx.notify();
                    }))
            }));
        let vim = self.vim();
        let hint = match picked {
            _ if prefs.choosing.is_some() => "↑↓ move   Enter or a click plays through it   Esc closes",
            _ if prefs.picker.is_some() => "type to filter   ↑↓ or scroll to preview   Enter or a click keeps   Esc restores",
            Some(Pref::Sort) if vim => "h l pick   H L move   Enter turns around or adds   dd takes out   drag to reorder",
            Some(Pref::Sort) => "← → pick   ⇧← ⇧→ move   Enter turns around or adds   ⌫ takes out   drag to reorder",
            Some(row) if row.is_folder() && vim => "j k move   dd removes the folder   Tab or ⌘1–4 sections   Esc close",
            Some(row) if row.is_folder() => "↑↓ move   ⌫ removes the folder   Tab or ⌘1–4 sections   Esc close",
            _ if vim => "j k move   Enter or a click chooses   Tab or ⌘1–4 sections   Esc close",
            _ => "↑↓ move   Enter or a click chooses   Tab or ⌘1–4 sections   Esc close",
        };
        let hint = keys::on_this_system(hint).into_owned();
        let main = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .px_5()
                    .pt_4()
                    .pb_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().text_color(rgb(t.text_dim)).child("Settings /"))
                    .child(div().flex_1().text_color(rgb(t.text)).child(prefs.section.label()))
                    .child(self.tool("prefs-close", "x", "Close", Action::Settings, false, cx)),
            )
            // The groups keep a readable width in a wide window, centred as in T3 Code.
            .child(
                div()
                    .id("prefs-page")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_5()
                    .py_2()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_5()
                    .children(page.into_iter().map(|group| div().w_full().max_w(px(760.)).child(group))),
            )
            .child(div().px_5().py_3().font_family(MONO).text_xs().text_color(rgb(t.text_dim)).child(hint));
        div()
            .id("prefs")
            .flex_1()
            .min_h_0()
            .flex()
            .rounded_lg()
            .overflow_hidden()
            .bg(rgb(t.surface))
            .border_1()
            .border_color(rgb(t.border))
            .child(rail)
            .child(main)
    }

    /// Settings row `row`, the `n`th of its page.
    fn render_pref(&self, row: Pref, n: usize, lit: bool, prefs: &Prefs, counts: &[usize], cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = t();
        let select = move |odeion: &mut Odeion| odeion.pref_go(row);
        let folder = match row {
            Pref::Folder(i) => self.settings.folders.get(i).map(|f| (f, i, false)),
            Pref::Backing(i) => self.settings.backing.get(i).map(|f| (f, self.settings.folders.len() + i, true)),
            _ => None,
        };
        if let Some((folder, k, backing)) = folder {
            // A folder the last scan couldn't open says so, and why on hover.
            let unreadable = self.unreadable.iter().find(|(p, _)| p == folder).map(|(_, why)| why.clone());
            return pref_row(("pref-row", n), lit)
                .py_2()
                .child(ui::icon(if backing { "audio-lines" } else { "folder" }, 14., t.text_dim))
                .child(div().flex_1().min_w_0().truncate().font_family(MONO).text_sm().text_color(rgb(t.text)).child(tilde(folder)))
                .child(match unreadable {
                    Some(why) => div()
                        .id(("unreadable", k))
                        .flex_none()
                        .font_family(MONO)
                        .text_xs()
                        .text_color(rgb(t.danger))
                        .slow_tooltip(self.tip(format!("Can't read it: {why}"), &[]))
                        .child("can't read"),
                    None => div()
                        .id(("songs", k))
                        .flex_none()
                        .font_family(MONO)
                        .text_xs()
                        .text_color(rgb(t.text_dim))
                        .child(format!("{} {}", ui::count(counts.get(k).copied().unwrap_or(0)), if backing { "tracks" } else { "songs" })),
                })
                .child(
                    div()
                        .id(("remove", k))
                        .size(px(HIT))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_sm()
                        .slow_tooltip(self.tip("Remove this folder", &[]))
                        .hover(|d| d.bg(rgb(t.hover)))
                        .child(ui::icon("x", 14., t.text_dim))
                        .on_click(cx.listener(move |odeion, _, _, cx| {
                            cx.stop_propagation();
                            odeion.pref_go(row);
                            odeion.remove_folder_row(row);
                            cx.notify();
                        })),
                )
                .on_click(cx.listener(move |odeion, _, _, cx| {
                    select(odeion);
                    cx.notify();
                }))
                .into_any_element();
        }
        let value = |text: String| {
            div()
                .flex_none()
                .max_w(px(280.))
                .h(px(28.))
                .px_3()
                .flex()
                .items_center()
                .rounded_md()
                .border_1()
                .border_color(rgb(t.border))
                .bg(rgb(t.raised))
                .text_sm()
                .text_color(rgb(t.text))
                .child(div().truncate().child(text))
        };
        let setting = |shown: String| pref_row(("pref-row", n), lit).child(pref_words(row, lit)).child(value(shown));
        let system = prefs.system.as_ref().map_or("none".to_string(), |o| o.name.clone());
        match row {
            Pref::AddFolder | Pref::AddBacking => pref_row(("pref-row", n), lit)
                .py_2()
                .child(ui::icon("plus", 14., t.text_dim))
                .child(div().flex_1().text_sm().text_color(rgb(t.text_dim)).child(row.title()))
                .on_click(cx.listener(move |odeion, _, _, cx| {
                    select(odeion);
                    if row == Pref::AddBacking {
                        odeion.pick_backing(cx);
                    } else {
                        odeion.pick_folders(cx);
                    }
                    cx.notify();
                }))
                .into_any_element(),
            Pref::Sort => self.render_sort_row(prefs, lit, cx),
            Pref::Appearance => setting(match theme::is_own(&self.settings.theme) {
                true => self.settings.appearance.label().to_string(),
                false => "From the editor theme".to_string(),
            })
            .on_click(cx.listener(move |odeion, _, _, cx| {
                select(odeion);
                odeion.next_appearance(cx);
                cx.notify();
            }))
            .into_any_element(),
            Pref::Theme => {
                let name = match self.settings.theme.as_str() {
                    "" => theme::OWN.to_string(),
                    name if theme::is_own(name) => name.to_string(),
                    name => format!("{name} (editor theme)"),
                };
                let head = setting(name).on_click(cx.listener(move |odeion, _, _, cx| {
                    select(odeion);
                    odeion.open_picker(cx);
                    cx.notify();
                }));
                match &prefs.picker {
                    None => head.into_any_element(),
                    Some(picker) => div()
                        .flex()
                        .flex_col()
                        .child(head)
                        .child(self.render_theme_picker(picker, cx))
                        .into_any_element(),
                }
            }
            Pref::Keyboard => setting(if self.vim() { "Vim".to_string() } else { "Mac".to_string() })
                .on_click(cx.listener(move |odeion, _, _, cx| {
                    select(odeion);
                    odeion.toggle_keyboard();
                    cx.notify();
                }))
                .into_any_element(),
            Pref::Output => {
                let output = match (&self.settings.output, &prefs.chosen) {
                    (None, _) => format!("The system's, now {system}"),
                    (Some(_), Some(name)) => name.clone(),
                    (Some(_), None) => format!("Not connected; playing through {system}"),
                };
                let head = setting(output).on_click(cx.listener(move |odeion, _, _, cx| {
                    select(odeion);
                    odeion.open_outputs();
                    cx.notify();
                }));
                let list = match prefs.choosing {
                    None => None,
                    Some(_) if prefs.listing.is_some() => {
                        Some(div().px_4().pb_3().text_sm().text_color(rgb(t.text_dim)).child("Listing devices…"))
                    }
                    Some(at) => {
                        let entries = std::iter::once((format!("The system's output, now {system}"), None))
                            .chain(prefs.outputs.iter().map(|o| (o.name.clone(), Some(o.id.clone()))));
                        Some(div().px_2().pb_2().flex().flex_col().children(entries.enumerate().map(|(i, (name, id))| {
                            pick_item(("pick-output", i), i == at, "headphones", name)
                                .children((id == self.settings.output).then(|| ui::icon("check", 14., t.text_dim)))
                                .on_click(cx.listener(move |odeion, _, _, cx| {
                                    odeion.choose_output(i);
                                    cx.notify();
                                }))
                        })))
                    }
                };
                div().flex().flex_col().child(head).children(list).into_any_element()
            }
            Pref::DataFolder => {
                let data = state::data_dir();
                setting(if custom_data_dir() { tilde(&data) } else { format!("The default, {}", tilde(&data)) })
                    .on_click(cx.listener(move |odeion, _, _, cx| {
                        select(odeion);
                        odeion.pick_data_dir(cx);
                        cx.notify();
                    }))
                    .into_any_element()
            }
            Pref::DefaultDataFolder => pref_row(("pref-row", n), lit)
                .child(pref_words(row, lit))
                .on_click(cx.listener(move |odeion, _, _, cx| {
                    select(odeion);
                    odeion.switch_data_dir(None, cx);
                }))
                .into_any_element(),
            Pref::Folder(_) | Pref::Backing(_) => div().into_any_element(),
        }
    }

    /// The theme picker open under its row: a filter, then the themes, Odeion's own first.
    fn render_theme_picker(&self, picker: &Picker, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = t();
        let shown = picker.shown();
        let editors: Vec<bool> = shown.iter().map(|t| t.editor).collect();
        let first = picker.selected.saturating_sub(PICKER_ROWS - 1);
        let heading = |text: &'static str| div().px_2().pt_2().pb_1().font_family(MONO).text_xs().text_color(rgb(t.text_dim)).child(text);
        div()
            .px_2()
            .pb_2()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(34.))
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_3()
                    .rounded_md()
                    .bg(rgb(t.bg))
                    .child(ui::icon("search", 14., t.accent))
                    .child(if picker.query.is_empty() {
                        div().text_sm().text_color(rgb(t.text_dim)).child("type to filter")
                    } else {
                        div().font_family(MONO).text_sm().text_color(rgb(t.text)).child(picker.query.clone())
                    }),
            )
                // The wheel moves the highlight, previewing as ↑↓ do, so every theme
                // can be reached with the mouse; a click keeps one.
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .on_scroll_wheel(cx.listener(|odeion, e: &gpui::ScrollWheelEvent, _, cx| {
                            let dy = f32::from(e.delta.pixel_delta(px(20.)).y);
                            let Some(picker) = odeion.prefs.as_mut().and_then(|p| p.picker.as_mut()) else { return };
                            let rows = ui::wheel_rows(&mut picker.wheel, dy, 20.);
                            let n = picker.shown().len();
                            if rows == 0 || n == 0 {
                                return;
                            }
                            picker.selected = (picker.selected as i64 + rows as i64).clamp(0, n as i64 - 1) as usize;
                            if let Some(t) = picker.highlighted() {
                                theme::set_active(t.clone());
                            }
                            cx.notify();
                        }))
                        .children(shown.into_iter().enumerate().skip(first).take(PICKER_ROWS).flat_map(|(i, theme)| {
                            let chosen = theme.clone();
                            // Odeion's own first, the editor themes under a heading of their own.
                            let heading = (theme.editor && (i == first || !editors[i - 1]))
                                .then(|| heading("Editor themes (experimental)").into_any_element());
                            let row = pick_item(("pick", i), i == picker.selected, "palette", theme.name.clone())
                                .children((theme.saved() == self.settings.theme).then(|| ui::icon("check", 14., t.text_dim)))
                                .on_click(cx.listener(move |odeion, _, _, cx| {
                                    odeion.keep_theme(chosen.clone(), cx);
                                    cx.notify();
                                }))
                                .into_any_element();
                            heading.into_iter().chain([row])
                        })),
                )
                .into_any_element()
    }
}

/// A row of a settings card, lit while it's the highlighted one; its words and control
/// go in it.
fn pref_row(id: impl Into<gpui::ElementId>, lit: bool) -> Stateful<Div> {
    let t = t();
    div()
        .id(id)
        .w_full()
        .px_4()
        .py_3()
        .flex()
        .items_center()
        .gap_3()
        .cursor_pointer()
        .when(lit, |d| d.bg(rgb(t.selection)))
        .when(!lit, |d| d.hover(|d| d.bg(rgb(t.hover))))
}

/// A setting's name and the line saying what it does, on the left of its row.
fn pref_words(row: Pref, lit: bool) -> Div {
    let t = t();
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_0p5()
        .child(
            div()
                .text_sm()
                .when(lit, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                .text_color(rgb(t.text))
                .child(row.title()),
        )
        .when(!row.about().is_empty(), |d| d.child(div().text_xs().text_color(rgb(t.text_dim)).child(row.about())))
}

/// An entry of a picker open under its settings row (a theme, an output).
fn pick_item(id: (&'static str, usize), lit: bool, icon: &str, label: String) -> Stateful<Div> {
    let t = t();
    div()
        .id(id)
        .h(px(32.))
        .px_2()
        .flex()
        .items_center()
        .gap_3()
        .rounded_md()
        .cursor_pointer()
        .map(|d| selected_cues(d, lit))
        .when(!lit, |d| d.hover(|d| d.bg(rgb(t.hover))))
        .child(ui::icon(icon, 14., if lit { t.accent } else { t.text_dim }))
        .child(div().flex_1().min_w_0().truncate().text_sm().text_color(rgb(t.text)).child(label))
}

/// What a waveform strip draws: `from` to `to` of the song as RMS, the playhead and
/// loop on it, and in the overview the stretch the detail shows. The detail is scaled to
/// the song's loudest moment, so loudness compares across zooms; a contour (the
/// overview) to its own loudest column, so sections and breaks stand out.
#[derive(Clone)]
struct Painting {
    wave: Option<Rc<Wave>>,
    from: Duration,
    to: Duration,
    at: Duration,
    looping: crate::audio::Loop,
    boxed: Option<(Duration, Duration)>,
    contour: bool,
    /// Beat ticks behind the waveform, brighter while the grid is on.
    beats: Option<Rc<Beats>>,
    grid: bool,
    /// Where `o` plays from, drawn as a flag.
    marker: Option<Duration>,
    /// The sections' edges, drawn faintly through the detail, so where one starts and
    /// ends shows on the waveform itself.
    sections: Rc<Vec<Duration>>,
}

fn tint(color: u32, alpha: u8) -> gpui::Rgba {
    gpui::rgba((color << 8) | alpha as u32)
}

/// A lit control's cues: the soft accent fill and a 1px accent ring. Unlit, the ring is
/// there but unseen, so lighting a control moves nothing.
fn lit_cues<E: Styled>(e: E, lit: bool) -> E {
    let t = t();
    let e = e.border_1();
    if lit {
        e.bg(rgb(t.accent_soft)).border_color(rgb(t.accent))
    } else {
        e.border_color(gpui::transparent_black())
    }
}

/// A selected row's cues: the selection fill and a full 1px ring (no bar at its left
/// edge). Unselected, the ring is unseen, so selecting moves nothing.
fn selected_cues<E: Styled>(e: E, selected: bool) -> E {
    let t = t();
    let e = e.border_1();
    if selected {
        e.bg(rgb(t.selection)).border_color(rgb(t.selection_ring))
    } else {
        e.border_color(gpui::transparent_black())
    }
}

/// One bar per pixel: cheap enough to redraw every frame at any zoom.
fn paint_wave(strip: Strip, p: Painting) -> gpui::Canvas<()> {
    canvas(
        move |bounds, _, _| strip.set(bounds, p.from, p.to),
        move |bounds, _, window, _| {
            let t = t();
            let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            let span = (p.to - p.from).as_secs_f64();
            if span <= 0. || w <= 0. {
                return;
            }
            let x_of = |d: Duration| {
                let x = ((d.as_secs_f64() - p.from.as_secs_f64()) / span) as f32 * w;
                x.clamp(0., w)
            };
            let rect = |x: f32, y: f32, wd: f32, ht: f32| {
                Bounds::new(
                    point(bounds.origin.x + px(x), bounds.origin.y + px(y)),
                    size(px(wd), px(ht)),
                )
            };
            // GPUI draws plain quads without antialiasing, so an edge between device
            // pixels snaps to one, and a slowly moving edge (the overview's box and
            // playhead, about a pixel every quarter second) steps visibly. A pixel an
            // edge only partly covers is drawn at partial strength instead: it glides.
            let device = window.scale_factor();
            let soft = |window: &mut Window, a: f32, b: f32, y: f32, ht: f32, color: gpui::Rgba| {
                let (a, b) = (a * device, b * device);
                let mut paint = |from: f32, to: f32, cover: f32| {
                    if to > from && cover > 0. {
                        let partial = gpui::Rgba { a: color.a * cover, ..color };
                        window.paint_quad(fill(rect(from / device, y, (to - from) / device, ht), partial));
                    }
                };
                let (left, right) = (a.floor(), b.floor());
                if left == right {
                    paint(left, left + 1., b - a);
                } else {
                    paint(left, left + 1., left + 1. - a);
                    paint(left + 1., right, 1.);
                    paint(right, right + 1., b - right);
                }
            };
            // A loop switched off keeps its place, faded.
            let (region, edge) = if p.looping.off { (t.loop_fill_off, t.loop_edge_off) } else { (t.loop_fill, 0xff) };
            if let Some(end) = p.looping.end {
                let (a, b) = (x_of(p.looping.start.unwrap_or_default()), x_of(end));
                soft(window, a, b, 0., h, tint(t.loops, region));
            }
            // The stretch the detail shows: outlined, so it reads at a glance. In a
            // neutral, so on the waveform gold only ever means played.
            if let Some((from, to)) = p.boxed {
                let (a, b) = (x_of(from), x_of(to).max(x_of(from) + 2.));
                soft(window, a, b, 0., h, tint(t.text_dim, 0x20));
                for x in [a, b - 2.] {
                    soft(window, x, x + 2., 0., h, tint(t.text_dim, 0xff));
                }
                for y in [0., h - 2.] {
                    soft(window, a, b, y, 2., tint(t.text_dim, 0xff));
                }
            }
            // Beats as small chevrons pointing in from the top and bottom edges: a full
            // line through the waveform was too much.
            if let Some(beats) = &p.beats {
                let color = tint(t.text, if p.grid { 0xb0 } else { 0x38 });
                let first = beats.times.partition_point(|&b| b < p.from);
                let shown: Vec<Duration> =
                    beats.times[first..].iter().copied().take_while(|&b| b <= p.to).collect();
                // Zoomed far out, every second or fourth beat, so chevrons stay apart.
                let apart = |stride: usize| {
                    shown.len() < 2 || w / (shown.len() as f32 / stride as f32) >= 24.
                };
                let stride = [1, 2, 4, 8, 16].into_iter().find(|&n| apart(n)).unwrap_or(32);
                // Counted from the song's first beat, not the view's, so a scrolling view
                // keeps the same beats.
                let kept = shown.iter().enumerate().filter(|(i, _)| (first + i) % stride == 0);
                for (_, &beat) in kept {
                    let x = x_of(beat);
                    for row in 0..5 {
                        let half = (4 - row) as f32;
                        let row = row as f32;
                        window.paint_quad(fill(rect(x - half, row, half * 2. + 1., 1.), color));
                        window.paint_quad(fill(rect(x - half, h - 1. - row, half * 2. + 1., 1.), color));
                    }
                }
            }
            if let Some(wave) = &p.wave {
                let (behind, columns) = wave.columns(p.from, p.to, w as usize);
                let scale = if p.contour {
                    columns.iter().map(|c| c.rms()).fold(0., f32::max)
                } else {
                    wave.loudest()
                };
                let mid = h / 2.;
                // Whole device pixels, so a column never smears across two.
                let snap = |x: f32| (x * device).round() / device;
                let played = x_of(p.at);
                for (i, c) in columns.iter().enumerate() {
                    let x = snap(i as f32 - behind as f32);
                    if x >= w {
                        break;
                    }
                    let half = (c.rms() / scale.max(1e-6)).min(1.) * (mid - 2.);
                    let color = if x < played { t.wave_played } else { t.wave_unplayed };
                    let bar = rect(x.max(0.), mid - half, 1., (half * 2.).max(1.));
                    window.paint_quad(fill(bar, tint(color, 0xff)));
                }
            }
            for &edge in p.sections.iter().filter(|&&e| e >= p.from && e <= p.to) {
                let x = x_of(edge);
                soft(window, x, x + 1., 0., h, tint(t.section, 0x90));
            }
            // Each edge as soon as it is set, a start on its own too: a bracket, with ticks
            // at the top and bottom pointing into the loop. Three vertical lines, three
            // shapes: the loop's brackets, the marker's flag, the playhead's plain line.
            let tick = if h >= 60. { 6. } else { 4. };
            for (at, start) in [(p.looping.start, true), (p.looping.end, false)] {
                let Some(at) = at else { continue };
                let (x, colour) = (x_of(at), tint(t.loops, edge));
                soft(window, x - 1., x + 1., 0., h, colour);
                let (a, b) = if start { (x + 1., x - 1. + tick) } else { (x + 1. - tick, x - 1.) };
                for y in [0., h - 2.] {
                    soft(window, a, b, y, 2., colour);
                }
            }
            if let Some(m) = p.marker.filter(|m| *m >= p.from && *m <= p.to) {
                let x = x_of(m);
                soft(window, x - 1., x + 1., 0., h, tint(t.marker, 0xff));
                window.paint_quad(fill(rect(x + 1., 0., 7., 6.), tint(t.marker, 0xff)));
            }
            soft(window, x_of(p.at), x_of(p.at) + 1., 0., h, tint(t.playhead, 0xff));
        },
    )
}

/// Grips over the loop's edges and the marker on a strip showing `from` to `to`, as wide as a click
/// that grabs an edge: there the cursor becomes a resize arrow. The strip under them
/// still takes the press.
fn edge_grips(
    looping: crate::audio::Loop,
    marker: Option<Duration>,
    from: Duration,
    to: Duration,
    detail: bool,
) -> impl Iterator<Item = Div> {
    let span = (to.saturating_sub(from)).as_secs_f64();
    [(looping.start, "A"), (looping.end, "B"), (marker, "")]
        .into_iter()
        .filter_map(move |(at, label)| {
            let at = at.filter(|&e| span > 0. && e >= from && e <= to)?;
            let x = ((at - from).as_secs_f64() / span) as f32;
            Some(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(relative(x))
                    .ml(px(-GRAB))
                    .w(px(2. * GRAB))
                    .cursor(gpui::CursorStyle::ResizeLeftRight)
                    .when(detail && !label.is_empty(), |d| {
                        // Offset B vertically so even a short loop keeps two legible grips.
                        // Near a boundary only half of the 24 px grab area may be visible.
                        // Keep the entire label inside that same hit area.
                        let (left, width) = if x < 0.04 {
                            (GRAB, GRAB)
                        } else if x > 0.96 {
                            (0., GRAB)
                        } else {
                            (GRAB - 10., 20.)
                        };
                        d.child(
                            div()
                                .absolute()
                                .when(label == "A", |d| d.top_0())
                                .when(label == "B", |d| d.bottom_0())
                                .left(px(left))
                                .w(px(width))
                                .h(px(20.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_md()
                                .text_xs()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .bg(rgb(t().surface))
                                .border_1()
                                .border_color(rgb(t().loops))
                                .text_color(rgb(t().loop_text))
                                .opacity(if looping.off { 0.65 } else { 1. })
                                .child(label),
                        )
                    }),
            )
        })
}

/// How much of the neck the scales reference draws: the twelfth fret's double inlay
/// sits well inside it.
const FRETS: usize = 14;
const STRINGS: usize = 6;
const STRING_GAP: f32 = 32.;
/// Left of the nut, room for the open strings' dots; above, for the fret numbers.
const BOARD_LEFT: f32 = 44.;
const BOARD_TOP: f32 = 26.;
const DOT: f32 = 12.5;
/// A fret's width follows the room there is, between these.
const FRET_MIN: f32 = 34.;
const FRET_MAX: f32 = 58.;

/// Where a fret's middle is, and a string, on the scales reference's board.
fn fret_x(fret: usize, fret_w: f32) -> f32 {
    if fret == 0 { BOARD_LEFT - DOT - 8. } else { BOARD_LEFT + fret_w * (fret as f32 - 0.5) }
}

fn string_y(string: usize) -> f32 {
    BOARD_TOP + STRING_GAP * string as f32
}

/// The scale drawn across a standard-tuned neck, each note with its degree: roots
/// filled, thirds and fifths ringed. `theory::fretboard` says where every dot goes.
fn fretboard(scale: &crate::theory::scale::Scale, fret_w: f32) -> Div {
    let t = t();
    let right = BOARD_LEFT + fret_w * FRETS as f32;
    let bottom = string_y(STRINGS - 1);
    let inlays = [3, 5, 7, 9, 12];
    let board = canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let t = ui::t();
            let at = |x: f32, y: f32, w: f32, h: f32| {
                Bounds::new(point(bounds.origin.x + px(x), bounds.origin.y + px(y)), size(px(w), px(h)))
            };
            // The nut thicker and lighter, as it looks.
            for fret in 0..=FRETS {
                let x = BOARD_LEFT + fret_w * fret as f32;
                let (w, c) = if fret == 0 { (3., t.text_dim) } else { (1., t.track) };
                window.paint_quad(fill(at(x, BOARD_TOP, w, bottom - BOARD_TOP), rgb(c)));
            }
            // Strings thickening toward the low E.
            for string in 0..STRINGS {
                let thick = 0.8 + string as f32 * 0.28;
                window.paint_quad(fill(at(BOARD_LEFT, string_y(string), right - BOARD_LEFT, thick), rgb(t.track)));
            }
            // Inlays under the board, the twelfth doubled.
            let mut dot = |x: f32| {
                window.paint_quad(fill(at(x - 3., bottom + 14., 6., 6.), rgb(t.track)).corner_radii(px(3.)));
            };
            for fret in inlays {
                let x = fret_x(fret, fret_w);
                if fret == 12 {
                    dot(x - 5.5);
                    dot(x + 5.5);
                } else {
                    dot(x);
                }
            }
        },
    )
    .absolute()
    .size_full();
    let numbers = inlays.into_iter().map(move |fret| {
        div()
            .absolute()
            .left(px(fret_x(fret, fret_w) - 12.))
            .top(px(BOARD_TOP - DOT - 16.))
            .w(px(24.))
            .flex()
            .justify_center()
            .font_family(MONO)
            .text_size(px(10.))
            .text_color(rgb(t.text_disabled))
            .child(fret.to_string())
    });
    let dots = crate::theory::fretboard::positions(scale, FRETS).into_iter().map(move |p| {
        let (bg, ring, text) = if p.degree == "R" {
            (rgb(t.root), rgb(t.root), t.bg)
        } else if p.is_third_or_fifth {
            (tint(t.chord_tone, 0x2a), rgb(t.chord_tone), t.chord_tone)
        } else {
            (rgb(t.raised), rgb(t.track), t.text_dim)
        };
        div()
            .absolute()
            .left(px(fret_x(p.fret, fret_w) - DOT))
            .top(px(string_y(p.string) - DOT))
            .size(px(DOT * 2.))
            .rounded_full()
            .bg(bg)
            .border_1()
            .border_color(ring)
            .flex()
            .items_center()
            .justify_center()
            .font_family(MONO)
            .text_size(px(10.5))
            .text_color(rgb(text))
            .child(p.degree)
    });
    div()
        .relative()
        .flex_none()
        .w(px(right + 16.))
        .h(px(bottom + 28.))
        .child(board)
        .children(numbers)
        .children(dots)
}

/// A small label in capitals over or before what it names, as the reference's headings.
fn heading(text: &'static str) -> Div {
    div().flex_none().text_xs().text_color(rgb(t().text_dim)).child(text.to_uppercase())
}

impl Odeion {
    /// The scales reference (⌘3): the key, the family, the drawn scale on the neck,
    /// every scale of the family with its formula and notes, and the legend. `width` is
    /// the room it has, so the board fits beside an open sidebar.
    fn render_scales(&self, width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::theory::{note::practical_keys, quality::Quality};
        let t = t();
        let s = self.scales;
        let fret_w = ((width - BOARD_LEFT - 40.) / FRETS as f32).clamp(FRET_MIN, FRET_MAX);

        let keys = practical_keys().into_iter().enumerate().map(|(i, key)| {
            let on = key == s.root;
            div()
                .id(("scale-key", i))
                .h(px(32.))
                .min_w(px(42.))
                .px_2()
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .font_family(MONO)
                .text_sm()
                .text_color(rgb(if on { t.accent_text } else { t.text }))
                .map(|d| lit_cues(d, on))
                .when(!on, |d| d.bg(rgb(t.raised)).cursor_pointer().hover(|d| d.bg(rgb(t.hover))))
                .tooltip(self.tip(format!("In {key}"), &[Action::KeyStep(false), Action::KeyStep(true)]))
                .on_click(cx.listener(move |odeion, _, _, cx| {
                    odeion.scales.root = key;
                    cx.notify();
                }))
                .child(key.to_string())
        });

        // A tab bar: the open family underlined.
        let tabs = ScaleFamily::iter().enumerate().map(|(i, family)| {
            let on = family == s.family;
            div()
                .id(("scale-family", i))
                .h(px(36.))
                .px_3()
                .flex()
                .items_center()
                .border_b_2()
                .border_color(if on { rgb(t.accent) } else { gpui::transparent_black().into() })
                .text_color(rgb(if on { t.accent_text } else { t.text_dim }))
                .when(on, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                .when(!on, |d| d.cursor_pointer().hover(|d| d.text_color(rgb(t.text))))
                .tooltip(self.tip(family.display_name(), &[Action::Family(i)]))
                .on_click(cx.listener(move |odeion, _, _, cx| {
                    odeion.scales.select_family(family);
                    cx.notify();
                }))
                .child(family.display_name())
        });

        const NAME: f32 = 220.;
        const FORMULA: f32 = 300.;
        let rows = crate::scales::rows(s.family, s.root).into_iter().enumerate().map(|(i, row)| {
            let drawn = row.scale == s.selected;
            let open = drawn && s.open;
            let scale = row.scale;
            let line = div()
                .id(("scale-row", i))
                .h(px(44.))
                .px_2()
                .flex()
                .items_center()
                .rounded_md()
                .cursor_pointer()
                .map(|d| selected_cues(d, drawn))
                .when(!drawn, |d| d.hover(|d| d.bg(rgb(t.hover))))
                .tooltip(self.tip(
                    if open { "Close its chords" } else { "Draw it on the neck and show its chords" },
                    &[Action::ScaleChords],
                ))
                .on_click(cx.listener(move |odeion, _, _, cx| {
                    odeion.scales.select_scale(scale);
                    cx.notify();
                }))
                .child(div().w(px(28.)).flex_none().child(ui::icon(
                    if open { "chevron-down" } else { "chevron-right" },
                    14.,
                    t.text_dim,
                )))
                .child(
                    div()
                        .w(px(NAME))
                        .flex_none()
                        .text_color(rgb(t.text))
                        .when(drawn, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                        .child(row.name),
                )
                .child(
                    div()
                        .w(px(FORMULA))
                        .flex_none()
                        .flex()
                        .gap_3()
                        .font_family(MONO)
                        .text_sm()
                        .text_color(rgb(t.text_dim))
                        .children(row.formula.iter().map(|d| d.to_string())),
                )
                .child(
                    div()
                        .flex()
                        .gap_3()
                        .font_family(MONO)
                        .text_sm()
                        .text_color(rgb(t.accent_text))
                        .children(row.notes.clone()),
                );
            let chords = open.then(|| {
                let inner = div().pl(px(28. + 8.)).pb_3().pt_1().flex().flex_wrap().gap_2();
                match row.sevenths.clone() {
                    None => inner
                        .text_sm()
                        .text_color(rgb(t.text_dim))
                        .child("No seventh chords: this scale doesn't have seven notes."),
                    Some(sevenths) => inner.children(sevenths.into_iter().enumerate().map(|(n, chord)| {
                        div()
                            .id(("scale-chord", n))
                            .h(px(32.))
                            .px_3()
                            .flex()
                            .items_center()
                            .gap_2()
                            .rounded_md()
                            .bg(rgb(t.raised))
                            .cursor_pointer()
                            .hover(|d| d.bg(rgb(t.hover)))
                            .tooltip(self.tip(format!("Where {chord} belongs"), &[]))
                            .on_click(cx.listener(move |odeion, _, _, cx| {
                                odeion.chord = Some(chord);
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .font_family(MONO)
                                    .text_xs()
                                    .text_color(rgb(t.text_dim))
                                    .child(crate::theory::roman::roman_numeral(n, chord.quality).unwrap_or_default()),
                            )
                            .child(div().font_family(MONO).text_sm().text_color(rgb(t.text)).child(chord.to_string()))
                    })),
                }
            });
            div().flex().flex_col().child(line).children(chords)
        });

        let qualities = Quality::iter().map(|q| {
            div()
                .flex()
                .gap_2()
                .child(div().font_family(MONO).text_color(rgb(t.accent_text)).child(format!("C{}", q.symbol())))
                .child(div().text_color(rgb(t.text_dim)).child(q.name().to_lowercase()))
        });
        let degrees = [
            ("R", "the root"),
            ("2", "a major second above it"),
            ("♭3", "flattened, a semitone down"),
            ("♯4", "sharpened, a semitone up"),
            ("♭♭7", "flattened twice"),
        ]
        .map(|(d, what)| {
            div()
                .flex()
                .gap_2()
                .child(div().font_family(MONO).text_color(rgb(t.accent_text)).child(d))
                .child(div().text_color(rgb(t.text_dim)).child(what))
        });
        let neck = [(t.root, "root"), (t.chord_tone, "third or fifth"), (t.track, "another degree of the scale")]
            .map(|(c, what)| {
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().size(px(10.)).rounded_full().bg(rgb(c)))
                    .child(div().text_color(rgb(t.text_dim)).child(what))
            });
        let legend = |title: &'static str, entries: Vec<Div>| {
            div()
                .flex()
                .gap_4()
                .child(heading(title).w(px(80.)).pt(px(2.)))
                .child(div().flex_1().flex().flex_wrap().gap_x_5().gap_y_2().text_sm().children(entries))
        };

        // The key, the family, the board and the table's header stay; the rows and the
        // legend scroll under them.
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_5()
            .p_5()
            .rounded_lg()
            .bg(rgb(t.surface))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(heading("Key"))
                    .child(div().flex().flex_wrap().gap_2().children(keys)),
            )
            .child(div().flex_none().flex().border_b_1().border_color(rgb(t.border)).children(tabs))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(heading("Fretboard"))
                            .child(div().font_family(MONO).text_color(rgb(t.accent_text)).child(s.scale().to_string())),
                    )
                    // In a narrow window the high frets scroll into view sideways.
                    .child(div().id("neck").w_full().overflow_x_scroll().child(fretboard(&s.scale(), fret_w))),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex_none()
                            .h(px(32.))
                            .px_2()
                            .flex()
                            .items_center()
                            .border_b_1()
                            .border_color(rgb(t.border))
                            .child(div().w(px(28.)).flex_none())
                            .child(heading("Scale").w(px(NAME)))
                            .child(heading("Formula").w(px(FORMULA)))
                            .child(div().flex_none().text_xs().text_color(rgb(t.text_dim)).child(format!("NOTES IN {}", s.root))),
                    )
                    .child(
                        div()
                            .id("scales")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap_5()
                            .child(div().flex().flex_col().children(rows))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_3()
                                    .pt_3()
                                    .border_t_1()
                                    .border_color(rgb(t.border))
                                    .child(legend("Neck", neck.into_iter().collect()))
                                    .child(legend("Chords", qualities.collect()))
                                    .child(legend("Degrees", degrees.into_iter().collect())),
                            ),
                    ),
            )
    }

    /// Where a chord from the reference belongs: its notes, and every scale it's the
    /// seventh chord of a degree of, by family. Esc, Enter or a click outside close it.
    fn render_chord(&self, chord: Chord, cx: &mut Context<Self>) -> impl IntoElement {
        let t = t();
        let notes: Vec<String> = chord.notes().iter().map(|n| n.to_string()).collect();
        let groups = crate::scales::appears_as(&chord).into_iter().map(|(family, degrees)| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(heading(family.display_name()).pb_1())
                .children(degrees.into_iter().map(|d| {
                    div()
                        .flex()
                        .gap_3()
                        .text_sm()
                        .child(div().w(px(40.)).font_family(MONO).text_color(rgb(t.accent_text)).child(d.numeral))
                        .child(div().text_color(rgb(t.text)).child(format!("of {}", d.scale)))
                }))
        });
        overlay("chord-sheet")
            .on_click(cx.listener(|odeion, _, _, cx| {
                odeion.chord = None;
                cx.notify();
            }))
            .child(
                div()
                    .id("chord")
                    .w(px(420.))
                    .max_h(relative(0.8))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .p_5()
                    .rounded_lg()
                    .bg(rgb(t.surface))
                    .border_1()
                    .border_color(rgb(t.border))
                    // A click inside the sheet is not a click outside it.
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(self.sheet_header(
                        "guitar",
                        &format!("{chord}, {}", chord.quality.name().to_lowercase()),
                        self.button("chord-close", "x", "Close", &[], false, cx, |odeion, _, _| odeion.chord = None),
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_4()
                            .child(heading("Notes"))
                            .child(div().flex().gap_3().font_family(MONO).text_color(rgb(t.accent_text)).children(notes)),
                    )
                    .child(heading("Appears as"))
                    .children(groups),
            )
    }
}

/// A dimmed layer over the whole window, holding a sheet in its middle.
fn overlay(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(tint(t().bg, t().scrim))
        .occlude()
}

/// A folder as people write it: `~/Music` rather than `/Users/tim/Music`.
impl Odeion {
    /// The list before any folder is added: what odeion wants, and a button for it.
    /// The first of an action's keys in `mode`, for a hint ("or press p").
    fn first_key(&self, action: Action, mode: keys::Mode) -> Option<&'static str> {
        keys::keys_for(action, mode, self.settings.keyboard).first().copied()
    }

    /// How to make a loop, with the practice keys for its edges.
    fn no_loop(&self) -> String {
        let practice = keys::Mode::Practice;
        empty::no_loop(self.first_key(Action::LoopStart, practice), self.first_key(Action::LoopEnd, practice))
    }

    /// Why the list is empty, said in its middle: no folder yet, the first scan, nothing
    /// found, a search finding nothing, an empty playlist (`empty::why` decides).
    fn render_empty(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let t = t();
        let scope = self.scope();
        let backing = self.backing_shown();
        // The folders of the list shown: the music's, or the backing tracks' in their view.
        let shown = if backing { &self.settings.backing } else { &self.settings.folders };
        let unreadable: Vec<(String, String)> =
            self.unreadable.iter().filter(|(p, _)| shown.contains(p)).map(|(p, why)| (tilde(p), why.clone())).collect();
        let empty = empty::why(empty::List {
            rows: self.rows.len(),
            // Songs only: with backing tracks found and no songs, the list said nothing.
            // Counted only when the list is empty, since this draws every frame.
            tracks: if self.rows.is_empty() { self.tracks.iter().filter(|t| !self.is_backing(&t.path)).count() } else { 0 },
            folders: self.settings.folders.len(),
            unreadable: unreadable.len(),
            scanning: self.scanning.is_some(),
            query: !self.query.trim().is_empty(),
            scoped: scope.is_some(),
            playlist: self.playlist_view.is_some() && self.album.is_none() && self.artist.is_none(),
            backing,
            backing_folders: self.settings.backing.len(),
        })?;
        let folders: Vec<String> = shown.iter().map(|f| tilde(f)).collect();
        let formats = scan::formats();
        let library = keys::Mode::Library;
        let said = empty::said(
            empty,
            &empty::About {
                folders: &folders,
                unreadable: &unreadable,
                found: self.scan_shown,
                query: &self.query,
                scope: scope.as_deref(),
                formats: &formats,
                keys: empty::Keys {
                    play: self.first_key(Action::Play, library),
                    settings: self.first_key(Action::Settings, library),
                    add_to_playlist: self.first_key(Action::AddToPlaylist, library),
                },
            },
        );
        let icon = match empty {
            empty::Empty::NoFolder | empty::Empty::Looking { backing: false } | empty::Empty::Unreadable | empty::Empty::NoSongs => "folder",
            empty::Empty::Looking { backing: true } => "audio-lines",
            empty::Empty::NoMatch { .. } => "search",
            empty::Empty::EmptyPlaylist => "list-music",
            empty::Empty::NoBacking { .. } => "audio-lines",
        };
        let button = said.button.map(|(button, label)| {
            let (icon, tip, keys): (&str, &str, &[Action]) = match button {
                empty::Button::AddFolder => ("folder", "Add music folder", &[Action::Play]),
                empty::Button::AddBacking => ("audio-lines", "Add a folder of backing tracks", &[Action::Play]),
                empty::Button::Settings => ("settings-2", "Settings", &[Action::Settings]),
                empty::Button::SearchEverything => ("search", "Search all your music", &[]),
            };
            div()
                .id("empty-action")
                .mt_2()
                .h(px(HIT))
                .px_3()
                .flex()
                .items_center()
                .gap_2()
                .rounded_md()
                .cursor_pointer()
                .bg(rgb(t.accent_soft))
                .hover(|d| d.bg(rgb(t.hover)))
                .child(ui::icon(icon, 14., t.accent))
                .child(div().text_sm().text_color(rgb(t.accent_text)).child(label))
                .slow_tooltip(self.tip(tip, keys))
                .on_click(cx.listener(move |odeion, _, _, cx| {
                    match button {
                        empty::Button::AddFolder => odeion.pick_folders(cx),
                        empty::Button::AddBacking => odeion.pick_backing(cx),
                        empty::Button::Settings => odeion.act(Action::Settings, cx),
                        empty::Button::SearchEverything => odeion.widen_search(),
                    }
                    cx.notify();
                }))
        });
        Some(
            div().absolute().size_full().flex().items_center().justify_center().child(
                div()
                    .w(px(400.))
                    .max_w_full()
                    .px_4()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .child(ui::icon(icon, 24., t.text_dim))
                    .child(div().text_center().font_weight(gpui::FontWeight::MEDIUM).text_color(rgb(t.text_dim)).child(said.title))
                    .child(div().text_sm().text_center().text_color(rgb(t.text_dim)).child(said.detail))
                    .children(button),
            ),
        )
    }
}

/// Whether macOS shows dark now, the vibrant appearances counting as their base.
fn system_dark(appearance: gpui::WindowAppearance) -> bool {
    matches!(appearance, gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark)
}

/// Whether odeion keeps its data somewhere other than the default this run.
fn custom_data_dir() -> bool {
    state::data_dir() != state::default_data_dir()
}

fn tilde(path: &std::path::Path) -> String {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    match path.strip_prefix(&home) {
        Ok(rest) if !home.as_os_str().is_empty() => format!("~/{}", rest.display()),
        _ => path.display().to_string(),
    }
}

impl Render for Odeion {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The practice view glides with the music: drawn every frame while it plays, the
        // playhead smoothed between the player's position updates.
        let playing = self.audio.playing();
        let at = self.smooth.at(self.audio.position(), playing, self.started.elapsed(), self.audio.speed());
        // Between frames the smoothed playhead can run a moment past the loop's end,
        // where the audio has already jumped back; draw it where the music is.
        let at = self.audio.looping.drawn(at, playing);
        if self.practice && !self.scales_open && playing {
            window.request_animation_frame();
        }
        // The room the scales reference has: the window, less the sidebar and padding.
        let sidebar = if self.sidebar { 260. } else { 44. };
        let width = f32::from(window.viewport_size().width);
        let content_width = width - sidebar - 76.;
        let compact_rows = content_width < 620. || (self.playlist_view.is_some() && content_width < 720.);
        // Any scroll shows the scrollbar for a moment.
        if let Some((_, _, offset)) = self.list_extent()
            && offset != self.seen_offset
        {
            self.seen_offset = offset;
            self.scrolled_at = Some(std::time::Instant::now());
        }
        // A rail jump glides: eased out over 220 ms.
        if let Some((from, to, began)) = self.glide {
            let done = (began.elapsed().as_secs_f32() / 0.22).min(1.);
            let eased = 1. - (1. - done).powi(3);
            let base = &self.scroll.0.borrow().base_handle;
            base.set_offset(gpui::point(base.offset().x, from + (to - from) * eased));
            if done < 1. {
                window.request_animation_frame();
            } else {
                self.glide = None;
            }
        }
        // The detail view keeps the loop in sight, growing only when it must.
        let looping = self.audio.looping;
        if let Some(end) = looping.end.filter(|_| looping.looping() && self.dragging.is_none()) {
            self.waveform.span = self.waveform.span.map(|span| wave::fit(span, end - looping.start.unwrap_or_default()));
        }
        // A view a section jump centred follows again once the playhead has left it.
        if let (Some(held), Some(from), Some(song)) = (self.section_held, self.waveform.panned, self.audio.duration)
            && self.dragging.is_none()
        {
            match held.next(wave::shows(from, self.waveform.span(song), song, self.audio.position())) {
                wave::Held::Left => (self.waveform.panned, self.section_held) = (None, None),
                held => self.section_held = Some(held),
            }
        }
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            // The mouse's back button (and the swipe some mice send for it) does what Esc
            // does: out of a menu, sheet or search, back from an album, artist or
            // playlist, out of practice. Heard on the window, since menus and sheets
            // cover the views that would hear it.
            .child({
                let odeion = cx.entity().downgrade();
                canvas(
                    |_, _, _| {},
                    move |_, _, window, _| {
                        window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                            if phase.bubble()
                                && e.button == MouseButton::Navigate(gpui::NavigationDirection::Back)
                                && let Ok(keystroke) = gpui::Keystroke::parse("escape")
                            {
                                let esc = KeyDownEvent { keystroke, is_held: false, prefer_character_input: false };
                                let _ = odeion.update(cx, |odeion, cx| odeion.key(&esc, window, cx));
                            }
                        })
                    },
                )
                .absolute()
            })
            // The menu bar's entries that need the window; the rest are in `main.rs`.
            .on_action(cx.listener(|odeion, _: &OpenSettings, _, cx| {
                odeion.help = false;
                if odeion.prefs.is_none() {
                    odeion.prefs = Some(Prefs::new(odeion.settings.output.as_deref()));
                }
                cx.notify();
            }))
            .on_action(cx.listener(|odeion, _: &CheckForUpdates, window, cx| {
                odeion.check_for_updates(window, cx);
            }))
            .on_action(cx.listener(|odeion, _: &ShowKeys, _, cx| {
                odeion.help = true;
                cx.notify();
            }))
            .on_action(cx.listener(|odeion, _: &QuitOdeion, _, cx| {
                if odeion.save_for_quit() {
                    cx.quit();
                }
                cx.notify();
            }))
            .on_mouse_move(cx.listener(Self::drag))
            .on_mouse_up(MouseButton::Left, cx.listener(|odeion, _, _, cx| {
                // `|`, not `||`: both drags end, whichever was on.
                if odeion.scrubbing.take().is_some()
                    | odeion.grab.take().is_some()
                    | odeion.drop_slider()
                    | odeion.drop_pan()
                    | odeion.drop_sweep()
                {
                    cx.notify();
                }
                if odeion.eq_drag.take().is_some() {
                    odeion.save_settings();
                    cx.notify();
                }
                odeion.drop_edge(cx)
            }))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .pt(px(TITLEBAR))
            .bg(rgb(t().bg))
            .child(
                // The strip the traffic lights sit in: drags the window, and a double click
                // zooms it like any title bar.
                div()
                    .id("titlebar")
                    .absolute()
                    .top_0()
                    .left_0()
                    .w_full()
                    .h(px(TITLEBAR))
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_1()
                    .pr_3()
                    .on_click(|event, window, _| {
                        if event.click_count() == 2 {
                            window.titlebar_double_click();
                        }
                    })
                    // Centred over the whole window; a layer with no handlers of its own,
                    // so the title bar around the switch still drags and zooms.
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(self.mode_switch(cx)),
                    )
                    .when_some(self.updated.as_ref().map(|(v, _)| v.clone()), |d, version| {
                        d.child(self.restart_button(&version, cx))
                    })
                    .when(!self.practice && !self.scales_open, |d| d.child(self.list_switch(cx)))
                    .child(self.tool("eq", "sliders-vertical", "EQ", Action::EqSheet, !self.settings.eq.flat(), cx))
                    .child(self.tool("keys", "keyboard", "Keyboard shortcuts and mouse guide", Action::Help, self.help, cx))
                    .child(self.tool("settings", "settings-2", "Settings", Action::Settings, self.prefs.is_some(), cx)),
            )
            .font_family(UI)
            .text_color(rgb(t().text))
            // Settings are a page in place of the sidebar and the list, the title bar and
            // the now-playing card staying (plan 06).
            .when_some(self.prefs.as_ref(), |d, prefs| d.child(self.render_prefs(prefs, cx)))
            .when(self.prefs.is_none(), |d| d.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap_3()
                    .when(!self.practice || self.scales_open, |d| d.child(self.render_sidebar(cx)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .when(!self.practice || self.scales_open, |d| d.child(self.render_search(cx)))
                            .when(self.scales_open, |d| d.child(self.render_scales(content_width, cx)))
                            .when(self.practice && !self.scales_open, |d| d.child(self.render_practice(at, width, window.viewport_size().height.into(), cx)))
                            .when(!self.practice && !self.scales_open, |d| {
                                d.children(self.album.as_ref().map(|of| self.render_album(of, cx).into_any_element()))
                                    .children(
                                        self.playlist_view
                                            .filter(|_| self.album.is_none() && self.artist.is_none())
                                            .and_then(|i| self.render_playlist(i, cx))
                                            .map(|h| h.into_any_element()),
                                    )
                                    .when(self.backing_view && self.album.is_none() && self.artist.is_none(), |d| {
                                        d.child(self.render_backing())
                                    })
                                    // Its column headers, once it has songs to sort.
                                    .when(
                                        self.playlist_view.is_some()
                                            && self.album.is_none()
                                            && self.artist.is_none()
                                            && self.rows.iter().any(|r| matches!(r, Row::Track(_))),
                                        |d| d.child(self.render_columns(compact_rows, cx)),
                                    )
                                    .children(self.artist.as_ref().map(|of| self.render_artist(of, cx)))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_h_0()
                                            .relative()
                                            .flex()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .relative()
                                                    .flex_1()
                                                    .h_full()
                                                    // The pinned artist slides up out of sight here.
                                                    .overflow_hidden()
                                                    .child(
                                                        uniform_list(
                                                            "library",
                                                            self.rows.len(),
                                                            cx.processor(move |odeion, range: std::ops::Range<usize>, _window, cx| {
                                                                range.map(|ix| odeion.render_row(ix, compact_rows, cx)).collect::<Vec<_>>()
                                                            }),
                                                        )
                                                        .track_scroll(&self.scroll)
                                                        .size_full(),
                                                    )
                                                    .children(self.render_pinned(cx))
                                                    .child(self.render_scrollbar(cx))
                                                    .children(self.render_empty(cx)),
                                            )
                                            .when(self.browsing() && !self.order.first().field.is_number(), |d| {
                                                d.child(self.render_rail(cx))
                                            })
                                            // The letter being dragged to, large, while the list glides.
                                            .children(self.scrubbing.map(|letter| {
                                                div().absolute().size_full().flex().items_center().justify_center().child(
                                                    div()
                                                        .size(px(88.))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .rounded_lg()
                                                        .bg(rgb(t().raised))
                                                        .border_1()
                                                        .border_color(rgb(t().border))
                                                        .text_3xl()
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(rgb(t().accent_text))
                                                        .child(letter.to_string()),
                                                )
                                            })),
                                    )
                            })
                    ),
            ))
            .child(self.render_now(width, cx))
            .when(self.help, |d| d.child(self.render_help(cx)))
            .children(self.naming.clone().map(|name| self.render_naming(name, cx)))
            .children(self.trainer_sheet.map(|at| self.render_trainer_sheet(at, cx)))
            .children(self.export_sheet.as_ref().map(|sheet| self.render_export_sheet(sheet, cx)))
            .children(self.chord.map(|chord| self.render_chord(chord, cx)))
            .children(self.eq_sheet.map(|at| self.render_eq_sheet(at, cx)))
            .children(self.add_to.as_ref().map(|p| self.render_picker(p, cx)))
            .children(self.info.as_ref().filter(|_| self.lookup.is_none()).map(|sheet| self.render_info_sheet(sheet, cx)))
            .children(self.lookup.as_ref().map(|l| self.render_lookup(l, cx)))
            .when(self.saving_info.as_ref().is_some_and(|s| s.songs > 1), |d| d.child(
                div().absolute().top_10().right_4().bg(rgb(t().surface)).child(
                    self.choice("stop-writing", "Stop after current file", "", t().text, cx, |o| {
                        if let Some(s) = &o.saving_info { s.stop.store(true, std::sync::atomic::Ordering::Relaxed); }
                    }))))
            .children(self.deleting_section.as_ref().map(|section| self.render_section_delete(section, cx)))
            .children(self.render_menu(cx))
    }
}
