//! Ultima OS local AI harness:
//! - `<NEED_THINKING>` autonomous reasoning interceptor (`--reasoning off` default)
//! - Silero VAD + `Parakeet TDT 0.6B v3` push-to-talk voice input
//! - Locked-down Siri-class MCP tool registry with deferred `search_tools` loading
//! - `org.ultima.AI.RankNotification` importance & urgency ranker ready for Phase 2's Hub

pub mod executor;
pub mod mcp_tools;
pub mod notification_ranker;
pub mod thinking;
pub mod voice;
