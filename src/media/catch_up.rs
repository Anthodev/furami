//! One speed pulse per mpv handle. Only the owner drives this state, including
//! during retirement. Speed cookies never occupy the ordered control lane.

use super::{
    BackendInput, CatchUp, Duration, FrameGenerationMode, InitialPlayback, Instant, MediaError,
    MpvBackend, MpvEvent, NodeValue,
};

const PULSE: Duration = Duration::from_secs(1);
const CONFIRM: Duration = Duration::from_millis(250);
const FAST: f64 = 1.01;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Pulse {
    #[default]
    Ready,
    Setting {
        id: u64,
        start: Instant,
        interrupted: bool,
    },
    Checking {
        id: u64,
        start: Instant,
    },
    Active {
        end: Instant,
    },
    Restoring {
        id: u64,
        deadline: Instant,
    },
    Verifying {
        id: u64,
        deadline: Instant,
    },
    Done,
    Failed,
}

fn unverified() -> MediaError {
    MediaError::new(
        "mpv_speed_restore",
        "could not verify return to normal video speed",
    )
}

impl MpvBackend {
    pub(super) fn poll_speed(
        &mut self,
        now: Instant,
        action: CatchUp,
    ) -> Result<Option<Instant>, MediaError> {
        let cancel = action == CatchUp::Cancel;
        match self.pulse {
            Pulse::Ready
                if action == CatchUp::Start
                    && matches!(self.input, BackendInput::Capture(_))
                    && self.playback == InitialPlayback::Live
                    && self
                        .frame_generation
                        .as_ref()
                        .is_some_and(|p| p.mode() == FrameGenerationMode::Twice)
                    && self.video_started
                    && !self.video_ended
                    && !self.paused
                    && !self.cancelled() =>
            {
                self.start_speed(now);
            }
            Pulse::Setting {
                id,
                start,
                interrupted,
            } => {
                if now >= start + CONFIRM {
                    // Without SET completion a later 1.01 could overtake even
                    // a verified 1.00. Attempt the reset but retire this handle.
                    let _ = self.send_set(c"speed", &NodeValue::Double(1.0));
                    self.pulse = Pulse::Failed;
                } else if cancel && !interrupted {
                    self.pulse = Pulse::Setting {
                        id,
                        start,
                        interrupted: true,
                    };
                }
            }
            Pulse::Checking { start, .. } if cancel || now >= start + CONFIRM => {
                self.restore_speed(now)
            }
            Pulse::Active { end } if cancel || now >= end => self.restore_speed(now),
            Pulse::Restoring { deadline, .. } | Pulse::Verifying { deadline, .. }
                if now >= deadline =>
            {
                self.pulse = Pulse::Failed;
            }
            _ => {}
        }
        match self.pulse {
            Pulse::Ready | Pulse::Done => Ok(None),
            Pulse::Setting { start, .. } | Pulse::Checking { start, .. } => {
                Ok(Some(start + CONFIRM))
            }
            Pulse::Active { end } => Ok(Some(end)),
            Pulse::Restoring { deadline, .. } | Pulse::Verifying { deadline, .. } => {
                Ok(Some(deadline))
            }
            Pulse::Failed => Err(unverified()),
        }
    }

    fn start_speed(&mut self, start: Instant) {
        self.pulse = match self.send_set(c"speed", &NodeValue::Double(FAST)) {
            Ok(id) => Pulse::Setting {
                id,
                start,
                interrupted: false,
            },
            // The async call was rejected before admission, so no change
            // can be pending. Do not retry an optional optimization.
            Err(_) => Pulse::Done,
        };
    }

    fn restore_speed(&mut self, now: Instant) {
        self.pulse = match self.send_set(c"speed", &NodeValue::Double(1.0)) {
            Ok(id) => Pulse::Restoring {
                id,
                deadline: now + CONFIRM,
            },
            Err(_) => Pulse::Failed,
        };
    }

    /// # Safety
    /// The event and its nested libmpv payload are live until the next wait.
    pub(super) unsafe fn speed_reply(&mut self, event: &MpvEvent) -> Result<bool, MediaError> {
        let (cookie, kind) = match self.pulse {
            Pulse::Setting { id, .. } | Pulse::Restoring { id, .. } => (id, 4),
            Pulse::Checking { id, .. } | Pulse::Verifying { id, .. } => (id, 3),
            _ => return Ok(false),
        };
        if event.reply_userdata != cookie || !matches!(event.event_id, 3..=5) {
            return Ok(false);
        }
        if event.event_id != kind {
            return Ok(true);
        }
        let now = Instant::now();
        let ok = event.error >= 0;
        let value = if kind == 3 && ok {
            // SAFETY: Matching GET_PROPERTY_REPLY from the current wait.
            match unsafe { self.property_reply_payload(cookie, event.data) } {
                Ok((name, Some(NodeValue::Double(value)))) if name.as_c_str() == c"speed" => {
                    Some(value)
                }
                _ => None,
            }
        } else {
            None
        };
        // libmpv permits arbitrary async reordering. Submit each GET only
        // after its SET reply, and never race two speed writes.
        match self.pulse {
            Pulse::Setting {
                start, interrupted, ..
            } => {
                if ok
                    && !interrupted
                    && now < start + CONFIRM
                    && let Ok(id) = self.send_get(c"speed")
                {
                    self.pulse = Pulse::Checking { id, start };
                } else {
                    self.restore_speed(now);
                }
            }
            Pulse::Checking { start, .. } => {
                if value == Some(FAST) && now < start + CONFIRM {
                    self.pulse = Pulse::Active { end: start + PULSE };
                } else {
                    self.restore_speed(now);
                }
            }
            Pulse::Restoring { deadline, .. } => {
                self.pulse = if ok
                    && now < deadline
                    && let Ok(id) = self.send_get(c"speed")
                {
                    Pulse::Verifying { id, deadline }
                } else {
                    Pulse::Failed
                };
            }
            Pulse::Verifying { deadline, .. } => {
                self.pulse = if value == Some(1.0) && now < deadline {
                    Pulse::Done
                } else {
                    Pulse::Failed
                };
            }
            _ => unreachable!("checked speed cookie"),
        }
        if self.pulse == Pulse::Failed {
            Err(unverified())
        } else {
            Ok(true)
        }
    }

    pub(super) fn retire_speed(&mut self) -> Result<(), MediaError> {
        // Do not re-enter normal event handling or admit work during teardown.
        // At most the in-flight SET and one reset/readback budget remain.
        while let Some(deadline) = self.poll_speed(Instant::now(), CatchUp::Cancel)? {
            let handle = self.handle()?;
            let timeout = deadline
                .saturating_duration_since(Instant::now())
                .as_secs_f64();
            // SAFETY: Still on the sole owner, copying before the next wait.
            unsafe {
                let event = &*(handle.functions.wait_event)(handle.raw.as_ptr(), timeout);
                self.speed_reply(event)?;
            }
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn fixture_start_speed(&mut self) {
        assert_eq!(self.pulse, Pulse::Ready);
        self.start_speed(Instant::now());
    }
}
