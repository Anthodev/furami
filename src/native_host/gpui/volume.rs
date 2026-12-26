//! Horizontal volume strip. Drag, keys and wheel share the same bounded
//! runtime commands; the strip only paints the published gain and mute state.
//! The companion resets gestures on concealment, family loss and popup changes.

use std::{cell::Cell, rc::Rc};

use gpui::{
    AccessibleAction, App, Bounds, ClickEvent, DispatchPhase, Div, FocusHandle, Hsla, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, Orientation, Pixels, Point, Role, ScrollDelta,
    ScrollEvent, SharedString, Stateful, TouchPhase, TransformationMatrix, Window, canvas, div,
    prelude::*, px,
};

use crate::app::ports::SubmitStatus;

use super::{
    HostState, brume,
    controls::{Activation, HitRegions},
};

/// Stable GPUI/accessibility identity of the gain slider.
pub(super) const SLIDER_ID: &str = "volume-slider";
/// Stable GPUI/accessibility identity of the mute button.
pub(super) const MUTE_ID: &str = "volume-mute";
/// Accessible name of the gain slider.
const SLIDER_LABEL: &str = "Playback volume";
/// Accessible name of the mute button; it toggles with the mute state.
const MUTE_LABEL: &str = "Mute";
const UNMUTE_LABEL: &str = "Unmute";

const SLIDER_HEIGHT: f32 = 30.;
const HANDLE: f32 = 14.;
const TRACK_WIDTH: f32 = 4.;

/// Bounds of the projected gain range.
const MIN_VOLUME: i32 = 0;
const MAX_VOLUME: i32 = 100;
/// One wheel detent is 5 percentage points.
const POINTS_PER_NOTCH: i32 = 5;
/// Vertical lines in one detent from the pinned GPUI X11 backend: discrete
/// buttons and fractional XInput2 valuators both arrive scaled to `SCROLL_LINES`
/// = 3.0 lines per notch.
const LINES_PER_NOTCH: f32 = 3.0;
/// The accumulator works in thousandths of a line so fractional valuators add
/// up deterministically and a discrete detent divides exactly.
const MILLI_LINES_PER_NOTCH: i64 = (LINES_PER_NOTCH * 1000.0) as i64;

/// The runtime dispatch a rail control performs. The parent wires it to
/// [`HostState::apply_volume`], which re-checks the published guard.
pub(super) type Dispatch = Rc<dyn Fn(VolumeIntent, Activation, &mut Window, &mut App)>;

/// A gain change read from the rail. Every variant is bound to the values of
/// the frame that rendered it so a stale control cannot act on newer state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum VolumeIntent {
    /// Set the slider to this absolute percentage (bounded by the runtime).
    Volume(i32),
    /// Toggle mute from the rendered projection: dispatch `!rendered` only
    /// while the projection still reports `rendered`.
    ToggleMute { rendered: bool },
}

/// What one wheel event did, so the host knows whether to rearm chrome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WheelOutcome {
    /// Not the volume rail's event: leave it to whatever is underneath.
    Ignore,
    /// Consumed as pointer activity; no gain change (sub-notch remainder).
    Consumed,
    /// Consumed; the runtime accepted this clamped target.
    Set(i32),
}

/// Shared across frames so a redraw never interrupts a slider drag.
#[derive(Debug, Default)]
pub(super) struct VolumeState {
    slider_pressed: Rc<Cell<bool>>,
    wheel: WheelAccumulator,
}

impl VolumeState {
    /// Event handlers from successive frames share the same physical drag.
    pub(super) fn drag_handle(&self) -> Rc<Cell<bool>> {
        Rc::clone(&self.slider_pressed)
    }

    /// Return whether releasing the drag can hide a revealed track.
    pub(super) fn cancel_drag(&self) -> bool {
        self.slider_pressed.replace(false)
    }

    pub(super) fn reset_wheel(&mut self) {
        self.wheel.reset();
    }

    pub(super) fn reset(&mut self) {
        self.cancel_drag();
        self.reset_wheel();
    }
}

/// One signed wheel accumulator shared by the video/empty viewport and the rail.
///
/// The pinned backend reports `ScrollDelta::Lines`, positive towards the top of
/// the screen, at three lines per detent. Values are accumulated as thousandths
/// of a line and only whole signed notches are consumed, so one physical detent
/// (or six 0.5-line smooth events) produces exactly one 5-point step, with no
/// device-pixel-ratio scaling and no extra sign reversal. Pixel deltas and
/// horizontal-only events are not volume input.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct WheelAccumulator {
    milli_lines: i64,
}

impl WheelAccumulator {
    /// Clear the sub-notch remainder. Call it on popup, focus, eligibility and
    /// phase boundaries so a fraction from one context cannot combine with
    /// another.
    pub(super) fn reset(&mut self) {
        self.milli_lines = 0;
    }

    /// Consume one vertical event. `eligible` is the same full guard the
    /// controls use: active/shown app, no popup, not closing, published gain
    /// available and no modifiers.
    fn apply(&mut self, event: &ScrollEvent, eligible: bool, volume_percent: i32) -> WheelOutcome {
        if !eligible || event.modifiers.modified() {
            self.reset();
            return WheelOutcome::Ignore;
        }
        let Some(lines) = vertical_lines(&event.delta) else {
            // Pixel deltas and horizontal-only events are not volume input; the
            // remainder they did not produce stays for the next vertical event.
            return WheelOutcome::Ignore;
        };
        if event.touch_phase == TouchPhase::Started {
            self.reset();
        }
        let milli = (f64::from(lines) * 1000.0).round() as i64;
        let total = self.milli_lines.saturating_add(milli);
        let notches = total / MILLI_LINES_PER_NOTCH;
        self.milli_lines = total % MILLI_LINES_PER_NOTCH;

        let current = volume_percent.clamp(MIN_VOLUME, MAX_VOLUME);
        let target = (i64::from(current) + notches * i64::from(POINTS_PER_NOTCH))
            .clamp(i64::from(MIN_VOLUME), i64::from(MAX_VOLUME)) as i32;
        // Outward saturation and the end of a gesture discard the remainder so
        // the next detent starts a fresh step instead of finishing a stale one.
        if (milli > 0 && target == MAX_VOLUME)
            || (milli < 0 && target == MIN_VOLUME)
            || matches!(event.touch_phase, TouchPhase::Ended | TouchPhase::Cancelled)
        {
            self.reset();
        }
        if target == current {
            WheelOutcome::Consumed
        } else {
            WheelOutcome::Set(target)
        }
    }
}

/// Vertical lines carried by one event, or `None` when it is not a vertical
/// lines delta. Horizontal-only lines and every pixel delta are ignored.
fn vertical_lines(delta: &ScrollDelta) -> Option<f32> {
    match delta {
        ScrollDelta::Lines(point) if point.y != 0.0 => Some(point.y),
        ScrollDelta::Lines(_) | ScrollDelta::Pixels(_) => None,
    }
}

impl HostState {
    /// The single wheel entry point for the video/empty viewport and the rail.
    ///
    /// Check the active and viewable application family, not chrome visibility,
    /// for viewport input. Only consumed input re-arms chrome activity.
    pub(super) fn volume_wheel(&mut self, event: &ScrollEvent, companion: bool) -> WheelOutcome {
        let snapshot = self.view.snapshot.as_deref();
        let eligible =
            (companion || self.chrome.popup().is_none()) && self.wheel_family_viewable(companion);
        let volume = snapshot.map_or(MIN_VOLUME, |snapshot| snapshot.live.volume_percent);
        let outcome = self.volume.wheel.apply(event, eligible, volume);
        if let WheelOutcome::Set(percent) = outcome {
            self.apply_volume(VolumeIntent::Volume(percent));
        }
        outcome
    }

    pub(super) fn volume_pointer_available(&self) -> bool {
        self.accepts_input()
            && self.chrome.bar_available()
            && self.view.close_dialog.is_empty()
            && self
                .view
                .snapshot
                .as_deref()
                .is_some_and(|snapshot| snapshot.can_set_gain)
    }

    /// Dispatch one gain change through the runtime and consume the resulting
    /// projection. This is the only place the rail touches persisted state; the
    /// slider never paints a value the runtime did not publish.
    pub(super) fn apply_volume(&mut self, intent: VolumeIntent) -> bool {
        if !self.volume_pointer_available() || self.decision_view().identity().is_some() {
            return false;
        }
        let Some(snapshot) = self.view.snapshot.as_deref() else {
            return false;
        };
        if !snapshot.can_set_gain {
            return false;
        }
        let accepted = match intent {
            VolumeIntent::Volume(percent) => {
                self.runtime
                    .set_volume(percent.clamp(MIN_VOLUME, MAX_VOLUME))
                    == SubmitStatus::Accepted
            }
            VolumeIntent::ToggleMute { rendered } => {
                if snapshot.live.muted != rendered {
                    return false;
                }
                self.runtime.set_muted(!rendered) == SubmitStatus::Accepted
            }
        };
        let update = self.runtime.poll();
        self.consume(update);
        accepted
    }
}

/// Everything one rail frame needs from the projection and the companion.
pub(super) struct Rail {
    pub(super) width: f32,
    pub(super) button: f32,
    pub(super) gap: f32,
    pub(super) show_percent: bool,
    pub(super) show_track: bool,
    /// Published `can_set_gain`: both controls become visible-but-disabled.
    pub(super) enabled: bool,
    /// Slider holds keyboard-visible focus (`Control.visualFocus`).
    pub(super) visual_focus: bool,
    pub(super) volume_percent: i32,
    pub(super) muted: bool,
}

/// Keep gain visible but inert while another surface owns input.
pub(super) fn rail(
    rail: Rail,
    slider_focus: &FocusHandle,
    mute_focus: &FocusHandle,
    regions: &HitRegions,
    pressed: Rc<Cell<bool>>,

    dispatch: Dispatch,
) -> Stateful<Div> {
    div()
        .id("volume-rail")
        .h_full()
        .relative()
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(rail.gap))
        .child(mute_button(
            rail.muted,
            rail.enabled,
            rail.button,
            mute_focus,
            dispatch.clone(),
        ))
        .child(slider(&rail, slider_focus, pressed, dispatch))
        .when(rail.show_percent, |strip| {
            strip.child(
                div()
                    .w(px(42.))
                    .text_center()
                    .text_color(brume::SECONDARY)
                    .child(format!("{}%", rail.volume_percent)),
            )
        })
        .child(hit_area(regions))
}

/// The thumb and fill follow the published value. Pointer positions are
/// mapped on the measured track, not a nominal width or device pixels.
fn slider(
    rail: &Rail,
    focus: &FocusHandle,
    pressed: Rc<Cell<bool>>,
    dispatch: Dispatch,
) -> impl IntoElement {
    let Rail {
        enabled,
        visual_focus,
        width,
        ..
    } = *rail;
    let percent = rail.volume_percent.clamp(MIN_VOLUME, MAX_VOLUME);
    let value = percent as f32 / 100.0;
    let bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));

    let track = || {
        div()
            .absolute()
            .left_0()
            .top(px((SLIDER_HEIGHT - TRACK_WIDTH) / 2.))
            .h(px(TRACK_WIDTH))
            .rounded_full()
    };
    let fill = track().w(px(value * width)).bg(if enabled {
        brume::TRACK_FILL
    } else {
        brume::DISABLED_TEXT
    });
    let track = track()
        .debug_selector(|| "volume-track".to_owned())
        .w(px(width))
        .bg(brume::SURFACE2);
    let handle = div()
        .absolute()
        .top(px((SLIDER_HEIGHT - HANDLE) / 2.))
        .left(px(value * (width - HANDLE)))
        .size(px(HANDLE))
        .rounded_full()
        .bg(if enabled {
            brume::FOREGROUND
        } else {
            brume::DISABLED_TEXT
        })
        .when(visual_focus, |element| {
            element.border_2().border_color(brume::ACCENT)
        });

    let mut element = div()
        .id(SLIDER_ID)
        .accessibility_id(SLIDER_ID)
        .relative()
        .debug_selector(|| SLIDER_ID.to_owned())
        .flex_shrink_0()
        .w(px(width))
        .h(px(SLIDER_HEIGHT))
        .role(Role::Slider)
        .aria_label(SLIDER_LABEL)
        .aria_orientation(Orientation::Horizontal)
        .aria_min_numeric_value(f64::from(MIN_VOLUME))
        .aria_max_numeric_value(f64::from(MAX_VOLUME))
        .aria_numeric_value_step(1.0)
        .aria_numeric_value(f64::from(percent))
        .tab_stop(enabled)
        .track_focus(focus);

    if enabled {
        let press = {
            let bounds = Rc::clone(&bounds);
            let pressed = Rc::clone(&pressed);
            let focus = focus.clone();
            let dispatch = dispatch.clone();
            move |event: &MouseDownEvent, window: &mut Window, cx: &mut App| {
                focus.focus(window, cx);
                pressed.set(true);
                if let Some(bounds) = bounds.get() {
                    dispatch(
                        VolumeIntent::Volume(value_at(&bounds, event.position)),
                        Activation::Pointer,
                        window,
                        cx,
                    );
                }
            }
        };
        let drag = {
            let bounds = Rc::clone(&bounds);
            let pressed = Rc::clone(&pressed);
            let dispatch = dispatch.clone();
            move |event: &MouseMoveEvent, window: &mut Window, cx: &mut App| {
                if !pressed.get() || event.pressed_button != Some(MouseButton::Left) {
                    return;
                }
                if let Some(bounds) = bounds.get() {
                    dispatch(
                        VolumeIntent::Volume(value_at(&bounds, event.position)),
                        Activation::Pointer,
                        window,
                        cx,
                    );
                }
            }
        };
        let keys = {
            let dispatch = dispatch.clone();
            move |event: &KeyDownEvent, window: &mut Window, cx: &mut App| {
                if event.keystroke.modifiers.modified() {
                    return;
                }
                let step = match event.keystroke.key.as_str() {
                    "right" | "up" => 1,
                    "left" | "down" => -1,
                    _ => return,
                };
                let target = (percent + step).clamp(MIN_VOLUME, MAX_VOLUME);
                if target != percent {
                    dispatch(
                        VolumeIntent::Volume(target),
                        Activation::Keyboard,
                        window,
                        cx,
                    );
                }
            }
        };
        // Keep the focus node and accessibility actions mounted, but never
        // change gain from a click on an invisible track.
        element = element.on_key_down(keys).when(rail.show_track, |element| {
            element
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, press)
                .child(measure_slider(bounds, drag))
        });
        let increment = {
            let dispatch = dispatch.clone();
            move |_: Option<&gpui::accesskit::ActionData>, window: &mut Window, cx: &mut App| {
                let target = (percent + 1).clamp(MIN_VOLUME, MAX_VOLUME);
                if target != percent {
                    dispatch(
                        VolumeIntent::Volume(target),
                        Activation::Accessibility,
                        window,
                        cx,
                    );
                }
            }
        };
        let decrement = {
            let dispatch = dispatch.clone();
            move |_: Option<&gpui::accesskit::ActionData>, window: &mut Window, cx: &mut App| {
                let target = (percent - 1).clamp(MIN_VOLUME, MAX_VOLUME);
                if target != percent {
                    dispatch(
                        VolumeIntent::Volume(target),
                        Activation::Accessibility,
                        window,
                        cx,
                    );
                }
            }
        };
        element = element
            .on_a11y_action(AccessibleAction::Increment, increment)
            .on_a11y_action(AccessibleAction::Decrement, decrement);
    }

    element.when(rail.show_track, |element| {
        element.child(track).child(fill).child(handle)
    })
}

fn mute_label(muted: bool) -> &'static str {
    if muted { UNMUTE_LABEL } else { MUTE_LABEL }
}

pub(super) fn hint(muted: bool, percent: i32) -> SharedString {
    format!("{} · {SLIDER_LABEL}: {percent}%", mute_label(muted)).into()
}

/// Independent mute toggle.
fn mute_button(
    muted: bool,
    enabled: bool,
    button: f32,
    focus: &FocusHandle,
    dispatch: Dispatch,
) -> Stateful<Div> {
    let label = mute_label(muted);
    let icon = brume::icon(if muted { "volume-off" } else { "volume" });
    let tint = if enabled {
        brume::SECONDARY
    } else {
        brume::DISABLED_TEXT
    };
    let area: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));

    let mut element = div()
        .id(MUTE_ID)
        .accessibility_id(MUTE_ID)
        .relative()
        .debug_selector(|| MUTE_ID.to_owned())
        .size(px(button))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(brume::RADIUS_CONTROL))
        .border_2()
        .border_color(gpui::rgba(0x00000000))
        .role(Role::Button)
        .aria_label(label)
        .tab_stop(enabled)
        .track_focus(focus);

    if let Some(icon) = icon {
        element = element.child(glyph(icon, brume::RIBBON_ICON_SIZE, tint, area.clone()));
    }
    element = element.child(measure(area));

    if enabled {
        let activate = {
            let dispatch = dispatch.clone();
            move |event: &ClickEvent, window: &mut Window, cx: &mut App| {
                let source = match event {
                    ClickEvent::Keyboard(_) => Activation::Keyboard,
                    ClickEvent::Mouse(_) | ClickEvent::Touch(_) => Activation::Pointer,
                };
                dispatch(
                    VolumeIntent::ToggleMute { rendered: muted },
                    source,
                    window,
                    cx,
                );
            }
        };
        let accessibility = {
            let dispatch = dispatch.clone();
            move |_: Option<&gpui::accesskit::ActionData>, window: &mut Window, cx: &mut App| {
                dispatch(
                    VolumeIntent::ToggleMute { rendered: muted },
                    Activation::Accessibility,
                    window,
                    cx,
                );
            }
        };
        let press = {
            let focus = focus.clone();
            move |_: &MouseDownEvent, window: &mut Window, cx: &mut App| {
                focus.focus(window, cx);
            }
        };
        element = element
            .cursor_pointer()
            .hover(|style| style.bg(brume::CONTROL_HOVER))
            .active(|style| style.bg(brume::CONTROL_PRESSED))
            .focus_visible(|style| style.border_color(brume::ACCENT))
            .on_mouse_down(MouseButton::Left, press)
            .on_click(activate)
            .on_a11y_action(AccessibleAction::Click, accessibility);
    }
    element
}

/// One bundled SVG glyph painted at its stable asset path. Tint is secondary at
/// rest, foreground while the pointer is over the whole button (not
/// merely the 20 px glyph), and disabled text when the gain is not settable.
fn glyph(
    icon: brume::Icon,
    size: f32,
    rest: gpui::Rgba,
    area: Rc<Cell<Option<Bounds<Pixels>>>>,
) -> impl IntoElement {
    let path = SharedString::new_static(icon.path);
    canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            let hovered = area
                .get()
                .is_some_and(|area| area.contains(&window.mouse_position()));
            let tint = if hovered { brume::FOREGROUND } else { rest };
            let color: Hsla = tint.into();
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

/// The strip owns input over the full track and its gaps.
fn hit_area(regions: &HitRegions) -> impl IntoElement {
    let regions = regions.clone();
    canvas(move |bounds, _, _| regions.record(bounds), |_, _, _, _| {})
        .absolute()
        .inset_0()
}

fn measure(cell: Rc<Cell<Option<Bounds<Pixels>>>>) -> impl IntoElement {
    canvas(|_, _, _| (), move |bounds, (), _, _| cell.set(Some(bounds)))
        .absolute()
        .inset_0()
}

/// Measure the track on each frame and see window-wide motion while the
/// slider owns a left-button gesture, including beyond the track's edges.
fn measure_slider(
    cell: Rc<Cell<Option<Bounds<Pixels>>>>,
    drag: impl Fn(&MouseMoveEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            cell.set(Some(bounds));
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble {
                    drag(event, window, cx);
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

fn value_at(bounds: &Bounds<Pixels>, position: Point<Pixels>) -> i32 {
    let visual = f32::from(position.x - bounds.origin.x) / f32::from(bounds.size.width).max(1.);
    (visual * 100.0)
        .round()
        .clamp(MIN_VOLUME as f32, MAX_VOLUME as f32) as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Modifiers, ScrollSource, point, size};

    fn event(delta: ScrollDelta) -> ScrollEvent {
        ScrollEvent {
            position: point(px(0.), px(0.)),
            delta,
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        }
    }

    fn lines(x: f32, y: f32) -> ScrollEvent {
        event(ScrollDelta::Lines(point(x, y)))
    }

    fn logged(
        accumulator: &mut WheelAccumulator,
        event: &ScrollEvent,
        volume: i32,
    ) -> WheelOutcome {
        accumulator.apply(event, true, volume)
    }

    #[test]
    fn gpui_host_volume_drag_survives_new_frame_and_cancels_on_reset() {
        let mut volume = VolumeState::default();
        let pressed_frame = volume.drag_handle();
        pressed_frame.set(true);

        let redrawn_frame = volume.drag_handle();
        assert!(redrawn_frame.get(), "a redraw must not end the gesture");

        volume.reset();
        assert!(!redrawn_frame.get(), "the next frame sees the cancellation");
        assert!(
            !pressed_frame.get(),
            "old handlers also see the cancellation"
        );
    }

    #[test]
    fn gpui_host_volume_wheel_one_detent_steps_five_points() {
        let mut wheel = WheelAccumulator::default();
        assert_eq!(
            logged(&mut wheel, &lines(0.0, 3.0), 50),
            WheelOutcome::Set(55)
        );
        assert_eq!(
            logged(&mut wheel, &lines(0.0, 3.0), 55),
            WheelOutcome::Set(60)
        );
        // Negative lines scroll down and are not sign-flipped again.
        assert_eq!(
            logged(&mut wheel, &lines(0.0, -3.0), 60),
            WheelOutcome::Set(55)
        );
        // Multiple detents in one event stay proportional.
        assert_eq!(
            logged(&mut wheel, &lines(0.0, 9.0), 55),
            WheelOutcome::Set(70)
        );
    }

    #[test]
    fn gpui_host_volume_wheel_consumes_only_whole_notches() {
        let mut wheel = WheelAccumulator::default();
        // Six smooth 0.5-line events make one 3-line detent; the rest is retained.
        for _ in 0..5 {
            assert_eq!(
                logged(&mut wheel, &lines(0.0, 0.5), 40),
                WheelOutcome::Consumed
            );
        }
        assert_eq!(
            logged(&mut wheel, &lines(0.0, 0.5), 40),
            WheelOutcome::Set(45)
        );
        // Fractional valuators are not scaled by device pixel ratio or the rail
        // size: the next 0.5 lines is only a third of a notch.
        assert_eq!(
            logged(&mut wheel, &lines(0.0, 0.5), 45),
            WheelOutcome::Consumed
        );
    }

    #[test]
    fn gpui_host_volume_wheel_ignores_pixels_and_horizontal_only() {
        let mut wheel = WheelAccumulator::default();
        assert_eq!(
            logged(&mut wheel, &lines(0.0, 2.0), 50),
            WheelOutcome::Consumed
        );
        assert_eq!(
            logged(
                &mut wheel,
                &event(ScrollDelta::Pixels(point(px(0.), px(-30.)))),
                50
            ),
            WheelOutcome::Ignore
        );
        assert_eq!(
            logged(&mut wheel, &lines(4.0, 0.0), 50),
            WheelOutcome::Ignore
        );
        // Neither ignored event cleared the legitimate remainder.
        assert_eq!(
            logged(&mut wheel, &lines(0.0, 1.0), 50),
            WheelOutcome::Set(55)
        );
    }

    #[test]
    fn gpui_host_volume_wheel_saturates_and_clears_outward_remainder() {
        let mut wheel = WheelAccumulator::default();
        assert_eq!(
            logged(&mut wheel, &lines(0.0, 3.0), 98),
            WheelOutcome::Set(100)
        );
        // Remainder was cleared at the outward boundary: 1 line is a third.
        assert_eq!(
            logged(&mut wheel, &lines(0.0, 1.0), 100),
            WheelOutcome::Consumed
        );
        assert_eq!(
            logged(&mut wheel, &lines(0.0, 2.0), 100),
            WheelOutcome::Consumed
        );
        assert_eq!(
            logged(&mut wheel, &lines(0.0, 2.0), 0),
            WheelOutcome::Consumed
        );
        assert_eq!(
            logged(&mut wheel, &lines(0.0, 1.0), 0),
            WheelOutcome::Set(5)
        );
        assert_eq!(
            logged(&mut wheel, &lines(0.0, -2.0), 5),
            WheelOutcome::Consumed
        );
        assert_eq!(
            logged(&mut wheel, &lines(0.0, -2.0), 5),
            WheelOutcome::Set(0)
        );
        // The outward boundary cleared the negative remainder as well.
        assert_eq!(
            logged(&mut wheel, &lines(0.0, -2.0), 0),
            WheelOutcome::Consumed
        );
    }

    #[test]
    fn gpui_host_volume_wheel_ignores_ineligible_and_modified_events() {
        let mut wheel = WheelAccumulator::default();
        assert_eq!(
            wheel.apply(&lines(0.0, 2.0), false, 50),
            WheelOutcome::Ignore
        );
        assert_eq!(
            wheel.apply(&lines(0.0, 1.0), true, 50),
            WheelOutcome::Consumed
        );
        assert_eq!(
            wheel.apply(&lines(0.0, 2.0), true, 50),
            WheelOutcome::Set(55)
        );

        let mut modified = event(ScrollDelta::Lines(point(0.0, 3.0)));
        modified.modifiers.shift = true;
        assert_eq!(wheel.apply(&modified, true, 55), WheelOutcome::Ignore);
        // The refused event cleared the remainder instead of resuming it.
        assert_eq!(
            wheel.apply(&lines(0.0, 1.0), true, 55),
            WheelOutcome::Consumed
        );
    }

    #[test]
    fn gpui_host_volume_wheel_gesture_boundaries_reset_remainder() {
        let mut wheel = WheelAccumulator::default();
        assert_eq!(
            wheel.apply(&lines(0.0, 2.0), true, 50),
            WheelOutcome::Consumed
        );
        let mut started = lines(0.0, 2.0);
        started.touch_phase = TouchPhase::Started;
        assert_eq!(wheel.apply(&started, true, 50), WheelOutcome::Consumed);
        // Started dropped the earlier remainder; 1 line completes the two lines
        // accumulated by the Started event itself.
        assert_eq!(
            wheel.apply(&lines(0.0, 1.0), true, 50),
            WheelOutcome::Set(55)
        );
        let mut ended = lines(0.0, 1.0);
        ended.touch_phase = TouchPhase::Ended;
        assert_eq!(wheel.apply(&ended, true, 55), WheelOutcome::Consumed);
        // Ended discarded the remainder after the event it terminated.
        assert_eq!(
            wheel.apply(&lines(0.0, 1.0), true, 55),
            WheelOutcome::Consumed
        );
    }

    #[test]
    fn gpui_host_volume_reset_clears_drag_and_partial_wheel_input() {
        let mut volume = VolumeState::default();
        volume.drag_handle().set(true);
        assert_eq!(
            volume.wheel.apply(&lines(0., 1.), true, 50),
            WheelOutcome::Consumed
        );
        volume.reset();
        assert!(!volume.drag_handle().get());
        assert_eq!(
            volume.wheel.apply(&lines(0., 2.), true, 50),
            WheelOutcome::Consumed
        );
    }

    #[test]
    fn gpui_host_volume_slider_maps_horizontal_position_to_integer_percent() {
        for width in [44., 70., 152.] {
            let bounds = Bounds {
                origin: point(px(10.), px(20.)),
                size: size(px(width), px(30.)),
            };
            for (offset, expected) in [
                (-50., 0),
                (0., 0),
                (width / 2., 50),
                (width, 100),
                (width + 50., 100),
            ] {
                assert_eq!(
                    value_at(&bounds, point(px(10. + offset), px(40.))),
                    expected
                );
            }
        }
    }
}
