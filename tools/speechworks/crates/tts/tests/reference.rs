//! Kokoro against PyTorch: the same phonemes and voice through hexgrad/kokoro with the vocoder's
//! noise replaced by a fixed pattern (`scripts/kokoro_reference.py`), compared stage by stage. Needs the pinned
//! model and a reference file in $SPEECHWORKS_TTS_FIXTURES, so it is ignored by default.

use std::path::PathBuf;

use speechworks_tts::kokoro::{Kokoro, Noise, Voice, phoneme_id};

fn fixtures() -> PathBuf {
    PathBuf::from(std::env::var("SPEECHWORKS_TTS_FIXTURES").expect("set SPEECHWORKS_TTS_FIXTURES"))
}

fn read(st: &safetensors::SafeTensors, name: &str) -> Vec<f32> {
    st.tensor(name)
        .unwrap()
        .data()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect()
}

#[test]
#[ignore = "needs the pinned Kokoro model and reference outputs"]
fn matches_pytorch() {
    let dir = fixtures();
    let model = pollster::block_on(Kokoro::from_pth(
        &std::fs::read(dir.join("kokoro-v1_0.pth")).unwrap(),
        jw_device::Choice::Cpu,
    ))
    .unwrap();
    let voice = Voice::from_pt(&std::fs::read(dir.join("af_heart.pt")).unwrap()).unwrap();
    let bytes = std::fs::read(dir.join("reference.safetensors")).unwrap();
    let st = safetensors::SafeTensors::deserialize(&bytes).unwrap();
    let phonemes = std::fs::read_to_string(dir.join("reference.txt")).unwrap();
    let phonemes = phonemes.trim_end_matches('\n');
    let ids: Vec<i64> = phonemes.chars().filter_map(phoneme_id).collect();
    let style = voice.style(phonemes.chars().count());
    let want_style = read(&st, "ref_s");
    assert_eq!(style.to_vec(), want_style);
    let t = std::time::Instant::now();
    let out =
        pollster::block_on(model.synthesize(&ids, style, 1.0, &mut Noise::pattern())).unwrap();
    eprintln!(
        "synthesised {} samples in {:?}",
        out.audio.len(),
        t.elapsed()
    );
    let want_dur: Vec<usize> = read(&st, "dur").iter().map(|&d| d as usize).collect();
    assert_eq!(out.durations, want_dur);
    let want = read(&st, "audio");
    assert_eq!(out.audio.len(), want.len());
    let err = out
        .audio
        .iter()
        .zip(&want)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f32>();
    let energy = want.iter().map(|b| b * b).sum::<f32>();
    let snr = 10.0 * (energy / err).log10();
    eprintln!("signal to error: {snr:.1} dB");
    // The source's near-silent spectral bins carry arbitrary phases (FFT rounding), which keeps
    // this from being exact (27 to 33 dB on real sentences); a port bug costs far more.
    assert!(snr > 25.0, "audio differs from PyTorch: {snr:.1} dB");
}
