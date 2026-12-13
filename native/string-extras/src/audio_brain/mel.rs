//! Decode local audio files with Symphonia, resample to 16 kHz mono, and compute
//! 96-band log-mel spectrogram patches `[N, 128, 96]` matching Essentia's Discogs-EffNet input.

use realfft::RealFftPlanner;
use std::{f32::consts::PI, fs::File, path::Path, sync::OnceLock};
use symphonia::core::{
    codecs::{audio::AudioDecoderOptions, registry::CodecRegistry},
    common::Tier,
    errors::Error as SymphoniaError,
    formats::{FormatOptions, TrackType, probe::Hint},
    io::MediaSourceStream,
    meta::MetadataOptions,
};

pub const SAMPLE_RATE: u32 = 16_000;
pub const N_FFT: usize = 512;
pub const HOP: usize = 256;
pub const N_MELS: usize = 96;
pub const PATCH_FRAMES: usize = 128;
/// Cap patches per song so CPU analysis finishes in ~1 s while covering verse, chorus, and bridge.
pub const MAX_PATCHES: usize = 12;
/// Decode at most 180 seconds of mono 16 kHz audio to bound memory on hour-long mixes.
const MAX_MONO_SAMPLES: usize = (SAMPLE_RATE as usize) * 180;

fn codecs() -> &'static CodecRegistry {
    static REG: OnceLock<CodecRegistry> = OnceLock::new();
    REG.get_or_init(|| {
        let mut reg = CodecRegistry::new();
        symphonia::default::register_enabled_codecs(&mut reg);
        reg.register_audio_decoder_at_tier::<symphonia_opus::OpusDecoder>(Tier::Fallback);
        reg
    })
}

/// Decode an audio file to 16 kHz mono float samples (`-1.0..=1.0`).
pub fn decode_mono_16k(path: &Path) -> Result<Vec<f32>, String> {
    let file = File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| format!("probe failed: {e}"))?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or_else(|| "no default audio track".to_string())?;
    let track_id = track.id;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or_else(|| "missing audio codec parameters".to_string())?
        .clone();
    let src_rate = params.sample_rate.unwrap_or(44_100);
    let mut decoder = codecs()
        .make_audio_decoder(&params, &AudioDecoderOptions::default().gapless(true))
        .map_err(|e| format!("decoder init failed: {e}"))?;

    let mut mono_raw: Vec<f32> = Vec::new();
    let mut interleaved: Vec<f32> = Vec::new();
    let max_raw =
        ((MAX_MONO_SAMPLES as f64) * (src_rate as f64 / SAMPLE_RATE as f64)).ceil() as usize;

    while mono_raw.len() < max_raw {
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            Err(SymphoniaError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(_) => break,
        };
        if packet.track_id != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(_) => break,
        };
        let frames = decoded.frames();
        let channels = decoded.spec().channels().count();
        if frames == 0 || channels == 0 {
            continue;
        }
        decoded.copy_to_vec_interleaved::<f32>(&mut interleaved);
        let inv = 1.0 / channels as f32;
        mono_raw.reserve(frames);
        for chunk in interleaved.chunks_exact(channels) {
            let sum: f32 = chunk.iter().sum();
            mono_raw.push(sum * inv);
        }
    }

    if mono_raw.len() < 1024 {
        return Err("audio too short to analyze".into());
    }
    Ok(resample_linear(&mono_raw, src_rate, SAMPLE_RATE))
}

/// Fast anti-aliased linear resampling to 16 kHz (box-filtered when downsampling >= 2x).
pub fn resample_linear(samples: &[f32], from_sr: u32, to_sr: u32) -> Vec<f32> {
    if from_sr == to_sr || from_sr == 0 || samples.is_empty() {
        return samples.to_vec();
    }
    let ratio = from_sr as f64 / to_sr as f64;
    let out_len = ((samples.len() as f64) / ratio).floor() as usize;
    let mut out = Vec::with_capacity(out_len);
    let radius = if ratio > 1.5 {
        (ratio * 0.5).ceil() as usize
    } else {
        0
    };
    for i in 0..out_len {
        let pos = i as f64 * ratio;
        if radius > 0 {
            let center = pos.round() as usize;
            let start = center.saturating_sub(radius);
            let end = (center + radius + 1).min(samples.len());
            let sum: f32 = samples[start..end].iter().sum();
            out.push(sum / (end - start).max(1) as f32);
        } else {
            let idx = (pos as usize).min(samples.len() - 1);
            let next = (idx + 1).min(samples.len() - 1);
            let frac = (pos - idx as f64) as f32;
            out.push(samples[idx] * (1.0 - frac) + samples[next] * frac);
        }
    }
    out
}

/// Compute Essentia-compatible log-mel spectrogram patches `[n_patches, 128, 96]` flattened as `Vec<f32>`.
pub fn mel_patches(samples_16k: &[f32]) -> Result<(usize, Vec<f32>), String> {
    if samples_16k.len() < N_FFT {
        return Err("audio shorter than one FFT frame".into());
    }
    let n_bins = N_FFT / 2 + 1;
    let hann: Vec<f32> = (0..N_FFT)
        .map(|i| 0.5 * (1.0 - (2.0 * PI * i as f32 / N_FFT as f32).cos()))
        .collect();
    let filterbank = slaney_mel_filterbank(SAMPLE_RATE as f32, N_FFT, N_MELS);

    let mut planner = RealFftPlanner::<f32>::new();
    let r2c = planner.plan_fft_forward(N_FFT);
    let mut input = vec![0.0_f32; N_FFT];
    let mut spectrum = r2c.make_output_vec();
    let mut scratch = r2c.make_scratch_vec();

    let n_frames = (samples_16k.len() - N_FFT) / HOP + 1;
    let mut power = vec![0.0_f32; n_bins];
    // Only transform frames the model consumes. A short final input stays zero padded.
    let patch_elems = PATCH_FRAMES * N_MELS;
    let max_start = n_frames.saturating_sub(PATCH_FRAMES);
    let count = (n_frames / PATCH_FRAMES).clamp(1, MAX_PATCHES);
    let (lo, hi) = if count >= 3 && max_start > PATCH_FRAMES * 2 {
        (max_start / 10, max_start - max_start / 10)
    } else {
        (0, max_start)
    };
    let mut out = vec![0.0_f32; count * patch_elems];
    for (k, patch) in out.chunks_exact_mut(patch_elems).enumerate() {
        let start_frame = if count == 1 {
            (lo + hi) / 2
        } else {
            lo + (hi - lo) * k / (count - 1)
        };
        for (j, row) in patch.chunks_exact_mut(N_MELS).take(n_frames).enumerate() {
            let start = (start_frame + j) * HOP;
            for i in 0..N_FFT {
                input[i] = samples_16k[start + i] * hann[i];
            }
            r2c.process_with_scratch(&mut input, &mut spectrum, &mut scratch)
                .map_err(|e| format!("FFT error: {e}"))?;
            for (b, c) in spectrum.iter().enumerate() {
                power[b] = c.re * c.re + c.im * c.im;
            }
            for (m, weights) in filterbank.iter().enumerate() {
                let mut energy = 0.0_f32;
                for &(bin, w) in weights {
                    energy += power[bin] * w;
                }
                // Essentia TensorflowInputMusiCNN compression: ln(10000 * mel + 1)
                row[m] = (10_000.0 * energy + 1.0).ln();
            }
        }
    }
    Ok((count, out))
}

fn hz_to_mel_slaney(hz: f32) -> f32 {
    const F_SP: f32 = 200.0 / 3.0;
    const MIN_LOG_HZ: f32 = 1000.0;
    const MIN_LOG_MEL: f32 = MIN_LOG_HZ / F_SP;
    let logstep = (6.4_f32).ln() / 27.0;
    if hz >= MIN_LOG_HZ {
        MIN_LOG_MEL + (hz / MIN_LOG_HZ).ln() / logstep
    } else {
        hz / F_SP
    }
}

fn mel_to_hz_slaney(mel: f32) -> f32 {
    const F_SP: f32 = 200.0 / 3.0;
    const MIN_LOG_HZ: f32 = 1000.0;
    const MIN_LOG_MEL: f32 = MIN_LOG_HZ / F_SP;
    let logstep = (6.4_f32).ln() / 27.0;
    if mel >= MIN_LOG_MEL {
        MIN_LOG_HZ * (logstep * (mel - MIN_LOG_MEL)).exp()
    } else {
        mel * F_SP
    }
}

/// Sparse Slaney-normalized triangular mel filterbank matching librosa / Essentia.
fn slaney_mel_filterbank(sr: f32, n_fft: usize, n_mels: usize) -> Vec<Vec<(usize, f32)>> {
    let n_bins = n_fft / 2 + 1;
    let mel_min = hz_to_mel_slaney(0.0);
    let mel_max = hz_to_mel_slaney(sr * 0.5);
    let freqs: Vec<f32> = (0..=n_mels + 1)
        .map(|i| mel_to_hz_slaney(mel_min + (mel_max - mel_min) * i as f32 / (n_mels + 1) as f32))
        .collect();
    let bin_freqs: Vec<f32> = (0..n_bins).map(|b| b as f32 * sr / n_fft as f32).collect();

    let mut bank = Vec::with_capacity(n_mels);
    for m in 0..n_mels {
        let f_left = freqs[m];
        let f_center = freqs[m + 1];
        let f_right = freqs[m + 2];
        let enorm = 2.0 / (f_right - f_left).max(1e-6);
        let mut weights = Vec::new();
        for (b, &bf) in bin_freqs.iter().enumerate() {
            let w = if bf >= f_left && bf <= f_center {
                (bf - f_left) / (f_center - f_left).max(1e-6)
            } else if bf > f_center && bf <= f_right {
                (f_right - bf) / (f_right - f_center).max(1e-6)
            } else {
                0.0
            };
            if w > 0.0 {
                weights.push((b, w * enorm));
            }
        }
        bank.push(weights);
    }
    bank
}

#[cfg(test)]
mod sampling_tests {
    use super::*;

    #[test]
    fn centers_single_patch_and_pads_short_audio() {
        let samples: Vec<_> = (0..N_FFT + (PATCH_FRAMES + 9) * HOP)
            .map(|i| ((i as f32) * 0.0123).sin())
            .collect();
        let (n, centered) = mel_patches(&samples).unwrap();
        assert_eq!(n, 1);
        assert_eq!(
            centered,
            mel_patches(&samples[5 * HOP..samples.len() - 5 * HOP])
                .unwrap()
                .1
        );
        let (_, short) = mel_patches(&samples[..N_FFT]).unwrap();
        assert!(short[..N_MELS].iter().any(|&v| v > 0.));
        assert!(short[N_MELS..].iter().all(|&v| v == 0.));
    }
}
