//! Inline categorized search view inside the Start Menu matching the 4 search mockups:
//! - Docs (`user.ultima.tags`, `user.ultima.summary`, `Open` / `View PDF`)
//! - Audio / Songs (ASR lyrics match + `[0:14 - 0:26]` timestamp, `Play in Music` / `View Lyrics`)
//! - Photos (scene + local face recognition `user.ultima.people` + `user.ultima.location` + thumbnail)
//! - Videos (scene + ASR timestamp match + thumbnail, `Play from 0:28` / `Open Video`)

use cosmic::iced::{Alignment, Length};
use cosmic::widget::{button, container, image, scrollable, text, Column, Row};
use cosmic::Element;
use std::path::Path;
use ultima_shell_common::dbus::{SearchCategory, SearchHit, SearchResponse, UltimaSearchProxy};

/// Shared async query helper calling `org.ultima.Search` over session D-Bus.
pub async fn fetch_search_results(query: String, category: SearchCategory) -> SearchResponse {
    let cat = category.as_str().to_string();
    let Ok(conn) = zbus::Connection::session().await else {
        return SearchResponse { query, ..Default::default() };
    };
    let Ok(proxy) = UltimaSearchProxy::new(&conn).await else {
        return SearchResponse { query, ..Default::default() };
    };
    match proxy.search(&query, &cat, 20).await {
        Ok(json) => serde_json::from_str(&json).unwrap_or_else(|_| SearchResponse {
            query,
            ..Default::default()
        }),
        Err(_) => SearchResponse { query, ..Default::default() },
    }
}

#[derive(Debug, Clone)]
pub enum SearchViewMessage {
    SelectCategory(SearchCategory),
    TriggerAction {
        path: String,
        action_id: String,
        start_sec: Option<u32>,
    },
}

pub fn render_inline_search<'a>(
    response: &'a SearchResponse,
    active_category: SearchCategory,
) -> Element<'a, SearchViewMessage> {
    let counts = &response.counts;
    let pills = Row::new()
        .spacing(6)
        .align_y(Alignment::Center)
        .push(category_pill(
            SearchCategory::All,
            format!("All ({})", counts.all),
            active_category == SearchCategory::All,
        ))
        .push(category_pill(
            SearchCategory::Docs,
            format!("Docs ({})", counts.docs),
            active_category == SearchCategory::Docs,
        ))
        .push(category_pill(
            SearchCategory::Photos,
            format!("Photos ({})", counts.photos),
            active_category == SearchCategory::Photos,
        ))
        .push(category_pill(
            SearchCategory::Audio,
            format!("Audio / Songs ({})", counts.audio),
            active_category == SearchCategory::Audio,
        ))
        .push(category_pill(
            SearchCategory::Videos,
            format!("Videos ({})", counts.videos),
            active_category == SearchCategory::Videos,
        ));

    let mut cards = Column::new().spacing(8).width(Length::Fill);
    let filtered: Vec<&SearchHit> = response
        .hits
        .iter()
        .filter(|h| active_category == SearchCategory::All || h.category == active_category)
        .collect();

    if filtered.is_empty() {
        cards = cards.push(
            container(
                text("No local files matched. Press Enter to ask Ultima Assistant.").size(13),
            )
            .padding(16)
            .width(Length::Fill)
            .class(cosmic::theme::Container::Card),
        );
    } else {
        for hit in filtered {
            cards = cards.push(render_hit_card(hit));
        }
    }

    Column::new()
        .spacing(10)
        .width(Length::Fill)
        .height(Length::Fill)
        .push(pills)
        .push(scrollable(cards).height(Length::Fill))
        .into()
}

fn category_pill<'a>(
    cat: SearchCategory,
    label: String,
    selected: bool,
) -> Element<'a, SearchViewMessage> {
    if selected {
        button::suggested(format!("{label} ✓"))
            .on_press(SearchViewMessage::SelectCategory(cat))
            .into()
    } else {
        button::standard(label)
            .on_press(SearchViewMessage::SelectCategory(cat))
            .into()
    }
}

fn render_hit_card<'a>(hit: &'a SearchHit) -> Element<'a, SearchViewMessage> {
    let subtitle = format!(
        "{} ({}%) · {} · {}",
        hit.match_label, hit.confidence_pct, hit.size_display, hit.modified_display
    );

    let mut meta_lines = Column::new().spacing(4).width(Length::Fill);
    meta_lines = meta_lines
        .push(text(&hit.filename).size(14))
        .push(text(subtitle).size(11));

    if !hit.snippet.is_empty() {
        let prefix = if hit.category == SearchCategory::Audio && hit.start_sec.is_some() {
            "♪ "
        } else {
            ""
        };
        let snippet_text = match (hit.start_sec, hit.end_sec) {
            (Some(s), Some(e)) => format!(
                "{prefix}{} [{}:{:02} - {}:{:02}]",
                hit.snippet,
                s / 60,
                s % 60,
                e / 60,
                e % 60
            ),
            (Some(s), None) => format!("{prefix}{} [{}:{:02}]", hit.snippet, s / 60, s % 60),
            _ => format!("{prefix}{}", hit.snippet),
        };
        meta_lines = meta_lines.push(text(snippet_text).size(12));
    }

    if let Some(ref summary) = hit.summary {
        let clean = summary.trim();
        if !clean.is_empty() {
            meta_lines = meta_lines.push(text(format!("user.ultima.summary: {clean}")).size(11));
        }
    }

    let mut xattr_badges = Vec::new();
    if !hit.people.is_empty() {
        xattr_badges.push(format!("user.ultima.people: {}", hit.people.join(", ")));
    }
    if let Some(loc) = &hit.location {
        xattr_badges.push(format!("user.ultima.location: {loc}"));
    }
    if !hit.tags.is_empty() {
        xattr_badges.push(format!("user.ultima.tags: {}", hit.tags.join(", ")));
    }
    if !xattr_badges.is_empty() {
        meta_lines = meta_lines.push(text(xattr_badges.join(" · ")).size(11));
    }

    if !hit.actions.is_empty() {
        let mut action_row = Row::new().spacing(6);
        for (idx, action) in hit.actions.iter().enumerate() {
            let msg = SearchViewMessage::TriggerAction {
                path: hit.path.clone(),
                action_id: action.id.clone(),
                start_sec: action.start_sec,
            };
            if idx == 0 {
                action_row = action_row.push(button::suggested(&action.label).on_press(msg));
            } else {
                action_row = action_row.push(button::standard(&action.label).on_press(msg));
            }
        }
        meta_lines = meta_lines.push(action_row);
    }

    let mut card_row = Row::new().spacing(10).align_y(Alignment::Start).width(Length::Fill);
    if let Some(ref thumb) = hit.thumbnail_path {
        if Path::new(thumb).exists() {
            card_row = card_row.push(
                image(image::Handle::from_path(thumb))
                    .width(Length::Fixed(84.0))
                    .height(Length::Fixed(62.0)),
            );
        }
    }
    card_row = card_row.push(meta_lines);

    container(card_row)
        .padding(10)
        .width(Length::Fill)
        .class(cosmic::theme::Container::Card)
        .into()
}
