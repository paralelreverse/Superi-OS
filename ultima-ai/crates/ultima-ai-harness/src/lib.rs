//! Ultima OS local AI harness:
//! - `<NEED_THINKING>` autonomous reasoning interceptor (`--reasoning off` default)
//!   and OpenAI-compatible multi-round `/v1/chat/completions` `tool_calls` loop
//! - Silero VAD + `Parakeet TDT 0.6B v3` push-to-talk voice input
//! - Strictly whitelisted native Rust OS tool registry (`zbus`, Evolution Data Server,
//!   `org.ultima.AppAutomation`, `.desktop` launcher, deterministic calculator/units,
//!   user-picked attachments, `bwrap`-sandboxed Python 3, local memory, portal screenshot,
//!   Wayland clipboard, Hub notifications, optional stdio MCP, and opt-in online `web_search`,
//!   `weather`, and ECB `currency_convert`)
//! - `org.ultima.AI.RankNotification` importance & urgency ranker for The Hub

pub mod app_automation;
pub mod attachments;
pub mod calc;
pub mod clipboard;
pub mod code_sandbox;
pub mod desktop_apps;
pub mod eds;
pub mod executor;
pub mod mcp_stdio;
pub mod mcp_tools;
pub mod memory;
pub mod notification_ranker;
pub mod notifications;
pub mod screen_context;
pub mod thinking;
pub mod voice;
pub mod weather;
pub mod web_search;
