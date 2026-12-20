// SPDX-License-Identifier: GPL-3.0-only
//! Ultima Player additions to the COSMIC Media Player fork. Kept out of upstream's
//! files so `git subtree pull` stays easy; `main.rs` only calls the hooks below.
//!
//! - VA-API decoder preference and the `1080p · 24fps · Hardware Accelerated VA-API` title
//! - live ASR caption overlay from the indexer's transcript
//! - clickable timeline event markers on the seek bar, event chips (compact window)
//! - "Timeline Events & Chapters" thumbnail strip with Tag Video and Export Clip
//! - `org.ultima.AppAutomation` over D-Bus

pub mod automation;
pub mod clip;
pub mod media_info;
pub mod sources;
pub mod timeline;

use cosmic::app::Task;
use cosmic::iced::{Alignment, Background, Border, Color, ContentFit, Length};
use cosmic::widget;
use cosmic::{Application, Element, action, font, theme};
use iced_video_player::Position;
use std::num::NonZero;
use std::path::PathBuf;
use std::time::Duration;

use crate::{App, Message, fl};
use automation::Command;
use media_info::{Decoder, MediaInfo};
use timeline::{Timeline, format_timestamp};

/// Warm gold accent of the Ultima design (`#D4A853`).
pub const GOLD: Color = Color::from_rgb(0xD4 as f32 / 255.0, 0xA8 as f32 / 255.0, 0x53 as f32 / 255.0);
/// Dark frosted glass behind captions and the chapter strip.
const GLASS: Color = Color::from_rgba(0.07, 0.065, 0.06, 0.78);
/// Chapter cards shown at once in the strip.
const STRIP_CARDS: usize = 6;
const THUMB_W: f32 = 144.0;
const THUMB_H: f32 = 81.0;

pub struct UltimaState {
    pub info: MediaInfo,
    info_probes: u8,
    pub timeline: Timeline,
    pub thumbnails: Vec<Option<widget::image::Handle>>,
    pub captions: bool,
    /// Seek here once the next file is playing (`--start-sec`, automation `open`).
    pub pending_start: Option<f64>,
    pub tag_input: Option<String>,
    pub status: Option<String>,
    pub exporting: bool,
}

impl UltimaState {
    pub fn new(start_sec: Option<f64>) -> Self {
        Self {
            info: MediaInfo::default(),
            info_probes: 0,
            timeline: Timeline::default(),
            thumbnails: Vec::new(),
            captions: true,
            pending_start: start_sec.filter(|s| s.is_finite() && *s > 0.0),
            tag_input: None,
            status: None,
            exporting: false,
        }
    }
}

#[derive(Clone, Debug)]
pub enum UltimaMessage {
    TimelineLoaded(url::Url, Timeline),
    Thumbnails(url::Url, Vec<widget::image::Handle>),
    JumpToEvent(usize),
    PreviousChapter,
    NextChapter,
    ToggleCaptions,
    TagStart,
    TagInput(String),
    TagSave,
    TagCancel,
    TagDone(Result<String, String>),
    ExportClip,
    ExportDone(Result<PathBuf, String>),
    Automation(Command),
}

fn ultima(message: UltimaMessage) -> Message {
    Message::Ultima(message)
}

impl App {
    /// After a file is loaded: probe the stream and fetch its transcript and events.
    pub(crate) fn ultima_on_load(&mut self) -> Task<Message> {
        self.ultima.info = self.video_opt.as_ref().map(MediaInfo::probe).unwrap_or_default();
        self.ultima.info_probes = 0;
        self.ultima_sync_snapshot();

        let Some(url) = self.flags.url_opt.clone() else {
            return Task::none();
        };
        let Ok(path) = url.to_file_path() else {
            return Task::none();
        };
        Task::perform(
            async move {
                let timeline = tokio::task::spawn_blocking(move || sources::load_timeline(&path))
                    .await
                    .unwrap_or_default();
                action::app(ultima(UltimaMessage::TimelineLoaded(url, timeline)))
            },
            |x| x,
        )
    }

    pub(crate) fn ultima_on_close(&mut self) {
        // `pending_start` survives: `load` closes the old file before opening the new one.
        self.ultima.info = MediaInfo::default();
        self.ultima.timeline = Timeline::default();
        self.ultima.thumbnails.clear();
        self.ultima.tag_input = None;
        self.ultima.status = None;
        self.ultima_sync_snapshot();
    }

    /// Every new frame (or audio tick): pending seeks, late stream info, snapshot.
    pub(crate) fn ultima_on_frame(&mut self) -> Task<Message> {
        if let Some(start) = self.ultima.pending_start.take() {
            self.ultima_jump(start);
        }

        let mut task = Task::none();
        let needs_probe = self.ultima.info.width == 0 || self.ultima.info.decoder == Decoder::Unknown;
        if needs_probe
            && self.ultima.info_probes < 3
            && let Some(video) = self.video_opt.as_ref().filter(|video| video.has_video())
        {
            self.ultima.info_probes += 1;
            let info = MediaInfo::probe(video);
            if info != self.ultima.info {
                self.ultima.info = info;
                task = self.update_title();
            }
        }

        self.ultima_sync_snapshot();
        task
    }

    pub(crate) fn ultima_title(&self) -> String {
        let (Some(url), Some(_)) = (&self.flags.url_opt, &self.video_opt) else {
            return fl!("ultima-player");
        };
        let name = url
            .to_file_path()
            .ok()
            .and_then(|path| path.file_name().map(|name| name.to_string_lossy().into_owned()))
            .or_else(|| {
                url.path_segments()
                    .and_then(|mut segments| segments.next_back())
                    .filter(|segment| !segment.is_empty())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| url.to_string());
        let details = self.ultima.info.describe();
        if details.is_empty() {
            name
        } else {
            format!("{name} — {details}")
        }
    }

    fn ultima_sync_snapshot(&self) {
        let caption = self
            .ultima
            .timeline
            .cue_at(self.position)
            .filter(|_| self.ultima.captions)
            .map(|cue| cue.text.clone());
        automation::with_snapshot(|snapshot| {
            snapshot.uri = self.flags.url_opt.as_ref().map(url::Url::to_string);
            snapshot.title = self.ultima_title();
            snapshot.position = self.position;
            snapshot.duration = self.duration;
            snapshot.paused = self.video_opt.as_ref().is_none_or(|video| video.paused());
            snapshot.captions = self.ultima.captions;
            snapshot.caption = caption;
            if snapshot.timeline != self.ultima.timeline {
                snapshot.timeline = self.ultima.timeline.clone();
            }
        });
    }

    fn ultima_jump(&mut self, secs: f64) {
        let Some(video) = &mut self.video_opt else {
            return;
        };
        let target = if self.duration > 0.0 {
            secs.clamp(0.0, self.duration)
        } else {
            secs.max(0.0)
        };
        self.position = target;
        crate::seek(video, Duration::from_secs_f64(target), true);
        self.update_controls(true);
    }

    pub(crate) fn update_ultima(&mut self, message: UltimaMessage) -> Task<Message> {
        match message {
            UltimaMessage::TimelineLoaded(url, timeline) => {
                if self.flags.url_opt.as_ref() != Some(&url) {
                    return Task::none();
                }
                log::info!(
                    "{} captions, {} timeline events for {url}",
                    timeline.cues.len(),
                    timeline.events.len()
                );
                self.ultima.thumbnails = vec![None; timeline.events.len()];
                let positions: Vec<f64> = timeline
                    .events
                    .iter()
                    .map(|event| (event.start + 0.5).min((self.duration - 0.1).max(0.0)))
                    .collect();
                self.ultima.timeline = timeline;
                self.ultima_sync_snapshot();
                if !positions.is_empty() && self.video_opt.as_ref().is_some_and(|v| v.has_video()) {
                    return thumbnail_task(url, positions);
                }
            }
            UltimaMessage::Thumbnails(url, handles) => {
                if self.flags.url_opt.as_ref() == Some(&url) {
                    self.ultima.thumbnails = handles.into_iter().map(Some).collect();
                }
            }
            UltimaMessage::JumpToEvent(index) => {
                if let Some(event) = self.ultima.timeline.events.get(index) {
                    let start = event.start;
                    self.ultima_jump(start);
                }
            }
            UltimaMessage::PreviousChapter => {
                if let Some(start) = self.ultima.timeline.previous_event_start(self.position) {
                    self.ultima_jump(start);
                }
            }
            UltimaMessage::NextChapter => {
                if let Some(start) = self.ultima.timeline.next_event_start(self.position) {
                    self.ultima_jump(start);
                }
            }
            UltimaMessage::ToggleCaptions => {
                self.ultima.captions = !self.ultima.captions;
                self.ultima_sync_snapshot();
            }
            UltimaMessage::TagStart => {
                let suggestion = self
                    .ultima
                    .timeline
                    .event_index_at(self.position)
                    .map(|i| self.ultima.timeline.events[i].label.clone())
                    .unwrap_or_default();
                self.ultima.tag_input = Some(suggestion);
                self.update_controls(true);
            }
            UltimaMessage::TagInput(value) => {
                self.ultima.tag_input = Some(value);
                self.update_controls(true);
            }
            UltimaMessage::TagCancel => self.ultima.tag_input = None,
            UltimaMessage::TagSave => {
                let tag = self.ultima.tag_input.take().unwrap_or_default();
                return self.ultima_save_tag(tag);
            }
            UltimaMessage::TagDone(result) => {
                self.ultima.status = Some(match result {
                    Ok(tag) => fl!("tag-saved", tag = tag),
                    Err(error) => fl!("tag-failed", error = error),
                });
            }
            UltimaMessage::ExportClip => return self.ultima_export_clip(),
            UltimaMessage::ExportDone(result) => {
                self.ultima.exporting = false;
                self.ultima.status = Some(match result {
                    Ok(path) => fl!("clip-exported", path = path.display().to_string()),
                    Err(error) => fl!("clip-failed", error = error),
                });
            }
            UltimaMessage::Automation(command) => return self.ultima_automation(command),
        }
        Task::none()
    }

    fn ultima_automation(&mut self, command: Command) -> Task<Message> {
        match command {
            Command::Open { uri, start_sec } => {
                self.ultima.pending_start = start_sec.filter(|s| s.is_finite() && *s > 0.0);
                self.update(Message::FileLoad(uri))
            }
            Command::Play => self.update(Message::Play),
            Command::Pause => self.update(Message::Pause),
            Command::PlayPause => self.update(Message::PlayPause),
            Command::Seek(secs) => {
                self.ultima_jump(secs);
                Task::none()
            }
            Command::SeekRelative(secs) => self.update(Message::SeekRelative(secs)),
            Command::NextChapter => self.update_ultima(UltimaMessage::NextChapter),
            Command::PreviousChapter => self.update_ultima(UltimaMessage::PreviousChapter),
            Command::JumpToEvent(index) => self.update_ultima(UltimaMessage::JumpToEvent(index)),
            Command::SetCaptions(enabled) => {
                self.ultima.captions = enabled.unwrap_or(!self.ultima.captions);
                self.ultima_sync_snapshot();
                Task::none()
            }
            Command::Fullscreen => self.update(Message::Fullscreen),
            Command::SetVolume(volume) => self.update(Message::AudioVolume(volume)),
            Command::ExportClip => self.ultima_export_clip(),
            Command::TagVideo(tag) => self.ultima_save_tag(tag),
        }
    }

    fn ultima_local_file(&self) -> Option<(url::Url, PathBuf)> {
        let url = self.flags.url_opt.clone()?;
        let path = url.to_file_path().ok()?;
        Some((url, path))
    }

    fn ultima_save_tag(&mut self, tag: String) -> Task<Message> {
        let tag = tag.trim().to_string();
        let Some((_, path)) = self.ultima_local_file().filter(|_| !tag.is_empty()) else {
            return Task::none();
        };
        Task::perform(
            async move {
                let (file, label) = (path.clone(), tag.clone());
                let result = tokio::task::spawn_blocking(move || sources::add_tag(&file, &label))
                    .await
                    .unwrap_or_else(|err| Err(err.to_string()));
                let result = match result {
                    Ok(tags) => {
                        sources::notify_search_tags(path.to_string_lossy().into_owned(), tags).await;
                        Ok(tag)
                    }
                    Err(err) => Err(err),
                };
                action::app(ultima(UltimaMessage::TagDone(result)))
            },
            |x| x,
        )
    }

    fn ultima_export_clip(&mut self) -> Task<Message> {
        if self.ultima.exporting {
            return Task::none();
        }
        let Some((url, path)) = self.ultima_local_file() else {
            return Task::none();
        };
        let range = self
            .ultima
            .timeline
            .event_index_at(self.position)
            .and_then(|i| self.ultima.timeline.chapter_range(i, self.duration));
        let (start, end) = range.unwrap_or_else(|| {
            let end = (self.position + 30.0).min(self.duration.max(self.position + 1.0));
            (self.position, end)
        });
        let with_audio = !self.audio_codes.is_empty();
        self.ultima.exporting = true;
        self.ultima.status = Some(fl!("exporting-clip"));
        Task::perform(
            async move {
                let result = tokio::task::spawn_blocking(move || {
                    clip::export(&url, &path, start, end, with_audio)
                })
                .await
                .unwrap_or_else(|err| Err(err.to_string()));
                action::app(ultima(UltimaMessage::ExportDone(result)))
            },
            |x| x,
        )
    }

    // ---- view pieces, placed by `App::view` ----

    /// The live caption, centred above the controls; shown even when they are hidden.
    pub(crate) fn ultima_caption(&self) -> Option<Element<'_, Message>> {
        if !self.ultima.captions {
            return None;
        }
        let cue = self.ultima.timeline.cue_at(self.position)?;
        let bubble = widget::container(widget::text(cue.text.as_str()).size(20.0))
            .padding([6.0f32, 14.0f32])
            .max_width(760.0)
            .class(theme::Container::custom(|_theme| glass_style(10.0)));
        Some(
            widget::row::with_capacity(3)
                .push(widget::space::horizontal())
                .push(bubble)
                .push(widget::space::horizontal())
                .padding([4.0f32, 0.0f32])
                .into(),
        )
    }

    /// The seek slider with clickable event markers lined up above it.
    pub(crate) fn ultima_seek_bar<'a>(&'a self, slider: Element<'a, Message>) -> Element<'a, Message> {
        let events = &self.ultima.timeline.events;
        if events.is_empty() || self.duration <= 0.0 {
            return slider;
        }
        let current = self.ultima.timeline.event_index_at(self.position);
        let portion = |secs: f64| ((secs / self.duration).clamp(0.0, 1.0) * 1000.0).round() as u16;

        let mut strip = widget::row::with_capacity(events.len() * 2 + 1)
            .align_y(Alignment::Center)
            .width(Length::Fill);
        let mut last = 0.0;
        for (i, event) in events.iter().enumerate() {
            let start = event.start.clamp(0.0, self.duration);
            let gap = portion(start - last);
            if gap > 0 {
                strip = strip.push(
                    widget::container(widget::space::horizontal()).width(Length::FillPortion(gap)),
                );
            }
            let active = current == Some(i);
            let marker = widget::container(widget::space::horizontal())
                .width(Length::Fixed(4.0))
                .height(Length::Fixed(12.0))
                .class(theme::Container::custom(move |_theme| marker_style(active)));
            strip = strip.push(widget::tooltip(
                widget::mouse_area(marker).on_press(ultima(UltimaMessage::JumpToEvent(i))),
                widget::text(format!("{} {}", format_timestamp(event.start), event.label)),
                widget::tooltip::Position::Top,
            ));
            last = start;
        }
        let rest = portion(self.duration - last);
        if rest > 0 {
            strip = strip
                .push(widget::container(widget::space::horizontal()).width(Length::FillPortion(rest)));
        }

        widget::column::with_capacity(2)
            .width(Length::Fill)
            .push(strip)
            .push(slider)
            .into()
    }

    /// Extra control-bar buttons: Prev Chapter and the `Subtitles/ASR` toggle.
    pub(crate) fn ultima_control_buttons(&self) -> Vec<Element<'_, Message>> {
        let mut buttons = Vec::with_capacity(2);
        if !self.ultima.timeline.events.is_empty() {
            buttons.push(
                widget::tooltip(
                    widget::button::icon(
                        widget::icon::from_name("media-skip-backward-symbolic").size(16),
                    )
                    .on_press(ultima(UltimaMessage::PreviousChapter)),
                    widget::text(fl!("previous-chapter")),
                    widget::tooltip::Position::Top,
                )
                .into(),
            );
        }
        if !self.ultima.timeline.cues.is_empty() {
            let on = self.ultima.captions;
            let label = widget::container(
                widget::text(if on { fl!("captions-on") } else { fl!("captions-off") })
                    .size(13.0)
                    .font(font::bold()),
            )
            .class(theme::Container::custom(move |_theme| widget::container::Style {
                text_color: on.then_some(GOLD),
                ..Default::default()
            }));
            buttons.push(
                widget::button::custom(label)
                    .padding([4.0f32, 8.0f32])
                    .class(theme::Button::MenuItem)
                    .on_press(ultima(UltimaMessage::ToggleCaptions))
                    .into(),
            );
        }
        buttons
    }

    /// Below the controls: event chips in a compact window, the chapter strip otherwise.
    pub(crate) fn ultima_timeline_panel(&self) -> Option<Element<'_, Message>> {
        let has_video = self.video_opt.as_ref().is_some_and(|video| video.has_video());
        if self.ultima.timeline.events.is_empty() || !has_video {
            return None;
        }
        if self.core.is_condensed() {
            Some(self.ultima_event_chips())
        } else {
            Some(self.ultima_chapter_strip())
        }
    }

    fn visible_events(&self) -> std::ops::Range<usize> {
        let n = self.ultima.timeline.events.len();
        let current = self.ultima.timeline.event_index_at(self.position).unwrap_or(0);
        let first = current.saturating_sub(STRIP_CARDS / 2).min(n.saturating_sub(STRIP_CARDS));
        first..(first + STRIP_CARDS).min(n)
    }

    fn ultima_event_chips(&self) -> Element<'_, Message> {
        let current = self.ultima.timeline.event_index_at(self.position);
        let mut row = widget::row::with_capacity(STRIP_CARDS)
            .spacing(6)
            .align_y(Alignment::Center);
        for i in self.visible_events() {
            let event = &self.ultima.timeline.events[i];
            let active = current == Some(i);
            let chip = widget::container(
                widget::text(format!("{} {}", format_timestamp(event.start), event.label)).size(12.0),
            )
            .padding([3.0f32, 10.0f32])
            .class(theme::Container::custom(move |_theme| card_style(active, 12.0)));
            row = row.push(
                widget::button::custom(chip)
                    .padding(0)
                    .class(theme::Button::MenuItem)
                    .on_press(ultima(UltimaMessage::JumpToEvent(i))),
            );
        }
        widget::container(row)
            .padding([4.0f32, 8.0f32])
            .width(Length::Fill)
            .class(theme::Container::custom(|_theme| glass_style(0.0)))
            .into()
    }

    fn ultima_chapter_strip(&self) -> Element<'_, Message> {
        let current = self.ultima.timeline.event_index_at(self.position);

        let mut header = widget::row::with_capacity(6)
            .spacing(8)
            .align_y(Alignment::Center)
            .push(
                widget::text(fl!("timeline-events-chapters"))
                    .size(12.0)
                    .font(font::bold()),
            )
            .push(widget::space::horizontal());
        if let Some(status) = &self.ultima.status {
            header = header.push(widget::text(status.as_str()).size(12.0));
        }
        let local = self.ultima_local_file().is_some();
        if let Some(value) = &self.ultima.tag_input {
            header = header
                .push(
                    widget::text_input(fl!("tag-placeholder"), value.as_str())
                        .on_input(|value| ultima(UltimaMessage::TagInput(value)))
                        .width(Length::Fixed(180.0)),
                )
                .push(widget::button::suggested(fl!("save-tag")).on_press(ultima(UltimaMessage::TagSave)))
                .push(widget::button::standard(fl!("cancel")).on_press(ultima(UltimaMessage::TagCancel)));
        } else {
            let mut tag = widget::button::standard(fl!("tag-video"));
            if local {
                tag = tag.on_press(ultima(UltimaMessage::TagStart));
            }
            header = header.push(tag);
        }
        let mut export = widget::button::standard(fl!("export-clip"));
        if local && !self.ultima.exporting {
            export = export.on_press(ultima(UltimaMessage::ExportClip));
        }
        header = header.push(export);

        let mut cards = widget::row::with_capacity(STRIP_CARDS).spacing(8);
        for i in self.visible_events() {
            let event = &self.ultima.timeline.events[i];
            let active = current == Some(i);
            let thumb: Element<_> = match self.ultima.thumbnails.get(i).cloned().flatten() {
                Some(handle) => widget::image(handle)
                    .content_fit(ContentFit::Cover)
                    .width(Length::Fixed(THUMB_W))
                    .height(Length::Fixed(THUMB_H))
                    .into(),
                None => widget::container(
                    widget::column::with_capacity(3)
                        .align_x(Alignment::Center)
                        .width(Length::Fill)
                        .push(widget::space::vertical())
                        .push(widget::icon::from_name("video-x-generic-symbolic").size(32))
                        .push(widget::space::vertical()),
                )
                .width(Length::Fixed(THUMB_W))
                .height(Length::Fixed(THUMB_H))
                .into(),
            };
            let label = widget::container(
                widget::text(format!("{} · {}", format_timestamp(event.start), event.label))
                    .size(12.0),
            )
            .width(Length::Fixed(THUMB_W))
            .class(theme::Container::custom(move |_theme| widget::container::Style {
                text_color: active.then_some(GOLD),
                ..Default::default()
            }));
            let card = widget::container(
                widget::column::with_capacity(2)
                    .spacing(4)
                    .push(thumb)
                    .push(label),
            )
            .padding(4)
            .class(theme::Container::custom(move |_theme| card_style(active, 10.0)));
            cards = cards.push(
                widget::button::custom(card)
                    .padding(0)
                    .class(theme::Button::MenuItem)
                    .on_press(ultima(UltimaMessage::JumpToEvent(i))),
            );
        }

        widget::container(
            widget::column::with_capacity(2)
                .spacing(8)
                .push(header)
                .push(cards),
        )
        .padding([8.0f32, 12.0f32])
        .width(Length::Fill)
        .class(theme::Container::custom(|_theme| glass_style(0.0)))
        .into()
    }
}

fn glass_style(radius: f32) -> widget::container::Style {
    widget::container::Style {
        text_color: Some(Color::WHITE),
        icon_color: Some(Color::WHITE),
        background: Some(Background::Color(GLASS)),
        border: Border {
            radius: radius.into(),
            width: 0.0,
            color: Color::TRANSPARENT,
        },
        ..Default::default()
    }
}

fn marker_style(active: bool) -> widget::container::Style {
    widget::container::Style {
        background: Some(Background::Color(if active {
            GOLD
        } else {
            Color::from_rgba(1.0, 1.0, 1.0, 0.75)
        })),
        border: Border {
            radius: 2.0.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

fn card_style(active: bool, radius: f32) -> widget::container::Style {
    widget::container::Style {
        text_color: Some(Color::WHITE),
        icon_color: Some(Color::WHITE),
        background: Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.05))),
        border: Border {
            radius: radius.into(),
            width: if active { 2.0 } else { 1.0 },
            color: if active {
                GOLD
            } else {
                Color::from_rgba(1.0, 1.0, 1.0, 0.14)
            },
        },
        ..Default::default()
    }
}

fn thumbnail_task(url: url::Url, positions: Vec<f64>) -> Task<Message> {
    Task::perform(
        async move {
            let source = url.clone();
            let handles = tokio::task::spawn_blocking(move || generate_thumbnails(&source, &positions))
                .await
                .unwrap_or_default();
            action::app(ultima(UltimaMessage::Thumbnails(url, handles)))
        },
        |x| x,
    )
}

/// Grab one small frame per chapter from a second, muted pipeline.
fn generate_thumbnails(url: &url::Url, positions: &[f64]) -> Vec<widget::image::Handle> {
    let Ok(mut video) = crate::video::new_video(url, crate::video::VideoSettings { mute: true }) else {
        return Vec::new();
    };
    let positions = positions
        .iter()
        .map(|secs| Position::Time(Duration::from_secs_f64(secs.max(0.0))));
    // 1080p / 6 = 320×180, enough for a 144×81 card on HiDPI.
    match video.thumbnails(positions, NonZero::new(6).unwrap()) {
        Ok(handles) => handles,
        Err(err) => {
            log::warn!("failed to make chapter thumbnails: {err}");
            Vec::new()
        }
    }
}
