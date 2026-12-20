//! `ultima-voice-daemon` — Session D-Bus service exposing `org.ultima.Accessibility.Voice`
//! for shared Parakeet push-to-talk dictation and Live Captions across Ultima Assistant and
//! Unified Settings -> Accessibility & Voice.

use ultima_ai_harness::voice::{AccessibilityVoiceConfig, VoiceAccessibilityService};
use zbus::ConnectionBuilder;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_voice_daemon=info")
        .init();

    let svc = VoiceAccessibilityService::new(AccessibilityVoiceConfig::default_path());
    let _conn = ConnectionBuilder::session()?
        .name("org.ultima.Accessibility.Voice")?
        .serve_at("/org/ultima/Accessibility/Voice", svc)?
        .build()
        .await?;

    tracing::info!("ultima-voice-daemon listening on org.ultima.Accessibility.Voice");
    std::future::pending::<()>().await;
    Ok(())
}
