//! Ultima OS default dark frosted-glass visual tokens.
//! Single clean, restrained default theme matching the reference mockups.

/// Panel height in logical pixels (`PanelSize::M` 40px + 2 * 4px padding = 48px).
pub const PANEL_HEIGHT_PX: u32 = 48;

/// Subtle warm-charcoal translucent backdrop (Dual Kawase frosted glass).
pub const BG_FROSTED_RGBA: [f32; 4] = [0.110, 0.114, 0.094, 0.84];

/// Elevated surface card tint inside popups (Start Menu / Control Dashboard).
pub const SURFACE_CARD_RGBA: [f32; 4] = [0.180, 0.176, 0.145, 0.72];

/// Warm muted gold accent (#D4A853) used for active pills, sliders, and toggles.
pub const ACCENT_GOLD_RGB: [f32; 3] = [0.831, 0.659, 0.325];
pub const ACCENT_GOLD_HEX: &str = "#D4A853";

/// Subtle 1px warm border around frosted popups and cards.
pub const BORDER_SUBTLE_RGBA: [f32; 4] = [0.831, 0.659, 0.325, 0.24];

/// Coral-red circular Power button inside the Start Menu footer.
pub const POWER_BUTTON_RGB: [f32; 3] = [0.851, 0.290, 0.239];
pub const POWER_BUTTON_HEX: &str = "#D94A3D";

/// Global active window border width (strictly 0px per Ultima OS spec).
pub const ACTIVE_WINDOW_BORDER_PX: u32 = 0;

/// Standard corner radii matching `CosmicTheme.Dark.Builder`.
pub const RADIUS_XS: f32 = 6.0;
pub const RADIUS_S: f32 = 10.0;
pub const RADIUS_M: f32 = 16.0;
pub const RADIUS_PILL: f32 = 999.0;

/// Popup dimensions for corner Start Menu and right-aligned Control Dashboard.
pub const START_MENU_WIDTH_PX: f32 = 540.0;
pub const START_MENU_HEIGHT_PX: f32 = 460.0;
pub const CONTROL_DASHBOARD_WIDTH_PX: f32 = 380.0;
pub const CONTROL_DASHBOARD_HEIGHT_PX: f32 = 680.0;
