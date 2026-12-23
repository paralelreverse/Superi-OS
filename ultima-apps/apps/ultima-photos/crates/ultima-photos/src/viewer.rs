//! One picture, as large as the window. Used inside Photos and for a picture opened in Files.

use crate::app::Message;
use cosmic::iced::keyboard::{key::Named, Event as KeyEvent, Key};
use cosmic::iced::{event, Alignment, Background, Color, Event, Length, Subscription};
use cosmic::widget::{button, container, image, text, Column, Row};
use cosmic::Element;
use std::path::{Path, PathBuf};

/// Kinds of pictures the window can draw.
const KINDS: [&str; 8] = ["jpg", "jpeg", "png", "webp", "gif", "bmp", "tif", "tiff"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Viewer {
    list: Vec<PathBuf>,
    at: usize,
    /// A picture of a kind that has to be converted first, and the result.
    converted: Option<(PathBuf, Option<PathBuf>)>,
    /// Opened in Files: Esc ends the app, and the library is only read when it is asked for.
    pub alone: bool,
}

fn can_open(path: &Path) -> bool {
    can_draw(path) || crate::thumbs::is_foreign(path)
}

fn can_draw(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| KINDS.contains(&e.to_ascii_lowercase().as_str()))
}

impl Viewer {
    /// `list` in the order of the photos on the screen.
    pub fn new(list: Vec<PathBuf>, path: &Path) -> Self {
        let at = list.iter().position(|p| p == path);
        let list = if at.is_some() { list } else { vec![path.to_path_buf()] };
        Self { list, at: at.unwrap_or(0), converted: None, alone: false }
    }

    /// The files given on the command line. A single one brings the other pictures of its folder with it.
    pub fn from_files(files: Vec<PathBuf>) -> Option<Self> {
        let first = files.first()?.clone();
        let list = if files.len() > 1 { files } else { neighbours(&first) };
        Some(Self { alone: true, ..Self::new(list, &first) })
    }

    pub fn path(&self) -> &Path {
        &self.list[self.at]
    }

    /// The picture on the screen, if it has to be converted before it can be drawn.
    pub fn to_convert(&self) -> Option<PathBuf> {
        let path = self.path();
        let known = self.converted.as_ref().is_some_and(|(of, _)| of == path);
        (crate::thumbs::is_foreign(path) && !known).then(|| path.to_path_buf())
    }

    pub fn set_converted(&mut self, of: PathBuf, result: Option<PathBuf>) {
        if of == self.path() {
            self.converted = Some((of, result));
        }
    }

    pub fn step(&mut self, by: isize) {
        self.at = (self.at as isize + by).rem_euclid(self.list.len() as isize) as usize;
    }

    pub fn view(&self, favorite: Option<bool>) -> Element<'_, Message> {
        let path = self.path();
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let place = if self.list.len() > 1 { format!("{} of {}", self.at + 1, self.list.len()) } else { String::new() };
        let mut bar = Row::new()
            .spacing(8)
            .align_y(Alignment::Center)
            .push(button::standard("All photos").on_press(Message::CloseViewer))
            .push(
                Column::new()
                    .width(Length::Fill)
                    .align_x(Alignment::Center)
                    .push(text::heading(name))
                    .push(text::caption(place)),
            );
        if let Some(on) = favorite {
            bar = bar.push(button::standard(if on { "★ Favorite" } else { "☆ Favorite" }).on_press(Message::ToggleFavorite));
        }
        bar = bar.push(button::standard("Show in Folder").on_press(Message::ShowInFolder));
        if self.list.len() > 1 {
            bar = bar
                .push(button::standard("‹").on_press(Message::StepViewer(-1)))
                .push(button::standard("›").on_press(Message::StepViewer(1)));
        }
        let ready = match &self.converted {
            _ if can_draw(path) => Some(path),
            Some((of, Some(result))) if of == path => Some(result.as_path()),
            _ => None,
        };
        let picture: Element<'_, Message> = if let Some(ready) = ready {
            cosmic::iced::widget::image::viewer(image::Handle::from_path(ready))
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
        } else if self.to_convert().is_some() {
            text::body("Opening the picture…").into()
        } else {
            text::body("Photos cannot show this kind of picture.").into()
        };
        Column::new()
            .width(Length::Fill)
            .height(Length::Fill)
            .push(container(bar).padding([8, 18]))
            .push(
                container(picture)
                    .center(Length::Fill)
                    .class(cosmic::theme::Container::custom(|_| cosmic::iced::widget::container::Style {
                        background: Some(Background::Color(Color::BLACK)),
                        text_color: Some(Color::WHITE),
                        ..Default::default()
                    })),
            )
            .into()
    }
}

/// The pictures next to this one, by name.
fn neighbours(path: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = path
        .parent()
        .and_then(|dir| std::fs::read_dir(dir).ok())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && (can_open(p) || p == path))
        .collect();
    all.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    all
}

/// What Files hands over: a path or a `file://` address.
pub fn file_of(arg: &str) -> Option<PathBuf> {
    let path = match arg.strip_prefix("file://") {
        Some(rest) => PathBuf::from(unescape(rest)),
        None => PathBuf::from(arg),
    };
    std::fs::canonicalize(path).ok().filter(|p| p.is_file())
}

fn unescape(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let code = (bytes[i] == b'%').then(|| text.get(i + 1..i + 3)).flatten().and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(code.unwrap_or(bytes[i]));
        i += if code.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Arrow keys and Esc.
pub fn keys() -> Subscription<Message> {
    event::listen_with(|event, status, _| match event {
        Event::Keyboard(KeyEvent::KeyPressed { key: Key::Named(named), .. }) if status == event::Status::Ignored => {
            match named {
                Named::ArrowRight | Named::ArrowDown | Named::PageDown | Named::Space => Some(Message::StepViewer(1)),
                Named::ArrowLeft | Named::ArrowUp | Named::PageUp => Some(Message::StepViewer(-1)),
                Named::Escape => Some(Message::EscapeViewer),
                _ => None,
            }
        }
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_from_files_brings_its_folder() {
        let dir = std::env::temp_dir().join(format!("photos-viewer-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["b.jpg", "A.png", "notes.txt", "c d.webp", "x.HEIC"] {
            std::fs::write(dir.join(name), "x").unwrap();
        }
        let mut v = Viewer::from_files(vec![dir.join("b.jpg")]).unwrap();
        assert!(v.alone);
        assert_eq!((v.list.len(), v.at), (4, 1));
        assert!(v.to_convert().is_none());
        v.step(1);
        assert_eq!(v.path(), dir.join("c d.webp"));
        v.step(1);
        assert_eq!(v.to_convert(), Some(dir.join("x.HEIC")));
        v.set_converted(dir.join("x.HEIC"), None);
        assert!(v.to_convert().is_none());
        v.step(1);
        assert_eq!(v.path(), dir.join("A.png"));
        v.step(-1);
        v.step(-1);
        assert_eq!(v.path(), dir.join("c d.webp"));
        let address = format!("file://{}/c%20d.webp", dir.display());
        assert!(file_of(&address).unwrap().ends_with("c d.webp"));
        assert!(file_of("/no/such/file.jpg").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
