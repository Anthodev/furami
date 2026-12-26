//! Intervalle capture bar and the
//! immediate selector surfaces.
//!
//! The ribbon shows the confirmed live selection; every selection is applied
//! immediately through the checked `RuntimeCoordinator` intents, so nothing
//! here keeps a pending draft. The host (`gpui.rs` and `companion_view.rs`)
//! owns native geometry, input shape, focus transfers and lifetime; this
//! module renders GPUI chrome only, reports the committed selector-panel
//! rectangle for the X input region, and never invents a second navigation or
//! media policy.
//!
//! Identity rules:
//!
//! - Row callbacks bind the opaque row key and the revisions *as rendered*; a
//!   valid stale pair still reaches the runtime guard, which refuses it.
//! - Only the wire-facing decimal tokens are parsed here
//!   (`selectionRevision`, `catalog.revision`, `output.revision`); malformed
//!   values dispatch nothing.
//! - The exact `N` or `N/D` framerate stays unrounded; the only decimal
//!   conversion is the human FPS label, which never feeds a dispatch.
//!
//! Module boundary: everything dispatched from an input event runs through
//! [`HostState`] (the same guarded pattern as `HostState::action()` /
//! `activate()`), because input closures here cannot reach `CompanionView`'s
//! private fields. [`TopChrome`] carries paint-time state and the selector's
//! transient editor buffers.
//!
//! Host integration surface: [`paint`] renders the capture-mode chrome,
//! [`chrome_targets`] feeds the companion's Tab chain, and the companion
//! measures the panel during the same paint.

use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    AnyElement, App, Bounds, Context, Div, Entity, FocusHandle, Pixels, Role, ScrollHandle,
    SharedString, Size, Stateful, Subscription, Toggled, TransformationMatrix, WeakEntity, Window,
    canvas, div, point, prelude::*, px,
};

use crate::media::frame_generation::FrameGenerationStatus;
use crate::ui::projection::{Selection, Size as ProjectedSize, Snapshot};

use super::{
    HostState, PendingFullscreen, brume,
    capture_context::capture_incident,
    chrome::Popup,
    companion_view::{CompanionView, PanelBounds, measure_panel},
    controls::{self, Activate, Activation, HitRegions, rate_fps, with_activation},
    frame_generation,
    intervalle_layout::BAR_HEIGHT,
    text_field::TextField,
};

/// Popup invoker keys for the top-region selectors.
pub(super) const SOURCE_ID: &str = "source";
/// Popup invoker key of the audio output selector.
pub(super) const OUTPUT_ID: &str = "output";
/// Popup invoker key of the resolution selector.
pub(super) const SIZE_ID: &str = "size";
/// Popup invoker key of the framerate selector.
pub(super) const RATE_ID: &str = "rate";

/// Catalog refresh cadence while a source/size/rate popup is open.
const REFRESH_INTERVAL: Duration = Duration::from_secs(2);
const RIBBON_ICON: f32 = 18.;
const FRAME_GENERATION_LOCK_SIZE: f32 = 9.;
const PICKER_TITLE_INSET: f32 = 16.;

/// Which selector surface a popup invoker names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SelectorKind {
    Source,
    Output,
    Size,
    Rate,
}

impl SelectorKind {
    /// The popup invoker key that opens this surface.
    pub(super) fn invoker(self) -> &'static str {
        match self {
            Self::Source => SOURCE_ID,
            Self::Output => OUTPUT_ID,
            Self::Size => SIZE_ID,
            Self::Rate => RATE_ID,
        }
    }

    /// The surface named by a popup invoker, or `None` for any other popup
    /// (the Options surface, menu and dialog popups).
    pub(super) fn from_invoker(invoker: &'static str) -> Option<Self> {
        match invoker {
            SOURCE_ID => Some(Self::Source),
            OUTPUT_ID => Some(Self::Output),
            SIZE_ID => Some(Self::Size),
            RATE_ID => Some(Self::Rate),
            _ => None,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Source => "Capture source",
            Self::Output => "Playback output",
            Self::Size => "Resolution",
            Self::Rate => "Framerate",
        }
    }
}

/// Element id of the ribbon's frame-generation toggle.
const FRAME_GENERATION_ID: &str = "ribbon-frame-generation";
/// The toggle's painted value; its on/off state is in the cell's styling and
/// accessible name.
const FRAME_GENERATION_VALUE: &str = "2×";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RibbonControl {
    Picker(SelectorKind),
    FrameGeneration,
    Window,
}

// Widths and values follow RibbonControl::ALL. Play and the volume,
// statistics and settings tools are not indexed cells.
const RIBBON_CELLS: usize = RibbonControl::ALL.len();
const SOURCE_CELL: usize = 0;
const OUTPUT_CELL: usize = 4;
const WINDOW_CELL: usize = 5;

impl RibbonControl {
    const ALL: [Self; 6] = [
        Self::Picker(SelectorKind::Source),
        Self::Picker(SelectorKind::Size),
        Self::Picker(SelectorKind::Rate),
        Self::FrameGeneration,
        Self::Picker(SelectorKind::Output),
        Self::Window,
    ];

    fn selector(self) -> Option<SelectorKind> {
        match self {
            Self::Picker(kind) => Some(kind),
            Self::FrameGeneration | Self::Window => None,
        }
    }

    fn presentation(self, fullscreen: bool) -> (&'static str, &'static str, &'static str) {
        use SelectorKind::{Output, Rate, Size, Source};
        let (id, icon) = match self {
            Self::Picker(Source) => ("ribbon-source", "intervalle-source"),
            Self::Picker(Output) => ("ribbon-output", "headphones"),
            Self::Picker(Size) => ("ribbon-resolution", "device-desktop"),
            Self::Picker(Rate) => ("ribbon-rate", "activity"),
            Self::FrameGeneration => (FRAME_GENERATION_ID, "intervalle-frames"),
            Self::Window => (
                "ribbon-fullscreen",
                if fullscreen { "minimize" } else { "maximize" },
            ),
        };
        let title = match self {
            Self::Picker(kind) => kind.title(),
            Self::FrameGeneration => frame_generation::SWITCH_LABEL,
            Self::Window if fullscreen => "Exit full screen",
            Self::Window => "Enter full screen",
        };
        (id, icon, title)
    }

    fn focus(self, top: &TopChrome) -> &FocusHandle {
        match self {
            Self::Picker(SelectorKind::Source) => &top.source,
            Self::Picker(SelectorKind::Output) => &top.audio,
            Self::Picker(SelectorKind::Size) => &top.resolution,
            Self::Picker(SelectorKind::Rate) => &top.rate,
            Self::FrameGeneration => &top.frame_generation,
            Self::Window => &top.fullscreen,
        }
    }
}

/// Keep the requested state visible even when the projection temporarily
/// disables the control during a reopen. A lock marks the disabled state.
fn frame_generation_badge(
    checked: bool,
    enabled: bool,
    effective: FrameGenerationStatus,
) -> (&'static str, bool) {
    let status = match (checked, effective) {
        (false, _) => "Off",
        (true, FrameGenerationStatus::Generating) => "On",
        (true, _) => "Pending",
    };
    (status, !enabled)
}

/// One entry of the companion's chrome Tab chain, with the scroll reveal that
/// keeps keyboard focus visible.
#[derive(Clone, Debug)]
pub(super) struct FocusTarget {
    pub(super) handle: FocusHandle,
    outer: Option<(ScrollHandle, usize)>,
    reveal: Option<FocusReveal>,
}

#[derive(Clone, Debug)]
enum FocusReveal {
    Item(ScrollHandle, usize),
    Control(ScrollHandle, PanelBounds),
}

impl FocusTarget {
    pub(super) fn plain(handle: &FocusHandle) -> Self {
        Self {
            handle: handle.clone(),
            outer: None,
            reveal: None,
        }
    }

    pub(super) fn scroll_item(handle: &FocusHandle, scroll: &ScrollHandle, index: usize) -> Self {
        Self {
            reveal: Some(FocusReveal::Item(scroll.clone(), index)),
            ..Self::plain(handle)
        }
    }

    fn within(mut self, scroll: &ScrollHandle, index: usize) -> Self {
        self.outer = Some((scroll.clone(), index));
        self
    }

    pub(super) fn scroll_control(
        handle: &FocusHandle,
        scroll: &ScrollHandle,
        bounds: &PanelBounds,
    ) -> Self {
        Self {
            reveal: Some(FocusReveal::Control(scroll.clone(), Rc::clone(bounds))),
            ..Self::plain(handle)
        }
    }
}

/// Nudge the owning scroll view so the focused target is fully visible.
pub(super) fn apply_reveal(target: &FocusTarget) {
    if let Some((scroll, index)) = &target.outer {
        scroll.scroll_to_item(*index);
    }
    match &target.reveal {
        Some(FocusReveal::Item(scroll, index)) => scroll.scroll_to_item(*index),
        Some(FocusReveal::Control(scroll, bounds)) => {
            if let Some(bounds) = bounds.get() {
                let viewport = scroll.bounds();
                // The measurement canvas is inside the control's border.
                let top = viewport.top() + px(2.);
                let bottom = viewport.bottom() - px(2.);
                let delta = if bounds.top() < top {
                    top - bounds.top()
                } else {
                    (bottom - bounds.bottom()).min(px(0.))
                };
                if delta != px(0.) {
                    let offset = scroll.offset();
                    scroll.set_offset(point(offset.x, offset.y + delta));
                }
            }
        }
        None => {}
    }
}

/// The runtime dispatch a rendered row performs. Every field is bound to the
/// frame that rendered the row: a valid stale pair still reaches the runtime
/// guard, which refuses it; nothing is re-resolved against newer state.
#[derive(Clone, Debug)]
struct RowAction {
    kind: SelectorKind,
    popup: Popup,
    selection_revision: String,
    catalog_revision: String,
    row: String,
    output_revision: Option<u64>,
}

/// Lexical decimal token check, mirroring the producer's `decimal` contract
/// (`crate::ui::catalog::decimal`): `0` or a non-zero-leading digit string,
/// parsed into `u64` without float conversion.
fn decimal_token(value: &str) -> Option<u64> {
    if value.is_empty()
        || !value.bytes().all(|byte| byte.is_ascii_digit())
        || (value.len() > 1 && value.starts_with('0'))
    {
        None
    } else {
        value.parse().ok()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BarMode {
    Minimal,
    Compact,
    Extended,
}

/// The slider keeps its place even when hidden. The same geometry positions
/// the controls, the hover hints and the popup anchors.
pub(super) struct BarLayout {
    mode: BarMode,
    margin: f32,
    pub(super) gap: f32,
    pub(super) button: f32,
    pub(super) slider: f32,
    pub(super) settings: f32,
    identity: f32,
    width: f32,
    cells: [f32; RIBBON_CELLS],
}

impl BarLayout {
    // All lengths, including the viewport width, are logical pixels.
    const COMPACT_MIN: f32 = 1000.;
    const EXTENDED_MIN: f32 = 1440.;

    pub(super) fn new(width: f32) -> Self {
        if width < Self::COMPACT_MIN {
            // The minima exactly fill 480 px (LED on the logo's corner).
            // Interpolate to the preferred targets at 700, rounding down to
            // stay within budget. Further space separates the two groups.
            const MIN_WIDTH: f32 = 480.;
            const PREFERRED_WIDTH: f32 = 700.;
            let scale = ((width - MIN_WIDTH) / (PREFERRED_WIDTH - MIN_WIDTH)).clamp(0., 1.);
            let grow = |min: f32, preferred: f32| min + (scale * (preferred - min)).floor();
            let button = grow(32., 36.);
            return Self {
                mode: BarMode::Minimal,
                width,
                margin: grow(4., 8.),
                gap: grow(2., 6.),
                button,
                slider: grow(44., 80.),
                settings: button,
                identity: grow(32., 46.),
                cells: [
                    button,
                    grow(54., 88.),
                    grow(44., 76.),
                    grow(52., 64.),
                    button,
                    button,
                ],
            };
        }

        let extended = width >= Self::EXTENDED_MIN;
        let mut layout = Self {
            mode: if extended {
                BarMode::Extended
            } else {
                BarMode::Compact
            },
            width,
            margin: if extended { 12. } else { 8. },
            gap: if extended { 7. } else { 4. },
            button: 36.,
            slider: if extended {
                (width * 0.08).floor().min(152.)
            } else {
                (width * 0.07).floor().min(96.)
            },
            settings: if extended { 102. } else { 36. },
            identity: if extended { 184. } else { 108. },
            cells: if extended {
                [0., 144., 134., 122., 0., 36.]
            } else {
                [0., 92., 108., 116., 0., 36.]
            },
        };
        // used() already counts one ordinary gap. Keep extra breathing
        // room before Play, then give Source 60% of the device-name budget
        // (enough for ShadowCast 3 at 1000). Output may use the remainder.
        let group_space = if extended { 32. } else { 12. };
        let names = width - layout.used() - group_space;
        layout.cells[SOURCE_CELL] = (names * 0.6)
            .floor()
            .min(if extended { 246. } else { 192. });
        layout.cells[OUTPUT_CELL] =
            (names - layout.cells[SOURCE_CELL]).min(if extended { 260. } else { 160. });
        layout
    }

    fn fit_names(&mut self, window: &Window, values: &[SharedString; RIBBON_CELLS]) {
        if self.minimal() {
            return;
        }
        // Icon, chevron, two gaps, padding, borders and 8 px of slack.
        const NAME_CHROME: f32 = 64.;
        for index in [SOURCE_CELL, OUTPUT_CELL] {
            let measured = text_width(window, &values[index], 13.) + NAME_CHROME;
            self.cells[index] = self.cells[index].min(measured);
        }
    }

    pub(super) fn minimal(&self) -> bool {
        self.mode == BarMode::Minimal
    }

    pub(super) fn extended(&self) -> bool {
        self.mode == BarMode::Extended
    }

    fn label(&self, control: RibbonControl, full: &SharedString) -> SharedString {
        match control {
            RibbonControl::Picker(SelectorKind::Size) if !self.extended() => compact_size(full),
            RibbonControl::Picker(SelectorKind::Rate) if self.minimal() => full
                .strip_suffix(" FPS")
                .map_or_else(|| full.clone(), Into::into),
            _ => full.clone(),
        }
    }

    fn volume(&self) -> f32 {
        self.button + self.gap + self.slider + if self.extended() { 42. + self.gap } else { 0. }
    }

    fn used(&self) -> f32 {
        // Identity, six picker/window cells, play, volume, stats and settings.
        2. * self.margin
            + self.identity
            + self.cells.iter().sum::<f32>()
            + 2. * self.button
            + self.volume()
            + self.settings
            + 10. * self.gap
    }

    fn volume_left(&self) -> f32 {
        self.width - self.margin - self.settings - 2. * self.button - 3. * self.gap - self.volume()
    }

    fn tool_left(&self, id: &str) -> f32 {
        match id {
            "bar-play" => self.cell_left(OUTPUT_CELL) - self.gap - self.button,
            "bar-stats" => self.volume_left() + self.volume() + self.gap,
            "optionsTrigger" => self.cell_left(WINDOW_CELL) - self.gap - self.settings,
            _ => self.volume_left(),
        }
    }

    fn cell_left(&self, index: usize) -> f32 {
        match index {
            OUTPUT_CELL => self.volume_left() - self.gap - self.cells[OUTPUT_CELL],
            WINDOW_CELL => self.width - self.margin - self.button,
            _ => {
                self.margin
                    + self.identity
                    + self.cells[..index].iter().sum::<f32>()
                    + (index + 1) as f32 * self.gap
            }
        }
    }

    fn picker(&self, kind: SelectorKind, viewport: Size<Pixels>) -> Bounds<Pixels> {
        let margin = brume::WINDOW_MARGIN;
        let width = brume::POPUP_MAX_WIDTH.min((f32::from(viewport.width) - 2. * margin).max(1.));
        let index = RibbonControl::ALL
            .iter()
            .position(|c| c.selector() == Some(kind))
            .unwrap_or_default();
        Bounds::new(
            point(
                px(clamp_to_window(
                    self.cell_left(index),
                    width,
                    f32::from(viewport.width),
                )),
                px(margin),
            ),
            gpui::size(
                px(width),
                (viewport.height - px(BAR_HEIGHT + brume::GAP + margin)).max(px(1.)),
            ),
        )
    }
}

pub(super) struct BarTools {
    pub(super) hovered: Option<&'static str>,
    pub(super) hint: Option<(&'static str, SharedString)>,
    pub(super) play: AnyElement,
    pub(super) volume: AnyElement,
    pub(super) stats: AnyElement,
    pub(super) settings: AnyElement,
}

fn clamp_to_window(left: f32, width: f32, viewport_width: f32) -> f32 {
    let margin = brume::WINDOW_MARGIN;
    left.min(viewport_width - margin - width).max(margin)
}

fn accepts_chrome(state: &HostState) -> bool {
    state.accepts_input() && state.view.close_dialog.is_empty() && state.overlay_opacity > 0.
}

/// The gate every ribbon control dispatches through: chrome input accepted
/// and no popup covering the ribbon.
pub(super) fn ribbon_accepts(state: &HostState) -> bool {
    accepts_chrome(state)
        && state.chrome.bar_available()
        && state.decision_view().identity().is_none()
}

// ── HostState extension (guarded dispatch, the action()/activate() pattern) ─

impl HostState {
    /// Begin one selector epoch. Opening Source/Size/Rate also refreshes the
    /// catalog immediately and arms the two-second deadline.
    pub(super) fn open_top_selector(&mut self, kind: SelectorKind) -> bool {
        if !ribbon_accepts(self) || self.view.snapshot.is_none() {
            return false;
        }
        let now = Instant::now();
        self.volume.reset();
        self.chrome.open_selector(kind.invoker(), now);
        self.settings_refresh_due = None;
        if kind != SelectorKind::Output {
            dispatch_refresh(self);
            self.top_refresh_due = Some(now + REFRESH_INTERVAL);
        }
        true
    }

    /// Cancel the deadline when Escape or an outside press dismisses a popup.
    pub(super) fn stop_top_refresh(&mut self) {
        self.top_refresh_due = None;
    }

    /// Dispatch one catalog refresh when the two-second schedule is due and a
    /// source/size/rate popup is still open and available.
    pub(super) fn top_refresh_tick(&mut self) {
        let Some(due) = self.top_refresh_due else {
            return;
        };
        let now = Instant::now();
        if now < due {
            return;
        }
        let open = self
            .chrome
            .popup()
            .and_then(|popup| SelectorKind::from_invoker(popup.invoker));
        if matches!(open, None | Some(SelectorKind::Output)) {
            self.top_refresh_due = None;
            return;
        }
        if !accepts_chrome(self) {
            return;
        }
        dispatch_refresh(self);
        self.top_refresh_due = Some(now + REFRESH_INTERVAL);
    }

    /// Fullscreen request from a pointer or keyboard control activation: the
    /// same confirmed native path as F11, without the F11 physical-key latch
    /// that only a real F11 key release clears. May be hoisted into `gpui.rs`.
    pub(super) fn request_fullscreen_from_control(&mut self) -> bool {
        if !self.accepts_input() || !self.fullscreen_restored || self.fullscreen_pending.is_some() {
            return false;
        }
        self.fullscreen_pending = Some(PendingFullscreen::new(
            !self.native_fullscreen,
            true,
            Instant::now(),
        ));
        self.fullscreen_intent = true;
        true
    }
}

/// Dispatch one catalog refresh. Only the closing state is guarded here; the
/// button adds its own busy gate.
fn dispatch_refresh(state: &mut HostState) {
    let update = state.runtime.refresh_catalogs();
    state.consume(update);
}

/// Dispatch one rendered row through the checked runtime intents, guarding on
/// the rendered popup identity. This is the `HostState::action()`/`activate()`
/// pattern: verify the surface still shows what was clicked, then hand the
/// opaque payload to the runtime and consume the projection.
fn dispatch_row(state: &mut HostState, action: &RowAction) -> bool {
    if state.chrome.popup() != Some(action.popup) || !accepts_chrome(state) {
        return false;
    }
    let update = match action.kind {
        SelectorKind::Source => {
            if decimal_token(&action.selection_revision).is_none()
                || decimal_token(&action.catalog_revision).is_none()
            {
                return false;
            }
            state.runtime.select_capture(
                &action.selection_revision,
                &action.catalog_revision,
                &action.row,
            )
        }
        SelectorKind::Size => {
            if decimal_token(&action.selection_revision).is_none()
                || decimal_token(&action.catalog_revision).is_none()
            {
                return false;
            }
            state.runtime.select_size(
                &action.selection_revision,
                &action.catalog_revision,
                &action.row,
            )
        }
        SelectorKind::Rate => {
            if decimal_token(&action.selection_revision).is_none()
                || decimal_token(&action.catalog_revision).is_none()
            {
                return false;
            }
            state.runtime.select_rate(
                &action.selection_revision,
                &action.catalog_revision,
                &action.row,
            )
        }
        SelectorKind::Output => {
            let Some(revision) = action.output_revision else {
                return false;
            };
            // SubmitStatus intents poll and consume so projected refusals
            // render.
            let status = state.runtime.select_output(&action.row, revision);
            let update = state.runtime.poll();
            state.consume(update);
            return status == crate::app::ports::SubmitStatus::Accepted;
        }
    };
    state.consume(update);
    selection_accepted(state)
}

fn selection_accepted(state: &HostState) -> bool {
    state
        .view
        .snapshot
        .as_ref()
        .is_some_and(|snapshot| snapshot.intent_error.is_none())
}

// ── Activation closures ─────────────────────────────────────────────────────
// Every closure checks its rendered surface before dispatch or focus changes.

fn ribbon_activate(
    state: Rc<RefCell<HostState>>,
    view: WeakEntity<CompanionView>,
    kind: Option<SelectorKind>,
) -> Activate {
    Rc::new(move |source, window, cx| {
        let changed = {
            let mut state = state.borrow_mut();
            if !ribbon_accepts(&state) {
                return;
            }
            let changed = match kind {
                Some(kind) => state.open_top_selector(kind),
                None => state.request_fullscreen_from_control(),
            };
            if changed {
                state.focus_intent |= source == Activation::Accessibility;
            }
            changed
        };
        if changed && let Some(view) = view.upgrade() {
            view.update(cx, |view, cx| {
                if kind.is_some() {
                    view.focus_selector(source == Activation::Keyboard, window, cx);
                }
                cx.notify();
            });
        }
    })
}

fn row_activation(
    state: Rc<RefCell<HostState>>,
    view: WeakEntity<CompanionView>,
    action: RowAction,
) -> Activate {
    Rc::new(move |source, window, cx| {
        let _ = view.update(cx, |view, cx| {
            view.finish_mode_editor_for_popup(action.popup, cx);
            let accepted = dispatch_row(&mut state.borrow_mut(), &action);
            if accepted {
                state.borrow_mut().focus_intent |= source == Activation::Accessibility;
                view.dismiss_popup(action.popup, window, cx);
            }
            cx.notify();
        });
    })
}

fn refresh_activation(
    state: Rc<RefCell<HostState>>,
    view: WeakEntity<CompanionView>,
    popup: Popup,
) -> Activate {
    Rc::new(move |source, _window, cx| {
        {
            let mut state = state.borrow_mut();
            if state.chrome.popup() != Some(popup)
                || !accepts_chrome(&state)
                || !state
                    .view
                    .snapshot
                    .as_deref()
                    .is_some_and(|snapshot| !snapshot.catalog.busy && !snapshot.closing)
            {
                return;
            }
            state.focus_intent |= source == Activation::Accessibility;
            dispatch_refresh(&mut state);
        }
        let _ = view.update(cx, |_, cx| cx.notify());
    })
}

// ── Top chrome paint-time state ─────────────────────────────────────────────

/// Top-chrome presentation state owned by `CompanionView`. Holds the fixed
/// ribbon focus handles, the rendered rows' focus handles and the popup
/// surface scroll handles. Everything mutable from an input event lives on
/// [`HostState`] instead, because input closures cannot reach this struct.
pub(super) struct TopChrome {
    logo: Arc<gpui::Image>,
    source: FocusHandle,
    pub(super) audio: FocusHandle,
    resolution: FocusHandle,
    rate: FocusHandle,
    frame_generation: FocusHandle,
    pub(super) fullscreen: FocusHandle,
    popup_root: FocusHandle,
    refresh: FocusHandle,
    /// Focus handles of rendered rows, keyed by their stable element id, so a
    /// catalog refresh that keeps a row keeps its focus node.
    row_handles: RefCell<HashMap<String, FocusHandle>>,
    panel_scroll: ScrollHandle,
    list_scroll: ScrollHandle,
    editor: Option<ModeEditor>,
}

impl TopChrome {
    pub(super) fn new(cx: &mut Context<CompanionView>) -> Self {
        Self {
            logo: Arc::new(gpui::Image::from_bytes(
                gpui::ImageFormat::Svg,
                include_bytes!("../../../assets/icons/furami-intervalle.svg").to_vec(),
            )),
            source: cx.focus_handle(),
            audio: cx.focus_handle(),
            resolution: cx.focus_handle(),
            rate: cx.focus_handle(),
            frame_generation: cx.focus_handle(),
            fullscreen: cx.focus_handle(),
            popup_root: cx.focus_handle(),
            refresh: cx.focus_handle(),
            row_handles: RefCell::default(),
            panel_scroll: ScrollHandle::new(),
            list_scroll: ScrollHandle::new(),
            editor: None,
        }
    }

    pub(super) fn focused_editor(&self, window: &Window, cx: &App) -> Option<&FocusHandle> {
        self.editor
            .as_ref()
            .filter(|editor| {
                editor.enabled
                    && !editor.group.is_focused(window)
                    && editor.group.contains_focused(window, cx)
            })
            .map(|editor| &editor.group)
    }

    #[cfg(all(test, feature = "gpui-tests"))]
    pub(super) fn first_mode_field(&self) -> Option<&Entity<TextField>> {
        self.editor.as_ref().map(|editor| &editor.first)
    }

    pub(super) fn editor_for_popup(&self, popup: Popup) -> Option<&FocusHandle> {
        self.editor
            .as_ref()
            .filter(|editor| editor.popup == popup)
            .map(|editor| &editor.group)
    }

    pub(super) fn editor_has_field(&self, target: &FocusHandle, cx: &App) -> bool {
        self.editor.as_ref().is_some_and(|editor| {
            std::iter::once(&editor.first)
                .chain(editor.second.iter())
                .any(|field| field.read(cx).handle() == *target)
        })
    }

    pub(super) fn finish_editor(
        &self,
        state: &mut HostState,
        expected: &FocusHandle,
        cx: &mut App,
    ) -> bool {
        self.editor
            .as_ref()
            .is_some_and(|editor| editor.group == *expected && editor.finish(state, cx))
    }
}

#[derive(PartialEq)]
enum ProjectedMode {
    Size(Option<ProjectedSize>),
    Rate(Option<String>),
}

struct ModeEditor {
    popup: Popup,
    source: String,
    format_policy: &'static str,
    manual_format: String,
    // Interval descriptors depend on the selected size, but size descriptors
    // do not depend on the rate.
    interval_size: Option<ProjectedSize>,
    projected: ProjectedMode,
    revisions: (String, String),
    enabled: bool,
    group: FocusHandle,
    first: Entity<TextField>,
    second: Option<Entity<TextField>>,
    _blur: Subscription,
}

impl ModeEditor {
    fn values(projected: &ProjectedMode) -> (String, Option<String>) {
        match projected {
            ProjectedMode::Size(size) => (
                size.map_or_else(String::new, |size| size.width.to_string()),
                Some(size.map_or_else(String::new, |size| size.height.to_string())),
            ),
            ProjectedMode::Rate(rate) => (rate.clone().unwrap_or_default(), None),
        }
    }

    fn new(
        popup: Popup,
        selection: Option<&Selection>,
        size_mode: bool,
        window: &mut Window,
        cx: &mut Context<CompanionView>,
    ) -> Self {
        let group = cx.focus_handle();
        let observed = group.clone();
        let blur = cx.on_focus_out(&group, window, move |view, _, _, cx| {
            view.finish_mode_editor(&observed, cx);
        });
        let projected = Self::projected(selection, size_mode);
        let (first, second) = Self::values(&projected);
        let first = cx.new(|cx| {
            TextField::new(
                if size_mode {
                    "Width in pixels"
                } else {
                    "Exact framerate: an integer or N/D"
                },
                first,
                cx,
            )
        });
        let second =
            second.map(|height| cx.new(|cx| TextField::new("Height in pixels", height, cx)));
        Self {
            popup,
            source: selection.map_or_else(String::new, |s| s.source_key.clone()),
            format_policy: selection.map_or("", |s| s.format_policy),
            manual_format: selection.map_or_else(String::new, |s| s.manual_format_key.clone()),
            interval_size: Self::interval_size(selection, size_mode),
            projected,
            revisions: (String::new(), String::new()),
            enabled: true,
            group,
            first,
            second,
            _blur: blur,
        }
    }

    fn interval_size(selection: Option<&Selection>, size_mode: bool) -> Option<ProjectedSize> {
        selection.filter(|_| !size_mode).and_then(|s| s.size)
    }

    fn projected(selection: Option<&Selection>, size_mode: bool) -> ProjectedMode {
        if size_mode {
            ProjectedMode::Size(selection.and_then(|s| s.size))
        } else {
            ProjectedMode::Rate(
                selection
                    .and_then(|s| s.rate.as_ref())
                    .map(|r| r.text.clone()),
            )
        }
    }

    fn paint(
        slot: &mut Option<Self>,
        popup: Popup,
        snapshot: &Snapshot,
        size_mode: bool,
        window: &mut Window,
        cx: &mut Context<CompanionView>,
    ) -> Stateful<Div> {
        let selection = snapshot.selection.as_ref();
        if slot.as_ref().is_some_and(|editor| {
            editor.popup != popup
                || editor.source != selection.map_or("", |s| s.source_key.as_str())
                || editor.format_policy != selection.map_or("", |s| s.format_policy)
                || editor.manual_format != selection.map_or("", |s| s.manual_format_key.as_str())
                || editor.interval_size != Self::interval_size(selection, size_mode)
        }) {
            *slot = None;
        }
        let editor = slot.get_or_insert_with(|| Self::new(popup, selection, size_mode, window, cx));
        let projected_changed = match &editor.projected {
            ProjectedMode::Size(size) => *size != selection.and_then(|s| s.size),
            ProjectedMode::Rate(rate) => {
                rate.as_deref()
                    != selection
                        .and_then(|s| s.rate.as_ref())
                        .map(|r| r.text.as_str())
            }
        };
        if projected_changed {
            editor.projected = Self::projected(selection, size_mode);
            let (first, second) = Self::values(&editor.projected);
            editor.first.update(cx, |field, cx| field.reset(first, cx));
            if let Some((field, value)) = editor.second.as_ref().zip(second) {
                field.update(cx, |field, cx| field.reset(value, cx));
            }
        }
        let enabled = snapshot.can_edit_selection && selection.is_some();
        if editor.enabled != enabled {
            editor.enabled = enabled;
            for field in std::iter::once(&editor.first).chain(editor.second.iter()) {
                field.update(cx, |field, cx| field.set_enabled(enabled, cx));
            }
        }
        editor.revisions.0.clone_from(&snapshot.selection_revision);
        editor.revisions.1.clone_from(&snapshot.catalog.revision);
        let field = |title, entity: &Entity<TextField>| {
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap(px(brume::GAP_SMALL))
                .child(label(title, LabelVariant::Secondary, enabled))
                .child(entity.clone())
        };
        controls::status_card()
            .bg(brume::MANTLE)
            .id("mode-editor-group")
            .tab_stop(false)
            .track_focus(&editor.group)
            .w_full()
            .flex()
            .gap(px(brume::GAP_SMALL))
            .child(field(
                if size_mode {
                    "Width"
                } else {
                    "Framerate (e.g. 30000/1001)"
                },
                &editor.first,
            ))
            .children(editor.second.as_ref().map(|entity| field("Height", entity)))
    }

    fn finish(&self, state: &mut HostState, cx: &mut App) -> bool {
        if !self.enabled
            || state.chrome.popup() != Some(self.popup)
            || !accepts_chrome(state)
            || decimal_token(&self.revisions.0).is_none()
            || decimal_token(&self.revisions.1).is_none()
        {
            return false;
        }
        let first = self.first.read(cx);
        let second = self.second.as_ref().map(|field| field.read(cx));
        if first.is_composing()
            || second.is_some_and(TextField::is_composing)
            || !(first.is_dirty() || second.is_some_and(TextField::is_dirty))
        {
            return false;
        }
        let valid = match second {
            Some(height) => positive_u32(first.text()) && positive_u32(height.text()),
            None => valid_exact_rate(first.text()),
        };
        if !valid {
            return false;
        }
        // Consume the genuine edit before calling the runtime: Enter followed
        // by blur (or a refusal) must not submit it again.
        let first = self.first.update(cx, |field, _| field.take_edit());
        let second = self
            .second
            .as_ref()
            .map(|field| field.update(cx, |field, _| field.take_edit()));
        let (revision, catalog) = &self.revisions;
        let update = if let Some(height) = second {
            state.runtime.set_size(revision, catalog, &first, &height)
        } else {
            state.runtime.set_rate(revision, catalog, &first)
        };
        state.consume(update);
        selection_accepted(state)
    }
}

fn positive_u32(text: &str) -> bool {
    text.bytes().all(|byte| byte.is_ascii_digit())
        && text.parse::<u32>().is_ok_and(|value| value != 0)
}

fn valid_exact_rate(text: &str) -> bool {
    let (numerator, denominator) = text.split_once('/').unwrap_or((text, "1"));
    positive_u32(numerator) && positive_u32(denominator)
}

/// The ribbon focus handle a selector popup returns focus to when it is
/// dismissed.
pub(super) fn restore_handle(top: &TopChrome, invoker: &'static str) -> Option<FocusHandle> {
    SelectorKind::from_invoker(invoker).map(|kind| RibbonControl::Picker(kind).focus(top).clone())
}

/// The popup panel's own focus handle, used when a selector surface has no
/// reachable control and focus lands on the panel itself.
pub(super) fn popup_root(top: &TopChrome) -> FocusHandle {
    top.popup_root.clone()
}

/// The active selector owns the Tab chain. Otherwise return the video
/// input group; the companion appends transport, audio and window controls.
pub(super) fn chrome_targets(top: &TopChrome, state: &HostState, cx: &App) -> Vec<FocusTarget> {
    if !accepts_chrome(state) {
        return Vec::new();
    }
    match state
        .chrome
        .popup()
        .and_then(|popup| SelectorKind::from_invoker(popup.invoker))
    {
        Some(kind) => popup_targets(top, state, kind, cx).targets,
        None => ribbon_targets(top, state),
    }
}

fn ribbon_targets(top: &TopChrome, state: &HostState) -> Vec<FocusTarget> {
    // The projected snapshot gates every ribbon control.
    let Some(snapshot) = state.view.snapshot.as_deref() else {
        return Vec::new();
    };
    // A disabled frame-generation toggle is no Tab stop, even while it keeps
    // the focus it held when a toggle started the capture reopen.
    let frame_generation = frame_generation::mode_switch(&snapshot.frame_generation).enabled;
    RibbonControl::ALL
        .into_iter()
        .take(4) // video inputs only; the companion interleaves transport and audio
        .filter(|control| *control != RibbonControl::FrameGeneration || frame_generation)
        .map(|control| FocusTarget::plain(control.focus(top)))
        .collect()
}

#[derive(Default)]
struct SelectorTargets {
    targets: Vec<FocusTarget>,
    // Only the list participates in directional navigation. Refresh and
    // custom editors stay in the surrounding Tab chain.
    rows: std::ops::Range<usize>,
    selected: Option<usize>,
}

pub(super) fn selector_target(
    top: &TopChrome,
    state: &HostState,
    key: Option<&str>,
    window: &Window,
    cx: &App,
) -> Option<FocusTarget> {
    let kind = SelectorKind::from_invoker(state.chrome.popup()?.invoker)?;
    let group = popup_targets(top, state, kind, cx);
    let rows = &group.targets[group.rows];
    if rows.is_empty() {
        return None;
    }
    let focused = rows.iter().position(|row| row.handle.is_focused(window));
    let index = match key {
        Some("home") => 0,
        Some("end") => rows.len() - 1,
        Some("up") => focused.map_or(rows.len() - 1, |i| (i + rows.len() - 1) % rows.len()),
        Some("down") => focused.map_or(0, |i| (i + 1) % rows.len()),
        _ => group.selected.unwrap_or_default(),
    };
    Some(rows[index].clone())
}

fn popup_targets(
    top: &TopChrome,
    state: &HostState,
    kind: SelectorKind,
    cx: &App,
) -> SelectorTargets {
    let Some(snapshot) = state.view.snapshot.as_deref() else {
        return SelectorTargets::default();
    };
    let mut targets = Vec::new();
    // The title is the first child; notices preceding the list are also
    // direct children of the scrollable panel body.
    let list_index = match kind {
        SelectorKind::Source => {
            1 + usize::from(!snapshot.catalog.error.is_empty())
                + usize::from(!snapshot.catalog.capability_reason.is_empty())
        }
        SelectorKind::Output => 1,
        SelectorKind::Size | SelectorKind::Rate => {
            1 + usize::from(!snapshot.catalog.error.is_empty())
        }
    };
    if kind == SelectorKind::Source && !snapshot.catalog.busy && !snapshot.closing {
        targets.push(FocusTarget::scroll_item(&top.refresh, &top.panel_scroll, 0));
    }
    let start = targets.len();
    let mut selected = None;
    let mut add_row = |key: &str, index, current| {
        if current {
            selected = Some(targets.len() - start);
        }
        targets.push(
            FocusTarget::scroll_item(&row_handle(top, key, cx), &top.list_scroll, index)
                .within(&top.panel_scroll, list_index),
        );
    };
    match kind {
        SelectorKind::Source => {
            for (index, row) in snapshot.catalog.source_rows.iter().enumerate() {
                if snapshot.can_edit_selection && row.eligible {
                    add_row(
                        &row.key,
                        index,
                        row.key == snapshot.catalog.selected_source_key,
                    );
                }
            }
        }
        SelectorKind::Output => {
            for (index, row) in snapshot.output.rows.iter().enumerate() {
                if row.eligible {
                    add_row(&row.key, index, row.key == snapshot.output.selected_key);
                }
            }
        }
        SelectorKind::Size => {
            let editable = snapshot.can_edit_selection && snapshot.selection.is_some();
            for (index, row) in snapshot.catalog.size_rows.iter().enumerate() {
                if editable && row.eligible {
                    add_row(
                        &row.key,
                        index,
                        snapshot
                            .selection
                            .as_ref()
                            .and_then(|s| s.size.as_ref())
                            .is_some_and(|size| {
                                size.width == row.width && size.height == row.height
                            }),
                    );
                }
            }
        }
        SelectorKind::Rate => {
            let editable = snapshot.can_edit_selection && snapshot.selection.is_some();
            for (index, row) in snapshot.catalog.rate_rows.iter().enumerate() {
                if editable && row.eligible {
                    add_row(
                        &row.key,
                        index,
                        snapshot
                            .selection
                            .as_ref()
                            .and_then(|s| s.rate.as_ref())
                            .is_some_and(|rate| rate.text == row.exact),
                    );
                }
            }
        }
    }
    let rows = start..targets.len();
    if let Some(editor) = &top.editor
        && Some(editor.popup) == state.chrome.popup()
        && editor.enabled
    {
        let rows_empty = match kind {
            SelectorKind::Size => snapshot.catalog.size_rows.is_empty(),
            SelectorKind::Rate => snapshot.catalog.rate_rows.is_empty(),
            _ => true,
        };
        for field in std::iter::once(&editor.first).chain(editor.second.iter()) {
            targets.push(FocusTarget::scroll_item(
                &field.read(cx).handle(),
                &top.panel_scroll,
                list_index + usize::from(!rows_empty) + 1,
            ));
        }
    }
    SelectorTargets {
        targets,
        rows,
        selected,
    }
}

/// Get-or-create the focus handle of one rendered row.
fn row_handle(top: &TopChrome, key: &str, cx: &App) -> FocusHandle {
    let mut handles = top.row_handles.borrow_mut();
    handles
        .entry(key.to_owned())
        .or_insert_with(|| cx.focus_handle())
        .clone()
}

/// Drop focus handles of rows that are not part of the current list.
fn retain_rows(top: &TopChrome, keys: &[String]) {
    top.row_handles
        .borrow_mut()
        .retain(|key, _| keys.contains(key));
}

// ── Painting ────────────────────────────────────────────────────────────────

fn playback_state(snapshot: Option<&Snapshot>) -> (&'static str, gpui::Rgba) {
    let Some(snapshot) = snapshot else {
        return ("Starting", brume::SECONDARY);
    };
    match snapshot.product_phase.as_str() {
        "Disconnected" | "ErrorWithoutActive" | "ErrorWithActiveRestored" | "Failed" => {
            ("Error", brume::ERROR)
        }
        "Idle" | "Stopped" | "ShutdownReady" | "QuitReady" => ("Closed", brume::SECONDARY),
        _ if snapshot.paused => ("Paused", brume::PLAYBACK_PAUSED),
        "Active" if snapshot.live.playback_status == "Live" => ("Playing", brume::PLAYBACK_ACTIVE),
        _ if snapshot.closing => ("Closing", brume::SECONDARY),
        _ if snapshot.opening => ("Opening", brume::ACCENT),
        _ => ("Waiting", brume::ACCENT),
    }
}

/// Render the capture bar and, while a selector
/// popup is open, its surface. Qualification mode keeps its own verified
/// companion rendering; `enabled` is the companion's `accepts_chrome` fact.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint(
    top: &mut TopChrome,
    host: &Rc<RefCell<HostState>>,
    popup: Option<Popup>,
    enabled: bool,
    mut layout: BarLayout,
    tools: BarTools,
    panel: Option<&PanelBounds>,
    regions: &HitRegions,
    window: &mut Window,
    cx: &mut Context<CompanionView>,
) -> Div {
    if top
        .editor
        .as_ref()
        .is_some_and(|editor| Some(editor.popup) != popup)
    {
        top.editor = None;
    }
    if !enabled {
        // Mandatory decisions paint no top chrome while a session dialog owns
        // the window.
        return div();
    }
    let state = host.borrow();
    let snapshot = state.view.snapshot.as_deref();
    let fullscreen = state.view.fullscreen;
    let values = ribbon_values(snapshot);
    let generation = snapshot.map(|snapshot| &snapshot.frame_generation);
    let mode_switch = generation.map(frame_generation::mode_switch);
    let effective = generation.map(|g| g.status).unwrap_or_default();
    let pending = mode_switch.as_ref().is_some_and(|s| s.checked)
        && effective != FrameGenerationStatus::Generating;
    layout.fit_names(window, &values);
    let viewport = window.viewport_size();
    let picker = popup.and_then(|popup| SelectorKind::from_invoker(popup.invoker));
    let interactive = ribbon_accepts(&state) && snapshot.is_some();
    let keyboard_focused = state.chrome.keyboard_focused();
    let show_hints = interactive && popup.is_none() && !snapshot.is_some_and(capture_incident);
    let weak = cx.weak_entity();
    let (phase, led) = playback_state(snapshot);
    let brand = div()
        .id("bar-identity")
        .on_hover(
            cx.listener(|this, hovered, _, cx| this.bar_item_hover("bar-identity", *hovered, cx)),
        )
        .relative()
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(6.))
        .w(px(layout.identity))
        .child(gpui::img(top.logo.clone()).size(px(30.)).flex_shrink_0())
        .when(layout.extended(), |brand| {
            brand.child(
                div()
                    .text_size(px(16.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("Furami"),
            )
        })
        .child(
            div()
                .size(px(8.))
                .flex_shrink_0()
                .rounded_full()
                .bg(led)
                .when(layout.identity < 44., |led| {
                    led.absolute().bottom_0().right_0()
                })
                .id("bar-status")
                .role(Role::Status)
                .aria_label(phase),
        )
        .when(!layout.minimal(), |brand| {
            brand.child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(brume::SECONDARY)
                    .child(phase),
            )
        });
    let hover_host = Rc::clone(host);
    let ribbon = div()
        .id("intervalle-bar")
        .debug_selector(|| "intervalle-bar".to_owned())
        .absolute()
        .bottom_0()
        .left_0()
        .w_full()
        .h(px(BAR_HEIGHT))
        .flex()
        .items_center()
        .px(px(layout.margin))
        .gap(px(layout.gap))
        .text_size(px(13.))
        .text_color(brume::FOREGROUND)
        .bg(brume::BASE)
        .on_hover(move |hovered, _, _| {
            hover_host
                .borrow_mut()
                .chrome
                .bar_hover(*hovered, Instant::now());
        })
        .hover_listener_mode(gpui::HoverListenerMode::InputModalityIndependent)
        .child(hit_layer(regions))
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .w_full()
                .h(px(1.))
                .bg(brume::BAR_EDGE),
        )
        .child(brand);

    let BarTools {
        hovered,
        hint,
        play,
        volume,
        stats,
        settings,
    } = tools;
    let mut cells = Vec::with_capacity(RIBBON_CELLS);
    let mut hint_element = if !show_hints {
        None
    } else if hovered == Some("bar-identity") && !layout.extended() {
        Some(paint_hint(
            format!("Furami · {phase}").into(),
            layout.margin,
            viewport.width.into(),
            window,
        ))
    } else {
        hint.map(|(id, text)| paint_hint(text, layout.tool_left(id), viewport.width.into(), window))
    };
    for (index, (control, value)) in RibbonControl::ALL.into_iter().zip(values).enumerate() {
        let (id, icon, title) = control.presentation(fullscreen);
        let is_framegen = control == RibbonControl::FrameGeneration;
        let checked = is_framegen && mode_switch.as_ref().is_some_and(|mode| mode.checked);
        let activation = if !interactive {
            None
        } else if is_framegen {
            generation.and_then(|generation| {
                frame_generation::ribbon_activation(host, weak.clone(), generation)
            })
        } else {
            Some(ribbon_activate(
                Rc::clone(host),
                weak.clone(),
                control.selector(),
            ))
        };
        let enabled = activation.is_some();
        let available = !is_framegen || mode_switch.as_ref().is_some_and(|mode| mode.enabled);
        let (status, show_lock) = frame_generation_badge(checked, available, effective);
        let name: SharedString = if is_framegen {
            let reason = mode_switch
                .as_ref()
                .and_then(|mode| mode.reason.as_deref())
                .or_else(|| generation.map(|generation| generation.status.label()));
            match reason {
                Some(reason) => format!("{title}: {status} — {reason}"),
                None => format!("{title}: {status}"),
            }
            .into()
        } else if control == RibbonControl::Window {
            title.into()
        } else {
            format!("{title}: {value}").into()
        };
        let focus = control.focus(top);
        if show_hints
            && (hovered == Some(id)
                || ((keyboard_focused || window.last_input_was_keyboard())
                    && focus.is_focused(window)))
        {
            hint_element = Some(paint_hint(
                name.clone(),
                layout.cell_left(index),
                viewport.width.into(),
                window,
            ));
        }
        let tint = if checked {
            if pending {
                brume::PLAYBACK_PAUSED
            } else {
                brume::PLAYBACK_ACTIVE
            }
        } else if snapshot.is_none() || !available {
            brume::DISABLED_TEXT
        } else {
            brume::ACCENT
        };
        let selected = checked || (picker.is_some() && picker == control.selector());

        let is_mode = matches!(
            control.selector(),
            Some(SelectorKind::Size | SelectorKind::Rate)
        );
        let show_label = match control {
            RibbonControl::Picker(SelectorKind::Source | SelectorKind::Output) => !layout.minimal(),
            RibbonControl::Window => false,
            _ => true,
        };
        let chevron = control.selector().is_some() && !layout.minimal();
        let mut cell = div()
            .id(id)
            .accessibility_id(id)
            .w(px(layout.cells[index]))
            .h(px(layout.button))
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .gap(px(if layout.minimal() { 3. } else { 5. }))
            .when(
                !layout.minimal() && layout.cells[index] > layout.button,
                |cell| cell.px(px(6.)),
            )
            .rounded(px(7.))
            .border_1()
            .border_color(
                if selected || (interactive && keyboard_focused && focus.is_focused(window)) {
                    brume::ACCENT
                } else if control == RibbonControl::Window {
                    gpui::rgba(0)
                } else {
                    brume::SEPARATOR
                },
            )
            .when(control != RibbonControl::Window, |cell| {
                cell.bg(if selected {
                    brume::BAR_SELECTED
                } else {
                    brume::CONTROL
                })
            })
            .role(Role::Button)
            .aria_label(name)
            .tab_stop(enabled)
            .when(is_framegen, |cell| {
                cell.aria_toggled(if checked {
                    Toggled::True
                } else {
                    Toggled::False
                })
            })
            .when(!is_mode || layout.extended(), |cell| {
                cell.child(
                    div()
                        .relative()
                        .flex_shrink_0()
                        .size(px(RIBBON_ICON))
                        .child(glyph(brume::icon(icon), RIBBON_ICON, tint))
                        .when(show_lock, |badge| {
                            badge.child(div().absolute().right(px(-2.)).bottom(px(-2.)).child(
                                glyph(
                                    brume::icon("lock"),
                                    FRAME_GENERATION_LOCK_SIZE,
                                    brume::FOREGROUND,
                                ),
                            ))
                        }),
                )
            })
            .when(show_label, |cell| {
                cell.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .when(is_framegen && layout.minimal() && checked, |text| {
                            text.text_color(tint)
                        })
                        .child(layout.label(control, &value)),
                )
            })
            .when(is_framegen && !layout.minimal(), |cell| {
                cell.child(
                    div()
                        .text_color(if checked { tint } else { brume::SECONDARY })
                        .child(status),
                )
            })
            .when(chevron, |cell| {
                cell.child(glyph(brume::icon("chevron-down"), 14., brume::SECONDARY))
            });
        if enabled || (interactive && is_framegen && focus.is_focused(window)) {
            cell = cell
                .track_focus(focus)
                .focus_visible(|style| style.border_color(brume::ACCENT));
        }
        cell = cell.on_hover(cx.listener(move |this, hovered, _, cx| {
            this.bar_item_hover(id, *hovered, cx);
        }));
        if let Some(activation) = activation {
            cell = with_activation(
                cell.hover(|style| style.bg(brume::CONTROL_HOVER))
                    .active(|style| style.bg(brume::CONTROL_PRESSED)),
                activation,
            );
        }
        cells.push(cell.debug_selector(|| id.to_owned()));
    }
    let mut cells = cells.into_iter();
    let ribbon = ribbon
        .children(cells.by_ref().take(4))
        .child(play)
        .children(cells.next())
        .child(volume)
        .child(stats)
        .child(settings)
        .children(cells);
    let mut root = div()
        .absolute()
        .inset_0()
        .child(ribbon)
        .children(hint_element);
    if let (Some(kind), Some(popup), Some(snapshot)) = (picker, popup, snapshot) {
        root = root.child(paint_popup(
            top,
            host,
            kind,
            popup,
            snapshot,
            layout.picker(kind, viewport),
            panel,
            regions,
            window,
            cx,
        ));
    }
    root
}

/// Display alias only; the capture mode does not report scan type and
/// its value is never rounded. The label depends on the height alone:
/// within 1% of a common video height it uses that benchmark, otherwise
/// the exact height followed by `p`.
fn compact_size(full: &SharedString) -> SharedString {
    let Some((width, height)) = full.split_once(" × ") else {
        return full.clone();
    };
    let (Ok(1..), Ok(height @ 1..)) = (width.parse::<u32>(), height.parse::<u32>()) else {
        return full.clone();
    };
    const REFERENCES: [u32; 12] = [
        360, 480, 576, 720, 900, 1080, 1200, 1440, 1800, 2160, 2880, 4320,
    ];
    let label = REFERENCES
        .into_iter()
        .find(|reference| u64::from(height.abs_diff(*reference)) * 100 <= u64::from(*reference))
        .unwrap_or(height);
    match label {
        2160 => "4K".into(),
        4320 => "8K".into(),
        _ => format!("{label}p").into(),
    }
}

fn device_name(label: &str) -> &str {
    // V4L2 can repeat the entire device name after a colon. Never drop
    // different suffixes: they may distinguish inputs on the same card.
    for (index, _) in label.match_indices(':') {
        let left = label[..index].trim();
        if !left.is_empty() && left == label[index + 1..].trim() {
            return left;
        }
    }
    label
}

fn output_name(label: &str) -> &str {
    match label {
        "Output Auto" => "Auto",
        _ => device_name(
            label
                .strip_prefix("Output: ")
                .filter(|name| !name.is_empty())
                .unwrap_or(label),
        ),
    }
}

fn ribbon_values(snapshot: Option<&Snapshot>) -> [SharedString; RIBBON_CELLS] {
    let field = |value: &str, fallback: &'static str| {
        if value.is_empty() {
            SharedString::new_static(fallback)
        } else if value.contains(['\n', '\r']) {
            value.replace(['\n', '\r'], " ").into()
        } else {
            value.into()
        }
    };
    let framegen = SharedString::new_static(FRAME_GENERATION_VALUE);
    let window = SharedString::new_static("");
    let Some(snapshot) = snapshot else {
        let unavailable = SharedString::new_static("—");
        return [
            unavailable.clone(),
            unavailable.clone(),
            unavailable,
            framegen,
            "Auto".into(),
            window,
        ];
    };
    let resolved = snapshot.applied.as_ref().or(snapshot.last_valid.as_ref());
    [
        field(device_name(&snapshot.live.source_label), "—"),
        resolved
            .and_then(|row| row.size)
            .map_or_else(|| "—".into(), |size| size_text(&size).into()),
        resolved
            .and_then(|row| row.rate.as_ref())
            .map_or_else(|| "—".into(), |rate| rate_fps(&rate.text).into()),
        framegen,
        field(output_name(&snapshot.output.selected_label), "Auto"),
        window,
    ]
}

fn text_width(window: &Window, text: &SharedString, font_size: f32) -> f32 {
    let run = window.text_style().to_run(text.len());
    f32::from(
        window
            .text_system()
            .shape_line(text.clone(), px(font_size), &[run], None)
            .width(),
    )
    .ceil()
}

fn paint_hint(text: SharedString, anchor: f32, viewport_width: f32, window: &Window) -> Div {
    let font_size = 12.;
    let width = (text_width(window, &text, font_size) + 2. * (brume::GAP + brume::DIVIDER_WIDTH))
        .min(viewport_width - 2. * brume::WINDOW_MARGIN);
    div()
        .absolute()
        .left(px(clamp_to_window(anchor, width, viewport_width)))
        .bottom(px(BAR_HEIGHT + brume::GAP))
        .debug_selector(|| "bar-hint".to_owned())
        .w(px(width))
        .max_h(
            (window.viewport_size().height - px(BAR_HEIGHT + brume::GAP + brume::WINDOW_MARGIN))
                .max(px(1.)),
        )
        .overflow_hidden()
        .px(px(brume::GAP))
        .py(px(brume::GAP_SMALL))
        .rounded(px(brume::RADIUS_CONTROL))
        .bg(brume::TRACK)
        .border_1()
        .border_color(brume::DIVIDER)
        .text_size(px(font_size))
        .text_color(brume::FOREGROUND)
        .child(text)
}

#[allow(clippy::too_many_arguments)]
fn paint_popup(
    top: &mut TopChrome,
    host: &Rc<RefCell<HostState>>,
    kind: SelectorKind,
    popup: Popup,
    snapshot: &Snapshot,
    bounds: Bounds<Pixels>,
    panel: Option<&PanelBounds>,
    regions: &HitRegions,
    window: &mut Window,
    cx: &mut Context<CompanionView>,
) -> Stateful<Div> {
    div()
        .id("top-selector-popup")
        .debug_selector(|| "top-selector-popup".to_owned())
        .absolute()
        .left(bounds.origin.x)
        .bottom(px(BAR_HEIGHT + brume::GAP))
        .w(bounds.size.width)
        .max_h(bounds.size.height)
        .rounded(px(brume::RADIUS_SURFACE))
        .bg(brume::panel_background())
        .border_1()
        .border_color(brume::SEPARATOR)
        .role(Role::Group)
        .aria_label(kind.title())
        .tab_stop(false)
        .track_focus(&top.popup_root)
        .children(panel.map(|panel| measure_panel(Rc::clone(panel))))
        .child(
            paint_selector(top, host, kind, popup, snapshot, regions, window, cx)
                .max_h((bounds.size.height - px(2. * brume::DIVIDER_WIDTH)).max(px(1.)))
                .p(px(brume::EDGE))
                .overflow_y_scroll()
                .track_scroll(&top.panel_scroll),
        )
}

#[allow(clippy::too_many_arguments)]
fn paint_selector(
    top: &mut TopChrome,
    host: &Rc<RefCell<HostState>>,
    kind: SelectorKind,
    popup: Popup,
    snapshot: &Snapshot,
    regions: &HitRegions,
    window: &mut Window,
    cx: &mut Context<CompanionView>,
) -> Stateful<Div> {
    let weak = cx.weak_entity();
    let mut panel = div()
        .id("top-selector-body")
        .flex()
        .flex_col()
        .gap(px(brume::GAP));
    let title = || {
        label(kind.title(), LabelVariant::Title, true)
            .pl(px(PICKER_TITLE_INSET - brume::EDGE - brume::DIVIDER_WIDTH))
            .py(px(brume::GAP_SMALL))
    };
    match kind {
        SelectorKind::Source => {
            let refreshable = !snapshot.catalog.busy && !snapshot.closing;
            panel = panel.child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(brume::GAP))
                    .child(title().flex_1().min_w(px(0.)))
                    .child(icon_button(
                        "source-refresh",
                        "refresh",
                        "Refresh catalogs",
                        refreshable,
                        &top.refresh,
                        regions,
                        refreshable
                            .then(|| refresh_activation(Rc::clone(host), weak.clone(), popup)),
                    )),
            );
            if !snapshot.catalog.error.is_empty() {
                panel = panel.child(controls::status_card().child(label(
                    snapshot.catalog.error.clone(),
                    LabelVariant::Error,
                    true,
                )));
            }
            if !snapshot.catalog.capability_reason.is_empty() {
                panel = panel.child(
                    label(
                        format!(
                            "Capabilities: {} — {}",
                            snapshot.catalog.capability_status, snapshot.catalog.capability_reason
                        ),
                        LabelVariant::Note,
                        true,
                    )
                    .w_full(),
                );
            }
            let keys: Vec<String> = snapshot
                .catalog
                .source_rows
                .iter()
                .map(|row| row.key.clone())
                .collect();
            retain_rows(top, &keys);
            let rows: Vec<RowModel> = snapshot
                .catalog
                .source_rows
                .iter()
                .map(|row| RowModel {
                    key: row.key.clone(),
                    caption: row.label.clone(),
                    detail: None,
                    reason: row.reason.clone(),
                    show_reason: false,
                    // The column's enabled cascade gates every row.
                    eligible: snapshot.can_edit_selection && row.eligible,
                    selected: row.key == snapshot.catalog.selected_source_key,
                })
                .collect();
            if rows.is_empty() {
                panel = panel.child(controls::status_note(if snapshot.catalog.busy {
                    "Discovering sources…"
                } else {
                    "No source reported by the catalog yet."
                }));
            } else {
                let painted = paint_rows(top, host, rows, kind, popup, snapshot, cx);
                panel = panel.child(list_surface(top, painted));
            }
        }
        SelectorKind::Output => {
            panel = panel.child(title().w_full());
            let keys: Vec<String> = snapshot
                .output
                .rows
                .iter()
                .map(|row| row.key.clone())
                .collect();
            retain_rows(top, &keys);
            let rows: Vec<RowModel> = snapshot
                .output
                .rows
                .iter()
                .map(|row| RowModel {
                    key: row.key.clone(),
                    caption: row.label.clone(),
                    detail: None,
                    reason: row.reason.clone(),
                    show_reason: false,
                    eligible: row.eligible,
                    selected: row.key == snapshot.output.selected_key,
                })
                .collect();
            if rows.is_empty() {
                if snapshot.output.status.is_empty() {
                    panel = panel.child(controls::status_note("No audio output is listed yet."));
                }
            } else {
                let painted = paint_rows(top, host, rows, kind, popup, snapshot, cx);
                panel = panel.child(list_surface(top, painted));
            }
            if snapshot.output.selected_key.is_empty() && !snapshot.output.selected_label.is_empty()
            {
                panel = panel.child(
                    label(
                        format!(
                            "Selected output \"{}\" not found: no automatic substitution.",
                            snapshot.output.selected_label
                        ),
                        LabelVariant::Error,
                        true,
                    )
                    .w_full(),
                );
            }
            if !snapshot.output.status.is_empty() {
                panel = panel.child(output_status_label(snapshot));
            }
        }
        SelectorKind::Size | SelectorKind::Rate => {
            let size_mode = kind == SelectorKind::Size;
            panel = panel.child(title().w_full());
            if !snapshot.catalog.error.is_empty() {
                panel = panel.child(controls::status_card().child(label(
                    snapshot.catalog.error.clone(),
                    LabelVariant::Error,
                    true,
                )));
            }
            let editable = snapshot.can_edit_selection && snapshot.selection.is_some();
            let rows: Vec<RowModel> = if size_mode {
                snapshot
                    .catalog
                    .size_rows
                    .iter()
                    .map(|row| {
                        let selected = snapshot
                            .selection
                            .as_ref()
                            .and_then(|selection| selection.size.as_ref())
                            .is_some_and(|size| {
                                size.width == row.width && size.height == row.height
                            });
                        RowModel {
                            key: row.key.clone(),
                            caption: row.label.clone(),
                            detail: row_detail(
                                &row.label,
                                &format!("{} × {}", row.width, row.height),
                            ),
                            reason: row.reason.clone(),
                            show_reason: true,
                            eligible: editable && row.eligible,
                            selected,
                        }
                    })
                    .collect()
            } else {
                snapshot
                    .catalog
                    .rate_rows
                    .iter()
                    .map(|row| {
                        let selected = snapshot
                            .selection
                            .as_ref()
                            .and_then(|selection| selection.rate.as_ref())
                            .is_some_and(|rate| rate.text == row.exact);
                        RowModel {
                            key: row.key.clone(),
                            caption: rate_fps(&row.exact),
                            detail: row_detail(&row.label, &row.exact),
                            reason: row.reason.clone(),
                            show_reason: true,
                            eligible: editable && row.eligible,
                            selected,
                        }
                    })
                    .collect()
            };
            let keys: Vec<String> = rows.iter().map(|row| row.key.clone()).collect();
            retain_rows(top, &keys);
            // The producer already filters by the policy and runtime support;
            // a manual format keeps only that format's real ranges, and the
            // empty note sees the filtered list.
            let range_texts: Vec<String> = if size_mode {
                filtered_ranges(&snapshot.catalog.size_ranges, snapshot)
                    .iter()
                    .map(|range| size_range_text(snapshot, range))
                    .collect()
            } else {
                filtered_intervals(&snapshot.catalog.interval_ranges, snapshot)
                    .iter()
                    .map(|range| interval_range_text(snapshot, range))
                    .collect()
            };
            if rows.is_empty() {
                if range_texts.is_empty() {
                    panel = panel.child(controls::status_note(if snapshot.catalog.busy {
                        "Reading formats…"
                    } else if snapshot.catalog.capability_reason.is_empty() {
                        "No mode reported for the selected node."
                    } else {
                        snapshot.catalog.capability_reason.as_str()
                    }));
                }
            } else {
                let painted = paint_rows(top, host, rows, kind, popup, snapshot, cx);
                panel = panel.child(list_surface(top, painted));
            }
            if !range_texts.is_empty() {
                panel = panel.child(
                    controls::status_card()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(brume::GAP_SMALL))
                        .children(
                            range_texts
                                .into_iter()
                                .map(|text| label(text, LabelVariant::Secondary, true).w_full()),
                        ),
                );
                panel = panel.child(ModeEditor::paint(
                    &mut top.editor,
                    popup,
                    snapshot,
                    size_mode,
                    window,
                    cx,
                ));
            } else {
                top.editor = None;
            }
            panel = panel.child(label(
                if size_mode {
                    "A value outside the descriptor is refused by the engine's exact validation, never rounded."
                } else {
                    "Discrete rows are exact framerates; the native range is a period in seconds, never converted to frames/s. A framerate outside the descriptor is refused, never rounded."
                },
                LabelVariant::Note,
                true,
            ));
        }
    }
    panel
}

struct RowModel {
    key: String,
    caption: String,
    detail: Option<String>,
    reason: String,
    show_reason: bool,
    eligible: bool,
    selected: bool,
}

fn paint_rows(
    top: &mut TopChrome,
    host: &Rc<RefCell<HostState>>,
    rows: Vec<RowModel>,
    kind: SelectorKind,
    popup: Popup,
    snapshot: &Snapshot,
    cx: &mut Context<CompanionView>,
) -> Vec<AnyElement> {
    let weak = cx.weak_entity();
    rows.into_iter()
        .map(|row| {
            // The activation node is frame-bound even when GPUI keeps the same
            // logical focus handle. A repaint must not retarget a pending click.
            let name = if kind == SelectorKind::Output {
                format!("{popup:?}-row-{}-{}", snapshot.output.revision, row.key)
            } else {
                format!(
                    "{popup:?}-row-{}-{}-{}",
                    snapshot.selection_revision, snapshot.catalog.revision, row.key
                )
            };
            let id = format!("{popup:?}:{}:{name}", popup.epoch);
            let activate = row_action(kind, popup, snapshot, &row)
                .map(|action| row_activation(Rc::clone(host), weak.clone(), action));
            choice_row(
                (id, name),
                row.caption.into(),
                row.detail.map(SharedString::from),
                row.reason.into(),
                row.show_reason,
                row.eligible,
                row.selected,
                row_handle(top, &row.key, cx),
                activate,
            )
            .into_any_element()
        })
        .collect()
}

fn row_action(
    kind: SelectorKind,
    popup: Popup,
    snapshot: &Snapshot,
    row: &RowModel,
) -> Option<RowAction> {
    match kind {
        SelectorKind::Source | SelectorKind::Size | SelectorKind::Rate => {
            let selection_revision = snapshot.selection_revision.clone();
            let catalog_revision = snapshot.catalog.revision.clone();
            (decimal_token(&selection_revision).is_some()
                && decimal_token(&catalog_revision).is_some())
            .then_some(RowAction {
                kind,
                popup,
                selection_revision,
                catalog_revision,
                row: row.key.clone(),
                output_revision: None,
            })
        }
        SelectorKind::Output => {
            decimal_token(&snapshot.output.revision).map(|output_revision| RowAction {
                kind,
                popup,
                selection_revision: String::new(),
                catalog_revision: String::new(),
                row: row.key.clone(),
                output_revision: Some(output_revision),
            })
        }
    }
}

fn list_surface(top: &TopChrome, rows: Vec<AnyElement>) -> Stateful<Div> {
    div()
        .id("top-selector-list")
        .debug_selector(|| "top-selector-list".to_owned())
        .w_full()
        .max_h(px(brume::POPUP_MAX_LIST_HEIGHT))
        .flex()
        .flex_col()
        .gap(px(brume::GAP_SMALL))
        .overflow_y_scroll()
        .track_scroll(&top.list_scroll)
        .children(rows)
}

/// A row detail only repeats the numeric value when it differs from the
/// caption: identical numbers are never shown twice.
fn row_detail(label: &str, extra: &str) -> Option<String> {
    (extra != label).then(|| extra.to_owned())
}

fn filtered_ranges<'a>(
    ranges: &'a [crate::ui::projection::SizeRange],
    snapshot: &'a Snapshot,
) -> Vec<&'a crate::ui::projection::SizeRange> {
    let manual_key = snapshot
        .selection
        .as_ref()
        .filter(|selection| selection.format_policy == "manual")
        .map(|selection| selection.manual_format_key.as_str());
    match manual_key {
        Some(key) => ranges
            .iter()
            .filter(|range| range.format_key == key)
            .collect(),
        None => ranges.iter().collect(),
    }
}

fn filtered_intervals<'a>(
    ranges: &'a [crate::ui::projection::IntervalRange],
    snapshot: &'a Snapshot,
) -> Vec<&'a crate::ui::projection::IntervalRange> {
    let manual_key = snapshot
        .selection
        .as_ref()
        .filter(|selection| selection.format_policy == "manual")
        .map(|selection| selection.manual_format_key.as_str());
    match manual_key {
        Some(key) => ranges
            .iter()
            .filter(|range| range.format_key == key)
            .collect(),
        None => ranges.iter().collect(),
    }
}

fn format_label(snapshot: &Snapshot, format_key: &str) -> String {
    snapshot
        .catalog
        .format_rows
        .iter()
        .find(|row| row.key == format_key)
        .map(|row| row.label.clone())
        .unwrap_or_else(|| format_key.to_owned())
}

fn size_range_text(snapshot: &Snapshot, range: &crate::ui::projection::SizeRange) -> String {
    let kind = if range.kind == "continuous" {
        "Continuous range: "
    } else {
        "Range: "
    };
    let step = range
        .step_width
        .map(|width| format!("   step {} × {}", width, range.step_height.unwrap_or(0)))
        .unwrap_or_default();
    format!(
        "{} · {}{} — {}{}",
        format_label(snapshot, &range.format_key),
        kind,
        size_text(&range.min),
        size_text(&range.max),
        step
    )
}

fn interval_range_text(
    snapshot: &Snapshot,
    range: &crate::ui::projection::IntervalRange,
) -> String {
    let kind = if range.kind == "continuous" {
        "Native continuous interval (period): "
    } else {
        "Native interval (period): "
    };
    let step = range
        .step
        .map(|step| format!("   step {}", rational_text(&step)))
        .unwrap_or_default();
    format!(
        "{} · {}{} — {}{}",
        format_label(snapshot, &range.format_key),
        kind,
        rational_text(&range.min),
        rational_text(&range.max),
        step
    )
}

fn size_text(size: &crate::ui::projection::Size) -> String {
    format!("{} × {}", size.width, size.height)
}

fn rational_text(rational: &crate::ui::projection::Rational) -> String {
    format!("{}/{}", rational.numerator, rational.denominator)
}

fn output_status_label(snapshot: &Snapshot) -> Div {
    let mut lines = vec![snapshot.output.status.clone()];
    if !snapshot.output.effective_label.is_empty() {
        lines.push(format!(
            "Active output: {}",
            snapshot.output.effective_label
        ));
    }
    let mut block = controls::status_card().w_full().flex().flex_col();
    for line in lines {
        block = block.child(label(line, LabelVariant::Note, true).w_full());
    }
    block
}

#[allow(clippy::too_many_arguments)]
fn choice_row(
    (id, name): (String, String),
    caption: SharedString,
    detail: Option<SharedString>,
    reason: SharedString,
    show_reason: bool,
    enabled: bool,
    selected: bool,
    focus: FocusHandle,
    activate: Option<Activate>,
) -> Stateful<Div> {
    let caption_color = if enabled {
        brume::FOREGROUND
    } else {
        brume::DISABLED_TEXT
    };
    let detail_color = if enabled {
        brume::SECONDARY
    } else {
        brume::DISABLED_TEXT
    };
    let indicator_color = if !enabled {
        brume::DISABLED_TEXT
    } else if selected {
        brume::ACCENT
    } else {
        brume::UNSELECTED_CHOICE_RING
    };
    let mut accessible = caption.to_string();
    if let Some(detail) = &detail
        && !detail.is_empty()
    {
        accessible.push_str(", ");
        accessible.push_str(detail);
    }
    if !reason.is_empty() {
        accessible.push_str(", ");
        accessible.push_str(&reason);
    }
    let mut lines = div()
        .flex_1()
        .min_w(px(0.))
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .w_full()
                .text_size(px(brume::FONT_SIZE))
                .text_color(caption_color)
                .child(caption),
        );
    if let Some(detail) = detail.filter(|detail| !detail.is_empty()) {
        lines = lines.child(
            div()
                .w_full()
                .text_size(px(brume::FONT_SIZE))
                .text_color(detail_color)
                .child(detail),
        );
    }
    if show_reason && !reason.is_empty() {
        lines = lines.child(
            div()
                .w_full()
                .text_size(px(brume::FONT_SIZE_SMALL))
                .text_color(detail_color)
                .child(reason),
        );
    }
    let mut row = div()
        .id(id)
        .when(selected, |row| {
            row.debug_selector(|| "top-selector-current".to_owned())
        })
        .accessibility_id(name)
        .w_full()
        .min_h(px(brume::CONTROL_HEIGHT))
        .flex()
        .items_center()
        .gap(px(brume::GAP))
        .py(px(brume::GAP_SMALL))
        .px(px(brume::GAP))
        .rounded(px(brume::RADIUS_CONTROL))
        .border_1()
        .border_color(brume::choice_outline(selected))
        .role(Role::RadioButton)
        .aria_label(accessible)
        .aria_toggled(if selected {
            Toggled::True
        } else {
            Toggled::False
        })
        .tab_stop(enabled)
        .when(enabled, |row| row.track_focus(&focus))
        .child(
            div()
                .w(px(18.))
                .h(px(18.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_1()
                .border_color(indicator_color)
                .when(selected, |indicator| {
                    indicator.child(div().size(px(8.)).rounded_full().bg(indicator_color))
                }),
        )
        .child(lines);
    if enabled {
        row = row
            .hover(|style| style.bg(brume::CONTROL_HOVER))
            .active(|style| style.bg(brume::CONTROL_PRESSED));
        if selected {
            row = row.bg(brume::CONTROL);
        }
        if let Some(activate) = activate {
            row = with_activation(row, activate);
        }
    }
    row.focus_visible(|style| style.border_1().border_color(brume::ACCENT))
}

#[allow(clippy::too_many_arguments)]
fn icon_button(
    id: &'static str,
    icon: &'static str,
    label_text: &'static str,
    enabled: bool,
    focus: &FocusHandle,
    regions: &HitRegions,
    activate: Option<Activate>,
) -> Stateful<Div> {
    let tint = if enabled {
        brume::SECONDARY
    } else {
        brume::DISABLED_TEXT
    };
    let mut element = div()
        .id(id)
        .w(px(brume::HIT_TARGET))
        .h(px(brume::HIT_TARGET))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(brume::RADIUS_CONTROL))
        .role(Role::Button)
        .aria_label(label_text)
        .aria_description(label_text)
        .text_size(px(brume::FONT_SIZE))
        .text_color(tint)
        .tab_stop(enabled)
        .when(enabled, |button| button.track_focus(focus))
        .child(glyph(brume::icon(icon), brume::RIBBON_ICON_SIZE, tint));
    if enabled {
        element = element
            .hover(|style| style.bg(brume::CONTROL_HOVER))
            .active(|style| style.bg(brume::CONTROL_PRESSED));
        element = element.child(hit_layer(regions));
        if let Some(activate) = activate {
            element = with_activation(element, activate);
        }
    }
    element.focus_visible(|style| style.border_2().border_color(brume::ACCENT))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LabelVariant {
    Secondary,
    Note,
    Error,
    Title,
}

/// Plain-text Brume label. GPUI text is never interpreted as markup, so device
/// names, diagnostics and catalog text paint directly.
fn label(text: impl Into<SharedString>, variant: LabelVariant, enabled: bool) -> Div {
    let text: SharedString = text.into();
    let (size, weight, color) = match variant {
        LabelVariant::Title => (
            brume::FONT_SIZE_TITLE,
            brume::FONT_WEIGHT_STRONG,
            brume::FOREGROUND,
        ),
        LabelVariant::Secondary => (
            brume::FONT_SIZE,
            brume::FONT_WEIGHT_NORMAL,
            brume::SECONDARY,
        ),
        LabelVariant::Note => (
            brume::FONT_SIZE_SMALL,
            brume::FONT_WEIGHT_NORMAL,
            brume::SECONDARY,
        ),
        LabelVariant::Error => (brume::FONT_SIZE, brume::FONT_WEIGHT_NORMAL, brume::ERROR),
    };
    div()
        .text_size(px(size))
        .font_weight(weight)
        .text_color(if enabled { color } else { brume::DISABLED_TEXT })
        .child(text)
}

/// One bundled SVG glyph painted at its stable asset path, matching the shared
/// control primitive (the pinned GPUI `Svg` element hashes and copies bytes on
/// every construction, so `Window::paint_svg` is used instead).
fn glyph(icon: Option<brume::Icon>, size: f32, tint: gpui::Rgba) -> impl IntoElement {
    div()
        .w(px(size))
        .h(px(size))
        .flex()
        .items_center()
        .justify_center()
        .children(icon.map(|icon| svg_glyph(icon, size, tint)))
}

fn svg_glyph(icon: brume::Icon, size: f32, tint: gpui::Rgba) -> impl IntoElement {
    let path = SharedString::new_static(icon.path);
    let color: gpui::Hsla = tint.into();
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

fn hit_layer(regions: &HitRegions) -> impl IntoElement {
    let regions = regions.clone();
    canvas(move |bounds, _, _| regions.record(bounds), |_, _, _, _| {})
        .absolute()
        .inset_0()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpui_host_top_chrome_rate_fps_stays_whole_for_integral_rates() {
        assert_eq!(rate_fps("60"), "60 FPS");
        assert_eq!(rate_fps("60000/1000"), "60 FPS");
    }

    #[test]
    fn gpui_host_top_chrome_rate_fps_approximates_genuine_fractions() {
        assert_eq!(rate_fps("60000/1001"), "59.94 FPS");
        assert_eq!(rate_fps("30000/1001"), "29.97 FPS");
        assert_eq!(rate_fps("10/4"), "2.5 FPS");
    }

    #[test]
    fn gpui_host_top_chrome_rate_fps_returns_non_rational_text_verbatim() {
        assert_eq!(rate_fps(""), "");
        assert_eq!(rate_fps("60/0"), "60/0");
        assert_eq!(rate_fps("60/"), "60/");
        assert_eq!(rate_fps("abc"), "abc");
        assert_eq!(rate_fps("1/2/3"), "1/2/3");
        assert_eq!(rate_fps("11529215046068469777/1"), "11529215046068469777/1");
    }

    #[test]
    fn gpui_host_top_chrome_decimal_tokens_reject_malformed_values() {
        assert_eq!(decimal_token("0"), Some(0));
        assert_eq!(decimal_token("42"), Some(42));
        assert_eq!(decimal_token(""), None);
        assert_eq!(decimal_token("0042"), None);
        assert_eq!(decimal_token("-1"), None);
        assert_eq!(decimal_token("abc"), None);
    }

    #[test]
    fn gpui_host_mode_editors_require_positive_u32_components() {
        for integer in ["1", "00060", "4294967295"] {
            assert!(positive_u32(integer), "{integer}");
            assert!(valid_exact_rate(integer), "{integer}");
        }
        for invalid in ["", "0", "+1", "-1", " 1", "1 ", "4294967296", "６０"] {
            assert!(!positive_u32(invalid), "{invalid:?}");
            assert!(!valid_exact_rate(invalid), "{invalid:?}");
        }
        assert!(valid_exact_rate("60000/1001"));
        assert!(valid_exact_rate("4294967295/4294967295"));
        for invalid in [
            "60/0",
            "0/60",
            "60/",
            "/60",
            "60/1/1",
            "59.94",
            "60/4294967296",
        ] {
            assert!(!valid_exact_rate(invalid), "{invalid:?}");
        }
    }

    #[test]
    fn gpui_host_intervalle_controls_fit_from_minimum_to_wide_windows() {
        for width in 480..=2560 {
            let layout = BarLayout::new(width as f32);
            assert!(
                layout.used() <= width as f32 + 0.01,
                "{width}: {}",
                layout.used()
            );
            for (index, cell) in layout.cells.into_iter().enumerate() {
                assert!(cell >= 32.);
                assert!(layout.cell_left(index) >= layout.margin);
                let right = layout.cell_left(index) + cell;
                if index + 1 < RIBBON_CELLS {
                    assert!(right + layout.gap <= layout.cell_left(index + 1) + 0.01);
                } else {
                    assert_eq!(right, width as f32 - layout.margin);
                }
            }
        }
        for width in [480., 960., 999.99] {
            let layout = BarLayout::new(width);
            assert!(layout.minimal());
            assert_eq!(layout.cells[SOURCE_CELL], layout.button);
            assert_eq!(layout.cells[OUTPUT_CELL], layout.button);
            assert!(layout.slider >= 44.);
        }
        for width in [1000., 1261., 1439.99] {
            let layout = BarLayout::new(width);
            assert!(!layout.minimal() && !layout.extended());
            assert!(layout.cells[SOURCE_CELL] >= 150. && layout.cells[OUTPUT_CELL] >= 96.);
            assert!(layout.used() <= width - 12.);
        }
        assert!(BarLayout::new(1440.).extended());
    }

    #[test]
    fn gpui_host_intervalle_labels_preserve_real_names_and_modes() {
        assert_eq!(device_name("ShadowCast 3: ShadowCast 3"), "ShadowCast 3");
        for name in [
            "ShadowCast 3: ShadowCast 3 #2",
            "A: B",
            "HDMI: HDMI: 1",
            "A: a",
        ] {
            assert_eq!(device_name(name), name);
        }
        assert_eq!(output_name("Output: Auto"), "Auto");
        assert_eq!(output_name("Output Auto"), "Auto");
        assert_eq!(output_name("Output Studio"), "Output Studio");
        assert_eq!(output_name("Output: USB DAC #2"), "USB DAC #2");
        assert_eq!(output_name("USB DAC: USB DAC"), "USB DAC");
        let size = RibbonControl::Picker(SelectorKind::Size);
        let rate = RibbonControl::Picker(SelectorKind::Rate);
        for width in [480., 960., 1000., 1261., 1440.] {
            let layout = BarLayout::new(width);
            let fps = "59.94 FPS".into();
            for (dimensions, abbreviated) in [
                ("640 × 360", "360p"),
                ("854 × 480", "480p"),
                ("1024 × 576", "576p"),
                ("1280 × 720", "720p"),
                ("1600 × 900", "900p"),
                ("1920 × 1080", "1080p"),
                ("2560 × 1440", "1440p"),
                ("3200 × 1800", "1800p"),
                ("3840 × 2160", "4K"),
                ("5120 × 2880", "2880p"),
                ("7680 × 4320", "8K"),
                ("3440 × 1440", "1440p"),
                ("1920 × 1200", "1200p"),
                ("5120 × 2160", "4K"),
                ("4096 × 2160", "4K"),
                ("8192 × 4320", "8K"),
                ("1120 × 717", "720p"),
                ("1920 × 1188", "1200p"),
                ("1920 × 1187", "1187p"),
                ("800 × 600", "600p"),
                ("5120 × 2860", "2880p"),
                ("0 × 0", "0 × 0"),
                ("0 × 1440", "0 × 1440"),
                ("? × 720", "? × 720"),
                ("1920 × 0", "1920 × 0"),
                ("720", "720"),
                ("abc × def", "abc × def"),
            ] {
                assert_eq!(
                    layout.label(size, &dimensions.into()),
                    if width < 1440. {
                        abbreviated
                    } else {
                        dimensions
                    },
                    "{dimensions} at {width}"
                );
            }
            assert_eq!(
                layout.label(size, &"1920 × 720".into()),
                if width < 1440. { "720p" } else { "1920 × 720" }
            );
            assert_eq!(layout.label(size, &"—".into()), "—");
            assert_eq!(
                layout.label(rate, &fps),
                if width < 1000. { "59.94" } else { "59.94 FPS" }
            );
            assert_eq!(
                layout.label(size, &"1120 × 712".into()),
                if width < 1440. { "712p" } else { "1120 × 712" }
            );
        }
    }

    #[test]
    fn gpui_host_intervalle_pickers_open_above_their_controls_and_clamp() {
        for width in [320., 480., 619.5, 960., 999.75, 1261., 1439.5, 1440., 2479.] {
            let layout = BarLayout::new(width);
            let viewport = gpui::size(px(width), px(540.));
            for control in RibbonControl::ALL {
                if let Some(kind) = control.selector() {
                    let panel = layout.picker(kind, viewport);
                    assert!(panel.left() >= px(brume::WINDOW_MARGIN));
                    assert!(panel.right() <= viewport.width - px(brume::WINDOW_MARGIN));
                    assert_eq!(
                        panel.bottom(),
                        viewport.height - px(BAR_HEIGHT + brume::GAP)
                    );
                    assert!(panel.size.height > px(400.));
                }
            }
        }
    }

    #[test]
    fn gpui_host_top_chrome_window_button_advertises_the_next_action() {
        assert_eq!(
            RibbonControl::Window.presentation(false),
            ("ribbon-fullscreen", "maximize", "Enter full screen")
        );
        assert_eq!(
            RibbonControl::Window.presentation(true),
            ("ribbon-fullscreen", "minimize", "Exit full screen")
        );
    }

    #[test]
    fn gpui_host_top_chrome_frame_generation_badge_tracks_checked_and_disabled() {
        use FrameGenerationStatus::{Generating, Off, Starting, WaitingForMotion};
        assert_eq!(
            frame_generation_badge(true, true, Generating),
            ("On", false)
        );
        assert_eq!(frame_generation_badge(false, true, Off), ("Off", false));
        assert_eq!(frame_generation_badge(false, false, Off), ("Off", true));
        assert_eq!(
            frame_generation_badge(true, false, Starting),
            ("Pending", true)
        );
        assert_eq!(
            frame_generation_badge(true, true, WaitingForMotion),
            ("Pending", false)
        );
    }

    #[test]
    fn gpui_host_top_chrome_selector_keys_map_to_the_popup_invokers() {
        assert_eq!(SelectorKind::Source.invoker(), "source");
        assert_eq!(SelectorKind::Output.invoker(), "output");
        assert_eq!(SelectorKind::Size.invoker(), "size");
        assert_eq!(SelectorKind::Rate.invoker(), "rate");
        assert_eq!(
            SelectorKind::from_invoker("gate-options"),
            None,
            "the qualification gate popup stays out of the selector surface"
        );
    }
}
