//! Unified GrapheneOS-benchmark permission matrix, focus/cgroup helpers & Windows isolation
//! shared across `ultima-secpakd`, `ultima-perm-guard`, and `ultima-freezer`.

pub mod android;
pub mod focus;
pub mod policy;
pub mod sys;
pub mod validate;
pub mod windows_sandbox;
