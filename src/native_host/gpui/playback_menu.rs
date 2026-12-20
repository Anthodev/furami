//! Brume Capture root menu for the GPUI frontend.
//!
//! The menu presents a phase above verified playback metadata, followed by
//! Playback (Pause/Resume, Restart, Reconnect, Open and Close), Application
//! (Settings and logs) and Update (available release and manual check).
//! The settings index and its sections are not implemented here;
//! Settings activation is handed to the parent through one callback so this
//! file never fabricates a page.
//!
//! Identity rules:
//!
//! - Each row is built with the *rendered* projection: the pausable attempt
//!   comes from [`HostState::action`], Restart and Reconnect bind
//!   `ViewState::restart_generation` (`UiUpdate::restart_generation`, the token
//!   the runtime gate consumes for restart/reconnect), and Close binds
//!   `ViewState::generation` (`UiUpdate::generation`, the token close dispatch
//!   uses). The snapshot's `generation` string is a UI guard only and is never
//!   used as a dispatch token.
//! - Every dispatch re-checks the rendered popup identity and the current
//!   runtime guards before handing the intent to `RuntimeCoordinator`; the
//!   returned `UiUpdate` goes through `HostState::consume`.
//!
//! Host projection consumed here: `ViewState::{generation,
//! restart_generation, can_restart, logging_enabled}`, all carried from the
//! same `UiUpdate`. `ViewState::attempt` is filtered to native-lifecycle
//! phases and must not stand in for the Close generation.
//!
//! Host integration surface: the parent owns the native panel, its placement,
//! focus transfer and hit regions. [`PlaybackMenu::new`] creates the fixed
//! per-row focus handles, [`PlaybackMenu::focus_targets`] feeds the popup Tab
//! chain, and [`paint`] renders the panel content.

use std::{cell::RefCell, rc::Rc};

use gpui::{
    Context, Div, FocusHandle, Pixels, Rgba, Role, ScrollHandle, SharedString, Stateful,
    WeakEntity, Window, div, point, prelude::*, px, rgb,
};

use crate::{
    app::gate::GatePhase,
    domain::state::AttemptId,
    ui::projection::{Live, Snapshot},
};

use super::{
    Action, HostState, brume,
    chrome::Popup,
    companion_view::CompanionView,
    controls::{self, Activate, Activation, HitRegions, rate_fps},
    top_chrome::{FocusTarget, apply_reveal},
    updates::{EXTERNAL_LINK_ICON, Offer, Status as UpdateStatus, Ticket, UPDATE_ICON},
};

/// Stable element identities, so the accessible names stay put across paints.
pub(super) const ROOT_ID: &str = "menu-root";
pub(super) const SUBTITLE_ID: &str = "menuSubtitle";
pub(super) const PAUSE_ID: &str = "menuPauseResume";
pub(super) const RESTART_ID: &str = "menuRestart";
pub(super) const RECONNECT_ID: &str = "menuReconnect";
pub(super) const OPEN_ID: &str = "menuOpenCapture";
pub(super) const SETTINGS_ID: &str = "menuSettings";
pub(super) const CHECK_UPDATES_ID: &str = "menuCheckUpdates";
pub(super) const UPDATE_STATUS_ID: &str = "menuUpdateStatus";
pub(super) const UPDATE_RELEASE_ID: &str = "menuUpdateRelease";
pub(super) const UPDATE_HINT_ID: &str = "menuUpdateHint";
const UPDATE_HINT: &str = "Or use your configured updater.";
pub(super) const LOGS_ID: &str = "menuOpenLogs";
pub(super) const CLOSE_ID: &str = "menuCloseCapture";

/// Per-paint values the host supplies for this panel.
pub(super) struct MenuInputs<'a> {
    /// The popup epoch/identity this panel was rendered for.
    pub(super) popup: Popup,
    pub(super) height: Pixels,
    /// Opens the settings index; the parent owns that navigation.
    pub(super) on_settings: &'a Activate,
}

/// Facts the pure projection consumes, so the gates can be tested without a
/// live `HostState`.
struct MenuFacts<'a> {
    qualification: bool,
    can_open: bool,
    can_restart: bool,
    restart_generation: u64,
    /// `ViewState::generation`, the Close row's dispatch token.
    native_generation: u64,
    pause: Option<(AttemptId, bool)>,
    phase: GatePhase,
    paused: bool,
    closing: bool,
    snapshot: Option<&'a Snapshot>,
    logging_enabled: bool,
    update_status: UpdateStatus,
    update_offer: Option<(Ticket, &'a Offer)>,
}

/// The Capture root menu's rendered model. Visibility and enablement come from
/// the runtime gates; `*_generation` fields are the exact tokens the row binds.
struct MenuModel {
    title: &'static str,
    version: &'static str,
    phase: String,
    metadata: String,
    /// Colour of the status card's playback-state dot.
    indicator: Rgba,
    paused: bool,
    pause: Option<(AttemptId, bool)>,
    show_restart: bool,
    restart_generation: u64,
    restart_enabled: bool,
    reconnect_visible: bool,
    reconnect_generation: u64,
    reconnect_enabled: bool,
    open_visible: bool,
    settings_visible: bool,
    update_status: UpdateStatus,
    update_offer: Option<(Ticket, Offer)>,
    logs_visible: bool,
    logs_enabled: bool,
    close_generation: u64,
    close_enabled: bool,
    close_accent: bool,
    close_label: &'static str,
}

impl MenuModel {
    fn project(facts: &MenuFacts<'_>) -> Self {
        let snapshot = facts.snapshot;
        let closing = snapshot.map_or(facts.closing, |snapshot| snapshot.closing);
        let reconnect_visible = snapshot.is_some_and(|snapshot| snapshot.can_reconnect);
        let logs_visible = !facts.qualification && snapshot.is_some() && facts.logging_enabled;
        let paused = snapshot.map_or(facts.paused, |snapshot| snapshot.paused);
        let phase = snapshot.map_or_else(
            || super::phase_name(facts.phase).to_owned(),
            |snapshot| snapshot.product_phase.clone(),
        );
        Self {
            title: if facts.qualification {
                "Qualification video"
            } else {
                "Furami"
            },
            version: env!("CARGO_PKG_VERSION"),
            phase: product_phase_text(&phase).to_owned(),
            // The runtime uses placeholder Live labels when neither verified
            // selection exists. A phase is enough in that state.
            metadata: snapshot
                .filter(|snapshot| snapshot.applied.is_some() || snapshot.last_valid.is_some())
                .map_or_else(String::new, |snapshot| playback_metadata(&snapshot.live)),
            indicator: playback_indicator(&phase, paused),
            paused,
            pause: facts.pause,
            // Restart is hidden for the qualification video.
            show_restart: !facts.qualification,
            // The dispatch token is `UiUpdate.restart_generation`, the same
            // token the runtime's restart gate consumes.
            restart_generation: facts.restart_generation,
            restart_enabled: !facts.qualification && facts.can_restart,
            reconnect_visible,
            // Reconnect shares the restart token (`reconnectCapture`).
            reconnect_generation: facts.restart_generation,
            // Enabled while the session can reconnect and no close is in
            // flight (`canReconnect && !closing`).
            reconnect_enabled: reconnect_visible && !closing,
            // `openable && !canReconnect`; `openable` is the projected
            // `UiUpdate.can_open`, carried by `ViewState`, not the snapshot.
            open_visible: facts.can_open && !reconnect_visible,
            settings_visible: !facts.qualification,
            update_status: facts.update_status,
            update_offer: facts
                .update_offer
                .map(|(ticket, offer)| (ticket, offer.clone())),
            logs_visible,
            // The entry exists only while logging is opted in; once shown it
            // stays available without capture and with an unavailable sink,
            // and only an in-flight preparation or the close disables it.
            logs_enabled: logs_visible
                && !closing
                && snapshot
                    .is_some_and(|snapshot| snapshot.diagnostics.folder_state != "Preparing"),
            // `closeCapture()` dispatches with the projected native
            // generation, not the state-identity restart token.
            close_generation: facts.native_generation,
            close_enabled: !closing,
            // A paused capture is still open. This affects ink only, never dispatch.
            close_accent: !facts.qualification
                && !closing
                && matches!(
                    phase.as_str(),
                    "Active" | "PausePending" | "Paused" | "ErrorWithActiveRestored"
                ),
            close_label: if facts.qualification {
                "Close qualification"
            } else {
                "Close capture"
            },
        }
    }

    fn from_host(state: &HostState) -> Self {
        let pause = match state.action() {
            Some(Action::TogglePause(attempt, paused)) => Some((attempt, paused)),
            _ => None,
        };
        let facts = MenuFacts {
            qualification: matches!(state.runtime, super::RuntimeCoordinator::Qualification(_)),
            can_open: state.view.can_open,
            can_restart: state.view.can_restart,
            restart_generation: state.view.restart_generation,
            native_generation: state.view.generation,
            pause,
            phase: state.view.phase,
            paused: state.view.paused,
            closing: state.view.closing,
            snapshot: state.view.snapshot.as_deref(),
            logging_enabled: state.view.logging_enabled,
            update_status: state.updates.status(),
            update_offer: state.updates.offer(),
        };
        Self::project(&facts)
    }

    fn pause_enabled(&self) -> bool {
        self.pause.is_some()
    }
}

/// Display-only product phase vocabulary. Unknown tokens are shown verbatim;
/// this never decides action legality.
fn product_phase_text(phase: &str) -> &str {
    match phase {
        "Idle" => "No capture",
        "Stopped" => "Capture stopped",
        "Active" => "Playing",
        "Paused" => "Playback paused",
        "PausePending" => "Pausing…",
        "Validating" => "Validating…",
        "ClosingOld" => "Closing media…",
        "ApplyingTreatments" => "Applying treatments…",
        "RestoringTreatments" => "Restoring treatments…",
        "OpeningCandidate" => "Opening source…",
        "CleaningFailedCandidate" => "Cleaning up after failure…",
        "ValidatingPrior" => "Validating previous session…",
        "OpeningRestore" => "Restoring media…",
        "CleaningFailedRestore" => "Cleaning up after failure…",
        "ValidatingResume" => "Validating resume…",
        "ClosingResume" => "Closing for resume…",
        "OpeningResume" => "Resuming playback…",
        "CleaningFailedResume" => "Cleaning up after failure…",
        "ErrorWithActiveRestored" => "Error — capture restored",
        "ErrorWithoutActive" => "Error — no active capture",
        "Disconnected" => "Capture disconnected",
        "Recovering" => "Recovering…",
        "SelectionRequired" => "Source required",
        "Stopping" => "Stopping…",
        "ShutdownReady" => "Shutdown complete",
        other => other,
    }
}

/// Only projected live source, size, and rate. The card paints no metadata
/// line when the projection has none.
fn playback_metadata(live: &Live) -> String {
    [
        live.source_label.clone(),
        live.size_label.clone(),
        if live.rate_label.is_empty() {
            String::new()
        } else {
            rate_fps(&live.rate_label)
        },
    ]
    .into_iter()
    .filter(|label| !label.is_empty())
    .collect::<Vec<_>>()
    .join(" · ")
}

/// The phase dot is display-only; it never decides action legality.
fn playback_indicator(product_phase: &str, paused: bool) -> Rgba {
    match product_phase {
        "Idle" | "Stopped" | "ShutdownReady" | "QuitReady" => brume::OVERLAY1,
        "Disconnected" | "ErrorWithoutActive" | "ErrorWithActiveRestored" | "Failed" => {
            brume::ERROR
        }
        _ if paused || product_phase == "Paused" => brume::PLAYBACK_PAUSED,
        "Active" => brume::PLAYBACK_ACTIVE,
        _ => brume::ACCENT,
    }
}

/// One row of the Capture root menu, in paint order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MenuRow {
    Pause,
    Restart,
    Reconnect,
    Open,
    Close,
    Settings,
    Logs,
    UpdateRelease,
    CheckUpdates,
    UpdateStatus,
}

/// A labelled group of the root menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MenuGroup {
    Playback,
    Application,
    Update,
}

impl MenuGroup {
    fn label(self) -> &'static str {
        match self {
            Self::Playback => "PLAYBACK",
            Self::Application => "APPLICATION",
            Self::Update => "UPDATE",
        }
    }
}

/// Visible rows in paint and Tab order. Disabled actions keep their place.
fn menu_sections(model: &MenuModel) -> Vec<(MenuGroup, Vec<MenuRow>)> {
    let mut playback = vec![MenuRow::Pause];
    if model.show_restart {
        playback.push(MenuRow::Restart);
    }
    if model.reconnect_visible {
        playback.push(MenuRow::Reconnect);
    }
    if model.open_visible {
        playback.push(MenuRow::Open);
    }
    playback.push(MenuRow::Close);
    let mut sections = vec![(MenuGroup::Playback, playback)];
    if model.settings_visible {
        let mut application = vec![MenuRow::Settings];
        if model.logs_visible {
            application.push(MenuRow::Logs);
        }
        sections.push((MenuGroup::Application, application));

        let mut update = Vec::new();
        if model.update_offer.is_some() {
            update.push(MenuRow::UpdateRelease);
        }
        update.push(MenuRow::CheckUpdates);
        if model.update_status != UpdateStatus::Idle {
            update.push(MenuRow::UpdateStatus);
        }
        sections.push((MenuGroup::Update, update));
    }
    sections
}

// GPUI's ScrollHandle indexes direct children only. Rendering and focus
// traversal share this order, including the non-focusable captions.
enum MenuItem {
    Caption(MenuGroup, bool),
    Row(MenuRow, bool),
}

fn menu_items(model: &MenuModel) -> impl Iterator<Item = (usize, MenuItem)> {
    menu_sections(model)
        .into_iter()
        .enumerate()
        .flat_map(|(section, (group, rows))| {
            std::iter::once(MenuItem::Caption(group, section == 0)).chain(
                rows.into_iter()
                    .enumerate()
                    .map(|(index, row)| MenuItem::Row(row, index > 0)),
            )
        })
        .enumerate()
        .map(|(index, item)| (index + 1, item)) // The header is child 0.
}

/// One rendered row dispatch. Every variant carries the value rendered when
/// the row was built, never a freshly fetched one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Intent {
    TogglePause { attempt: AttemptId, paused: bool },
    Restart { generation: u64 },
    Reconnect { generation: u64 },
    Open,
    OpenLogs,
    Close { generation: u64 },
}

impl HostState {
    pub(super) fn can_dispatch_playback_menu(&self, popup: Popup) -> bool {
        self.chrome.popup() == Some(popup)
            && self.accepts_input()
            && self.view.close_dialog.is_empty()
    }

    /// Dispatch one menu intent through the checked runtime intents.
    ///
    /// The surface must still be the rendered popup and the host must still
    /// accept input; stale generations then reach the runtime's own guard and
    /// their refusal is projected through `consume`.
    fn playback_menu_dispatch(&mut self, popup: Popup, intent: Intent) -> bool {
        if !self.can_dispatch_playback_menu(popup) {
            return false;
        }
        match intent {
            // The same guarded path as the gate ribbon: re-verifies the
            // rendered action before toggling and consumes the update.
            Intent::TogglePause { attempt, paused } => {
                self.activate(Action::TogglePause(attempt, paused))
            }
            Intent::Restart { generation } => {
                let update = self.runtime.restart(generation);
                self.consume(update);
            }
            Intent::Reconnect { generation } => {
                let update = self.runtime.reconnect(generation);
                self.consume(update);
            }
            Intent::Open => {
                let update = self.runtime.open();
                self.consume(update);
            }
            Intent::OpenLogs => {
                let update = self.runtime.open_log_folder();
                self.consume(update);
            }
            Intent::Close { generation } => {
                let update = self.runtime.close(generation);
                self.consume(update);
            }
        }
        true
    }
}

/// Fixed per-row focus handles owned by the parent view, so Pause↔Resume and
/// every conditional row keep one mutable GPUI focus node.
pub(super) struct PlaybackMenu {
    pause: FocusHandle,
    restart: FocusHandle,
    reconnect: FocusHandle,
    open: FocusHandle,
    settings: FocusHandle,
    check_updates: FocusHandle,
    update_release: FocusHandle,
    logs: FocusHandle,
    close: FocusHandle,
    had_offer: bool,
    scroll: ScrollHandle,
    last_popup: Option<Popup>,
}

impl PlaybackMenu {
    pub(super) fn new(cx: &mut Context<CompanionView>) -> Self {
        Self {
            pause: cx.focus_handle(),
            restart: cx.focus_handle(),
            reconnect: cx.focus_handle(),
            open: cx.focus_handle(),
            settings: cx.focus_handle(),
            check_updates: cx.focus_handle(),
            update_release: cx.focus_handle(),
            logs: cx.focus_handle(),
            close: cx.focus_handle(),
            had_offer: false,
            scroll: ScrollHandle::new(),
            last_popup: None,
        }
    }

    /// The popup's Tab chain in paint order, skipping hidden and disabled
    /// rows.
    pub(super) fn focus_targets(&self, state: &HostState) -> Vec<FocusTarget> {
        self.targets(&MenuModel::from_host(state)).collect()
    }

    fn targets(&self, model: &MenuModel) -> impl Iterator<Item = FocusTarget> {
        menu_items(model).filter_map(|(index, item)| {
            let MenuItem::Row(row, _) = item else {
                return None;
            };
            let handle = match row {
                MenuRow::Pause if model.pause_enabled() => &self.pause,
                MenuRow::Restart if model.restart_enabled => &self.restart,
                MenuRow::Reconnect if model.reconnect_enabled => &self.reconnect,
                MenuRow::Open => &self.open,
                MenuRow::Settings => &self.settings,
                MenuRow::CheckUpdates => &self.check_updates,
                MenuRow::UpdateRelease => &self.update_release,
                MenuRow::Logs if model.logs_enabled => &self.logs,
                MenuRow::Close if model.close_enabled => &self.close,
                _ => return None,
            };
            Some(FocusTarget::scroll_item(handle, &self.scroll, index))
        })
    }

    fn reveal_focus(&mut self, popup: Popup, model: &MenuModel, window: &Window) {
        let opening = self.last_popup != Some(popup);
        if opening {
            self.last_popup = Some(popup);
            self.scroll.set_offset(point(px(0.), px(0.)));
        }
        // A manual check can insert or remove a card above the focused button.
        if opening || self.had_offer != model.update_offer.is_some() {
            self.had_offer = model.update_offer.is_some();
            if let Some(target) = self
                .targets(model)
                .find(|target| target.handle.is_focused(window))
            {
                apply_reveal(&target);
            }
        }
    }
}

/// Render the Capture root menu content. The caller places it in the owned
/// panel; this function never maps, positions or focuses a window.
pub(super) fn paint(
    menu: &mut PlaybackMenu,
    state: &Rc<RefCell<HostState>>,
    inputs: &MenuInputs<'_>,
    regions: &HitRegions,
    window: &Window,
    cx: &mut Context<CompanionView>,
) -> Stateful<Div> {
    let model = {
        let state = state.borrow();
        MenuModel::from_host(&state)
    };
    let weak = cx.weak_entity();
    let popup = inputs.popup;
    menu.reveal_focus(popup, &model, window);
    let pause_enabled = model.pause_enabled();

    let pause_label = if model.paused { "Resume" } else { "Pause" };
    let pause_icon = brume::icon(if model.paused { "play" } else { "pause" });
    let pause_activate = model.pause.map(|(attempt, paused)| {
        menu_activation(
            state,
            weak.clone(),
            popup,
            Intent::TogglePause { attempt, paused },
        )
    });

    let restart_activate = model.restart_enabled.then(|| {
        menu_activation(
            state,
            weak.clone(),
            popup,
            Intent::Restart {
                generation: model.restart_generation,
            },
        )
    });

    let reconnect_activate = model.reconnect_enabled.then(|| {
        menu_activation(
            state,
            weak.clone(),
            popup,
            Intent::Reconnect {
                generation: model.reconnect_generation,
            },
        )
    });

    let open_activate = model
        .open_visible
        .then(|| menu_activation(state, weak.clone(), popup, Intent::Open));

    let logs_activate = model
        .logs_enabled
        .then(|| menu_activation(state, weak.clone(), popup, Intent::OpenLogs));

    let close_activate = model.close_enabled.then(|| {
        menu_activation(
            state,
            weak.clone(),
            popup,
            Intent::Close {
                generation: model.close_generation,
            },
        )
    });

    let settings_activate = model.settings_visible.then(|| {
        // Settings navigation belongs to the parent. Guard the popup identity
        // so an obsolete panel cannot open a replacement page.
        let state = Rc::clone(state);
        let on_settings = Rc::clone(inputs.on_settings);
        let activate: Activate = Rc::new(move |source, window, cx| {
            let rendered = {
                let state = state.borrow();
                state.chrome.popup().is_some_and(|current| current == popup)
                    && state.accepts_input()
            };
            if rendered {
                on_settings(source, window, cx);
            }
        });
        activate
    });

    let head = div()
        .flex()
        .flex_col()
        .gap(px(brume::MENU_GROUP_GAP))
        .child(super::settings_menu::heading(
            model.title,
            model.version,
            None,
        ));
    let dot = model.indicator;
    let status = controls::status_card()
        .id(SUBTITLE_ID)
        .debug_selector(|| SUBTITLE_ID.to_owned())
        .text_color(brume::FOREGROUND)
        .flex()
        .items_center()
        .gap(px(10.))
        .min_h(px(brume::MENU_NAV_HEIGHT))
        .px(px(brume::MENU_ROW_INSET))
        .py(px(brume::MENU_CARD_PAD_Y))
        .w_full()
        .child(
            div()
                .size(px(15.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(Rgba {
                    a: if dot == brume::PLAYBACK_PAUSED {
                        0.16
                    } else {
                        0.18
                    },
                    ..dot
                })
                .child(div().size(px(9.)).rounded_full().bg(dot)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(13.5))
                        .line_height(px(20.))
                        .font_weight(brume::FONT_WEIGHT_STRONG)
                        .truncate()
                        .child(model.phase.clone()),
                )
                .when(!model.metadata.is_empty(), |text| {
                    text.child(note(model.metadata.clone()).text_size(px(12.5)).truncate())
                }),
        );
    let mut viewport = super::settings_menu::page_viewport(ROOT_ID, inputs.height)
        .accessibility_id(ROOT_ID)
        .role(Role::Group)
        .aria_label(model.title)
        .debug_selector(|| "playbackMenuViewport".to_owned())
        .track_scroll(&menu.scroll)
        .child(
            head.child(status)
                .flex_shrink_0()
                .mb(px(brume::MENU_ITEM_GAP)),
        );

    for (_, item) in menu_items(&model) {
        let (row, spaced) = match item {
            MenuItem::Caption(group, first) => {
                viewport =
                    viewport.child(controls::group_label(group.label(), first).flex_shrink_0());
                continue;
            }
            MenuItem::Row(row, spaced) => (row, spaced),
        };
        let row = match row {
            MenuRow::Pause => controls::menu_row(
                controls::button(
                    PAUSE_ID,
                    pause_label,
                    pause_icon,
                    pause_enabled,
                    regions,
                    pause_activate.clone(),
                )
                .when(pause_enabled, |button| button.track_focus(&menu.pause)),
            ),
            MenuRow::Restart => controls::menu_row(
                controls::button(
                    RESTART_ID,
                    "Restart capture",
                    brume::icon("refresh"),
                    model.restart_enabled,
                    regions,
                    restart_activate.clone(),
                )
                .when(model.restart_enabled, |button| {
                    button.track_focus(&menu.restart)
                }),
            ),
            MenuRow::Reconnect => controls::menu_row(
                controls::button(
                    RECONNECT_ID,
                    "Reconnect capture",
                    brume::icon("refresh"),
                    model.reconnect_enabled,
                    regions,
                    reconnect_activate.clone(),
                )
                .when(model.reconnect_enabled, |button| {
                    button.track_focus(&menu.reconnect)
                })
                .debug_selector(|| RECONNECT_ID.to_owned()),
            ),
            MenuRow::Open => controls::menu_row(
                controls::button(
                    OPEN_ID,
                    "Open capture",
                    brume::icon("play"),
                    true,
                    regions,
                    open_activate.clone(),
                )
                .track_focus(&menu.open)
                .debug_selector(|| OPEN_ID.to_owned()),
            ),
            MenuRow::Close => {
                let icon_tint = if model.close_accent {
                    brume::ERROR
                } else if model.close_enabled {
                    brume::MENU_ICON
                } else {
                    brume::DISABLED_TEXT
                };
                controls::menu_row(
                    controls::button_frame(
                        CLOSE_ID,
                        model.close_label,
                        None,
                        model.close_enabled,
                        regions,
                        close_activate.clone(),
                    )
                    .children(
                        brume::icon("x")
                            .map(|icon| controls::glyph(icon, brume::ICON_SIZE, icon_tint)),
                    )
                    .when(model.close_accent, |button| button.text_color(brume::ERROR))
                    .child(model.close_label)
                    .when(model.close_enabled, |button| {
                        button.track_focus(&menu.close)
                    })
                    .debug_selector(|| CLOSE_ID.to_owned()),
                )
            }
            MenuRow::Settings => controls::menu_row(
                controls::button_frame(
                    SETTINGS_ID,
                    "Settings",
                    brume::icon("settings"),
                    true,
                    regions,
                    settings_activate.clone(),
                )
                .aria_description("Capture, frame generation, audio, preferences")
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(div().truncate().child("Settings"))
                        .child(
                            note("Capture, frame generation, audio, preferences")
                                .text_size(px(12.5))
                                .line_height(px(18.))
                                .truncate(),
                        ),
                )
                .child(controls::navigation_chevron())
                .track_focus(&menu.settings)
                .debug_selector(|| SETTINGS_ID.to_owned()),
            )
            .h(px(brume::MENU_NAV_HEIGHT)),
            MenuRow::CheckUpdates => {
                let view = weak.clone();
                let activate: Activate = Rc::new(move |_, window, cx| {
                    let _ = view.update(cx, |view, cx| {
                        view.check_updates_manually(popup, window, cx)
                    });
                });
                controls::menu_row(
                    controls::button(
                        CHECK_UPDATES_ID,
                        "Check for updates",
                        brume::icon("refresh"),
                        true,
                        regions,
                        Some(activate),
                    )
                    .track_focus(&menu.check_updates)
                    .debug_selector(|| CHECK_UPDATES_ID.to_owned()),
                )
            }
            MenuRow::UpdateStatus => {
                let (message, color) = match model.update_status {
                    UpdateStatus::Checking => ("Checking GitHub…", brume::SECONDARY),
                    UpdateStatus::Current => ("Furami is up to date.", brume::SECONDARY),
                    UpdateStatus::Failed => {
                        ("Could not check for updates. Try again.", brume::ERROR)
                    }
                    UpdateStatus::Idle => continue,
                };
                viewport = viewport.child(
                    div()
                        .id(UPDATE_STATUS_ID)
                        .debug_selector(|| UPDATE_STATUS_ID.to_owned())
                        .text_size(px(12.))
                        .text_color(color)
                        .child(message),
                );
                continue;
            }
            MenuRow::UpdateRelease => {
                let Some((ticket, offer)) = &model.update_offer else {
                    continue;
                };
                let ticket = *ticket;
                let state = Rc::clone(state);
                let activate: Activate = Rc::new(move |_, _, cx| {
                    let state = state.borrow();
                    if state.can_dispatch_playback_menu(popup) {
                        state.updates.open_offer(ticket, cx);
                    }
                });
                controls::menu_row(
                    controls::button_frame(
                        UPDATE_RELEASE_ID,
                        format!("Open Furami v{} on GitHub Releases", offer.version()),
                        None,
                        true,
                        regions,
                        Some(activate),
                    )
                    .aria_description(UPDATE_HINT)
                    .child(
                        controls::glyph(UPDATE_ICON, brume::ICON_SIZE, rgb(0xbdb6ff)).flex_none(),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .line_height(px(22.))
                                    .truncate()
                                    .child(format!("v{} available", offer.version())),
                            )
                            .child(
                                note(UPDATE_HINT)
                                    .debug_selector(|| UPDATE_HINT_ID.to_owned())
                                    .text_size(px(12.5))
                                    .line_height(px(20.))
                                    .truncate(),
                            ),
                    )
                    .child(controls::glyph(EXTERNAL_LINK_ICON, 18., rgb(0xb3b0e8)).flex_none())
                    .track_focus(&menu.update_release)
                    .debug_selector(|| UPDATE_RELEASE_ID.to_owned()),
                )
                .h(px(64.))
                .bg(rgb(0x303054))
                .border_color(rgb(0x565785))
            }
            MenuRow::Logs => controls::menu_row(
                controls::button(
                    LOGS_ID,
                    "Open logs folder",
                    brume::icon("folder"),
                    model.logs_enabled,
                    regions,
                    logs_activate.clone(),
                )
                .when(model.logs_enabled, |button| button.track_focus(&menu.logs))
                .debug_selector(|| LOGS_ID.to_owned()),
            ),
        };
        viewport = viewport.child(
            row.flex_shrink_0()
                .when(spaced, |row| row.mt(px(brume::MENU_ITEM_GAP))),
        );
    }
    viewport
}

/// Secondary text for live metadata and update feedback.
fn note(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(brume::FONT_SIZE_SMALL))
        .font_weight(brume::FONT_WEIGHT_NORMAL)
        .text_color(brume::SECONDARY)
        .child(text.into())
}

/// Activation for one rendered row: the popup identity, host guards and
/// runtime generation were all captured at paint time.
fn menu_activation(
    state: &Rc<RefCell<HostState>>,
    view: WeakEntity<CompanionView>,
    popup: Popup,
    intent: Intent,
) -> Activate {
    let state = Rc::clone(state);
    Rc::new(move |source, _window, cx| {
        {
            let mut state = state.borrow_mut();
            if !state.playback_menu_dispatch(popup, intent) {
                return;
            }
            state.focus_intent |= source == Activation::Accessibility;
        }
        let _ = view.update(cx, |_, cx| cx.notify());
    })
}

#[cfg(test)]
mod tests {
    use super::{
        MenuFacts, MenuGroup, MenuModel, MenuRow, UpdateStatus, menu_sections, playback_indicator,
        playback_metadata,
    };
    use crate::native_host::gpui::brume;
    use crate::{
        app::gate::GatePhase,
        domain::state::AttemptId,
        ui::projection::{
            Catalog, Diagnostics, Live, Output, Recovery, Renderer, SessionKind, Settings, Snapshot,
        },
    };

    #[cfg(all(feature = "gpui-tests", debug_assertions))]
    #[gpui::test]
    fn gpui_host_playback_menu_tab_reveals_rows_in_both_directions(cx: &mut gpui::TestAppContext) {
        use super::{CHECK_UPDATES_ID, CLOSE_ID, CompanionView, HostState, OPEN_ID, SETTINGS_ID};
        use crate::native_host::gpui::RuntimeCoordinator;
        use gpui::{Modifiers, VisualTestContext, point, px, size};
        use std::{cell::RefCell, rc::Rc, time::Instant};

        fn assert_visible(cx: &mut VisualTestContext, row: &'static str) {
            let item = cx.debug_bounds(row).expect("row laid out");
            let viewport = cx
                .debug_bounds("playbackMenuViewport")
                .expect("viewport laid out");
            assert!(
                item.top() >= viewport.top() && item.bottom() <= viewport.bottom(),
                "{row}: {item:?} is clipped vertically by {viewport:?}"
            );
        }

        let (runtime, cleanup) =
            crate::ui::runtime::CaptureRuntime::for_frame_generation_gpu_test();
        let mut host = HostState::new(RuntimeCoordinator::Capture(runtime), None, "");
        let mut idle = snapshot(false, false);
        idle.product_phase = "Stopped".into();
        host.view.snapshot = Some(Rc::new(idle));
        host.view.can_open = true;
        host.overlay_opacity = 1.;
        host.started = true;
        host.chrome
            .reconcile(true, host.view.snapshot.as_deref(), Instant::now());
        let mailbox = Rc::clone(&host.companion_paint);
        let state = Rc::new(RefCell::new(host));
        let (_, cx) = cx.add_window_view(|window, cx| {
            CompanionView::new(Rc::clone(&state), mailbox, window, cx)
        });
        cx.simulate_resize(size(px(480.), px(140.)));
        let options = cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            let viewport = window.viewport_size();
            point(
                viewport.width - px(brume::WINDOW_MARGIN + brume::EDGE),
                viewport.height - px(brume::WINDOW_MARGIN + brume::CONTROL_HEIGHT / 2.),
            )
        });
        cx.simulate_click(options, Modifiers::default());
        let first = cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            window.focused(cx).expect("first row focused")
        });
        assert_visible(cx, OPEN_ID);
        assert!(cx.debug_bounds(super::UPDATE_RELEASE_ID).is_none());
        assert!(cx.debug_bounds(super::UPDATE_HINT_ID).is_none());
        let open_bounds = cx.debug_bounds(OPEN_ID).unwrap();
        let close_bounds = cx.debug_bounds(CLOSE_ID).unwrap();
        assert_eq!(open_bounds.size, close_bounds.size);
        assert_eq!(open_bounds.left(), close_bounds.left());
        assert_eq!(
            close_bounds.top() - open_bounds.bottom(),
            px(brume::MENU_ITEM_GAP)
        );

        cx.simulate_keystrokes("tab");
        let close = cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            window.focused(cx).expect("Close focused")
        });
        assert_ne!(close, first);
        assert_visible(cx, CLOSE_ID);

        cx.simulate_keystrokes("tab");
        let settings = cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            window.focused(cx).expect("Settings focused")
        });
        assert_ne!(settings, close);
        assert_visible(cx, SETTINGS_ID);

        cx.simulate_keystrokes("tab");
        let check_updates = cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            window.focused(cx).expect("Check for updates focused")
        });
        assert_ne!(check_updates, settings);
        assert_visible(cx, CHECK_UPDATES_ID);

        for (row, focus) in [
            (SETTINGS_ID, settings.clone()),
            (CLOSE_ID, close.clone()),
            (OPEN_ID, first),
            (CHECK_UPDATES_ID, check_updates.clone()),
            (SETTINGS_ID, settings.clone()),
            (CLOSE_ID, close),
        ] {
            cx.simulate_keystrokes("shift-tab");
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                assert!(focus.is_focused(window));
            });
            assert_visible(cx, row);
        }

        let bounds = cx.debug_bounds(CLOSE_ID).expect("Close laid out");
        cx.update(|window, _| {
            let close_bounds = bounds.scale(window.scale_factor());
            assert!(
                window.painted_quads().iter().any(|quad| {
                    quad.bounds == close_bounds && quad.border_color == brume::MENU_FOCUS.into()
                }),
                "Close draws a keyboard focus ring"
            );
        });

        cx.simulate_mouse_move(bounds.center(), None, Modifiers::default());
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            let close_bounds = bounds.scale(window.scale_factor());
            assert!(
                window.painted_quads().iter().any(|quad| {
                    quad.bounds == close_bounds && quad.background == brume::CONTROL_HOVER.into()
                }),
                "Close uses the same hover as the other playback actions"
            );
        });

        // Reconnect replaces Open even if can_open is still true. Neither it
        // nor Close leaves a Tab stop while the snapshot is closing.
        cx.simulate_keystrokes("tab");
        {
            let mut host = state.borrow_mut();
            host.view.snapshot = Some(Rc::new(snapshot(true, true)));
            host.view.logging_enabled = true;
        }
        cx.simulate_resize(size(px(480.), px(650.)));
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            assert!(settings.is_focused(window));
        });
        assert!(cx.debug_bounds(OPEN_ID).is_none());
        let reconnect = cx.debug_bounds(super::RECONNECT_ID).expect("Reconnect");
        let close = cx.debug_bounds(CLOSE_ID).expect("disabled Close");
        assert_eq!(close.top() - reconnect.bottom(), px(brume::MENU_ITEM_GAP));
        let logs = cx.debug_bounds(super::LOGS_ID).expect("opt-in logs");
        let settings = cx.debug_bounds(SETTINGS_ID).expect("Settings");
        assert_eq!(logs.top() - settings.bottom(), px(brume::MENU_ITEM_GAP));
        cx.update(|window, _| {
            let close = close.scale(window.scale_factor());
            assert!(window.painted_quads().iter().any(|quad| {
                quad.bounds == close && quad.background == brume::DISABLED_FILL.into()
            }));
        });
        cx.simulate_keystrokes("shift-tab");
        cx.update(|window, _| assert!(check_updates.is_focused(window)));

        if let RuntimeCoordinator::Capture(runtime) = &mut state.borrow_mut().runtime {
            cleanup(runtime);
        }
    }

    fn snapshot(can_reconnect: bool, closing: bool) -> Snapshot {
        Snapshot {
            schema: 2,
            session_kind: SessionKind::Capture,
            state_token: "state:1".into(),
            // The UI-guard token; never a dispatch generation.
            generation: "7".into(),
            product_phase: "Active".into(),
            gate_phase: "Ready".into(),
            paused: false,
            opening: false,
            closing,
            can_edit_selection: true,
            can_restart: false,
            can_reconnect,
            can_toggle_pause: true,
            can_set_gain: true,
            selection_revision: "1".into(),
            selection: None,
            applied: None,
            last_valid: None,
            live: Live::default(),
            stream_stats: None,
            catalog: Catalog::default(),
            renderer: Renderer::default(),
            output: Output {
                revision: "1".into(),
                ..Default::default()
            },
            recovery: Recovery::default(),
            settings: Settings::default(),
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

    fn fixture<'a>(snapshot: Option<&'a Snapshot>) -> MenuFacts<'a> {
        MenuFacts {
            qualification: false,
            can_open: false,
            can_restart: true,
            restart_generation: 5,
            native_generation: 9,
            pause: Some((AttemptId::new(3).expect("attempt"), false)),
            phase: GatePhase::Ready,
            paused: false,
            closing: false,
            snapshot,
            logging_enabled: false,
            update_status: UpdateStatus::Idle,
            update_offer: None,
        }
    }

    #[test]
    fn restart_reconnect_and_close_bind_their_own_generations() {
        let snapshot = snapshot(true, false);
        let mut facts = fixture(Some(&snapshot));
        facts.restart_generation = 7;
        facts.native_generation = 42;
        let model = MenuModel::project(&facts);
        // Restart/Reconnect use the state-identity restart token; Close uses
        // the projected native generation.
        assert_eq!(model.restart_generation, 7);
        assert_eq!(model.reconnect_generation, 7);
        assert_eq!(model.close_generation, 42);
        assert!(model.restart_enabled);
        assert!(model.reconnect_enabled);
        assert!(model.close_enabled);
        // A reconnectable session hides Open capture even when can_open is set.
        let mut open = facts;
        open.can_open = true;
        assert!(!MenuModel::project(&open).open_visible);
    }

    #[test]
    fn restart_gate_comes_from_the_view_state_can_restart() {
        let snapshot = snapshot(false, false);
        let mut facts = fixture(Some(&snapshot));
        facts.can_restart = false;
        let model = MenuModel::project(&facts);
        assert!(model.show_restart, "the row stays visible but disabled");
        assert!(!model.restart_enabled);

        let mut facts = fixture(Some(&snapshot));
        facts.can_restart = true;
        assert!(MenuModel::project(&facts).restart_enabled);
    }

    #[test]
    fn closing_disables_close_and_reconnect_but_keeps_restart_projected() {
        let snapshot = snapshot(true, true);
        let model = MenuModel::project(&fixture(Some(&snapshot)));
        assert!(!model.close_enabled);
        assert!(!model.reconnect_enabled);
        assert!(model.restart_enabled, "can_restart still drives Restart");
        assert_eq!(
            model.close_generation, 9,
            "the rendered token survives the disabled row"
        );
    }

    #[test]
    fn open_requires_can_open_without_reconnect() {
        let snapshot = snapshot(false, false);
        let mut open = fixture(Some(&snapshot));
        open.can_open = true;
        let model = MenuModel::project(&open);
        assert!(model.open_visible);
        assert!(!model.reconnect_visible);
    }

    #[test]
    fn qualification_hides_restart_settings_and_logs() {
        let snapshot = snapshot(false, false);
        let mut facts = fixture(Some(&snapshot));
        facts.qualification = true;
        facts.can_restart = false;
        facts.logging_enabled = true;
        let model = MenuModel::project(&facts);
        assert_eq!(model.title, "Qualification video");
        assert!(!model.show_restart);
        assert!(!model.settings_visible);
        assert!(!model.logs_visible);
        assert_eq!(model.close_label, "Close qualification");
        assert!(!model.close_accent);
        assert_eq!(
            menu_sections(&model),
            [(MenuGroup::Playback, vec![MenuRow::Pause, MenuRow::Close])]
        );
    }

    #[test]
    fn logs_follow_the_opt_in_and_folder_preparation() {
        let mut snapshot = snapshot(false, false);
        snapshot.diagnostics.folder_state = "Preparing";
        let mut facts = fixture(Some(&snapshot));
        facts.logging_enabled = true;
        let model = MenuModel::project(&facts);
        assert!(model.logs_visible);
        assert!(!model.logs_enabled, "preparing folder disables the row");

        let mut facts = fixture(Some(&snapshot));
        facts.logging_enabled = false;
        assert!(!MenuModel::project(&facts).logs_visible);
    }

    #[test]
    fn absent_snapshot_renders_the_real_gate_phase() {
        let mut facts = fixture(None);
        facts.phase = GatePhase::WaitingSurface;
        facts.closing = true;
        let model = MenuModel::project(&facts);
        assert_eq!(model.phase, "WaitingSurface");
        assert!(model.metadata.is_empty());
        assert!(!model.close_enabled, "closing falls back to ViewState");
    }

    #[test]
    fn root_groups_capture_actions_before_application_and_update() {
        let playing = snapshot(true, false);
        let mut facts = fixture(Some(&playing));
        facts.logging_enabled = true;
        facts.can_open = true;
        facts.update_status = UpdateStatus::Checking;
        assert_eq!(
            menu_sections(&MenuModel::project(&facts)),
            [
                (
                    MenuGroup::Playback,
                    vec![
                        MenuRow::Pause,
                        MenuRow::Restart,
                        MenuRow::Reconnect,
                        MenuRow::Close
                    ]
                ),
                (
                    MenuGroup::Application,
                    vec![MenuRow::Settings, MenuRow::Logs]
                ),
                (
                    MenuGroup::Update,
                    vec![MenuRow::CheckUpdates, MenuRow::UpdateStatus]
                ),
            ]
        );

        let stopped = snapshot(false, false);
        let mut facts = fixture(Some(&stopped));
        facts.pause = None;
        facts.can_open = true;
        let model = MenuModel::project(&facts);
        assert!(!model.pause_enabled(), "the rendered Pause row is disabled");
        assert_eq!(
            menu_sections(&model),
            [
                (
                    MenuGroup::Playback,
                    vec![
                        MenuRow::Pause,
                        MenuRow::Restart,
                        MenuRow::Open,
                        MenuRow::Close
                    ]
                ),
                (MenuGroup::Application, vec![MenuRow::Settings]),
                (MenuGroup::Update, vec![MenuRow::CheckUpdates]),
            ]
        );
        assert_eq!(MenuGroup::Update.label(), "UPDATE");
    }

    #[test]
    fn close_accent_tracks_live_capture_independently_of_the_dispatch_gate() {
        let mut capture = snapshot(false, false);
        for (phase, accent) in [
            ("Active", true),
            ("PausePending", true),
            ("Paused", true),
            ("ErrorWithActiveRestored", true),
            ("Stopped", false),
            ("Idle", false),
            ("ErrorWithoutActive", false),
            ("Disconnected", false),
        ] {
            capture.product_phase = phase.into();
            let model = MenuModel::project(&fixture(Some(&capture)));
            assert_eq!(model.close_accent, accent, "{phase}");
            assert!(model.close_enabled, "{phase}");
        }
        let closing = snapshot(false, true);
        let model = MenuModel::project(&fixture(Some(&closing)));
        assert!(!model.close_accent);
        assert!(!model.close_enabled);
    }

    #[test]
    fn playback_indicator_tracks_the_playback_state() {
        assert_eq!(playback_indicator("Active", false), brume::PLAYBACK_ACTIVE);
        assert_eq!(playback_indicator("Active", true), brume::PLAYBACK_PAUSED);
        assert_eq!(playback_indicator("Paused", true), brume::PLAYBACK_PAUSED);
        assert_eq!(playback_indicator("Disconnected", false), brume::ERROR);
        assert_eq!(
            playback_indicator("ErrorWithoutActive", false),
            brume::ERROR
        );
        assert_eq!(playback_indicator("Idle", false), brume::OVERLAY1);
        assert_eq!(playback_indicator("Stopped", false), brume::OVERLAY1);
    }

    #[test]
    fn no_verified_selection_omits_placeholder_metadata() {
        let mut idle = snapshot(false, false);
        idle.product_phase = "Idle".into();
        idle.live.source_label = "No active capture".into();
        idle.live.size_label = "Resolution".into();
        idle.live.rate_label = "Framerate".into();
        let model = MenuModel::project(&fixture(Some(&idle)));
        assert_eq!(model.phase, "No capture");
        assert!(model.metadata.is_empty());
    }

    #[test]
    fn playback_metadata_keeps_the_join_order_without_inventing_labels() {
        let live = Live {
            source_label: "ShadowCast 3".into(),
            size_label: "1920×1080".into(),
            rate_label: "60000/1001".into(),
            ..Default::default()
        };
        assert_eq!(
            playback_metadata(&live),
            "ShadowCast 3 · 1920×1080 · 59.94 FPS"
        );
        assert!(playback_metadata(&Live::default()).is_empty());
    }
}
