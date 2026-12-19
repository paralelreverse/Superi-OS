//! Shared pre-computed metadata, SQLite WAL+FTS5+sqlite-vec schema, offline GeoNames
//! reverse geocoder, deterministic slot parser, RRF ranker, and `org.ultima.Search` DTOs.

pub mod db;
pub mod dbus_types;
pub mod geo;
pub mod rrf;
pub mod slot_parser;
pub mod xattr_store;
