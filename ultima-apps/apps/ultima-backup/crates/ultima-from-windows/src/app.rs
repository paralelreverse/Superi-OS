//! The window: a sidebar with four steps, and the page of the chosen one.

use crate::ops::{self, Amount, Found, Look, Place, Program, Progress, SharedProgress, Status};
use cosmic::app::{Core, Task};
use cosmic::iced::widget::container::Style as ContainerStyle;
use cosmic::iced::{Alignment, Background, Border, Color, Length, Subscription};
use cosmic::widget::{button, container, divider, scrollable, text, text_input, Column, Row};
use cosmic::Element;
use std::time::Duration;

const SIDEBAR_WIDTH: f32 = 210.0;
/// What the person has to type before Windows is deleted.
const PHRASE: &str = "DELETE WINDOWS";
/// Every program from Windows gets this much around it.
const BOX_BYTES: u64 = 180_000_000;

fn gold() -> Color {
    Color::from_rgb8(0xD4, 0xA8, 0x53)
}

fn gold_bar(_: &cosmic::Theme) -> ContainerStyle {
    ContainerStyle {
        background: Some(Background::Color(gold())),
        border: Border { radius: 2.0.into(), ..Default::default() },
        ..Default::default()
    }
}

fn card<'a>(content: Column<'a, Message, cosmic::Theme, cosmic::Renderer>) -> Element<'a, Message> {
    container(content.spacing(10)).padding(16).width(Length::Fill).class(cosmic::theme::Container::Card).into()
}

/// A page that is opened starts at its top, not where the one before was scrolled to.
fn to_the_top() -> Task<Message> {
    cosmic::iced::widget::scrollable::scroll_to(
        cosmic::iced::widget::Id::new("page"),
        cosmic::iced::widget::scrollable::AbsoluteOffset { x: None, y: Some(0.0) },
    )
}

/// How far something is, drawn as the gold bar of the start screen.
fn bar<'a>(part: f32) -> Element<'a, Message> {
    let part = (part.clamp(0.0, 1.0) * 1000.0) as u16;
    let piece = |share: u16, filled: bool| {
        let c = container(text("")).height(Length::Fixed(6.0)).width(Length::FillPortion(share.max(1)));
        if filled { c.class(cosmic::theme::Container::custom(gold_bar)) } else { c }
    };
    container(Row::new().push(piece(part, true)).push(piece(1000 - part, false)))
        .width(Length::Fill)
        .class(cosmic::theme::Container::custom(|_| ContainerStyle {
            background: Some(Background::Color(Color::from_rgba(0.5, 0.5, 0.5, 0.3))),
            border: Border { radius: 3.0.into(), ..Default::default() },
            ..Default::default()
        }))
        .into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Files,
    Programs,
    Move,
    Delete,
}

impl Page {
    const ALL: [Page; 4] = [Page::Files, Page::Programs, Page::Move, Page::Delete];

    fn label(self) -> &'static str {
        match self {
            Page::Files => "1  Files",
            Page::Programs => "2  Programs",
            Page::Move => "3  Move everything",
            Page::Delete => "4  Delete Windows",
        }
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    Navigate(Page),
    Loaded(Box<Status>),
    Attach,
    Attached(Result<(), String>),
    Scanned(Box<Result<Found, String>>),
    MakeLinks,
    LinksMade(Result<usize, String>),
    RemoveLinks,
    LinksRemoved(Result<usize, String>),
    Open(String),
    Carry(Vec<(String, String)>),
    Carried(Vec<(String, Result<(), String>)>),
    MoveAll,
    StopMoving,
    MovedAll(Result<(), String>),
    Looked(Box<Result<Look, String>>),
    Phrase(String),
    Delete,
    Deleted(Result<(), String>),
    ShowNotNeeded,
    DismissNotice,
    Tick,
}

pub struct FromWindows {
    core: Core,
    page: Page,
    status: Option<Status>,
    found: Option<Found>,
    look: Option<Result<Look, String>>,
    busy: Option<String>,
    progress: SharedProgress,
    shown: Progress,
    notice: Option<(bool, String)>,
    phrase: String,
    show_not_needed: bool,
    deleted: bool,
}

fn perform<T, F>(work: F, to_msg: fn(T) -> Message) -> Task<Message>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    Task::perform(ops::blocking(work), move |r| cosmic::Action::App(to_msg(r)))
}

fn row<'a>(title: String, below: String, right: Option<Element<'a, Message>>) -> Element<'a, Message> {
    let mut words = Column::new().spacing(2).width(Length::Fill).push(text(title).size(14));
    if !below.is_empty() {
        words = words.push(text(below).size(11));
    }
    Row::new().spacing(10).align_y(Alignment::Center).push(words).push_maybe(right).into()
}

fn files(n: u64) -> String {
    if n == 1 { "1 file".into() } else { format!("{n} files") }
}

/// What the person should know about a folder besides its size.
fn remarks(a: &Amount) -> String {
    let mut all = vec![format!("{}, {}", files(a.files), ops::size(a.bytes))];
    if a.only_online > 0 {
        all.push(format!("{} only in the cloud", files(a.only_online)));
    }
    if a.encrypted > 0 {
        all.push(format!("{} encrypted by Windows", files(a.encrypted)));
    }
    if a.unreadable > 0 {
        all.push(format!("{} cannot be read", files(a.unreadable)));
    }
    all.join(" · ")
}

impl FromWindows {
    fn refresh(&self) -> Task<Message> {
        perform(|| Box::new(ops::status()), Message::Loaded)
    }

    fn say<T>(&mut self, result: Result<T, String>, good: impl FnOnce(T) -> String) {
        self.busy = None;
        match result {
            Ok(v) => self.notice = Some((true, good(v))),
            Err(e) if e.is_empty() => {}
            Err(e) => self.notice = Some((false, e)),
        }
    }

    fn is_here(&self, p: &Program) -> bool {
        self.status.as_ref().is_some_and(|s| s.programs.contains(&p.slug))
    }

    fn with_answer(&self, answer: &str) -> Vec<&Program> {
        self.found.iter().flat_map(|f| &f.programs).filter(|p| p.verdict.answer == answer).collect()
    }

    /// Everything that has to be over before Windows may go.
    fn lost(&self) -> usize {
        self.status.iter().flat_map(|s| &s.moves).flat_map(|m| &m.left_out).filter(|l| l.is_lost()).count()
    }

    fn all_is_moved(&self) -> bool {
        let Some(s) = &self.status else { return false };
        !s.moves.is_empty() && s.moves.iter().all(|m| m.state == "moved") && s.still_in_windows.is_empty()
    }

    // ---------- views ----------

    fn sidebar(&self) -> Element<'_, Message> {
        let windows = self.found.as_ref().map(|f| f.windows.name.clone()).filter(|n| !n.is_empty());
        let mut col = Column::new()
            .spacing(4)
            .width(Length::Fill)
            .push(text("From Windows").size(16))
            .push(text("Your files and programs from Windows, here in ProtOS").size(11))
            .push(divider::horizontal::default());
        for page in Page::ALL {
            let active = self.page == page;
            let mark = container(text(" ")).width(Length::Fixed(3.0)).height(Length::Fixed(28.0));
            let mark = if active { mark.class(cosmic::theme::Container::custom(gold_bar)) } else { mark };
            let label = if active { button::standard(page.label()) } else { button::text(page.label()) };
            let label = label.width(Length::Fill).on_press_maybe(self.found.is_some().then_some(Message::Navigate(page)));
            col = col.push(Row::new().spacing(6).align_y(Alignment::Center).push(mark).push(label));
        }
        col = col.push(container(text("")).height(Length::Fill)).push(divider::horizontal::default());
        if let Some(name) = windows.filter(|_| !self.deleted) {
            col = col.push(text(name).size(11)).push(text("ProtOS only reads it").size(11));
        }
        container(col).padding(10).width(Length::Fixed(SIDEBAR_WIDTH)).height(Length::Fill).into()
    }

    fn banner(&self) -> Option<Element<'_, Message>> {
        if let Some(busy) = &self.busy {
            return Some(card(Column::new().push(text(busy.clone()).size(13))));
        }
        let (ok, said) = self.notice.as_ref()?;
        let sign = if *ok { "✓" } else { "⚠" };
        Some(card(
            Column::new().push(
                Row::new()
                    .spacing(10)
                    .align_y(Alignment::Center)
                    .push(text(format!("{sign} {said}")).size(13).width(Length::Fill))
                    .push(button::text("Dismiss").on_press(Message::DismissNotice)),
            ),
        ))
    }

    fn shell<'a>(&'a self, title: &'a str, below: &'a str, cards: Vec<Element<'a, Message>>) -> Element<'a, Message> {
        let head = Column::new().spacing(2).push(text(title).size(22)).push(text(below).size(12));
        let mut col = Column::new().spacing(14).padding(20).width(Length::Fill).push(head).push_maybe(self.banner());
        for c in cards {
            col = col.push(c);
        }
        scrollable(col).id(cosmic::iced::widget::Id::new("page")).height(Length::Fill).into()
    }

    /// Before the Windows disk is open.
    fn start_page(&self) -> Element<'_, Message> {
        let Some(s) = &self.status else {
            return self.shell("From Windows", "Looking for Windows…", Vec::new());
        };
        let content = if ops::from_the_stick() {
            Column::new()
                .push(text("Install ProtOS first").size(16))
                .push(text("ProtOS is running from the installer now. Install it next to Windows: choose \"Share disk with other operating systems\". Then open this window again to use your Windows files and programs here.").size(13))
        } else if s.could_be_windows.is_empty() && !s.locked.is_empty() {
            Column::new()
                .push(text("Windows is locked").size(16))
                .push(text("The Windows on this PC is protected with BitLocker, so ProtOS cannot see into it.").size(13))
                .push(text("Start Windows, search for \"Manage BitLocker\" and turn it off. That can take an hour. Then shut Windows down and come back here.").size(13))
        } else if s.could_be_windows.is_empty() {
            Column::new().push(text("There is no Windows on this PC").size(16)).push(text("If it is on another disk, connect that disk inside the PC and open this window again.").size(13))
        } else {
            Column::new()
                .push(text("Use what is in Windows").size(16))
                .push(text("ProtOS looks which files and programs are in the Windows on this PC. Then you can open them here, move them over, and, if you want, delete Windows.").size(13))
                .push(text("Nothing in Windows is changed. You can start Windows as before.").size(13))
                .push(button::suggested("Look into Windows").on_press_maybe(self.busy.is_none().then_some(Message::Attach)))
        };
        self.shell("From Windows", "Your files and programs from Windows, here in ProtOS.", vec![card(content)])
    }

    fn place_row<'a>(&self, p: &'a Place) -> Element<'a, Message> {
        let show = button::text("Show").on_press(Message::Open(p.path.clone()));
        row(p.name.clone(), format!("{}  ·  {}", p.windows_path, remarks(&p.amount)), Some(show.into()))
    }

    fn files_page(&self) -> Element<'_, Message> {
        let mut cards = Vec::new();
        let Some(f) = &self.found else { return self.start_page() };
        if f.windows.not_shut_down {
            cards.push(card(
                Column::new()
                    .push(text("Windows was only paused").size(16))
                    .push(text("The newest changes may be missing here. Start Windows and choose Shut down while you hold the Shift key.").size(13)),
            ));
        }
        let made = self.status.as_ref().map_or(0, |s| s.links.len());
        let free = self.busy.is_none();
        let mut links = Column::new().push(text("Shortcuts").size(16));
        links = if made == 0 {
            links
                .push(text("Your Documents, Pictures and so on each get a folder \"From Windows\". The files stay in Windows, and you can open them here.").size(13))
                .push(button::suggested("Make the shortcuts").on_press_maybe(free.then_some(Message::MakeLinks)))
        } else {
            links.push(text("Documents, Pictures and so on have a folder \"From Windows\".").size(13)).push(
                Row::new()
                    .spacing(8)
                    .push(button::standard("Look for new folders").on_press_maybe(free.then_some(Message::MakeLinks)))
                    .push(button::text("Take the shortcuts away").on_press_maybe(free.then_some(Message::RemoveLinks))),
            )
        };
        cards.push(card(links));
        for person in &f.people {
            let mut col = Column::new().push(text(format!("Files of {}", person.name)).size(16));
            for p in &person.places {
                col = col.push(self.place_row(p));
            }
            cards.push(card(col));
        }
        if !f.elsewhere.is_empty() {
            let mut col = Column::new().push(text("In other places").size(16));
            for p in &f.elsewhere {
                col = col.push(self.place_row(p));
            }
            cards.push(card(col));
        }
        self.shell("Files", "Where your files are in Windows.", cards)
    }

    fn programs_page(&self) -> Element<'_, Message> {
        let mut cards = Vec::new();
        let free = self.busy.is_none();
        if !self.shown.name.is_empty() && self.shown.process.is_none() {
            cards.push(card(
                Column::new()
                    .push(text(format!("Setting up {} ({} of {})", self.shown.name, self.shown.done + 1, self.shown.all)).size(13))
                    .push(bar(self.shown.done as f32 / self.shown.all.max(1) as f32)),
            ));
        }
        let store = [self.with_answer("in_store"), self.with_answer("through")].concat();
        if !store.is_empty() {
            let mut col = Column::new()
                .push(text("The Store has them for ProtOS").size(16))
                .push(text("These run best: they are made for a system like this one.").size(12));
            for p in store {
                let get = button::standard("Show in Store").on_press(Message::Open(format!("appstream:{}", p.verdict.store_id)));
                col = col.push(row(p.name.clone(), p.verdict.why.clone(), Some(get.into())));
            }
            cards.push(card(col));
        }
        let try_them = self.with_answer("can_be_tried");
        if !try_them.is_empty() {
            let waiting: Vec<_> = try_them.iter().filter(|p| !self.is_here(p)).map(|p| (p.slug.clone(), p.name.clone())).collect();
            let mut col = Column::new()
                .push(text("Run them from Windows").size(16))
                .push(text("ProtOS starts them in a closed box of their own. Not every program works. You see it when you try, and nothing in Windows changes.").size(12));
            if waiting.len() > 1 {
                let all = format!("Set up all {} ({})", waiting.len(), ops::size(waiting.len() as u64 * BOX_BYTES));
                col = col.push(button::suggested(all).on_press_maybe(free.then(|| Message::Carry(waiting.clone()))));
            }
            for p in try_them {
                let right: Element<'_, Message> = if self.is_here(p) {
                    text("In the start menu ✓").size(12).into()
                } else {
                    button::standard("Set up").on_press_maybe(free.then(|| Message::Carry(vec![(p.slug.clone(), p.name.clone())]))).into()
                };
                let size = if p.bytes > 0 { ops::size(p.bytes) } else { String::new() };
                let below = [p.publisher.as_str(), size.as_str()].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" · ");
                col = col.push(row(p.name.clone(), below, Some(right)));
            }
            cards.push(card(col));
        }
        let never = self.with_answer("will_not_work");
        if !never.is_empty() {
            let mut col = Column::new().push(text("These only work in Windows").size(16));
            for p in never {
                col = col.push(row(p.name.clone(), p.verdict.why.clone(), None));
            }
            cards.push(card(col));
        }
        let not_needed = self.with_answer("not_needed");
        if !not_needed.is_empty() {
            let label = if self.show_not_needed { "Hide" } else { "Show" };
            let title = row(format!("{} more that you do not need here", not_needed.len()), String::new(), Some(button::text(label).on_press(Message::ShowNotNeeded).into()));
            let mut col = Column::new().push(title);
            if self.show_not_needed {
                for p in not_needed {
                    col = col.push(row(p.name.clone(), p.verdict.why.clone(), None));
                }
            }
            cards.push(card(col));
        }
        self.shell("Programs", "What is installed in Windows, and what becomes of it here.", cards)
    }

    fn move_page(&self) -> Element<'_, Message> {
        let mut cards = Vec::new();
        let Some(s) = &self.status else { return self.start_page() };
        let total: u64 = self
            .found
            .iter()
            .flat_map(|f| f.people.iter().flat_map(|p| &p.places).chain(&f.elsewhere))
            .filter(|p| s.attached.as_ref().is_some_and(|c| p.path.starts_with(&format!("{c}/"))))
            .map(|p| p.amount.bytes)
            .sum();
        let moving = self.shown.process.is_some();
        let mut col = Column::new().push(text("Bring everything over").size(16));
        if moving {
            let step = if self.shown.comparing { "Comparing with Windows" } else { "Copying" };
            let part = self.shown.done as f32 / self.shown.all.max(1) as f32;
            col = col
                .push(text(format!("{step}: {} ({} of {})", self.shown.name, ops::size(self.shown.done), ops::size(self.shown.all))).size(13))
                .push(bar(part))
                .push(text("You can go on working. It may also be stopped, or the PC switched off: the next time it goes on from there.").size(12))
                .push(button::standard("Stop").on_press(Message::StopMoving));
        } else {
            col = col
                .push(text("ProtOS copies your files and the programs you have set up. Then it compares every copy with Windows, letter by letter. Windows keeps everything until you delete it.").size(13))
                .push(text(format!("Your files: {}. Free in ProtOS: {}.", ops::size(total), ops::size(s.room))).size(13));
            let label = if s.moves.is_empty() { "Move everything" } else if self.all_is_moved() { "Look for new files" } else { "Go on" };
            col = col.push(button::suggested(label).on_press_maybe(self.busy.is_none().then_some(Message::MoveAll)));
        }
        cards.push(card(col));
        if !s.moves.is_empty() {
            let mut col = Column::new().push(text("What is here already").size(16));
            for m in &s.moves {
                let right: Element<'_, Message> = if m.state == "moved" {
                    Row::new()
                        .spacing(8)
                        .align_y(Alignment::Center)
                        .push(text("Same as in Windows ✓").size(12))
                        .push(button::text("Show").on_press(Message::Open(m.to.clone())))
                        .into()
                } else {
                    text("Still in Windows").size(12).into()
                };
                let below = if m.state == "moved" { format!("{}, {}", files(m.files), ops::size(m.bytes)) } else { ops::size(m.bytes) };
                col = col.push(row(m.name.clone(), below, Some(right)));
            }
            cards.push(card(col));
        }
        cards.extend(self.left_out_card());
        self.shell("Move everything", "When this is done, you do not need Windows any more.", cards)
    }

    fn left_out_card(&self) -> Option<Element<'_, Message>> {
        const SHOWN: usize = 50;
        let all: Vec<_> = self.status.iter().flat_map(|s| &s.moves).flat_map(|m| &m.left_out).filter(|l| l.why != "is_a_link").collect();
        if all.is_empty() {
            return None;
        }
        let root = self.status.as_ref().and_then(|s| s.attached.clone()).unwrap_or_default();
        let mut col = Column::new().push(text(format!("Could not be moved: {}", files(all.len() as u64))).size(16));
        for l in all.iter().take(SHOWN) {
            let path = l.path.strip_prefix(&root).map_or(l.path.clone(), |p| format!("C:{}", p.replace('/', "\\")));
            col = col.push(row(path, l.reason().into(), None));
        }
        if all.len() > SHOWN {
            col = col.push(text(format!("and {} more", all.len() - SHOWN)).size(12));
        }
        Some(card(col))
    }

    fn delete_page(&self) -> Element<'_, Message> {
        if self.deleted {
            return self.shell(
                "Windows is gone",
                "This PC belongs to ProtOS alone now.",
                vec![card(
                    Column::new()
                        .push(text("Done").size(16))
                        .push(text("The room of Windows belongs to ProtOS. Your files are in the folders \"From Windows\" in Documents, Pictures and so on.").size(13)),
                )],
            );
        }
        let Some(s) = &self.status else { return self.start_page() };
        let mut cards = Vec::new();
        if !self.all_is_moved() {
            let mut col = Column::new().push(text("Not yet").size(16)).push(text("Windows can be deleted when everything in it is in ProtOS and was compared.").size(13));
            for m in s.moves.iter().filter(|m| m.state != "moved") {
                col = col.push(text(format!("Still in Windows: {}", m.name)).size(13));
            }
            for slug in &s.still_in_windows {
                let name = self.found.iter().flat_map(|f| &f.programs).find(|p| p.slug == *slug).map_or(slug.as_str(), |p| p.name.as_str());
                col = col.push(text(format!("Still runs from the Windows disk: {name}")).size(13));
            }
            cards.push(card(col.push(button::standard("Move everything first").on_press(Message::Navigate(Page::Move)))));
            return self.shell("Delete Windows", "The last step, and only if you want it.", cards);
        }
        cards.push(card(
            Column::new()
                .push(text("Before you do this").size(16))
                .push(text("Work with ProtOS for a few days. Open your most important files and programs. While Windows is there, you can always go back.").size(13))
                .push(text("A copy of your files on a USB drive is a good idea too: Backup & Recovery makes one.").size(13)),
        ));
        cards.extend(self.left_out_card());
        let not_here: Vec<_> = self.with_answer("can_be_tried").into_iter().chain(self.with_answer("will_not_work")).filter(|p| !self.is_here(p)).map(|p| p.name.as_str()).collect();
        if !not_here.is_empty() {
            cards.push(card(Column::new().push(text("Programs you will not have any more").size(16)).push(text(not_here.join(", ")).size(13))));
        }
        match &self.look {
            None => cards.push(card(Column::new().push(text("Looking at the disk…").size(13)))),
            Some(Err(e)) => cards.push(card(Column::new().push(text(format!("⚠ {e}")).size(13)))),
            Some(Ok(look)) => {
                let mut col = Column::new().push(text("What happens on the disk").size(16));
                for p in look.helpers.iter().chain([&look.windows]) {
                    col = col.push(row(p.what.clone(), ops::size(p.bytes), Some(text("Is deleted").size(12).into())));
                }
                for p in &look.stays {
                    col = col.push(row(p.what.clone(), ops::size(p.bytes), Some(text("Stays").size(12).into())));
                }
                let after = match (look.joins, look.encrypted) {
                    (true, _) => "ProtOS gets the room of Windows.",
                    (_, true) => "The room of Windows becomes a drive called Storage. It is encrypted like ProtOS and opens by itself.",
                    _ => "The room of Windows becomes a drive called Storage.",
                };
                let lost = self.lost();
                let mut warning = "This cannot be undone.".to_string();
                if lost > 0 {
                    warning = format!("{} from the list above will be gone for good. {warning}", files(lost as u64));
                }
                let ready = self.busy.is_none() && self.phrase.trim() == PHRASE;
                col = col
                    .push(text(after).size(13))
                    .push(divider::horizontal::default())
                    .push(text(format!("{warning} Type {PHRASE} to confirm.")).size(13))
                    .push(text_input(PHRASE, &self.phrase).on_input(Message::Phrase))
                    .push(button::destructive("Delete Windows for good").on_press_maybe(ready.then_some(Message::Delete)));
                cards.push(card(col));
            }
        }
        self.shell("Delete Windows", "The last step, and only if you want it.", cards)
    }

    fn look_again(&mut self) -> Task<Message> {
        let device = self.status.as_ref().and_then(|s| s.device.clone());
        match device.filter(|_| self.all_is_moved() && !self.deleted) {
            Some(device) => perform(move || Box::new(ops::look(&device)), Message::Looked),
            None => Task::none(),
        }
    }
}

impl cosmic::Application for FromWindows {
    type Executor = cosmic::SingleThreadExecutor;
    type Flags = ();
    type Message = Message;
    const APP_ID: &'static str = "org.ultima.FromWindows";

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn on_close_requested(&self, id: cosmic::iced::window::Id) -> Option<Message> {
        if self.core.main_window_id() == Some(id) {
            // Moving goes on from there the next time.
            ops::stop(&self.progress);
            crate::end_now();
        }
        None
    }

    fn init(core: Core, (): ()) -> (Self, Task<Message>) {
        let app = Self {
            core,
            page: Page::Files,
            status: None,
            found: None,
            look: None,
            busy: None,
            progress: SharedProgress::default(),
            shown: Progress::default(),
            notice: None,
            phrase: String::new(),
            show_not_needed: false,
            deleted: false,
        };
        let task = app.refresh();
        (app, task)
    }

    fn view(&self) -> Element<'_, Message> {
        let content = match self.page {
            _ if self.found.is_none() && !self.deleted => self.start_page(),
            Page::Files => self.files_page(),
            Page::Programs => self.programs_page(),
            Page::Move => self.move_page(),
            Page::Delete => self.delete_page(),
        };
        Row::new().width(Length::Fill).height(Length::Fill).push(self.sidebar()).push(divider::vertical::default()).push(content).into()
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Navigate(page) => {
                self.page = page;
                self.phrase.clear();
                // What went well was read on the page where it happened. What did not stays.
                self.notice = self.notice.take().filter(|(good, _)| !good);
                if page == Page::Delete {
                    self.look = None;
                    return Task::batch([to_the_top(), self.look_again()]);
                }
                return to_the_top();
            }
            Message::Loaded(status) => {
                let open = status.attached.is_some();
                self.status = Some(*status);
                if open && self.found.is_none() && self.busy.is_none() {
                    self.busy = Some("Looking into Windows…".into());
                    return perform(|| Box::new(ops::scan()), Message::Scanned);
                }
                if self.page == Page::Delete && self.look.is_none() {
                    return self.look_again();
                }
            }
            Message::Attach => {
                self.busy = Some("Opening the Windows disk…".into());
                self.notice = None;
                return perform(ops::attach, Message::Attached);
            }
            Message::Attached(result) => {
                self.busy = None;
                if let Err(e) = result {
                    self.say(Err::<(), _>(e), |()| String::new());
                }
                return self.refresh();
            }
            Message::Scanned(result) => {
                self.busy = None;
                match *result {
                    Ok(found) => self.found = Some(found),
                    Err(e) => self.notice = Some((false, e)),
                }
            }
            Message::MakeLinks => {
                self.busy = Some("Making the shortcuts…".into());
                return perform(ops::link, Message::LinksMade);
            }
            Message::LinksMade(result) => {
                self.say(result, |n| format!("{n} folders from Windows are in your Documents, Pictures and so on."));
                return self.refresh();
            }
            Message::RemoveLinks => {
                self.busy = Some("Taking the shortcuts away…".into());
                return perform(ops::unlink, Message::LinksRemoved);
            }
            Message::LinksRemoved(result) => {
                self.say(result, |_| "The shortcuts are gone. The files are still in Windows.".into());
                return self.refresh();
            }
            Message::Open(what) => ops::open(&what),
            Message::Carry(which) => {
                self.busy = Some("Setting up programs. This takes about a minute for each.".into());
                self.notice = None;
                let progress = self.progress.clone();
                return perform(move || ops::carry(&which, &progress), Message::Carried);
            }
            Message::Carried(results) => {
                if let Ok(mut p) = self.progress.lock() {
                    *p = Progress::default();
                }
                self.shown = Progress::default();
                let failed: Vec<_> = results.iter().filter_map(|(name, r)| r.as_ref().err().map(|e| format!("{name}: {e}"))).collect();
                let result = if failed.is_empty() { Ok(results.len()) } else { Err(failed.join("\n")) };
                self.say(result, |n| if n == 1 { "It is in the start menu. Try it.".into() } else { format!("{n} programs are in the start menu. Try them.") });
                return self.refresh();
            }
            Message::MoveAll => {
                self.busy = Some("Moving. Windows keeps everything.".into());
                self.notice = None;
                let progress = self.progress.clone();
                return perform(move || ops::move_all(&progress), Message::MovedAll);
            }
            Message::StopMoving => ops::stop(&self.progress),
            Message::MovedAll(result) => {
                self.shown = Progress::default();
                self.say(result, |()| "Everything is in ProtOS, and every copy is the same as in Windows.".into());
                return self.refresh();
            }
            Message::Looked(result) => self.look = Some(*result),
            Message::Phrase(typed) => self.phrase = typed,
            Message::Delete => {
                let Some(device) = self.status.as_ref().and_then(|s| s.device.clone()) else { return Task::none() };
                self.busy = Some("Deleting Windows. Do not switch the PC off.".into());
                self.notice = None;
                self.phrase.clear();
                let lost = self.lost();
                return perform(move || ops::delete(&device, lost), Message::Deleted);
            }
            Message::Deleted(result) => {
                self.deleted = result.is_ok();
                self.say(result, |()| "Windows is deleted.".into());
                return self.refresh();
            }
            Message::ShowNotNeeded => self.show_not_needed = !self.show_not_needed,
            Message::DismissNotice => self.notice = None,
            Message::Tick => {
                if let Ok(p) = self.progress.lock() {
                    self.shown = p.clone();
                }
            }
        }
        Task::none()
    }

    fn subscription(&self) -> Subscription<Message> {
        // Only while something runs: an open window that waits needs nothing of a slow PC.
        if self.busy.is_some() {
            cosmic::iced::time::every(Duration::from_millis(300)).map(|_| Message::Tick)
        } else {
            Subscription::none()
        }
    }
}
