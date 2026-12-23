//! The list on the left: search, the person's name, the 12 sections in blocks, and the extensions.

use super::extensions::{self, State};
use super::tree::SECTIONS;
use super::{Message, pages};
use cosmic::iced::{Alignment, Background, Border, Color, Length};
use cosmic::widget::{button, column, container, context_menu, icon, menu, row, scrollable, text, text_input};
use cosmic::{Element, theme};
use cosmic_settings_page::Entity;
use std::collections::HashMap;

pub const WIDTH: f32 = 264.0;

#[derive(Clone, Copy, Debug)]
pub enum Colour {
    Blue,
    Teal,
    Orange,
    Pink,
    Red,
    Purple,
    Green,
    Slate,
    Gold,
}

impl Colour {
    fn rgb(self) -> Color {
        let (r, g, b) = match self {
            Colour::Blue => (58, 122, 201),
            Colour::Teal => (47, 138, 134),
            Colour::Orange => (201, 118, 44),
            Colour::Pink => (194, 77, 120),
            Colour::Red => (190, 68, 62),
            Colour::Purple => (130, 92, 178),
            Colour::Green => (84, 140, 72),
            Colour::Slate => (104, 108, 118),
            Colour::Gold => (176, 131, 50),
        };
        Color::from_rgb8(r, g, b)
    }
}

/// A white symbol on a small coloured square.
pub fn badge<'a, M: 'static>(name: &'static str, colour: Colour) -> Element<'a, M> {
    container(
        icon::from_name(name).size(15).icon().class(theme::Svg::Custom(std::rc::Rc::new(|_| cosmic::widget::svg::Style {
            color: Some(Color::WHITE),
        }))),
    )
    .center_x(Length::Fixed(24.0))
    .center_y(Length::Fixed(24.0))
    .class(theme::Container::custom(move |_| container::Style {
        background: Some(Background::Color(colour.rgb())),
        border: Border { radius: 6.0.into(), ..Default::default() },
        ..Default::default()
    }))
    .into()
}

#[derive(Clone, Debug)]
pub struct Person {
    pub name: String,
    pub picture: Option<std::path::PathBuf>,
}

impl Person {
    pub fn read() -> Self {
        let user = std::env::var("USER").unwrap_or_default();
        let picture = std::path::PathBuf::from(format!("/var/lib/AccountsService/icons/{user}"));
        Self {
            name: full_name(&std::fs::read_to_string("/etc/passwd").unwrap_or_default(), &user),
            picture: picture.is_file().then_some(picture),
        }
    }
}

fn full_name(passwd: &str, user: &str) -> String {
    passwd
        .lines()
        .map(|l| l.split(':').collect::<Vec<_>>())
        .find(|p| p.first() == Some(&user) && p.len() > 4)
        .and_then(|p| p[4].split(',').next().map(str::to_string))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| user.to_string())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Do(extensions::Action, &'static str);

impl menu::Action for Do {
    type Message = crate::Message;
    fn message(&self) -> crate::Message {
        Message::Extension(self.0, self.1).into()
    }
}

/// Grey glass behind the chosen entry instead of a bright pill.
fn quiet(chosen: bool) -> theme::Button {
    fn style(theme: &cosmic::Theme, strength: f32) -> button::Style {
        let ink: Color = theme.cosmic().on_bg_color().into();
        button::Style {
            background: (strength > 0.0).then_some(Background::Color(Color { a: strength, ..ink })),
            border_radius: 8.0.into(),
            text_color: Some(ink),
            icon_color: Some(ink),
            ..button::Style::new()
        }
    }
    let rest = if chosen { 0.17 } else { 0.0 };
    theme::Button::Custom {
        active: Box::new(move |_, t| style(t, rest)),
        disabled: Box::new(move |t| style(t, rest)),
        hovered: Box::new(move |_, t| style(t, rest.max(0.09))),
        pressed: Box::new(|_, t| style(t, 0.2)),
    }
}

fn entry<'a>(badge: Element<'a, crate::Message>, title: &'a str, chosen: bool, press: crate::Message) -> Element<'a, crate::Message> {
    let line = row::with_capacity(2).spacing(10).align_y(Alignment::Center).push(badge).push(text::body(title).width(Length::Fill));
    button::custom(line)
        .padding([4, 8])
        .width(Length::Fill)
        .class(quiet(chosen))
        .on_press(press)
        .into()
}

pub struct Sidebar<'a> {
    pub sections: &'a [Entity],
    pub active: Entity,
    pub active_extension: Option<&'static str>,
    pub extensions: &'a State,
    pub person: &'a Person,
    pub search: &'a str,
    pub search_id: cosmic::widget::Id,
}

impl<'a> Sidebar<'a> {
    pub fn view(self) -> Element<'a, crate::Message> {
        let search = text_input::search_input("Search", self.search)
            .id(self.search_id)
            .width(Length::Fill)
            .on_input(crate::Message::SearchChanged)
            .on_clear(crate::Message::SearchClear);

        let picture: Element<'_, crate::Message> = match &self.person.picture {
            Some(p) => icon::icon(icon::from_path(p.clone())).size(38).into(),
            None => icon::from_name("avatar-default-symbolic").size(30).into(),
        };
        let person = button::custom(
            row::with_capacity(2).spacing(10).align_y(Alignment::Center).push(picture).push(
                column::with_capacity(2)
                    .push(text::body(self.person.name.as_str()))
                    .push(text::caption("Your account")),
            ),
        )
        .padding([10, 8])
        .width(Length::Fill)
        .class(quiet(false))
        .on_press(Message::Go("users".into()).into());

        let mut list = column::with_capacity(20).spacing(2).push(person);
        let mut block = SECTIONS[0].block;
        for (section, id) in SECTIONS.iter().zip(self.sections) {
            if section.block != block {
                block = section.block;
                list = list.push(cosmic::widget::Space::new().height(Length::Fixed(10.0)));
            }
            let chosen = self.active == *id && self.active_extension.is_none();
            list = list.push(entry(badge(section.icon, section.colour), section.title, chosen, crate::Message::Page(*id)));
        }

        if !self.extensions.installed.is_empty() {
            list = list.push(container(text::caption_heading("Extensions")).padding([14, 8, 4, 8]));
            for id in &self.extensions.installed {
                let Some(def) = pages::find(id) else { continue };
                let off = self.extensions.is_off(id);
                let colour = if off { Colour::Slate } else { Colour::Gold };
                let line = entry(
                    badge(def.icon, colour),
                    def.title,
                    self.active_extension == Some(*id),
                    Message::Extension(extensions::Action::Open, id).into(),
                );
                use extensions::Action::*;
                let on_off = if off { ("Turn on", TurnOn) } else { ("Turn off", TurnOff) };
                let menu = menu::items(
                    &HashMap::new(),
                    vec![
                        menu::Item::Button("Open", None, Do(Open, id)),
                        menu::Item::Button(on_off.0, None, Do(on_off.1, id)),
                        menu::Item::Button("Show in Store", None, Do(Store, id)),
                        menu::Item::Divider,
                        menu::Item::Button("Remove", None, Do(Remove, id)),
                    ],
                );
                list = list.push(context_menu(line, Some(menu)));
            }
        }

        column::with_capacity(2)
            .spacing(8)
            .padding(10)
            .push(search)
            .push(scrollable(list).height(Length::Fill))
            .width(Length::Fixed(WIDTH))
            .height(Length::Fill)
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_full_name_or_the_user_name() {
        let passwd = "root:x:0:0:Super User:/root:/bin/bash\nana:x:1000:1000:Ana Novak,,,:/var/home/ana:/bin/bash\nbo:x:1001:1001::/var/home/bo:/bin/bash\n";
        assert_eq!(full_name(passwd, "ana"), "Ana Novak");
        assert_eq!(full_name(passwd, "bo"), "bo");
    }
}
