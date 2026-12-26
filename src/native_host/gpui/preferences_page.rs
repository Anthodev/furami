//! Preferences tab of the native inspector.
//!
//! The page holds playback preferences, diagnostic logging, update checks,
//! the saved-file reset intent, and a local
//! never-persisted "Technical details" disclosure. Persistence attention stays
//! outside the disclosure: a refusal, pending legacy migration, write
//! durability problem or startup restoration fault must be visible whatever
//! the disclosure state is.
//!
//! Identity rules:
//!
//! - "Show stream statistics" is the positive control: it is checked while
//!   the persisted `stats_hidden` preference is false, and a genuine toggle
//!   dispatches `set_stats_hidden` with the *rendered* checked value (checked
//!   means visible). Diagnostic logging dispatches the newly selected state.
//! - Both toggles are gated by a published snapshot and a non-closing
//!   session.
//! - Reset only asks the runtime for its existing confirmation decision; the
//!   token-checked dialog belongs to the mandatory-decision surface and is
//!   implemented nowhere in this file.
//! - Every dispatch re-checks the rendered popup identity and the current
//!   input/mandatory-dialog guards before handing the intent to
//!   `RuntimeCoordinator`; the returned `UiUpdate` goes through
//!   `HostState::consume`, so a projected refusal paints normally. An
//!   obsolete panel can neither toggle a replacement page nor request a
//!   reset.
//! - The disclosure is local UI state: it is never persisted, never implies a
//!   settings mutation, and does not change any projected fact.
//!
//! Host integration surface: the parent owns the settings popup panel, its
//! placement, scrolling, focus transfer and hit regions. [`PreferencesPage::new`]
//! creates the fixed focus handles, [`PreferencesPage::focus_targets`] feeds
//! the popup Tab chain in visual order, and [`paint`] renders the page body
//! for one rendered popup identity.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gpui::{
    AccessibleAction, App, ClickEvent, Context, Div, FocusHandle, Hsla, MouseButton,
    MouseDownEvent, Rgba, Role, ScrollHandle, SharedString, Stateful, Toggled,
    TransformationMatrix, WeakEntity, Window, canvas, div, point, prelude::*, px, radians,
};

use crate::ui::projection::Snapshot;

use super::{
    HostState, brume,
    chrome::Popup,
    companion_view::CompanionView,
    controls::{self, Activate, Activation, HitRegions},
    playback_menu::{self, MenuGroup, PlaybackMenu},
    settings_menu::{ControlFocus, leaf_caption, section_divider},
    top_chrome::FocusTarget,
};

/// Stable element identities, so the accessible names stay put across paints.
pub(super) const ROOT_ID: &str = "preferences-root";
pub(super) const ATTENTION_ID: &str = "preferencesAttention";
pub(super) const STATS_ID: &str = "preferencesStatsHidden";
pub(super) const LOGGING_ID: &str = "preferencesLoggingEnabled";
pub(super) const UPDATE_CHECK_ID: &str = "preferencesCheckUpdatesAtLaunch";
pub(super) const RESET_ID: &str = "preferencesReset";
pub(super) const DETAILS_ID: &str = "preferencesTechnicalDetails";
pub(super) const STATUS_ID: &str = "preferencesStatus";
pub(super) const STARTUP_ID: &str = "preferencesStartup";
pub(super) const PATH_ID: &str = "preferencesPath";
pub(super) const IMMEDIATE_ID: &str = "preferencesImmediate";

const LOGGING_NOTE: &str =
    "Write diagnostic logs and terminal output. Turning this off keeps existing logs.";
const UPDATE_CHECK_NOTE: &str = "Checks GitHub once when Furami starts.";
const RESET_NOTE: &str = "Clears saved source profiles and the last source. Keeps global preferences and the current capture.";
const DETAILS_LABEL: &str = "Technical details";

/// One runtime dispatch rendered by this page.
///
/// The value is captured at paint time. "Show stream statistics" is checked
/// while the published preference says visible, so a genuine toggle hides by
/// dispatching the rendered checked value as `hidden` (the next preference is
/// what the control already shows). Diagnostic logging dispatches the newly
/// selected state, and reset carries no token because the runtime owns the
/// pending decision identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Intent {
    SetStatsHidden { hidden: bool },
    SetLoggingEnabled { enabled: bool },
    SetCheckUpdatesAtLaunch { enabled: bool },
    RequestReset,
}

/// Facts the pure projection consumes, so the gates can be tested without a
/// live `HostState`.
struct PreferencesFacts<'a> {
    snapshot: Option<&'a Snapshot>,
    /// `ViewState::closing`, the host's own projected fact; the snapshot's
    /// `closing` is authoritative once one exists.
    closing: bool,
    /// `ViewState::stats_hidden`, the published persisted preference.
    stats_hidden: bool,
    /// `ViewState::logging_enabled`, the published persisted preference.
    logging_enabled: bool,
    check_updates_at_launch: Option<bool>,
    /// `ViewState::fullscreen`, the persisted window preference.
    fullscreen: bool,
    /// Local disclosure state, never persisted.
    expanded: bool,
}

/// The preferences page's rendered model. Every field is derived from the
/// frame's facts; a missing snapshot renders an honest empty/disabled page
/// instead of a fabricated ready state.
struct PreferencesModel {
    attention: String,
    stats_checked: bool,
    stats_enabled: bool,
    logging_checked: bool,
    logging_enabled_control: bool,
    update_check_checked: bool,
    update_check_enabled: bool,
    reset_enabled: bool,
    expanded: bool,
    status: String,
    startup_reason: String,
    path: String,
    /// `view.profile.live` plus the persisted window preference. `None` while
    /// no snapshot exists, so the page never invents volume or mute state.
    session: Option<String>,
}

impl PreferencesModel {
    fn project(facts: &PreferencesFacts<'_>) -> Self {
        let snapshot = facts.snapshot;
        let closing = facts.closing || snapshot.is_some_and(|view| view.closing);
        let editable = snapshot.is_some() && !closing;
        let settings = snapshot.map(|view| &view.settings);
        let path = settings
            .map(|settings| settings.path.clone())
            .unwrap_or_default();
        Self {
            attention: settings
                .map(|settings| settings.attention.clone())
                .unwrap_or_default(),
            // A genuine toggle dispatches `set_stats_hidden(!checked)`, so the
            // rendered checked value means visible.
            stats_checked: !facts.stats_hidden,
            stats_enabled: editable,
            logging_checked: facts.logging_enabled,
            logging_enabled_control: editable,
            update_check_checked: facts.check_updates_at_launch.unwrap_or(false),
            update_check_enabled: editable && facts.check_updates_at_launch.is_some(),
            // `!closing && settings.path.length > 0`.
            reset_enabled: !closing && !path.is_empty(),
            expanded: facts.expanded,
            status: settings
                .map(|settings| settings.status.clone())
                .unwrap_or_default(),
            startup_reason: settings
                .map(|settings| settings.startup_reason.clone())
                .unwrap_or_default(),
            path,
            session: snapshot.map(|view| {
                format!(
                    "Current session: volume {} % · mute {} · window {}",
                    view.live.volume_percent,
                    if view.live.muted {
                        "enabled"
                    } else {
                        "disabled"
                    },
                    if facts.fullscreen {
                        "full screen"
                    } else {
                        "windowed"
                    }
                )
            }),
        }
    }

    fn from_host(state: &HostState, expanded: bool) -> Self {
        let facts = PreferencesFacts {
            snapshot: state.view.snapshot.as_deref(),
            closing: state.view.closing,
            stats_hidden: state.view.stats_hidden,
            logging_enabled: state.view.logging_enabled,
            check_updates_at_launch: state.runtime.check_updates_at_launch(),
            fullscreen: state.view.fullscreen,
            expanded,
        };
        Self::project(&facts)
    }
}

impl HostState {
    /// Dispatch one preferences intent through the checked runtime intents.
    ///
    /// The surface must still be the rendered popup, the host must still
    /// accept input, and no mandatory decision may own the window; the
    /// rendered readiness/path gates are re-checked before the call. Valid but
    /// stale values still reach the runtime's own guard, whose refusal is
    /// projected through `consume`.
    fn preferences_dispatch(&mut self, popup: Popup, intent: Intent) -> bool {
        if self.chrome.popup() != Some(popup)
            || !self.accepts_input()
            || !self.view.close_dialog.is_empty()
        {
            return false;
        }
        let editable = self
            .view
            .snapshot
            .as_deref()
            .is_some_and(|view| !view.closing);
        let reset_ready = self
            .view
            .snapshot
            .as_deref()
            .is_some_and(|view| !view.closing && !view.settings.path.is_empty());
        match intent {
            Intent::SetStatsHidden { hidden } => {
                if !editable {
                    return false;
                }
                let update = self.runtime.set_stats_hidden(hidden);
                self.consume(update);
            }
            Intent::SetLoggingEnabled { enabled } => {
                if !editable {
                    return false;
                }
                let update = self.runtime.set_logging_enabled(enabled);
                self.consume(update);
            }
            Intent::SetCheckUpdatesAtLaunch { enabled } => {
                if !editable || self.runtime.check_updates_at_launch().is_none() {
                    return false;
                }
                let update = self.runtime.set_check_updates_at_launch(enabled);
                self.consume(update);
            }
            Intent::RequestReset => {
                if !reset_ready {
                    return false;
                }
                let update = self.runtime.request_reset();
                self.consume(update);
            }
        }
        true
    }
}

/// Fixed focus handles plus the local disclosure bit owned by the parent
/// view, so repaints keep one GPUI focus node per control.
pub(super) struct PreferencesPage {
    stats: ControlFocus,
    logging: ControlFocus,
    update_check: ControlFocus,
    reset: ControlFocus,
    details: ControlFocus,
    scroll: ScrollHandle,
    expanded: Rc<Cell<bool>>,
    /// Identity of the surface this page was last painted in. A replacement
    /// popup must not inherit the old page's disclosure state.
    surface: Cell<Option<Popup>>,
}

impl PreferencesPage {
    pub(super) fn new(cx: &mut Context<CompanionView>) -> Self {
        Self {
            stats: ControlFocus::new(cx),
            logging: ControlFocus::new(cx),
            update_check: ControlFocus::new(cx),
            reset: ControlFocus::new(cx),
            details: ControlFocus::new(cx),
            scroll: ScrollHandle::new(),
            expanded: Rc::new(Cell::new(false)),
            surface: Cell::new(None),
        }
    }

    pub(super) fn scroll(&self) -> &ScrollHandle {
        &self.scroll
    }

    /// Integration hook for the parent: collapse the disclosure when the
    /// settings section is left or its popup closes. The local state is never
    /// persisted.
    #[allow(dead_code, reason = "integration surface for parent-owned navigation")]
    pub(super) fn reset_disclosure(&self) {
        self.expanded.set(false);
        self.surface.set(None);
    }

    /// The page's Tab chain in paint order, skipping disabled controls. The
    /// disclosure itself is never disabled.
    pub(super) fn focus_targets(
        &self,
        state: &HostState,
        playback: &PlaybackMenu,
    ) -> Vec<FocusTarget> {
        let model = PreferencesModel::from_host(state, self.expanded.get());
        let mut targets = Vec::new();
        if model.stats_enabled {
            targets.push(self.stats.target(&self.scroll));
        }
        if model.logging_enabled_control {
            targets.push(self.logging.target(&self.scroll));
        }
        targets.extend(playback.focus_targets(state, MenuGroup::Application, &self.scroll));
        if model.update_check_enabled {
            targets.push(self.update_check.target(&self.scroll));
        }
        targets.extend(playback.focus_targets(state, MenuGroup::Update, &self.scroll));
        if model.reset_enabled {
            targets.push(self.reset.target(&self.scroll));
        }
        targets.push(self.details.target(&self.scroll));
        targets
    }
}

/// Render the Preferences page body for one rendered popup identity.
///
/// The caller places and scrolls the returned element inside the settings
/// panel; this function never maps, positions or focuses a window.
pub(super) fn paint(
    page: &PreferencesPage,
    playback: &mut PlaybackMenu,
    state: &Rc<RefCell<HostState>>,
    popup: Popup,
    regions: &HitRegions,
    window: &mut Window,
    cx: &mut Context<CompanionView>,
) -> Stateful<Div> {
    if page.surface.replace(Some(popup)) != Some(popup) {
        // A different popup owns the surface: the previous page is gone, so
        // its local disclosure cannot carry over.
        page.expanded.set(false);
        page.scroll.set_offset(point(px(0.), px(0.)));
    }
    let expanded = page.expanded.get();
    let model = {
        let state = state.borrow();
        PreferencesModel::from_host(&state, expanded)
    };
    let weak = cx.weak_entity();

    let stats_activate = model.stats_enabled.then(|| {
        preferences_activation(
            state,
            weak.clone(),
            popup,
            Intent::SetStatsHidden {
                hidden: model.stats_checked,
            },
        )
    });
    let logging_activate = model.logging_enabled_control.then(|| {
        preferences_activation(
            state,
            weak.clone(),
            popup,
            Intent::SetLoggingEnabled {
                enabled: !model.logging_checked,
            },
        )
    });
    let update_check_activate = model.update_check_enabled.then(|| {
        preferences_activation(
            state,
            weak.clone(),
            popup,
            Intent::SetCheckUpdatesAtLaunch {
                enabled: !model.update_check_checked,
            },
        )
    });
    let reset_activate = model
        .reset_enabled
        .then(|| preferences_activation(state, weak.clone(), popup, Intent::RequestReset));
    let details_activate = disclosure_activation(state, weak, popup, Rc::clone(&page.expanded));

    playback.reveal_update(&state.borrow(), page.scroll(), window, cx);
    let logs = playback_menu::paint(playback, state, popup, MenuGroup::Application, regions, cx);
    let updates = playback_menu::paint(playback, state, popup, MenuGroup::Update, regions, cx);
    let mut body = div()
        .id(ROOT_ID)
        .accessibility_id(ROOT_ID)
        .role(Role::Group)
        .aria_label("Preferences")
        .flex()
        .flex_col()
        .w_full();

    // Projected persistence attention: always outside the disclosure.
    if !model.attention.is_empty() {
        body = body.child(
            controls::status_card()
                .id(ATTENTION_ID)
                .accessibility_id(ATTENTION_ID)
                .role(Role::Label)
                .aria_label(model.attention.clone())
                .child(note_label(model.attention.clone(), Tone::Error))
                .w_full()
                .mb(px(brume::MENU_ITEM_GAP)),
        );
    }

    body = body
        .child(leaf_caption("Display").mt(px(16.)).mb(px(6.)))
        .child(
            toggle(
                STATS_ID,
                ("Show stream statistics", None),
                model.stats_checked,
                model.stats_enabled,
                &page.stats.handle,
                regions,
                stats_activate,
            )
            .child(page.stats.measure()),
        )
        .child(
            section_divider()
                .mt(px(12.))
                .pb(px(2.))
                .child(leaf_caption("Diagnostics")),
        )
        .child(
            toggle(
                LOGGING_ID,
                ("Diagnostic logging", Some(LOGGING_NOTE)),
                model.logging_checked,
                model.logging_enabled_control,
                &page.logging.handle,
                regions,
                logging_activate,
            )
            .child(page.logging.measure()),
        )
        .child(logs)
        .child(
            section_divider()
                .mt(px(12.))
                .pb(px(2.))
                .child(leaf_caption("Updates")),
        )
        .child(
            toggle(
                UPDATE_CHECK_ID,
                ("Check for updates at launch", Some(UPDATE_CHECK_NOTE)),
                model.update_check_checked,
                model.update_check_enabled,
                &page.update_check.handle,
                regions,
                update_check_activate,
            )
            .child(page.update_check.measure()),
        )
        .child(updates)
        .child(
            section_divider()
                .mt(px(14.))
                .child(
                    note_label(RESET_NOTE, Tone::Note)
                        .w_full()
                        .mb(px(brume::MENU_ITEM_GAP)),
                )
                .child(
                    controls::danger_button(
                        RESET_ID,
                        "Reset Settings…",
                        None,
                        model.reset_enabled,
                        regions,
                        reset_activate,
                    )
                    .h(px(brume::MENU_ROW_HEIGHT))
                    .when(model.reset_enabled, |button| {
                        button.track_focus(&page.reset.handle)
                    })
                    .aria_label("Reset the settings file with confirmation")
                    .debug_selector(|| RESET_ID.to_owned())
                    .child(page.reset.measure()),
                ),
        );

    body = body.child(
        disclosure_button(
            model.expanded,
            &page.details.handle,
            regions,
            details_activate,
        )
        .mt(px(brume::MENU_GROUP_GAP))
        .child(page.details.measure()),
    );

    if model.expanded {
        body = body.child(technical_details(&model).mt(px(brume::MENU_ITEM_GAP)));
    }

    body
}

/// Activation for one rendered toggle or the reset action: the popup identity
/// and the rendered value were captured at paint time. An accessibility
/// activation additionally requests chrome focus, like the other surfaces.
fn preferences_activation(
    state: &Rc<RefCell<HostState>>,
    view: WeakEntity<CompanionView>,
    popup: Popup,
    intent: Intent,
) -> Activate {
    let state = Rc::clone(state);
    Rc::new(move |source, _window, cx| {
        {
            let mut state = state.borrow_mut();
            if !state.preferences_dispatch(popup, intent) {
                return;
            }
            state.focus_intent |= source == Activation::Accessibility;
        }
        let _ = view.update(cx, |_, cx| cx.notify());
    })
}

/// The disclosure is local UI state, so its activation only checks that the
/// panel it was painted in still owns the surface; it never touches runtime
/// state.
fn disclosure_activation(
    state: &Rc<RefCell<HostState>>,
    view: WeakEntity<CompanionView>,
    popup: Popup,
    expanded: Rc<Cell<bool>>,
) -> Activate {
    let state = Rc::clone(state);
    Rc::new(move |_, _window, cx| {
        {
            let state = state.borrow();
            if state.chrome.popup() != Some(popup)
                || !state.accepts_input()
                || !state.view.close_dialog.is_empty()
            {
                return;
            }
            expanded.set(!expanded.get());
        }
        let _ = view.update(cx, |_, cx| cx.notify());
    })
}

/// Full-row activation: the trailing track is visual only, and the optional
/// supporting text explains the same action rather than adding a hit target.
fn toggle(
    id: &'static str,
    (label_text, description): (&'static str, Option<&'static str>),
    checked: bool,
    enabled: bool,
    focus: &FocusHandle,
    regions: &HitRegions,
    activate: Option<Activate>,
) -> Stateful<Div> {
    let label_color = if enabled {
        brume::FOREGROUND
    } else {
        brume::DISABLED_TEXT
    };
    // Paint the same switch as Frame generation without changing the existing
    // checkbox role or its input, focus, and checked-state contract.

    let mut row = div()
        .id(id)
        .accessibility_id(id)
        .debug_selector(move || id.to_owned())
        .relative()
        .w_full()
        .min_h(px(brume::MENU_ROW_HEIGHT))
        .flex()
        .items_start()
        .gap(px(brume::MENU_ROW_INSET))
        .px(px(4.))
        .py(px(6.))
        .border_1()
        .border_color(gpui::transparent_black())
        .rounded(px(7.))
        .role(Role::CheckBox)
        .aria_label(label_text)
        .when_some(description, |row, text| row.aria_description(text))
        .aria_toggled(if checked {
            Toggled::True
        } else {
            Toggled::False
        })
        .tab_stop(enabled)
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(15.))
                        .line_height(px(22.))
                        .font_weight(brume::FONT_WEIGHT_STRONG)
                        .text_color(label_color)
                        .child(SharedString::new_static(label_text)),
                )
                .children(description.map(|text| {
                    note_label(text, Tone::Note)
                        .mt(px(3.))
                        .when(!enabled, |note| note.text_color(brume::DISABLED_TEXT))
                })),
        )
        .child(controls::switch_track(checked, enabled));

    if enabled {
        let focus_for_press = focus.clone();
        let press = move |_: &MouseDownEvent, window: &mut Window, cx: &mut App| {
            focus_for_press.focus(window, cx);
        };
        row = row
            .track_focus(focus)
            .cursor_pointer()
            .hover(|style| style.bg(brume::CONTROL_HOVER))
            .active(|style| style.bg(brume::CONTROL_PRESSED))
            .focus_visible(|style| style.border_color(brume::MENU_FOCUS))
            .on_mouse_down(MouseButton::Left, press)
            .child(hit_layer(regions));
        if let Some(activate) = activate {
            row = with_activation(row, activate);
        }
    }
    row
}

/// Disclosure button with the chevron as its trailing icon: sentence-case
/// label, compact hit area, visible focus ring and real hover/press.
fn disclosure_button(
    expanded: bool,
    focus: &FocusHandle,
    regions: &HitRegions,
    activate: Activate,
) -> Stateful<Div> {
    let description = if expanded {
        "Collapse technical details"
    } else {
        "Expand technical details"
    };
    with_activation(
        div()
            .id(DETAILS_ID)
            .debug_selector(|| DETAILS_ID.to_owned())
            .accessibility_id(DETAILS_ID)
            .relative()
            .w_full()
            .h(px(brume::MENU_ROW_HEIGHT))
            .px(px(brume::MENU_ROW_INSET))
            .flex()
            .items_center()
            .gap(px(brume::GAP_SMALL))
            .rounded(px(brume::RADIUS_SURFACE))
            .border_1()
            .border_color(gpui::transparent_black())
            .text_size(px(15.))
            .text_color(brume::FOREGROUND)
            .role(Role::Button)
            .aria_label(DETAILS_LABEL)
            .aria_description(description)
            .aria_expanded(expanded)
            .tab_stop(true)
            .track_focus(focus)
            .focus_visible(|style| style.border_2().border_color(brume::MENU_FOCUS))
            .hover(|style| style.bg(brume::CONTROL_HOVER))
            .active(|style| style.bg(brume::CONTROL_PRESSED))
            .cursor_pointer()
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(SharedString::new_static(DETAILS_LABEL)),
            )
            .child(glyph_flipped(
                brume::icon("chevron-down"),
                brume::ICON_SIZE,
                brume::TERTIARY,
                expanded,
            ))
            .child(hit_layer(regions)),
        activate,
    )
}

/// The expanded disclosure body: persisted saved-settings facts, then the
/// current-session line. Labels are plain text; the path is never parsed.
fn technical_details(model: &PreferencesModel) -> Div {
    let mut body = controls::status_card()
        .bg(brume::DETAILS_SURFACE)
        .px(px(brume::MENU_ROW_INSET))
        .py(px(brume::GAP_SMALL))
        .flex()
        .flex_col()
        .gap(px(brume::GAP_SMALL))
        .w_full()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(0.))
                .w_full()
                .child(note_strong_label("Saved settings"))
                .child(
                    note_label(model.status.clone(), Tone::Note)
                        .id(STATUS_ID)
                        .debug_selector(|| STATUS_ID.to_owned())
                        .accessibility_id(STATUS_ID)
                        .role(Role::Label)
                        .aria_label(model.status.clone())
                        .w_full(),
                ),
        );

    if !model.startup_reason.is_empty() {
        body = body.child(
            div()
                .flex()
                .flex_col()
                .gap(px(0.))
                .w_full()
                .child(note_strong_label("Startup restoration"))
                .child(
                    note_label(model.startup_reason.clone(), Tone::Note)
                        .id(STARTUP_ID)
                        .accessibility_id(STARTUP_ID)
                        .role(Role::Label)
                        .aria_label(model.startup_reason.clone())
                        .w_full(),
                ),
        );
    }

    if !model.path.is_empty() {
        body = body.child(
            div()
                .flex()
                .flex_col()
                .gap(px(0.))
                .w_full()
                .child(note_strong_label("Settings file"))
                .child(
                    note_label(model.path.clone(), Tone::Note)
                        .id(PATH_ID)
                        .accessibility_id(PATH_ID)
                        .role(Role::Label)
                        .aria_label(model.path.clone())
                        .w_full(),
                ),
        );
    }

    if let Some(session) = &model.session {
        body = body.child(
            note_label(session.clone(), Tone::Secondary)
                .id(IMMEDIATE_ID)
                .accessibility_id(IMMEDIATE_ID)
                .role(Role::Label)
                .aria_label(session.clone())
                .w_full(),
        );
    }

    body
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    Note,
    Secondary,
    Error,
}

/// Plain-text Brume label in the note, secondary or error variant. GPUI text is
/// never interpreted as markup, so persistence status, paths and startup
/// reasons paint directly.
fn note_label(text: impl Into<SharedString>, tone: Tone) -> Div {
    let text: SharedString = text.into();
    let (size, color) = match tone {
        Tone::Note | Tone::Secondary => (13., brume::SECONDARY),
        Tone::Error => (brume::FONT_SIZE, brume::ERROR),
    };
    div()
        .text_size(px(size))
        .line_height(px(19.))
        .font_weight(brume::FONT_WEIGHT_NORMAL)
        .text_color(color)
        .child(text)
}

fn note_strong_label(text: impl Into<SharedString>) -> Div {
    note_label(text, Tone::Note).font_weight(brume::FONT_WEIGHT_STRONG)
}

/// One bundled SVG glyph painted at its stable asset path, like every other
/// Brume control (the pinned GPUI `Svg` element hashes and copies bytes per
/// frame). The optional 180° rotation is applied around the icon centre and
/// only affects painting, never layout or hit testing.
fn glyph_flipped(
    icon: Option<brume::Icon>,
    size: f32,
    tint: Rgba,
    flipped: bool,
) -> impl IntoElement {
    let color: Hsla = tint.into();
    canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            let Some(icon) = icon else {
                return;
            };
            let path = SharedString::new_static(icon.path);
            let mut transformation = TransformationMatrix::unit();
            if flipped {
                let center = bounds.center();
                let scale_factor = window.scale_factor();
                transformation = transformation
                    .translate(center.scale(scale_factor))
                    .rotate(radians(std::f32::consts::PI))
                    .translate(center.scale(-scale_factor));
            }
            if let Err(error) =
                window.paint_svg(bounds, path, Some(icon.bytes), transformation, color, cx)
            {
                tracing::warn!(event_code = "gpui_svg_paint", %error, path = icon.path);
            }
        },
    )
    .size(px(size))
}

/// Transparent full-bleed prepaint listener recording the rendered rectangle,
/// so the companion's X input region names the pixels GPUI committed.
fn hit_layer(regions: &HitRegions) -> impl IntoElement {
    let regions = regions.clone();
    canvas(move |bounds, _, _| regions.record(bounds), |_, _, _, _| {})
        .absolute()
        .inset_0()
}

/// Wire pointer/keyboard click and the AT-SPI `Click` action to one dispatch,
/// matching the shared control primitive.
fn with_activation(element: Stateful<Div>, activate: Activate) -> Stateful<Div> {
    let pointer = activate.clone();
    let accessibility = activate;
    element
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
    use super::{PreferencesFacts, PreferencesModel};
    use crate::ui::projection::{
        Diagnostics, Live, Output, Recovery, SessionKind, Settings, Snapshot,
    };

    fn snapshot(closing: bool) -> Snapshot {
        Snapshot {
            schema: 2,
            session_kind: SessionKind::Capture,
            state_token: "state:1".into(),
            generation: "7".into(),
            product_phase: "Active".into(),
            gate_phase: "Ready".into(),
            paused: false,
            opening: false,
            closing,
            can_edit_selection: true,
            can_restart: false,
            can_reconnect: false,
            can_toggle_pause: true,
            can_set_gain: true,
            selection_revision: "1".into(),
            selection: None,
            applied: None,
            last_valid: None,
            live: Live {
                volume_percent: 65,
                muted: true,
                ..Default::default()
            },
            stream_stats: None,
            catalog: Default::default(),
            renderer: Default::default(),
            output: Output {
                revision: "1".into(),
                ..Default::default()
            },
            recovery: Recovery::default(),
            settings: Settings {
                status: "Saved".into(),
                attention: "Settings file refused".into(),
                path: "/tmp/furami/settings.json".into(),
                refused: true,
                startup_reason: "Restored the last source".into(),
                close_dialog: String::new(),
                reset_token: "9".into(),
            },
            diagnostics: Diagnostics {
                status: "Healthy",
                path: String::new(),
                message: "",
                has_problem: false,
                dropped_events: "0".into(),
                oversized_records: "0".into(),
                oversized_reports: "0".into(),
                folder_state: "Idle",
            },
            frame_generation: super::super::frame_generation::test_projection(),
            intent_error: None,
        }
    }

    fn facts<'a>(snapshot: Option<&'a Snapshot>) -> PreferencesFacts<'a> {
        PreferencesFacts {
            snapshot,
            closing: false,
            stats_hidden: false,
            logging_enabled: false,
            check_updates_at_launch: Some(true),
            fullscreen: false,
            expanded: false,
        }
    }

    #[test]
    fn statistics_toggle_is_positive_and_dispatches_the_rendered_checked_state() {
        let snapshot = snapshot(false);
        let mut facts = facts(Some(&snapshot));
        // Published preference is "shown": the positive control is checked,
        // and a genuine toggle dispatches exactly the rendered checked value
        // (`hidden = true` to hide).
        let model = PreferencesModel::project(&facts);
        assert!(model.stats_checked);
        assert!(model.stats_enabled);

        // Hidden preference: the control renders unchecked and a genuine
        // toggle dispatches `hidden = false` (show), again the rendered value.
        facts.stats_hidden = true;
        let model = PreferencesModel::project(&facts);
        assert!(!model.stats_checked);
        assert!(model.stats_enabled);
    }

    #[test]
    fn preferences_controls_require_a_snapshot_and_a_non_closing_session() {
        let mut without = facts(None);
        without.stats_hidden = true;
        without.logging_enabled = true;
        let model = PreferencesModel::project(&without);
        assert!(!model.stats_enabled);
        assert!(!model.logging_enabled_control);
        assert!(!model.reset_enabled);
        assert!(model.session.is_none(), "no fabricated session values");
        assert!(model.attention.is_empty());
        assert!(model.path.is_empty());

        let closing = snapshot(true);
        let model = PreferencesModel::project(&facts(Some(&closing)));
        assert!(!model.stats_enabled);
        assert!(!model.logging_enabled_control);
        assert!(
            !model.reset_enabled,
            "closing disables reset even with a persisted path"
        );
    }

    #[test]
    fn update_check_switch_projects_opt_out_and_is_disabled_after_refusal() {
        let open = snapshot(false);
        let mut facts = facts(Some(&open));
        let model = PreferencesModel::project(&facts);
        assert!(model.update_check_checked);
        assert!(model.update_check_enabled);

        facts.check_updates_at_launch = Some(false);
        let model = PreferencesModel::project(&facts);
        assert!(!model.update_check_checked);
        assert!(model.update_check_enabled);

        facts.check_updates_at_launch = None;
        let model = PreferencesModel::project(&facts);
        assert!(!model.update_check_checked);
        assert!(!model.update_check_enabled);

        facts.check_updates_at_launch = Some(true);
        facts.closing = true;
        assert!(!PreferencesModel::project(&facts).update_check_enabled);
    }

    #[test]
    fn attention_and_saved_settings_are_independent_of_the_disclosure() {
        let snapshot = snapshot(false);
        for expanded in [false, true] {
            let mut facts = facts(Some(&snapshot));
            facts.expanded = expanded;
            let model = PreferencesModel::project(&facts);
            assert_eq!(model.attention, "Settings file refused");
            assert_eq!(model.status, "Saved");
            assert_eq!(model.startup_reason, "Restored the last source");
            assert_eq!(model.path, "/tmp/furami/settings.json");
            assert_eq!(model.expanded, expanded);
        }
    }

    #[test]
    fn reset_is_enabled_only_with_a_persisted_path() {
        let mut empty = snapshot(false);
        empty.settings.path.clear();
        let model = PreferencesModel::project(&facts(Some(&empty)));
        assert!(!model.reset_enabled);

        let mut with_path = snapshot(false);
        with_path.settings.path = "/tmp/settings.json".into();
        let model = PreferencesModel::project(&facts(Some(&with_path)));
        assert!(model.reset_enabled);
    }

    #[test]
    fn session_line_matches_the_join() {
        let snapshot = snapshot(false);
        let model = PreferencesModel::project(&facts(Some(&snapshot)));
        assert_eq!(
            model.session.as_deref(),
            Some("Current session: volume 65 % · mute enabled · window windowed")
        );

        let mut facts = facts(Some(&snapshot));
        facts.fullscreen = true;
        let model = PreferencesModel::project(&facts);
        assert_eq!(
            model.session.as_deref(),
            Some("Current session: volume 65 % · mute enabled · window full screen")
        );
    }
}
