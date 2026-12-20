use super::reply_tests::{generation_backend, startup_reply};
use super::*;

fn live_twice() -> MpvBackend {
    let mut backend =
        generation_backend(FrameGenerationMode::Twice, FrameRate::new(60, 1).unwrap());
    backend.video_started = true;
    backend
}

fn speed_request(backend: &MpvBackend, index: usize, speed: Option<f64>) -> u64 {
    let (id, name, value) = &backend.property_requests.as_ref().unwrap()[index];
    assert_eq!(
        (*name, value.clone()),
        (c"speed", speed.map(NodeValue::Double))
    );
    *id
}

fn speed_reply(
    backend: &mut MpvBackend,
    id: u64,
    error: i32,
    speed: Option<f64>,
) -> Result<(), MediaError> {
    let mut node = MpvNode {
        format: MPV_FORMAT_DOUBLE,
        value: MpvNodeValue {
            double: speed.unwrap_or_default(),
        },
    };
    let mut property = MpvPropertyEvent {
        name: c"speed".as_ptr(),
        format: 6,
        data: ptr::from_mut(&mut node).cast(),
    };
    let event = MpvEvent {
        event_id: if speed.is_some() { 3 } else { 4 },
        reply_userdata: id,
        error,
        data: if speed.is_some() {
            ptr::from_mut(&mut property).cast()
        } else {
            ptr::null_mut()
        },
    };
    // SAFETY: All nodes and property data live through this dispatch.
    assert_eq!(
        unsafe { backend.native_event(&event) }?,
        BackendEvent::Other
    );
    Ok(())
}

#[test]
fn catch_up_sets_reads_restores_and_never_repeats() {
    let mut backend = live_twice();
    let now = Instant::now();
    let end = now + Duration::from_secs(1);
    backend.catch_up(now, CatchUp::Start).unwrap();
    let set = speed_request(&backend, 0, Some(1.01));
    speed_reply(&mut backend, set, 0, Some(1.01)).unwrap(); // wrong reply kind
    assert_eq!(backend.property_requests.as_ref().unwrap().len(), 1);
    speed_reply(&mut backend, set, 0, None).unwrap();
    let read = speed_request(&backend, 1, None);
    speed_reply(&mut backend, read, 0, Some(1.01)).unwrap();
    assert_eq!(
        backend
            .catch_up(end - Duration::from_nanos(1), CatchUp::Start)
            .unwrap(),
        Some(end)
    );
    assert_eq!(backend.property_requests.as_ref().unwrap().len(), 2);
    backend.catch_up(end, CatchUp::Hold).unwrap();
    let reset = speed_request(&backend, 2, Some(1.0));
    speed_reply(&mut backend, reset, 0, None).unwrap();
    let confirm = speed_request(&backend, 3, None);
    speed_reply(&mut backend, read, 0, Some(1.01)).unwrap(); // late duplicate
    speed_reply(&mut backend, confirm, 0, Some(1.0)).unwrap();
    assert_eq!(backend.catch_up(end, CatchUp::Start).unwrap(), None);
    assert_eq!(backend.property_requests.as_ref().unwrap().len(), 4);
}

#[test]
fn catch_up_excludes_off_unstarted_paused_prepared_and_ended_video() {
    for configure in [
        |b: &mut MpvBackend| b.frame_generation = None,
        |b: &mut MpvBackend| b.video_started = false,
        |b: &mut MpvBackend| b.paused = true,
        |b: &mut MpvBackend| b.playback = InitialPlayback::Paused,
        |b: &mut MpvBackend| b.video_ended = true,
    ] {
        let mut backend = live_twice();
        configure(&mut backend);
        assert_eq!(
            backend.catch_up(Instant::now(), CatchUp::Start).unwrap(),
            None
        );
        assert!(backend.property_requests.as_ref().unwrap().is_empty());
    }
}

#[test]
fn catch_up_pause_restores_now_without_holding_the_pause_reset_or_ack() {
    let mut backend = live_twice();
    let now = Instant::now();
    backend.catch_up(now, CatchUp::Start).unwrap();
    let set = speed_request(&backend, 0, Some(1.01));
    speed_reply(&mut backend, set, 0, None).unwrap();
    let read = speed_request(&backend, 1, None);
    speed_reply(&mut backend, read, 0, Some(1.01)).unwrap();

    // The owner signals cancellation ahead of the ordered pause command.
    backend
        .catch_up(now + Duration::from_millis(50), CatchUp::Cancel)
        .unwrap();
    let reset = speed_request(&backend, 2, Some(1.0));
    let request = PauseRequestId::new(1).unwrap();
    backend.frame_generation_commands = Some(Vec::new());
    backend
        .submit(
            RequestId::for_test(7),
            BackendCommand::SetPaused {
                request,
                paused: true,
            },
        )
        .unwrap();
    let set_pause = backend.pending[0].0;
    backend
        .reply(set_pause, ReplyKind::SetProperty, 0, None, None)
        .unwrap();
    let read_pause = backend.pending[0].0;
    startup_reply(
        &mut backend,
        (read_pause, c"pause"),
        Some(NodeValue::Flag(true)),
    );
    let filter = backend.frame_generation_commands.as_ref().unwrap()[0].0;
    assert_eq!(
        backend
            .reply(filter, ReplyKind::Command, 0, None, None)
            .unwrap(),
        BackendEvent::PauseObserved(PauseObservation {
            request: Some(request),
            paused: true
        })
    );
    assert_eq!(
        backend.next_event().unwrap(),
        BackendEvent::CommandReply { id: 7, error: 0 }
    );

    speed_reply(&mut backend, reset, 0, None).unwrap();
    let confirm = speed_request(&backend, 5, None);
    speed_reply(&mut backend, confirm, 0, Some(1.0)).unwrap();
    assert_eq!(backend.catch_up(now, CatchUp::Cancel).unwrap(), None);
    assert_eq!(
        backend
            .catch_up(now + Duration::from_secs(1), CatchUp::Start)
            .unwrap(),
        None
    );
    assert_eq!(backend.property_requests.as_ref().unwrap().len(), 6);
}

#[test]
fn catch_up_reverts_rejected_unverified_and_interrupted_boosts() {
    let now = Instant::now();
    for (error, interrupt) in [(-12, false), (0, true)] {
        let mut backend = live_twice();
        backend.catch_up(now, CatchUp::Start).unwrap();
        let set = speed_request(&backend, 0, Some(1.01));
        if interrupt {
            backend.catch_up(now, CatchUp::Cancel).unwrap();
            // Do not race a second SET against an unacknowledged one.
            assert_eq!(backend.property_requests.as_ref().unwrap().len(), 1);
        }
        speed_reply(&mut backend, set, error, None).unwrap();
        speed_request(&backend, 1, Some(1.0));
    }
    for speed in [Some(1.0), Some(f64::NAN), None] {
        let mut backend = live_twice();
        let deadline = backend.catch_up(now, CatchUp::Start).unwrap().unwrap();
        let set = speed_request(&backend, 0, Some(1.01));
        speed_reply(&mut backend, set, 0, None).unwrap();
        let read = speed_request(&backend, 1, None);
        if speed.is_some() {
            speed_reply(&mut backend, read, 0, speed).unwrap();
        } else {
            backend.catch_up(deadline, CatchUp::Hold).unwrap();
        }
        let reset = speed_request(&backend, 2, Some(1.0));
        speed_reply(&mut backend, read, 0, Some(1.01)).unwrap();
        speed_reply(&mut backend, reset, 0, None).unwrap();
        let confirm = speed_request(&backend, 3, None);
        speed_reply(&mut backend, confirm, 0, Some(1.0)).unwrap();
        assert_eq!(backend.catch_up(deadline, CatchUp::Start).unwrap(), None);
    }
}

#[test]
fn catch_up_missing_set_or_unconfirmed_reset_is_terminal() {
    let now = Instant::now();
    let mut backend = live_twice();
    let deadline = backend.catch_up(now, CatchUp::Start).unwrap().unwrap();
    assert_eq!(
        backend.catch_up(deadline, CatchUp::Hold).unwrap_err().code,
        "mpv_speed_restore"
    );
    speed_request(&backend, 1, Some(1.0));
    assert!(backend.shutdown().is_err());

    for failure in ["set", "read", "value", "timeout"] {
        let mut backend = live_twice();
        backend.catch_up(now, CatchUp::Start).unwrap();
        let set = speed_request(&backend, 0, Some(1.01));
        speed_reply(&mut backend, set, 0, None).unwrap();
        let deadline = backend.catch_up(now, CatchUp::Cancel).unwrap().unwrap();
        let reset = speed_request(&backend, 2, Some(1.0));
        let error = if failure == "set" {
            speed_reply(&mut backend, reset, -12, None).unwrap_err()
        } else {
            speed_reply(&mut backend, reset, 0, None).unwrap();
            let read = speed_request(&backend, 3, None);
            match failure {
                "read" => speed_reply(&mut backend, read, -12, Some(1.0)).unwrap_err(),
                "value" => speed_reply(&mut backend, read, 0, Some(1.01)).unwrap_err(),
                _ => backend.catch_up(deadline, CatchUp::Hold).unwrap_err(),
            }
        };
        assert_eq!(error.code, "mpv_speed_restore");
        assert!(backend.shutdown().is_err());
    }
}

#[test]
fn catch_up_stop_requests_normal_speed_and_does_not_transfer_to_a_reopen() {
    let now = Instant::now();
    let mut previous = live_twice();
    previous.catch_up(now, CatchUp::Start).unwrap();
    let set = speed_request(&previous, 0, Some(1.01));
    speed_reply(&mut previous, set, 0, None).unwrap();
    let read = speed_request(&previous, 1, None);
    speed_reply(&mut previous, read, 0, Some(1.01)).unwrap();
    // This fake records submissions but has no native handle to wait on.
    // It must not report a successful shutdown without a verified return.
    assert!(previous.shutdown().is_err());
    speed_request(&previous, 2, Some(1.0));
    let mut replacement = live_twice();
    replacement.generation += 1;
    speed_reply(&mut previous, read, 0, Some(1.01)).unwrap();
    assert_eq!(replacement.catch_up(now, CatchUp::Hold).unwrap(), None);
    assert!(replacement.property_requests.as_ref().unwrap().is_empty());
}

#[test]
fn catch_up_submission_errors_are_optional_only_before_the_first_write() {
    let now = Instant::now();
    let mut refused = live_twice();
    refused.last_internal = u64::MAX;
    assert_eq!(refused.catch_up(now, CatchUp::Start).unwrap(), None);
    assert!(refused.property_requests.as_ref().unwrap().is_empty());
    assert!(refused.shutdown().is_ok());

    let mut admitted = live_twice();
    admitted.last_internal = u64::MAX - 1;
    admitted.catch_up(now, CatchUp::Start).unwrap();
    let set = speed_request(&admitted, 0, Some(1.01));
    assert_eq!(
        speed_reply(&mut admitted, set, 0, None).unwrap_err().code,
        "mpv_speed_restore"
    );
    assert!(admitted.shutdown().is_err());
}
