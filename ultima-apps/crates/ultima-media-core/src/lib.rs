//! Shared MPRIS2 + timestamp-jump media playback bridge for `cosmic-player` and
//! Music Player (`Play from 0:28` / `Play in Music` actions from Start Menu search).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimestampJumpRequest {
    pub path: String,
    pub start_sec: u32,
}

/// Build player CLI arguments for opening a local audio/video file at an exact timestamp.
pub fn build_player_jump_args(player_bin: &str, req: &TimestampJumpRequest) -> Vec<String> {
    match player_bin {
        "mpv" => vec![format!("--start={}", req.start_sec), req.path.clone()],
        _ => vec![
            "--start-sec".into(),
            req.start_sec.to_string(),
            req.path.clone(),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_timestamp_jump_args() {
        let req = TimestampJumpRequest {
            path: "/home/alex/Videos/birthday.mp4".into(),
            start_sec: 28,
        };
        assert_eq!(
            build_player_jump_args("cosmic-player", &req),
            vec!["--start-sec", "28", "/home/alex/Videos/birthday.mp4"]
        );
    }
}
