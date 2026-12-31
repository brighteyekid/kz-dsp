use std::{f32::consts::TAU, sync::Arc};

use iem_common::*;
use iem_dspd::{
    dsp::{engine::OUTPUT_LIMIT, DspEngine},
    state::SharedState,
};

const RATES: [u32; 3] = [44_100, 48_000, 96_000];
const MODES: [SpatialMode; 3] = [SpatialMode::Off, SpatialMode::Crossfeed, SpatialMode::Hrtf];

/// No EQ and no gain, so only the spatial stage is heard.
fn flat(mode: SpatialMode) -> DspConfig {
    DspConfig {
        peq: vec![],
        output_gain_db: 0.0,
        spatial: SpatialConfig {
            mode,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn engine(cfg: DspConfig) -> (DspEngine, Arc<SharedState>) {
    let state = Arc::new(SharedState::new(cfg));
    (DspEngine::new(Arc::clone(&state)), state)
}

fn stereo(frames: usize, f: impl Fn(usize) -> (f32, f32)) -> Vec<f32> {
    (0..frames).map(f).flat_map(|(l, r)| [l, r]).collect()
}

fn impulse(frames: usize) -> Vec<f32> {
    stereo(frames, |i| if i == 0 { (1.0, 1.0) } else { (0.0, 0.0) })
}

/// Logarithmic sweep from 20 Hz to just under Nyquist.
fn sweep(frames: usize, rate: f32) -> Vec<f32> {
    let ratio = (rate * 0.49 / 20.0).ln();
    stereo(frames, |i| {
        let t = i as f32 / frames as f32;
        let phase = TAU * 20.0 * (frames as f32 / rate) / ratio * ((ratio * t).exp() - 1.0);
        (phase.sin(), phase.sin())
    })
}

fn sine(frames: usize, freq: f32) -> Vec<f32> {
    stereo(frames, |i| {
        let s = 0.5 * (TAU * freq * i as f32 / 48_000.0).sin();
        (s, s)
    })
}

fn channel(buf: &[f32], ch: usize) -> Vec<f32> {
    buf.iter().skip(ch).step_by(2).copied().collect()
}

fn peak(buf: &[f32]) -> f32 {
    buf.iter().fold(0.0, |m, x| m.max(x.abs()))
}

fn energy(buf: &[f32]) -> f32 {
    buf.iter().map(|x| x * x).sum()
}

fn assert_safe(buf: &[f32], what: &str) {
    assert!(
        buf.iter().all(|x| x.is_finite()),
        "non-finite output: {what}"
    );
    // Strictly below, so normal audio never relies on the safety limiter.
    assert!(peak(buf) < OUTPUT_LIMIT, "peak {}: {what}", peak(buf));
}

#[test]
fn standard_signals_stay_finite_in_every_mode_and_rate() {
    for rate in RATES {
        for mode in MODES {
            for room_reverb in [0.0, 0.2, 1.0] {
                let mut cfg = DspConfig {
                    sample_rate: rate,
                    ..Default::default()
                };
                cfg.spatial.mode = mode;
                cfg.spatial.hrtf.room_reverb = room_reverb;
                let frames = rate as usize;
                for (name, input) in [
                    ("silence", vec![0.0; frames * 2]),
                    ("dc", vec![0.5; frames * 2]),
                    ("impulse", impulse(frames)),
                    ("sweep", sweep(frames, rate as f32)),
                ] {
                    let mut buf = input;
                    let (mut engine, _) = engine(cfg.clone());
                    for block in buf.chunks_mut(512) {
                        engine.process_block(block);
                    }
                    let what = format!("{name} {mode:?} {rate} Hz reverb {room_reverb}");
                    if room_reverb < 1.0 {
                        assert_safe(&buf, &what);
                    } else {
                        // Sustained DC in the largest room does reach the limiter.
                        assert!(buf.iter().all(|x| x.abs() <= OUTPUT_LIMIT), "{what}");
                    }
                    assert_eq!(peak(&buf) == 0.0, name == "silence", "{what}");
                    if name == "impulse" {
                        // The largest room decays for several seconds.
                        let tail = if room_reverb < 1.0 { 1e-2 } else { 0.2 };
                        assert!(
                            peak(&buf[buf.len() - 200..]) < tail,
                            "still ringing: {what}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn eq_band_applies_its_gain_at_its_frequency() {
    for (gain_db, enabled, want_db) in [(6.0, true, 6.0), (-6.0, true, -6.0), (6.0, false, 0.0)] {
        let mut cfg = flat(SpatialMode::Off);
        cfg.peq = vec![PeqBand {
            gain_db,
            enabled,
            ..Default::default()
        }];
        let mut buf = sine(48_000, 1_000.0);
        engine(cfg).0.process_block(&mut buf);
        let got_db = 20.0 * (peak(&buf[48_000..]) / 0.5).log10();
        assert!(
            (got_db - want_db).abs() < 0.05,
            "wanted {want_db} dB, got {got_db} dB"
        );
    }
}

#[test]
fn every_filter_type_is_stable_at_the_extremes() {
    use FilterType::*;
    for filter_type in [
        Peaking, LowShelf, HighShelf, LowPass, HighPass, Notch, AllPass,
    ] {
        for freq in [0.0, 10.0, 24_000.0, 1e9, f32::NAN] {
            for q in [0.0, 20.0, f32::INFINITY] {
                for gain_db in [-30.0, 6.0] {
                    let mut cfg = flat(SpatialMode::Off);
                    cfg.peq = vec![PeqBand {
                        freq,
                        gain_db,
                        q,
                        filter_type,
                        enabled: true,
                    }];
                    let mut buf = impulse(48_000);
                    engine(cfg).0.process_block(&mut buf);
                    assert_safe(
                        &buf,
                        &format!("{filter_type:?} {freq} Hz q {q} {gain_db} dB"),
                    );
                }
            }
        }
    }
}

#[test]
fn crossfeed_mode_feeds_the_other_ear() {
    let mut buf = stereo(4_800, |i| (if i == 0 { 1.0 } else { 0.0 }, 0.0));
    engine(flat(SpatialMode::Crossfeed))
        .0
        .process_block(&mut buf);
    let right = channel(&buf, 1);
    let first = right.iter().position(|x| *x != 0.0);
    assert_eq!(first, Some(14), "0.3 ms delay at 48 kHz");
}

/// Both virtual speakers at the front, so head yaw alone moves the sound.
fn render_with_yaw(yaw: f32, rate: u32) -> (Vec<f32>, Vec<f32>) {
    let mut cfg = flat(SpatialMode::Hrtf);
    cfg.sample_rate = rate;
    cfg.spatial.hrtf.left_azimuth_deg = 0.0;
    cfg.spatial.hrtf.right_azimuth_deg = 0.0;
    let (mut engine, state) = engine(cfg);
    state.set_head_yaw(yaw);
    // Quiet, because both speakers add up in the same ear.
    let mut buf: Vec<f32> = impulse(4_096).iter().map(|x| x * 0.25).collect();
    engine.process_block(&mut buf);
    assert_safe(&buf, &format!("yaw {yaw}"));
    (channel(&buf, 0), channel(&buf, 1))
}

#[test]
fn head_yaw_edge_cases_are_safe() {
    let ahead = render_with_yaw(0.0, 48_000);
    for yaw in [-90.0, 90.0, -180.0, 180.0, f32::MAX, f32::MIN] {
        render_with_yaw(yaw, 48_000);
    }
    for same_as_ahead in [720.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(
            render_with_yaw(same_as_ahead, 48_000),
            ahead,
            "{same_as_ahead}"
        );
    }
}

#[test]
fn quarter_turns_mirror_each_other() {
    for rate in RATES {
        let (l_right_turn, r_right_turn) = render_with_yaw(90.0, rate);
        let (l_left_turn, r_left_turn) = render_with_yaw(-90.0, rate);
        assert_eq!(l_right_turn, r_left_turn);
        assert_eq!(r_right_turn, l_left_turn);

        // Looking right puts a front source on the left: louder there, later on the right.
        assert!(energy(&l_right_turn) > 2.0 * energy(&r_right_turn));
        let onset = |x: &[f32]| x.iter().position(|s| *s != 0.0).unwrap();
        // Woodworth at 90 degrees: (a / c) * (pi/2 + 1).
        let itd = 0.0875 / 343.0 * (TAU / 4.0 + 1.0) * rate as f32;
        assert_eq!(onset(&l_right_turn), 0);
        assert_eq!(onset(&r_right_turn), itd.round() as usize);
    }
}

#[test]
fn block_size_does_not_change_the_output() {
    let input = sweep(3_000, 48_000.0);
    for mode in MODES {
        let mut cfg = DspConfig::default();
        cfg.spatial.mode = mode;
        let mut whole = input.clone();
        engine(cfg.clone()).0.process_block(&mut whole);
        for frames in [1, 7, 333, 1_024] {
            let mut split = input.clone();
            let (mut engine, _) = engine(cfg.clone());
            engine.process_block(&mut []);
            for block in split.chunks_mut(frames * 2) {
                engine.process_block(block);
            }
            assert_eq!(split, whole, "{mode:?} in blocks of {frames}");
        }
    }
}

#[test]
fn a_dangling_half_frame_is_safe() {
    let mut buf = [f32::NAN; 3];
    engine(DspConfig::default()).0.process_block(&mut buf);
    assert_safe(&buf, "3 samples");
}

#[test]
fn recovers_from_corrupt_input() {
    for mode in MODES {
        let mut cfg = DspConfig::default();
        cfg.spatial.mode = mode;
        let (mut engine, _) = engine(cfg);
        for bad in [f32::NAN, f32::INFINITY, f32::MAX, 1e-40] {
            let mut buf = [bad; 512];
            engine.process_block(&mut buf);
            assert!(buf.iter().all(|x| x.is_finite() && x.abs() <= OUTPUT_LIMIT));
        }
        let mut buf = vec![0.0; 48_000 * 2];
        engine.process_block(&mut buf);
        assert!(
            peak(&buf[buf.len() - 200..]) < 1e-3,
            "{mode:?} did not settle"
        );
    }
}

/// Head tracking and slider drags arrive many times a second. Re-applying a config used
/// to zero every filter, which clicked on each update.
#[test]
fn live_updates_keep_filter_state() {
    for mode in MODES {
        let mut cfg = DspConfig::default();
        cfg.spatial.mode = mode;
        let mut steady = sine(9_600, 100.0);
        engine(cfg.clone()).0.process_block(&mut steady);

        let mut updated = sine(9_600, 100.0);
        let (mut engine, state) = engine(cfg);
        for block in updated.chunks_mut(512) {
            state.update(None, |_| Ok::<_, ()>(())).unwrap();
            engine.process_block(block);
        }
        assert_eq!(updated, steady, "{mode:?}");
    }
}

#[test]
fn config_edits_reach_the_engine() {
    let (mut engine, state) = engine(flat(SpatialMode::Off));
    let mut buf = [0.5; 8];
    engine.process_block(&mut buf);
    assert_eq!(buf, [0.5; 8]);
    for _ in 0..100 {
        for (gain, want) in [(-6.0206, 0.25), (0.0, 0.5)] {
            state
                .update(None, |c| {
                    c.output_gain_db = gain;
                    Ok::<_, ()>(())
                })
                .unwrap();
            let mut buf = [0.5; 8];
            engine.process_block(&mut buf);
            assert!((buf[0] - want).abs() < 1e-4);
        }
    }
}
