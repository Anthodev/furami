//! One-shot update checks and their window-local presentation.
use std::{
    cell::RefCell,
    io,
    process::{Command, ExitStatus, Stdio},
    thread::{self, JoinHandle},
    time::Duration,
};

use gpui::{
    App, Context, Div, FocusHandle, ParentElement as _, Pixels, Stateful, Styled as _, Window, div,
    px,
};

use super::{
    brume,
    companion_view::CompanionView,
    controls::{self, Activate, HitRegions},
};

use crate::update_check::{self, UpdateStatus};

pub(super) const NOTICE_DURATION: Duration = Duration::from_secs(8);

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Offer {
    version: String,
    url: String,
}

impl Offer {
    pub(super) fn version(&self) -> &str {
        &self.version
    }
}

pub(super) enum Outcome {
    Available(Offer),
    Current,
    Failed,
}

type Backend = fn() -> Outcome;

fn check_release() -> Outcome {
    match update_check::check() {
        Ok(UpdateStatus::Latest(release)) => Outcome::Available(Offer {
            version: release.version().into(),
            url: release.url().into(),
        }),
        Ok(UpdateStatus::UpToDate) => Outcome::Current,
        Err(error) => {
            tracing::debug!(event_code = "update_check_failed", %error);
            Outcome::Failed
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Ticket(u64);

pub(super) struct Check {
    ticket: Ticket,
    backend: Backend,
}

impl Check {
    pub(super) fn spawn(self, window: &Window, cx: &mut Context<CompanionView>) {
        let Self { ticket, backend } = self;
        let result = cx.background_executor().spawn(async move { backend() });
        cx.spawn_in(window, async move |view, cx| {
            let outcome = result.await;
            let _ = cx.update(|window, cx| {
                let _ = view.update(cx, |view, cx| {
                    view.finish_update_check(ticket, outcome, window, cx);
                });
            });
        })
        .detach();
    }
}

struct InFlight {
    ticket: Ticket,
    manual: bool,
}

struct Notice {
    ticket: Ticket,
    timer_started: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Status {
    #[default]
    Idle,
    Checking,
    Current,
    Failed,
}

pub(super) struct Updates {
    backend: Backend,
    handled_launch: bool,
    serial: u64,
    in_flight: Option<InFlight>,
    open_url: fn(&str) -> io::Result<ExitStatus>,
    release_opener: RefCell<Option<JoinHandle<()>>>,
    offer: Option<(Ticket, Offer)>,
    notice: Option<Notice>,
    status: Status,
}

impl Default for Updates {
    fn default() -> Self {
        Self::with_backend(check_release)
    }
}

impl Updates {
    fn with_backend(backend: Backend) -> Self {
        Self {
            backend,
            handled_launch: false,
            serial: 0,
            in_flight: None,
            open_url: |url| release_command(url).status(),
            release_opener: RefCell::default(),
            offer: None,
            notice: None,
            status: Status::Idle,
        }
    }

    /// Only the first actual native launch counts. None means qualification
    /// or that loading the existing preferences was refused.
    pub(super) fn launch(&mut self, preference: Option<bool>) -> Option<Check> {
        if std::mem::replace(&mut self.handled_launch, true) || preference != Some(true) {
            return None;
        }
        self.begin(false)
    }

    pub(super) fn manual(&mut self) -> Option<Check> {
        if let Some(in_flight) = &mut self.in_flight {
            // The explicit action shares the existing request and its result,
            // including visible errors, rather than issuing a duplicate.
            in_flight.manual = true;
            return None;
        }
        self.begin(true)
    }

    fn begin(&mut self, manual: bool) -> Option<Check> {
        if self.in_flight.is_some() {
            return None;
        }
        self.serial += 1;
        let ticket = Ticket(self.serial);
        self.in_flight = Some(InFlight { ticket, manual });
        self.status = Status::Idle;
        Some(Check {
            ticket,
            backend: self.backend,
        })
    }

    pub(super) fn finish(&mut self, ticket: Ticket, outcome: Outcome) {
        let Some(in_flight) = self.in_flight.take_if(|active| active.ticket == ticket) else {
            return;
        };
        match outcome {
            Outcome::Available(offer) => {
                self.offer = Some((ticket, offer));
                self.notice = Some(Notice {
                    ticket,
                    timer_started: false,
                });
            }
            Outcome::Current => {
                self.offer = None;
                self.notice = None;
                if in_flight.manual {
                    self.status = Status::Current;
                }
            }
            Outcome::Failed => {
                // A failed refresh cannot invalidate the last known release.
                if in_flight.manual {
                    self.status = Status::Failed;
                }
            }
        }
    }

    pub(super) fn status(&self) -> Status {
        if self.in_flight.as_ref().is_some_and(|active| active.manual) {
            Status::Checking
        } else {
            self.status
        }
    }

    pub(super) fn offer(&self) -> Option<(Ticket, &Offer)> {
        self.offer.as_ref().map(|(ticket, offer)| (*ticket, offer))
    }

    pub(super) fn notice(&self) -> Option<(Ticket, &Offer)> {
        self.notice.as_ref().and(self.offer())
    }

    /// Returns true only for the first paint of the current notice. It can
    /// remain pending while a popup owns the input shape or the window is hidden.
    pub(super) fn arm_notice(&mut self, ticket: Ticket) -> bool {
        self.notice
            .as_mut()
            .filter(|notice| notice.ticket == ticket)
            .is_some_and(|notice| !std::mem::replace(&mut notice.timer_started, true))
    }

    pub(super) fn dismiss(&mut self, ticket: Ticket) -> bool {
        self.notice
            .take_if(|notice| notice.ticket == ticket)
            .is_some()
    }

    pub(super) fn open_offer(&self, ticket: Ticket, _cx: &App) {
        self.start_open(ticket, self.open_url);
    }

    fn start_open(
        &self,
        ticket: Ticket,
        run: impl FnOnce(&str) -> io::Result<ExitStatus> + Send + 'static,
    ) -> bool {
        let mut opener = self.release_opener.borrow_mut();
        if opener.as_ref().is_some_and(|thread| !thread.is_finished()) {
            return false;
        }
        let Some(url) = self.release_url(ticket) else {
            return false;
        };

        // xdg-open can live as long as the browser. Wait and reap on a
        // dedicated thread, never a GPUI worker. Dropping the handle detaches
        // it, so closing the companion cannot block or interrupt reaping.
        match thread::Builder::new()
            .name("furami-release-open".into())
            .spawn(move || match run(&url) {
                Ok(status) if status.success() => {}
                Ok(status) => tracing::warn!(event_code = "update_release_open_failed", %status),
                Err(error) => tracing::warn!(event_code = "update_release_open_failed", %error),
            }) {
            Ok(thread) => {
                *opener = Some(thread);
                true
            }
            Err(error) => {
                tracing::warn!(event_code = "update_release_open_failed", %error);
                false
            }
        }
    }

    fn release_url(&self, ticket: Ticket) -> Option<String> {
        self.offer()
            .filter(|(current, _)| *current == ticket)
            .map(|(_, offer)| offer.url.clone())
    }
}

fn release_command(url: &str) -> Command {
    let mut command = Command::new("xdg-open");
    command
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // An AppImage may inject private loader/Qt paths. Keep the desktop
    // session environment but let the system opener resolve its own libraries.
    for key in [
        "LD_LIBRARY_PATH",
        "QT_PLUGIN_PATH",
        "QT_QPA_PLATFORM_PLUGIN_PATH",
        "QML_IMPORT_PATH",
        "QML2_IMPORT_PATH",
    ] {
        command.env_remove(key);
    }
    command
}

pub(super) const UPDATE_ICON: brume::Icon = brume::Icon {
    path: "icons/update.svg",
    bytes: include_bytes!("../../../assets/icons/update.svg"),
};
pub(super) const EXTERNAL_LINK_ICON: brume::Icon = brume::Icon {
    path: "icons/external-link.svg",
    bytes: include_bytes!("../../../assets/icons/external-link.svg"),
};

pub(super) const NOTICE_ID: &str = "updateNotice";
pub(super) const RELEASE_ID: &str = "updateNoticeRelease";
pub(super) const DISMISS_ID: &str = "updateNoticeDismiss";

pub(super) struct NoticeAction<'a> {
    pub(super) activate: Activate,
    pub(super) focus: &'a FocusHandle,
}

pub(super) fn paint_notice(
    viewport_width: Pixels,
    offer: &Offer,
    regions: &HitRegions,
    release: NoticeAction<'_>,
    dismiss: NoticeAction<'_>,
) -> Stateful<Div> {
    use gpui::{FontWeight, InteractiveElement as _, Role, StatefulInteractiveElement as _, rgb};

    let width = (viewport_width - px(2. * brume::WINDOW_MARGIN)).clamp(px(1.), px(488.));
    let title = format!("Furami v{} is available", offer.version());
    let button = |id, label: &'static str, action: NoticeAction<'_>| {
        controls::button_frame(id, label, None, true, regions, Some(action.activate))
            .track_focus(action.focus)
            .debug_selector(move || id.to_owned())
            .min_w_0()
            .px(px(6.))
            .text_size(px(14.))
            .font_weight(FontWeight(550.))
            .child(div().min_w_0().truncate().child(label))
    };
    let actions = div()
        .flex()
        .mt(px(brume::GAP))
        .gap(px(10.))
        .child(
            button(RELEASE_ID, "GitHub Releases", release)
                .w(px(160.))
                .gap(px(brume::GAP))
                .bg(rgb(0x373455))
                .border_color(rgb(0x726c9d))
                .text_color(rgb(0xd0c8ff))
                .child(controls::glyph(EXTERNAL_LINK_ICON, 16., rgb(0xc6baff)).flex_none()),
        )
        .child(
            button(DISMISS_ID, "Dismiss", dismiss)
                .aria_label("Dismiss update banner")
                .border_color(brume::SEPARATOR)
                .w(px(72.))
                .flex_grow(1.),
        );

    div()
        .id(NOTICE_ID)
        .accessibility_id(NOTICE_ID)
        .role(Role::Group)
        .aria_label(title.clone())
        .debug_selector(|| NOTICE_ID.to_owned())
        .absolute()
        .left((viewport_width - width) / 2.)
        .bottom(px(brume::WINDOW_MARGIN
            + brume::CONTROL_HEIGHT
            + brume::GAP))
        .w(width)
        .flex()
        .gap(px(brume::GAP))
        .pl(px(13.))
        .pr(px(15.))
        .pt(px(12.))
        .pb(px(14.))
        .rounded(px(12.))
        .border_1()
        .border_color(brume::SEPARATOR)
        .bg(brume::panel_background())
        .text_color(brume::FOREGROUND)
        .child(controls::glyph(UPDATE_ICON, 24., rgb(0xbcaeff)).flex_none())
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(16.5))
                        .line_height(px(24.))
                        .font_weight(brume::FONT_WEIGHT_STRONG)
                        .truncate()
                        .child(title),
                )
                .child(
                    div()
                        .debug_selector(|| "updateNoticeHint".to_owned())
                        .text_size(px(13.))
                        .line_height(px(20.))
                        .text_color(brume::SECONDARY)
                        .child("Use your configured updater or download the AppImage."),
                )
                .child(actions),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_release() -> Outcome {
        Outcome::Available(Offer {
            version: "999.1.0".into(),
            url: "https://github.com/Anthodev/furami/releases/tag/v999.1.0".into(),
        })
    }

    fn deliver(updates: &mut Updates, check: Check) {
        updates.finish(check.ticket, (check.backend)());
    }

    #[test]
    fn update_launch_is_once_and_only_with_admitted_opt_in() {
        let mut updates = Updates::with_backend(fixture_release);
        let launch = updates.launch(Some(true)).expect("first launch");
        assert!(updates.launch(Some(true)).is_none());
        assert_eq!(updates.status(), Status::Idle);
        deliver(&mut updates, launch);
        assert!(updates.launch(Some(true)).is_none());
        assert!(updates.notice().is_some());

        for preference in [None, Some(false)] {
            let mut updates = Updates::with_backend(fixture_release);
            assert!(updates.launch(preference).is_none());
            assert!(updates.launch(Some(true)).is_none());
            assert!(updates.manual().is_some());
        }
    }

    #[test]
    fn update_manual_during_automatic_shares_the_request_and_surfaces_errors() {
        let mut auto = Updates::with_backend(|| Outcome::Failed);
        let check = auto.launch(Some(true)).unwrap();
        deliver(&mut auto, check);
        assert_eq!(auto.status(), Status::Idle);
        assert!(auto.notice().is_none());

        let mut manual = Updates::with_backend(|| Outcome::Failed);
        let check = manual.launch(Some(true)).unwrap();
        assert!(manual.manual().is_none());
        assert!(manual.manual().is_none());
        assert_eq!(manual.status(), Status::Checking);
        deliver(&mut manual, check);
        assert_eq!(manual.status(), Status::Failed);
        assert!(manual.notice().is_none());
        assert!(manual.manual().is_some(), "manual retry remains available");
    }

    #[test]
    fn update_current_has_no_notification_and_is_only_shown_in_the_manual_status() {
        let mut updates = Updates::with_backend(|| Outcome::Current);
        let launch = updates.launch(Some(true)).unwrap();
        deliver(&mut updates, launch);
        assert_eq!(updates.status(), Status::Idle);
        assert!(updates.notice().is_none());
        let manual = updates.manual().unwrap();
        deliver(&mut updates, manual);
        assert_eq!(updates.status(), Status::Current);
        assert!(updates.notice().is_none());
    }

    #[test]
    fn update_dismissal_and_timeout_leave_a_recall_and_cannot_remove_a_replacement() {
        let mut updates = Updates::with_backend(fixture_release);
        let first = updates.manual().unwrap();
        let initial_ticket = first.ticket;
        deliver(&mut updates, first);
        assert!(updates.arm_notice(initial_ticket));
        assert!(!updates.arm_notice(initial_ticket));
        assert!(updates.dismiss(initial_ticket));
        assert!(updates.notice().is_none());
        assert_eq!(updates.offer().unwrap().1.version(), "999.1.0");
        assert!(updates.release_url(initial_ticket).is_some());

        let replacement = updates.manual().unwrap();
        let next_ticket = replacement.ticket;
        deliver(&mut updates, replacement);
        assert_eq!(updates.notice().map(|(id, _)| id), Some(next_ticket));
        assert!(!updates.dismiss(initial_ticket), "stale timeout");
        assert!(
            updates.release_url(initial_ticket).is_none(),
            "stale button"
        );
        assert!(updates.arm_notice(next_ticket));
        assert!(updates.dismiss(next_ticket), "current timeout");
        assert_eq!(updates.offer().map(|(id, _)| id), Some(next_ticket));
    }

    #[test]
    fn release_is_passed_as_a_single_argument_to_the_desktop_opener() {
        let Outcome::Available(offer) = fixture_release() else {
            unreachable!("available fixture");
        };
        let command = release_command(&offer.url);
        assert_eq!(command.get_program(), "xdg-open");
        assert_eq!(command.get_args().collect::<Vec<_>>(), [offer.url.as_str()]);
    }

    #[test]
    fn release_waits_off_thread_and_allows_retry_after_failure() {
        use std::{sync::mpsc, thread, time::Instant};

        let mut updates = Updates::with_backend(fixture_release);
        let first = updates.manual().unwrap();
        let ticket = first.ticket;
        deliver(&mut updates, first);

        let timeout = Duration::from_secs(2);
        let caller = thread::current().id();
        let (started, running) = mpsc::channel();
        let (unblock, blocked) = mpsc::channel();
        assert!(updates.start_open(ticket, move |url| {
            started
                .send((thread::current().id(), url.to_owned()))
                .unwrap();
            blocked.recv_timeout(timeout).expect("fake opener released");
            Err(std::io::ErrorKind::NotFound.into())
        }));
        let (worker, url) = running.recv_timeout(timeout).expect("fake opener started");
        assert_ne!(worker, caller);
        assert_eq!(url, updates.release_url(ticket).unwrap());
        assert!(!updates.start_open(ticket, |_| panic!("duplicate click")));

        assert!(updates.dismiss(ticket));
        let next = updates.manual().unwrap();
        let next_ticket = next.ticket;
        deliver(&mut updates, next);
        assert!(!updates.start_open(next_ticket, |_| panic!("duplicate across offers")));

        unblock.send(()).unwrap();
        let deadline = Instant::now() + timeout;
        while !updates
            .release_opener
            .borrow()
            .as_ref()
            .unwrap()
            .is_finished()
        {
            assert!(Instant::now() < deadline, "failed opener did not finish");
            thread::sleep(Duration::from_millis(1));
        }

        assert!(!updates.start_open(ticket, |_| panic!("stale offer")));
        let (started, retried) = mpsc::channel();
        assert!(updates.start_open(next_ticket, move |url| {
            started.send(url.to_owned()).unwrap();
            Err(std::io::ErrorKind::NotFound.into())
        }));
        assert_eq!(
            retried.recv_timeout(timeout).expect("retry started"),
            updates.release_url(next_ticket).unwrap()
        );
    }

    #[cfg(all(feature = "gpui-tests", debug_assertions))]
    fn update_window(
        cx: &mut gpui::TestAppContext,
    ) -> (
        std::rc::Rc<RefCell<crate::native_host::gpui::HostState>>,
        &mut gpui::VisualTestContext,
    ) {
        use std::{rc::Rc, time::Instant};

        use crate::native_host::gpui::{HostState, RuntimeCoordinator};

        let mut runtime = RuntimeCoordinator::for_companion_view_test();
        let snapshot = runtime.poll().ui_snapshot;
        let mut host = HostState::new(runtime, None, "");
        host.view.snapshot = snapshot;
        host.started = true;
        host.overlay_opacity = 1.;
        host.chrome
            .reconcile(true, host.view.snapshot.as_deref(), Instant::now());
        host.updates = Updates::with_backend(fixture_release);
        host.updates.open_url = |url| {
            assert_eq!(
                url,
                "https://github.com/Anthodev/furami/releases/tag/v999.1.0"
            );
            Err(io::ErrorKind::NotFound.into())
        };
        let mailbox = Rc::clone(&host.companion_paint);
        let state = Rc::new(RefCell::new(host));
        let (_, cx) = cx.add_window_view(|window, cx| {
            CompanionView::new(Rc::clone(&state), mailbox, window, cx)
        });
        (state, cx)
    }

    #[cfg(all(feature = "gpui-tests", debug_assertions))]
    #[gpui::test]
    fn gpui_host_update_notice_uses_the_full_action_row(cx: &mut gpui::TestAppContext) {
        use gpui::{Modifiers, point, size};

        let (state, cx) = update_window(cx);
        {
            let updates = &mut state.borrow_mut().updates;
            let check = updates.manual().unwrap();
            updates.finish(
                check.ticket,
                Outcome::Available(Offer {
                    version: "1234567890.1234567890.1234567890".into(),
                    url: "about:blank".into(),
                }),
            );
        }
        // The default opening size (960x600); the minimum window is 480x540.
        cx.simulate_resize(size(px(960.), px(600.)));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let notice = cx.debug_bounds(NOTICE_ID).expect("notice");
        let release = cx.debug_bounds(RELEASE_ID).expect("release");
        let dismiss = cx.debug_bounds(DISMISS_ID).expect("dismiss");
        assert_eq!(dismiss.right(), notice.right() - px(16.));
        let hint = cx.debug_bounds("updateNoticeHint").expect("update hint");
        // At a normal window width the widened notice keeps the hint on one line.
        assert_eq!(hint.size.height, px(20.));
        assert_eq!(notice.size, size(px(488.), px(116.)));
        assert_eq!(release.origin, notice.origin + point(px(46.), px(65.)));
        assert_eq!(release.size, size(px(160.), px(36.)));
        assert_eq!(dismiss.left(), release.right() + px(10.));
        assert_eq!(dismiss.top(), release.top());
        assert_eq!(dismiss.size, size(px(256.), px(36.)));

        cx.simulate_click(
            point(notice.right() - px(17.), dismiss.center().y),
            Modifiers::default(),
        );
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(cx.debug_bounds(NOTICE_ID).is_none());
    }

    #[cfg(all(feature = "gpui-tests", debug_assertions))]
    #[gpui::test]
    fn gpui_host_update_menu_and_narrow_notice_are_offline_and_preserve_focus(
        cx: &mut gpui::TestAppContext,
    ) {
        use gpui::{KeyUpEvent, Keystroke, Modifiers, PlatformInput, VisualTestContext, size};

        use crate::native_host::gpui::playback_menu;

        let (state, cx) = update_window(cx);
        cx.simulate_resize(size(px(320.), px(480.)));
        cx.update(|window, cx| window.draw(cx).clear(cx));

        let paint = |cx: &mut VisualTestContext| cx.update(|window, cx| window.draw(cx).clear(cx));
        let show_preferences = |cx: &mut VisualTestContext| {
            cx.simulate_keystrokes("escape");
            paint(cx);
            let prefs = cx.debug_bounds("menuTabPreferences").unwrap().center();
            cx.simulate_click(prefs, Modifiers::default());
            paint(cx);
        };
        let menu_request = |cx: &mut VisualTestContext| {
            show_preferences(cx);
            // In a narrow window the available release can push Check below the fold.
            let offered = cx.debug_bounds(playback_menu::UPDATE_RELEASE_ID).is_some();
            for _ in 0..(5 + usize::from(offered)) {
                cx.simulate_keystrokes("tab");
                paint(cx);
            }
            paint(cx);
            let check = cx
                .debug_bounds(playback_menu::CHECK_UPDATES_ID)
                .expect("manual CTA");
            cx.simulate_click(check.center(), Modifiers::default());
            cx.run_until_parked();
            paint(cx);
        };

        menu_request(cx);
        assert!(cx.debug_bounds(playback_menu::UPDATE_RELEASE_ID).is_some());
        assert!(
            cx.debug_bounds(NOTICE_ID).is_none(),
            "popup is still exclusive"
        );
        assert_eq!(
            state.borrow().updates.offer().unwrap().1.version(),
            "999.1.0"
        );
        cx.simulate_keystrokes("escape");
        paint(cx);

        let notice = cx.debug_bounds(NOTICE_ID).expect("notice painted");
        assert!(notice.left() >= px(brume::WINDOW_MARGIN));
        assert!(notice.right() <= px(320. - brume::WINDOW_MARGIN));
        assert!(notice.bottom() < px(480.));
        let release = cx.debug_bounds(RELEASE_ID).expect("release button");
        let dismiss = cx.debug_bounds(DISMISS_ID).expect("dismiss button");
        assert_eq!(release.left(), notice.left() + px(46.));
        assert_eq!(dismiss.left(), release.right() + px(10.));
        assert_eq!(dismiss.top(), release.top());
        assert_eq!(dismiss.right(), notice.right() - px(16.));
        assert!(dismiss.size.width >= px(72.));
        assert_eq!(dismiss.bottom(), notice.bottom() - px(15.));
        // In the narrow window the hint wraps inside its text column instead
        // of overflowing or being clipped: the buttons stay below it.
        let hint = cx.debug_bounds("updateNoticeHint").expect("notice hint");
        assert!(
            hint.size.height > px(20.),
            "narrow hint wraps to a second line"
        );
        assert!(hint.right() <= notice.right() - px(16.));
        assert!(hint.bottom() < release.top());

        let before = state.borrow().overlay_epoch;
        let options_focus = cx.update(|window, cx| window.focused(cx));
        cx.simulate_keystrokes("tab");
        let fullscreen_focus = cx.update(|window, cx| window.focused(cx));
        assert_ne!(fullscreen_focus, options_focus);
        cx.simulate_keystrokes("tab");
        let release_focus = cx.update(|window, cx| window.focused(cx));
        assert_ne!(release_focus, options_focus);
        cx.simulate_keystrokes("tab");
        cx.update(|window, cx| {
            assert_ne!(window.focused(cx), release_focus);
            let keystroke = Keystroke::parse("enter").unwrap();
            window.dispatch_keystroke(keystroke.clone(), cx);
            window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
        });
        assert_eq!(cx.update(|window, cx| window.focused(cx)), options_focus);
        paint(cx);
        assert!(cx.debug_bounds(NOTICE_ID).is_none());
        assert!(
            state.borrow().overlay_epoch > before,
            "old hits invalidated"
        );
        assert!(
            state.borrow().updates.offer().is_some(),
            "recall is retained"
        );

        let assert_recall = |cx: &mut VisualTestContext| {
            let release = cx
                .debug_bounds(playback_menu::UPDATE_RELEASE_ID)
                .expect("GitHub Releases action");
            let hint = cx
                .debug_bounds(playback_menu::UPDATE_HINT_ID)
                .expect("configured updater hint");
            assert!(
                hint.top() > release.top() && hint.bottom() < release.bottom(),
                "the hint is the subtitle inside the release action"
            );
            assert!(hint.size.height <= px(24.), "the hint stays compact");
            let check = cx.debug_bounds(playback_menu::CHECK_UPDATES_ID).unwrap();
            assert_eq!(release.size.height, px(64.));
            assert_eq!(release.size.width, check.size.width);
            assert_eq!(check.top() - release.bottom(), px(brume::MENU_ITEM_GAP));
        };
        show_preferences(cx);
        paint(cx);
        assert_recall(cx);
        cx.simulate_keystrokes("escape");
        let focus = cx.update(|window, cx| window.focused(cx));
        menu_request(cx);
        cx.simulate_keystrokes("escape");
        paint(cx);
        cx.run_until_parked();
        assert!(cx.debug_bounds(NOTICE_ID).is_some());
        cx.background_executor.advance_clock(NOTICE_DURATION);
        paint(cx);
        assert!(
            cx.debug_bounds(NOTICE_ID).is_none(),
            "notice expires after eight seconds"
        );
        assert_eq!(cx.update(|window, cx| window.focused(cx)), focus);
        assert!(state.borrow().updates.offer().is_some());
        show_preferences(cx);
        paint(cx);
        assert_recall(cx);
        cx.simulate_keystrokes("escape");
        paint(cx);

        state.borrow_mut().updates.backend = || Outcome::Failed;
        menu_request(cx);
        assert!(cx.debug_bounds(playback_menu::UPDATE_STATUS_ID).is_some());
        assert_eq!(state.borrow().updates.status(), Status::Failed);
        assert!(cx.debug_bounds(playback_menu::UPDATE_RELEASE_ID).is_some());
        cx.simulate_keystrokes("escape");
        paint(cx);
        assert!(
            cx.debug_bounds(NOTICE_ID).is_none(),
            "failed check has no banner"
        );
    }

    #[cfg(all(feature = "gpui-tests", debug_assertions))]
    #[gpui::test]
    fn gpui_host_update_card_is_one_browser_action_in_the_tab_order(cx: &mut gpui::TestAppContext) {
        use crate::native_host::gpui::playback_menu::{
            CHECK_UPDATES_ID, UPDATE_HINT_ID, UPDATE_RELEASE_ID,
        };
        use gpui::{KeyUpEvent, Keystroke, Modifiers, PlatformInput, VisualTestContext, size};

        let (state, cx) = update_window(cx);
        let paint = |cx: &mut VisualTestContext| cx.update(|window, cx| window.draw(cx).clear(cx));
        let enter = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                let keystroke = Keystroke::parse("enter").unwrap();
                window.dispatch_keystroke(keystroke.clone(), cx);
                window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
            });
            cx.run_until_parked();
            paint(cx);
        };
        let assert_opened = || {
            state
                .borrow()
                .updates
                .release_opener
                .borrow_mut()
                .take()
                .expect("one browser action dispatched")
                .join()
                .expect("expected release URL");
        };
        let assert_visible = |cx: &mut VisualTestContext, id: &'static str| {
            let item = cx.debug_bounds(id).expect("focused control");
            let viewport = cx.debug_bounds("inspectorViewport").expect("root viewport");
            assert!(
                item.top() >= viewport.top() && item.bottom() <= viewport.bottom(),
                "{id}: {item:?} clipped by {viewport:?}"
            );
        };
        cx.simulate_resize(size(px(480.), px(420.)));
        paint(cx);
        let options = cx.debug_bounds("optionsTrigger").unwrap().center();
        cx.simulate_click(options, Modifiers::default());
        paint(cx);
        let prefs = cx.debug_bounds("menuTabPreferences").unwrap().center();
        cx.simulate_click(prefs, Modifiers::default());
        paint(cx);
        assert!(cx.debug_bounds(UPDATE_RELEASE_ID).is_none());
        for _ in 0..5 {
            cx.simulate_keystrokes("tab");
            paint(cx);
        }
        paint(cx);
        assert_visible(cx, CHECK_UPDATES_ID);
        let check = cx.update(|window, cx| window.focused(cx).unwrap());
        enter(cx);
        assert!(state.borrow().updates.offer().is_some());
        cx.update(|window, _| assert!(check.is_focused(window)));
        assert_visible(cx, CHECK_UPDATES_ID);

        cx.simulate_keystrokes("shift-tab");
        paint(cx);
        assert_visible(cx, UPDATE_RELEASE_ID);
        let release = cx.update(|window, cx| window.focused(cx).unwrap());
        enter(cx);
        assert_opened();
        let hint = cx.debug_bounds(UPDATE_HINT_ID).expect("subtitle");
        cx.simulate_click(hint.center(), Modifiers::default());
        assert_opened();

        use crate::native_host::gpui::preferences_page::{LOGGING_ID, UPDATE_CHECK_ID};
        for id in [UPDATE_CHECK_ID, LOGGING_ID] {
            cx.simulate_keystrokes("shift-tab");
            paint(cx);
            assert_visible(cx, id);
        }
        cx.simulate_keystrokes("tab tab");
        paint(cx);
        cx.update(|window, _| assert!(release.is_focused(window)));
        assert_visible(cx, UPDATE_RELEASE_ID);
        cx.simulate_keystrokes("tab");
        paint(cx);
        cx.update(|window, _| assert!(check.is_focused(window)));
        assert_visible(cx, CHECK_UPDATES_ID);
    }

    #[test]
    fn update_failed_refresh_leaves_the_known_release() {
        let mut updates = Updates::with_backend(fixture_release);
        let first = updates.manual().unwrap();
        let initial_ticket = first.ticket;
        deliver(&mut updates, first);
        assert!(updates.dismiss(initial_ticket));
        let refresh = updates.manual().unwrap();
        updates.finish(initial_ticket, Outcome::Current);
        assert_eq!(updates.status(), Status::Checking, "stale completion");
        updates.finish(refresh.ticket, Outcome::Failed);
        assert_eq!(updates.status(), Status::Failed);
        assert_eq!(updates.offer().map(|(id, _)| id), Some(initial_ticket));
        assert!(updates.notice().is_none());
    }
}
