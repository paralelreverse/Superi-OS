//! Ultima Photos library model, kept free of UI code so it is fast to test.
//!
//! - [`metadata`]: `user.ultima.*` extended attributes from the Phase 4 indexer.
//! - [`fallback_db`]: the indexer's SQLite fallback for volumes without xattrs.
//! - [`exif_info`]: EXIF dates, camera and GPS, with file-name and mtime fallbacks.
//! - [`library`]: photos, sidebar views, search, counts and the album tree.
//! - [`grouping`]: chronological, location-grouped grid sections.
//! - [`scan`]: walking the photo folders.
//! - [`favorites`], [`thumbnails`]: favourite flags and thumbnail caches.

pub mod exif_info;
pub mod fallback_db;
pub mod favorites;
pub mod grouping;
pub mod import;
pub mod library;
pub mod metadata;
pub mod scan;
pub mod thumbnails;

pub use grouping::{group_photos, Granularity, GroupPlace, PhotoGroup};
pub use library::{AlbumNode, Count, Library, Photo, View};
pub use metadata::UltimaMetadata;
