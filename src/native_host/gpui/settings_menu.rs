//! Capture settings navigation inside the companion's single popup surface.

use std::{cell::RefCell, rc::Rc, time::Instant};

use gpui::{
    AnyElement, App, Context, Div, FocusHandle, Pixels, Role, ScrollHandle, Stateful, Window, div,
    point, prelude::*, px,
};

#[cfg(test)]
use crate::ui::projection::Selection;
use crate::ui::projection::Snapshot;

#[path = "choice_overlay.rs"]
pub(super) mod choice_overlay;
use choice_overlay::ChoiceOverlay;

use super::{
    HostState, brume,
    chrome::Popup,
    companion_view::{CompanionView, PanelBounds, measure_panel},
    controls::{self, Activate, Activation, HitRegions},
    device_settings::{self, DeviceSettings, Page as DevicePage},
    frame_generation::{self, FrameGenerationPage},
    playback_menu::{self, MenuGroup, PlaybackMenu},
    preferences_page::{self, PreferencesPage},
    top_chrome::FocusTarget,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Section {
    Root,
    Index,
    Capture,
    FrameGeneration,
    Audio,
    Preferences,
}

impl Section {
    pub(super) const fn invoker(self) -> &'static str {
        match self {
            Self::Root => "menu",
            Self::Index => "menu-settings",
            Self::Capture => "menu-capture",
            Self::FrameGeneration => "menu-framegen",
            Self::Audio => "menu-audio",
            Self::Preferences => "menu-preferences",
        }
    }

    pub(super) fn from_popup(popup: Popup) -> Option<Self> {
        Some(match popup.invoker {
            "menu" => Self::Root,
            "menu-settings" => Self::Index,
            "menu-capture" => Self::Capture,
            "menu-framegen" => Self::FrameGeneration,
            "menu-audio" => Self::Audio,
            "menu-preferences" => Self::Preferences,
            _ => return None,
        })
    }

    // Older popup invokers still identify their original surface, but never
    // introduce another level of navigation inside the inspector.
    const fn tab(self) -> Self {
        match self {
            Self::Audio | Self::Preferences => self,
            _ => Self::Capture,
        }
    }
}

const TABS: [(Section, &str, &str); 3] = [
    (Section::Capture, "menuTabCapture", "Capture"),
    (Section::Audio, "menuTabAudio", "Audio"),
    (Section::Preferences, "menuTabPreferences", "Preferences"),
];

fn tab_summaries(snapshot: Option<&Snapshot>) -> [String; 3] {
    let selection = snapshot.and_then(|s| s.selection.as_ref());
    let source = selection.map_or("No source", |s| nonempty(&s.source_label, "No source"));
    let mode = snapshot.map_or("—", |s| s.frame_generation.requested.label());
    let audio = selection
        .filter(|s| s.audio_enabled)
        .map_or("Disabled", |s| {
            nonempty(&s.audio_input_label, "Input to choose")
        });
    let status = snapshot.map_or("—", |s| nonempty(&s.settings.status, "—"));
    [
        format!("{source} · Frame generation: {mode}"),
        audio.to_owned(),
        status.to_owned(),
    ]
}

pub(super) struct ControlFocus {
    pub(super) handle: FocusHandle,
    bounds: PanelBounds,
}

impl ControlFocus {
    pub(super) fn new(cx: &mut Context<CompanionView>) -> Self {
        Self {
            handle: cx.focus_handle(),
            bounds: PanelBounds::default(),
        }
    }

    pub(super) fn target(&self, scroll: &ScrollHandle) -> FocusTarget {
        FocusTarget::scroll_control(&self.handle, scroll, &self.bounds)
    }

    pub(super) fn measure(&self) -> impl IntoElement + use<> {
        measure_panel(Rc::clone(&self.bounds))
    }
}

pub(super) type Navigate = Rc<dyn Fn(Section, Activation, &mut Window, &mut App)>;

pub(super) struct SettingsMenu {
    popup: Option<Popup>,
    close: FocusHandle,
    tabs: [FocusHandle; 3],
    playback: PlaybackMenu,
    devices: DeviceSettings,
    frame_generation: FrameGenerationPage,
    preferences: PreferencesPage,
}

impl SettingsMenu {
    pub(super) fn new(cx: &mut Context<CompanionView>) -> Self {
        let devices = DeviceSettings::new(cx);
        let frame_generation = FrameGenerationPage::new(cx, &devices);
        Self {
            popup: None,
            close: cx.focus_handle(),
            tabs: std::array::from_fn(|_| cx.focus_handle()),
            playback: PlaybackMenu::new(cx),
            devices,
            frame_generation,
            preferences: PreferencesPage::new(cx),
        }
    }

    pub(super) fn focus_targets(
        &self,
        section: Section,
        state: &HostState,
        cx: &App,
    ) -> Vec<FocusTarget> {
        let tab = section.tab();
        let index = TABS.iter().position(|(page, ..)| *page == tab).unwrap();
        let mut targets = vec![
            FocusTarget::plain(&self.tabs[index]),
            FocusTarget::plain(&self.close),
        ];
        match tab {
            Section::Capture => {
                targets.extend(device_settings::focus_targets(
                    &self.devices,
                    state,
                    DevicePage::Capture,
                    cx,
                ));
                targets.extend(frame_generation::focus_targets(
                    &self.frame_generation,
                    state,
                    cx,
                ));
                targets.extend(self.playback.focus_targets(
                    state,
                    MenuGroup::Playback,
                    self.devices.page_scroll(DevicePage::Capture),
                ));
            }
            Section::Audio => targets.extend(device_settings::focus_targets(
                &self.devices,
                state,
                DevicePage::Audio,
                cx,
            )),
            Section::Preferences => {
                targets.extend(self.preferences.focus_targets(state, &self.playback))
            }
            _ => unreachable!(),
        }
        targets
    }

    pub(super) fn reconcile(&mut self, popup: Option<Popup>) {
        if self.popup != popup {
            self.popup = popup;
            for page in [DevicePage::Capture, DevicePage::Audio] {
                self.devices
                    .page_scroll(page)
                    .set_offset(point(px(0.), px(0.)));
            }
            self.devices.close_open_choice();
            self.frame_generation.close_choice();
            self.preferences.reset_disclosure();
        }
    }

    pub(super) fn close_choice(&self, window: &mut Window, cx: &mut App) -> bool {
        let target = self
            .frame_generation
            .take_choice_focus()
            .or_else(|| self.devices.take_choice_focus());
        if let Some(target) = target {
            if target.handle.is_rendered(window) {
                super::top_chrome::apply_reveal(&target);
                target.handle.focus(window, cx);
            }
            true
        } else {
            false
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint(
        &mut self,
        state: &Rc<RefCell<HostState>>,
        (popup, section): (Popup, Section),
        height: Pixels,
        navigate: &Navigate,
        regions: &HitRegions,
        choices: &ChoiceOverlay,
        window: &mut Window,
        cx: &mut Context<CompanionView>,
    ) -> AnyElement {
        let tab = section.tab();
        let scroll = match tab {
            Section::Capture => self.devices.page_scroll(DevicePage::Capture),
            Section::Audio => self.devices.page_scroll(DevicePage::Audio),
            Section::Preferences => self.preferences.scroll(),
            _ => unreachable!(),
        };
        let viewport = div()
            .id(section.invoker())
            .w_full()
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .px(px(22.))
            .track_scroll(scroll)
            .debug_selector(move || {
                if tab == Section::Capture {
                    "frameGenerationViewport"
                } else {
                    "inspectorViewport"
                }
                .to_owned()
            });
        let viewport = match tab {
            Section::Capture => {
                let input = device_settings::paint(
                    &self.devices,
                    state,
                    DevicePage::Capture,
                    popup,
                    regions,
                    choices,
                    cx,
                );
                let body = frame_generation::paint(
                    &self.frame_generation,
                    state,
                    popup,
                    regions,
                    window,
                    cx,
                    choices,
                    viewport.child(input.flex_shrink_0()),
                );
                body.child(div().flex_grow(1.)).child(
                    playback_menu::paint(
                        &self.playback,
                        state,
                        popup,
                        MenuGroup::Playback,
                        regions,
                        cx,
                    )
                    .flex_shrink_0(),
                )
            }
            Section::Audio => viewport.child(
                device_settings::paint(
                    &self.devices,
                    state,
                    DevicePage::Audio,
                    popup,
                    regions,
                    choices,
                    cx,
                )
                .flex_shrink_0(),
            ),
            Section::Preferences => viewport.child(
                preferences_page::paint(
                    &self.preferences,
                    &mut self.playback,
                    state,
                    popup,
                    regions,
                    window,
                    cx,
                )
                .flex_shrink_0(),
            ),
            _ => unreachable!(),
        };
        let weak = cx.weak_entity();
        let dismiss: Activate = Rc::new(move |_, window, cx| {
            let _ = weak.update(cx, |view, cx| view.dismiss_popup(popup, window, cx));
        });
        let close = controls::button_frame(
            "menuClose",
            "Close settings",
            brume::icon("x"),
            true,
            regions,
            Some(dismiss),
        )
        .size(px(34.))
        .p_0()
        .bg(gpui::transparent_black())
        .border_color(gpui::transparent_black())
        .track_focus(&self.close)
        .debug_selector(|| "menuClose".to_owned());
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(58.))
            .flex_shrink_0()
            .px(px(22.))
            .child(
                div()
                    .id("menuTitle")
                    .debug_selector(|| "menuTitle".to_owned())
                    .role(Role::Heading)
                    .text_size(px(19.))
                    .line_height(px(26.))
                    .font_weight(brume::FONT_WEIGHT_STRONG)
                    .text_color(brume::FOREGROUND)
                    .child("Settings"),
            )
            .child(close);
        let summaries = tab_summaries(state.borrow().view.snapshot.as_deref());
        let tabs = div()
            .id("settingsTabs")
            .role(Role::TabList)
            .aria_label("Settings")
            .flex()
            .flex_shrink_0()
            .gap(px(18.))
            .mx(px(22.))
            .border_b_1()
            .border_color(brume::DIVIDER)
            .children(TABS.into_iter().zip(summaries).enumerate().map(
                |(index, ((page, id, label), summary))| {
                    let selected = page == tab;
                    let navigate = Rc::clone(navigate);
                    controls::button(
                        id,
                        label,
                        None,
                        true,
                        regions,
                        Some(to_section(&navigate, page)),
                    )
                    .debug_selector(|| id.to_owned())
                    .role(Role::Tab)
                    .aria_selected(selected)
                    .aria_description(summary)
                    .tab_stop(selected)
                    .track_focus(&self.tabs[index])
                    .h(px(38.))
                    .px_0()
                    .rounded_none()
                    .border_0()
                    .border_b_2()
                    .border_color(if selected {
                        brume::ACCENT
                    } else {
                        gpui::transparent_black().into()
                    })
                    .bg(gpui::transparent_black())
                    .text_size(px(14.))
                    .text_color(if selected {
                        brume::FOREGROUND
                    } else {
                        brume::SECONDARY
                    })
                    .on_key_down(move |event, window, cx| {
                        if event.keystroke.modifiers.modified() || event.is_held {
                            return;
                        }
                        let next = match event.keystroke.key.as_str() {
                            "left" => (index + TABS.len() - 1) % TABS.len(),
                            "right" => (index + 1) % TABS.len(),
                            "home" => 0,
                            "end" => TABS.len() - 1,
                            _ => return,
                        };
                        cx.stop_propagation();
                        navigate(TABS[next].0, Activation::Keyboard, window, cx);
                    })
                },
            ));
        div()
            .w_full()
            .h(height)
            .flex()
            .flex_col()
            .overflow_hidden()
            .text_color(brume::FOREGROUND)
            .child(header)
            .child(tabs)
            .child(viewport)
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .h(px(50.))
                    .px(px(22.))
                    .items_center()
                    .border_t_1()
                    .border_color(brume::DIVIDER)
                    .child(version_label(env!("CARGO_PKG_VERSION"))),
            )
            .into_any_element()
    }
}

fn version_label(version: &str) -> Stateful<Div> {
    div()
        .id("menuVersion")
        .flex_none()
        .role(Role::Label)
        .aria_label(format!("Version {version}"))
        .text_size(px(13.))
        .line_height(px(19.))
        .text_color(brume::TERTIARY)
        .debug_selector(|| "menuVersion".to_owned())
        .child(format!("Furami v{version}"))
}

pub(super) fn leaf_caption(text: &'static str) -> Div {
    div()
        .text_size(px(15.))
        .line_height(px(21.))
        .font_weight(brume::FONT_WEIGHT_STRONG)
        .text_color(brume::FOREGROUND)
        .child(text)
}

pub(super) fn leaf_card() -> Div {
    div().w_full().flex().flex_col().gap(px(4.)).py(px(14.))
}

pub(super) fn section_divider() -> Div {
    leaf_card().border_t_1().border_color(brume::DIVIDER)
}

impl HostState {
    pub(super) fn open_capture_menu(&mut self, section: Section, now: Instant) {
        self.volume.reset();
        self.chrome.open_popup(section.invoker(), now);
        self.redraw = true;
        self.settings_refresh_due = None;
        let opened = self
            .chrome
            .popup()
            .is_some_and(|popup| popup.invoker == section.invoker());
        if !opened {
            return;
        }
        self.schedule_settings_refresh(now);
        if self.settings_refresh_due.is_some() {
            let update = self.runtime.refresh_catalogs();
            self.consume(update);
        }
        if section.tab() == Section::Capture {
            // The runtime checks Vulkan and the local install off-thread.
            let update = self.runtime.request_frame_generation_probe();
            self.consume(update);
        }
    }

    pub(super) fn schedule_settings_refresh(&mut self, now: Instant) {
        self.settings_refresh_due = matches!(
            self.chrome
                .popup()
                .and_then(Section::from_popup)
                .map(Section::tab),
            Some(Section::Capture | Section::Audio)
        )
        .then(|| now + std::time::Duration::from_secs(2));
    }

    pub(super) fn tick_settings_refresh(&mut self, now: Instant) {
        let Some(due) = self.settings_refresh_due else {
            return;
        };
        if self.chrome.inspector().is_none() {
            self.settings_refresh_due = None;
        } else if now >= due && self.accepts_input() && self.overlay_opacity > 0. {
            self.schedule_settings_refresh(now);
            let update = self.runtime.refresh_catalogs();
            self.consume(update);
        }
    }
}

pub(super) fn to_section(navigate: &Navigate, section: Section) -> Activate {
    let navigate = Rc::clone(navigate);
    Rc::new(move |source, window, cx| navigate(section, source, window, cx))
}

fn nonempty<'a>(text: &'a str, fallback: &'a str) -> &'a str {
    if text.is_empty() { fallback } else { text }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECTIONS: [Section; 6] = [
        Section::Root,
        Section::Index,
        Section::Capture,
        Section::FrameGeneration,
        Section::Audio,
        Section::Preferences,
    ];

    #[test]
    fn legacy_invokers_open_the_combined_capture_tab() {
        let section = Section::FrameGeneration;
        assert_eq!(
            Section::from_popup(Popup {
                epoch: 3,
                invoker: section.invoker(),
            }),
            Some(section)
        );
        for section in [section, Section::Root, Section::Index] {
            assert_eq!(section.tab(), Section::Capture);
        }
    }

    fn index_snapshot(selection: Option<Selection>) -> Snapshot {
        use crate::ui::projection::{
            Catalog, Diagnostics, Live, Output, Recovery, Renderer, Settings,
        };
        Snapshot {
            schema: 2,
            session_kind: crate::ui::projection::SessionKind::Capture,
            state_token: "state:1".into(),
            generation: "7".into(),
            product_phase: "Active".into(),
            gate_phase: "Ready".into(),
            paused: false,
            opening: false,
            closing: false,
            can_edit_selection: true,
            can_restart: false,
            can_reconnect: false,
            can_toggle_pause: true,
            can_set_gain: true,
            selection_revision: "1".into(),
            selection,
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
            settings: Settings {
                status: "Saved".into(),
                ..Default::default()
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

    #[test]
    fn tabs_keep_order_labels_and_projected_summaries() {
        assert_eq!(
            TABS.map(|(section, ..)| section),
            [Section::Capture, Section::Audio, Section::Preferences]
        );
        assert_eq!(
            TABS.map(|(_, id, _)| id),
            ["menuTabCapture", "menuTabAudio", "menuTabPreferences"]
        );
        assert_eq!(
            TABS.map(|(_, _, label)| label),
            ["Capture", "Audio", "Preferences"]
        );
        assert_eq!(
            tab_summaries(None),
            ["No source · Frame generation: —", "Disabled", "—"]
        );

        let selection = Selection {
            source_key: "source:1".into(),
            source_label: "ShadowCast 3".into(),
            source_available: true,
            size: None,
            rate: None,
            format_policy: "auto",
            manual_format_key: String::new(),
            requested_format_label: String::new(),
            resolved_format_label: String::new(),
            audio_enabled: true,
            audio_input_key: "input:1".into(),
            audio_input_label: "USB Audio".into(),
            renderer: Default::default(),
        };
        let snapshot = index_snapshot(Some(selection));
        assert_eq!(
            tab_summaries(Some(&snapshot)),
            ["ShadowCast 3 · Frame generation: Off", "USB Audio", "Saved"]
        );
    }

    #[cfg(all(feature = "gpui-tests", debug_assertions))]
    #[gpui::test]
    fn gpui_host_update_preference_switch_dispatches_from_preferences(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::native_host::gpui::RuntimeCoordinator;
        use gpui::{Modifiers, PlatformInput, ScrollDelta, ScrollEvent, point, px, size};
        use std::{cell::RefCell, rc::Rc, time::Instant};

        let mut runtime = RuntimeCoordinator::for_companion_view_test();
        let snapshot = runtime.poll().ui_snapshot;
        let mut host = HostState::new(runtime, None, "");
        host.view.snapshot = snapshot;
        host.overlay_opacity = 1.;
        host.started = true;
        let now = Instant::now();
        host.chrome
            .reconcile(true, host.view.snapshot.as_deref(), now);
        host.chrome.open_popup(Section::Preferences.invoker(), now);

        let mailbox = Rc::clone(&host.companion_paint);
        let state = Rc::new(RefCell::new(host));
        let (_, cx) = cx.add_window_view(|window, cx| {
            CompanionView::new(Rc::clone(&state), mailbox, window, cx)
        });
        cx.simulate_resize(size(px(480.), px(540.)));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let mut switch = cx
            .debug_bounds(preferences_page::UPDATE_CHECK_ID)
            .expect("launch switch");
        let stats = cx
            .debug_bounds(preferences_page::STATS_ID)
            .expect("stats switch");
        let diagnostics = cx
            .debug_bounds(preferences_page::LOGGING_ID)
            .expect("logging switch");
        let close = cx.debug_bounds("menuClose").expect("Close settings");
        let title = cx.debug_bounds("menuTitle").expect("Settings heading");
        let version = cx.debug_bounds("menuVersion").expect("version");
        assert_eq!(close.center().y, title.center().y);
        assert!(title.right() < close.left() && version.top() > title.bottom());
        let viewport = cx.debug_bounds("inspectorViewport").unwrap();
        if switch.bottom() > viewport.bottom() {
            cx.update(|window, cx| {
                window.dispatch_event(
                    PlatformInput::Scroll(ScrollEvent {
                        position: viewport.center(),
                        delta: ScrollDelta::Pixels(point(
                            px(0.),
                            viewport.bottom() - switch.bottom() - px(8.),
                        )),
                        ..Default::default()
                    }),
                    cx,
                );
                window.draw(cx).clear(cx);
            });
            switch = cx.debug_bounds(preferences_page::UPDATE_CHECK_ID).unwrap();
        }
        assert!(viewport.top() <= switch.top() && switch.bottom() <= viewport.bottom());
        assert_eq!(close.size, size(px(34.), px(34.)));
        assert_eq!(stats.size.height, px(brume::MENU_ROW_HEIGHT));
        assert!(diagnostics.size.height > stats.size.height);
        assert!(switch.size.height > stats.size.height);
        assert_eq!(diagnostics.left(), stats.left());
        assert_eq!(switch.left(), stats.left());
        assert_eq!(state.borrow().runtime.check_updates_at_launch(), Some(true));
        // The visual track at the right and the label at the left are
        // painted inside the same control and must each activate it once.
        cx.simulate_click(
            point(switch.right() - px(brume::EDGE + 20.), switch.center().y),
            Modifiers::default(),
        );
        assert_eq!(
            state.borrow().runtime.check_updates_at_launch(),
            Some(false)
        );
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.simulate_click(
            point(switch.left() + px(brume::EDGE + 20.), switch.center().y),
            Modifiers::default(),
        );
        assert_eq!(state.borrow().runtime.check_updates_at_launch(), Some(true));
        assert!(state.borrow().updates.notice().is_none());

        // The legacy-audio backend choice moved to the Audio menu; it is
        // no longer painted (or dispatchable) from Preferences.
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            cx.debug_bounds(crate::native_host::gpui::device_settings::LEGACY_AUDIO_ID)
                .is_none(),
            "Legacy audio must not remain in Preferences"
        );
        assert_eq!(state.borrow().runtime.legacy_audio(), Some(false));

        // Reset remains in its own group above the disclosure at the
        // minimum width, and collapsed details don't paint technical data.
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let reset = cx.debug_bounds(preferences_page::RESET_ID).expect("Reset");
        let disclosure = cx
            .debug_bounds(preferences_page::DETAILS_ID)
            .expect("Details");
        assert!(switch.bottom() < reset.top() && reset.bottom() < disclosure.top());
        assert!(cx.debug_bounds(preferences_page::STATUS_ID).is_none());
        cx.update(|window, cx| {
            window.dispatch_event(
                PlatformInput::Scroll(ScrollEvent {
                    position: switch.center(),
                    delta: ScrollDelta::Pixels(point(px(0.), px(-500.))),
                    ..Default::default()
                }),
                cx,
            );
            window.draw(cx).clear(cx);
        });
        let disclosure = cx
            .debug_bounds(preferences_page::DETAILS_ID)
            .expect("Disclosure after scrolling");
        cx.simulate_click(disclosure.center(), Modifiers::default());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(
            state.borrow().chrome.popup().map(|popup| popup.invoker),
            Some(Section::Preferences.invoker()),
            "click at {disclosure:?} must stay in Preferences"
        );
        let status = cx
            .debug_bounds(preferences_page::STATUS_ID)
            .unwrap_or_else(|| {
                panic!(
                    "Expanded details missing; clicked {disclosure:?}, now {:?}",
                    cx.debug_bounds(preferences_page::DETAILS_ID)
                )
            });
        let expanded_disclosure = cx
            .debug_bounds(preferences_page::DETAILS_ID)
            .expect("Details button stays visible");
        assert!(status.top() > expanded_disclosure.bottom());
    }

    #[cfg(all(feature = "gpui-tests", debug_assertions))]
    #[gpui::test]
    fn gpui_host_legacy_audio_dispatches_from_audio_menu(cx: &mut gpui::TestAppContext) {
        use crate::native_host::gpui::RuntimeCoordinator;
        use gpui::{Modifiers, PlatformInput, ScrollDelta, ScrollEvent, point, px, size};
        use std::{cell::RefCell, rc::Rc, time::Instant};

        const LEGACY_AUDIO_ID: &str = crate::native_host::gpui::device_settings::LEGACY_AUDIO_ID;

        let mut runtime = RuntimeCoordinator::for_companion_view_test();
        let mut snapshot = runtime.poll().ui_snapshot;
        // Capture audio off and not editable: the global backend choice
        // must stay controllable (no live stream / helper is required).
        if let Some(view) = snapshot.as_mut() {
            let view = Rc::make_mut(view);
            view.can_edit_selection = false;
            if let Some(selection) = view.selection.as_mut() {
                selection.audio_enabled = false;
            }
        }
        let mut host = HostState::new(runtime, None, "");
        host.view.snapshot = snapshot;
        host.overlay_opacity = 1.;
        host.started = true;
        let now = Instant::now();
        host.chrome
            .reconcile(true, host.view.snapshot.as_deref(), now);
        host.chrome.open_popup(Section::Preferences.invoker(), now);

        let mailbox = Rc::clone(&host.companion_paint);
        let state = Rc::new(RefCell::new(host));
        let (_, cx) = cx.add_window_view(|window, cx| {
            CompanionView::new(Rc::clone(&state), mailbox, window, cx)
        });
        cx.simulate_resize(size(px(1000.), px(850.)));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            cx.debug_bounds(LEGACY_AUDIO_ID).is_none(),
            "Legacy audio must not remain in Preferences"
        );

        // The existing Audio section surface hosts the moved control; no
        // concurrent menu is created.
        state
            .borrow_mut()
            .chrome
            .open_popup(Section::Audio.invoker(), Instant::now());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(
            state.borrow().chrome.popup().map(|popup| popup.invoker),
            Some(Section::Audio.invoker())
        );
        let mut legacy = cx
            .debug_bounds(LEGACY_AUDIO_ID)
            .expect("Legacy audio in Audio menu");
        let mut panel = cx.debug_bounds("capture-menu-panel").expect("Audio panel");
        if legacy.bottom() > panel.bottom() {
            // Bounds can lie outside the viewport: scroll, then remeasure
            // before clicking (project UI-test guidance).
            cx.update(|window, cx| {
                window.dispatch_event(
                    PlatformInput::Scroll(ScrollEvent {
                        position: panel.center(),
                        delta: ScrollDelta::Pixels(point(px(0.), px(-1000.))),
                        ..Default::default()
                    }),
                    cx,
                );
                window.draw(cx).clear(cx);
            });
            legacy = cx
                .debug_bounds(LEGACY_AUDIO_ID)
                .expect("Legacy audio after scroll");
            panel = cx
                .debug_bounds("capture-menu-panel")
                .expect("Audio panel after scroll");
        }
        assert!(
            legacy.top() >= panel.top() && legacy.bottom() <= panel.bottom(),
            "Legacy audio {legacy:?} must be visible inside panel {panel:?}"
        );
        assert_eq!(state.borrow().runtime.legacy_audio(), Some(false));
        for expected in [true, false] {
            cx.simulate_click(legacy.center(), Modifiers::default());
            assert_eq!(
                state.borrow().runtime.legacy_audio(),
                Some(expected),
                "Audio-menu toggle must dispatch the global legacy preference"
            );
            assert_eq!(
                state.borrow().chrome.popup().map(|popup| popup.invoker),
                Some(Section::Audio.invoker()),
                "toggle must stay in the Audio menu"
            );
            cx.update(|window, cx| window.draw(cx).clear(cx));
        }
    }

    #[cfg(all(feature = "gpui-tests", debug_assertions))]
    #[gpui::test]
    fn gpui_host_inspector_tabs_share_one_popup_and_close(cx: &mut gpui::TestAppContext) {
        use crate::native_host::gpui::RuntimeCoordinator;
        use gpui::{Modifiers, px, size};
        use std::{cell::RefCell, rc::Rc, time::Instant};

        let (runtime, cleanup) =
            crate::ui::runtime::CaptureRuntime::for_frame_generation_gpu_test();
        let mut host = HostState::new(RuntimeCoordinator::Capture(runtime), None, "");
        let mut snapshot = index_snapshot(None);
        snapshot.settings.status =
            "First-use session preferences (not restored); they save at safe application close."
                .into();
        host.view.snapshot = Some(Rc::new(snapshot));
        host.overlay_opacity = 1.;
        host.started = true;
        host.chrome
            .reconcile(true, host.view.snapshot.as_deref(), Instant::now());
        let mailbox = Rc::clone(&host.companion_paint);
        let state = Rc::new(RefCell::new(host));
        let (_, cx) = cx.add_window_view(|window, cx| {
            CompanionView::new(Rc::clone(&state), mailbox, window, cx)
        });
        cx.simulate_resize(size(px(1000.), px(850.)));

        state
            .borrow_mut()
            .chrome
            .open_popup(Section::Capture.invoker(), Instant::now());
        let draw =
            |cx: &mut gpui::VisualTestContext| cx.update(|window, cx| window.draw(cx).clear(cx));
        draw(cx);
        let bounds = |cx: &mut gpui::VisualTestContext, id| cx.debug_bounds(id).expect(id);
        let title = bounds(cx, "menuTitle");
        let close = bounds(cx, "menuClose");
        let capture = bounds(cx, "menuTabCapture");
        let audio = bounds(cx, "menuTabAudio");
        let prefs = bounds(cx, "menuTabPreferences");
        assert_eq!(title.center().y, close.center().y);
        assert!(title.right() < close.left() && title.bottom() < capture.top());
        assert_eq!(capture.top(), audio.top());
        assert_eq!(audio.top(), prefs.top());
        assert!(capture.right() < audio.left() && audio.right() < prefs.left());
        assert!(bounds(cx, "videoInput").bottom() < bounds(cx, "frameGenerationHeading").top());
        assert!(
            bounds(cx, "frameGenerationHeading").bottom()
                <= bounds(cx, "frameGenerationSelector").top()
        );
        assert!(bounds(cx, "menuVersion").top() > bounds(cx, "menuCloseCapture").bottom());
        cx.simulate_click(audio.center(), Modifiers::default());
        draw(cx);
        let section = || state.borrow().chrome.popup().and_then(Section::from_popup);
        assert_eq!(section(), Some(Section::Audio));
        assert!(cx.debug_bounds(device_settings::LEGACY_AUDIO_ID).is_some());
        cx.simulate_keystrokes("right");
        draw(cx);
        assert_eq!(section(), Some(Section::Preferences));
        assert!(cx.debug_bounds(preferences_page::UPDATE_CHECK_ID).is_some());
        assert!(cx.debug_bounds(playback_menu::CHECK_UPDATES_ID).is_some());
        cx.simulate_keystrokes("right");
        draw(cx);
        assert_eq!(section(), Some(Section::Capture));
        cx.simulate_click(close.center(), Modifiers::default());
        draw(cx);
        assert!(state.borrow().chrome.popup().is_none());
        cx.simulate_keystrokes("escape");
        draw(cx);
        let source = bounds(cx, "inputSource");
        cx.simulate_click(source.center(), Modifiers::default());
        draw(cx);
        assert_eq!(
            state.borrow().chrome.popup().and_then(|popup| {
                super::super::top_chrome::SelectorKind::from_invoker(popup.invoker)
            }),
            Some(super::super::top_chrome::SelectorKind::Source)
        );
        assert!(state.borrow().settings_refresh_due.is_none());
        assert!(state.borrow().top_refresh_due.is_some());
        assert!(cx.debug_bounds("capture-menu-panel").is_some());
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert_eq!(section(), Some(Section::Capture));
        assert!(state.borrow().settings_refresh_due.is_some());
        assert!(state.borrow().top_refresh_due.is_none());
        if let RuntimeCoordinator::Capture(runtime) = &mut state.borrow_mut().runtime {
            cleanup(runtime);
        }
    }

    #[test]
    fn every_settings_section_keeps_a_distinct_invoker() {
        for (index, section) in SECTIONS.iter().enumerate() {
            assert_eq!(
                Section::from_popup(Popup {
                    epoch: 1,
                    invoker: section.invoker(),
                }),
                Some(*section)
            );
            assert!(
                SECTIONS[..index]
                    .iter()
                    .all(|other| other.invoker() != section.invoker())
            );
        }
        assert_eq!(
            Section::from_popup(Popup {
                epoch: 1,
                invoker: "menu-unknown",
            }),
            None
        );
    }
}
