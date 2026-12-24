//! The Ultima Music window (mockup 374): a 210px library sidebar, a Now Playing card with
//! album art and transport controls, and the Lyrics & Spoken Transcript panel.

use crate::automation::{AutomationCommand, AutomationSnapshot, NowPlaying, SharedSnapshot};
use crate::cli::Args;
use crate::library::{self, AlbumSummary, ArtistSummary, Library, Track, TrackSource};
use crate::lyrics::{format_ms, Lyrics};
use crate::mpris::{MprisCommand, MprisEvent, MprisSnapshot};
use crate::player::{Player, PlayerEvent};
use crate::queue::{Queue, RepeatMode};
use crate::tags::{LoftyReader, TrackExtras};
use cosmic::app::{Core, Task};
use cosmic::iced::{Alignment, Background, Border, Color, ContentFit, Length, Subscription};
use cosmic::widget::{
    button, container, divider, icon, image, scrollable, slider, space, text, text_input, Column,
    Row,
};
use cosmic::{theme, ApplicationExt, Element};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;

pub const APP_ID: &str = "org.ultima.Music";
pub const SIDEBAR_WIDTH: f32 = 210.0;
const TICK: Duration = Duration::from_millis(250);
/// "Previous" restarts the track when it has played longer than this.
const RESTART_THRESHOLD_MS: u64 = 3_000;
const SEARCH_LIMIT: usize = 500;
const ALBUM_COLUMNS: usize = 4;

pub fn gold() -> Color {
    Color::from_rgb8(0xD4, 0xA8, 0x53)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    NowPlaying,
    Albums,
    Artists,
    Playlists,
    LocalAudio,
}

impl Section {
    pub const ALL: [Section; 5] = [
        Section::NowPlaying,
        Section::Albums,
        Section::Artists,
        Section::Playlists,
        Section::LocalAudio,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Section::NowPlaying => "Now Playing",
            Section::Albums => "Albums",
            Section::Artists => "Artists",
            Section::Playlists => "Playlists",
            Section::LocalAudio => "Local Audio",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Section::NowPlaying => "media-playback-start-symbolic",
            Section::Albums => "media-optical-symbolic",
            Section::Artists => "avatar-default-symbolic",
            Section::Playlists => "view-list-symbolic",
            Section::LocalAudio => "folder-music-symbolic",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Section::NowPlaying => "now_playing",
            Section::Albums => "albums",
            Section::Artists => "artists",
            Section::Playlists => "playlists",
            Section::LocalAudio => "local_audio",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.id() == id)
    }
}

/// A list a track was picked from; becomes the queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Context {
    All,
    Album(usize),
    Artist(usize),
    Playlist(usize),
    Folder(usize),
    Search,
}

#[derive(Debug, Clone)]
pub enum Message {
    Select(Section),
    Open(Context),
    Back,
    SearchChanged(String),
    Rescan,
    LibraryScanned(Arc<Library>),
    PlayFrom(Context, usize),
    PlayPause,
    Next,
    Previous,
    ToggleShuffle,
    CycleRepeat,
    SeekPreview(f32),
    SeekCommit,
    SeekTo(u64),
    Volume(f32),
    Tick,
    ExtrasLoaded(PathBuf, Arc<TrackExtras>, Arc<Lyrics>),
    SaveQueue,
    PlaylistSaved(Result<PathBuf, String>),
    Mpris(MprisCommand),
    MprisReady(UnboundedSender<MprisEvent>),
    Automation(AutomationCommand),
    AutomationReady(SharedSnapshot),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Persisted {
    volume: f64,
    shuffle: bool,
    repeat: RepeatMode,
}

impl Default for Persisted {
    fn default() -> Self {
        Self { volume: 0.8, shuffle: false, repeat: RepeatMode::Off }
    }
}

fn state_path() -> PathBuf {
    dirs::state_dir()
        .or_else(dirs::data_local_dir)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("ultima-music/state.json")
}

fn load_persisted() -> Persisted {
    std::fs::read_to_string(state_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn file_uri(path: &Path) -> Option<String> {
    gstreamer::glib::filename_to_uri(path, None).ok().map(|u| u.to_string())
}

pub struct App {
    core: Core,
    library: Arc<Library>,
    albums: Vec<AlbumSummary>,
    artists: Vec<ArtistSummary>,
    folders: Vec<(PathBuf, Vec<usize>)>,
    scanning: bool,
    section: Section,
    detail: Option<Context>,
    search: String,
    search_results: Vec<usize>,
    player: Option<Player>,
    queue: Queue,
    repeat: RepeatMode,
    volume: f64,
    current: Option<usize>,
    position_ms: u64,
    duration_ms: u64,
    seek_preview: Option<f32>,
    art: Option<image::Handle>,
    art_file: Option<PathBuf>,
    lyrics: Lyrics,
    active_line: Option<usize>,
    status: Option<String>,
    mpris_tx: Option<UnboundedSender<MprisEvent>>,
    last_mpris: Option<MprisSnapshot>,
    automation: Option<SharedSnapshot>,
}

impl App {
    fn current_track(&self) -> Option<&Track> {
        self.current.and_then(|i| self.library.tracks.get(i))
    }

    fn is_playing(&self) -> bool {
        self.player.as_ref().is_some_and(Player::is_playing)
    }

    fn save_persisted(&self) {
        let state = Persisted { volume: self.volume, shuffle: self.queue.shuffle(), repeat: self.repeat };
        let path = state_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_string_pretty(&state) {
            let _ = std::fs::write(path, json);
        }
    }

    fn scan_task() -> Task<Message> {
        Task::perform(
            async {
                let mut roots = library::default_roots();
                roots.push(library::ScanRoot {
                    path: crate::playlist::user_playlist_dir(),
                    source: TrackSource::LocalAudio,
                });
                tokio::task::spawn_blocking(move || library::scan(&roots, &LoftyReader))
                    .await
                    .unwrap_or_default()
            },
            |lib| cosmic::Action::App(Message::LibraryScanned(Arc::new(lib))),
        )
    }

    fn rebuild_derived(&mut self) {
        self.albums = self.library.albums();
        self.artists = self.library.artists(&self.albums);
        self.folders = self.library.folders();
        self.search_results = self.library.search(&self.search);
        self.search_results.truncate(SEARCH_LIMIT);
    }

    /// Swap in a freshly scanned library, keeping the queue and current track.
    fn apply_library(&mut self, scanned: Arc<Library>) {
        let mut new_lib = (*scanned).clone();
        let mut map = HashMap::new();
        let mut needed: Vec<usize> = self.queue.tracks().to_vec();
        needed.extend(self.current);
        for old in needed {
            if let Some(track) = self.library.tracks.get(old) {
                let mut track = track.clone();
                if new_lib.index_of(&track.path).is_none() {
                    track.source = TrackSource::LocalAudio;
                }
                map.insert(old, new_lib.push(track));
            }
        }
        self.queue.remap(|i| map.get(&i).copied().unwrap_or(i));
        self.current = self.current.and_then(|i| map.get(&i).copied());
        self.library = Arc::new(new_lib);
        self.detail = None;
        self.rebuild_derived();
    }

    fn ensure_track(&mut self, path: &Path) -> usize {
        if let Some(i) = self.library.index_of(path) {
            return i;
        }
        let track = library::track_for_file(path, &LoftyReader);
        let i = Arc::make_mut(&mut self.library).push(track);
        self.folders = self.library.folders();
        i
    }

    fn context_tracks(&self, ctx: Context) -> Vec<usize> {
        match ctx {
            Context::All => (0..self.library.tracks.len()).collect(),
            Context::Album(i) => self.albums.get(i).map(|a| a.tracks.clone()).unwrap_or_default(),
            Context::Artist(i) => self.artists.get(i).map(|a| a.tracks.clone()).unwrap_or_default(),
            Context::Playlist(i) => self
                .library
                .playlists
                .get(i)
                .map(|p| self.library.playlist_tracks(p))
                .unwrap_or_default(),
            Context::Folder(i) => self.folders.get(i).map(|f| f.1.clone()).unwrap_or_default(),
            Context::Search => self.search_results.clone(),
        }
    }

    fn play_context(&mut self, ctx: Context, start: usize) -> Task<Message> {
        let tracks = self.context_tracks(ctx);
        if tracks.is_empty() {
            self.status = Some("Nothing to play here yet".into());
            return Task::none();
        }
        self.queue.set(tracks, start);
        match self.queue.current() {
            Some(i) => self.start_track(i, 0),
            None => Task::none(),
        }
    }

    fn open_path(&mut self, path: PathBuf, start_ms: u64) -> Task<Message> {
        if !path.is_file() {
            self.status = Some(format!("Cannot open {}", path.display()));
            return Task::none();
        }
        let idx = self.ensure_track(&path);
        self.queue.set(vec![idx], 0);
        self.section = Section::NowPlaying;
        self.start_track(idx, start_ms)
    }

    fn start_track(&mut self, idx: usize, start_ms: u64) -> Task<Message> {
        let Some(track) = self.library.tracks.get(idx).cloned() else {
            return Task::none();
        };
        self.current = Some(idx);
        self.position_ms = start_ms;
        self.duration_ms = track.duration_ms.unwrap_or(0);
        self.seek_preview = None;
        self.art = None;
        self.art_file = None;
        self.lyrics = Lyrics::default();
        self.active_line = None;
        self.status = None;
        match &mut self.player {
            Some(player) => {
                if let Err(e) = player.load(&track.path, start_ms) {
                    self.status = Some(e);
                }
                player.set_volume(self.volume);
            }
            None => self.status = Some("Audio playback is unavailable (GStreamer missing)".into()),
        }
        if let Some(tx) = &self.mpris_tx {
            let _ = tx.send(MprisEvent::Seeked(start_ms));
        }
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    let extras = crate::tags::load_extras(&track);
                    let lyrics = crate::lyrics::load_for_track(
                        &track.path,
                        track.lrc_path.as_deref(),
                        extras.embedded_lyrics.clone(),
                    );
                    (track.path, extras, lyrics)
                })
                .await
                .ok()
            },
            |res| match res {
                Some((path, extras, lyrics)) => {
                    cosmic::Action::App(Message::ExtrasLoaded(path, Arc::new(extras), Arc::new(lyrics)))
                }
                None => cosmic::Action::App(Message::Tick),
            },
        )
    }

    fn advance(&mut self, auto: bool) -> Task<Message> {
        match self.queue.next(self.repeat, auto) {
            Some(i) => self.start_track(i, 0),
            None => {
                if auto {
                    if let Some(p) = &mut self.player {
                        p.stop();
                    }
                    self.position_ms = 0;
                }
                Task::none()
            }
        }
    }

    fn previous(&mut self) -> Task<Message> {
        if self.position_ms > RESTART_THRESHOLD_MS {
            self.seek(0);
            return Task::none();
        }
        match self.queue.previous(self.repeat) {
            Some(i) => self.start_track(i, 0),
            None => Task::none(),
        }
    }

    fn play_pause(&mut self) -> Task<Message> {
        match &mut self.player {
            Some(p) if p.is_loaded() => {
                if p.is_playing() {
                    p.pause();
                } else {
                    p.play();
                }
                Task::none()
            }
            _ => match self.current {
                Some(i) => self.start_track(i, 0),
                None => self.play_context(Context::All, 0),
            },
        }
    }

    fn set_playing(&mut self, play: bool) -> Task<Message> {
        if play != self.is_playing() {
            self.play_pause()
        } else {
            Task::none()
        }
    }

    fn seek(&mut self, ms: u64) {
        let ms = if self.duration_ms > 0 { ms.min(self.duration_ms) } else { ms };
        if let Some(p) = &mut self.player {
            p.seek(ms);
        }
        self.position_ms = ms;
        self.active_line = self.lyrics.active_index(ms);
        if let Some(tx) = &self.mpris_tx {
            let _ = tx.send(MprisEvent::Seeked(ms));
        }
    }

    fn set_volume(&mut self, v: f64) {
        self.volume = v.clamp(0.0, 1.0);
        if let Some(p) = &self.player {
            p.set_volume(self.volume);
        }
        self.save_persisted();
    }

    fn find_by_name<T>(items: &[T], name: &str, get: impl Fn(&T) -> &str) -> Option<usize> {
        let needle = name.to_lowercase();
        items
            .iter()
            .position(|i| get(i).to_lowercase() == needle)
            .or_else(|| items.iter().position(|i| get(i).to_lowercase().contains(&needle)))
    }

    fn handle_automation(&mut self, cmd: AutomationCommand) -> Task<Message> {
        use AutomationCommand as C;
        match cmd {
            C::Play => self.set_playing(true),
            C::Pause => self.set_playing(false),
            C::PlayPause => self.play_pause(),
            C::Stop => {
                if let Some(p) = &mut self.player {
                    p.stop();
                }
                self.position_ms = 0;
                Task::none()
            }
            C::Next => self.advance(false),
            C::Previous => self.previous(),
            C::Seek { position_ms } => {
                self.seek(position_ms);
                Task::none()
            }
            C::SetVolume(v) => {
                self.set_volume(v);
                Task::none()
            }
            C::OpenFile { path, start_sec } => self.open_path(path, u64::from(start_sec) * 1000),
            C::PlayAlbum(name) => match Self::find_by_name(&self.albums, &name, |a| &a.title) {
                Some(i) => self.play_context(Context::Album(i), 0),
                None => self.not_found("album", &name),
            },
            C::PlayArtist(name) => match Self::find_by_name(&self.artists, &name, |a| &a.name) {
                Some(i) => self.play_context(Context::Artist(i), 0),
                None => self.not_found("artist", &name),
            },
            C::PlayPlaylist(name) => {
                match Self::find_by_name(&self.library.playlists, &name, |p| &p.name) {
                    Some(i) => self.play_context(Context::Playlist(i), 0),
                    None => self.not_found("playlist", &name),
                }
            }
            C::Search(q) => self.update_search(q),
            C::ShowSection(s) => {
                self.section = s;
                self.detail = None;
                Task::none()
            }
            C::SetShuffle(on) => {
                self.queue.set_shuffle(on);
                self.save_persisted();
                Task::none()
            }
            C::SetRepeat(mode) => {
                self.repeat = mode;
                self.save_persisted();
                Task::none()
            }
            C::Rescan => self.rescan(),
        }
    }

    fn handle_mpris(&mut self, cmd: MprisCommand) -> Task<Message> {
        match cmd {
            MprisCommand::Play => self.set_playing(true),
            MprisCommand::Pause => self.set_playing(false),
            MprisCommand::PlayPause => self.play_pause(),
            MprisCommand::Stop => self.handle_automation(AutomationCommand::Stop),
            MprisCommand::Next => self.advance(false),
            MprisCommand::Previous => self.previous(),
            MprisCommand::SeekBy(us) => {
                let target = self.position_ms as i64 + us / 1000;
                if self.duration_ms > 0 && target >= self.duration_ms as i64 {
                    return self.advance(false);
                }
                self.seek(target.max(0) as u64);
                Task::none()
            }
            MprisCommand::SetPosition(ms) => {
                if self.duration_ms == 0 || ms <= self.duration_ms {
                    self.seek(ms);
                }
                Task::none()
            }
            MprisCommand::SetVolume(v) => {
                self.set_volume(v);
                Task::none()
            }
            MprisCommand::SetShuffle(on) => self.handle_automation(AutomationCommand::SetShuffle(on)),
            MprisCommand::SetRepeat(m) => self.handle_automation(AutomationCommand::SetRepeat(m)),
            MprisCommand::OpenUri(uri) => match crate::cli::path_from_arg(&uri) {
                Some(path) => self.open_path(path, 0),
                None => Task::none(),
            },
        }
    }

    fn not_found(&mut self, what: &str, name: &str) -> Task<Message> {
        self.status = Some(format!("No {what} called \u{201c}{name}\u{201d}"));
        Task::none()
    }

    fn update_search(&mut self, q: String) -> Task<Message> {
        self.search = q;
        self.search_results = self.library.search(&self.search);
        self.search_results.truncate(SEARCH_LIMIT);
        Task::none()
    }

    fn rescan(&mut self) -> Task<Message> {
        if self.scanning {
            return Task::none();
        }
        self.scanning = true;
        Self::scan_task()
    }

    fn tick(&mut self) -> Task<Message> {
        let mut task = Task::none();
        let events = self.player.as_mut().map(Player::poll).unwrap_or_default();
        for event in events {
            match event {
                PlayerEvent::EndOfStream => task = self.advance(true),
                PlayerEvent::Error(e) => self.status = Some(format!("Playback error: {e}")),
            }
        }
        if let Some(player) = &self.player {
            if player.is_loaded() {
                if let Some(pos) = player.position_ms() {
                    self.position_ms = pos;
                }
                if let Some(d) = player.duration_ms() {
                    self.duration_ms = d;
                }
            }
        }
        self.active_line = self.lyrics.active_index(self.position_ms);
        task
    }

    /// Push state to MPRIS and the automation snapshot.
    fn sync_outputs(&mut self) {
        let track = self.current_track();
        let snapshot = MprisSnapshot {
            track: self.current,
            title: track.map(|t| t.title.clone()).unwrap_or_default(),
            artist: track.map(|t| t.artist.clone()).unwrap_or_default(),
            album: track.map(|t| t.album.clone()).unwrap_or_default(),
            url: track.and_then(|t| file_uri(&t.path)),
            art_url: self.art_file.as_deref().and_then(file_uri),
            length_ms: self.duration_ms,
            position_ms: self.position_ms,
            playing: self.is_playing(),
            volume: self.volume,
            shuffle: self.queue.shuffle(),
            repeat: self.repeat,
            can_next: !self.queue.is_empty(),
            can_previous: !self.queue.is_empty(),
        };
        let now_playing = track.map(|t| NowPlaying {
            path: t.path.to_string_lossy().into_owned(),
            title: t.title.clone(),
            artist: t.artist.clone(),
            album: t.album.clone(),
            position_ms: self.position_ms,
            duration_ms: self.duration_ms,
            playing: snapshot.playing,
            active_lyric: self.active_line.and_then(|i| self.lyrics.lines.get(i)).map(|l| l.text.clone()),
            lyrics_source: self.lyrics.source_label(),
        });
        if let Some(shared) = &self.automation {
            if let Ok(mut s) = shared.lock() {
                *s = AutomationSnapshot {
                    section: self.section.id().into(),
                    library_tracks: self.library.tracks.len(),
                    now_playing,
                };
            }
        }
        if self.last_mpris.as_ref() != Some(&snapshot) {
            if let Some(tx) = &self.mpris_tx {
                let _ = tx.send(MprisEvent::Snapshot(Box::new(snapshot.clone())));
            }
            self.last_mpris = Some(snapshot);
        }
    }

    fn handle(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Select(s) => {
                self.section = s;
                self.detail = None;
                if !self.search.is_empty() {
                    self.search.clear();
                    self.search_results.clear();
                }
                Task::none()
            }
            Message::Open(ctx) => {
                self.section = match ctx {
                    Context::Album(_) => Section::Albums,
                    Context::Artist(_) => Section::Artists,
                    Context::Playlist(_) => Section::Playlists,
                    Context::Folder(_) => Section::LocalAudio,
                    Context::All | Context::Search => self.section,
                };
                self.detail = Some(ctx);
                self.search.clear();
                Task::none()
            }
            Message::Back => {
                self.detail = None;
                Task::none()
            }
            Message::SearchChanged(q) => self.update_search(q),
            Message::Rescan => self.rescan(),
            Message::LibraryScanned(lib) => {
                self.scanning = false;
                self.apply_library(lib);
                Task::none()
            }
            Message::PlayFrom(ctx, start) => self.play_context(ctx, start),
            Message::PlayPause => self.play_pause(),
            Message::Next => self.advance(false),
            Message::Previous => self.previous(),
            Message::ToggleShuffle => {
                let on = !self.queue.shuffle();
                self.queue.set_shuffle(on);
                self.save_persisted();
                Task::none()
            }
            Message::CycleRepeat => {
                self.repeat = self.repeat.cycle();
                self.save_persisted();
                Task::none()
            }
            Message::SeekPreview(v) => {
                self.seek_preview = Some(v);
                Task::none()
            }
            Message::SeekCommit => {
                if let Some(v) = self.seek_preview.take() {
                    self.seek((v.max(0.0) * 1000.0) as u64);
                }
                Task::none()
            }
            Message::SeekTo(ms) => {
                self.seek(ms);
                Task::none()
            }
            Message::Volume(v) => {
                self.set_volume(f64::from(v) / 100.0);
                Task::none()
            }
            Message::Tick => self.tick(),
            Message::ExtrasLoaded(path, extras, lyrics) => {
                if self.current_track().is_some_and(|t| t.path == path) {
                    self.art = extras.art_bytes.clone().map(image::Handle::from_bytes);
                    self.art_file = extras.art_file.clone();
                    self.lyrics = (*lyrics).clone();
                    self.active_line = self.lyrics.active_index(self.position_ms);
                }
                Task::none()
            }
            Message::SaveQueue => {
                let entries: Vec<PathBuf> = self
                    .queue
                    .in_order()
                    .into_iter()
                    .filter_map(|i| self.library.tracks.get(i).map(|t| t.path.clone()))
                    .collect();
                Task::perform(
                    async move {
                        crate::playlist::save_new("Saved Queue", &entries).map_err(|e| e.to_string())
                    },
                    |r| cosmic::Action::App(Message::PlaylistSaved(r)),
                )
            }
            Message::PlaylistSaved(result) => match result {
                Ok(path) => {
                    self.status = Some(format!("Saved playlist {}", path.display()));
                    self.rescan()
                }
                Err(e) => {
                    self.status = Some(format!("Could not save the playlist: {e}"));
                    Task::none()
                }
            },
            Message::Mpris(cmd) => self.handle_mpris(cmd),
            Message::MprisReady(tx) => {
                self.mpris_tx = Some(tx);
                self.last_mpris = None;
                Task::none()
            }
            Message::Automation(cmd) => self.handle_automation(cmd),
            Message::AutomationReady(shared) => {
                self.automation = Some(shared);
                Task::none()
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// View
// ---------------------------------------------------------------------------------------

fn gold_button() -> theme::Button {
    fn style(bg: Color) -> button::Style {
        let mut s = button::Style::new();
        s.background = Some(Background::Color(bg));
        s.border_radius = 28.0.into();
        s.icon_color = Some(Color::from_rgb8(0x1A, 0x16, 0x10));
        s.text_color = s.icon_color;
        s
    }
    theme::Button::Custom {
        active: Box::new(|_, _| style(gold())),
        disabled: Box::new(|_| style(Color { a: 0.5, ..gold() })),
        hovered: Box::new(|_, _| style(Color::from_rgb8(0xE0, 0xBA, 0x6A))),
        pressed: Box::new(|_, _| style(Color::from_rgb8(0xB8, 0x8E, 0x3E))),
    }
}

/// Transparent icon button whose icon turns gold when `on`.
fn toggle_button(on: bool) -> theme::Button {
    fn style(on: bool, hover: bool) -> button::Style {
        let mut s = button::Style::new();
        s.border_radius = 18.0.into();
        if hover {
            s.background = Some(Background::Color(Color::from_rgba8(255, 255, 255, 0.08)));
        }
        if on {
            s.icon_color = Some(gold());
            s.text_color = Some(gold());
        }
        s
    }
    theme::Button::Custom {
        active: Box::new(move |_, _| style(on, false)),
        disabled: Box::new(move |_| style(on, false)),
        hovered: Box::new(move |_, _| style(on, true)),
        pressed: Box::new(move |_, _| style(on, true)),
    }
}

fn icon_button<'a>(name: &'static str, size: u16, on: bool, msg: Message) -> Element<'a, Message> {
    button::custom(icon::from_name(name).size(size).icon())
        .padding(8)
        .class(toggle_button(on))
        .on_press(msg)
        .into()
}

fn gold_bar<'a>(visible: bool) -> Element<'a, Message> {
    container(space::Space::new().width(Length::Fixed(3.0)).height(Length::Fixed(22.0)))
        .class(theme::Container::custom(move |_| container::Style {
            background: visible.then_some(Background::Color(gold())),
            border: Border { radius: 2.0.into(), ..Border::default() },
            ..container::Style::default()
        }))
        .into()
}

fn gold_text<'a>(t: text::Text<'a, cosmic::Theme, cosmic::Renderer>, on: bool) -> text::Text<'a, cosmic::Theme, cosmic::Renderer> {
    if on {
        t.class(theme::Text::Color(gold()))
    } else {
        t
    }
}

fn art_placeholder<'a>(size: f32) -> Element<'a, Message> {
    container(icon::from_name("audio-x-generic-symbolic").size((size / 2.5) as u16).icon())
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .class(theme::Container::Card)
        .into()
}

fn art_image<'a>(handle: Option<image::Handle>, size: f32) -> Element<'a, Message> {
    match handle {
        Some(h) => image(h)
            .width(Length::Fixed(size))
            .height(Length::Fixed(size))
            .content_fit(ContentFit::Cover)
            .into(),
        None => art_placeholder(size),
    }
}

fn duration_label(ms: Option<u64>) -> String {
    ms.map(format_ms).unwrap_or_default()
}

impl App {
    fn sidebar(&self) -> Element<'_, Message> {
        let mut col = Column::new()
            .spacing(4)
            .padding([16, 12])
            .width(Length::Fixed(SIDEBAR_WIDTH))
            .height(Length::Fill)
            .push(text::title4("Music Library"))
            .push(
                text_input::search_input("Search music…", &self.search)
                    .on_input(Message::SearchChanged)
                    .width(Length::Fill),
            )
            .push(space::Space::new().height(Length::Fixed(8.0)));

        for section in Section::ALL {
            let active = self.section == section && self.search.is_empty();
            let row = Row::new()
                .spacing(10)
                .align_y(Alignment::Center)
                .push(gold_bar(active))
                .push(icon::from_name(section.icon()).size(16).icon())
                .push(gold_text(text::body(section.label()), active));
            col = col.push(
                button::custom(row)
                    .class(theme::Button::Text)
                    .selected(active)
                    .width(Length::Fill)
                    .on_press(Message::Select(section)),
            );
        }

        let recent = self.library.recent_playlists(3);
        if !recent.is_empty() {
            col = col
                .push(space::Space::new().height(Length::Fixed(12.0)))
                .push(text::caption_heading("RECENT PLAYLISTS"));
            for i in recent {
                let p = &self.library.playlists[i];
                col = col.push(
                    button::custom(
                        Row::new()
                            .spacing(8)
                            .align_y(Alignment::Center)
                            .push(icon::from_name("view-list-symbolic").size(14).icon())
                            .push(text::body(&p.name)),
                    )
                    .class(theme::Button::Text)
                    .width(Length::Fill)
                    .on_press(Message::Open(Context::Playlist(i))),
                );
            }
        }

        col = col.push(space::vertical());
        if self.scanning {
            col = col.push(text::caption("Scanning library…"));
        }
        col.push(self.mini_player()).into()
    }

    fn mini_player(&self) -> Element<'_, Message> {
        let (title, artist) = match self.current_track() {
            Some(t) => (t.title.as_str(), t.artist.as_str()),
            None => ("Not playing", ""),
        };
        let play_icon = if self.is_playing() {
            "media-playback-pause-symbolic"
        } else {
            "media-playback-start-symbolic"
        };
        container(
            Row::new()
                .spacing(8)
                .align_y(Alignment::Center)
                .push(art_image(self.art.clone(), 40.0))
                .push(
                    Column::new()
                        .width(Length::Fill)
                        .push(text::caption_heading(title))
                        .push(text::caption(artist)),
                )
                .push(icon_button(play_icon, 16, false, Message::PlayPause)),
        )
        .padding(8)
        .class(theme::Container::Card)
        .into()
    }

    fn now_playing_card(&self) -> Element<'_, Message> {
        let track = self.current_track();
        let title = track.map_or("Nothing playing", |t| t.title.as_str());
        let subtitle = track.map_or_else(
            || "Pick an album, playlist or file to start".to_string(),
            |t| format!("{} · {}", t.artist, t.album),
        );
        let dur_s = self.duration_ms as f32 / 1000.0;
        let max = dur_s.max(1.0);
        let pos_s = self
            .seek_preview
            .unwrap_or(self.position_ms as f32 / 1000.0)
            .clamp(0.0, max);

        let seek = Row::new()
            .spacing(10)
            .align_y(Alignment::Center)
            .push(text::caption(format_ms((pos_s * 1000.0) as u64)))
            .push(
                slider(0.0..=max, pos_s, Message::SeekPreview)
                    .on_release(Message::SeekCommit)
                    .width(Length::Fill),
            )
            .push(text::caption(format_ms(self.duration_ms)));

        let play_icon = if self.is_playing() {
            "media-playback-pause-symbolic"
        } else {
            "media-playback-start-symbolic"
        };
        let repeat_icon = match self.repeat {
            RepeatMode::One => "media-playlist-repeat-song-symbolic",
            _ => "media-playlist-repeat-symbolic",
        };
        let volume_pct = (self.volume * 100.0).round() as u32;
        let volume_icon = match volume_pct {
            0 => "audio-volume-muted-symbolic",
            1..=33 => "audio-volume-low-symbolic",
            34..=66 => "audio-volume-medium-symbolic",
            _ => "audio-volume-high-symbolic",
        };
        let controls = Row::new()
            .spacing(8)
            .align_y(Alignment::Center)
            .push(icon_button("media-playlist-shuffle-symbolic", 16, self.queue.shuffle(), Message::ToggleShuffle))
            .push(icon_button("media-skip-backward-symbolic", 20, false, Message::Previous))
            .push(
                button::custom(icon::from_name(play_icon).size(24).icon())
                    .padding(14)
                    .class(gold_button())
                    .on_press(Message::PlayPause),
            )
            .push(icon_button("media-skip-forward-symbolic", 20, false, Message::Next))
            .push(icon_button(repeat_icon, 16, self.repeat != RepeatMode::Off, Message::CycleRepeat))
            .push(space::horizontal())
            .push(icon::from_name(volume_icon).size(16).icon())
            .push(
                slider(0.0..=100.0, volume_pct as f32, Message::Volume).width(Length::Fixed(120.0)),
            )
            .push(text::caption(format!("{volume_pct}%")));

        let info = Column::new()
            .spacing(8)
            .width(Length::Fill)
            .push(gold_text(text::caption_heading("NOW PLAYING"), true))
            .push(text::title3(title))
            .push(text::body(subtitle))
            .push(seek)
            .push(controls);

        container(
            Row::new()
                .spacing(20)
                .align_y(Alignment::Center)
                .push(art_image(self.art.clone(), 150.0))
                .push(info),
        )
        .padding(16)
        .width(Length::Fill)
        .class(theme::Container::Card)
        .into()
    }

    fn lyrics_panel(&self, compact: bool) -> Element<'_, Message> {
        let lyrics = &self.lyrics;
        let sync_note = if lyrics.is_empty() {
            ""
        } else if lyrics.synced {
            " · Synced live with audio"
        } else {
            " · Not time-synced"
        };
        let title = if lyrics.is_transcript() {
            "Spoken Transcript"
        } else {
            "Lyrics & Spoken Transcript"
        };
        let mut col = Column::new().spacing(6).width(Length::Fill).push(
            Row::new()
                .align_y(Alignment::Center)
                .push(text::heading(title))
                .push(text::caption(sync_note)),
        );

        if self.current.is_none() {
            col = col.push(text::body("Lyrics and transcripts appear here while a track plays."));
        } else if lyrics.is_empty() {
            col = col
                .push(text::body("No lyrics or transcript for this track yet."))
                .push(text::caption(
                    "A file with the lyrics (.lrc) next to the song is shown here.",
                ));
        } else {
            let len = lyrics.lines.len();
            let anchor = self.active_line.unwrap_or_else(|| {
                lyrics.lines.partition_point(|l| l.start_ms <= self.position_ms).min(len - 1)
            });
            let (before, window) = if compact { (0, 2) } else { (3, 10) };
            let start = if lyrics.synced { anchor.saturating_sub(before) } else { 0 };
            let end = if lyrics.synced || compact { (start + window).min(len) } else { len };
            let mut lines = Column::new().spacing(2).width(Length::Fill);
            for i in start..end {
                let line = &lyrics.lines[i];
                let active = self.active_line == Some(i);
                let body = if line.text.is_empty() { "♪" } else { line.text.as_str() };
                let mut row = Row::new().spacing(12).align_y(Alignment::Center);
                if lyrics.synced {
                    row = row.push(text::caption(format_ms(line.start_ms)).width(Length::Fixed(48.0)));
                }
                row = row.push(
                    gold_text(text(body).size(if active { 19.0 } else { 15.0 }), active)
                        .width(Length::Fill),
                );
                if active {
                    row = row.push(gold_text(
                        text::caption(format!("Active · {}", format_ms(self.position_ms))),
                        true,
                    ));
                }
                lines = lines.push(if lyrics.synced {
                    button::custom(row)
                        .class(theme::Button::Text)
                        .width(Length::Fill)
                        .on_press(Message::SeekTo(line.start_ms))
                        .into()
                } else {
                    Element::from(row)
                });
            }
            col = col.push(if compact || lyrics.synced {
                Element::from(lines)
            } else {
                scrollable(lines).height(Length::Fill).into()
            });
        }
        if !compact {
            col = col.push(space::vertical());
        }
        col = col.push(text::caption(lyrics.source_label()));

        container(col)
            .padding(16)
            .width(Length::Fill)
            .height(if compact { Length::Shrink } else { Length::Fill })
            .class(theme::Container::Card)
            .into()
    }

    fn track_row(&self, ctx: Context, pos: usize, idx: usize, number: Option<u32>) -> Element<'_, Message> {
        let t = &self.library.tracks[idx];
        let current = self.current == Some(idx);
        let mut row = Row::new()
            .spacing(12)
            .align_y(Alignment::Center)
            .push(text::caption(number.map(|n| n.to_string()).unwrap_or_default()).width(Length::Fixed(28.0)))
            .push(
                Column::new()
                    .width(Length::Fill)
                    .push(gold_text(text::body(&t.title), current))
                    .push(text::caption(format!("{} · {}", t.artist, t.album))),
            );
        if t.lrc_path.is_some() {
            row = row.push(text::caption("LRC"));
        }
        if t.has_transcript {
            row = row.push(text::caption("Transcript"));
        }
        row = row.push(text::caption(duration_label(t.duration_ms)));
        button::custom(row)
            .class(theme::Button::Text)
            .width(Length::Fill)
            .on_press(Message::PlayFrom(ctx, pos))
            .into()
    }

    fn track_list(&self, ctx: Context, tracks: &[usize], numbered: bool) -> Column<'_, Message, cosmic::Theme> {
        let mut col = Column::new().spacing(2).width(Length::Fill);
        for (pos, &idx) in tracks.iter().enumerate() {
            let number = if numbered { self.library.tracks[idx].track_no } else { Some(pos as u32 + 1) };
            col = col.push(self.track_row(ctx, pos, idx, number));
        }
        col
    }

    fn header<'a>(&'a self, title: String, subtitle: String, play: Option<Message>) -> Element<'a, Message> {
        let mut row = Row::new()
            .spacing(10)
            .align_y(Alignment::Center)
            .push(
                Column::new()
                    .width(Length::Fill)
                    .push(text::title3(title))
                    .push(text::caption(subtitle)),
            );
        if self.detail.is_some() {
            row = row.push(button::standard("Back").on_press(Message::Back));
        }
        if let Some(msg) = play {
            row = row.push(button::suggested("Play").on_press(msg));
        }
        row.into()
    }

    fn albums_view(&self) -> Element<'_, Message> {
        if let Some(Context::Album(i)) = self.detail {
            if let Some(album) = self.albums.get(i) {
                let minutes = album.duration_ms / 60_000;
                let meta = [
                    album.year.map(|y| y.to_string()),
                    Some(format!("{} tracks", album.tracks.len())),
                    (minutes > 0).then(|| format!("{minutes} min")),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ");
                let top = Row::new()
                    .spacing(16)
                    .align_y(Alignment::Center)
                    .push(art_image(album.art.clone().map(image::Handle::from_path), 96.0))
                    .push(self.header(
                        album.title.clone(),
                        format!("{} · {meta}", album.artist),
                        Some(Message::PlayFrom(Context::Album(i), 0)),
                    ));
                return Column::new()
                    .spacing(12)
                    .push(top)
                    .push(scrollable(self.track_list(Context::Album(i), &album.tracks, true)).height(Length::Fill))
                    .into();
            }
        }
        if self.albums.is_empty() {
            return self.empty_state("No albums yet", "Music in your Music folder shows up here, grouped by album.");
        }
        let mut grid = Column::new().spacing(16);
        for (chunk_no, chunk) in self.albums.chunks(ALBUM_COLUMNS).enumerate() {
            let mut row = Row::new().spacing(16);
            for (j, album) in chunk.iter().enumerate() {
                let i = chunk_no * ALBUM_COLUMNS + j;
                let tile = Column::new()
                    .spacing(4)
                    .push(art_image(album.art.clone().map(image::Handle::from_path), 150.0))
                    .push(text::body(&album.title))
                    .push(text::caption(&album.artist));
                row = row.push(
                    button::custom(tile)
                        .class(theme::Button::Text)
                        .width(Length::Fixed(170.0))
                        .on_press(Message::Open(Context::Album(i))),
                );
            }
            grid = grid.push(row);
        }
        Column::new()
            .spacing(12)
            .push(self.header("Albums".into(), format!("{} albums", self.albums.len()), None))
            .push(scrollable(grid).height(Length::Fill))
            .into()
    }

    fn artists_view(&self) -> Element<'_, Message> {
        if let Some(Context::Artist(i)) = self.detail {
            if let Some(artist) = self.artists.get(i) {
                return Column::new()
                    .spacing(12)
                    .push(self.header(
                        artist.name.clone(),
                        format!("{} albums · {} tracks", artist.albums.len(), artist.tracks.len()),
                        Some(Message::PlayFrom(Context::Artist(i), 0)),
                    ))
                    .push(scrollable(self.track_list(Context::Artist(i), &artist.tracks, false)).height(Length::Fill))
                    .into();
            }
        }
        if self.artists.is_empty() {
            return self.empty_state("No artists yet", "Artists appear once your Music folder has been scanned.");
        }
        let mut list = Column::new().spacing(2);
        for (i, a) in self.artists.iter().enumerate() {
            list = list.push(
                button::custom(
                    Row::new()
                        .spacing(12)
                        .align_y(Alignment::Center)
                        .push(icon::from_name("avatar-default-symbolic").size(24).icon())
                        .push(
                            Column::new()
                                .push(text::body(&a.name))
                                .push(text::caption(format!("{} albums · {} tracks", a.albums.len(), a.tracks.len()))),
                        ),
                )
                .class(theme::Button::Text)
                .width(Length::Fill)
                .on_press(Message::Open(Context::Artist(i))),
            );
        }
        Column::new()
            .spacing(12)
            .push(self.header("Artists".into(), format!("{} artists", self.artists.len()), None))
            .push(scrollable(list).height(Length::Fill))
            .into()
    }

    fn playlists_view(&self) -> Element<'_, Message> {
        if let Some(Context::Playlist(i)) = self.detail {
            if let Some(p) = self.library.playlists.get(i) {
                let tracks = self.library.playlist_tracks(p);
                return Column::new()
                    .spacing(12)
                    .push(self.header(
                        p.name.clone(),
                        format!("{} tracks · {}", tracks.len(), p.path.display()),
                        Some(Message::PlayFrom(Context::Playlist(i), 0)),
                    ))
                    .push(scrollable(self.track_list(Context::Playlist(i), &tracks, false)).height(Length::Fill))
                    .into();
            }
        }
        let mut save = button::standard("Save Queue as Playlist");
        if !self.queue.is_empty() {
            save = save.on_press(Message::SaveQueue);
        }
        let top = Row::new()
            .align_y(Alignment::Center)
            .push(
                Column::new()
                    .width(Length::Fill)
                    .push(text::title3("Playlists"))
                    .push(text::caption(format!("{} playlists", self.library.playlists.len()))),
            )
            .push(save);
        let mut list = Column::new().spacing(2);
        for (i, p) in self.library.playlists.iter().enumerate() {
            list = list.push(
                button::custom(
                    Row::new()
                        .spacing(12)
                        .align_y(Alignment::Center)
                        .push(icon::from_name("view-list-symbolic").size(20).icon())
                        .push(
                            Column::new()
                                .push(text::body(&p.name))
                                .push(text::caption(format!("{} entries", p.entries.len()))),
                        ),
                )
                .class(theme::Button::Text)
                .width(Length::Fill)
                .on_press(Message::Open(Context::Playlist(i))),
            );
        }
        if self.library.playlists.is_empty() {
            list = list.push(text::body(
                "No playlists yet. .m3u files in your music folders show up here, or save the current queue.",
            ));
        }
        Column::new()
            .spacing(12)
            .push(top)
            .push(scrollable(list).height(Length::Fill))
            .into()
    }

    fn local_audio_view(&self) -> Element<'_, Message> {
        let home = dirs::home_dir();
        let pretty = |dir: &Path| -> String {
            match home.as_deref().and_then(|h| dir.strip_prefix(h).ok()) {
                Some(rel) => format!("~/{}", rel.display()),
                None => dir.display().to_string(),
            }
        };
        if self.folders.is_empty() {
            return self.empty_state(
                "No local audio found",
                "Audio files in Music, Downloads and Recordings appear here, with or without tags.",
            );
        }
        let mut col = Column::new().spacing(6);
        for (fi, (dir, tracks)) in self.folders.iter().enumerate() {
            col = col.push(
                Row::new()
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(icon::from_name("folder-symbolic").size(16).icon())
                    .push(text::heading(pretty(dir))),
            );
            for (pos, &idx) in tracks.iter().enumerate() {
                let t = &self.library.tracks[idx];
                let current = self.current == Some(idx);
                let mut row = Row::new()
                    .spacing(12)
                    .align_y(Alignment::Center)
                    .push(gold_text(text::body(t.file_name()), current).width(Length::Fill));
                if t.lrc_path.is_some() {
                    row = row.push(text::caption("LRC"));
                }
                if t.has_transcript {
                    row = row.push(text::caption("Transcript"));
                }
                row = row.push(text::caption(duration_label(t.duration_ms)));
                col = col.push(
                    button::custom(row)
                        .class(theme::Button::Text)
                        .width(Length::Fill)
                        .on_press(Message::PlayFrom(Context::Folder(fi), pos)),
                );
            }
        }
        Column::new()
            .spacing(12)
            .push(self.header("Local Audio".into(), format!("{} files", self.library.tracks.len()), None))
            .push(scrollable(col).height(Length::Fill))
            .into()
    }

    fn search_view(&self) -> Element<'_, Message> {
        let count = self.search_results.len();
        let subtitle = if count >= SEARCH_LIMIT {
            format!("First {SEARCH_LIMIT} matches")
        } else {
            format!("{count} matches")
        };
        Column::new()
            .spacing(12)
            .push(self.header(
                format!("Results for \u{201c}{}\u{201d}", self.search.trim()),
                subtitle,
                (count > 0).then_some(Message::PlayFrom(Context::Search, 0)),
            ))
            .push(scrollable(self.track_list(Context::Search, &self.search_results, false)).height(Length::Fill))
            .into()
    }

    fn empty_state<'a>(&self, title: &'a str, body: &'a str) -> Element<'a, Message> {
        container(
            Column::new()
                .spacing(8)
                .align_x(Alignment::Center)
                .push(icon::from_name("folder-music-symbolic").size(48).icon())
                .push(text::title4(title))
                .push(text::body(body))
                .push(button::standard("Rescan Library").on_press(Message::Rescan)),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .into()
    }
}

impl cosmic::Application for App {
    type Executor = cosmic::SingleThreadExecutor;
    type Flags = Args;
    type Message = Message;
    const APP_ID: &'static str = APP_ID;

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn on_close_requested(&self, id: cosmic::iced::window::Id) -> Option<Self::Message> {
        if self.core.main_window_id() == Some(id) {
            crate::end_now();
        }
        None
    }

    fn init(core: Core, args: Self::Flags) -> (Self, Task<Self::Message>) {
        let persisted = load_persisted();
        let (player, status) = match Player::new() {
            Ok(p) => (Some(p), None),
            Err(e) => {
                tracing::error!("{e}");
                (None, Some(e))
            }
        };
        let mut queue = Queue::default();
        queue.set_shuffle(persisted.shuffle);
        let mut app = Self {
            core,
            library: Arc::new(Library::default()),
            albums: Vec::new(),
            artists: Vec::new(),
            folders: Vec::new(),
            scanning: true,
            section: Section::NowPlaying,
            detail: None,
            search: String::new(),
            search_results: Vec::new(),
            player,
            queue,
            repeat: persisted.repeat,
            volume: persisted.volume.clamp(0.0, 1.0),
            current: None,
            position_ms: 0,
            duration_ms: 0,
            seek_preview: None,
            art: None,
            art_file: None,
            lyrics: Lyrics::default(),
            active_line: None,
            status,
            mpris_tx: None,
            last_mpris: None,
            automation: None,
        };
        app.set_header_title("Music".into());
        let mut tasks = vec![Self::scan_task()];
        if let Some(jump) = args.jump() {
            tasks.push(app.open_path(PathBuf::from(jump.path), u64::from(jump.start_sec) * 1000));
        }
        (app, Task::batch(tasks))
    }

    fn view(&self) -> Element<'_, Self::Message> {
        let content = if !self.search.trim().is_empty() {
            self.search_view()
        } else {
            match self.section {
                Section::NowPlaying => self.lyrics_panel(false),
                Section::Albums => self.albums_view(),
                Section::Artists => self.artists_view(),
                Section::Playlists => self.playlists_view(),
                Section::LocalAudio => self.local_audio_view(),
            }
        };

        let mut main = Column::new()
            .spacing(14)
            .padding([16, 20])
            .width(Length::Fill)
            .height(Length::Fill);
        if let Some(status) = &self.status {
            main = main.push(text::caption(status));
        }
        main = main
            .push(self.now_playing_card())
            .push(container(content).width(Length::Fill).height(Length::Fill));
        let showing_lyrics = self.section == Section::NowPlaying && self.search.trim().is_empty();
        if !showing_lyrics && self.lyrics.synced && self.active_line.is_some() {
            main = main.push(self.lyrics_panel(true));
        }

        Row::new()
            .width(Length::Fill)
            .height(Length::Fill)
            .push(self.sidebar())
            .push(divider::vertical::default())
            .push(main)
            .into()
    }

    fn update(&mut self, message: Self::Message) -> Task<Self::Message> {
        let task = self.handle(message);
        self.sync_outputs();
        task
    }

    fn subscription(&self) -> Subscription<Self::Message> {
        let mut subs = vec![crate::mpris::subscription(), crate::automation::subscription()];
        if self.is_playing() {
            subs.push(cosmic::iced::time::every(TICK).map(|_| Message::Tick));
        }
        Subscription::batch(subs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section_ids_round_trip() {
        for s in Section::ALL {
            assert_eq!(Section::from_id(s.id()), Some(s));
        }
        assert_eq!(Section::from_id("nope"), None);
    }
}
