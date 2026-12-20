//! Shared Brume controls for the GPUI frontend.
//!
//! Scoped to a title label and one text/icon button primitive shared by
//! Pause/Resume, Options and the qualification close action. Rows, choices,
//! toggles, sliders, scroll views, fields and popups arrive with the real views
//! that consume them.
//!
//! Every control is layout-neutral: it sizes itself from the Brume tokens and
//! the caller may further position it (`.absolute().left(...)`, `.w(...)`) on
//! the returned element. A control that is enabled paints a transparent,
//! full-bleed canvas whose prepaint records the *rendered* rectangle into a
//! [`HitRegions`], so the companion's X input region names the pixels GPUI
//! actually committed rather than authored guesses.
//!
//! Focus is deliberately not self-managed: the caller applies
//! `.track_focus(&handle)` so it owns the [`gpui::FocusHandle`] it needs to
//! restore focus after a popup dismisses or an editor changes identity. The
//! fixed element ids keep the same GPUI focus node across Pause↔Resume.

use std::{cell::RefCell, rc::Rc};

use gpui::{
    AccessibleAction, App, Bounds, ClickEvent, Div, Hsla, Pixels, Rgba, Role, SharedString,
    Stateful, TransformationMatrix, Window, canvas, div, prelude::*, px,
};

use super::brume;

/// Human FPS label for the exact projected `N` or `N/D`.
/// This approximation is presentation-only; intents use the original text.
pub(super) fn rate_fps(exact: &str) -> String {
    let (numerator, denominator) = exact.split_once('/').unwrap_or((exact, "1"));
    let parse = |value: &str| {
        if value.bytes().all(|byte| byte.is_ascii_digit()) {
            value.parse::<u64>().ok()
        } else {
            None
        }
    };
    let (Some(numerator), Some(denominator)) = (parse(numerator), parse(denominator)) else {
        return exact.to_owned();
    };
    // Bound both components to the largest exactly representable integer.
    const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
    if denominator == 0 || numerator > MAX_SAFE_INTEGER || denominator > MAX_SAFE_INTEGER {
        return exact.to_owned();
    }
    if numerator.is_multiple_of(denominator) {
        return format!("{} FPS", numerator / denominator);
    }
    let rounded = format!("{:.2}", numerator as f64 / denominator as f64);
    format!(
        "{} FPS",
        rounded.trim_end_matches('0').trim_end_matches('.')
    )
}

/// Why a control was activated. `Pointer` and `Keyboard` come from GPUI's own
/// synthesized click; `Accessibility` comes from an AT-SPI `Click` action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Activation {
    Pointer,
    Keyboard,
    Accessibility,
}

/// The runtime dispatch a control performs. The closure owns the runtime guard
/// for its action; controls never touch host state themselves.
pub(super) type Activate = Rc<dyn Fn(Activation, &mut Window, &mut App)>;

/// Stable identity of the Pause/Resume (or Open) control.
pub(super) const PAUSE_RESUME_ID: &str = "gate-pause-resume";
/// Stable identity of the Options control.
pub(super) const OPTIONS_ID: &str = "gate-options";

/// Frame-scoped collection of rendered hit rectangles, in logical window
/// pixels.
///
/// The host creates a fresh collector for each render, passes it to the
/// rendered controls, and reads [`HitRegions::rects`] once that frame is
/// prepainted.
/// Only enabled controls record; a disabled control is not an input hole, so
/// presses over it reach whatever is underneath (the video child or the
/// companion's empty input region).
#[derive(Clone, Default)]
pub(super) struct HitRegions {
    rects: Rc<RefCell<Vec<Bounds<Pixels>>>>,
}

impl HitRegions {
    pub(super) fn new() -> Self {
        Self::default()
    }

    /// Append one rendered rectangle. Exposed to the host module so a
    /// composition layer can add its own regions (for example a modal
    /// backdrop) to the same union.
    pub(super) fn record(&self, bounds: Bounds<Pixels>) {
        let mut rects = self.rects.borrow_mut();
        // A control may prepaint twice in one frame; identical rectangles add
        // no information to the union.
        if rects.last() != Some(&bounds) {
            rects.push(bounds);
        }
    }

    /// The last prepainted rectangles, in paint order.
    pub(super) fn rects(&self) -> Vec<Bounds<Pixels>> {
        self.rects.borrow().clone()
    }
}

/// Brume label variants. Body, secondary and error arrive with the views
/// that consume them; the title and note variants are rendered so far.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LabelVariant {
    Title,
    Note,
}

/// A plain-text Brume label. GPUI text is never interpreted as markup, so
/// device names, diagnostics and recovery text can be painted directly.
pub(super) fn label(text: impl Into<SharedString>, variant: LabelVariant) -> Div {
    let text: SharedString = text.into();
    let (size, weight, color) = match variant {
        LabelVariant::Title => (
            brume::FONT_SIZE_TITLE,
            brume::FONT_WEIGHT_STRONG,
            brume::FOREGROUND,
        ),
        LabelVariant::Note => (
            brume::FONT_SIZE_SMALL,
            brume::FONT_WEIGHT_NORMAL,
            brume::SECONDARY,
        ),
    };
    div()
        .text_size(px(size))
        .line_height(px(size + 5.))
        .font_weight(weight)
        .text_color(color)
        .child(text)
}

/// Compact uppercase caption: the first group hugs its heading, with a
/// little more separation between subsequent groups.
pub(super) fn group_label(text: impl Into<SharedString>, first: bool) -> Div {
    div()
        .text_size(px(11.))
        .line_height(px(16.))
        .font_weight(brume::FONT_WEIGHT_STRONG)
        .text_color(brume::TERTIARY)
        .mx(px(2.))
        .mt(px(if first {
            brume::GAP_SMALL
        } else {
            brume::MENU_GROUP_GAP
        }))
        .mb(px(brume::MENU_ITEM_GAP))
        .child(text.into())
}

/// Full-width structured navigation row; fills and interaction are owned
/// by the button so disabled and focus treatment remain consistent.
pub(super) fn menu_row(button: Stateful<Div>) -> Stateful<Div> {
    button
        .w_full()
        .h(px(brume::MENU_ROW_HEIGHT))
        .justify_start()
        .gap(px(brume::MENU_ROW_INSET))
        .px(px(brume::MENU_ROW_INSET))
        .rounded(px(brume::RADIUS_SURFACE))
        .text_size(px(15.))
}

/// Trailing affordance for a button that opens another page, not an action.
pub(super) fn navigation_chevron() -> impl IntoElement {
    div()
        .flex_none()
        .children(brume::icon("chevron-right").map(|icon| glyph(icon, 14., brume::TERTIARY)))
}

/// Inset, non-interactive surface for status, empty and diagnostic content.
pub(super) fn status_card() -> Div {
    div()
        .flex_shrink_0()
        .rounded(px(brume::RADIUS_SURFACE))
        .border_1()
        .border_color(brume::DIVIDER)
        .bg(brume::CONTROL)
        .px(px(brume::EDGE))
        .py(px(brume::GAP_SMALL))
}

/// A separate zone for destructive actions, not a row in the ordinary stack.
pub(super) fn danger_zone(caption: &'static str) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .mt(px(brume::MENU_GROUP_GAP))
        .pt(px(2.))
        .pb(px(brume::MENU_ROW_INSET))
        .px(px(brume::MENU_ROW_INSET))
        .border_1()
        .border_color(brume::DANGER_BORDER)
        .rounded(px(12.))
        .bg(brume::DANGER_SURFACE)
        .child(group_label(caption, true).text_color(brume::DANGER_CAPTION))
}

pub(super) fn status_note(text: impl Into<SharedString>) -> Div {
    status_card().child(label(text, LabelVariant::Note))
}

/// Shared visual indicator only: callers keep their own role, state and
/// activation. The on/off position is also readable without color.
pub(super) fn switch_track(checked: bool, enabled: bool) -> Div {
    let (fill, border, knob) = match (enabled, checked) {
        (false, _) => (brume::DISABLED_FILL, brume::DIVIDER, brume::DISABLED_TEXT),
        (true, true) => (brume::ACCENT, brume::ACCENT, brume::SWITCH_KNOB_ON),
        (true, false) => (brume::SWITCH_OFF, brume::SWITCH_OFF, brume::SWITCH_KNOB),
    };
    div()
        .w(px(44.))
        .h(px(24.))
        .flex_none()
        .flex()
        .items_center()
        .px(px(2.))
        .rounded_full()
        .border_1()
        .border_color(border)
        .bg(fill)
        .when(checked, |track| track.justify_end())
        .child(div().size(px(18.)).flex_none().rounded_full().bg(knob))
}

/// Themed text button: sentence-case label with an optional leading glyph,
/// 36 px high, visible keyboard focus ring and a real hover/press state.
///
/// The caller must apply `.track_focus(&handle)`; the control is focusable but
/// is not itself a tab index owner. When `enabled` is false there is no tab
/// stop, no click handler and no accessible action.
pub(super) fn button(
    id: &'static str,
    label: impl Into<SharedString>,
    icon: Option<brume::Icon>,
    enabled: bool,
    regions: &HitRegions,
    activate: Option<Activate>,
) -> Stateful<Div> {
    let label = label.into();
    button_frame(id, label.clone(), icon, enabled, regions, activate).child(label)
}

/// A destructive action centered inside its own tinted zone.
pub(super) fn danger_button(
    id: &'static str,
    label: impl Into<SharedString>,
    icon: Option<brume::Icon>,
    enabled: bool,
    regions: &HitRegions,
    activate: Option<Activate>,
) -> Stateful<Div> {
    let label = label.into();
    button_frame_with_tone(id, label.clone(), icon, enabled, regions, activate, true)
        .child(label)
        .w_full()
        .h(px(46.))
        .text_size(px(14.5))
        .rounded(px(brume::RADIUS_SURFACE))
}

/// The same action control with caller-owned visual content.
pub(super) fn button_frame(
    id: &'static str,
    accessible_name: impl Into<SharedString>,
    icon: Option<brume::Icon>,
    enabled: bool,
    regions: &HitRegions,
    activate: Option<Activate>,
) -> Stateful<Div> {
    button_frame_with_tone(id, accessible_name, icon, enabled, regions, activate, false)
}

fn button_frame_with_tone(
    id: &'static str,
    accessible_name: impl Into<SharedString>,
    icon: Option<brume::Icon>,
    enabled: bool,
    regions: &HitRegions,
    activate: Option<Activate>,
    danger: bool,
) -> Stateful<Div> {
    let (tint, icon_tint) = match (enabled, danger) {
        (false, _) => (brume::DISABLED_TEXT, brume::DISABLED_TEXT),
        (true, true) => (brume::ERROR, brume::ERROR),
        (true, false) => (brume::FOREGROUND, brume::MENU_ICON),
    };
    let mut element = div()
        .id(id)
        .accessibility_id(id)
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(brume::GAP_SMALL))
        .h(px(brume::CONTROL_HEIGHT))
        .py(px(6.0))
        .px(px(brume::EDGE))
        .rounded(px(brume::RADIUS_CONTROL))
        .border_1()
        .border_color(brume::DIVIDER)
        .when(danger, |button| button.border_color(brume::DANGER_BORDER))
        .bg(match (enabled, danger) {
            (false, _) => brume::DISABLED_FILL,
            (true, false) => brume::CONTROL,
            (true, true) => gpui::transparent_black().into(),
        })
        .text_size(px(brume::FONT_SIZE))
        .text_color(tint)
        .role(Role::Button)
        .aria_label(accessible_name)
        .tab_stop(enabled)
        .focus_visible(|style| style.border_2().border_color(brume::MENU_FOCUS));

    if let Some(icon) = icon {
        element = element.child(glyph(icon, brume::ICON_SIZE, icon_tint));
    }

    if enabled {
        element = element
            .hover(move |style| {
                style.bg(if danger {
                    brume::DANGER_HOVER
                } else {
                    brume::CONTROL_HOVER
                })
            })
            .active(move |style| {
                style.bg(if danger {
                    brume::DANGER_SURFACE
                } else {
                    brume::CONTROL_PRESSED
                })
            })
            .child(hit_layer(regions));
        if let Some(activate) = activate {
            element = with_activation(element, activate);
        }
    }
    element
}

/// One bundled SVG glyph painted at its stable asset path.
///
/// The pinned GPUI `Svg` element hashes and copies supplied bytes on every
/// construction and resolves paths from the filesystem, so it is avoided here:
/// `Window::paint_svg` receives the embedded bytes with the static path that
/// keys the sprite atlas, which parses/rasterizes an icon once per path+size.
pub(super) fn glyph(icon: brume::Icon, size: f32, tint: Rgba) -> impl IntoElement + Styled {
    let path = SharedString::new_static(icon.path);
    let color: Hsla = tint.into();
    canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            if let Err(error) = window.paint_svg(
                bounds,
                path,
                Some(icon.bytes),
                TransformationMatrix::unit(),
                color,
                cx,
            ) {
                tracing::warn!(event_code = "gpui_svg_paint", %error, path = icon.path);
            }
        },
    )
    .size(px(size))
}

/// A transparent, full-bleed prepaint listener covering the control's padded
/// box (plus the 1 px border the absolute containing block excludes).
fn hit_layer(regions: &HitRegions) -> impl IntoElement {
    let regions = regions.clone();
    canvas(move |bounds, _, _| regions.record(bounds), |_, _, _, _| {})
        .absolute()
        .inset(px(-1.0))
}

/// Wire pointer/keyboard click and the AT-SPI `Click` action to one dispatch.
fn with_activation(element: Stateful<Div>, activate: Activate) -> Stateful<Div> {
    let pointer = activate.clone();
    let accessibility = activate;
    element
        .cursor_pointer()
        .on_click(move |event: &ClickEvent, window, cx| {
            let source = match event {
                ClickEvent::Keyboard(_) => Activation::Keyboard,
                ClickEvent::Mouse(_) | ClickEvent::Touch(_) => Activation::Pointer,
            };
            pointer(source, window, cx);
        })
        .on_a11y_action(
            AccessibleAction::Click,
            move |_: Option<&gpui::accesskit::ActionData>, window, cx| {
                accessibility(Activation::Accessibility, window, cx);
            },
        )
}

#[cfg(test)]
mod tests {
    use super::{HitRegions, OPTIONS_ID, PAUSE_RESUME_ID};
    use gpui::{Bounds, point, px, size};

    #[test]
    fn ids_are_stable() {
        assert_eq!(PAUSE_RESUME_ID, "gate-pause-resume");
        assert_eq!(OPTIONS_ID, "gate-options");
    }

    #[test]
    fn hit_regions_deduplicate_identical_rectangles() {
        let regions = HitRegions::new();
        let bounds = Bounds {
            origin: point(px(1.0), px(2.0)),
            size: size(px(60.0), px(36.0)),
        };
        regions.record(bounds);
        regions.record(bounds);
        assert_eq!(regions.rects(), vec![bounds]);
    }
}
