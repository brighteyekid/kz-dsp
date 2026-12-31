//! `pw/mod.rs` — PipeWire plumbing: virtual sink → DSP → hardware sink.
//!
//! Two streams share one data thread, the way PipeWire's own filter-chain module does:
//!
//! - `iem-dspd` is an `Audio/Sink` that applications play into.
//! - `iem-dspd.output` plays the processed audio into the default hardware sink.
//!
//! The sink's callback runs each block through the DSP into an output buffer, then
//! triggers the output stream to send it in the same cycle. Both carry the same `node.link-group`, which tells the
//! session manager never to connect the output back to our own sink, even when that
//! sink is the system default.
//!
//! # Real-time safety
//!
//! All allocation happens at setup. PipeWire gives its data thread real-time priority
//! (through its `client-rt.conf`), so nothing here changes thread priority.

use std::sync::Arc;

use anyhow::Context as _;
use pipewire as pw;
use pw::properties::properties;
use pw::spa;
use pw::spa::buffer::Data;
use pw::spa::param::audio::{AudioFormat, AudioInfoRaw, MAX_CHANNELS};
use pw::spa::pod::{ChoiceValue, Pod, Property, Value};
use pw::spa::utils::{Choice, ChoiceEnum, ChoiceFlags};
use pw::stream::{StreamFlags, StreamRc};
use tracing::{error, info};

use crate::{dsp::DspEngine, state::SharedState};

const SAMPLE_BYTES: usize = std::mem::size_of::<f32>();
const FRAME_BYTES: usize = 2 * SAMPLE_BYTES;

/// Samples processed at a time: 256 frames. Speaker positions update once per piece, so
/// movement stays smooth in larger PipeWire blocks.
const SCRATCH_SAMPLES: usize = 512;

const LINK_GROUP: &str = "iem-dspd";

pub fn run_pipewire_main_loop(state: Arc<SharedState>) -> anyhow::Result<()> {
    pw::init();

    let main_loop = pw::main_loop::MainLoopRc::new(None).context("creating PipeWire loop")?;
    let context = pw::context::ContextRc::new(
        &main_loop,
        Some(properties! { *pw::keys::CONFIG_NAME => "client-rt.conf" }),
    )
    .context("creating PipeWire context")?;
    let core = context.connect_rc(None).context("connecting to PipeWire")?;

    let (fs, latency) = {
        let cfg = state.load();
        (
            cfg.sample_rate,
            format!("{}/{}", cfg.quantum, cfg.sample_rate),
        )
    };

    let capture = StreamRc::new(
        core.clone(),
        "iem-dspd",
        properties! {
            *pw::keys::MEDIA_TYPE       => "Audio",
            *pw::keys::MEDIA_CATEGORY   => "Capture",
            *pw::keys::MEDIA_ROLE       => "DSP",
            *pw::keys::MEDIA_CLASS      => "Audio/Sink",
            *pw::keys::NODE_NAME        => "iem-dspd",
            *pw::keys::NODE_NICK        => "KZ Castor DSP",
            *pw::keys::NODE_DESCRIPTION => "KZ Castor DSP",
            *pw::keys::NODE_VIRTUAL     => "true",
            *pw::keys::NODE_GROUP       => LINK_GROUP,
            *pw::keys::NODE_LINK_GROUP  => LINK_GROUP,
            *pw::keys::NODE_LATENCY     => latency.clone(),
        },
    )
    .context("creating sink stream")?;

    let playback = StreamRc::new(
        core,
        "iem-dspd.output",
        properties! {
            *pw::keys::MEDIA_TYPE       => "Audio",
            *pw::keys::MEDIA_CATEGORY   => "Playback",
            *pw::keys::MEDIA_ROLE       => "DSP",
            *pw::keys::NODE_NAME        => "iem-dspd.output",
            *pw::keys::NODE_DESCRIPTION => "KZ Castor DSP output",
            // Lets the hardware sink suspend while nothing plays into us.
            *pw::keys::NODE_PASSIVE     => "true",
            *pw::keys::NODE_VIRTUAL     => "true",
            *pw::keys::NODE_GROUP       => LINK_GROUP,
            *pw::keys::NODE_LINK_GROUP  => LINK_GROUP,
            *pw::keys::NODE_LATENCY     => latency,
        },
    )
    .context("creating output stream")?;

    // `process` runs on PipeWire's data thread. It uses `output` by reference only and
    // never touches its non-atomic reference count.
    let output = playback.clone();
    let mut engine = DspEngine::new(state);
    let mut scratch = [0.0f32; SCRATCH_SAMPLES];
    let _capture_listener = capture
        .add_local_listener_with_user_data(())
        .state_changed(|_, _, old, new| info!("sink stream: {old:?} → {new:?}"))
        .process(move |capture, _| {
            // Dropping a buffer hands it back to its stream.
            while let Some(mut src) = capture.dequeue_buffer() {
                if let Some(mut dst) = output.dequeue_buffer() {
                    process_buffer(&mut engine, &mut scratch, src.datas_mut(), dst.datas_mut());
                }
            }
            // Every cycle, even without audio: the graph waits for the output node. This
            // fails only while that node is still being set up.
            let _ = output.trigger_process();
        })
        .register()
        .context("registering sink listener")?;

    let buffers = output_buffers()?;
    let _playback_listener = playback
        .add_local_listener_with_user_data(())
        .state_changed(|_, _, old, new| info!("output stream: {old:?} → {new:?}"))
        .param_changed(move |playback, _, id, param| {
            // Buffers are negotiated once the format is known.
            if id == spa::param::ParamType::Format.as_raw() && param.is_some() {
                let params =
                    Pod::from_bytes(&buffers).map(|pod| playback.update_params(&mut [pod]));
                if !matches!(params, Some(Ok(()))) {
                    error!("Could not request output buffers: {params:?}");
                }
            }
        })
        .register()
        .context("registering output listener")?;

    let format = stereo_f32_format(fs)?;
    let flags = StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS | StreamFlags::RT_PROCESS;
    capture
        .connect(
            spa::utils::Direction::Input,
            None,
            flags,
            &mut [Pod::from_bytes(&format).context("building format")?],
        )
        .context("connecting sink stream")?;
    playback
        .connect(
            spa::utils::Direction::Output,
            None,
            flags | StreamFlags::TRIGGER,
            &mut [Pod::from_bytes(&format).context("building format")?],
        )
        .context("connecting output stream")?;

    info!("Virtual sink registered. PipeWire main loop running.");
    main_loop.run();
    Ok(())
}

/// Process one buffer. An unusable input produces an empty output.
fn process_buffer(
    engine: &mut DspEngine,
    scratch: &mut [f32; SCRATCH_SAMPLES],
    src: &mut [Data],
    dst: &mut [Data],
) {
    // Interleaved audio uses exactly one data block.
    let ([src], [dst]) = (src, dst) else { return };
    if dst.as_raw().chunk.is_null() {
        return;
    }
    let written = match (filled_bytes(src), dst.data()) {
        (Some(src), Some(dst)) => process_bytes(engine, scratch, src, dst),
        _ => 0,
    };
    let chunk = dst.chunk_mut();
    *chunk.offset_mut() = 0;
    *chunk.stride_mut() = FRAME_BYTES as i32;
    *chunk.size_mut() = written as u32;
}

/// The part of a buffer PipeWire says holds audio, checked against the real mapping.
fn filled_bytes(data: &mut Data) -> Option<&[u8]> {
    if data.as_raw().chunk.is_null() {
        return None;
    }
    let (offset, size) = (data.chunk().offset() as usize, data.chunk().size() as usize);
    let bytes = data.data()?.get(offset..)?;
    Some(&bytes[..size.min(bytes.len())])
}

/// Run `src` (interleaved stereo `f32`, native endian) through the engine into `dst`.
/// Returns the bytes written: whole frames that fit in both.
fn process_bytes(
    engine: &mut DspEngine,
    scratch: &mut [f32; SCRATCH_SAMPLES],
    src: &[u8],
    dst: &mut [u8],
) -> usize {
    let len = src.len().min(dst.len()) / FRAME_BYTES * FRAME_BYTES;
    let block = SCRATCH_SAMPLES * SAMPLE_BYTES;
    for (src, dst) in src[..len].chunks(block).zip(dst[..len].chunks_mut(block)) {
        let samples = &mut scratch[..src.len() / SAMPLE_BYTES];
        // Converting through bytes needs no `unsafe` and no alignment guarantee.
        for (sample, b) in samples.iter_mut().zip(src.as_chunks().0) {
            *sample = f32::from_ne_bytes(*b);
        }
        engine.process_block(samples);
        for (sample, b) in samples.iter().zip(dst.as_chunks_mut().0) {
            *b = sample.to_ne_bytes();
        }
    }
    len
}

/// Serialized stream format: 32-bit float, front left + front right.
fn stereo_f32_format(rate: u32) -> anyhow::Result<Vec<u8>> {
    let mut position = [0; MAX_CHANNELS];
    position[0] = spa::sys::SPA_AUDIO_CHANNEL_FL;
    position[1] = spa::sys::SPA_AUDIO_CHANNEL_FR;

    let mut info = AudioInfoRaw::new();
    info.set_format(if cfg!(target_endian = "little") {
        AudioFormat::F32LE
    } else {
        AudioFormat::F32BE
    });
    info.set_rate(rate);
    info.set_channels(2);
    info.set_position(position);

    serialize(spa::pod::Object {
        type_: spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
        id: spa::param::ParamType::EnumFormat.as_raw(),
        properties: info.into(),
    })
}

/// Serialized buffer request for the output stream. PipeWire returns an output buffer
/// only after the sink callback has filled the next one. With the single buffer it
/// picks by default, every second block would be dropped.
fn output_buffers() -> anyhow::Result<Vec<u8>> {
    let count = Choice(
        ChoiceFlags::empty(),
        ChoiceEnum::Range {
            default: 4,
            min: 2,
            max: 8,
        },
    );
    serialize(spa::pod::Object {
        type_: spa::utils::SpaTypes::ObjectParamBuffers.as_raw(),
        id: spa::param::ParamType::Buffers.as_raw(),
        properties: vec![Property::new(
            spa::sys::SPA_PARAM_BUFFERS_buffers,
            Value::Choice(ChoiceValue::Int(count)),
        )],
    })
}

fn serialize(object: spa::pod::Object) -> anyhow::Result<Vec<u8>> {
    let (cursor, _) = spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &Value::Object(object),
    )
    .context("serializing stream parameters")?;
    Ok(cursor.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use iem_common::DspConfig;

    fn to_bytes(samples: &[f32]) -> Vec<u8> {
        samples.iter().flat_map(|s| s.to_ne_bytes()).collect()
    }

    fn run(src: &[u8], dst_len: usize) -> (usize, Vec<u8>) {
        let state = Arc::new(SharedState::new(DspConfig::default()));
        let mut dst = vec![0xAA; dst_len];
        let n = process_bytes(
            &mut DspEngine::new(state),
            &mut [0.0; SCRATCH_SAMPLES],
            src,
            &mut dst,
        );
        (n, dst)
    }

    #[test]
    fn only_whole_frames_that_fit_are_written() {
        let src = to_bytes(&[0.5; 64]);
        for (src_len, dst_len, want) in [
            (0, 256, 0),
            (7, 256, 0),
            (8, 256, 8),
            (15, 256, 8),
            (256, 256, 256),
            (256, 100, 96),
            (256, 0, 0),
        ] {
            let (n, dst) = run(&src[..src_len], dst_len);
            assert_eq!(n, want, "src {src_len} dst {dst_len}");
            assert!(dst[n..].iter().all(|&b| b == 0xAA), "wrote past the end");
        }
    }

    #[test]
    fn blocks_larger_than_the_scratch_buffer_are_fully_processed() {
        let input: Vec<f32> = (0..3 * SCRATCH_SAMPLES)
            .map(|i| (i as f32 * 0.01).sin())
            .collect();
        // Unaligned on purpose.
        let mut src = vec![0u8];
        src.extend(to_bytes(&input));
        let (n, dst) = run(&src[1..], input.len() * SAMPLE_BYTES);
        assert_eq!(n, input.len() * SAMPLE_BYTES);

        let mut expected = input;
        let state = Arc::new(SharedState::new(DspConfig::default()));
        let mut engine = DspEngine::new(state);
        for block in expected.chunks_mut(SCRATCH_SAMPLES) {
            engine.process_block(block);
        }
        assert_eq!(dst, to_bytes(&expected));
    }

    #[test]
    fn stream_parameters_are_valid_pods() {
        assert!(Pod::from_bytes(&output_buffers().unwrap()).is_some());
        assert!(Pod::from_bytes(&stereo_f32_format(48_000).unwrap()).is_some());
    }
}
