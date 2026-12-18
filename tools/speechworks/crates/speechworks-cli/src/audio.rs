//! Audio files to 16 kHz mono.
use std::fs::File;
use std::path::Path;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

/// Decode an audio file (WAV, FLAC, MP3, Ogg Vorbis, AAC in MP4/M4A, WebM/MKV), mix it to mono and resample
/// it to 16 kHz.
pub fn read(path: &Path) -> Result<Vec<f32>, String> {
    let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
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
        .map_err(|e| {
            format!(
                "{}: not an audio file this build reads (wav, flac, mp3, ogg, m4a, webm): {e}",
                path.display()
            )
        })?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or("the file has no audio track")?;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or("the audio track has no codec parameters")?;
    let mut decoder = symphonia::default::get_codecs()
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
    let mut resampler = speechworks::audio::Resampler::new(rate as usize)
        .map_err(|e| format!("{e} ({rate} Hz)"))?;
    let mut out = resampler.push(&samples).map_err(str::to_string)?;
    out.extend(resampler.finish());
    Ok(out)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A 16-bit PCM WAV file's bytes.
    pub fn wav(rate: u32, channels: u16, samples: &[i16]) -> Vec<u8> {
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

    fn scratch(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("speechworks-cli-{}-{name}", std::process::id()));
        std::fs::write(&p, bytes).unwrap();
        p
    }

    #[test]
    fn stereo_wav_mixes_to_mono_and_resamples_to_16k() {
        // left at half scale, right silent: the mix is a quarter
        let samples: Vec<i16> = (0..44_100).flat_map(|_| [16_384, 0]).collect();
        let p = scratch("stereo.wav", &wav(44_100, 2, &samples));
        let pcm = read(&p).unwrap();
        std::fs::remove_file(p).unwrap();
        assert!((pcm.len() as i64 - 16_000).abs() <= 2, "{}", pcm.len());
        assert!((pcm[8000] - 0.25).abs() < 1e-2);
    }

    #[test]
    fn rejects_what_is_not_audio() {
        let p = scratch("junk.wav", b"not audio at all");
        assert!(read(&p).unwrap_err().contains("not an audio file"));
        std::fs::remove_file(p).unwrap();
        assert!(read(Path::new("/no/such/file.wav")).is_err());
    }
}
