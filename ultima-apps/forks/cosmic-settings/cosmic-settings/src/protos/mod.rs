//! What ProtOS adds to COSMIC Settings: the 12 sections (`tree`), the sidebar (`sidebar`), extensions,
//! and the pages COSMIC does not have (`pages`).
//!
//! Those pages are plain lists of rows. A page has a `load` function that says which rows there are, and
//! an `act` function that is called when one is used. Both run in the background, so a page always opens
//! at once.

pub mod extensions;
pub mod pages;
pub mod sidebar;
pub mod tools;
pub mod tree;
pub mod values;

use cosmic::app::ContextDrawer;
use cosmic::iced::{Alignment, Length, Subscription};
use cosmic::widget::{button, column, container, icon, row, settings, slider, text, text_input, toggler};
use cosmic::{Apply, Element, Task};
use cosmic_settings_page::{self as page, Entity, Section, section};
use slotmap::SlotMap;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

#[derive(Clone, Debug)]
pub enum Control {
    /// Only text.
    None,
    Info(String),
    Toggle(bool),
    Button(String),
    /// A button that asks first.
    Danger { button: String, question: String },
    Choice { options: Vec<String>, selected: Option<usize> },
    Slider { min: f32, max: f32, value: f32, unit: &'static str },
    Text { value: String, hint: String, secret: bool },
    /// Opens the list behind this row; shows the current value.
    Enter(String),
    /// Opens another page.
    Go(&'static str),
    Progress { part: f32, text: String },
}

#[derive(Clone, Debug)]
pub struct Item {
    pub id: String,
    pub icon: Option<String>,
    pub title: String,
    pub detail: String,
    pub control: Control,
}

pub fn item(id: impl Into<String>, title: impl Into<String>, detail: impl Into<String>, control: Control) -> Item {
    Item { id: id.into(), icon: None, title: title.into(), detail: detail.into(), control }
}

impl Item {
    pub fn icon(mut self, name: impl Into<String>) -> Self {
        self.icon = Some(name.into());
        self
    }
}

#[derive(Clone, Debug)]
pub struct Group {
    pub title: String,
    pub items: Vec<Item>,
}

pub fn group(title: impl Into<String>, items: Vec<Item>) -> Group {
    Group { title: title.into(), items }
}

/// How a row was used.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Pressed,
    On(bool),
    Index(usize),
    Number(f32),
    Text(String),
}

pub type Loading = Pin<Box<dyn Future<Output = Vec<Group>> + Send>>;
/// `Ok` holds a sentence to show, or nothing. `Err` says what went wrong, in plain words.
pub type Acting = Pin<Box<dyn Future<Output = Result<String, String>> + Send>>;

pub struct Def {
    pub id: &'static str,
    pub icon: &'static str,
    pub title: &'static str,
    pub detail: &'static str,
    /// More words that lead here in the search.
    pub words: &'static str,
    /// Loads again every two seconds while it is open.
    pub live: bool,
    /// Gets the id of the row that was entered, or "".
    pub load: fn(String) -> Loading,
    pub act: fn(String, String, Value) -> Acting,
}

#[derive(Clone, Debug)]
pub enum Message {
    Loaded(Entity, String, Vec<Group>),
    Act(Entity, String, Value),
    Done(Entity, Result<String, String>),
    Ask(Entity, String, String, String),
    DontAsk(Entity),
    Draft(Entity, String, String),
    Moving(Entity, String, f32),
    Enter(Entity, String, String),
    Back(Entity),
    Reload(Entity),
    Go(String),
    Values(values::Values),
    Extension(extensions::Action, &'static str),
    ExtensionGone(&'static str, u64),
    Undo,
    /// A menu opens or closes.
    Surface(cosmic::surface::Action<crate::app::Message>),
}

impl From<Message> for crate::pages::Message {
    fn from(m: Message) -> Self {
        crate::pages::Message::Protos(m)
    }
}

impl From<Message> for crate::Message {
    fn from(m: Message) -> Self {
        crate::Message::PageMessage(m.into())
    }
}

/// A page made of rows.
pub struct Page {
    pub def: &'static Def,
    entity: Entity,
    entered: Option<(String, String)>,
    groups: Option<Vec<Group>>,
    notice: Option<String>,
    busy: bool,
    question: Option<(String, String, String)>,
    drafts: HashMap<String, String>,
    moving: HashMap<String, f32>,
}

impl Page {
    pub fn new(def: &'static Def) -> Self {
        Self {
            def,
            entity: Entity::default(),
            entered: None,
            groups: None,
            notice: None,
            busy: false,
            question: None,
            drafts: HashMap::new(),
            moving: HashMap::new(),
        }
    }

    fn arg(&self) -> String {
        self.entered.as_ref().map(|(id, _)| id.clone()).unwrap_or_default()
    }

    fn load(&self) -> Task<Message> {
        let (entity, arg) = (self.entity, self.arg());
        let work = (self.def.load)(arg.clone());
        Task::perform(work, move |groups| Message::Loaded(entity, arg.clone(), groups))
    }

    /// Opens the part of the page behind one row, for example one app.
    pub fn enter(&mut self, id: String, title: String) -> Task<Message> {
        self.entered = Some((id, title));
        self.groups = None;
        self.notice = None;
        self.load()
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Loaded(_, arg, groups) => {
                if arg == self.arg() {
                    self.groups = Some(groups);
                }
            }
            Message::Act(entity, id, value) => {
                self.question = None;
                self.notice = None;
                self.busy = true;
                self.show_at_once(&id, &value);
                let work = (self.def.act)(self.arg(), id, value);
                return Task::perform(work, move |r| Message::Done(entity, r));
            }
            Message::Done(_, result) => {
                self.busy = false;
                self.moving.clear();
                self.drafts.clear();
                self.notice = match result {
                    Ok(t) | Err(t) if !t.is_empty() => Some(t),
                    _ => None,
                };
                return self.load();
            }
            Message::Ask(_, id, question, yes) => self.question = Some((id, question, yes)),
            Message::DontAsk(_) => self.question = None,
            Message::Draft(_, id, text) => {
                self.drafts.insert(id, text);
            }
            Message::Moving(_, id, v) => {
                self.moving.insert(id, v);
            }
            Message::Enter(_, id, title) => return self.enter(id, title),
            Message::Back(_) => {
                self.entered = None;
                self.groups = None;
                self.notice = None;
                return self.load();
            }
            Message::Reload(_) if !self.busy => return self.load(),
            _ => {}
        }
        Task::none()
    }

    /// The switch moves the moment it is pressed; the real state follows when the work is done.
    fn show_at_once(&mut self, id: &str, value: &Value) {
        let items = self.groups.iter_mut().flatten().flat_map(|g| g.items.iter_mut());
        for i in items.filter(|i| i.id == id) {
            match (&mut i.control, value) {
                (Control::Toggle(on), Value::On(v)) => *on = *v,
                (Control::Choice { selected, .. }, Value::Index(n)) => *selected = Some(*n),
                (Control::Slider { value, .. }, Value::Number(v)) => *value = *v,
                _ => {}
            }
        }
    }

    fn row<'a>(&'a self, i: &'a Item) -> cosmic::widget::list::ListButton<'a, Message> {
        let e = self.entity;
        let id = i.id.clone();
        let mut b = settings::item::builder(i.title.as_str());
        if !i.detail.is_empty() {
            b = b.description(i.detail.as_str());
        }
        if let Some(name) = &i.icon {
            b = b.icon(icon::from_name(name.as_str()).size(32).icon().size(32));
        }
        let mut press = None;
        let line = match &i.control {
            Control::None => b.control(cosmic::widget::Space::new()),
            Control::Info(t) => b.control(text::body(t.as_str())),
            Control::Toggle(on) => {
                press = Some(Message::Act(e, id.clone(), Value::On(!on)));
                b.control(toggler(*on).on_toggle(move |v| Message::Act(e, id.clone(), Value::On(v))))
            }
            Control::Button(t) => b.control(button::standard(t.as_str()).on_press(Message::Act(e, id, Value::Pressed))),
            Control::Danger { button: t, question } => {
                b.control(button::destructive(t.as_str()).on_press(Message::Ask(e, id, question.clone(), t.clone())))
            }
            Control::Choice { options, selected } => b.control(cosmic::widget::dropdown::popup_dropdown(
                options.as_slice(),
                *selected,
                move |n| Message::Act(e, id.clone(), Value::Index(n)),
                cosmic::iced::window::Id::RESERVED,
                Message::Surface,
                crate::app::Message::from,
            )),
            Control::Slider { min, max, value, unit } => {
                let now = self.moving.get(&i.id).copied().unwrap_or(*value);
                let moving = id.clone();
                b.control(
                    row::with_capacity(2)
                        .spacing(10)
                        .align_y(Alignment::Center)
                        .push(
                            slider(*min..=*max, now, move |v| Message::Moving(e, moving.clone(), v))
                                .on_release(Message::Act(e, id, Value::Number(now)))
                                .width(Length::Fixed(220.0)),
                        )
                        .push(text::body(format!("{} {unit}", now.round())).width(Length::Fixed(60.0))),
                )
            }
            Control::Text { value, hint, secret } => {
                let now = self.drafts.get(&i.id).map_or(value.as_str(), String::as_str);
                let typed = id.clone();
                let input = if *secret {
                    text_input::secure_input(hint.as_str(), now, None, true)
                } else {
                    text_input::text_input(hint.as_str(), now)
                };
                let save = Message::Act(e, id, Value::Text(now.to_string()));
                let pressed = save.clone();
                b.control(
                    row::with_capacity(2)
                        .spacing(8)
                        .align_y(Alignment::Center)
                        .push(
                            input
                                .width(Length::Fixed(230.0))
                                .on_input(move |t| Message::Draft(e, typed.clone(), t))
                                .on_submit(move |_| save.clone()),
                        )
                        .push(if i.id == "try" {
                            button::standard("Listen").on_press(pressed)
                        } else {
                            button::standard("Save").on_press_maybe(self.drafts.contains_key(&i.id).then_some(pressed))
                        }),
                )
            }
            Control::Enter(value) => {
                press = Some(Message::Enter(e, id, i.title.clone()));
                b.control(value_and_arrow(value))
            }
            Control::Go(target) => {
                press = Some(Message::Go((*target).to_string()));
                b.control(value_and_arrow(""))
            }
            Control::Progress { part, text: t } => b.control(
                column::with_capacity(2)
                    .spacing(4)
                    .width(Length::Fixed(260.0))
                    .push(cosmic::widget::determinate_linear(*part).width(Length::Fill))
                    .push(text::caption(t.as_str())),
            ),
        };
        cosmic::widget::list::button(line).on_press_maybe(press)
    }

    fn view(&self) -> Element<'_, Message> {
        let mut parts: Vec<Element<'_, Message>> = Vec::new();
        if let Some(n) = &self.notice {
            parts.push(
                container(text::body(n.as_str()))
                    .padding(12)
                    .width(Length::Fill)
                    .class(cosmic::theme::Container::Card)
                    .into(),
            );
        }
        if self.busy {
            parts.push(text::caption("One moment…").into());
        }
        match &self.groups {
            None => parts.push(text::body("Loading…").into()),
            Some(groups) => {
                for g in groups.iter().filter(|g| !g.items.is_empty()) {
                    let mut s = settings::section();
                    if !g.title.is_empty() {
                        s = s.title(g.title.as_str());
                    }
                    for i in &g.items {
                        s = s.add(self.row(i));
                    }
                    parts.push(s.into());
                }
            }
        }
        settings::view_column(parts).into()
    }
}

/// Current value on the right, then the arrow of a row that opens something.
pub fn value_and_arrow<'a, M: 'static>(value: &'a str) -> Element<'a, M> {
    row::with_capacity(2)
        .spacing(10)
        .align_y(Alignment::Center)
        .push(text::body(value))
        .push(icon::from_name("go-next-symbolic").size(16))
        .into()
}

impl page::Page<crate::pages::Message> for Page {
    fn info(&self) -> page::Info {
        page::Info::new(self.def.id, self.def.icon).title(self.def.title).description(self.def.detail)
    }

    fn set_id(&mut self, entity: Entity) {
        self.entity = entity;
    }

    fn content(&self, sections: &mut SlotMap<section::Entity, Section<crate::pages::Message>>) -> Option<page::Content> {
        let mut words = slab::Slab::new();
        words.insert(self.def.detail.to_string());
        words.insert(self.def.words.to_string());
        Some(vec![sections.insert(
            Section::default()
                .title(self.def.title)
                .descriptions(words)
                .view::<Self>(|_, page, _| page.view().map(crate::pages::Message::Protos)),
        )])
    }

    fn header(&self) -> Option<Element<'_, crate::pages::Message>> {
        let (_, title) = self.entered.as_ref()?;
        let back = button::icon(icon::from_name("go-previous-symbolic"))
            .extra_small()
            .padding(0)
            .label(self.def.title)
            .spacing(4)
            .class(button::ButtonClass::Link)
            .on_press(Message::Back(self.entity));
        column::with_capacity(2)
            .push(back)
            .push(text::title3(title.as_str()))
            .spacing(6)
            .apply(Element::from)
            .map(crate::pages::Message::Protos)
            .into()
    }

    fn dialog(&self) -> Option<Element<'_, crate::pages::Message>> {
        let (id, question, yes) = self.question.as_ref()?;
        let e = self.entity;
        cosmic::widget::dialog()
            .title(question.as_str())
            .primary_action(button::destructive(yes.as_str()).on_press(Message::Act(e, id.clone(), Value::Pressed)))
            .secondary_action(button::standard("Cancel").on_press(Message::DontAsk(e)))
            .apply(Element::from)
            .map(crate::pages::Message::Protos)
            .into()
    }

    fn context_drawer(&self) -> Option<ContextDrawer<'_, crate::pages::Message>> {
        None
    }

    fn on_enter(&mut self) -> Task<crate::pages::Message> {
        self.load().map(crate::pages::Message::Protos)
    }

    fn on_leave(&mut self) -> Task<crate::pages::Message> {
        let entity = self.entity;
        *self = Self::new(self.def);
        self.entity = entity;
        Task::none()
    }

    fn subscription(&self, _core: &cosmic::Core) -> Subscription<crate::pages::Message> {
        if !self.def.live {
            return Subscription::none();
        }
        cosmic::iced::time::every(Duration::from_secs(2))
            .with(self.entity)
            .map(|(e, _)| crate::pages::Message::Protos(Message::Reload(e)))
    }
}
