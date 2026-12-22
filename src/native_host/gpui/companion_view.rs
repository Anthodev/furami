//! Companion chrome. The host owns native geometry, input shape, and lifetime.
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Instant,
};

use gpui::{
    Bounds, Context, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent, KeyUpEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Render,
    Role, ScrollEvent, StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity,
    Window, canvas, div, prelude::FluentBuilder as _, px,
};

use super::{
    Action, HostState, RuntimeCoordinator, brume,
    capture_context::{self, CaptureContext},
    chrome::Popup,
    controls::{self, Activate, Activation, HitRegions, OPTIONS_ID, PAUSE_RESUME_ID},
    decisions::{self, DecisionFocus, Identity},
    install_window_close,
    settings_menu::{Navigate, Section, SettingsMenu, choice_overlay::ChoiceOverlay},
    top_chrome::{self, FocusTarget, SelectorKind, TopChrome},
    updates::{self, NoticeAction, Outcome, Ticket},
    volume,
    x11::HitRect,
};

const MENU_PAUSE_ID: &str = "gate-menu-pause-resume";
const CLOSE_ID: &str = "gate-close-qualification";
const PRIMARY_WIDTH: f32 = 96.;
const OPTIONS_WIDTH: f32 = 104.;
const PANEL_WIDTH: f32 = 216.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PaintContent {
    Blank,
    Chrome,
    ChromeWithStats,
}

/// A completed GPUI paint, not evidence of compositor presentation. Only the
/// native host may accept the epoch/extent and install its input region.
pub(super) struct CompanionPaint {
    pub(super) epoch: u64,
    pub(super) extent: (u16, u16),
    pub(super) content: PaintContent,
    pub(super) popup: Option<Popup>,
    pub(super) hits: Vec<HitRect>,
    /// Claim the whole input shape for a modal or a placed choice list.
    pub(super) modal: bool,
}

pub(super) type PanelBounds = Rc<Cell<Option<Bounds<Pixels>>>>;

pub(super) struct CompanionView {
    state: Rc<RefCell<HostState>>,
    mailbox: Rc<RefCell<Option<CompanionPaint>>>,
    root: FocusHandle,
    top: Option<TopChrome>,
    menu: Option<SettingsMenu>,
    capture_context: CaptureContext,
    primary: FocusHandle,
    options: FocusHandle,
    window_mode: FocusHandle,
    volume_slider: FocusHandle,
    volume_mute: FocusHandle,
    menu_pause: FocusHandle,
    close: FocusHandle,
    update_release: FocusHandle,
    update_dismiss: FocusHandle,
    decision_focus: DecisionFocus,
    decision_scroll: gpui::ScrollHandle,
    suspended_focus: Option<SuspendedFocus>,
    _focus_lost: Subscription,
}

struct SuspendedFocus {
    handle: FocusHandle,
    popup: Option<Popup>,
    keyboard: bool,
}

impl CompanionView {
    pub(super) fn new(
        state: Rc<RefCell<HostState>>,
        mailbox: Rc<RefCell<Option<CompanionPaint>>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let root = cx.focus_handle();
        root.focus(window, cx);
        install_window_close(window, cx, &state);
        let focus_lost = cx.on_focus_lost(window, Self::park_disabled_focus);
        let top = matches!(state.borrow().runtime, RuntimeCoordinator::Capture(_))
            .then(|| TopChrome::new(cx));
        let menu = top.is_some().then(|| SettingsMenu::new(cx));
        Self {
            state,
            mailbox,
            root,
            top,
            menu,
            capture_context: CaptureContext::new(),
            primary: cx.focus_handle(),
            options: cx.focus_handle(),
            window_mode: cx.focus_handle(),
            volume_slider: cx.focus_handle(),
            volume_mute: cx.focus_handle(),
            menu_pause: cx.focus_handle(),
            close: cx.focus_handle(),
            update_release: cx.focus_handle(),
            update_dismiss: cx.focus_handle(),
            decision_focus: DecisionFocus::new(cx),
            decision_scroll: gpui::ScrollHandle::new(),
            suspended_focus: None,
            _focus_lost: focus_lost,
        }
    }

    fn focus_targets(&self, cx: &gpui::App) -> Vec<FocusTarget> {
        let state = self.state.borrow();
        if !accepts_chrome(&state) {
            return Vec::new();
        }
        if let Some(popup) = state.chrome.popup() {
            if popup.invoker == decisions::RESET_POPUP {
                return vec![
                    focus_target(self.decision_focus.primary()),
                    focus_target(self.decision_focus.secondary()),
                ];
            }
            if let Some(section) = Section::from_popup(popup)
                && let Some(menu) = &self.menu
            {
                return menu.focus_targets(section, &state, cx);
            }
            if popup.invoker == OPTIONS_ID {
                let mut targets = Vec::with_capacity(2);
                if pause_only(state.action()).is_some() {
                    targets.push(focus_target(&self.menu_pause));
                }
                targets.push(focus_target(&self.close));
                return targets;
            }
            if let Some(top) = &self.top {
                let mut targets = top_chrome::chrome_targets(top, &state, cx);
                if targets.is_empty() {
                    targets.push(focus_target(&top_chrome::popup_root(top)));
                }
                return targets;
            }
            return Vec::new();
        }
        if let Some(top) = &self.top {
            let mut targets = top_chrome::chrome_targets(top, &state, cx);
            if state
                .view
                .snapshot
                .as_deref()
                .is_some_and(|snapshot| snapshot.can_set_gain)
            {
                targets.push(focus_target(&self.volume_slider));
                targets.push(focus_target(&self.volume_mute));
            }
            targets.extend(capture_context::targets(&self.capture_context, &state, cx));
            if state.view.snapshot.is_some() {
                targets.push(focus_target(&self.options));
            }
            if state.updates.notice().is_some() {
                targets.push(focus_target(&self.update_release));
                targets.push(focus_target(&self.update_dismiss));
            }
            targets
        } else {
            let mut targets = Vec::with_capacity(3);
            if state.action().is_some() {
                targets.push(focus_target(&self.primary));
            }
            if state.view.snapshot.is_some() {
                targets.push(focus_target(&self.window_mode));
            }
            targets.push(focus_target(&self.options));
            targets
        }
    }

    fn focus_target(
        &self,
        target: &FocusTarget,
        keyboard: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        target.handle.focus(window, cx);
        top_chrome::apply_reveal(target);
        if keyboard {
            let mut state = self.state.borrow_mut();
            if target.handle == self.volume_slider || target.handle == self.volume_mute {
                state.volume.keyboard_expand();
            }
            state.chrome.keyboard(true, Instant::now());
        }
        cx.notify();
    }

    pub(super) fn focus_selector(
        &mut self,
        keyboard: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.suspended_focus = None;
        let open = selector_popup(self.state.borrow().chrome.popup());
        if open && let Some(target) = self.focus_targets(cx).first() {
            self.focus_target(target, keyboard, window, cx);
        }
    }

    pub(super) fn request_focus(
        &mut self,
        backward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.suspended_focus = None;
        let targets = self.focus_targets(cx);
        let target = if backward {
            targets.last()
        } else {
            targets.first()
        };
        if let Some(target) = target {
            self.focus_target(target, true, window, cx);
        } else {
            self.request_video_focus();
        }
    }

    pub(super) fn dismiss_popup(
        &mut self,
        rendered: Popup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.borrow().decision_view().identity().is_some()
            || self.dismiss_menu_choice(rendered, window, cx)
        {
            return;
        }
        self.finish_mode_editor_for_popup(rendered, cx);
        let restore = {
            let mut state = self.state.borrow_mut();
            if !state.chrome.dismiss(rendered, Instant::now()) {
                return;
            }
            state.stop_top_refresh();
            state.settings_refresh_due = None;
            if !accepts_chrome(&state) {
                None
            } else if Section::from_popup(rendered).is_some() {
                state.focus_intent = true;
                Some(self.options.clone())
            } else if let Some(top) = &self.top {
                let handle = state
                    .view
                    .snapshot
                    .as_ref()
                    .and_then(|_| top_chrome::restore_handle(top, rendered.invoker));
                state.focus_intent |= handle.is_some();
                handle
            } else {
                (rendered.invoker == OPTIONS_ID).then(|| self.options.clone())
            }
        };
        self.suspended_focus = None;
        if let Some(handle) = restore {
            self.focus_target(
                &focus_target(&handle),
                window.last_input_was_keyboard(),
                window,
                cx,
            );
        } else {
            self.request_video_focus();
        }
        cx.notify();
    }

    pub(super) fn finish_mode_editor_for_popup(&self, popup: Popup, cx: &mut Context<Self>) {
        if let Some(group) = self
            .top
            .as_ref()
            .and_then(|top| top.editor_for_popup(popup))
        {
            self.finish_mode_editor(group, cx);
        }
    }

    pub(super) fn finish_mode_editor(&self, group: &FocusHandle, cx: &mut Context<Self>) {
        if let Some(top) = &self.top {
            top.finish_editor(&mut self.state.borrow_mut(), group, cx);
            cx.notify();
        }
    }

    fn request_video_focus(&self) {
        self.state.borrow_mut().return_focus_intent = true;
    }

    pub(super) fn confirm_video_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.suspended_focus = None;
        self.root.focus(window, cx);
        self.state
            .borrow_mut()
            .chrome
            .leave_keyboard(Instant::now());
    }

    fn traverse(&mut self, backward: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.suspended_focus = None;
        let focused = window.focused(cx);
        let targets = self.focus_targets(cx);
        let first = if backward {
            targets.last()
        } else {
            targets.first()
        };
        let index =
            focused.and_then(|handle| targets.iter().position(|target| target.handle == handle));
        let next = match index {
            Some(index) => {
                let next = if backward {
                    index.checked_sub(1).and_then(|index| targets.get(index))
                } else {
                    targets.get(index + 1)
                };
                let popup = self.state.borrow().chrome.popup();
                if popup.is_some_and(|popup| popup.invoker != OPTIONS_ID) {
                    next.or(first)
                } else {
                    next
                }
            }
            None => first,
        };
        if let Some(top) = &self.top
            && let Some(group) = top.focused_editor(window, cx)
            && next.is_none_or(|target| !top.editor_has_field(&target.handle, cx))
        {
            self.finish_mode_editor(group, cx);
        }
        if let Some(target) = next {
            self.focus_target(target, true, window, cx);
        } else {
            self.request_video_focus();
        }
    }

    fn park_disabled_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.root.contains_focused(window, cx) {
            return;
        }
        let focused = window.focused(cx);
        let mut state = self.state.borrow_mut();
        self.suspended_focus = focused
            .filter(|focus| {
                accepts_chrome(&state)
                    && !state.return_focus_intent
                    && (*focus == self.primary || *focus == self.menu_pause)
            })
            .map(|handle| SuspendedFocus {
                handle,
                popup: state.chrome.popup(),
                keyboard: window.last_input_was_keyboard(),
            });
        state.chrome.leave_keyboard(Instant::now());
        drop(state);
        self.root.focus(window, cx);
    }

    fn restore_enabled_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(saved) = self.suspended_focus.as_ref() else {
            return;
        };
        let eligible = {
            let state = self.state.borrow();
            accepts_chrome(&state)
                && !state.return_focus_intent
                && state.chrome.popup() == saved.popup
                && self.root.is_focused(window)
        };
        if !eligible {
            self.suspended_focus = None;
            return;
        }
        if saved.handle.is_rendered(window)
            && self
                .focus_targets(cx)
                .iter()
                .any(|target| target.handle == saved.handle)
        {
            let Some(saved) = self.suspended_focus.take() else {
                return;
            };
            saved.handle.focus(window, cx);
            if saved.keyboard && window.last_input_was_keyboard() {
                self.state
                    .borrow_mut()
                    .chrome
                    .keyboard(true, Instant::now());
            }
        }
    }

    fn dismiss_menu_choice(
        &self,
        popup: Popup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let dismissed = Section::from_popup(popup).is_some()
            && self.state.borrow().chrome.popup() == Some(popup)
            && self
                .menu
                .as_ref()
                .is_some_and(|menu| menu.close_choice(window, cx));
        if dismissed {
            cx.notify();
        }
        dismissed
    }

    fn dismiss_outside_popup(
        &mut self,
        popup: Popup,
        panel: Option<&PanelBounds>,
        choices: Option<&ChoiceOverlay>,
        position: &gpui::Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(choices) = choices.filter(|choices| choices.is_placed()) {
            if choices.contains_list(position) {
                return false;
            }
            if !choices.contains_trigger(position) && self.dismiss_menu_choice(popup, window, cx) {
                return true;
            }
        }
        if panel
            .and_then(|panel| panel.get())
            .is_some_and(|bounds| !bounds.contains(position))
        {
            self.dismiss_popup(popup, window, cx);
            return true;
        }
        false
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let modifiers = event.keystroke.modifiers;
        if matches!(event.keystroke.key.as_str(), "f11" | "escape")
            && self.state.borrow().decision_view().identity().is_some()
        {
            cx.stop_propagation();
            return;
        }
        if let Some(group) = self
            .top
            .as_ref()
            .and_then(|top| top.focused_editor(window, cx))
        {
            match event.keystroke.key.as_str() {
                "f11" | "escape" => {
                    cx.stop_propagation();
                    return;
                }
                "enter" if !modifiers.modified() => {
                    if !event.is_held {
                        self.finish_mode_editor(group, cx);
                    }
                    cx.stop_propagation();
                    return;
                }
                // Space and other printable keys reach the registered GPUI
                // input handler; only the navigation keys below are routed.
                _ => {}
            }
        }
        match event.keystroke.key.as_str() {
            "f11" if !modifiers.modified() => {
                if !event.is_held {
                    self.state.borrow_mut().request_fullscreen();
                }
            }
            "escape" if !modifiers.modified() => {
                let popup = self.state.borrow().chrome.popup();
                if !event.is_held {
                    if let Some(popup) = popup {
                        self.dismiss_popup(popup, window, cx);
                    } else {
                        self.open_menu(Section::Index, false, window, cx);
                    }
                }
            }
            "tab" if modifiers.number_of_modifiers() == u8::from(modifiers.shift) => {
                if !event.is_held {
                    self.traverse(modifiers.shift, window, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    pub(super) fn check_updates_on_launch(&mut self, window: &Window, cx: &mut Context<Self>) {
        let check = {
            let mut state = self.state.borrow_mut();
            if !state.started || state.quit_requested || state.quit_authorized {
                return;
            }
            let preference = state.runtime.check_updates_at_launch();
            state.updates.launch(preference)
        };
        if let Some(check) = check {
            check.spawn(window, cx);
        }
    }

    pub(super) fn check_updates_manually(
        &mut self,
        popup: Popup,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let check = {
            let mut state = self.state.borrow_mut();
            if !matches!(state.runtime, RuntimeCoordinator::Capture(_))
                || !state.can_dispatch_playback_menu(popup)
            {
                return;
            }
            state.updates.manual()
        };
        if let Some(check) = check {
            check.spawn(window, cx);
        }
        cx.notify();
    }

    pub(super) fn finish_update_check(
        &mut self,
        ticket: Ticket,
        outcome: Outcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let removed = {
            let mut state = self.state.borrow_mut();
            if !state.started || state.quit_requested || state.quit_authorized {
                return;
            }
            let previous = state.updates.notice().map(|(ticket, _)| ticket);
            state.updates.finish(ticket, outcome);
            state.update_notice_changed(previous);
            previous.is_some() && state.updates.notice().is_none()
        };
        if removed {
            self.restore_update_focus(window, cx);
        }
        cx.notify();
    }

    fn dismiss_update_notice(
        &mut self,
        ticket: Ticket,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        {
            let mut state = self.state.borrow_mut();
            if !state.updates.dismiss(ticket) {
                return;
            }
            state.update_notice_changed(Some(ticket));
        }
        self.restore_update_focus(window, cx);
        cx.notify();
    }

    fn restore_update_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.update_release.is_focused(window) || self.update_dismiss.is_focused(window) {
            let options = self.options.is_rendered(window) && accepts_chrome(&self.state.borrow());
            let handle = if options { &self.options } else { &self.root };
            handle.focus(window, cx);
        }
    }

    fn arm_update_notice(&mut self, ticket: Ticket, window: &Window, cx: &mut Context<Self>) {
        if !self.state.borrow_mut().updates.arm_notice(ticket) {
            return;
        }
        let timer = cx.background_executor().timer(updates::NOTICE_DURATION);
        cx.spawn_in(window, async move |view, cx| {
            timer.await;
            let _ = cx.update(|window, cx| {
                let _ = view.update(cx, |view, cx| {
                    view.dismiss_update_notice(ticket, window, cx)
                });
            });
        })
        .detach();
    }

    fn paint_update_notice(
        &mut self,
        regions: &HitRegions,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let (ticket, offer) = self
            .state
            .borrow()
            .updates
            .notice()
            .map(|(ticket, offer)| (ticket, offer.clone()))?;
        let state = Rc::clone(&self.state);
        let release: Activate = Rc::new(move |_, _, cx| {
            let state = state.borrow();
            if update_notice_is_actionable(&state, ticket) {
                state.updates.open_offer(ticket, cx);
            }
        });
        let view = cx.weak_entity();
        let dismiss: Activate = Rc::new(move |_, window, cx| {
            let _ = view.update(cx, |view, cx| {
                if update_notice_is_actionable(&view.state.borrow(), ticket) {
                    view.dismiss_update_notice(ticket, window, cx);
                }
            });
        });
        self.arm_update_notice(ticket, window, cx);
        Some(updates::paint_notice(
            window.viewport_size().width,
            &offer,
            regions,
            NoticeAction {
                activate: release,
                focus: &self.update_release,
            },
            NoticeAction {
                activate: dismiss,
                focus: &self.update_dismiss,
            },
        ))
    }

    fn open_menu(
        &mut self,
        section: Section,
        accessibility: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        {
            let mut state = self.state.borrow_mut();
            if state.chrome.popup().is_some() || !accepts_chrome(&state) {
                return;
            }
            let now = Instant::now();
            if self.menu.is_some() {
                state.open_capture_menu(section, now);
            } else {
                state.chrome.open_popup(OPTIONS_ID, now);
            }
            state.focus_intent |= accessibility;
        }
        self.suspended_focus = None;
        if let Some(first) = self.focus_targets(cx).first() {
            first.handle.focus(window, cx);
        }
        cx.notify();
    }

    fn menu_navigation(popup: Popup, cx: &Context<Self>) -> Navigate {
        let weak = cx.weak_entity();
        Rc::new(move |section, source, window, cx| {
            let Some(view) = weak.upgrade() else {
                return;
            };
            view.update(cx, |this, cx| {
                {
                    let state = this.state.borrow();
                    if state.chrome.popup() != Some(popup) || !accepts_chrome(&state) {
                        return;
                    }
                }
                {
                    let mut state = this.state.borrow_mut();
                    if state.chrome.popup() != Some(popup) {
                        return;
                    }
                    state.open_capture_menu(section, Instant::now());
                    state.focus_intent |= source == Activation::Accessibility;
                }
                this.suspended_focus = None;
                if let Some(first) = this.focus_targets(cx).first() {
                    this.focus_target(first, source != Activation::Pointer, window, cx);
                }
                cx.notify();
            });
        })
    }

    fn options_action(cx: &Context<Self>) -> Activate {
        let weak = cx.weak_entity();
        Rc::new(move |source, window, cx| {
            if let Some(view) = weak.upgrade() {
                view.update(cx, |view, cx| {
                    view.open_menu(
                        Section::Root,
                        source == Activation::Accessibility,
                        window,
                        cx,
                    );
                });
            }
        })
    }

    fn window_mode_action(cx: &Context<Self>) -> Activate {
        let weak = cx.weak_entity();
        Rc::new(move |source, _, cx| {
            if let Some(view) = weak.upgrade() {
                view.update(cx, |this, cx| {
                    let mut state = this.state.borrow_mut();
                    if state.chrome.popup().is_none() && state.request_fullscreen_from_control() {
                        state.focus_intent |= source == Activation::Accessibility;
                        cx.notify();
                    }
                });
            }
        })
    }

    fn primary_action(
        &self,
        rendered: Option<Action>,
        popup: Option<Popup>,
        cx: &Context<Self>,
    ) -> Option<Activate> {
        let rendered = rendered?;
        let weak = cx.weak_entity();
        Some(Rc::new(move |source, window, cx| {
            if let Some(view) = weak.upgrade() {
                view.update(cx, |this, cx| {
                    {
                        let mut state = this.state.borrow_mut();
                        if !accepts_chrome(&state)
                            || state.chrome.popup() != popup
                            || state.action() != Some(rendered)
                        {
                            return;
                        }
                        state.focus_intent |= source == Activation::Accessibility;
                        state.activate(rendered);
                    }
                    let target = if popup.is_some() {
                        &this.menu_pause
                    } else {
                        &this.primary
                    };
                    target.focus(window, cx);
                    cx.notify();
                });
            }
        }))
    }

    fn close_action(&self, popup: Popup, cx: &Context<Self>) -> Activate {
        let weak = cx.weak_entity();
        Rc::new(move |_, _, cx| {
            if let Some(view) = weak.upgrade() {
                view.update(cx, |this, cx| {
                    let mut state = this.state.borrow_mut();
                    if accepts_chrome(&state) && state.chrome.dismiss(popup, Instant::now()) {
                        state.request_close();
                        cx.notify();
                    }
                });
            }
        })
    }

    /// Paint the published volume rail and wire its dispatch and hover. The
    /// rail records its full extent in the frame's [`HitRegions`], so presses
    /// over it belong to the companion rather than the video child.
    fn volume_rail(
        &self,
        window: &mut Window,
        regions: &HitRegions,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let weak = cx.weak_entity();
        let dispatch: volume::Dispatch = Rc::new(move |intent, source, _window, cx| {
            if let Some(view) = weak.upgrade() {
                view.update(cx, |this, cx| {
                    {
                        let mut state = this.state.borrow_mut();
                        if state.apply_volume(intent) {
                            state.focus_intent |= source == Activation::Accessibility;
                        }
                    }
                    cx.notify();
                });
            }
        });
        let hover: volume::Hover = {
            let weak = cx.weak_entity();
            Rc::new(move |hovered, _, cx| {
                if let Some(view) = weak.upgrade() {
                    view.update(cx, |this, cx| {
                        if this.state.borrow_mut().volume.hover(hovered) {
                            cx.notify();
                        }
                    });
                }
            })
        };
        let state = self.state.borrow();
        let expanded = state
            .volume
            .expanded(self.volume_slider.contains_focused(window, cx));
        let (enabled, percent, muted) =
            state
                .view
                .snapshot
                .as_deref()
                .map_or((false, 0, true), |snapshot| {
                    (
                        snapshot.can_set_gain,
                        snapshot.live.volume_percent,
                        snapshot.live.muted,
                    )
                });
        volume::rail(
            volume::Rail {
                viewport: window.viewport_size(),
                expanded,
                enabled,
                visual_focus: self.volume_slider.contains_focused(window, cx)
                    && window.last_input_was_keyboard(),
                volume_percent: percent,
                muted,
            },
            &self.volume_slider,
            &self.volume_mute,
            regions,
            state.volume.drag_handle(),
            hover,
            dispatch,
        )
        .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
            let outcome = this.state.borrow_mut().volume_wheel(event, true);
            if outcome != volume::WheelOutcome::Ignore {
                this.state.borrow_mut().chrome.wheel(Instant::now());
                cx.stop_propagation();
                cx.notify();
            }
        }))
    }
}

impl Render for CompanionView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (epoch, opacity, popup, action, paused, enabled, qualification, stats_hidden, reset) = {
            let state = self.state.borrow();
            (
                state.overlay_epoch,
                state.overlay_opacity,
                state.chrome.popup(),
                state.action(),
                state.view.paused,
                accepts_chrome(&state),
                matches!(state.runtime, RuntimeCoordinator::Qualification(_)),
                state.view.stats_hidden,
                state
                    .decision_view()
                    .identity()
                    .filter(|identity| matches!(identity, Identity::Reset(_))),
            )
        };
        let regions = HitRegions::new();
        let gate_popup = popup.filter(|popup| popup.invoker == OPTIONS_ID);
        let capture_menu =
            popup.and_then(|popup| Section::from_popup(popup).map(|section| (popup, section)));
        let choices = capture_menu.map(|_| ChoiceOverlay::default());
        if let Some(menu) = &mut self.menu {
            menu.reconcile(capture_menu.map(|(popup, _)| popup));
        }
        let blank = opacity <= 0.;
        let mut content = if blank {
            PaintContent::Blank
        } else {
            PaintContent::Chrome
        };
        let modal = !blank
            && reset.is_some()
            && popup.is_some_and(|popup| popup.invoker == decisions::RESET_POPUP);
        let mut chrome = div().absolute().inset_0().opacity(opacity);

        let panel = popup.filter(|_| enabled).map(|_| Rc::new(Cell::new(None)));

        if !blank
            && reset.is_none()
            && let Some(top) = &mut self.top
        {
            chrome = chrome.child(top_chrome::paint(
                top,
                &self.state,
                popup,
                enabled,
                panel.as_ref(),
                &regions,
                window,
                cx,
            ));
            if popup.is_none() {
                chrome = chrome.child(self.volume_rail(window, &regions, cx));
            }
            let (context, stats_visible) = capture_context::paint(
                &self.capture_context,
                &self.state,
                stats_hidden,
                &regions,
                window,
                cx,
            );
            if stats_visible {
                content = PaintContent::ChromeWithStats;
            }
            chrome = chrome.child(context);
        }
        if !blank
            && enabled
            && reset.is_none()
            && let Some(menu) = &mut self.menu
        {
            let margin = px(brume::WINDOW_MARGIN);
            let options = controls::button(
                "optionsTrigger",
                "Options",
                brume::icon("adjustments"),
                popup.is_none(),
                &regions,
                popup.is_none().then(|| Self::options_action(cx)),
            )
            .aria_label("Capture options")
            .when(popup.is_none(), |button| button.track_focus(&self.options))
            .absolute()
            .right(margin)
            .bottom(margin);
            chrome = chrome.child(options);
            if let (Some((popup, section)), Some(choices)) = (capture_menu, choices.as_ref()) {
                let size = window.viewport_size();
                let bottom = margin + px(brume::CONTROL_HEIGHT + brume::GAP);
                let width = px(brume::MENU_WIDTH).min((size.width - margin * 2.).max(px(1.)));
                let height = (size.height - bottom - margin).max(px(1.));
                let body = menu.paint(
                    &self.state,
                    (popup, section),
                    (height - px(2.)).max(px(1.)), // reserve the panel's borders
                    &Self::menu_navigation(popup, cx),
                    &regions,
                    choices,
                    window,
                    cx,
                );
                chrome = chrome.child(
                    div()
                        .id("capture-menu-panel")
                        .debug_selector(|| "capture-menu-panel".to_owned())
                        .absolute()
                        .right(margin)
                        .bottom(bottom)
                        .w(width)
                        .max_h(height)
                        .rounded(px(brume::RADIUS_MENU))
                        .border_1()
                        .border_color(brume::SEPARATOR)
                        .bg(brume::panel_background())
                        .children(panel.as_ref().map(|panel| measure_panel(Rc::clone(panel))))
                        .child(body),
                );
            }
        }
        if modal && let Some(identity) = reset {
            let state = self.state.borrow();
            let weak = cx.weak_entity();
            let dispatch: decisions::Dispatch = Rc::new(move |intent, source, _, cx| {
                if let Some(view) = weak.upgrade() {
                    view.update(cx, |this, cx| {
                        let mut state = this.state.borrow_mut();
                        if state.chrome.popup() == popup
                            && state.dispatch_decision(identity, intent)
                        {
                            state.focus_intent |= source == Activation::Accessibility;
                            cx.notify();
                        }
                    });
                }
            });
            if let Some(body) = decisions::paint(
                state.decision_view(),
                &self.decision_focus,
                &regions,
                Some(&self.decision_scroll),
                &dispatch,
            ) {
                let margin = px(brume::WINDOW_MARGIN);
                let width = px(decisions::WIDTH)
                    .min((window.viewport_size().width - margin * 2.).max(px(1.)));
                chrome = chrome
                    .child(div().absolute().inset_0().bg(gpui::rgba(0x00000060)))
                    .child(
                        div()
                            .id("settings-reset-modal")
                            .absolute()
                            .right(margin)
                            .bottom(margin)
                            .w(width)
                            .p(px(brume::EDGE))
                            .rounded(px(brume::RADIUS_SURFACE))
                            .border_1()
                            .border_color(brume::DIVIDER)
                            .bg(brume::MENU_SURFACE)
                            .children(panel.as_ref().map(|panel| measure_panel(Rc::clone(panel))))
                            .child(body),
                    );
            }
        }
        if !blank && qualification {
            let (label, icon) = primary_presentation(action, paused);
            let margin = px(brume::WINDOW_MARGIN);
            let hit = px(brume::HIT_TARGET);
            let fullscreen = self.state.borrow().view.fullscreen;
            let window_available = enabled && gate_popup.is_none();
            let (window_label, window_icon) = if fullscreen {
                ("Windowed", "minimize")
            } else {
                ("Fullscreen", "maximize")
            };
            chrome = chrome.child(
                controls::button(
                    "qualification-window-mode",
                    window_label,
                    brume::icon(window_icon),
                    window_available,
                    &regions,
                    window_available.then(|| Self::window_mode_action(cx)),
                )
                .when(window_available, |button| {
                    button.track_focus(&self.window_mode)
                })
                .absolute()
                .left(margin)
                .top(margin)
                .h(hit),
            );
            let ribbon = div()
                .absolute()
                .right(margin)
                .top(margin)
                .flex()
                .gap(px(brume::GAP))
                .rounded(px(brume::RADIUS_RIBBON))
                .bg(brume::panel_background());
            if let Some(popup) = gate_popup {
                // No underlying actionable ribbon nodes or input regions while
                // the panel is open. Outside presses go to the managed root.
                if qualification {
                    chrome = chrome.child(
                        ribbon
                            .child(
                                div()
                                    .w(px(PRIMARY_WIDTH))
                                    .h(hit)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(label),
                            )
                            .child(
                                div()
                                    .w(px(OPTIONS_WIDTH))
                                    .h(hit)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child("Options"),
                            )
                            .text_color(brume::FOREGROUND)
                            .child(separator_outline(brume::RADIUS_RIBBON)),
                    );
                }
                let menu_action = pause_only(action);
                chrome = chrome.child(
                    div()
                        .id("gate-options-popup")
                        .accessibility_id("gate-options-popup")
                        .role(Role::Group)
                        .aria_label("Options")
                        .absolute()
                        .right(margin)
                        .top(margin + hit + margin)
                        .w(px(PANEL_WIDTH))
                        .p(margin)
                        .flex()
                        .flex_col()
                        .rounded(px(brume::RADIUS_SURFACE))
                        .bg(brume::panel_background())
                        .children(panel.as_ref().map(|panel| measure_panel(Rc::clone(panel))))
                        .child(
                            controls::button(
                                MENU_PAUSE_ID,
                                if paused { "Resume" } else { "Pause" },
                                brume::icon(if paused { "play" } else { "pause" }),
                                menu_action.is_some(),
                                &regions,
                                self.primary_action(menu_action, Some(popup), cx),
                            )
                            .when(menu_action.is_some(), |button| {
                                button.track_focus(&self.menu_pause)
                            })
                            .h(hit),
                        )
                        .child(
                            controls::button(
                                CLOSE_ID,
                                if qualification {
                                    "Close qualification"
                                } else {
                                    "Close Furami"
                                },
                                brume::icon("x"),
                                enabled,
                                &regions,
                                enabled.then(|| self.close_action(popup, cx)),
                            )
                            .when(enabled, |button| button.track_focus(&self.close))
                            .h(hit),
                        )
                        .child(separator_outline(brume::RADIUS_SURFACE)),
                );
            } else {
                let weak = cx.weak_entity();
                let options: Activate = Rc::new(move |source, window, cx| {
                    if let Some(view) = weak.upgrade() {
                        view.update(cx, |this, cx| {
                            this.open_menu(
                                Section::Root,
                                source == Activation::Accessibility,
                                window,
                                cx,
                            );
                        });
                    }
                });
                chrome = chrome.child(
                    ribbon
                        .child(
                            controls::button(
                                PAUSE_RESUME_ID,
                                label,
                                brume::icon(icon),
                                action.is_some(),
                                &regions,
                                self.primary_action(action, None, cx),
                            )
                            .when(action.is_some(), |button| button.track_focus(&self.primary))
                            .w(px(PRIMARY_WIDTH))
                            .h(hit),
                        )
                        .child(
                            controls::button(
                                OPTIONS_ID,
                                "Options",
                                brume::icon("settings"),
                                enabled,
                                &regions,
                                enabled.then_some(options),
                            )
                            .when(enabled, |button| button.track_focus(&self.options))
                            .w(px(OPTIONS_WIDTH))
                            .h(hit),
                        )
                        .child(separator_outline(brume::RADIUS_RIBBON)),
                );
            }
        }
        // A popup still owns the entire native input shape. Keep a new
        // notice pending until its buttons can be used without punching through.
        if enabled && popup.is_none() && reset.is_none() {
            chrome = chrome.children(self.paint_update_notice(&regions, window, cx));
        }
        let choice_list = choices.as_ref().and_then(ChoiceOverlay::paint);
        let pointer_panel = panel.clone();
        let pointer_choices = choices.clone();

        div()
            .id("furami-companion")
            .size_full()
            .relative()
            .track_focus(&self.root)
            .on_key_down(cx.listener(Self::key_down))
            .on_key_up(cx.listener(|this, event: &KeyUpEvent, _, cx| {
                if event.keystroke.key == "f11" {
                    this.state.borrow_mut().f11_release();
                    cx.stop_propagation();
                }
            }))
            .capture_any_mouse_down(
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if let Some(popup) = popup
                        && this.dismiss_outside_popup(
                            popup,
                            pointer_panel.as_ref(),
                            pointer_choices.as_ref(),
                            &event.position,
                            window,
                            cx,
                        )
                    {
                        cx.stop_propagation();
                        return;
                    }
                    let mut state = this.state.borrow_mut();
                    if event.button == MouseButton::Left {
                        state.volume.cancel_drag();
                    }
                    if event.button == MouseButton::Left && accepts_chrome(&state) {
                        this.suspended_focus = None;
                        state.chrome.leave_keyboard(Instant::now());
                        state.chrome.press(true, Instant::now());
                        state.focus_intent = true;
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, _| {
                    let mut state = this.state.borrow_mut();
                    state.volume.cancel_drag();
                    state.chrome.press(false, Instant::now());
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, _| {
                    let mut state = this.state.borrow_mut();
                    state.volume.cancel_drag();
                    state.chrome.press(false, Instant::now());
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, _| {
                let mut state = this.state.borrow_mut();
                if event.pressed_button != Some(MouseButton::Left) {
                    state.volume.cancel_drag();
                }
                state.volume.pointer();
                state.chrome.pointer(event.position, Instant::now());
            }))
            .child(chrome)
            .children(choice_list)
            .child(paint_marker(
                epoch,
                content,
                popup,
                panel,
                regions,
                move || modal || choices.as_ref().is_some_and(ChoiceOverlay::is_placed),
                cx.weak_entity(),
            ))
    }
}

fn focus_target(handle: &FocusHandle) -> FocusTarget {
    FocusTarget::plain(handle)
}

fn selector_popup(popup: Option<Popup>) -> bool {
    popup.is_some_and(|popup| SelectorKind::from_invoker(popup.invoker).is_some())
}

fn update_notice_is_actionable(state: &HostState, ticket: Ticket) -> bool {
    accepts_chrome(state)
        && state.chrome.popup().is_none()
        && state
            .updates
            .notice()
            .is_some_and(|(active, _)| active == ticket)
}

fn accepts_chrome(state: &HostState) -> bool {
    state.accepts_input() && state.view.close_dialog.is_empty() && state.overlay_opacity > 0.
}

fn pause_only(action: Option<Action>) -> Option<Action> {
    action.filter(|action| matches!(action, Action::TogglePause(..)))
}

fn primary_presentation(action: Option<Action>, paused: bool) -> (&'static str, &'static str) {
    match action {
        Some(Action::Open) => ("Open", "play"),
        _ if paused => ("Resume", "play"),
        _ => ("Pause", "pause"),
    }
}

fn hit_rect(bounds: Bounds<Pixels>) -> HitRect {
    HitRect {
        left: bounds.origin.x.into(),
        top: bounds.origin.y.into(),
        right: (bounds.origin.x + bounds.size.width).into(),
        bottom: (bounds.origin.y + bounds.size.height).into(),
    }
}

/// Paint-only `SEPARATOR` outline matching the ordinary ribbon and menus.
/// The qualification ribbon sizes to its imposed child cells and the gate
/// panel to its imposed width, so a container `border_1` would grow the
/// ribbon or shrink the panel's clickable content; this absolute overlay
/// has no handler (hence no hitbox) and draws the same 1 px liseré inside
/// the existing outer bounds instead, leaving placement, clickable zones
/// and focus untouched. Append it as the container's last child.
fn separator_outline(radius: f32) -> impl IntoElement {
    div()
        .absolute()
        .inset_0()
        .rounded(px(radius))
        .border_1()
        .border_color(brume::SEPARATOR)
}

pub(super) fn measure_panel(panel: PanelBounds) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), _, _| panel.set(Some(bounds)),
    )
    .absolute()
    .inset_0()
}

fn paint_marker(
    epoch: u64,
    content: PaintContent,
    popup: Option<Popup>,
    panel: Option<PanelBounds>,
    regions: HitRegions,
    claim_backdrop: impl FnOnce() -> bool + 'static,
    view: WeakEntity<CompanionView>,
) -> impl IntoElement {
    let blank = content == PaintContent::Blank;
    // A final sibling, so all the interactive elements have gone through
    // layout and paint. The marker itself has no input, color, or a11y node.
    canvas(
        |_, _, _| (),
        move |_, (), window, _| {
            let size = window.viewport_size();
            let scale = window.scale_factor();
            let Some(extent) = device_extent(size.width, size.height, scale) else {
                return;
            };
            let hits = if blank {
                Vec::new()
            } else if popup.is_some() {
                panel
                    .and_then(|panel| panel.get())
                    .map(hit_rect)
                    .into_iter()
                    .collect()
            } else {
                regions.rects().into_iter().map(hit_rect).collect()
            };
            // Only a list placed in this paint needs input beyond the panel.
            let modal = claim_backdrop();
            window.on_next_frame(move |window, app| {
                // This callback is scheduled from actual paint, not render.
                // The host must still check native bounds, mapping, and epoch.
                if let Some(view) = view.upgrade() {
                    view.update(app, |view, cx| {
                        let current = {
                            let state = view.state.borrow();
                            state.overlay_epoch == epoch
                                && (state.overlay_opacity <= 0.) == blank
                                && state.chrome.popup() == popup
                        };
                        if current {
                            *view.mailbox.borrow_mut() = Some(CompanionPaint {
                                epoch,
                                extent,
                                content,
                                popup,
                                hits,
                                modal,
                            });
                            view.restore_enabled_focus(window, cx);
                            if !blank
                                && selector_popup(popup)
                                && let Some(top) = &view.top
                                && !top_chrome::popup_root(top).contains_focused(window, cx)
                            {
                                let keyboard = window.last_input_was_keyboard();
                                view.focus_selector(keyboard, window, cx);
                            }
                        }
                    });
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

fn device_extent(width: Pixels, height: Pixels, scale: f32) -> Option<(u16, u16)> {
    fn axis(length: Pixels, scale: f32) -> Option<u16> {
        let device = (f32::from(length) * scale).round();
        (1. ..=f32::from(u16::MAX))
            .contains(&device)
            .then_some(device as u16)
    }
    Some((axis(width, scale)?, axis(height, scale)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpui_host_companion_extent_rounds_logical_size_at_fractional_scale() {
        assert_eq!(device_extent(px(480.), px(540.), 1.5), Some((720, 810)));
        assert_eq!(device_extent(px(641.), px(401.), 1.5), Some((962, 602)));
    }

    #[test]
    fn gpui_host_companion_extent_refuses_impossible_native_sizes() {
        assert_eq!(device_extent(px(0.), px(540.), 1.), None);
        assert_eq!(device_extent(px(800.), px(540.), f32::NAN), None);
        assert_eq!(device_extent(px(40_000.), px(540.), 2.), None);
    }
}

#[cfg(all(test, feature = "gpui-tests"))]
mod interaction_tests {
    use super::*;
    use crate::ui::projection::{IntervalRange, Rate, RateRow, Rational, Selection};
    use gpui::{Keystroke, PlatformInput, TestAppContext, VisualTestContext};

    fn activate_with_enter(cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            let keystroke = Keystroke::parse("enter").unwrap();
            // The test keystroke helper only sends key down; GPUI buttons
            // synthesize a click when the same activation key is released.
            window.dispatch_keystroke(keystroke.clone(), cx);
            window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
        });
    }

    #[cfg(debug_assertions)]
    fn assert_visible_in(cx: &mut VisualTestContext, item: &'static str, viewport: &'static str) {
        let item_bounds = cx.debug_bounds(item).expect("focused item painted");
        let viewport_bounds = cx.debug_bounds(viewport).expect("viewport painted");
        assert!(
            item_bounds.top() >= viewport_bounds.top() - px(1.)
                && item_bounds.bottom() <= viewport_bounds.bottom() + px(1.),
            "{item}: {item_bounds:?} is clipped vertically by {viewport}: {viewport_bounds:?}"
        );
    }

    #[cfg(debug_assertions)]
    #[gpui::test]
    fn gpui_host_framegen_leaf_prioritizes_state_in_a_compact_sheet(cx: &mut TestAppContext) {
        let (runtime, cleanup) =
            crate::ui::runtime::CaptureRuntime::for_frame_generation_gpu_test();
        let mut runtime = RuntimeCoordinator::Capture(runtime);
        let mut snapshot = runtime
            .poll()
            .ui_snapshot
            .expect("capture projection")
            .as_ref()
            .clone();
        snapshot.frame_generation.status =
            crate::media::frame_generation::FrameGenerationStatus::WaitingForRepeatedFrames;
        let mut host = HostState::new(runtime, None, "");
        host.view.snapshot = Some(snapshot.into());
        host.overlay_opacity = 1.;
        host.started = true;
        host.chrome
            .reconcile(true, host.view.snapshot.as_deref(), Instant::now());
        host.chrome
            .open_popup(Section::FrameGeneration.invoker(), Instant::now());
        let mailbox = Rc::clone(&host.companion_paint);
        let state = Rc::new(RefCell::new(host));
        let (_, cx) = cx.add_window_view(|window, cx| {
            CompanionView::new(Rc::clone(&state), mailbox, window, cx)
        });

        for width in [740., 300.] {
            cx.simulate_resize(gpui::size(px(width), px(600.)));
            cx.update(|window, cx| window.draw(cx).clear(cx));
            let bounds = |cx: &mut VisualTestContext, id| cx.debug_bounds(id).expect(id);
            let panel = bounds(cx, "capture-menu-panel");
            let back = bounds(cx, "menuBack");
            let title = bounds(cx, "menuTitle");
            let version = bounds(cx, "menuVersion");
            let row = bounds(cx, "frameGenerationSelector");
            let status = bounds(cx, "frameGenerationStatus");
            let effective = bounds(cx, "frameGenerationEffectiveValue");
            let performance = bounds(cx, "frameGenerationPerformance");
            let upscaling = bounds(cx, "frameGenerationUpscaling");
            let gpu = bounds(cx, "frameGenerationGpuSelector");
            assert_eq!(panel.size.width, px(brume::MENU_WIDTH.min(width - 16.)));
            assert_eq!(back.center().y, title.center().y);
            assert_eq!(back.center().y, version.center().y);
            assert!(back.right() < title.left() && title.right() < version.left());
            assert!(title.bottom() < row.top() && row.bottom() <= status.top());
            assert!(
                status.top() - row.bottom() <= px(6.),
                "status belongs to the switch card"
            );
            assert!(status.top() <= effective.top() && effective.bottom() <= status.bottom());
            assert!(
                status.bottom() < performance.top()
                    && performance.bottom() < upscaling.top()
                    && upscaling.bottom() < gpu.top(),
                "all switches precede the hardware choice"
            );
            assert_eq!(row.left(), back.left() + px(1.), "one card border");
            let inset = f32::from(back.left() - panel.left()) / f32::from(panel.size.width);
            assert!(
                (0.031..0.038).contains(&inset),
                "adaptive panel inset {inset}"
            );
            assert!(status.right() < panel.right());
            assert!(effective.right() <= status.right());
        }

        if let RuntimeCoordinator::Capture(runtime) = &mut state.borrow_mut().runtime {
            cleanup(runtime);
        }
    }

    #[cfg(debug_assertions)]
    #[gpui::test]
    fn gpui_host_preferences_tab_reveals_controls_in_short_window(cx: &mut TestAppContext) {
        use super::super::preferences_page;
        use gpui::size;

        let mut runtime = RuntimeCoordinator::for_companion_view_test();
        let mut snapshot = runtime.poll().ui_snapshot.expect("Preferences projection");
        Rc::make_mut(&mut snapshot).settings.path = "/tmp/furami-test-settings.json".into();
        let mut host = HostState::new(runtime, None, "");
        host.view.snapshot = Some(snapshot);
        host.overlay_opacity = 1.;
        host.started = true;
        let now = Instant::now();
        host.chrome
            .reconcile(true, host.view.snapshot.as_deref(), now);
        host.chrome.open_popup(Section::Preferences.invoker(), now);

        let mailbox = Rc::clone(&host.companion_paint);
        let state = Rc::new(RefCell::new(host));
        let (view, cx) = cx.add_window_view(|window, cx| {
            CompanionView::new(Rc::clone(&state), mailbox, window, cx)
        });
        cx.simulate_resize(size(px(1000.), px(850.)));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let full_panel = cx.debug_bounds("capture-menu-panel").unwrap();
        assert!(full_panel.size.width <= px(510.), "{full_panel:?}");
        // This fixture includes a persistence warning above the ordinary groups.
        assert!(full_panel.size.height <= px(670.), "{full_panel:?}");
        let full_bounds = |cx: &mut VisualTestContext, id| cx.debug_bounds(id).expect(id);
        let stats = full_bounds(cx, preferences_page::STATS_ID);
        let logging = full_bounds(cx, preferences_page::LOGGING_ID);
        let update = full_bounds(cx, preferences_page::UPDATE_CHECK_ID);
        let disclosure = full_bounds(cx, preferences_page::DETAILS_ID);
        assert!(stats.size.height >= px(40.) && disclosure.size.height >= px(40.));
        assert!(logging.size.height > stats.size.height && update.size.height > stats.size.height);
        assert!(disclosure.bottom() <= full_panel.bottom());

        cx.simulate_resize(size(px(480.), px(435.)));
        let targets = cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            let targets = view.read(cx).focus_targets(cx);
            targets[0].handle.focus(window, cx);
            window.draw(cx).clear(cx);
            targets
        });
        let ids = [
            "menuBack",
            preferences_page::STATS_ID,
            preferences_page::LOGGING_ID,
            preferences_page::UPDATE_CHECK_ID,
            preferences_page::RESET_ID,
            preferences_page::DETAILS_ID,
        ];
        assert_eq!(targets.len(), ids.len());
        let panel = cx.debug_bounds("capture-menu-panel").unwrap();
        assert!(
            cx.debug_bounds(preferences_page::DETAILS_ID)
                .unwrap()
                .bottom()
                > panel.bottom()
        );
        let mut visit = |index: usize, keystroke| {
            cx.simulate_keystrokes(keystroke);
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                assert!(targets[index].handle.is_focused(window));
            });
            let id = ids[index];
            let bounds = cx.debug_bounds(id).unwrap();
            assert!(
                bounds.top() >= panel.top() && bounds.bottom() <= panel.bottom(),
                "{id} not fully visible: {bounds:?} outside {panel:?}"
            );
        };
        for index in 1..ids.len() {
            visit(index, "tab");
        }
        for index in (0..ids.len() - 1).rev() {
            visit(index, "shift-tab");
        }
    }

    #[gpui::test]
    fn gpui_host_settings_choice_geometry_and_navigation(cx: &mut TestAppContext) {
        use crate::ui::projection::{AudioInputRow, FormatRow, OutputRow, RifeInstall};

        let (runtime, cleanup) =
            crate::ui::runtime::CaptureRuntime::for_frame_generation_gpu_test();
        let mut runtime = RuntimeCoordinator::Capture(runtime);
        let mut snapshot = runtime
            .poll()
            .ui_snapshot
            .expect("capture projection")
            .as_ref()
            .clone();
        assert!(snapshot.selection.is_some());
        snapshot.can_edit_selection = true;
        // The installation card puts the short GPU list's trigger high
        // enough for a downward list; the 16-row device lists open upward.
        snapshot.frame_generation.install = RifeInstall::Available { error: None };
        snapshot.catalog.format_rows = (0..16)
            .map(|i| FormatRow {
                key: format!("format-{i}"),
                label: if i == 1 {
                    concat!(
                        "External USB capture device on the secondary dock – 3840 × 2160 ",
                        "progressive, 59.94 Hz, uncompressed 10-bit YUV 4:2:2; ",
                        "supports variable refresh rate and HDR passthrough (recommended)"
                    )
                    .into()
                } else {
                    format!("Format {i}")
                },
                fourcc: "NV12".into(),
                eligible: i != 0,
                reason: "Unavailable format".into(),
            })
            .collect();
        snapshot.catalog.audio_input_rows = (0..16)
            .map(|i| AudioInputRow {
                key: format!("input-{i}"),
                label: format!("Input {i}"),
                eligible: i != 0,
                reason: "Unavailable input".into(),
            })
            .collect();
        snapshot.output.rows = (0..16)
            .map(|i| OutputRow {
                key: format!("output-{i}"),
                label: format!("Output {i}"),
                name: format!("Sink {i}"),
                eligible: i != 0,
                reason: "Unavailable route".into(),
            })
            .collect();

        let mut host = HostState::new(runtime, None, "");
        let fixture = Rc::new(snapshot);
        host.view.snapshot = Some(Rc::clone(&fixture));
        host.overlay_opacity = 1.;
        host.started = true;
        host.chrome
            .reconcile(true, host.view.snapshot.as_deref(), Instant::now());
        let mailbox = Rc::clone(&host.companion_paint);
        let state = Rc::new(RefCell::new(host));
        let (view, cx) = cx.add_window_view(|window, cx| {
            CompanionView::new(Rc::clone(&state), mailbox, window, cx)
        });
        let matrix = [
            (
                Section::Capture,
                "captureFormatSelector",
                "captureFormatChoices",
                "captureFormatSelector_row_format-1",
                Some((
                    "captureFormatSelector_row_format-0",
                    "captureFormatSelector_row_format-15",
                )),
            ),
            (
                Section::Audio,
                "audioInputSelector",
                "audioInputChoices",
                "audioInputSelector_row_input-1",
                Some((
                    "audioInputSelector_row_input-0",
                    "audioInputSelector_row_input-15",
                )),
            ),
            (
                Section::Audio,
                "audioOutputSelector",
                "audioOutputChoices",
                "audioOutputSelector_row_output-1",
                Some((
                    "audioOutputSelector_row_output-0",
                    "audioOutputSelector_row_output-15",
                )),
            ),
            (
                Section::FrameGeneration,
                "frameGenerationGpuSelector",
                "frameGenerationGpuChoices",
                "frameGenerationGpuSelector_row_01010101-0101-0101-0101-010101010101",
                None,
            ),
        ];
        let click = |cx: &mut VisualTestContext, point| {
            cx.simulate_mouse_down(point, MouseButton::Left, gpui::Modifiers::default());
            cx.simulate_mouse_up(point, MouseButton::Left, gpui::Modifiers::default());
            cx.update(|window, cx| window.draw(cx).clear(cx));
        };
        // Opening a device selector refreshes the runtime catalog. A new
        // projection can replace our synthetic rows, but the open choice
        // and focus belong to the view and must survive the refresh.
        let restore_fixture = |cx: &mut VisualTestContext| {
            view.update(cx, |_, cx| {
                state.borrow_mut().view.snapshot = Some(Rc::clone(&fixture));
                cx.notify();
            });
            cx.update(|window, cx| window.draw(cx).clear(cx));
        };
        let mut sides = [false; 2];
        for (section, id, list_id, first_enabled, end_rows) in matrix {
            view.update(cx, |_, view_cx| {
                state
                    .borrow_mut()
                    .chrome
                    .open_popup(section.invoker(), Instant::now());
                view_cx.notify();
            });
            cx.simulate_resize(gpui::size(px(740.), px(700.)));
            cx.update(|window, cx| window.draw(cx).clear(cx));
            let popup = state.borrow().chrome.popup();
            let bounds = |cx: &mut VisualTestContext| {
                (
                    cx.debug_bounds("capture-menu-panel").expect("menu panel"),
                    cx.debug_bounds(id).expect("choice trigger"),
                )
            };
            let closed = bounds(cx);
            click(cx, closed.1.center());
            restore_fixture(cx);
            let list = cx.debug_bounds(list_id).expect("list painted");
            let below = list.top() >= closed.1.bottom();
            assert!(
                below || list.bottom() <= closed.1.top(),
                "{id} overlaps its trigger"
            );
            sides[usize::from(below)] = true;
            assert!(list.left() >= px(brume::WINDOW_MARGIN));
            assert!(list.top() >= px(brume::WINDOW_MARGIN));
            assert!(list.right() <= px(740. - brume::WINDOW_MARGIN));
            assert!(list.bottom() <= px(700. - brume::WINDOW_MARGIN));
            assert!(list.size.height <= px(brume::POPUP_MAX_LIST_HEIGHT));
            eprintln!(
                "{id}: panel {:?}, trigger {:?}, list {list:?}",
                closed.0, closed.1
            );
            assert_visible_in(cx, first_enabled, list_id);
            if id == "captureFormatSelector" {
                let row = cx.debug_bounds(first_enabled).expect("long choice");
                assert!(
                    row.size.height > px(brume::CONTROL_HEIGHT),
                    "a long name wraps in the list instead of being clipped: {row:?}"
                );
            }
            if let Some((disabled, _)) = end_rows {
                let disabled = cx.debug_bounds(disabled).expect("unavailable row visible");
                click(cx, disabled.center());
                assert_eq!(
                    state.borrow().chrome.popup(),
                    popup,
                    "disabled row must not close page"
                );
                assert!(
                    cx.debug_bounds(list_id).is_some(),
                    "disabled row must not close list"
                );
            }
            assert_eq!(
                bounds(cx),
                closed,
                "{id} must not reflow the panel or trigger"
            );
            let trigger = cx.update(|window, cx| window.focused(cx).expect("focused trigger"));
            cx.simulate_keystrokes("tab");
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                let targets = view.read(cx).focus_targets(cx);
                let index = targets
                    .iter()
                    .position(|target| target.handle == trigger)
                    .unwrap();
                assert!(targets[index + 1].handle.is_focused(window));
            });
            if let Some((_, last_enabled)) = end_rows {
                let tabs = ["tab"; 14].join(" ");
                cx.simulate_keystrokes(&tabs);
                cx.update(|window, cx| window.draw(cx).clear(cx));
                assert_visible_in(cx, last_enabled, list_id);
            }
            cx.simulate_keystrokes("escape");
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                assert!(trigger.is_focused(window));
            });
            assert_eq!(
                state.borrow().chrome.popup(),
                popup,
                "{id} Escape must keep page"
            );
            assert!(cx.debug_bounds(first_enabled).is_none());
            assert_eq!(bounds(cx), closed, "{id} closed");

            activate_with_enter(cx);
            restore_fixture(cx);
            assert!(
                cx.debug_bounds(list_id).is_some(),
                "{id} opened by keyboard"
            );
            let outside = if section == Section::Audio {
                gpui::point(closed.0.right() - px(2.), closed.0.top() + px(2.))
            } else {
                gpui::point(px(2.), px(2.))
            };
            click(cx, outside);
            assert_eq!(
                state.borrow().chrome.popup(),
                popup,
                "{id} outside press first closes list"
            );
            assert!(cx.debug_bounds(first_enabled).is_none());
            assert_eq!(bounds(cx), closed);
            click(cx, gpui::point(px(2.), px(2.)));
            assert_eq!(state.borrow().chrome.popup(), None);
        }
        assert_eq!(
            sides, [true; 2],
            "matrix exercises both upward and downward placement"
        );

        // The narrow Audio page scrolls to the trigger before opening; only
        // the options' viewport scrolls when tabbing through the choice list.
        view.update(cx, |_, cx| {
            state
                .borrow_mut()
                .chrome
                .open_popup(Section::Audio.invoker(), Instant::now());
            cx.notify();
        });
        cx.simulate_resize(gpui::size(px(360.), px(240.)));
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            let targets = view.read(cx).focus_targets(cx);
            // Audio page targets end with refresh, output, mute, legacy:
            // focus refresh so Tab lands on the output trigger.
            targets[targets.len() - 4].handle.focus(window, cx);
        });
        cx.simulate_keystrokes("tab");
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert_visible_in(cx, "audioOutputSelector", "capture-menu-panel");
        let trigger = cx.debug_bounds("audioOutputSelector").unwrap();
        let panel = cx.debug_bounds("capture-menu-panel").unwrap();
        activate_with_enter(cx);
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(cx.debug_bounds("audioOutputSelector"), Some(trigger));
        assert_eq!(cx.debug_bounds("capture-menu-panel"), Some(panel));
        let audio_popup = state.borrow().chrome.popup();
        let backdrop = || {
            state
                .borrow()
                .companion_paint
                .borrow()
                .as_ref()
                .expect("companion paint reported")
                .modal
        };
        let hide_output = |cx: &mut VisualTestContext| {
            let list = cx.debug_bounds("audioOutputChoices").expect("output list");
            cx.update(|window, cx| {
                window.simulate_next_frame(cx);
            });
            assert!(backdrop(), "a placed list needs the native backdrop");

            // Scroll the Audio page, not the floating list.
            let position = gpui::point(panel.left() + px(2.), panel.center().y);
            assert!(panel.contains(&position) && !list.contains(&position));
            cx.simulate_event(gpui::ScrollEvent {
                position,
                delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(240.))),
                ..Default::default()
            });
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                window.simulate_next_frame(cx);
            });
            let trigger = cx
                .debug_bounds("audioOutputSelector")
                .expect("output trigger");
            assert!(
                trigger.top() >= panel.bottom(),
                "the trigger must be fully clipped"
            );
            assert!(cx.debug_bounds("audioOutputChoices").is_none());
            assert_eq!(state.borrow().chrome.popup(), audio_popup);
            assert!(!backdrop(), "a hidden list must release native input");
        };
        hide_output(cx);

        cx.simulate_keystrokes("tab");
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            let targets = view.read(cx).focus_targets(cx);
            assert!(
                // Mute immediately follows Output; Legacy audio is last.
                targets[targets.len() - 2].handle.is_focused(window),
                "Tab from Output must move to Mute, not an invisible choice"
            );
        });
        assert!(cx.debug_bounds("audioOutputChoices").is_none());
        assert_visible_in(cx, "audioOutputMute", "capture-menu-panel");

        // Also hide Output after focus has moved into an option that will
        // disappear from the dispatch tree.
        cx.simulate_keystrokes("shift-tab");
        activate_with_enter(cx);
        let first_option = cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            let targets = view.read(cx).focus_targets(cx);
            let trigger = targets
                .iter()
                .position(|target| target.handle.is_focused(window))
                .expect("Output trigger focused");
            targets[trigger + 1].handle.clone()
        });
        cx.simulate_keystrokes("tab");
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            assert!(first_option.is_focused(window));
        });
        assert_visible_in(cx, "audioOutputSelector_row_output-1", "audioOutputChoices");
        hide_output(cx);
        cx.simulate_keystrokes("tab");
        cx.update(|window, cx| {
            let targets = view.read(cx).focus_targets(cx);
            assert!(
                targets.first().unwrap().handle.is_focused(window),
                "Tab from a removed option must re-enter the page"
            );
        });

        // With only the Settings panel left, an outside press must not be
        // consumed by a vanished list.
        click(cx, gpui::point(px(2.), px(2.)));
        assert!(state.borrow().chrome.popup().is_none());

        let mut host = state.borrow_mut();
        let RuntimeCoordinator::Capture(runtime) = &mut host.runtime else {
            unreachable!("capture fixture");
        };
        cleanup(runtime);
    }

    fn framegen_gpu_menu() -> (
        HostState,
        impl FnOnce(&mut crate::ui::runtime::CaptureRuntime),
    ) {
        let (runtime, cleanup) =
            crate::ui::runtime::CaptureRuntime::for_frame_generation_gpu_test();
        let mut runtime = RuntimeCoordinator::Capture(runtime);
        let snapshot = runtime
            .poll()
            .ui_snapshot
            .expect("verified capture projection");
        let mut host = HostState::new(runtime, None, "");
        host.view.snapshot = Some(snapshot);
        host.overlay_opacity = 1.;
        host.started = true;
        host.chrome
            .reconcile(true, host.view.snapshot.as_deref(), Instant::now());
        host.chrome
            .open_popup(Section::FrameGeneration.invoker(), Instant::now());
        (host, cleanup)
    }

    #[cfg(debug_assertions)]
    #[gpui::test]
    fn gpui_host_framegen_profile_switches_are_independent(cx: &mut TestAppContext) {
        use crate::media::frame_generation::FrameGenerationMode;

        let (host, cleanup) = framegen_gpu_menu();
        let popup = host.chrome.popup().expect("frame generation popup");
        let attempt = host.view.snapshot.as_ref().unwrap().generation.clone();
        let mailbox = Rc::clone(&host.companion_paint);
        let state = Rc::new(RefCell::new(host));
        let (view, cx) = cx.add_window_view(|window, cx| {
            CompanionView::new(Rc::clone(&state), mailbox, window, cx)
        });
        cx.simulate_resize(gpui::size(px(480.), px(540.)));
        let (performance, upscaling) = cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            let targets = view.read(cx).focus_targets(cx);
            targets[0].handle.focus(window, cx);
            window.draw(cx).clear(cx);
            (targets[1].handle.clone(), targets[2].handle.clone())
        });
        let check = |cx: &mut VisualTestContext, focus: &FocusHandle, fast: bool, upscale: bool| {
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                assert!(focus.is_focused(window));
            });
            let host = state.borrow();
            assert_eq!(host.chrome.popup(), Some(popup));
            let snapshot = host.view.snapshot.as_ref().unwrap();
            assert!(snapshot.intent_error.is_none());
            assert_eq!(snapshot.generation, attempt);
            assert_eq!(
                snapshot.frame_generation.requested,
                FrameGenerationMode::Off
            );
            assert!(snapshot.frame_generation.performance_enabled);
            assert_eq!(snapshot.frame_generation.performance, fast);
            assert_eq!(snapshot.frame_generation.upscaling, upscale);
            drop(host);
            assert_visible_in(cx, "frameGenerationNote", "frameGenerationViewport");
            assert_visible_in(cx, "frameGenerationUpscaling", "frameGenerationViewport");
            let warning = cx.debug_bounds("frameGenerationPerformanceWarning");
            assert_eq!(warning.is_some(), fast);
            if fast {
                assert_visible_in(
                    cx,
                    "frameGenerationPerformanceWarning",
                    "frameGenerationViewport",
                );
            }
        };

        let click = |cx: &mut VisualTestContext, id| {
            let center = cx.debug_bounds(id).expect(id).center();
            cx.simulate_mouse_down(center, MouseButton::Left, gpui::Modifiers::default());
            cx.simulate_mouse_up(center, MouseButton::Left, gpui::Modifiers::default());
        };

        cx.simulate_keystrokes("tab tab");
        check(cx, &upscaling, false, false);
        activate_with_enter(cx);
        check(cx, &upscaling, false, true);
        cx.simulate_keystrokes("shift-tab");
        check(cx, &performance, false, true);
        activate_with_enter(cx);
        check(cx, &performance, true, true);
        click(cx, "frameGenerationUpscaling");
        check(cx, &upscaling, true, false);
        click(cx, "frameGenerationPerformance");
        check(cx, &performance, false, false);

        if let RuntimeCoordinator::Capture(runtime) = &mut state.borrow_mut().runtime {
            cleanup(runtime);
        }
    }

    #[gpui::test]
    fn gpui_host_framegen_gpu_keyboard_selects_second_adapter(cx: &mut TestAppContext) {
        let (host, cleanup) = framegen_gpu_menu();
        let original_attempt = host.view.snapshot.as_ref().unwrap().generation.clone();
        let popup = host.chrome.popup().expect("frame generation popup");
        let mailbox = Rc::clone(&host.companion_paint);
        let state = Rc::new(RefCell::new(host));
        let (view, cx) = cx.add_window_view(|window, cx| {
            CompanionView::new(Rc::clone(&state), mailbox, window, cx)
        });
        // Two GPU rows don't fit in the nested list viewport at this height.
        cx.simulate_resize(gpui::size(px(480.), px(140.)));
        let (performance, upscaling, gpu_trigger) = cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            let targets = view.read(cx).focus_targets(cx);
            let [back, performance, upscaling, gpu_trigger] = targets.as_slice() else {
                panic!("expected Back, Performance, Upscaling and Vulkan GPU targets");
            };
            assert!(gpu_trigger.handle.is_rendered(window));
            back.handle.focus(window, cx);
            window.draw(cx).clear(cx);
            (
                performance.handle.clone(),
                upscaling.handle.clone(),
                gpu_trigger.handle.clone(),
            )
        });

        cx.simulate_keystrokes("tab");
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            // An ambiguous GPU disables 2×, not the profile switches.
            assert!(performance.is_focused(window));
        });
        #[cfg(debug_assertions)]
        assert_visible_in(cx, "frameGenerationPerformance", "frameGenerationViewport");

        cx.simulate_keystrokes("tab");
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            assert!(upscaling.is_focused(window));
        });
        #[cfg(debug_assertions)]
        assert_visible_in(cx, "frameGenerationUpscaling", "frameGenerationViewport");

        cx.simulate_keystrokes("tab");
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            assert!(gpu_trigger.is_focused(window));
        });

        activate_with_enter(cx);
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            let targets = view.read(cx).focus_targets(cx);
            assert_eq!(targets.len(), 6);
            assert!(gpu_trigger.is_focused(window));
            assert!(targets[5].handle.is_rendered(window));
        });
        #[cfg(debug_assertions)]
        assert_visible_in(cx, "frameGenerationGpuSelector", "frameGenerationViewport");

        cx.simulate_keystrokes("tab tab");
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            assert!(view.read(cx).focus_targets(cx)[5].handle.is_focused(window));
        });
        #[cfg(debug_assertions)]
        {
            let second = "frameGenerationGpuSelector_row_02020202-0202-0202-0202-020202020202";
            assert_visible_in(cx, second, "frameGenerationGpuChoices");
            assert_visible_in(cx, "frameGenerationGpuSelector", "frameGenerationViewport");
        }

        activate_with_enter(cx);
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            // Selecting a GPU enables the 2x switch, which joins the Tab chain.
            let targets = view.read(cx).focus_targets(cx);
            assert_eq!(targets.len(), 5);
            assert!(gpu_trigger.is_focused(window));
            let state = state.borrow();
            assert_eq!(state.chrome.popup(), Some(popup));
            let snapshot = state.view.snapshot.as_ref().unwrap();
            let generation = &snapshot.frame_generation;
            assert_eq!(
                generation.gpu_selector.as_ref().unwrap().selected,
                Some([2; 16]),
            );
            assert_eq!(
                generation.requested,
                crate::media::frame_generation::FrameGenerationMode::Off,
            );
            assert_eq!(snapshot.generation, original_attempt);
            assert!(snapshot.intent_error.is_none());
        });
        #[cfg(debug_assertions)]
        assert_visible_in(cx, "frameGenerationGpuSelector", "frameGenerationViewport");

        activate_with_enter(cx);
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            assert_eq!(view.read(cx).focus_targets(cx).len(), 7);
        });
        cx.simulate_keystrokes("escape");
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            assert!(gpu_trigger.is_focused(window));
            assert_eq!(view.read(cx).focus_targets(cx).len(), 5);
            assert_eq!(state.borrow().chrome.popup(), Some(popup));
        });
        cx.simulate_keystrokes("escape");
        let mut host = state.borrow_mut();
        assert_eq!(host.chrome.popup(), None);
        let RuntimeCoordinator::Capture(runtime) = &mut host.runtime else {
            unreachable!("capture fixture");
        };
        cleanup(runtime);
    }

    #[gpui::test]
    fn gpui_host_framegen_switch_activates_and_retains_focus(cx: &mut TestAppContext) {
        exercise_framegen_toggle(cx, false);
    }

    #[gpui::test]
    fn gpui_host_ribbon_framegen_activates_and_retains_focus(cx: &mut TestAppContext) {
        exercise_framegen_toggle(cx, true);
    }

    fn exercise_framegen_toggle(cx: &mut TestAppContext, ribbon: bool) {
        use crate::media::frame_generation::FrameGenerationMode;

        let (runtime, mut complete_reopen, cleanup) =
            crate::ui::runtime::CaptureRuntime::for_framegen_switch_test();
        let mut runtime = RuntimeCoordinator::Capture(runtime);
        let initial = runtime
            .poll()
            .ui_snapshot
            .expect("verified capture projection");
        let chosen = runtime.select_frame_generation_gpu(
            &initial.frame_generation.state_token,
            &initial.frame_generation.probe_generation,
            [2; 16],
        );
        let snapshot = chosen.ui_snapshot.expect("GPU choice projection");
        assert!(snapshot.frame_generation.rows.iter().all(|row| row.enabled));
        let mut host = HostState::new(runtime, None, "");
        host.view.snapshot = Some(snapshot);
        host.overlay_opacity = 1.;
        host.started = true;
        host.chrome
            .reconcile(true, host.view.snapshot.as_deref(), Instant::now());
        if !ribbon {
            host.chrome
                .open_popup(Section::FrameGeneration.invoker(), Instant::now());
        }
        let popup = host.chrome.popup();
        let mailbox = Rc::clone(&host.companion_paint);
        let state = Rc::new(RefCell::new(host));
        let (view, cx) = cx.add_window_view(|window, cx| {
            CompanionView::new(Rc::clone(&state), mailbox, window, cx)
        });
        let switch_handle = cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            let targets = view.read(cx).focus_targets(cx);
            let index = if ribbon {
                assert!(targets.len() >= 6, "expected all six ribbon controls");
                4
            } else {
                assert_eq!(
                    targets.len(),
                    5,
                    "expected Back, three switches and Vulkan GPU"
                );
                1
            };
            targets[index - 1].handle.focus(window, cx);
            window.draw(cx).clear(cx);
            targets[index].handle.clone()
        });

        // Keyboard activation on the focused switch requests Twice; the
        // reopen transition disables the switch but must retain its focus.
        cx.simulate_keystrokes("tab");
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            assert!(switch_handle.is_focused(window));
        });
        activate_with_enter(cx);
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            let state = state.borrow();
            let snapshot = state.view.snapshot.as_ref().unwrap();
            assert_eq!(
                snapshot.frame_generation.requested,
                FrameGenerationMode::Twice
            );
            assert!(snapshot.intent_error.is_none());
            assert_eq!(state.chrome.popup(), popup);
            assert!(
                switch_handle.is_focused(window),
                "accepted toggle must retain focus during reopen"
            );
            assert!(!snapshot.frame_generation.performance_enabled);
            if !ribbon {
                assert_eq!(
                    view.read(cx).focus_targets(cx).len(),
                    1,
                    "only Back remains available during reopen"
                );
            }
            assert!(
                view.read(cx)
                    .focus_targets(cx)
                    .iter()
                    .all(|target| target.handle != switch_handle),
                "transition-disabled switch leaves the Tab chain"
            );
        });
        // Blocked during the transition: keyboard activation is a no-op.
        activate_with_enter(cx);
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            let state = state.borrow();
            let snapshot = state.view.snapshot.as_ref().unwrap();
            assert_eq!(
                snapshot.frame_generation.requested,
                FrameGenerationMode::Twice
            );
            assert!(snapshot.intent_error.is_none());
            assert!(switch_handle.is_focused(window));
        });

        // Completing the reopen re-enables the checked switch in place.
        let update = {
            let mut host = state.borrow_mut();
            let RuntimeCoordinator::Capture(runtime) = &mut host.runtime else {
                unreachable!("capture fixture")
            };
            complete_reopen(runtime)
        };
        state.borrow_mut().consume(update);
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            let state = state.borrow();
            let snapshot = state.view.snapshot.as_ref().unwrap();
            assert_eq!(
                snapshot.frame_generation.requested,
                FrameGenerationMode::Twice
            );
            assert!(snapshot.frame_generation.rows.iter().all(|row| row.enabled));
            assert!(switch_handle.is_focused(window));
            assert!(
                view.read(cx)
                    .focus_targets(cx)
                    .iter()
                    .any(|target| target.handle == switch_handle)
            );
        });

        // Pointer activation toggles back Off, with the same retention and
        // blocked-transition behaviour. Pointer bounds need a debug build.
        #[cfg(debug_assertions)]
        {
            cx.simulate_keystrokes("tab");
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                assert!(!switch_handle.is_focused(window));
            });
            let id = if ribbon {
                "ribbon-frame-generation"
            } else {
                "frameGenerationSelector"
            };
            let center = cx.debug_bounds(id).expect("switch painted").center();
            cx.simulate_mouse_down(center, gpui::MouseButton::Left, gpui::Modifiers::default());
            cx.simulate_mouse_up(center, gpui::MouseButton::Left, gpui::Modifiers::default());
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                let state = state.borrow();
                let snapshot = state.view.snapshot.as_ref().unwrap();
                assert_eq!(
                    snapshot.frame_generation.requested,
                    FrameGenerationMode::Off
                );
                assert!(snapshot.intent_error.is_none());
                assert!(
                    switch_handle.is_focused(window),
                    "pointer toggle must retain focus during reopen"
                );
            });
            // Blocked pointer activation during the transition is a no-op.
            let center = cx
                .debug_bounds(id)
                .expect("switch painted while retained")
                .center();
            cx.simulate_mouse_down(center, gpui::MouseButton::Left, gpui::Modifiers::default());
            cx.simulate_mouse_up(center, gpui::MouseButton::Left, gpui::Modifiers::default());
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                let state = state.borrow();
                let snapshot = state.view.snapshot.as_ref().unwrap();
                assert_eq!(
                    snapshot.frame_generation.requested,
                    FrameGenerationMode::Off
                );
                assert!(snapshot.intent_error.is_none());
            });
            let update = {
                let mut host = state.borrow_mut();
                let RuntimeCoordinator::Capture(runtime) = &mut host.runtime else {
                    unreachable!("capture fixture")
                };
                complete_reopen(runtime)
            };
            state.borrow_mut().consume(update);
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                let state = state.borrow();
                let snapshot = state.view.snapshot.as_ref().unwrap();
                assert_eq!(
                    snapshot.frame_generation.requested,
                    FrameGenerationMode::Off
                );
                assert!(snapshot.frame_generation.rows.iter().all(|row| row.enabled));
                assert!(switch_handle.is_focused(window));
            });
        }

        if !ribbon {
            cx.simulate_keystrokes("escape");
        }
        let mut host = state.borrow_mut();
        assert_eq!(host.chrome.popup(), None);
        let RuntimeCoordinator::Capture(runtime) = &mut host.runtime else {
            unreachable!("capture fixture")
        };
        cleanup(runtime);
    }

    #[test]
    fn framegen_switch_state_tracks_requested_mode_and_preserves_turning_off() {
        use super::super::frame_generation::{mode_switch, test_projection};
        use crate::media::frame_generation::{FrameGenerationMode, FrameGenerationUnavailable};
        use crate::ui::projection::RifeInstall;

        // Unchecked (Off) with 2x available: toggling targets Twice.
        let value = test_projection();
        let switch = mode_switch(&value);
        assert!(!switch.checked);
        assert!(switch.enabled);
        assert_eq!(switch.target, FrameGenerationMode::Twice);
        assert_eq!(switch.reason, None);

        // Unchecked with 2x unavailable: disabled, reason from the Twice row.
        let mut value = test_projection();
        value.rows[1].enabled = false;
        value.rows[1].unavailable = Some(FrameGenerationUnavailable::AmbiguousGpu);
        let switch = mode_switch(&value);
        assert!(!switch.checked && !switch.enabled);
        assert_eq!(switch.target, FrameGenerationMode::Twice);
        assert_eq!(
            switch.reason.as_deref(),
            Some(FrameGenerationUnavailable::AmbiguousGpu.label())
        );

        // Checked (2x requested) stays turn-off-able through Off even while
        // Twice is unavailable: the switch targets the Off row.
        value.requested = FrameGenerationMode::Twice;
        let switch = mode_switch(&value);
        assert!(switch.checked && switch.enabled);
        assert_eq!(switch.target, FrameGenerationMode::Off);
        assert_eq!(switch.reason, None);

        // Checked but Off is projected disabled: disabled checked switch,
        // carrying the Off row's reason.
        value.rows[0].enabled = false;
        value.rows[0].unavailable = Some(FrameGenerationUnavailable::Unsupported);
        let switch = mode_switch(&value);
        assert!(switch.checked && !switch.enabled);
        assert_eq!(switch.target, FrameGenerationMode::Off);
        assert_eq!(
            switch.reason.as_deref(),
            Some(FrameGenerationUnavailable::Unsupported.label())
        );

        // GPU detection in progress: the Twice row is disabled with no
        // typed unavailable reason, so the switch carries the detection
        // context instead of a bare disabled state.
        let mut value = test_projection();
        value.rows[1].enabled = false;
        value.probing = true;
        let switch = mode_switch(&value);
        assert!(!switch.checked && !switch.enabled);
        assert_eq!(switch.reason.as_deref(), Some("Detecting GPUs\u{2026}"));

        // RIFE install in progress: same no-reason disable, install context.
        value.probing = false;
        value.install = RifeInstall::Installing;
        let switch = mode_switch(&value);
        assert!(!switch.enabled);
        assert_eq!(
            switch.reason.as_deref(),
            Some("Installing RIFE 4.6\u{2026}")
        );

        // Reopen/transition: capture unverified disables both rows with no
        // typed reason, in either direction of the switch.
        value.install = RifeInstall::Installed;
        value.rows[0].enabled = false;
        let switch = mode_switch(&value);
        assert!(!switch.checked && !switch.enabled);
        assert_eq!(
            switch.reason.as_deref(),
            Some("Frame generation is being reconfigured\u{2026}")
        );
        value.requested = FrameGenerationMode::Twice;
        let switch = mode_switch(&value);
        assert!(switch.checked && !switch.enabled);
        assert_eq!(switch.target, FrameGenerationMode::Off);
        assert_eq!(
            switch.reason.as_deref(),
            Some("Frame generation is being reconfigured\u{2026}")
        );

        // Malformed rendered tokens can never dispatch, so the switch is
        // disabled even when the target row is projected enabled, and that
        // internal invariant is not dressed up as a contextual reason.
        let mut value = test_projection();
        value.state_token = "7".into();
        let switch = mode_switch(&value);
        assert!(!switch.enabled);
        assert_eq!(switch.reason, None);
    }

    #[gpui::test]
    fn gpui_host_companion_escape_editing_preserves_selector_and_outside_closes(
        cx: &mut TestAppContext,
    ) {
        cx.update(super::super::text_field::register_keys);
        let mut runtime = RuntimeCoordinator::for_companion_view_test();
        let mut snapshot = runtime
            .poll()
            .ui_snapshot
            .expect("initial capture projection");
        let projection = Rc::make_mut(&mut snapshot);
        projection.can_edit_selection = true;
        projection.selection = Some(Selection {
            source_key: "fixture".into(),
            source_label: "Capture fixture".into(),
            source_available: true,
            size: None,
            rate: Some(Rate {
                numerator: 60,
                denominator: 1,
                text: "60/1".into(),
            }),
            format_policy: "auto",
            manual_format_key: String::new(),
            requested_format_label: String::new(),
            resolved_format_label: String::new(),
            audio_enabled: false,
            audio_input_key: String::new(),
            audio_input_label: String::new(),
            renderer: Default::default(),
        });
        projection.catalog.interval_ranges.push(IntervalRange {
            format_key: "NV12".into(),
            kind: "continuous",
            min: Rational {
                numerator: 1,
                denominator: 60,
            },
            max: Rational {
                numerator: 1,
                denominator: 30,
            },
            step: None,
        });
        projection.catalog.rate_rows.push(RateRow {
            key: "60/1".into(),
            label: "60 fps".into(),
            numerator: 60,
            denominator: 1,
            exact: "60/1".into(),
            eligible: true,
            reason: String::new(),
        });
        let mut host = HostState::new(runtime, None, "");
        host.view.snapshot = Some(snapshot);
        host.overlay_opacity = 1.;
        host.started = true;
        host.chrome
            .reconcile(true, host.view.snapshot.as_deref(), Instant::now());
        host.chrome.open_popup(top_chrome::RATE_ID, Instant::now());
        let popup = host.chrome.popup().expect("open rate selector");
        let mailbox = Rc::clone(&host.companion_paint);
        let state = Rc::new(RefCell::new(host));
        let (view, cx) = cx.add_window_view(|window, cx| {
            CompanionView::new(Rc::clone(&state), mailbox, window, cx)
        });
        let (field, panel, invoker) = cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            let top = view.read(cx).top.as_ref().expect("capture chrome");
            let panel = top_chrome::popup_root(top);
            let field = top
                .first_mode_field()
                .expect("rendered manual framerate field")
                .clone();
            let invoker = top_chrome::restore_handle(top, top_chrome::RATE_ID).unwrap();
            assert!(panel.is_rendered(window));
            let focus = field.read(cx).handle();
            assert!(focus.is_rendered(window));
            focus.focus(window, cx);
            window.draw(cx).clear(cx);
            (field, panel, invoker)
        });

        cx.simulate_keystrokes("end 5");
        cx.update(|_, cx| {
            assert_eq!(field.read(cx).text(), "60/15");
            assert!(field.read(cx).is_dirty());
        });

        cx.simulate_keystrokes("escape");
        assert_eq!(state.borrow().chrome.popup(), Some(popup));
        assert!(
            state
                .borrow()
                .view
                .snapshot
                .as_deref()
                .and_then(|snapshot| snapshot.intent_error.as_ref())
                .is_none()
        );
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            assert!(panel.is_rendered(window));
            let field = field.read(cx);
            assert!(field.handle().is_focused(window));
            assert_eq!(field.text(), "60/15");
            assert!(field.is_dirty());
        });

        cx.simulate_keystrokes("tab");
        assert_eq!(state.borrow().chrome.popup(), Some(popup));
        {
            let state = state.borrow();
            let refusal = state
                .view
                .snapshot
                .as_deref()
                .and_then(|snapshot| snapshot.intent_error.as_ref())
                .expect("guarded setRate refusal");
            assert_eq!(refusal.action, "setRate");
            assert_eq!(refusal.field, "rate");
        }
        cx.update(|window, cx| {
            let field = field.read(cx);
            assert!(!field.handle().is_focused(window));
            assert!(!field.is_dirty());
            assert_eq!(field.text(), "60/15");
        });

        cx.simulate_keystrokes("escape");
        assert_eq!(state.borrow().chrome.popup(), None);
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            assert!(!panel.is_rendered(window));
            assert!(invoker.is_focused(window));
        });
    }
}
