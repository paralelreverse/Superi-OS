//! `ultima-secpakd` — Default-deny Storage Scopes & Flatpak/Bottles manifest auditor.
//! Explicitly defends against `flatpak#4654` & `#4151` by generating per-app overrides
//! that negate every broad or sensitive subpath declared in an app's manifest.

pub mod auditor;
pub mod overrides;
pub mod store;
pub mod uninstall;
pub mod watcher;
