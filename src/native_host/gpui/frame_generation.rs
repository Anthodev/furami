//! Frame Generation section of the Capture tab.
//!
//! "Enable 2×" requests the experimental RIFE 4.6 multiplier.
//! "Performance mode" and "Upscaling" are independent per-source options.
//! All switches dispatch the rendered state and probe tokens and paint
//! only the runtime's projection, never an optimistic local value.
//!
//! The page also never treats a detected GPU as proof of generation: the
//! effective status line is projected by the runtime, and only a rising
//! production counter may project `Generating` there. A pending probe is a
//! neutral state and never reads as active.
//!
//! The GPU list is a page-local disclosure, not a new native window: it
//! floats above the settings body on the companion's single overlay
//! surface. Host integration surface is [`paint`] and
//! [`focus_targets`]; the parent owns the header, the popup shell and
//! section navigation.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use gpui::{
    App, Context, Div, FocusHandle, MouseButton, MouseDownEvent, Role, ScrollHandle, Stateful,
    Toggled, WeakEntity, Window, div, prelude::*, px,
};

use crate::{
    media::frame_generation::{FrameGenerationMode, FrameGenerationStatus, uuid_string},
    ui::projection::{
        FRAME_GENERATION_GPU_OFF_HINT, FrameGeneration, FrameGenerationGpu,
        FrameGenerationGpuSelector, RifeInstall,
    },
};

#[cfg(test)]
use crate::ui::projection::FrameGenerationRow;

use super::{
    HostState, brume,
    chrome::Popup,
    companion_view::CompanionView,
    controls::{self, Activate, Activation, HitRegions},
    device_settings::{self, DeviceSettings, Disclosure, LabelVariant, OpenChoice, Page},
    settings_menu::{choice_overlay::ChoiceOverlay, leaf_caption, leaf_card, section_divider},
    top_chrome::{self, FocusTarget, apply_reveal},
};

/// Stable element identities. The toggle value is retained from the former
/// selector so diagnostics and smoke contracts keep logging the same
/// control.
pub(super) const FRAME_GENERATION_TOGGLE_ID: &str = "frameGenerationSelector";
pub(super) const FRAME_GENERATION_GPU_ID: &str = "frameGenerationGpu";
const PERFORMANCE_ID: &str = "frameGenerationPerformance";
const PERFORMANCE_WARNING_ID: &str = "frameGenerationPerformanceWarning";
const UPSCALING_ID: &str = "frameGenerationUpscaling";
const GPU_SELECTOR_ID: &str = "frameGenerationGpuSelector";
pub(super) const FRAME_GENERATION_PROBING_ID: &str = "frameGenerationProbing";
pub(super) const FRAME_GENERATION_STATUS_ID: &str = "frameGenerationStatus";
pub(super) const FRAME_GENERATION_NOTE_ID: &str = "frameGenerationNote";
const INSTALL_ID: &str = "frameGenerationInstall";
const INSTALL_STATUS_ID: &str = "frameGenerationInstallStatus";

/// The switch's label, also the title of the ribbon's frame-generation
/// toggle.
pub(super) const SWITCH_LABEL: &str = "Frame generation 2×";
const GPU_LABEL: &str = "Vulkan GPU";

const PROBING_NOTE: &str = "Detecting GPUs…";
const RECONFIGURING_NOTE: &str = "Frame generation is being reconfigured…";
const NOTE: &str = "2× may add video latency; audio is unchanged.";
const PERFORMANCE_LABEL: &str = "Performance mode";
const UPSCALING_LABEL: &str = "Upscaling";
const UPSCALING_NOTE: &str = "Preserve detail in generated frames.";
const PERFORMANCE_WARNING: &str =
    "If 2× stutters or turns off, try a lower input resolution or framerate.";

// Direct children of the page's scroll viewport, in paint order. The GPU
// choices are painted separately and have their own scroll handle.
// Video Input is the first child, followed by the mode and its status.
const MODE_ITEM: usize = 1;
const PERFORMANCE_ITEM: usize = 3;
// Each note is a separate item, so revealing a switch on a short
// viewport never scrolls it out of view, even with a warning.
const UPSCALING_ITEM: usize = PERFORMANCE_ITEM + 2;
const GPU_TRIGGER_ITEM: usize = UPSCALING_ITEM + 2;

/// One dispatch captured at paint time, with the tokens and mode rendered in
/// that frame.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Intent {
    Select {
        state_token: String,
        probe_generation: String,
        mode: FrameGenerationMode,
    },
    SetPerformance {
        state_token: String,
        probe_generation: String,
        performance: bool,
    },
    SetUpscaling {
        state_token: String,
        probe_generation: String,
        upscaling: bool,
    },
    SelectGpu {
        state_token: String,
        probe_generation: String,
        uuid: [u8; 16],
    },
    Install {
        state_token: String,
        probe_generation: String,
    },
}

/// Page state owned by the companion. The GPU selector has one page-local
/// disclosure; no switch has page-local state.
pub(super) struct FrameGenerationPage {
    gpu_open: OpenChoice,
    mode_toggle: FocusHandle,
    performance_toggle: FocusHandle,
    upscaling_toggle: FocusHandle,
    gpu_selector: FocusHandle,
    scroll: ScrollHandle,
    gpu_scroll: ScrollHandle,
    install: FocusHandle,
    rows: RefCell<HashMap<String, FocusHandle>>,
}

impl FrameGenerationPage {
    pub(super) fn new(cx: &mut Context<CompanionView>, devices: &DeviceSettings) -> Self {
        Self {
            gpu_open: Rc::clone(&devices.open),
            mode_toggle: cx.focus_handle(),
            performance_toggle: cx.focus_handle(),
            upscaling_toggle: cx.focus_handle(),
            gpu_selector: cx.focus_handle(),
            scroll: devices.page_scroll(Page::Capture).clone(),
            gpu_scroll: ScrollHandle::new(),
            install: cx.focus_handle(),
            rows: RefCell::default(),
        }
    }

    fn gpu_trigger_target(&self) -> FocusTarget {
        FocusTarget::scroll_item(&self.gpu_selector, &self.scroll, GPU_TRIGGER_ITEM)
    }

    fn mode_switch_target(&self) -> FocusTarget {
        FocusTarget::scroll_item(&self.mode_toggle, &self.scroll, MODE_ITEM)
    }

    fn is_open(&self) -> bool {
        self.gpu_open.get() == Some(Disclosure::Gpu)
    }

    pub(super) fn take_choice_focus(&self) -> Option<FocusTarget> {
        self.is_open().then(|| {
            self.close_choice();
            self.gpu_trigger_target()
        })
    }

    /// Collapse the GPU list. The parent calls this when the popup closes or
    /// its identity is replaced, and when another section paints.
    pub(super) fn close_choice(&self) {
        if self.is_open() {
            self.gpu_open.set(None);
        }
    }
}

// ── Projection helpers ──────────────────────────────────────────────────────

/// Effective state and its typed reason, kept independent of the requested
/// mode. `Unavailable` is the only state that carries a reason.
fn effective_status(status: FrameGenerationStatus) -> (String, Option<String>) {
    (
        status.label().to_owned(),
        status.reason().map(|reason| reason.label().to_owned()),
    )
}

/// Requested and effective mode, then the effective reason when there is one.
/// The GPU name is a separate line: it names the tentable device, not proof of
/// generation.
fn status_lines(generation: &FrameGeneration) -> Vec<String> {
    let (effective, reason) = effective_status(generation.status);
    let mut lines = vec![
        format!("Requested: {}", generation.requested.label()),
        format!("Effective: {effective}"),
    ];
    if let Some(reason) = reason {
        lines.push(reason);
    }
    lines
}

/// The probe names the available GPU on the 2× row, even while Off.
fn single_gpu(generation: &FrameGeneration) -> Option<&str> {
    if generation.gpu_selector.is_some() {
        return None;
    }
    generation
        .rows
        .iter()
        .find(|row| row.mode == FrameGenerationMode::Twice)
        .and_then(|row| row.gpu_name.as_deref())
        .filter(|name| !name.is_empty())
}

fn gpu_caption(selector: &FrameGenerationGpuSelector, candidate: &FrameGenerationGpu) -> String {
    if candidate.name.is_empty() {
        return uuid_string(candidate.uuid);
    }
    if selector
        .candidates
        .iter()
        .any(|other| other.uuid != candidate.uuid && other.name == candidate.name)
    {
        // Put the identifier first so a long model name cannot hide it.
        format!("{} · {}", uuid_string(candidate.uuid), candidate.name)
    } else {
        candidate.name.clone()
    }
}

fn selected_gpu_caption(selector: &FrameGenerationGpuSelector) -> String {
    match selector.selected {
        Some(uuid) => selector
            .candidates
            .iter()
            .find(|candidate| candidate.uuid == uuid)
            .map_or_else(
                || "Selected GPU no longer available".into(),
                |candidate| gpu_caption(selector, candidate),
            ),
        None => "Choose a Vulkan GPU".into(),
    }
}

/// Mode row key: the report token is stable across probe results.
fn row_key(mode: FrameGenerationMode) -> String {
    mode.token().to_owned()
}

/// Row availability from the projection. `Off` is never force-enabled here:
/// the runtime refuses it while a native change is pending or the capture is
/// unverified, and that refusal is projected per row.
fn row_enabled(generation: &FrameGeneration, mode: FrameGenerationMode) -> bool {
    generation
        .rows
        .iter()
        .find(|row| row.mode == mode)
        .is_some_and(|row| row.enabled)
}

/// Row reason, shown next to a disabled row and carried by its accessible
/// name.
fn row_reason(generation: &FrameGeneration, mode: FrameGenerationMode) -> Option<String> {
    generation
        .rows
        .iter()
        .find(|row| row.mode == mode)
        .and_then(|row| row.unavailable)
        .map(|reason| reason.label().to_owned())
}

/// The snapshot state token exactly as the runtime emits it (`state:<n>`) and
/// accepts it in `setFrameGeneration`. A bare number can never be admitted, so
/// it dispatches nothing.
fn state_revision(token: &str) -> Option<u64> {
    token
        .strip_prefix("state:")
        .and_then(device_settings::decimal_token)
}

/// Build a choice intent from the tokens rendered in this frame. Both tokens
/// take the shape the runtime emits and re-checks; a malformed token can never
/// be admitted, so it dispatches nothing.
fn intent_tokens(generation: &FrameGeneration) -> Option<(String, String)> {
    state_revision(&generation.state_token)?;
    device_settings::decimal_token(&generation.probe_generation)?;
    Some((
        generation.state_token.clone(),
        generation.probe_generation.clone(),
    ))
}

fn select_intent(generation: &FrameGeneration, mode: FrameGenerationMode) -> Option<Intent> {
    let (state_token, probe_generation) = intent_tokens(generation)?;
    Some(Intent::Select {
        state_token,
        probe_generation,
        mode,
    })
}

/// Painted state of the mode switch, derived only from the projected
/// requested mode and rows. Checked requests Twice, unchecked requests Off;
/// there is no page-local checked state, so a refused dispatch leaves the
/// switch showing the mode the runtime still projects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ModeSwitch {
    pub(super) checked: bool,
    pub(super) enabled: bool,
    pub(super) target: FrameGenerationMode,
    pub(super) reason: Option<String>,
}

/// The switch targets the mode it would select: Twice when unchecked, Off
/// when checked. It is enabled only when that target row is projected
/// enabled and its rendered tokens can dispatch. Targeting the Off row
/// while checked preserves turning off even when Twice is currently
/// unavailable. A disabled switch carries the target row's typed reason
/// when it has one, else the contextual reason for the no-reason disables
/// the projection emits (GPU detection, RIFE install, reopen).
pub(super) fn mode_switch(generation: &FrameGeneration) -> ModeSwitch {
    let checked = generation.requested == FrameGenerationMode::Twice;
    let target = if checked {
        FrameGenerationMode::Off
    } else {
        FrameGenerationMode::Twice
    };
    let enabled = row_enabled(generation, target) && select_intent(generation, target).is_some();
    // A projected-enabled row disabled only by malformed rendered tokens is
    // an internal invariant break, not a user-facing reason.
    let reason = (!enabled && !row_enabled(generation, target))
        .then(|| row_reason(generation, target).or_else(|| contextual_reason(generation, target)))
        .flatten();
    ModeSwitch {
        checked,
        enabled,
        target,
        reason,
    }
}

/// The switch's dispatch with the tokens rendered in this frame, or `None`
/// while the switch is disabled.
fn switch_intent(generation: &FrameGeneration, switch: &ModeSwitch) -> Option<Intent> {
    switch
        .enabled
        .then(|| select_intent(generation, switch.target))
        .flatten()
}

/// Visible/accessible reason for a target row the projection disables
/// without a typed unavailable reason: GPU detection and the RIFE install
/// pending states for Twice, and the reopen/transition capture state that
/// disables either row. Runtime admission is untouched; this only labels
/// the projected state.
fn contextual_reason(generation: &FrameGeneration, target: FrameGenerationMode) -> Option<String> {
    if target == FrameGenerationMode::Twice && generation.probing {
        return Some(PROBING_NOTE.to_owned());
    }
    if target == FrameGenerationMode::Twice
        && matches!(
            generation.install,
            RifeInstall::Installing | RifeInstall::Checking
        )
    {
        return install_status(&generation.install).map(ToOwned::to_owned);
    }
    Some(RECONFIGURING_NOTE.to_owned())
}

/// Both per-source switches share one runtime gate, independent of 2× availability.
fn profile_tokens(generation: &FrameGeneration) -> Option<(String, String)> {
    if !generation.performance_enabled {
        return None;
    }
    intent_tokens(generation)
}

fn select_gpu_intent(generation: &FrameGeneration, uuid: [u8; 16]) -> Option<Intent> {
    let (state_token, probe_generation) = intent_tokens(generation)?;
    Some(Intent::SelectGpu {
        state_token,
        probe_generation,
        uuid,
    })
}

fn install_intent(generation: &FrameGeneration) -> Option<Intent> {
    if !matches!(generation.install, RifeInstall::Available { .. }) {
        return None;
    }
    let (state_token, probe_generation) = intent_tokens(generation)?;
    Some(Intent::Install {
        state_token,
        probe_generation,
    })
}

// ── Dispatch ────────────────────────────────────────────────────────────────

impl HostState {
    /// Dispatch one rendered intent. The surface it was rendered on is
    /// re-checked first: the settings popup's identity, or for the ribbon
    /// (`None`) the gate its other controls share. The runtime guard then owns
    /// staleness and availability, and its refusal is projected by consuming
    /// the resulting update.
    fn frame_generation_dispatch(&mut self, rendered: Option<Popup>, intent: &Intent) -> bool {
        let accepted = match rendered {
            Some(popup) => device_settings::accepts_settings(self, popup),
            None => top_chrome::ribbon_accepts(self),
        };
        if !accepted {
            return false;
        }
        let update = match intent {
            Intent::Select {
                state_token,
                probe_generation,
                mode,
            } => self
                .runtime
                .set_frame_generation(state_token, probe_generation, *mode),
            Intent::SetPerformance {
                state_token,
                probe_generation,
                performance,
            } => self.runtime.set_frame_generation_performance(
                state_token,
                probe_generation,
                *performance,
            ),
            Intent::SetUpscaling {
                state_token,
                probe_generation,
                upscaling,
            } => self.runtime.set_frame_generation_upscaling(
                state_token,
                probe_generation,
                *upscaling,
            ),
            Intent::SelectGpu {
                state_token,
                probe_generation,
                uuid,
            } => self
                .runtime
                .select_frame_generation_gpu(state_token, probe_generation, *uuid),
            Intent::Install {
                state_token,
                probe_generation,
            } => self.runtime.install_rife(state_token, probe_generation),
        };
        self.consume(update);
        true
    }
}

/// Activation for one GPU-list intent: dispatch, then collapse the list and
/// hand focus back to the GPU trigger.
fn intent_activation(
    host: Rc<RefCell<HostState>>,
    view: WeakEntity<CompanionView>,
    popup: Popup,
    open: OpenChoice,
    trigger: FocusTarget,
    intent: Intent,
) -> Activate {
    Rc::new(move |_source, window, cx| {
        let dispatched = host
            .borrow_mut()
            .frame_generation_dispatch(Some(popup), &intent);
        if !dispatched {
            return;
        }
        open.set(None);
        trigger.handle.focus(window, cx);
        apply_reveal(&trigger);
        let _ = view.update(cx, |_, cx| cx.notify());
    })
}

/// Activation for a switch: dispatch the rendered intent, then
/// repaint from the runtime projection. Focus stays on the switch itself.
fn switch_activation(
    host: Rc<RefCell<HostState>>,
    view: WeakEntity<CompanionView>,
    popup: Popup,
    intent: Intent,
    scroll: ScrollHandle,
) -> Activate {
    Rc::new(move |_source, _window, cx| {
        let dispatched = host
            .borrow_mut()
            .frame_generation_dispatch(Some(popup), &intent);
        if !dispatched {
            return;
        }
        if matches!(
            intent,
            Intent::SetPerformance {
                performance: true,
                ..
            }
        ) && scroll.bounds().size.height >= px(180.)
        {
            // The warning is added below the already focused switch on this repaint.
            scroll.scroll_to_item(PERFORMANCE_ITEM + 1);
        }
        let _ = view.update(cx, |_, cx| cx.notify());
    })
}

/// Activation for the ribbon's frame-generation toggle: the switch's rendered
/// intent dispatched from the ribbon, then a repaint from the runtime
/// projection, as for the settings switch. Like the ribbon's other controls,
/// an accessibility activation also asks for chrome focus. `None` while the
/// switch is disabled, so a disabled toggle never dispatches.
pub(super) fn ribbon_activation(
    host: &Rc<RefCell<HostState>>,
    view: WeakEntity<CompanionView>,
    generation: &FrameGeneration,
) -> Option<Activate> {
    let intent = switch_intent(generation, &mode_switch(generation))?;
    let host = Rc::clone(host);
    Some(Rc::new(move |source, _window, cx| {
        {
            let mut state = host.borrow_mut();
            if !state.frame_generation_dispatch(None, &intent) {
                return;
            }
            state.focus_intent |= source == Activation::Accessibility;
        }
        let _ = view.update(cx, |_, cx| cx.notify());
    }))
}

/// Toggle the GPU list. Opening reads nothing and probes nothing: the probe
/// belongs to section entry.
fn gpu_trigger_activation(
    host: Rc<RefCell<HostState>>,
    view: WeakEntity<CompanionView>,
    popup: Popup,
    open: OpenChoice,
) -> Activate {
    Rc::new(move |_source, _window, cx| {
        let state = host.borrow();
        if !device_settings::accepts_settings(&state, popup) {
            return;
        }
        drop(state);
        open.set((open.get() != Some(Disclosure::Gpu)).then_some(Disclosure::Gpu));
        let _ = view.update(cx, |_, cx| cx.notify());
    })
}

// ── Focus targets ───────────────────────────────────────────────────────────

/// The page's contribution to the popup Tab chain, in paint order and
/// skipping disabled controls. The opened GPU list contributes its enabled
/// rows directly after the GPU trigger.
pub(super) fn focus_targets(
    page: &FrameGenerationPage,
    state: &HostState,
    cx: &App,
) -> Vec<FocusTarget> {
    if !state.accepts_input() || !state.view.close_dialog.is_empty() || state.overlay_opacity <= 0.
    {
        return Vec::new();
    }
    let Some(snapshot) = state.view.snapshot.as_deref() else {
        return Vec::new();
    };
    let mut targets = Vec::new();
    if mode_switch(&snapshot.frame_generation).enabled {
        targets.push(page.mode_switch_target());
    }
    if profile_tokens(&snapshot.frame_generation).is_some() {
        targets.push(FocusTarget::scroll_item(
            &page.performance_toggle,
            &page.scroll,
            PERFORMANCE_ITEM,
        ));
        targets.push(FocusTarget::scroll_item(
            &page.upscaling_toggle,
            &page.scroll,
            UPSCALING_ITEM,
        ));
    }
    let gpu_selector = snapshot.frame_generation.gpu_selector.as_ref();
    if let Some(selector) = gpu_selector
        && selector.enabled
    {
        targets.push(page.gpu_trigger_target());
        if page.is_open() {
            for (index, candidate) in selector.candidates.iter().enumerate() {
                let focus = device_settings::DeviceSettings::handle_row(
                    &page.rows,
                    &uuid_string(candidate.uuid),
                    cx,
                );
                targets.push(FocusTarget::scroll_item(&focus, &page.gpu_scroll, index));
            }
        }
    }
    if matches!(
        snapshot.frame_generation.install,
        RifeInstall::Available { .. }
    ) {
        let details_item = GPU_TRIGGER_ITEM + usize::from(gpu_selector.is_some());
        targets.push(FocusTarget::scroll_item(
            &page.install,
            &page.scroll,
            details_item,
        ));
    }
    targets
}

fn install_status(install: &RifeInstall) -> Option<&str> {
    match install {
        RifeInstall::Available { error: None } => None,
        RifeInstall::Checking => Some("Checking for RIFE 4.6…"),
        RifeInstall::Installing => Some("Installing RIFE 4.6…"),
        RifeInstall::Installed => Some("RIFE 4.6 installed"),
        RifeInstall::Available { error: Some(error) }
        | RifeInstall::Unavailable { error: Some(error) } => Some(error),
        RifeInstall::Unavailable { error: None } => Some("RIFE 4.6 download is not available."),
    }
}

// ── Painting ────────────────────────────────────────────────────────────────

fn paint_gpu_selector(
    page: &FrameGenerationPage,
    host: &Rc<RefCell<HostState>>,
    popup: Popup,
    regions: &HitRegions,
    cx: &mut Context<CompanionView>,
    (generation, selector): (&FrameGeneration, &FrameGenerationGpuSelector),
    choices: &ChoiceOverlay,
) -> Div {
    let open = page.is_open();
    let weak = cx.weak_entity();
    let trigger = device_settings::choice_trigger(
        GPU_SELECTOR_ID,
        GPU_LABEL,
        selected_gpu_caption(selector),
        selector.enabled,
        open,
        &page.gpu_selector,
        regions,
        selector.enabled.then(|| {
            gpu_trigger_activation(
                Rc::clone(host),
                weak.clone(),
                popup,
                Rc::clone(&page.gpu_open),
            )
        }),
    );
    let trigger = trigger.when(open, |trigger| {
        let options = div().children(selector.candidates.iter().map(|candidate| {
            let key = uuid_string(candidate.uuid);
            let name = format!("{GPU_SELECTOR_ID}_row_{key}");
            let id = format!(
                "{}:{}:{name}",
                generation.state_token, generation.probe_generation
            );
            let focus = device_settings::DeviceSettings::handle_row(&page.rows, &key, cx);
            let activate = select_gpu_intent(generation, candidate.uuid).map(|intent| {
                intent_activation(
                    Rc::clone(host),
                    weak.clone(),
                    popup,
                    Rc::clone(&page.gpu_open),
                    page.gpu_trigger_target(),
                    intent,
                )
            });
            device_settings::choice_option(
                (id, name),
                gpu_caption(selector, candidate),
                String::new(),
                selector.selected == Some(candidate.uuid),
                selector.enabled,
                &focus,
                regions,
                activate,
            )
            .debug_selector(|| format!("{GPU_SELECTOR_ID}_row_{key}"))
        }));
        let open = Rc::clone(&page.gpu_open);
        choices.attach(
            trigger,
            "frameGenerationGpuChoices",
            &page.gpu_scroll,
            options,
            move || open.set(None),
        )
    });
    leaf_card()
        .flex_shrink_0()
        .py(px(8.))
        .child(trigger)
        .when(selector.requires_off, |body| {
            body.child(
                device_settings::label(FRAME_GENERATION_GPU_OFF_HINT, LabelVariant::Note)
                    .w_full()
                    .px(px(3.)),
            )
        })
}

fn status_message(generation: &FrameGeneration) -> Option<String> {
    use crate::media::frame_generation::FrameGenerationUnavailable as Reason;
    let requested = generation.requested == FrameGenerationMode::Twice;
    match generation.status {
        FrameGenerationStatus::Off if !requested => None,
        FrameGenerationStatus::Off => Some("2× requested · Not active".into()),
        FrameGenerationStatus::Unavailable(reason) => {
            let remedy = match reason {
                Reason::AmbiguousGpu | Reason::SelectedGpuMissing
                    if generation.gpu_selector.is_some() =>
                {
                    " Choose a Vulkan GPU."
                }
                Reason::Overload => " Try Performance mode or a lower resolution.",
                Reason::IncompatibleCapture => " Choose a different capture mode.",
                Reason::InvalidInstall if install_intent(generation).is_some() => {
                    " Reinstall RIFE 4.6."
                }
                _ if requested && row_enabled(generation, FrameGenerationMode::Off) => {
                    " Turn off 2× to clear the request."
                }
                _ => "",
            };
            Some(format!("{}.{remedy}", reason.label()))
        }
        status => Some(status.label().to_owned()),
    }
}

fn paint_status(generation: &FrameGeneration, switch: &ModeSwitch) -> Stateful<Div> {
    let message = status_message(generation);
    let status = generation.status;
    let mut body = div()
        .id(FRAME_GENERATION_STATUS_ID)
        .accessibility_id(FRAME_GENERATION_STATUS_ID)
        .debug_selector(|| FRAME_GENERATION_STATUS_ID.to_owned())
        .role(Role::Label)
        .aria_label(status_lines(generation).join("\n"))
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .px(px(4.))
        .gap(px(3.));
    if let Some(message) = message {
        let color = match status {
            FrameGenerationStatus::Generating => brume::PLAYBACK_ACTIVE,
            FrameGenerationStatus::Unavailable(_) => brume::PLAYBACK_PAUSED,
            _ => brume::SECONDARY,
        };
        body = body.child(
            device_settings::label(&message, LabelVariant::Note)
                .debug_selector(|| "frameGenerationEffectiveValue".to_owned())
                .text_color(color),
        );
    }
    if generation.probing {
        body = body.child(
            device_settings::label(PROBING_NOTE, LabelVariant::Note)
                .id(FRAME_GENERATION_PROBING_ID),
        );
    }
    if let Some(reason) = switch.reason.as_deref()
        && Some(reason) != status.reason().map(|r| r.label())
        && reason != PROBING_NOTE
        && Some(reason) != install_status(&generation.install)
    {
        body = body.child(
            device_settings::label(reason, LabelVariant::Note).id(format!(
                "{FRAME_GENERATION_TOGGLE_ID}_reason_{}",
                row_key(switch.target)
            )),
        );
    }
    body
}

/// Brume switch: pill track with a sliding knob, sentence-case label and a
/// real focus ring, in `Role::Switch` semantics. A disabled switch carries
/// no tab stop, hit region or activation. Keep focus
/// tracking alive on a control that already holds focus (reopen transition),
/// so an accepted toggle never drops keyboard focus mid-transition and a
/// blocked switch cannot be activated.
#[allow(clippy::too_many_arguments)]
fn mode_switch_control(
    id: &'static str,
    label: &'static str,
    accessible: &str,
    checked: bool,
    window: &Window,
    focus: &FocusHandle,
    regions: &HitRegions,
    activate: Option<Activate>,
) -> Stateful<Div> {
    let enabled = activate.is_some();
    let label_color = if enabled {
        brume::FOREGROUND
    } else {
        brume::DISABLED_TEXT
    };

    let mut row = div()
        .id(id)
        .accessibility_id(id)
        .relative()
        .w_full()
        .min_h(px(brume::MENU_LEAF_CONTROL_HEIGHT))
        .flex()
        .items_center()
        .gap(px(brume::MENU_ITEM_GAP))
        .px(px(4.))
        .border_1()
        .border_color(gpui::transparent_black())
        .rounded(px(7.))
        .role(Role::Switch)
        .aria_label(accessible.to_owned())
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
                .text_size(px(14.))
                .line_height(px(19.))
                .text_color(label_color)
                .child(label),
        )
        .child(controls::switch_track(checked, enabled));
    if enabled || focus.is_focused(window) {
        row = row
            .track_focus(focus)
            .focus_visible(|style| style.border_color(brume::ACCENT));
    }
    if let Some(activate) = activate {
        let focus_for_press = focus.clone();
        let press = move |_: &MouseDownEvent, window: &mut Window, cx: &mut App| {
            focus_for_press.focus(window, cx);
        };
        row = row
            .on_mouse_down(MouseButton::Left, press)
            .cursor_pointer()
            .hover(|style| style.bg(brume::CONTROL_HOVER))
            .active(|style| style.bg(brume::CONTROL_PRESSED))
            .child(device_settings::hit_layer(regions));
        row = device_settings::with_activation(row, activate);
    }
    row.debug_selector(|| id.to_owned())
}

/// Append direct scroll items after Video Input.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint(
    page: &FrameGenerationPage,
    host: &Rc<RefCell<HostState>>,
    popup: Popup,
    regions: &HitRegions,
    window: &mut Window,
    cx: &mut Context<CompanionView>,
    choices: &ChoiceOverlay,
    viewport: Stateful<Div>,
) -> Stateful<Div> {
    let weak = cx.weak_entity();
    let state = host.borrow();
    let Some(snapshot) = state.view.snapshot.as_deref() else {
        return viewport.child(controls::status_note(
            "Frame generation status is not available yet.",
        ));
    };
    let generation = &snapshot.frame_generation;

    let gpu_selector = generation.gpu_selector.as_ref();
    let keys: Vec<String> = gpu_selector
        .into_iter()
        .flat_map(|selector| &selector.candidates)
        .map(|candidate| uuid_string(candidate.uuid))
        .collect();
    device_settings::DeviceSettings::retain_rows(&page.rows, &keys);

    if gpu_selector.is_none_or(|selector| !selector.enabled) && page.is_open() {
        page.close_choice();
    }

    // Positive switch painted from the projected requested mode only: a
    // refused dispatch therefore leaves it showing the still-requested mode.
    let switch = mode_switch(generation);
    let accessible = switch.reason.as_ref().map_or_else(
        || SWITCH_LABEL.to_owned(),
        |reason| format!("{SWITCH_LABEL}, {reason}"),
    );
    let activate = |intent| {
        switch_activation(
            Rc::clone(host),
            weak.clone(),
            popup,
            intent,
            page.scroll.clone(),
        )
    };
    let switch_control = mode_switch_control(
        FRAME_GENERATION_TOGGLE_ID,
        "Enable 2×",
        &accessible,
        switch.checked,
        window,
        &page.mode_toggle,
        regions,
        switch_intent(generation, &switch).map(activate),
    );
    let profile = "Favor speed over detail.";
    let performance = mode_switch_control(
        PERFORMANCE_ID,
        PERFORMANCE_LABEL,
        &format!("{PERFORMANCE_LABEL}, {profile}"),
        generation.performance,
        window,
        &page.performance_toggle,
        regions,
        profile_tokens(generation).map(|(state_token, probe_generation)| {
            activate(Intent::SetPerformance {
                state_token,
                probe_generation,
                performance: !generation.performance,
            })
        }),
    )
    .flex_shrink_0()
    .mt(px(6.));
    let upscaling = mode_switch_control(
        UPSCALING_ID,
        UPSCALING_LABEL,
        &format!("{UPSCALING_LABEL}, {UPSCALING_NOTE}"),
        generation.upscaling,
        window,
        &page.upscaling_toggle,
        regions,
        profile_tokens(generation).map(|(state_token, probe_generation)| {
            activate(Intent::SetUpscaling {
                state_token,
                probe_generation,
                upscaling: !generation.upscaling,
            })
        }),
    )
    .flex_shrink_0()
    .mt(px(6.));

    let install = install_intent(generation).map(|intent| {
        let host = Rc::clone(host);
        let activate: Activate = Rc::new(move |_, _, _| {
            host.borrow_mut()
                .frame_generation_dispatch(Some(popup), &intent);
        });
        controls::menu_row(controls::button(
            INSTALL_ID,
            "Install RIFE 4.6",
            None,
            true,
            regions,
            Some(activate),
        ))
        .track_focus(&page.install)
    });

    // Keep requested/effective state and its explanations with the switch.
    // GPU and installation remain separate scroll items so focus can reveal
    // them on a short window without moving the choice layer into the page.
    let diagnostic = install_status(&generation.install)
        .filter(|_| !matches!(generation.install, RifeInstall::Installed));
    let diagnostic_line = |text| {
        device_settings::label(text, LabelVariant::Note)
            .id(INSTALL_STATUS_ID)
            .w_full()
    };

    let mode = section_divider()
        .pb(px(0.))
        .flex_shrink_0()
        .child(
            leaf_caption("Frame Generation")
                .id("frameGenerationHeading")
                .role(Role::Heading)
                .debug_selector(|| "frameGenerationHeading".to_owned()),
        )
        .child(switch_control);
    let status = paint_status(generation, &switch).when(switch.checked, |body| {
        body.child(
            device_settings::label(NOTE, LabelVariant::Note)
                .id(FRAME_GENERATION_NOTE_ID)
                .debug_selector(|| FRAME_GENERATION_NOTE_ID.to_owned()),
        )
    });

    let explanation = |text| {
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .px(px(4.))
            .gap(px(brume::GAP_SMALL))
            .child(device_settings::label(text, LabelVariant::Note))
    };
    let performance_note = explanation(profile).when(generation.performance, |body| {
        body.child(
            device_settings::label(PERFORMANCE_WARNING, LabelVariant::Note)
                .id(PERFORMANCE_WARNING_ID)
                .accessibility_id(PERFORMANCE_WARNING_ID)
                .role(Role::Label)
                .aria_label(PERFORMANCE_WARNING)
                .debug_selector(|| PERFORMANCE_WARNING_ID.to_owned())
                .w_full()
                .text_size(px(14.))
                .line_height(px(18.))
                .text_color(brume::PLAYBACK_PAUSED),
        )
    });
    let mut viewport = viewport
        .child(mode)
        .child(status)
        .child(performance)
        .child(performance_note)
        .child(upscaling)
        .child(
            explanation(UPSCALING_NOTE).when_some(single_gpu(generation), |body, name| {
                body.child(
                    div()
                        .id(FRAME_GENERATION_GPU_ID)
                        .role(Role::Label)
                        .debug_selector(|| FRAME_GENERATION_GPU_ID.to_owned())
                        .aria_label(format!("{GPU_LABEL}: {name}"))
                        .my(px(12.))
                        .flex()
                        .items_center()
                        .text_size(px(14.))
                        .gap(px(12.))
                        .child(GPU_LABEL)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_right()
                                .truncate()
                                .text_color(brume::SECONDARY)
                                .child(name.to_owned()),
                        ),
                )
            }),
        );
    if let Some(selector) = gpu_selector {
        viewport = viewport.child(paint_gpu_selector(
            page,
            host,
            popup,
            regions,
            cx,
            (generation, selector),
            choices,
        ));
    }
    if let Some(install) = install {
        viewport.child(
            leaf_card()
                .p(px(brume::MENU_CARD_PAD_Y))
                .mt(px(brume::MENU_GROUP_GAP))
                .child(install)
                .children(diagnostic.map(diagnostic_line)),
        )
    } else {
        viewport.children(diagnostic.map(diagnostic_line))
    }
}

/// Inert projection used by the other GPUI test snapshots: every mode
/// tentable, nothing in service.
#[cfg(test)]
pub(super) fn test_projection() -> FrameGeneration {
    FrameGeneration {
        requested: FrameGenerationMode::Off,
        performance: false,
        upscaling: false,
        performance_enabled: true,
        status: FrameGenerationStatus::Off,
        state_token: "state:1".into(),
        probe_generation: "1".into(),
        probing: false,
        gpu_selector: None,
        install: RifeInstall::Installed,
        rows: FrameGenerationMode::ALL
            .iter()
            .copied()
            .map(|mode| FrameGenerationRow {
                mode,
                enabled: true,
                gpu_name: None,
                unavailable: None,
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        media::frame_generation::{
            FrameGenerationMode, FrameGenerationStatus, FrameGenerationUnavailable,
        },
        ui::projection::FrameGeneration,
    };

    fn base() -> FrameGeneration {
        test_projection()
    }

    #[test]
    fn framegen_inspector_suppresses_idle_status_and_never_promises_a_rate() {
        let mut value = base();
        assert_eq!(status_message(&value), None);
        value.requested = FrameGenerationMode::Twice;
        assert_eq!(
            status_message(&value).as_deref(),
            Some("2× requested · Not active")
        );
        value.status = FrameGenerationStatus::Generating;
        assert_eq!(status_message(&value).as_deref(), Some("Generating"));
        value.status = FrameGenerationStatus::Unavailable(FrameGenerationUnavailable::Overload);
        let status = status_message(&value).unwrap();
        assert!(status.contains(FrameGenerationUnavailable::Overload.label()));
        assert!(status.contains("Performance mode"));
        value.requested = FrameGenerationMode::Off;
        assert_eq!(
            status_message(&value),
            Some(status),
            "a fallback must not hide the failure"
        );
    }

    #[test]
    fn frame_generation_status_separates_requested_from_effective() {
        let mut value = base();
        value.requested = FrameGenerationMode::Twice;
        for (status, effective) in [
            (FrameGenerationStatus::Off, "Effective: Off"),
            (
                FrameGenerationStatus::WaitingForRepeatedFrames,
                "Effective: Waiting for repeated frames",
            ),
            (
                FrameGenerationStatus::WaitingForMotion,
                "Effective: Waiting for motion",
            ),
            (FrameGenerationStatus::Generating, "Effective: Generating"),
        ] {
            value.status = status;
            assert_eq!(
                status_lines(&value),
                ["Requested: 2× — Experimental", effective]
            );
        }
    }

    #[test]
    fn frame_generation_unavailable_reason_is_its_own_line() {
        let mut value = base();
        value.requested = FrameGenerationMode::Twice;
        value.status = FrameGenerationStatus::Unavailable(FrameGenerationUnavailable::Unsupported);
        let lines = status_lines(&value);
        assert_eq!(lines[0], "Requested: 2× — Experimental");
        assert_eq!(lines[1], "Effective: Unavailable");
        assert_eq!(lines[2], FrameGenerationUnavailable::Unsupported.label());
        assert_eq!(lines.len(), 3);
    }

    #[test]
    fn frame_generation_gpu_name_is_not_a_status() {
        let mut value = base();
        value.requested = FrameGenerationMode::Twice;
        assert_eq!(single_gpu(&value), None);
        value.rows[1].gpu_name = Some("Test GPU".into());
        assert_eq!(single_gpu(&value), Some("Test GPU"));
        value.requested = FrameGenerationMode::Off;
        assert_eq!(single_gpu(&value), Some("Test GPU"));
        // The GPU line never implies an effective mode.
        assert_eq!(status_lines(&value)[1], "Effective: Off");
    }

    #[test]
    fn frame_generation_gpu_caption_distinguishes_identically_named_adapters() {
        let selector = FrameGenerationGpuSelector {
            candidates: vec![
                FrameGenerationGpu {
                    uuid: [1; 16],
                    name: "Identical GPU".into(),
                },
                FrameGenerationGpu {
                    uuid: [2; 16],
                    name: "Identical GPU".into(),
                },
            ],
            selected: Some([2; 16]),
            enabled: true,
            requires_off: false,
        };
        assert_eq!(
            gpu_caption(&selector, &selector.candidates[0]),
            "01010101-0101-0101-0101-010101010101 · Identical GPU",
        );
        assert_eq!(
            selected_gpu_caption(&selector),
            "02020202-0202-0202-0202-020202020202 · Identical GPU",
        );
    }

    #[test]
    fn frame_generation_disabled_rows_carry_their_reasons() {
        let mut value = base();
        value.rows[1].enabled = false;
        value.rows[1].unavailable = Some(FrameGenerationUnavailable::AmbiguousGpu);
        assert!(!row_enabled(&value, FrameGenerationMode::Twice));
        assert_eq!(
            row_reason(&value, FrameGenerationMode::Twice).as_deref(),
            Some(FrameGenerationUnavailable::AmbiguousGpu.label())
        );
        assert!(row_reason(&value, FrameGenerationMode::Off).is_none());
    }

    #[test]
    fn frame_generation_off_follows_the_projected_row() {
        let mut value = base();
        assert!(row_enabled(&value, FrameGenerationMode::Off));
        // A pending native change disables every row, Off included; the UI
        // never re-enables it on its own.
        for row in &mut value.rows {
            row.enabled = false;
        }
        for mode in FrameGenerationMode::ALL.iter().copied() {
            assert!(!row_enabled(&value, mode));
        }
    }

    #[test]
    fn frame_generation_intent_binds_rendered_tokens_and_mode() {
        let mut value = base();
        value.state_token = "state:7".into();
        value.probe_generation = "3".into();
        assert_eq!(
            select_intent(&value, FrameGenerationMode::Twice),
            Some(Intent::Select {
                state_token: "state:7".into(),
                probe_generation: "3".into(),
                mode: FrameGenerationMode::Twice,
            })
        );
        // The runtime only admits `state:<decimal>`; neither a bare sequence
        // nor a malformed prefix may dispatch.
        for token in ["", "7", "state:", "state:007", "state:-1", "state: 1"] {
            value.state_token = token.into();
            assert!(
                select_intent(&value, FrameGenerationMode::Off).is_none(),
                "state token {token:?} must not dispatch"
            );
        }
        value.state_token = "state:7".into();
        for probe in ["", "latest", "01", "-1"] {
            value.probe_generation = probe.into();
            assert!(
                select_intent(&value, FrameGenerationMode::Off).is_none(),
                "probe token {probe:?} must not dispatch"
            );
        }
        // The runtime emits the probe revision as a plain decimal, including
        // its initial zero.
        value.probe_generation = "0".into();
        assert!(select_intent(&value, FrameGenerationMode::Off).is_some());
    }

    #[test]
    fn framegen_profile_switches_require_enabled_and_valid_rendered_tokens() {
        let mut value = base();
        value.state_token = "state:7".into();
        value.probe_generation = "3".into();
        assert_eq!(profile_tokens(&value), Some(("state:7".into(), "3".into())));

        value.performance_enabled = false;
        assert_eq!(profile_tokens(&value), None);
        value.performance_enabled = true;
        value.state_token = "7".into();
        assert_eq!(profile_tokens(&value), None);
        value.state_token = "state:7".into();
        value.probe_generation = "03".into();
        assert_eq!(profile_tokens(&value), None);
    }

    #[test]
    fn frame_generation_install_dispatches_only_from_current_actionable_projection() {
        let mut value = base();
        assert_eq!(install_intent(&value), None);
        value.install = RifeInstall::Available { error: None };
        assert_eq!(
            install_intent(&value),
            Some(Intent::Install {
                state_token: "state:1".into(),
                probe_generation: "1".into()
            })
        );
        value.probe_generation = "stale".into();
        assert_eq!(install_intent(&value), None);
        value.probe_generation = "1".into();
        value.install = RifeInstall::Installing;
        assert_eq!(install_intent(&value), None);
        // A broken cache is reported with its recovery text and cannot
        // dispatch another deterministic-failure install attempt.
        value.install = RifeInstall::Unavailable {
            error: Some("Remove the RIFE cache and reopen the page.".into()),
        };
        assert_eq!(install_intent(&value), None);
        assert_eq!(
            install_status(&value.install),
            Some("Remove the RIFE cache and reopen the page.")
        );
    }
}
