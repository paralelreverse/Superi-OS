//! Command line: `ultima-music [--start-sec N] [FILE | file:// URI]…`.
//! `--start-sec` is the form `ultima_media_core::build_player_jump_args` emits for the
//! Start Menu's "Play from 0:28" results.

use std::path::{Path, PathBuf};
use ultima_media_core::TimestampJumpRequest;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Args {
    pub files: Vec<PathBuf>,
    pub start_sec: u32,
}

impl Args {
    /// The first file as a timestamp jump, if one was given.
    pub fn jump(&self) -> Option<TimestampJumpRequest> {
        self.files.first().map(|p| TimestampJumpRequest {
            path: p.to_string_lossy().into_owned(),
            start_sec: self.start_sec,
        })
    }
}

/// A local path from a plain path or a `file://` URI. Other URIs give `None`.
pub fn path_from_arg(arg: &str) -> Option<PathBuf> {
    if arg.contains("://") {
        return gstreamer::glib::filename_from_uri(arg).ok().map(|(p, _)| p);
    }
    let p = Path::new(arg);
    if p.is_absolute() {
        Some(p.to_path_buf())
    } else {
        std::env::current_dir().ok().map(|d| d.join(p))
    }
}

pub fn parse<I: IntoIterator<Item = String>>(args: I) -> Args {
    let mut out = Args::default();
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        if arg == "--start-sec" {
            out.start_sec = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
        } else if let Some(v) = arg.strip_prefix("--start-sec=").or_else(|| arg.strip_prefix("--start=")) {
            out.start_sec = v.parse().unwrap_or(0);
        } else if arg.starts_with("--") {
            continue;
        } else if let Some(p) = path_from_arg(&arg) {
            out.files.push(p);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ultima_media_core::build_player_jump_args;

    #[test]
    fn understands_media_core_jump_args() {
        let req = TimestampJumpRequest { path: "/home/alex/Music/song.flac".into(), start_sec: 28 };
        let args = parse(build_player_jump_args("ultima-music", &req));
        assert_eq!(args.start_sec, 28);
        assert_eq!(args.files, vec![PathBuf::from("/home/alex/Music/song.flac")]);
        assert_eq!(args.jump(), Some(req));
    }

    #[test]
    fn parses_uris_and_flags() {
        let args = parse(
            ["--start-sec=5", "file:///m/My%20Song.ogg", "https://x/y.mp3", "--verbose"]
                .map(String::from),
        );
        assert_eq!(args.start_sec, 5);
        assert_eq!(args.files, vec![PathBuf::from("/m/My Song.ogg")]);
        assert_eq!(parse(Vec::<String>::new()), Args::default());
    }
}
