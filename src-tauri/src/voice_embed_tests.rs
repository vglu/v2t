//! Card 158: the features and the vectors. The tests that need no model always run. The golden
//! test needs the real model and runtime and is ignored by default (see its reason).

use super::*;

const FIXTURES: [&str; 7] = ["short", "quiet", "clipped", "en", "ru", "uk", "long"];

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("test-data").join("voice")
}

fn cosine(a: &[f32], b: &[f32]) -> f64 {
    let dot: f64 = a.iter().zip(b).map(|(x, y)| f64::from(*x) * f64::from(*y)).sum();
    let norm = |v: &[f32]| v.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>().sqrt();
    dot / (norm(a) * norm(b))
}

#[test]
fn the_number_of_frames_is_the_one_of_kaldi_with_centred_frames() {
    // One frame each 10 ms, rounded: (n + 80) / 160 of them, the edges mirrored.
    for (samples, frames) in [(400usize, 3usize), (1_600, 10), (16_000, 100), (48_000, 300)] {
        let sound: Vec<i16> = (0..samples).map(|i| ((i * 37) % 2_000) as i16 - 1_000).collect();
        let (n, features) = fbank(&sound).unwrap();
        assert_eq!(n, frames, "{samples} samples");
        assert_eq!(features.len(), frames * 80);
    }
    assert!(fbank(&[]).is_none());
}

#[test]
fn every_bank_has_zero_mean_over_the_sound() {
    let sound: Vec<i16> = (0..32_000).map(|i| (((i as f32) * 0.05).sin() * 8_000.0 + ((i * 7919) % 300) as f32) as i16).collect();
    let (frames, features) = fbank(&sound).unwrap();
    for bank in 0..80 {
        let mean: f64 = features.chunks_exact(80).map(|row| f64::from(row[bank])).sum::<f64>() / frames as f64;
        assert!(mean.abs() < 1e-3, "bank {bank}: mean {mean}");
    }
}

#[test]
fn silence_and_full_scale_noise_give_numbers_not_nan() {
    let (_, silent) = fbank(&vec![0i16; 8_000]).unwrap();
    assert!(silent.iter().all(|v| v.is_finite()));
    let loud: Vec<i16> = (0..8_000).map(|i| if (i / 3) % 2 == 0 { i16::MAX } else { i16::MIN }).collect();
    let (_, clipped) = fbank(&loud).unwrap();
    assert!(clipped.iter().all(|v| v.is_finite()));
}

#[test]
fn a_vector_gets_the_length_one_and_a_bad_one_is_refused() {
    let v = unit_length(vec![3.0, 4.0]).unwrap();
    assert!((v[0] - 0.6).abs() < 1e-6 && (v[1] - 0.8).abs() < 1e-6);
    assert!(unit_length(vec![0.0, 0.0]).is_none());
    assert!(unit_length(vec![f32::NAN, 1.0]).is_none());
    assert!(unit_length(vec![]).is_none());
}

#[test]
fn the_golden_fixtures_are_whole() {
    let golden: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(fixture_dir().join("golden.json")).unwrap()).unwrap();
    for name in FIXTURES {
        let sound = crate::wav16::read(&fixture_dir().join(format!("{name}.wav"))).unwrap();
        assert!(sound.len() >= 400, "{name}");
        let vector = golden["embeddings"][format!("{name}.wav")].as_array().expect(name);
        assert_eq!(vector.len() as u64, golden["dim"].as_u64().unwrap(), "{name}");
    }
    // The set is as varied as the card asks: shorter than a second, a long one, a quiet one.
    let len = |name: &str| crate::wav16::read(&fixture_dir().join(format!("{name}.wav"))).unwrap().len();
    assert!(len("short") < 16_000 && len("long") > 10 * 16_000);
    let peak = |name: &str| crate::wav16::read(&fixture_dir().join(format!("{name}.wav"))).unwrap().iter().map(|s| s.unsigned_abs()).max().unwrap();
    assert!(peak("quiet") < 1_500 && peak("clipped") >= 32_767);
}

/// The golden gate: our fbank and onnxruntime against the vectors that sherpa-onnx itself gave
/// for the same WAV files (`test-data/voice/make_golden.py`). The model (26 MB) and the runtime
/// are not in git: point `V2T_EMBEDDING_MODEL` and `V2T_ONNXRUNTIME` at them, or install the
/// `speakers` component.
#[test]
#[ignore = "needs the real embedding.onnx and onnxruntime: set V2T_EMBEDDING_MODEL and V2T_ONNXRUNTIME or install the speakers component"]
fn golden_embeddings_match_sherpa() {
    let from_env = |key: &str| std::env::var_os(key).map(PathBuf::from);
    let (runtime, model) = match (from_env("V2T_ONNXRUNTIME"), from_env("V2T_EMBEDDING_MODEL")) {
        (Some(runtime), Some(model)) => (runtime, model),
        _ => {
            let files = EmbeddingFiles::installed().expect("no model: set V2T_EMBEDDING_MODEL and V2T_ONNXRUNTIME");
            (files.runtime, files.model)
        }
    };
    let embedder = OrtEmbedder::load(&runtime, &model, 1).expect("the model loads");
    let golden: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(fixture_dir().join("golden.json")).unwrap()).unwrap();
    let mut worst = (1.0f64, "");
    for name in FIXTURES {
        let sound = crate::wav16::read(&fixture_dir().join(format!("{name}.wav"))).unwrap();
        let ours = embedder.embed_sound(&sound).unwrap().expect(name);
        let theirs: Vec<f32> = golden["embeddings"][format!("{name}.wav")]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap() as f32)
            .collect();
        let similarity = cosine(&ours, &theirs);
        println!("{name}: cosine {similarity:.6}");
        if similarity < worst.0 {
            worst = (similarity, name);
        }
    }
    assert!(worst.0 >= 0.9999, "{} differs from sherpa-onnx: cosine {}", worst.1, worst.0);
}

