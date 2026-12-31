use iem_common::*;

const SHIPPED: &str = include_str!("../../config/config.toml");

/// The config file shipped with 0.1.0, reduced to one band: no `[spatial]` section,
/// and a crossfeed `enabled` key.
const V0_1_0: &str = r#"
sample_rate = 48000
quantum = 256
output_gain_db = -3.0
[[peq]]
freq = 55.0
gain_db = 3.5
q = 0.71
type = "low_shelf"
[crossfeed]
enabled = true
cutoff_hz = 700.0
feed_level = 0.45
delay_samples = 14.4
"#;

#[test]
fn shipped_config_is_the_default_preset() {
    let shipped: DspConfig = toml::from_str(SHIPPED).unwrap();
    assert_eq!(shipped, DspConfig::default());
}

#[test]
fn default_preset_is_already_in_range() {
    let preset = DspConfig::default();
    assert_eq!(preset.peq.len(), MAX_PEQ_BANDS);
    assert_eq!(preset.spatial.hrtf.head_yaw_deg, 0.0);
    // `sanitized` replaces anything non-finite, so equality also proves finiteness.
    assert_eq!(preset.clone().sanitized(), preset);
}

#[test]
fn default_preset_survives_toml_and_json() {
    let preset = DspConfig::default();
    let toml = toml::to_string_pretty(&preset).unwrap();
    assert_eq!(toml::from_str::<DspConfig>(&toml).unwrap(), preset);
    let json = serde_json::to_string(&preset).unwrap();
    assert_eq!(serde_json::from_str::<DspConfig>(&json).unwrap(), preset);
}

#[test]
fn files_without_newer_fields_still_load() {
    let old: DspConfig = toml::from_str(V0_1_0).unwrap();
    assert_eq!(old.spatial, SpatialConfig::default());
    assert!(old.peq[0].enabled);

    let without_yaw = SHIPPED
        .lines()
        .filter(|l| !l.starts_with("head_yaw_deg"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_ne!(without_yaw.len(), SHIPPED.trim_end().len());
    let cfg: DspConfig = toml::from_str(&without_yaw).unwrap();
    assert_eq!(cfg.spatial.hrtf.head_yaw_deg, 0.0);
}

#[test]
fn misspelled_and_malformed_fields_are_rejected() {
    for (from, to) in [
        ("head_yaw_deg", "head_yaw_degrees"),
        ("quantum ", "quantun "),
        ("q        = 2.50", "qq       = 2.50"),
        ("\"low_shelf\"", "\"lowshelf\""),
        ("feed_level     = 0.45", "feed_level     = \"loud\""),
    ] {
        assert!(SHIPPED.contains(from), "{from}");
        let text = SHIPPED.replace(from, to);
        assert!(toml::from_str::<DspConfig>(&text).is_err(), "accepted {to}");
    }
}

#[test]
fn hostile_values_are_clamped() {
    for bad in [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::MAX,
        f32::MIN,
    ] {
        let cfg = DspConfig {
            sample_rate: 0,
            quantum: u32::MAX,
            output_gain_db: bad,
            peq: vec![
                PeqBand {
                    freq: bad,
                    gain_db: bad,
                    q: bad,
                    ..Default::default()
                };
                50
            ],
            crossfeed: CrossfeedConfig {
                cutoff_hz: bad,
                feed_level: bad,
                delay_samples: bad,
            },
            spatial: SpatialConfig {
                mode: SpatialMode::Hrtf,
                hrtf: HrtfConfig {
                    left_azimuth_deg: bad,
                    right_azimuth_deg: bad,
                    elevation_deg: bad,
                    wet: bad,
                    head_scale: bad,
                    auto_spin_hz: bad,
                    room_reverb: bad,
                    head_yaw_deg: bad,
                },
            },
        }
        .sanitized();

        assert_eq!((cfg.sample_rate, cfg.quantum), (48_000, 256));
        assert_eq!(cfg.peq.len(), MAX_PEQ_BANDS);
        let band = cfg.peq[0];
        assert!((10.0..=48_000.0 * 0.49).contains(&band.freq));
        assert!(band.q >= 0.1 && band.gain_db.abs() <= 30.0);
        assert!((-60.0..=12.0).contains(&cfg.output_gain_db));
        assert!((0.0..=1.0).contains(&cfg.crossfeed.feed_level));
        let h = cfg.spatial.hrtf;
        assert!((0.0..=1.0).contains(&h.wet) && (0.0..=1.0).contains(&h.room_reverb));
        assert!(h.head_yaw_deg.abs() <= 180.0 && h.left_azimuth_deg.abs() <= 180.0);
        // Stable: a second pass changes nothing, which also rules out NaN.
        assert_eq!(cfg.clone().sanitized(), cfg);
    }
}

#[test]
fn angles_wrap_into_half_turns() {
    for (input, want) in [
        (0.0, 0.0),
        (-90.0, -90.0),
        (180.0, 180.0),
        (-180.0, -180.0),
        (190.0, -170.0),
        (-190.0, 170.0),
        (720.0, 0.0),
        (f32::NAN, 0.0),
        (f32::INFINITY, 0.0),
        (f32::NEG_INFINITY, 0.0),
    ] {
        assert_eq!(normalize_degrees(input), want, "{input}");
    }
    assert!(normalize_degrees(f32::MAX).abs() <= 180.0);
}
