//! 3-state Microphone & Camera Guard (`Deny`, `WhileOpen`, `FocusedOnly`) driving
//! WirePlumber client permissions & `org.freedesktop.impl.portal.PermissionStore`,
//! with 1.5-second Alt-Tab debounce and `cosmic-comp#2856` systemd scope liveness defense.

use std::collections::HashSet;
use std::time::{Duration, Instant};
use ultima_security_core::policy::MicCamState;

/// 1.5-second debounce on focus loss so brief Alt-Tab switches do not drop voice calls.
pub const ALT_TAB_DEBOUNCE: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToplevelAppState {
    pub app_id: String,
    pub systemd_scope: String,
    pub activated: bool,
    pub last_focused_at: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureEnforcement {
    AllowCapture,
    RevokeAndMute,
}

/// Defends against `cosmic-comp#2856` (stale `cosmic-toplevel-info-unstable-v1` handles):
/// filters out any toplevel whose underlying `systemd` Flatpak/Bottle scope is no longer alive.
pub fn reconcile_toplevel_with_systemd_scopes(
    toplevels: &[ToplevelAppState],
    live_systemd_scopes: &HashSet<String>,
) -> Vec<ToplevelAppState> {
    toplevels
        .iter()
        .filter(|t| live_systemd_scopes.contains(&t.systemd_scope))
        .cloned()
        .collect()
}

/// Evaluate whether an app may capture microphone or camera right now.
pub fn evaluate_capture_permission(
    policy: MicCamState,
    background_access: bool,
    reconciled_toplevel: Option<&ToplevelAppState>,
    now: Instant,
) -> CaptureEnforcement {
    match policy {
        MicCamState::Deny => CaptureEnforcement::RevokeAndMute,
        MicCamState::WhileOpen => {
            if reconciled_toplevel.is_some() || background_access {
                CaptureEnforcement::AllowCapture
            } else {
                CaptureEnforcement::RevokeAndMute
            }
        }
        MicCamState::FocusedOnly => {
            let Some(tl) = reconciled_toplevel else {
                return CaptureEnforcement::RevokeAndMute;
            };
            if tl.activated {
                return CaptureEnforcement::AllowCapture;
            }
            if now.duration_since(tl.last_focused_at) < ALT_TAB_DEBOUNCE {
                CaptureEnforcement::AllowCapture
            } else {
                CaptureEnforcement::RevokeAndMute
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_focused_only_with_1500ms_alt_tab_debounce_and_evicts_stale_handles() {
        let t0 = Instant::now();
        let tl = ToplevelAppState {
            app_id: "org.mozilla.firefox".into(),
            systemd_scope: "app-flatpak-org.mozilla.firefox-1234.scope".into(),
            activated: false,
            last_focused_at: t0,
        };

        // Within 1.5s Alt-Tab debounce -> stays allowed
        assert_eq!(
            evaluate_capture_permission(
                MicCamState::FocusedOnly,
                false,
                Some(&tl),
                t0 + Duration::from_millis(800)
            ),
            CaptureEnforcement::AllowCapture
        );

        // After 1.5s -> revoked/muted
        assert_eq!(
            evaluate_capture_permission(
                MicCamState::FocusedOnly,
                false,
                Some(&tl),
                t0 + Duration::from_millis(1600)
            ),
            CaptureEnforcement::RevokeAndMute
        );

        // Stale cosmic-comp#2856 handle whose systemd scope exited -> evicted immediately
        let live_scopes: HashSet<String> = HashSet::new();
        let reconciled = reconcile_toplevel_with_systemd_scopes(&[tl], &live_scopes);
        assert!(reconciled.is_empty());
        assert_eq!(
            evaluate_capture_permission(MicCamState::WhileOpen, false, reconciled.first(), t0),
            CaptureEnforcement::RevokeAndMute
        );
    }
}
