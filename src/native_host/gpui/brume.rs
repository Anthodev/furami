//! Intervalle design tokens for the GPUI frontend.
//!
//! The structured-list palette is shared by the ribbon, menus and selectors.
//! Keep the accent for interaction and selected/on states; surface edges,
//! inactive controls and plain text use their own roles.
//!
//! GPUI's default system font is the platform `"Sans Serif"` family; text
//! sizes are the shared 13/11/15 scale, so no family string is forced on the
//! platform text system.
//!
//! The bundled SVG icons live in `assets/icons/`, together with the Tabler
//! attribution file.

// Design tokens are the shared visual contract for every GPUI view. Views
// consume subsets as they land, and one dictionary is what keeps them from
// growing separate themes. The allowance is scoped to this token module only.
#![allow(dead_code, reason = "shared Brume token contract; views use subsets")]

use std::time::Duration;

use gpui::{Background, FontWeight, Rgba, linear_color_stop, linear_gradient};

/// Opaque RGBA from an `0xRRGGBB` swatch.
const fn color(hex: u32) -> Rgba {
    rgba(hex, 1.0)
}

/// RGBA from an `0xRRGGBB` swatch and an explicit alpha.
const fn rgba(hex: u32, alpha: f32) -> Rgba {
    Rgba {
        r: ((hex >> 16) & 0xff) as f32 / 255.0,
        g: ((hex >> 8) & 0xff) as f32 / 255.0,
        b: (hex & 0xff) as f32 / 255.0,
        a: alpha,
    }
}

// ── Structured-list swatches ────────────────────────────────────────────
pub(super) const BASE: Rgba = color(0x1c1e30);
pub(super) const MANTLE: Rgba = color(0x23263a);
pub(super) const SURFACE0: Rgba = color(0x282b42);
pub(super) const SURFACE1: Rgba = color(0x373c5c);
pub(super) const SURFACE2: Rgba = color(0x4a4d6e);
pub(super) const OVERLAY1: Rgba = color(0x9799bb);
/// Variant 1's tertiary ink for metadata, captions, and disclosure arrows.
pub(super) const TERTIARY: Rgba = color(0x989bc0);
pub(super) const MENU_ICON: Rgba = color(0xb8c0e0);
pub(super) const MENU_FOCUS: Rgba = color(0x93b4ff);
pub(super) const BACK_BORDER: Rgba = color(0x434663);
pub(super) const TEXT: Rgba = color(0xf0f1ff);
pub(super) const SUBTEXT1: Rgba = color(0xb7bddc);
pub(super) const BLUE: Rgba = color(0xa9beff);
pub(super) const RED: Rgba = color(0xff9d9d);
pub(super) const PLAYBACK_ACTIVE: Rgba = color(0x78ebc4);
pub(super) const PLAYBACK_PAUSED: Rgba = color(0xffce82);

// ── Role aliases (stable names consumed by the controls) ───────────────────
// Panel edges and row outlines have separate roles. `MATTE` is also the ink
// drawn on an accent fill.

pub(super) const MATTE: Rgba = BASE;
pub(super) const SURFACE: Rgba = SURFACE0;
pub(super) const FOREGROUND: Rgba = TEXT;
pub(super) const SECONDARY: Rgba = SUBTEXT1;
pub(super) const ACCENT: Rgba = BLUE;
pub(super) const SEPARATOR: Rgba = color(0x44495e);
/// Semantic error status (Catppuccin red).
pub(super) const ERROR: Rgba = RED;

// ── Derived surfaces ───────────────────────────────────────────────────────
pub(super) const WINDOW: Rgba = MANTLE;
pub(super) const CONTROL: Rgba = SURFACE0;
pub(super) const CONTROL_HOVER: Rgba = SURFACE1;
/// Pressed surface: HSV value divided by 1.12, rounded per channel.
pub(super) const CONTROL_PRESSED: Rgba = color(0x272943);
pub(super) const MENU_SURFACE: Rgba = BASE;
/// `matte` at 78 % opacity.
pub(super) const SCRIM: Rgba = rgba(0x1e1f35, 0.78);
pub(super) const TRACK: Rgba = MANTLE;
pub(super) const TRACK_FILL: Rgba = ACCENT;
pub(super) const DISABLED_FILL: Rgba = CONTROL_PRESSED;
pub(super) const DISABLED_TEXT: Rgba = OVERLAY1;
/// `separator` at 75 % opacity.
pub(super) const DIVIDER: Rgba = color(0x3b3d5e);
pub(super) const BAR_EDGE: Rgba = color(0x34374e);
pub(super) const BAR_SELECTED: Rgba = color(0x354064);
pub(super) const PLAY: Rgba = color(0xff996d);
pub(super) const PLAY_HOVER: Rgba = color(0xffb18f);
pub(super) const PLAY_INK: Rgba = color(0x341607);
/// Ring of an enabled, unselected choice: a functional affordance, not a
/// decorative divider. Kept at >= 3:1 against every adjacent fill (panel
/// gradient ends, `CONTROL`, `CONTROL_HOVER`, `CONTROL_PRESSED`) — see the
/// palette contrast test. `DIVIDER` keeps its decorative role unchanged.
pub(super) const UNSELECTED_CHOICE_RING: Rgba = color(0x9399bd);
/// Black at 28 % opacity.
pub(super) const SHADOW: Rgba = rgba(0x000000, 0.28);
/// Stronger wash for a destructive action inside the tinted zone.
pub(super) const DANGER_HOVER: Rgba = rgba(0xff6363, 0.12);
pub(super) const DANGER_CAPTION: Rgba = color(0xe5a3a3);
pub(super) const DETAILS_SURFACE: Rgba = rgba(0xffffff, 0.025);
pub(super) const DANGER_BORDER: Rgba = rgba(0xff7a7a, 0.32);
pub(super) const DANGER_SURFACE: Rgba = rgba(0xff6363, 0.07);
pub(super) const SWITCH_OFF: Rgba = SURFACE2;
pub(super) const SWITCH_KNOB: Rgba = color(0xd7d9ee);
pub(super) const SWITCH_KNOB_ON: Rgba = color(0x10142b);

/// One shell fill for playback/settings, the ribbon and every ribbon picker.
pub(super) fn panel_background() -> Background {
    linear_gradient(
        180.,
        linear_color_stop(MENU_SURFACE, 0.),
        linear_color_stop(MANTLE, 1.),
    )
}

pub(super) fn choice_outline(selected: bool) -> Rgba {
    if selected { DIVIDER } else { rgba(0, 0.) }
}

// ── Geometry (logical pixels) ──────────────────────────────────────────────
pub(super) const RADIUS_SURFACE: f32 = 10.0;
pub(super) const RADIUS_CONTROL: f32 = 8.0;
pub(super) const RADIUS_MENU: f32 = 14.0;
/// The floating ribbon's common outer contour. Internal joins stay square.
pub(super) const RADIUS_RIBBON: f32 = 12.0;
pub(super) const GAP_SMALL: f32 = 4.0;
pub(super) const GAP: f32 = 8.0;
pub(super) const GAP_LARGE: f32 = 16.0;
pub(super) const EDGE: f32 = 10.0;
pub(super) const WINDOW_MARGIN: f32 = 8.0;
pub(super) const SEPARATOR_WIDTH: f32 = 1.0;
pub(super) const DIVIDER_WIDTH: f32 = 1.0;

// ── Controls ───────────────────────────────────────────────────────────────
pub(super) const CONTROL_HEIGHT: f32 = 36.0;
pub(super) const HIT_TARGET: f32 = 48.0;
pub(super) const ICON_SIZE: f32 = 18.0;
pub(super) const RIBBON_ICON_SIZE: f32 = 20.0;
pub(super) const RIBBON_HEIGHT: f32 = 48.0;
pub(super) const VOLUME_WIDTH: f32 = 44.0;
pub(super) const POPUP_MAX_WIDTH: f32 = 280.0;
// ── Options panels (not the ribbon or transient choice lists) ─────────────
pub(super) const MENU_WIDTH: f32 = 504.;
/// Add the panel's 1 px border to get about 3.3% on each side.
pub(super) const MENU_INSET: f32 = 0.031;
pub(super) const MENU_PAGE_PAD_Y: f32 = 10.;
pub(super) const MENU_GROUP_GAP: f32 = 10.;
pub(super) const MENU_ITEM_GAP: f32 = 6.;
pub(super) const MENU_ROW_HEIGHT: f32 = 40.;
pub(super) const MENU_NAV_HEIGHT: f32 = 56.;
pub(super) const MENU_ROW_INSET: f32 = 10.;
pub(super) const MENU_CARD_PAD_Y: f32 = 6.;
pub(super) const MENU_LEAF_CONTROL_HEIGHT: f32 = 38.;
pub(super) const SETTINGS_WIDTH: f32 = 400.0;
pub(super) const POPUP_MAX_LIST_HEIGHT: f32 = 320.0;

// ── Type ───────────────────────────────────────────────────────────────────
pub(super) const FONT_SIZE: f32 = 13.0;
pub(super) const FONT_SIZE_SMALL: f32 = 11.0;
pub(super) const FONT_SIZE_TITLE: f32 = 15.0;
pub(super) const FONT_WEIGHT_NORMAL: FontWeight = FontWeight::NORMAL;
pub(super) const FONT_WEIGHT_STRONG: FontWeight = FontWeight::SEMIBOLD;

// ── Motion ─────────────────────────────────────────────────────────────────
/// Chrome reveal/conceal fade.
pub(super) const FADE_DURATION: Duration = Duration::from_millis(200);
/// Hover colour transition.
pub(super) const HOVER_DURATION: Duration = Duration::from_millis(110);

/// Cubic ease-out: `1 - (1 - t)³`.
pub(super) fn fade_out_cubic(delta: f32) -> f32 {
    1.0 - (1.0 - delta).powi(3)
}

// ── Bundled icons ──────────────────────────────────────────────────────────
// Embedded from `assets/icons/`, including the Tabler attribution. Names are
// the SVG file stems; `path` is a stable identity keying the GPUI SVG sprite
// atlas, so an icon is parsed and rasterized once per (path, size) instead of
// per frame.

/// One bundled glyph: its stable asset path and embedded bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Icon {
    pub(super) path: &'static str,
    pub(super) bytes: &'static [u8],
}

const ICONS: [(&str, Icon); 31] = [
    // Intervalle glyphs are independent of the Tabler set used by other surfaces.
    (
        "intervalle-source",
        Icon {
            path: "icons/intervalle-source.svg",
            bytes: include_bytes!("../../../assets/icons/intervalle-source.svg"),
        },
    ),
    (
        "intervalle-frames",
        Icon {
            path: "icons/intervalle-frames.svg",
            bytes: include_bytes!("../../../assets/icons/intervalle-frames.svg"),
        },
    ),
    (
        "intervalle-panel",
        Icon {
            path: "icons/intervalle-panel.svg",
            bytes: include_bytes!("../../../assets/icons/intervalle-panel.svg"),
        },
    ),
    (
        "intervalle-play",
        Icon {
            path: "icons/intervalle-play.svg",
            bytes: include_bytes!("../../../assets/icons/intervalle-play.svg"),
        },
    ),
    (
        "intervalle-pause",
        Icon {
            path: "icons/intervalle-pause.svg",
            bytes: include_bytes!("../../../assets/icons/intervalle-pause.svg"),
        },
    ),
    (
        "intervalle-stats",
        Icon {
            path: "icons/intervalle-stats.svg",
            bytes: include_bytes!("../../../assets/icons/intervalle-stats.svg"),
        },
    ),
    (
        "arrow-left",
        Icon {
            path: "icons/arrow-left.svg",
            bytes: include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/assets/icons/arrow-left.svg"
            )),
        },
    ),
    (
        "chevron-right",
        Icon {
            path: "icons/chevron-right.svg",
            bytes: include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/assets/icons/chevron-right.svg"
            )),
        },
    ),
    (
        "folder",
        Icon {
            path: "icons/folder.svg",
            bytes: include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/assets/icons/folder.svg"
            )),
        },
    ),
    (
        "activity",
        Icon {
            path: "icons/activity.svg",
            bytes: include_bytes!("../../../assets/icons/activity.svg"),
        },
    ),
    (
        "alert-triangle",
        Icon {
            path: "icons/alert-triangle.svg",
            bytes: include_bytes!("../../../assets/icons/alert-triangle.svg"),
        },
    ),
    (
        "adjustments",
        Icon {
            path: "icons/adjustments.svg",
            bytes: include_bytes!("../../../assets/icons/adjustments.svg"),
        },
    ),
    (
        "bolt",
        Icon {
            path: "icons/bolt.svg",
            bytes: include_bytes!("../../../assets/icons/bolt.svg"),
        },
    ),
    (
        "bolt-off",
        Icon {
            path: "icons/bolt-off.svg",
            bytes: include_bytes!("../../../assets/icons/bolt-off.svg"),
        },
    ),
    (
        "browser",
        Icon {
            path: "icons/browser.svg",
            bytes: include_bytes!("../../../assets/icons/browser.svg"),
        },
    ),
    (
        "camera",
        Icon {
            path: "icons/camera.svg",
            bytes: include_bytes!("../../../assets/icons/camera.svg"),
        },
    ),
    (
        "check",
        Icon {
            path: "icons/check.svg",
            bytes: include_bytes!("../../../assets/icons/check.svg"),
        },
    ),
    (
        "chevron-down",
        Icon {
            path: "icons/chevron-down.svg",
            bytes: include_bytes!("../../../assets/icons/chevron-down.svg"),
        },
    ),
    (
        "device-desktop",
        Icon {
            path: "icons/device-desktop.svg",
            bytes: include_bytes!("../../../assets/icons/device-desktop.svg"),
        },
    ),
    (
        "headphones",
        Icon {
            path: "icons/headphones.svg",
            bytes: include_bytes!("../../../assets/icons/headphones.svg"),
        },
    ),
    (
        "lock",
        Icon {
            path: "icons/lock.svg",
            bytes: include_bytes!("../../../assets/icons/lock.svg"),
        },
    ),
    (
        "maximize",
        Icon {
            path: "icons/maximize.svg",
            bytes: include_bytes!("../../../assets/icons/maximize.svg"),
        },
    ),
    (
        "minimize",
        Icon {
            path: "icons/minimize.svg",
            bytes: include_bytes!("../../../assets/icons/minimize.svg"),
        },
    ),
    (
        "palette",
        Icon {
            path: "icons/palette.svg",
            bytes: include_bytes!("../../../assets/icons/palette.svg"),
        },
    ),
    (
        "pause",
        Icon {
            path: "icons/pause.svg",
            bytes: include_bytes!("../../../assets/icons/pause.svg"),
        },
    ),
    (
        "play",
        Icon {
            path: "icons/play.svg",
            bytes: include_bytes!("../../../assets/icons/play.svg"),
        },
    ),
    (
        "refresh",
        Icon {
            path: "icons/refresh.svg",
            bytes: include_bytes!("../../../assets/icons/refresh.svg"),
        },
    ),
    (
        "settings",
        Icon {
            path: "icons/settings.svg",
            bytes: include_bytes!("../../../assets/icons/settings.svg"),
        },
    ),
    (
        "volume",
        Icon {
            path: "icons/volume.svg",
            bytes: include_bytes!("../../../assets/icons/volume.svg"),
        },
    ),
    (
        "volume-off",
        Icon {
            path: "icons/volume-off.svg",
            bytes: include_bytes!("../../../assets/icons/volume-off.svg"),
        },
    ),
    (
        "x",
        Icon {
            path: "icons/x.svg",
            bytes: include_bytes!("../../../assets/icons/x.svg"),
        },
    ),
];

/// The bundled SVG for `name`, or `None` for an unknown glyph.
pub(super) fn icon(name: &str) -> Option<Icon> {
    ICONS
        .iter()
        .find(|(candidate, _)| *candidate == name)
        .map(|(_, icon)| *icon)
}

#[cfg(test)]
mod tests {
    use super::{CONTROL_PRESSED, FADE_DURATION, Rgba, SURFACE0, fade_out_cubic, icon};

    fn contrast_ratio(a: Rgba, b: Rgba) -> f32 {
        let luminance = |c: Rgba| {
            let linear = |v: f32| {
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
        };
        let (hi, lo) = {
            let (x, y) = (luminance(a), luminance(b));
            if x >= y { (x, y) } else { (y, x) }
        };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn icons_are_bundled_svg_glyphs_with_unique_paths() {
        let mut paths = std::collections::HashSet::new();
        for (name, icon) in super::ICONS {
            let text = std::str::from_utf8(icon.bytes).expect("icon is UTF-8");
            assert!(text.starts_with("<svg"), "{name} is not an SVG");
            assert!(text.contains("stroke="), "{name} has no stroked glyph");
            assert_eq!(icon.path, format!("icons/{name}.svg"));
            assert!(paths.insert(icon.path), "duplicate icon path {}", icon.path);
        }
        assert!(icon("bolt").is_some());
        assert!(icon("bolt-off").is_some());
        assert!(icon("lock").is_some());
        assert!(icon("sparkles").is_none());
        assert!(icon("pause").is_some());
        assert!(icon("play").is_some());
        assert!(icon("settings").is_some());
        assert_eq!(
            icon("folder").map(|glyph| glyph.path),
            Some("icons/folder.svg")
        );
        // Reused by Restart/Reconnect and by "Check for updates".
        assert!(icon("refresh").is_some());
        assert!(icon("missing").is_none());
    }

    #[test]
    fn navigation_palette_matches_intervalle() {
        use super::{ACCENT, CONTROL, CONTROL_HOVER, FOREGROUND, MENU_SURFACE, SEPARATOR, color};

        assert_eq!(MENU_SURFACE, color(0x1c1e30));
        assert_eq!(SEPARATOR, color(0x44495e));
        assert_eq!(CONTROL, color(0x282b42));
        assert_eq!(CONTROL_HOVER, color(0x373c5c));
        assert_eq!(FOREGROUND, color(0xf0f1ff));
        assert_eq!(ACCENT, color(0xa9beff));
    }

    #[test]
    fn menu_ink_and_indicators_keep_contrast_on_variant_one_surfaces() {
        use super::{
            ACCENT, CONTROL, CONTROL_HOVER, DISABLED_FILL, DISABLED_TEXT, MANTLE, MENU_FOCUS,
            MENU_SURFACE, SECONDARY, SWITCH_KNOB, SWITCH_KNOB_ON, SWITCH_OFF, TERTIARY,
        };

        for background in [MENU_SURFACE, MANTLE] {
            assert!(contrast_ratio(TERTIARY, background) >= 4.5);
        }
        for background in [CONTROL, CONTROL_HOVER] {
            assert!(contrast_ratio(SECONDARY, background) >= 4.5);
            assert!(contrast_ratio(MENU_FOCUS, background) >= 3.);
            assert!(
                contrast_ratio(TERTIARY, background) >= 3.,
                "disclosure arrow"
            );
        }
        // Unlike the mock's 45% alpha on the whole row, native disabled ink
        // remains readable against its own subdued fill.
        assert!(contrast_ratio(DISABLED_TEXT, DISABLED_FILL) >= 4.5);
        assert!(contrast_ratio(SWITCH_KNOB, SWITCH_OFF) >= 3.);
        assert!(contrast_ratio(SWITCH_KNOB_ON, ACCENT) >= 3.);
    }

    #[test]
    fn unselected_choice_ring_reaches_3_to_1_on_adjacent_fills() {
        use super::{
            CONTROL, CONTROL_HOVER, DIVIDER, MANTLE, MENU_SURFACE, UNSELECTED_CHOICE_RING, color,
        };

        // The decorative divider is not lightened to fix the ring: the
        // unselected-choice affordance gets its own token.
        assert_eq!(DIVIDER, color(0x3b3d5e));
        assert_ne!(UNSELECTED_CHOICE_RING, DIVIDER);
        // Adjacent fills: panel gradient ends behind a resting row, plus the
        // row's own CONTROL / hover / pressed fills (the ring interior is
        // transparent, so the row fill shows through on hover too).
        for background in [
            MENU_SURFACE,
            MANTLE,
            CONTROL,
            CONTROL_HOVER,
            CONTROL_PRESSED,
        ] {
            let ratio = contrast_ratio(UNSELECTED_CHOICE_RING, background);
            assert!(
                ratio >= 3.0,
                "unselected choice ring contrast {ratio:.2} < 3:1 on {background:?}"
            );
        }
    }

    #[test]
    fn derived_tokens_follow_the_palette() {
        assert_ne!(CONTROL_PRESSED, SURFACE0);
        assert_eq!(fade_out_cubic(0.0), 0.0);
        assert_eq!(fade_out_cubic(1.0), 1.0);
        assert_eq!(FADE_DURATION.as_millis(), 200);
    }
}
