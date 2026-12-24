//! The Ultima Photos window (mockup 376): a 210px sidebar with Timeline, Favorites,
//! People & Faces, Places, Albums and Object Tags, and a chronological, location-grouped grid.

use crate::automation::{self, ActiveAppContext, AutomationResult, Reply, Request};
use crate::thumbs;
use crate::viewer::{self, Viewer};
use cosmic::app::{Core, Task};
use cosmic::iced::widget::container as iced_container;
use cosmic::iced::{Alignment, Background, Border, Color, ContentFit, Length, Subscription};
use cosmic::widget::{
    button, container, divider, flex_row, image, scrollable, search_input, text, tooltip, Column,
    Row, Space,
};
use cosmic::Element;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use ultima_photos_core::exif_info::DateSource;
use ultima_photos_core::favorites::FavoritesStore;
use ultima_photos_core::import::{import_destination, import_folder};
use ultima_photos_core::scan::{default_roots, scan_library};
use ultima_photos_core::thumbnails::file_uri;
use ultima_photos_core::{group_photos, Granularity, Library, Photo, View};

pub const APP_ID: &str = "org.ultima.Photos";
pub const SIDEBAR_WIDTH: f32 = 210.0;
/// Ultima's accent, `#D4A853`.
pub const GOLD: Color = Color {
    r: 0xD4 as f32 / 255.0,
    g: 0xA8 as f32 / 255.0,
    b: 0x53 as f32 / 255.0,
    a: 1.0,
};
const TILE: f32 = 156.0;
/// Photos rendered before "Show more", so huge libraries stay responsive.
const PAGE: usize = 600;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    People,
    Places,
    Albums,
    Objects,
}

#[derive(Debug, Clone)]
pub enum Message {
    Select(View),
    Search(String),
    ClearSearch,
    /// Nothing more was typed for a moment.
    AskContent(String),
    /// The file search has looked at what the photos show: the question, the photos, and whether it is still looking.
    FoundByContent(String, Vec<PathBuf>, bool),
    SetGranularity(Granularity),
    ToggleSection(Section),
    LibraryLoaded(Library),
    Rescan,
    ThumbnailsReady(Vec<(PathBuf, Option<PathBuf>)>, Vec<PathBuf>),
    ClickPhoto(PathBuf),
    ToggleFavorite,
    /// "Who is this?"
    AskWho,
    WhoChanged(String),
    SaveWho,
    WhoSaved(Result<String, String>),
    OpenSelected,
    CloseViewer,
    StepViewer(isize),
    Converted(PathBuf, Option<PathBuf>),
    EscapeViewer,
    ShowInFolder,
    ShowMore,
    Import,
    ImportFinished(Result<String, String>),
    Automation(Request, Reply),
}

pub struct PhotosApp {
    core: Core,
    library: Library,
    loading: bool,
    view: View,
    query: String,
    /// Photos that show what is searched for.
    by_content: HashSet<PathBuf>,
    granularity: Granularity,
    expanded: HashSet<Section>,
    /// Thumbnail per photo; `None` once tried and failed (placeholder tile).
    thumbs: HashMap<PathBuf, Option<image::Handle>>,
    selected: Option<PathBuf>,
    favorites: FavoritesStore,
    limit: usize,
    status: Option<String>,
    /// Name being typed for the person in the chosen photo.
    who: Option<String>,
    /// The picture shown large.
    viewer: Option<Viewer>,
}

/// Tells the face finder who is in a photo. It gives the name to the same face in the other photos too.
fn name_person(name: &str, photo: &Path) -> Result<String, String> {
    let out = std::process::Command::new("ultima-vision-worker")
        .args(["--name", name])
        .arg(photo)
        .output()
        .map_err(|_| "The part that recognises faces is missing.".to_string())?;
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr);
        return Err(said.lines().last().unwrap_or("No face was found in this photo.").to_string());
    }
    let answer = String::from_utf8_lossy(&out.stdout);
    let photos: u32 = answer.chars().filter(char::is_ascii_digit).collect::<String>().parse().unwrap_or(1);
    Ok(if photos == 1 { format!("{name} is in this photo.") } else { format!("{name} was found in {photos} photos.") })
}

fn scan_task() -> Task<Message> {
    Task::perform(
        async {
            tokio::task::spawn_blocking(|| scan_library(&default_roots()))
                .await
                .unwrap_or_default()
        },
        |lib| cosmic::Action::App(Message::LibraryLoaded(lib)),
    )
}

/// Asks the file search a little later, so that not every letter is a question.
fn ask_later(query: String, milliseconds: u64) -> Task<Message> {
    if query.trim().chars().count() < 3 {
        return Task::none();
    }
    Task::perform(
        async move {
            tokio::time::sleep(std::time::Duration::from_millis(milliseconds)).await;
            query
        },
        |query| cosmic::Action::App(Message::AskContent(query)),
    )
}

async fn ask_search(query: &str) -> Option<(Vec<PathBuf>, bool)> {
    let name = "org.ultima.Search";
    let reply = zbus::Connection::session()
        .await
        .ok()?
        .call_method(Some(name), "/org/ultima/Search", Some(name), "Search", &(query, "photos", 50u32))
        .await
        .ok()?;
    let text: String = reply.body().deserialize().ok()?;
    let found: serde_json::Value = serde_json::from_str(&text).ok()?;
    let photos = found["hits"]
        .as_array()?
        .iter()
        .filter_map(|h| h["path"].as_str())
        // The home folder can be written in two ways.
        .flat_map(|p| [PathBuf::from(p), std::fs::canonicalize(p).unwrap_or_default()])
        .collect();
    Some((photos, found["more_coming"] == true))
}

fn thumb_task(mut pending: Vec<PathBuf>) -> Task<Message> {
    if pending.is_empty() {
        return Task::none();
    }
    let rest = pending.split_off(pending.len().min(thumbs::BATCH));
    Task::perform(thumbs::resolve_batch(pending), move |done| {
        cosmic::Action::App(Message::ThumbnailsReady(done, rest.clone()))
    })
}

/// Gets a picture ready that cannot be drawn as it is.
fn convert_task(viewer: Option<&Viewer>) -> Task<Message> {
    let Some(path) = viewer.and_then(Viewer::to_convert) else {
        return Task::none();
    };
    let of = path.clone();
    Task::perform(async move { tokio::task::spawn_blocking(move || thumbs::convert(&path)).await }, move |done| {
        cosmic::Action::App(Message::Converted(of.clone(), done.ok().flatten()))
    })
}

fn open_with_default_app(path: &Path) -> std::io::Result<()> {
    std::process::Command::new("xdg-open").arg(path).spawn().map(|_| ())
}

impl PhotosApp {
    fn visible(&self) -> Vec<&Photo> {
        if self.query.trim().is_empty() {
            return self.library.filter(&self.view, "");
        }
        self.library
            .photos
            .iter()
            .filter(|p| self.view.includes(p) && (p.matches_query(&self.query) || self.by_content.contains(&p.path)))
            .collect()
    }

    /// Thumbnails still to resolve, in grid order.
    fn pending_thumbs(&self) -> Vec<PathBuf> {
        self.visible()
            .into_iter()
            .take(self.limit)
            .filter(|p| !self.thumbs.contains_key(&p.path))
            .map(|p| p.path.clone())
            .collect()
    }

    fn select_view(&mut self, view: View) -> Task<Message> {
        match &view {
            View::People | View::Person(_) => {
                self.expanded.insert(Section::People);
            }
            View::Places | View::Place(_) => {
                self.expanded.insert(Section::Places);
            }
            _ => {}
        }
        self.view = view;
        self.limit = PAGE;
        thumb_task(self.pending_thumbs())
    }

    /// Shows a photo large. Next and previous go through the photos on the screen.
    fn open(&mut self, path: &Path) {
        let list = group_photos(&self.visible(), self.granularity)
            .iter()
            .flat_map(|g| g.items.iter().copied())
            .map({
                let visible = self.visible();
                move |i| visible[i].path.clone()
            })
            .collect();
        self.selected = Some(path.to_path_buf());
        self.viewer = Some(Viewer::new(list, path));
    }

    fn set_favorite(&mut self, path: &Path, favorite: bool) -> Result<(), String> {
        if self.library.find(path).is_none() {
            return Err(format!("{} is not in the library", path.display()));
        }
        self.favorites
            .set(path, favorite)
            .map_err(|e| format!("Could not save the favourite: {e}"))?;
        self.library.set_favorite(path, favorite);
        Ok(())
    }

    fn active_context(&self) -> ActiveAppContext {
        let view_uri = format!(
            "ultima-photos://view/{}",
            serde_json::to_string(&self.view).unwrap_or_default()
        );
        ActiveAppContext {
            app_id: APP_ID.into(),
            active_uri: Some(
                self.selected
                    .as_deref()
                    .map(file_uri)
                    .unwrap_or(view_uri),
            ),
            selection: self
                .selected
                .iter()
                .map(|p| p.to_string_lossy().to_string())
                .collect(),
        }
    }

    fn execute(&mut self, action_id: &str, params_json: &str) -> (AutomationResult, Task<Message>) {
        let params = automation::parse_params(params_json);
        let target = params
            .path
            .as_deref()
            .map(PathBuf::from)
            .or_else(|| self.selected.clone());
        match action_id {
            "show_view" => match serde_json::from_str::<View>(params_json) {
                Ok(view) => {
                    let title = view.title();
                    let task = self.select_view(view);
                    let count = self.visible().len();
                    (AutomationResult::ok(format!("Showing {title} ({count} photos)"), None), task)
                }
                Err(e) => (AutomationResult::err(format!("Unknown view: {e}")), Task::none()),
            },
            "search" => {
                self.query = params.query.unwrap_or_default();
                self.limit = PAGE;
                let hits: Vec<String> = self
                    .visible()
                    .iter()
                    .take(200)
                    .map(|p| p.path.to_string_lossy().to_string())
                    .collect();
                let total = self.visible().len();
                (
                    AutomationResult::ok(
                        format!("{total} photos match"),
                        Some(serde_json::json!({ "total": total, "paths": hits })),
                    ),
                    thumb_task(self.pending_thumbs()),
                )
            }
            "set_grouping" => match params.granularity.as_deref().and_then(Granularity::parse) {
                Some(g) => {
                    self.granularity = g;
                    (AutomationResult::ok(format!("Grouping by {}", g.label()), None), Task::none())
                }
                None => (AutomationResult::err("granularity must be years, months or days"), Task::none()),
            },
            "list_tags" => (
                AutomationResult::ok(
                    "Library counts",
                    Some(serde_json::json!({
                        "photos": self.library.len(),
                        "favorites": self.library.favorites_count(),
                        "indexed": self.library.indexed_count(),
                        "objects": self.library.object_counts(),
                        "people": self.library.people_counts(),
                        "places": self.library.place_counts(),
                        "albums": self.library.albums(),
                    })),
                ),
                Task::none(),
            ),
            "select_photo" => match target {
                Some(p) if self.library.find(&p).is_some() => {
                    self.selected = Some(p.clone());
                    (AutomationResult::ok(format!("Selected {}", p.display()), None), Task::none())
                }
                _ => (AutomationResult::err("No such photo in the library"), Task::none()),
            },
            "open_photo" => match target {
                Some(p) if self.library.find(&p).is_some() => {
                    self.open(&p);
                    (AutomationResult::ok(format!("Opened {}", p.display()), None), convert_task(self.viewer.as_ref()))
                }
                _ => (AutomationResult::err("No photo given or selected"), Task::none()),
            },
            "set_favorite" => match target {
                Some(p) => {
                    let favorite = params.favorite.unwrap_or(true);
                    match self.set_favorite(&p, favorite) {
                        Ok(()) => (
                            AutomationResult::ok(
                                format!("{} {}", if favorite { "Marked" } else { "Unmarked" }, p.display()),
                                None,
                            ),
                            Task::none(),
                        ),
                        Err(e) => (AutomationResult::err(e), Task::none()),
                    }
                }
                None => (AutomationResult::err("No photo given or selected"), Task::none()),
            },
            "rescan" => {
                self.loading = true;
                (AutomationResult::ok("Rescanning the photo folders", None), scan_task())
            }
            other => (AutomationResult::err(format!("Unknown action {other}")), Task::none()),
        }
    }

    // ---- view helpers ----

    fn gold_bar(active: bool) -> Element<'static, Message> {
        let bar = container(Space::new().width(Length::Fixed(3.0)).height(Length::Fixed(18.0)));
        if active {
            bar.class(cosmic::theme::Container::custom(|_| iced_container::Style {
                background: Some(Background::Color(GOLD)),
                border: Border {
                    radius: 2.0.into(),
                    ..Default::default()
                },
                ..Default::default()
            }))
            .into()
        } else {
            bar.into()
        }
    }

    fn nav_item<'a>(
        label: String,
        count: Option<usize>,
        depth: usize,
        active: bool,
        on_press: Message,
    ) -> Element<'a, Message> {
        let mut label_text = text::body(label).width(Length::Fill);
        if active {
            label_text = label_text.class(cosmic::theme::Text::Color(GOLD));
        }
        let mut content = Row::new()
            .spacing(6)
            .align_y(Alignment::Center)
            .push(Space::new().width(Length::Fixed(12.0 * depth as f32)))
            .push(label_text);
        if let Some(n) = count {
            content = content.push(text::caption(format!("({n})")));
        }
        Row::new()
            .spacing(4)
            .align_y(Alignment::Center)
            .push(Self::gold_bar(active))
            .push(
                button::custom(content)
                    .class(cosmic::theme::Button::Text)
                    .selected(active)
                    .padding([4, 8])
                    .width(Length::Fill)
                    .on_press(on_press),
            )
            .into()
    }

    fn section_header<'a>(
        label: &str,
        count: Option<usize>,
        section: Section,
        expanded: bool,
        active: bool,
        view: View,
    ) -> Element<'a, Message> {
        let arrow = if expanded { "▾" } else { "▸" };
        Row::new()
            .align_y(Alignment::Center)
            .push(Self::nav_item(label.to_string(), count, 0, active, Message::Select(view)))
            .push(
                button::custom(text::body(arrow))
                    .class(cosmic::theme::Button::Text)
                    .padding([4, 6])
                    .on_press(Message::ToggleSection(section)),
            )
            .into()
    }

    fn sidebar(&self) -> Element<'_, Message> {
        let lib = &self.library;
        let mut items = Column::new().spacing(2).width(Length::Fill);

        items = items
            .push(
                search_input("Search photos", &self.query)
                    .on_input(Message::Search)
                    .on_clear(Message::ClearSearch),
            )
            .push(Space::new().height(Length::Fixed(8.0)));

        items = items
            .push(Self::nav_item(
                "Timeline".into(),
                Some(lib.len()),
                0,
                self.view == View::Timeline,
                Message::Select(View::Timeline),
            ))
            .push(Self::nav_item(
                "Favorites".into(),
                Some(lib.favorites_count()),
                0,
                self.view == View::Favorites,
                Message::Select(View::Favorites),
            ));

        // People & Faces
        let people = lib.people_counts();
        let people_open = self.expanded.contains(&Section::People);
        items = items.push(Self::section_header(
            "People & Faces",
            Some(people.len()),
            Section::People,
            people_open,
            self.view == View::People,
            View::People,
        ));
        if people_open {
            for c in people {
                let v = View::Person(c.label.clone());
                let active = self.view == v;
                items = items.push(Self::nav_item(c.label, Some(c.count), 1, active, Message::Select(v)));
            }
        }

        // Places (Map)
        let places = lib.place_counts();
        let places_open = self.expanded.contains(&Section::Places);
        items = items.push(Self::section_header(
            "Places (Map)",
            Some(places.len()),
            Section::Places,
            places_open,
            self.view == View::Places,
            View::Places,
        ));
        if places_open {
            for c in places {
                let v = View::Place(c.label.clone());
                let active = self.view == v;
                items = items.push(Self::nav_item(c.label, Some(c.count), 1, active, Message::Select(v)));
            }
        }

        // Albums: the folder tree (plain folders until the indexer offers real albums).
        let albums_open = self.expanded.contains(&Section::Albums);
        let albums = lib.albums();
        items = items.push(Self::section_header(
            "Albums",
            Some(albums.iter().filter(|a| a.depth == 0).count()),
            Section::Albums,
            albums_open,
            self.view == View::Albums,
            View::Albums,
        ));
        if albums_open {
            for a in albums {
                let v = View::Album(a.path.clone());
                let active = self.view == v;
                items = items.push(Self::nav_item(a.name, Some(a.count), 1 + a.depth, active, Message::Select(v)));
            }
        }

        // Labels other programs have written into photos.
        let objects = lib.object_counts();
        let objects_open = self.expanded.contains(&Section::Objects);
        if !objects.is_empty() {
            items = items
                .push(Space::new().height(Length::Fixed(6.0)))
                .push(
                    Row::new()
                        .align_y(Alignment::Center)
                        .push(Space::new().width(Length::Fixed(15.0)))
                        .push(text::caption("LABELS").width(Length::Fill))
                        .push(
                            button::custom(text::body(if objects_open { "▾" } else { "▸" }))
                                .class(cosmic::theme::Button::Text)
                                .padding([4, 6])
                                .on_press(Message::ToggleSection(Section::Objects)),
                        ),
                );
        }
        if objects_open {
            for c in objects {
                let v = View::Object(c.label.clone());
                let active = self.view == v;
                items = items.push(Self::nav_item(c.label, Some(c.count), 1, active, Message::Select(v)));
            }
        }

        container(scrollable(items).height(Length::Fill))
            .padding([12, 8])
            .width(Length::Fixed(SIDEBAR_WIDTH))
            .height(Length::Fill)
            .into()
    }

    fn header(&self, count: usize) -> Element<'_, Message> {
        let mut row = Row::new()
            .spacing(8)
            .align_y(Alignment::Center)
            .push(
                Column::new()
                    .push(text::title3(self.view.title()))
                    .push(text::caption(format!("{count} photos"))),
            )
            .push(Space::new().width(Length::Fill));

        for g in Granularity::ALL {
            let label = if g == self.granularity {
                format!("{} ✓", g.label())
            } else {
                g.label().to_string()
            };
            let b = if g == self.granularity {
                button::suggested(label)
            } else {
                button::standard(label)
            };
            row = row.push(b.on_press(Message::SetGranularity(g)));
        }
        row.push(button::suggested("Import Photos").on_press(Message::Import))
            .into()
    }

    /// What can be done with the chosen photo. It is at the bottom, so that the photos do not move away from the pointer.
    fn chosen(&self, path: &Path) -> Element<'_, Message> {
        let photo = self.library.find(path);
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let date = photo.map(|p| p.taken.format("%-d %B %Y").to_string()).unwrap_or_default();
        let favorite = photo.is_some_and(|p| p.meta.favorite);
        let one_line = |t: Element<'static, Message>| container(t).width(Length::Fill).clip(true);
        Row::new()
            .spacing(8)
            .align_y(Alignment::Center)
            .push(
                Column::new()
                    .width(Length::Fill)
                    .push(one_line(text::body(name).wrapping(cosmic::iced::core::text::Wrapping::None).into()))
                    .push(one_line(text::caption(date).into())),
            )
            .push(
                button::standard(if favorite { "★ Favorite" } else { "☆ Favorite" }).on_press(Message::ToggleFavorite),
            )
            .push(button::standard("Who is this?").on_press(Message::AskWho))
            .push(button::standard("Show in Folder").on_press(Message::ShowInFolder))
            .push(button::suggested("Open").on_press(Message::OpenSelected))
            .into()
    }

    fn tile<'a>(&'a self, photo: &'a Photo) -> Element<'a, Message> {
        let selected = self.selected.as_deref() == Some(photo.path.as_path());
        let content: Element<'a, Message> = match self.thumbs.get(&photo.path) {
            Some(Some(handle)) => image(handle.clone())
                .width(Length::Fixed(TILE))
                .height(Length::Fixed(TILE))
                .content_fit(ContentFit::Cover)
                .into(),
            _ => container(text::caption(photo.file_name.clone()))
                .width(Length::Fixed(TILE))
                .height(Length::Fixed(TILE))
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .class(cosmic::theme::Container::Card)
                .into(),
        };
        let tile = button::custom(content)
            .class(cosmic::theme::Button::Image)
            .selected(selected)
            .padding(0)
            .on_press(Message::ClickPhoto(photo.path.clone()));
        tooltip(tile, Self::tooltip_body(photo), tooltip::Position::Bottom).into()
    }

    /// Hover card: tags, people, location, camera and date.
    fn tooltip_body(photo: &Photo) -> Element<'static, Message> {
        let mut col = Column::new().spacing(2).max_width(280);
        col = col.push(text::body(photo.file_name.clone()));
        let date = match photo.date_source {
            DateSource::Exif => photo.taken.format("%-d %B %Y, %H:%M").to_string(),
            DateSource::FileName => format!("{} (from file name)", photo.taken.format("%-d %B %Y, %H:%M")),
            DateSource::Modified => format!("{} (file date)", photo.taken.format("%-d %B %Y")),
        };
        col = col.push(text::caption(date));
        if !photo.meta.people.is_empty() {
            col = col.push(text::caption(format!("People: {}", photo.meta.people.join(", "))));
        }
        if let Some(loc) = &photo.meta.location {
            col = col.push(text::caption(format!("Location: {loc}")));
        } else if let Some((lat, lon)) = photo.gps {
            col = col.push(text::caption(format!("GPS: {lat:.4}, {lon:.4}")));
        }
        let mut tags: Vec<String> = photo.meta.objects.clone();
        for t in &photo.meta.tags {
            if !tags.iter().any(|x| x.eq_ignore_ascii_case(t)) {
                tags.push(t.clone());
            }
        }
        if !tags.is_empty() {
            col = col.push(text::caption(format!("Tags: {}", tags.join(", "))));
        }
        if let Some(cam) = &photo.camera {
            col = col.push(text::caption(format!("Camera: {cam}")));
        }
        if let Some(album) = &photo.album {
            col = col.push(text::caption(format!("Folder: {album}")));
        }
        col.into()
    }

    fn grid(&self) -> Element<'_, Message> {
        let visible = self.visible();
        let total = visible.len();
        let shown: Vec<&Photo> = visible.into_iter().take(self.limit).collect();

        let mut page = Column::new().spacing(14).padding([0, 18, 18, 18]).width(Length::Fill);

        if self.loading && self.library.is_empty() {
            page = page.push(text::body("Scanning your photo folders…"));
        } else if self.library.is_empty() {
            let roots: Vec<String> = default_roots()
                .iter()
                .map(|r| r.file_name().unwrap_or(r.as_os_str()).to_string_lossy().into_owned())
                .collect();
            page = page.push(text::body(format!(
                "No photos in {} yet. \"Import Photos\" copies some in.",
                roots.join(", ")
            )));
        } else if shown.is_empty() {
            page = page.push(text::body("No photos here."));
        } else if self.library.indexed_count() == 0 {
            page = page.push(text::caption(
                "People and places appear here later, when the PC has had time to look at your photos.",
            ));
        }

        for group in group_photos(&shown, self.granularity) {
            let tiles: Vec<Element<'_, Message>> = group
                .items
                .iter()
                .map(|&i| self.tile(shown[i]))
                .collect();
            page = page
                .push(text::heading(group.title.clone()))
                .push(flex_row(tiles).column_spacing(6).row_spacing(6));
        }

        if total > shown.len() {
            page = page.push(
                button::standard(format!("Show more ({} more)", total - shown.len()))
                    .on_press(Message::ShowMore),
            );
        }

        scrollable(page).height(Length::Fill).into()
    }
}

impl cosmic::Application for PhotosApp {
    type Executor = cosmic::executor::Default;
    type Flags = Vec<PathBuf>;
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

    fn init(core: Core, files: Self::Flags) -> (Self, Task<Self::Message>) {
        let mut expanded = HashSet::new();
        expanded.insert(Section::Albums);
        expanded.insert(Section::Objects);
        let viewer = Viewer::from_files(files);
        let alone = viewer.is_some();
        let app = Self {
            core,
            library: Library::default(),
            loading: true,
            view: View::Timeline,
            query: String::new(),
            granularity: Granularity::Months,
            expanded,
            thumbs: HashMap::new(),
            selected: viewer.as_ref().map(|v| v.path().to_path_buf()),
            favorites: FavoritesStore::load_default(),
            limit: PAGE,
            status: None,
            who: None,
            by_content: HashSet::new(),
            viewer,
        };
        let task = if alone { convert_task(app.viewer.as_ref()) } else { scan_task() };
        (app, task)
    }

    fn subscription(&self) -> Subscription<Self::Message> {
        if self.viewer.is_some() {
            Subscription::batch([automation::subscription(), viewer::keys()])
        } else {
            automation::subscription()
        }
    }

    fn view(&self) -> Element<'_, Self::Message> {
        if let Some(viewer) = &self.viewer {
            return viewer.view(self.library.find(viewer.path()).map(|p| p.meta.favorite));
        }
        let count = self.visible().len();
        let mut content = Column::new()
            .spacing(10)
            .width(Length::Fill)
            .height(Length::Fill)
            .push(container(self.header(count)).padding([12, 18, 0, 18]));
        if let Some(who) = &self.who {
            content = content.push(
                container(
                    Row::new()
                        .spacing(8)
                        .align_y(Alignment::Center)
                        .push(text::body("Name of the person"))
                        .push(
                            cosmic::widget::text_input::text_input("Name", who)
                                .on_input(Message::WhoChanged)
                                .on_submit(|_| Message::SaveWho)
                                .width(Length::Fixed(260.0)),
                        )
                        .push(button::suggested("Save").on_press(Message::SaveWho))
                        .push(button::standard("Cancel").on_press(Message::AskWho))
                        .push(text::caption("All photos with the same face get this name. It stays on this PC.")),
                )
                .padding([0, 18]),
            );
        }
        if let Some(status) = &self.status {
            content = content.push(container(text::caption(status.clone())).padding([0, 18]));
        }
        content = content.push(self.grid());
        if let Some(path) = &self.selected {
            content = content.push(container(self.chosen(path)).padding([0, 18, 12, 18]));
        }

        Row::new()
            .width(Length::Fill)
            .height(Length::Fill)
            .push(self.sidebar())
            .push(divider::vertical::default())
            .push(content)
            .into()
    }

    fn update(&mut self, message: Self::Message) -> Task<Self::Message> {
        match message {
            Message::Select(view) => {
                self.status = None;
                self.select_view(view)
            }
            Message::Search(q) => {
                self.query = q;
                self.limit = PAGE;
                self.by_content.clear();
                Task::batch([thumb_task(self.pending_thumbs()), ask_later(self.query.clone(), 400)])
            }
            Message::AskContent(q) => {
                if q != self.query {
                    return Task::none();
                }
                Task::perform(
                    async move {
                        let (photos, more) = ask_search(&q).await.unwrap_or_default();
                        (q, photos, more)
                    },
                    |(q, photos, more)| cosmic::Action::App(Message::FoundByContent(q, photos, more)),
                )
            }
            Message::FoundByContent(q, photos, more) => {
                if q != self.query {
                    return Task::none();
                }
                self.by_content = photos.into_iter().collect();
                let again = if more { ask_later(q, 1500) } else { Task::none() };
                Task::batch([thumb_task(self.pending_thumbs()), again])
            }
            Message::ClearSearch => {
                self.query.clear();
                self.by_content.clear();
                thumb_task(self.pending_thumbs())
            }
            Message::SetGranularity(g) => {
                self.granularity = g;
                Task::none()
            }
            Message::ToggleSection(s) => {
                if !self.expanded.remove(&s) {
                    self.expanded.insert(s);
                }
                Task::none()
            }
            Message::LibraryLoaded(lib) => {
                self.loading = false;
                self.library = lib;
                if let Some(sel) = &self.selected {
                    if self.library.find(sel).is_none() {
                        self.selected = None;
                    }
                }
                thumb_task(self.pending_thumbs())
            }
            Message::Rescan => {
                self.loading = true;
                scan_task()
            }
            Message::ThumbnailsReady(done, rest) => {
                for (photo, thumb) in done {
                    self.thumbs
                        .insert(photo, thumb.map(image::Handle::from_path));
                }
                // Skip anything resolved meanwhile (a view change may have queued it too).
                let rest: Vec<PathBuf> = rest
                    .into_iter()
                    .filter(|p| !self.thumbs.contains_key(p))
                    .collect();
                thumb_task(rest)
            }
            Message::ClickPhoto(path) => {
                if self.selected.as_ref() == Some(&path) {
                    self.open(&path);
                    return convert_task(self.viewer.as_ref());
                } else {
                    self.selected = Some(path);
                }
                Task::none()
            }
            Message::ToggleFavorite => {
                if let Some(path) = self.selected.clone() {
                    let fav = self.library.find(&path).map(|p| p.meta.favorite).unwrap_or(false);
                    if let Err(e) = self.set_favorite(&path, !fav) {
                        self.status = Some(e);
                    }
                }
                Task::none()
            }
            Message::AskWho => {
                self.who = if self.who.is_some() { None } else { Some(String::new()) };
                self.status = None;
                Task::none()
            }
            Message::WhoChanged(name) => {
                self.who = Some(name);
                Task::none()
            }
            Message::SaveWho => {
                let (Some(name), Some(path)) = (self.who.take(), self.selected.clone()) else {
                    return Task::none();
                };
                if name.trim().is_empty() {
                    return Task::none();
                }
                self.status = Some("Looking for the same face in your photos…".into());
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || name_person(name.trim(), &path)).await.unwrap_or_else(|e| Err(e.to_string()))
                    },
                    |r| cosmic::Action::App(Message::WhoSaved(r)),
                )
            }
            Message::WhoSaved(result) => match result {
                Ok(text) => {
                    self.status = Some(text);
                    scan_task()
                }
                Err(text) => {
                    self.status = Some(text);
                    Task::none()
                }
            },
            Message::OpenSelected => {
                if let Some(path) = self.selected.clone() {
                    self.open(&path);
                }
                convert_task(self.viewer.as_ref())
            }
            Message::StepViewer(by) => {
                if let Some(viewer) = &mut self.viewer {
                    viewer.step(by);
                    self.selected = Some(viewer.path().to_path_buf());
                }
                convert_task(self.viewer.as_ref())
            }
            Message::Converted(of, result) => {
                if let Some(viewer) = &mut self.viewer {
                    viewer.set_converted(of, result);
                }
                Task::none()
            }
            Message::EscapeViewer if self.viewer.as_ref().is_some_and(|v| v.alone) => cosmic::iced::exit(),
            Message::EscapeViewer | Message::CloseViewer => {
                // The library was not read yet when a single picture was opened.
                if self.viewer.take().is_some_and(|v| v.alone) { scan_task() } else { Task::none() }
            }
            Message::ShowInFolder => {
                if let Some(dir) = self.selected.as_deref().and_then(Path::parent) {
                    if let Err(e) = open_with_default_app(dir) {
                        self.status = Some(format!("Could not open the folder: {e}"));
                    }
                }
                Task::none()
            }
            Message::ShowMore => {
                self.limit += PAGE;
                thumb_task(self.pending_thumbs())
            }
            Message::Import => {
                let root = default_roots().into_iter().next();
                Task::perform(
                    async move {
                        let Some(root) = root else {
                            return Err("No Pictures folder".to_string());
                        };
                        let response = cosmic::dialog::file_chooser::open::Dialog::new()
                            .title("Import Photos")
                            .open_folder()
                            .await
                            .map_err(|e| format!("{e:?}"))?;
                        let source = response
                            .url()
                            .to_file_path()
                            .map_err(|_| "Choose a local folder".to_string())?;
                        let dest = import_destination(&root, chrono::Local::now().date_naive());
                        let report = tokio::task::spawn_blocking(move || import_folder(&source, &dest))
                            .await
                            .map_err(|e| e.to_string())?
                            .map_err(|e| e.to_string())?;
                        Ok(format!(
                            "Imported {} photos into {} ({} already there, {} failed)",
                            report.copied,
                            report.destination.display(),
                            report.skipped,
                            report.failed
                        ))
                    },
                    |r| cosmic::Action::App(Message::ImportFinished(r)),
                )
            }
            Message::ImportFinished(result) => match result {
                Ok(msg) => {
                    self.status = Some(msg);
                    self.loading = true;
                    scan_task()
                }
                Err(e) => {
                    // A cancelled dialog is not worth a message.
                    if !e.to_lowercase().contains("cancel") {
                        self.status = Some(format!("Import failed: {e}"));
                    }
                    Task::none()
                }
            },
            Message::Automation(request, reply) => match request {
                Request::ActiveContext => {
                    reply.send(serde_json::to_string(&self.active_context()).unwrap_or_default());
                    Task::none()
                }
                Request::Execute {
                    action_id,
                    params_json,
                } => {
                    let (result, task) = self.execute(&action_id, &params_json);
                    reply.send(result.to_json());
                    task
                }
            },
        }
    }
}
