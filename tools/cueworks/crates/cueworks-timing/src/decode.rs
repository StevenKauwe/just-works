//! Audio files to mono samples at the analysis rate.

use std::io::Cursor;

use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::codecs::registry::CodecRegistry;
use symphonia::core::common::Tier;
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

use crate::RATE;

/// Decoded audio: every channel mixed down to one.
#[derive(Clone, Debug)]
pub struct Decoded {
    pub rate: u32,
    pub samples: Vec<f32>,
}

/// Decode a whole audio file held in memory: AAC or Opus in MP4/M4A, MP3, WAV, FLAC, Ogg (Vorbis, Opus) or WebM.
/// `extension` (like "m4a") helps pick the container; the bytes decide in the end.
pub fn decode(bytes: Vec<u8>, extension: Option<&str>) -> Result<Decoded, String> {
    let mss = MediaSourceStream::new(Box::new(Cursor::new(bytes)), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = extension {
        hint.with_extension(ext);
    }
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| {
            format!("not an audio file this build reads (m4a, mp3, wav, flac, ogg, webm): {e}")
        })?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or("the file has no audio track")?;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or("the audio track has no codec parameters")?;
    let mut codecs = CodecRegistry::new();
    symphonia::default::register_enabled_codecs(&mut codecs);
    // at the fallback tier, so a first-party Symphonia Opus decoder takes over once there is one
    codecs.register_audio_decoder_at_tier::<symphonia_opus::OpusDecoder>(Tier::Fallback);
    let mut decoder = codecs
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(|e| format!("no decoder for this audio: {e}"))?;
    let track_id = track.id;

    let mut rate = 0;
    let mut samples = Vec::new();
    let mut frame = Vec::new();
    loop {
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(format!("reading the audio: {e}")),
        };
        if packet.track_id != track_id {
            continue;
        }
        let buf = match decoder.decode(&packet) {
            Ok(b) => b,
            // A damaged packet is skipped, as players do.
            Err(Error::DecodeError(_)) => continue,
            Err(e) => return Err(format!("decoding the audio: {e}")),
        };
        rate = buf.spec().rate();
        let channels = buf.spec().channels().count().max(1);
        frame.resize(buf.samples_interleaved(), 0.0f32);
        buf.copy_to_slice_interleaved(&mut frame);
        samples.extend(
            frame
                .chunks_exact(channels)
                .map(|c| c.iter().sum::<f32>() / channels as f32),
        );
    }
    if rate == 0 {
        return Err("the audio decoded to nothing".into());
    }
    Ok(Decoded { rate, samples })
}

/// Resample to [`RATE`] with speechworks' windowed-sinc resampler.
pub fn to_analysis_rate(audio: &Decoded) -> Result<Vec<f32>, String> {
    if audio.rate == RATE {
        return Ok(audio.samples.clone());
    }
    let mut r = speechworks::audio::Resampler::new(audio.rate as usize)
        .map_err(|e| format!("{e} ({} Hz)", audio.rate))?;
    let mut out = r.push(&audio.samples).map_err(str::to_string)?;
    out.extend(r.finish());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 16-bit PCM WAV in memory.
    fn wav(rate: u32, channels: u16, samples: &[i16]) -> Vec<u8> {
        let data = (samples.len() * 2) as u32;
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&channels.to_le_bytes());
        b.extend_from_slice(&rate.to_le_bytes());
        b.extend_from_slice(&(rate * u32::from(channels) * 2).to_le_bytes());
        b.extend_from_slice(&(channels * 2).to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&data.to_le_bytes());
        for s in samples {
            b.extend_from_slice(&s.to_le_bytes());
        }
        b
    }

    #[test]
    fn stereo_wav_mixes_to_mono_and_resamples() {
        // left at +half scale, right silent: the mix is a quarter
        let samples: Vec<i16> = (0..44_100).flat_map(|_| [16_384, 0]).collect();
        let d = decode(wav(44_100, 2, &samples), Some("wav")).expect("decodes");
        assert_eq!(d.rate, 44_100);
        assert_eq!(d.samples.len(), 44_100);
        assert!((d.samples[1000] - 0.25).abs() < 1e-3);
        let r = to_analysis_rate(&d).expect("resamples");
        assert!((r.len() as i64 - 16_000).abs() <= 2, "{}", r.len());
        assert!((r[8000] - 0.25).abs() < 1e-2);
    }

    #[test]
    fn rejects_what_is_not_audio() {
        assert!(decode(b"not audio at all".to_vec(), None).is_err());
    }
}
