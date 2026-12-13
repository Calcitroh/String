use super::*;
use crate::{
    Config, Host, Track, deck, engine, mixer::Position, spectrum::Spectrum, types::Command,
};

struct HostEvents(Arc<Mutex<Vec<Event>>>);
impl Host for HostEvents {
    fn next_after(&mut self, _: &Track) -> Option<Track> {
        None
    }
    fn event(&mut self, event: Event) {
        self.0.lock().unwrap().push(event);
    }
}

struct Song(std::path::PathBuf);
impl Song {
    fn new(name: &str) -> Self {
        Self::at(name, 8000)
    }

    fn at(name: &str, rate: u32) -> Self {
        // Four seconds of nonzero mono PCM. Only an in-memory mixer sees these samples.
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-runs/device-change");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{name}-{}.wav", std::process::id()));
        let data_bytes = rate * 4 * 2;
        let mut wav = b"RIFF".to_vec();
        wav.extend((36 + data_bytes).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend(1u16.to_le_bytes()); // PCM
        wav.extend(1u16.to_le_bytes()); // mono
        wav.extend(rate.to_le_bytes());
        wav.extend((rate * 2).to_le_bytes());
        wav.extend(2u16.to_le_bytes());
        wav.extend(16u16.to_le_bytes());
        wav.extend(b"data");
        wav.extend(data_bytes.to_le_bytes());
        wav.extend([0, 32].into_iter().cycle().take(data_bytes as usize));
        std::fs::write(&path, wav).unwrap();
        Self(path)
    }
}
impl Drop for Song {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

struct Queue(Track);
impl Host for Queue {
    fn next_after(&mut self, current: &Track) -> Option<Track> {
        (current.key == 1).then(|| self.0.clone())
    }
    fn event(&mut self, _: Event) {}
}

#[test]
fn blocked_preload_keeps_feeding_and_accepts_pause_and_next() {
    check_blocked_open(false);
    check_blocked_open(true);
}

fn check_blocked_open(skip_again: bool) {
    use crate::source::Source;
    use std::sync::mpsc;

    let first = Song::new("playing");
    let second = Song::new("blocked");
    let next = Track::new(2, &second.0);
    let position = Arc::new(Position::new());
    let (a, ar) = deck::rings(8000);
    let (b, br) = deck::rings(8000);
    let (mut mixer, link) = Mixer::new(8000, [ar, br], Spectrum::new().shared, position.clone());
    let mut engine = Engine::new(
        Box::new(Queue(next.clone())),
        Config::default(),
        [a, b],
        link,
        position.clone(),
    );
    let (entered, opening) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let gate = Mutex::new(gate);
    let (finished, done) = mpsc::channel();
    engine.set_preload_opener(move |path| {
        entered.send(()).unwrap();
        gate.lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(3))
            .expect("source open blocked the engine until the deadline");
        let result = Source::open(path);
        finished.send(()).unwrap();
        result
    });
    engine.command(Command::Play {
        track: Track::new(1, &first.0),
        from: 0.,
        start: true,
    });
    let mut block = [0.; 1600];
    mixer.render(&mut block, 0);
    engine.pump();
    opening.recv_timeout(Duration::from_secs(2)).unwrap();
    // Consume more than the entire 1.5-second ring while the next open is held.
    for _ in 0..20 {
        engine.pump();
        mixer.render(&mut block, 0);
        assert!(block.iter().all(|sample| *sample > 0.1));
    }
    engine.command(Command::Pause);
    for _ in 0..3 {
        engine.pump();
        mixer.render(&mut block, 0);
    }
    assert!(!engine::status(&position, None).playing);
    assert!(block.iter().all(|sample| *sample == 0.));
    // Next selects the very track being opened. Pause must still take effect
    // before that selection completes, and the source must only be opened once.
    engine.command(Command::Play {
        track: next,
        from: 0.,
        start: true,
    });
    engine.command(Command::Pause);
    engine.pump();
    mixer.render(&mut block, 0);
    assert_ne!(engine::status(&position, None).key, Some(2));
    let expected = if skip_again {
        engine.command(Command::Play {
            track: Track::new(3, &first.0),
            from: 0.,
            start: true,
        });
        for _ in 0..3 {
            engine.pump();
            mixer.render(&mut block, 0);
        }
        assert_eq!(engine::status(&position, None).key, Some(3));
        assert!(block.iter().all(|sample| *sample > 0.1));
        3
    } else {
        2
    };
    release.send(()).unwrap();
    done.recv_timeout(Duration::from_secs(2)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        engine.pump();
        mixer.render(&mut block, 0);
        if engine::status(&position, None).key == Some(expected) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "Next never selected the prepared track"
        );
        std::thread::yield_now();
    }
    assert_eq!(engine::status(&position, None).playing, skip_again);
    assert!(opening.try_recv().is_err());
}

#[test]
fn late_preload_plays_the_resampled_tail_and_can_be_superseded() {
    use std::sync::mpsc;
    struct Editable(Arc<Mutex<Track>>);
    impl Host for Editable {
        fn next_after(&mut self, current: &Track) -> Option<Track> {
            (current.key == 1).then(|| self.0.lock().unwrap().clone())
        }
        fn event(&mut self, _: Event) {}
    }
    let first = Song::new("resampled-tail");
    let second = Song::new("late");
    let position = Arc::new(Position::new());
    let (a, ar) = deck::rings(16000);
    let (b, br) = deck::rings(16000);
    let (mut mixer, link) = Mixer::new(16000, [ar, br], Spectrum::new().shared, position.clone());
    let wanted = Arc::new(Mutex::new(Track::new(2, &second.0)));
    let mut engine = Engine::new(
        Box::new(Editable(wanted.clone())),
        Config::default(),
        [a, b],
        link,
        position.clone(),
    );
    let (release, gate) = mpsc::channel();
    let gate = Mutex::new(gate);
    let (finished, done) = mpsc::channel();
    let (entered, opening) = mpsc::channel();
    let blocked_path = second.0.clone();
    engine.set_preload_opener(move |path| {
        if path == blocked_path {
            entered.send(()).unwrap();
            gate.lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(3))
                .unwrap();
            finished.send(()).unwrap();
        }
        crate::source::Source::open(path)
    });
    let track = Track::new(1, &first.0);
    let mut reference =
        crate::OfflinePlayer::new(16000, Config::default(), HostEvents(Default::default()));
    reference.play_track(track.clone(), 0.);
    let expected = reference.render_secs(4.);
    engine.command(Command::Play {
        track,
        from: 0.,
        start: true,
    });
    for (i, samples) in expected.chunks(320).enumerate() {
        engine.pump();
        let mut block = [0.; 320];
        mixer.render(&mut block, 0);
        assert!(
            samples == block,
            "lost the playing song's tail at block {i}"
        );
        if i == 0 {
            engine.pump();
            opening.recv_timeout(Duration::from_secs(2)).unwrap();
        }
    }
    // Let even the resampler's ringing drain. Queue changes at this point still
    // belong to the outgoing song until the replacement actually starts.
    for _ in 0..20 {
        engine.pump();
        mixer.render(&mut [0.; 320], 0);
    }
    engine.pump();
    assert_eq!(engine::status(&position, None).key, None);
    *wanted.lock().unwrap() = Track::new(3, &first.0);
    engine.command(Command::QueueChanged);
    release.send(()).unwrap();
    done.recv_timeout(Duration::from_secs(2)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while engine::status(&position, None).key != Some(3) {
        engine.pump();
        mixer.render(&mut [0.; 320], 0);
        assert_ne!(
            engine::status(&position, None).key,
            Some(2),
            "played a superseded queue entry"
        );
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    let st = engine::status(&position, None);
    assert!(st.playing && st.key == Some(3));
}

#[test]
fn loss_retries_freezes_time_and_restores_playing_or_paused_at_the_new_rate() {
    let epoch = Instant::now();
    let position = Arc::new(Position::new());
    let (a, ar) = deck::rings(48_000);
    let (b, br) = deck::rings(48_000);
    let (mixer, link) = Mixer::new(48_000, [ar, br], Spectrum::new().shared, position.clone());
    let mixer = Arc::new(Mutex::new(mixer));
    let events = Arc::new(Mutex::new(vec![]));
    let mut engine = Engine::new(
        Box::new(HostEvents(events.clone())),
        Config {
            muted: true,
            ..Default::default()
        },
        [a, b],
        link,
        position.clone(),
    );
    let mut out = Output::<()>::new(mixer.clone(), epoch);
    let song = Song::new("loss");
    let open = |out: &mut Output<()>, engine: &mut Engine, ms, rate| {
        out.update_with(
            epoch + Duration::from_millis(ms),
            engine,
            |_| Ok(((), rate)),
            |_| {
                assert_eq!(mixer.lock().unwrap().rate(), rate);
                Ok(format!("Output {rate}"))
            },
        );
    };
    let render = |engine: &mut Engine, blocks| {
        for _ in 0..blocks {
            engine.pump();
            let mut block = [1.0; 960];
            mixer.lock().unwrap().render(&mut block, 0);
            assert!(block.iter().all(|&sample| sample == 0.0));
        }
        engine.pump();
        engine::status(&position, None)
    };
    engine.command(Command::Play {
        track: Track::new(71, &song.0),
        from: 1.0,
        start: true,
    });
    open(&mut out, &mut engine, 0, 48_000);
    let before = render(&mut engine, 20);
    assert!(before.playing && before.key == Some(71) && before.position > 1.15);

    out.broken.store(true, Ordering::Relaxed); // the WASAPI error callback
    out.update_with(
        epoch + Duration::from_millis(200),
        &mut engine,
        |_| Err(Error::Output("no device".into())),
        |_| panic!("started a missing device"),
    );
    assert!(out.stream.is_none());
    let frozen = engine::status(&position, Some(9_000_000_000));
    assert!(frozen.playing && frozen.key == before.key);
    assert_eq!(frozen.position, before.position);
    out.update_with(
        epoch + Duration::from_millis(1199),
        &mut engine,
        |_| panic!("retried too soon"),
        |_| unreachable!(),
    );
    open(&mut out, &mut engine, 1200, 44_100);
    let after = render(&mut engine, 12);
    assert!(after.playing && after.key == before.key);
    assert!(
        (after.position - before.position - 5760. / 44_100.).abs() < 0.03,
        "{before:?} -> {after:?}"
    );

    engine.command(Command::Pause);
    let paused = render(&mut engine, 22);
    assert!(!paused.playing && paused.key == before.key);
    out.broken.store(true, Ordering::Relaxed);
    open(&mut out, &mut engine, 1500, 48_000);
    assert!(out.stream.is_none());
    let restored = engine::status(&position, None);
    assert!(!restored.playing && restored.key == paused.key);
    assert!(
        (restored.position - paused.position).abs() < 0.002,
        "{paused:?} -> {restored:?}"
    );
    engine.command(Command::Resume);
    open(&mut out, &mut engine, 1501, 48_000);
    assert!(out.stream.is_some());
    let resumed = render(&mut engine, 10);
    assert!(resumed.playing && resumed.key == paused.key);
    assert!(
        (resumed.position - restored.position - 0.1).abs() < 0.002,
        "{restored:?} -> {resumed:?}"
    );
    assert_eq!(
        events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                Event::Output { rate, .. } => Some(*rate),
                _ => None,
            })
            .collect::<Vec<_>>(),
        [48_000, 44_100, 48_000]
    );

    // An explicit error is not the only way a device can disappear.
    out.beats.fetch_add(1, Ordering::Relaxed);
    assert!(!out.needs_reopen(epoch + Duration::from_secs(9)));
    assert!(!out.needs_reopen(epoch + Duration::from_millis(10_500)));
    assert!(out.needs_reopen(epoch + Duration::from_millis(10_501)));

    // A seek made with no device hasn't reached a mixer callback yet. Its requested
    // position and play intent must take precedence over the retired stream's snapshot.
    out.broken.store(true, Ordering::Relaxed);
    out.update_with(
        epoch + Duration::from_secs(11),
        &mut engine,
        |_| Err(Error::Output("no device".into())),
        |_| unreachable!(),
    );
    engine.command(Command::Seek(2.5));
    engine.command(Command::Resume);
    open(&mut out, &mut engine, 12_000, 44_100);
    let sought = render(&mut engine, 12);
    assert!(sought.playing && sought.key == Some(71));
    assert!(
        (sought.position - 2.5 - 5760. / 44_100.).abs() < 0.03,
        "{sought:?}"
    );

    // A pause during the outage should not play its fade on the replacement speakers.
    out.broken.store(true, Ordering::Relaxed);
    out.update_with(
        epoch + Duration::from_secs(13),
        &mut engine,
        |_| Err(Error::Output("no device".into())),
        |_| unreachable!(),
    );
    engine.command(Command::Pause);
    out.update_with(
        epoch + Duration::from_millis(13_500),
        &mut engine,
        |_| panic!("retried too soon"),
        |_| unreachable!(),
    );
    assert!(!engine::status(&position, Some(13_500_000_000)).playing);
    open(&mut out, &mut engine, 14_000, 44_100);
    assert!(out.stream.is_none());
    let same_rate = engine::status(&position, None);
    assert!(!same_rate.playing && same_rate.key == sought.key);
    assert_eq!(same_rate.position, sought.position);

    engine.command(Command::Resume);
    open(&mut out, &mut engine, 14_001, 44_100);
    let old = render(&mut engine, 2);
    out.broken.store(true, Ordering::Relaxed);
    out.update_with(
        epoch + Duration::from_secs(15),
        &mut engine,
        |_| Err(Error::Output("no device".into())),
        |_| unreachable!(),
    );
    engine.command(Command::Play {
        track: Track::new(72, &song.0),
        from: 0.75,
        start: true,
    });
    assert_eq!(engine::status(&position, None).key, old.key);
    engine.command(Command::Toggle);
    open(&mut out, &mut engine, 16_000, 48_000);
    assert!(out.stream.is_none());
    let cancelled = engine::status(&position, None);
    assert!(!cancelled.playing && cancelled.key == Some(72));
    assert!((cancelled.position - 0.75).abs() <= 1. / 44_100.);
}

#[test]
fn stream_sleeps_after_pause_and_queue_end_and_wakes_on_play() {
    let epoch = Instant::now();
    let position = Arc::new(Position::new());
    let rate = 8_000;
    let (a, ar) = deck::rings(rate);
    let (b, br) = deck::rings(rate);
    let (mixer, link) = Mixer::new(rate, [ar, br], Spectrum::new().shared, position.clone());
    let mixer = Arc::new(Mutex::new(mixer));
    let events = Arc::new(Mutex::new(vec![]));
    let mut engine = Engine::new(
        Box::new(HostEvents(events.clone())),
        Config::default(),
        [a, b],
        link,
        position.clone(),
    );
    let mut out = Output::<()>::new(mixer.clone(), epoch);
    let mut tick = |engine: &mut Engine, ms, expect_stream| {
        engine.pump();
        out.update_with(
            epoch + Duration::from_millis(ms),
            engine,
            |_| Ok(((), rate)),
            |_| Ok("Test".into()),
        );
        assert_eq!(out.stream.is_some(), expect_stream, "at {ms} ms");
    };
    let song = Song::new("sleep");
    tick(&mut engine, 0, false);
    engine.command(Command::Play {
        track: Track::new(12, &song.0),
        from: 1.,
        start: false,
    });
    tick(&mut engine, 1, false);
    assert_eq!(engine::status(&position, None).position, 1.);
    engine.command(Command::Resume);
    tick(&mut engine, 2, true);
    let mut buf = vec![0.; 1600];
    mixer.lock().unwrap().render(&mut buf, 2_000_000);
    assert!(buf[0].abs() < 1e-6 && buf[1599] > 0.05);
    engine.command(Command::Pause);
    tick(&mut engine, 102, true);
    mixer.lock().unwrap().render(&mut buf, 102_000_000);
    tick(&mut engine, 202, true);
    mixer.lock().unwrap().render(&mut buf, 202_000_000);
    assert!(buf[0] > 0. && buf[1599] == 0.);
    tick(&mut engine, 261, true); // the final millisecond is still in the device buffer
    tick(&mut engine, 303, false);
    engine.command(Command::Seek(3.5));
    tick(&mut engine, 304, false);
    assert_eq!(engine::status(&position, None).position, 3.5);
    engine.command(Command::Resume);
    tick(&mut engine, 305, true);
    for block in 0..6 {
        engine.pump();
        mixer
            .lock()
            .unwrap()
            .render(&mut buf, (305 + block * 100) * 1_000_000);
        if block == 0 {
            assert!(buf[0].abs() < 1e-6 && buf[1599] > 0.05);
        }
    }
    tick(&mut engine, 906, false);
    assert!(events.lock().unwrap().contains(&Event::Stopped));
    let cued = engine::status(&position, None);
    assert!(!cued.playing && cued.key == Some(12) && cued.position == 0.);

    // A different default device can appear while the stream is asleep. A resume
    // from zero must still ramp up on its first callback at the new rate.
    engine.command(Command::Resume);
    out.update_with(
        epoch + Duration::from_millis(907),
        &mut engine,
        |_| Ok(((), 16_000)),
        |_| Ok("Replacement".into()),
    );
    engine.pump();
    mixer.lock().unwrap().render(&mut buf, 907_000_000);
    let halfway = buf[800];
    assert!(
        buf[0].abs() < 1e-5 && halfway > 0.0001 && halfway < buf[1599] && buf[1599] < 0.15,
        "wake at new rate: {}, {halfway}, {}",
        buf[0],
        buf[1599]
    );
}

#[test]
fn a_seek_on_the_other_deck_during_a_rate_change_leaves_that_deck_free() {
    // A, then B at another rate (so B plays on the other deck), then C back at A's rate
    struct Three(Vec<Track>);
    impl Host for Three {
        fn next_after(&mut self, current: &Track) -> Option<Track> {
            let i = self.0.iter().position(|t| t.key == current.key)?;
            self.0.get(i + 1).cloned()
        }
        fn event(&mut self, _: Event) {}
    }
    let (a, b, c) = (
        Song::new("deck-a"),
        Song::at("deck-b", 16_000),
        Song::new("deck-c"),
    );
    let tracks = vec![
        Track::new(1, &a.0),
        Track::new(2, &b.0),
        Track::new(3, &c.0),
    ];
    let epoch = Instant::now();
    let position = Arc::new(Position::new());
    let (fa, ar) = deck::rings(48_000);
    let (fb, br) = deck::rings(48_000);
    let (mixer, link) = Mixer::new(48_000, [ar, br], Spectrum::new().shared, position.clone());
    let mixer = Arc::new(Mutex::new(mixer));
    let mut engine = Engine::new(
        Box::new(Three(tracks.clone())),
        Config::default(),
        [fa, fb],
        link,
        position.clone(),
    );
    engine.offline();
    let mut out = Output::<()>::new(mixer.clone(), epoch);
    let open = |out: &mut Output<()>, engine: &mut Engine, ms, rate| {
        out.update_with(
            epoch + Duration::from_millis(ms),
            engine,
            |_| Ok(((), rate)),
            |_| Ok(format!("Output {rate}")),
        );
    };
    engine.command(Command::Play {
        track: tracks[0].clone(),
        from: 3.0,
        start: true,
    });
    open(&mut out, &mut engine, 0, 48_000);
    let mut block = [0.; 960];
    for _ in 0..150 {
        engine.pump();
        mixer.lock().unwrap().render(&mut block, 0);
    }
    assert_eq!(engine::status(&position, None).key, Some(2), "B took over");

    // the output is lost; the decoding tops up while nothing plays, then a seek in B
    out.broken.store(true, Ordering::Relaxed);
    out.update_with(
        epoch + Duration::from_secs(2),
        &mut engine,
        |_| Err(Error::Output("no device".into())),
        |_| unreachable!(),
    );
    for _ in 0..5 {
        engine.pump();
    }
    engine.command(Command::Seek(1.0));
    engine.command(Command::Volume(0.5));
    // another device, at another rate
    open(&mut out, &mut engine, 3_000, 44_100);
    assert!(out.stream.is_some());
    let mut heard = Vec::new();
    for _ in 0..(3.5 * 44_100. / 480.) as usize {
        engine.pump();
        mixer.lock().unwrap().render(&mut block, 0);
        heard.extend_from_slice(&block);
    }
    let st = engine::status(&position, None);
    assert!(st.playing && st.key == Some(3), "{st:?}");
    // B from the seek, at the volume set meanwhile (0.25 heard as 0.5 squared), then C at once
    let at = |secs: f64| heard[(secs * 44_100.) as usize * 2];
    assert!((at(1.0) - 0.0625).abs() < 1e-3, "{}", at(1.0));
    let from = (0.3 * 44_100.) as usize;
    let to = (3.4 * 44_100.) as usize;
    let gap = (from..to).find(|&i| heard[i * 2].abs() < 0.02);
    assert_eq!(gap, None, "a gap between B and C");
}

#[test]
fn seek_after_the_last_callback_supersedes_its_queued_finish() {
    let position = Arc::new(Position::new());
    let (a, ar) = deck::rings(8_000);
    let (b, br) = deck::rings(8_000);
    let (mut mixer, link) = Mixer::new(8_000, [ar, br], Spectrum::new().shared, position.clone());
    let events = Arc::new(Mutex::new(vec![]));
    let mut engine = Engine::new(
        Box::new(HostEvents(events.clone())),
        Config::default(),
        [a, b],
        link,
        position.clone(),
    );
    let song = Song::new("last-callback");
    engine.command(Command::Play {
        track: Track::new(1, &song.0),
        from: 3.75,
        start: true,
    });
    engine.pump();
    mixer.render(&mut vec![0.; 4_200], 0);
    // The callback already exhausted the file; the engine receives the user's seek
    // before it reads the callback's events, just as it can on the device thread.
    engine.command(Command::Seek(1.0));
    engine.pump();
    let mut samples = [0.; 1_600];
    mixer.render(&mut samples, 300_000_000);
    engine.pump();
    let st = engine::status(&position, None);
    assert!(
        st.playing && st.key == Some(1) && (st.position - 1.1).abs() < 0.001,
        "{st:?}"
    );
    assert!(samples[1599] > 0.05);
    let events = events.lock().unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::Started { .. }))
            .count(),
        1
    );
    assert!(!events.contains(&Event::Stopped));
}

#[test]
fn review_loop_restarted_after_finished_accounts_for_the_rendered_rewind() {
    let position = Arc::new(Position::new());
    let (a, ar) = deck::rings(8000);
    let (b, br) = deck::rings(8000);
    let (mut mixer, link) = Mixer::new(8000, [ar, br], Spectrum::new().shared, position.clone());
    let mut engine = Engine::new(
        Box::new(HostEvents(Default::default())),
        Config::default(),
        [a, b],
        link,
        position.clone(),
    );
    let song = Song::new("late-loop");
    engine.command(Command::Play {
        track: Track::new(1, &song.0),
        from: 3.5,
        start: true,
    });
    engine.pump();
    mixer.render(&mut [0.; 1600], 0);
    let before = engine::status(&position, None);
    // The current deck is already primed through EOF. The user sets a loop before
    // the final callback, and the engine hasn't had a chance to arm the other deck.
    engine.command(Command::Loop(Some(crate::LoopRange {
        start: 1.,
        end: Some(3.),
    })));
    mixer.render(&mut [0.; 6600], 0);
    engine.pump();
    mixer.render(&mut [0.; 1600], 0);
    let after = engine::status(&position, None);
    assert_eq!(after.key, Some(1));
    assert!((after.position - 1.1).abs() < 0.0001, "{after:?}");
    let heard = after.position - before.position + after.loop_offset - before.loop_offset;
    assert!(
        (heard - 0.5).abs() < 0.0001,
        "heard {heard} s, {before:?} -> {after:?}"
    );
}

/// A live gain change must reach the output of the real deck, without a reload.
#[test]
fn isolator_vocal_gain_changes_the_playing_deck() {
    use crate::stems::{Binding, Mix, Processor, Stems};
    let source = Song::at("isolator-live-gain", 48000);
    let position = Arc::new(Position::new());
    let (a, ar) = deck::rings(48000);
    let (b, br) = deck::rings(48000);
    let (mut mixer, link) = Mixer::new(48000, [ar, br], Spectrum::new().shared, position.clone());
    let mut engine = Engine::new(
        Box::new(HostEvents(Default::default())),
        Config::default(),
        [a, b],
        link,
        position.clone(),
    );
    engine.offline();
    engine.command(Command::Play {
        track: Track::new(42, &source.0),
        from: 0.,
        start: true,
    });
    let mut buf = [0f32; 960];
    let mut sample = |m: &mut Mixer| {
        for _ in 0..20 {
            engine.pump();
            m.render(&mut buf, 0);
        }
        buf[959]
    };
    let dry = sample(&mut mixer);
    assert!(dry > 0.1);
    let key = engine::status(&position, None).key.unwrap();
    assert_eq!(key, 42);
    let mut frame = [0i16; 12];
    frame[0] = 2048;
    frame[1] = 2048;
    frame[6] = 6144;
    frame[7] = 6144;
    mixer.stems = Some(Box::new(Processor::new(Binding {
        frames: Arc::new(Stems::from(vec![frame; 44100 * 4])),
        key,
        mix: Mix::default(),
    })));
    let full = sample(&mut mixer);
    for i in [6, 7] {
        mixer.stems.as_mut().unwrap().binding.mix.levels[i] = 0.;
    }
    let muted = sample(&mut mixer);
    mixer.stems.as_mut().unwrap().binding.mix.original = true;
    let original = sample(&mut mixer);
    println!("Dry {dry}, full mix {full}, vocals zero {muted}, original again {original}");
    assert!((muted / full - 0.25).abs() < 0.0001);
    assert!((original - dry).abs() < 0.0001);
    mixer.stems.as_mut().unwrap().binding.mix.original = false;
    mixer.stems.as_mut().unwrap().binding.key = 43;
    assert!((sample(&mut mixer) - dry).abs() < 0.0001);
}
