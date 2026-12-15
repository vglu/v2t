//! The measurement behind card 170, not a test: it runs the app's own chain (whisper JSON, cues,
//! words, the guard of card 153, optionally the snap, `assign_speakers`) on files named by the
//! environment and prints what it finds. Ignored; run with
//! `V2T_MEASURE_JSON=<whisper -ojf json> V2T_MEASURE_WAV=<normalized wav> [V2T_MEASURE_TRUTH=<json>]
//!  [V2T_SNAP=1] cargo test measure_phrase_times -- --ignored --nocapture`.
//! The truth file is a list of `{spk, text, start, end}` (seconds) of what was said.

use crate::phrase_snap::snap;
use crate::phrase_times::guard;
use crate::speakers::{assign_speakers, Heard, Turn};
use crate::speech_edges::SpeechMap;
use crate::transcript_cleanup::{RecordCue, RecordCues};
use crate::whisper_local::parse_whisper_json;

#[derive(serde::Deserialize)]
struct Said {
    spk: String,
    text: String,
    start: f64,
    end: f64,
}

fn spelled(word: &str) -> String {
    word.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// For each recognized word, the index of the script word it is, by the longest common run.
fn align(heard: &[String], script: &[String]) -> Vec<Option<usize>> {
    let (n, m) = (heard.len(), script.len());
    let mut table = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            table[i][j] = if heard[i] == script[j] {
                table[i + 1][j + 1] + 1
            } else {
                table[i + 1][j].max(table[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = vec![None; n];
    while i < n && j < m {
        if heard[i] == script[j] {
            out[i] = Some(j);
            i += 1;
            j += 1;
        } else if table[i + 1][j] >= table[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

#[tokio::test]
#[ignore]
async fn measure_phrase_times() {
    let var = |name: &str| std::env::var(name).ok();
    let body = std::fs::read_to_string(var("V2T_MEASURE_JSON").unwrap()).unwrap();
    let speech = SpeechMap::from_wav(std::path::Path::new(&var("V2T_MEASURE_WAV").unwrap())).unwrap();
    let snapped = var("V2T_SNAP").as_deref() == Some("1");

    let (transcript, log) = crate::word_log::capture(async { parse_whisper_json(&body, false).unwrap() }).await;
    let mut cues = RecordCues::all_speech(&transcript.segments);
    let collapsed = log.collapsed_for(&cues);
    let mut words = log.words_for(&cues);
    let approx = guard(&mut cues.cues, &collapsed, None);
    for (own, approx) in words.iter_mut().zip(&approx) {
        if *approx {
            own.clear();
        }
    }
    if snapped {
        snap(&mut cues.cues, &mut words, &approx, &speech, var("V2T_VAD").as_deref() != Some("0"), &[]);
    }

    // Where the phrases stand against the sound.
    let (mut leads, mut tails, mut count) = (Vec::new(), Vec::new(), 0);
    let mut previous_end = 0;
    let mut late = Vec::new();
    for cue in &cues.cues {
        let RecordCue::Speech { start_ms, end_ms, .. } = cue else { continue };
        count += 1;
        match speech.first_in(*start_ms, *end_ms) {
            Some(first) => {
                leads.push(first - start_ms);
                tails.push(end_ms - speech.last_in(*start_ms, *end_ms).unwrap_or(*end_ms));
                if speech.is_speech(*start_ms) {
                    let began = speech.run_start(*start_ms, previous_end);
                    late.push(start_ms - began);
                }
            }
            None => {
                leads.push(end_ms - start_ms);
                tails.push(0);
            }
        }
        previous_end = *end_ms;
    }
    if var("V2T_DUMP").is_some() {
        for (index, cue) in cues.cues.iter().enumerate() {
            let RecordCue::Speech { start_ms, end_ms, text, .. } = cue else { continue };
            let w = &words[index];
            println!(
                "DUMP {start_ms}-{end_ms} sp={:?}..{:?} w={:?}..{:?} {}",
                speech.first_in(*start_ms, *end_ms), speech.last_in(*start_ms, *end_ms),
                w.first().map(|x| x.0), w.last().map(|x| x.1), text.chars().take(40).collect::<String>()
            );
        }
    }
    let over = |v: &[u64], ms: u64| v.iter().filter(|x| **x > ms).count();
    let max = |v: &[u64]| v.iter().copied().max().unwrap_or(0);
    println!(
        "MEASURE snap={snapped} phrases={count} lead>200ms={} lead>500ms={} lead>2s={} lead_max={}ms | tail>500ms={} tail_max={}ms | starts_inside_speech_late>300ms={} (of {})",
        over(&leads, 200), over(&leads, 500), over(&leads, 2000), max(&leads),
        over(&tails, 500), max(&tails),
        over(&late, 300), late.len(),
    );

    // Who is heard, with the turns of the script as the separation.
    let Some(truth_path) = var("V2T_MEASURE_TRUTH") else { return };
    let truth: Vec<Said> = serde_json::from_str(&std::fs::read_to_string(truth_path).unwrap()).unwrap();
    let turns: Vec<Turn> = truth
        .iter()
        .map(|t| Turn { start_ms: (t.start * 1000.0) as u64, end_ms: (t.end * 1000.0) as u64, label: t.spk.clone() })
        .collect();
    let mut heard = Vec::new();
    let mut flat: Vec<String> = Vec::new();
    let mut flat_at: Vec<(u64, u64)> = Vec::new();
    for (index, cue) in cues.cues.iter().enumerate() {
        let RecordCue::Speech { start_ms, end_ms, .. } = cue else { continue };
        heard.push(Heard {
            id: index as i64,
            start_ms: Some(*start_ms),
            end_ms: Some(*end_ms),
            words: words[index].iter().map(|w| (w.0, w.1)).collect(),
            splittable: !words[index].is_empty(),
        });
        flat.extend(words[index].iter().map(|w| spelled(&w.2)));
        flat_at.extend(words[index].iter().map(|w| (w.0, w.1)));
    }
    let assignment = assign_speakers(&heard, &turns);
    let mut said: Vec<Option<String>> = Vec::new();
    for (phrase, assigned) in heard.iter().zip(&assignment.phrases) {
        let n = phrase.words.len().max(1);
        for word in 0..n {
            let run = assigned.runs.iter().rev().find(|r| r.0 <= word).unwrap_or(&assigned.runs[0]);
            said.push(run.1.map(|voice| assignment.labels[voice].clone()));
        }
        if phrase.words.is_empty() {
            said.pop();
        }
    }
    let script: Vec<(String, String)> = truth
        .iter()
        .flat_map(|t| t.text.split_whitespace().map(|w| (spelled(w), t.spk.clone())).collect::<Vec<_>>())
        .filter(|(w, _)| !w.is_empty())
        .collect();
    let script_sentence: Vec<usize> = truth
        .iter()
        .enumerate()
        .flat_map(|(i, t)| t.text.split_whitespace().filter(|w| !spelled(w).is_empty()).map(move |_| i))
        .collect();
    let at = align(&flat, &script.iter().map(|s| s.0.clone()).collect::<Vec<_>>());
    let (mut matched, mut right) = (0, 0);
    for (word, place) in at.iter().enumerate() {
        let Some(place) = place else { continue };
        matched += 1;
        if said[word].as_deref() == Some(script[*place].1.as_str()) {
            right += 1;
        } else if var("V2T_DUMP").is_some() {
            let t = &truth[script_sentence[*place]];
            println!("WRONG {:?} {} word#{word} said={:?} truth={} sentence {:.2}-{:.2}", flat_at[word], flat[word], said[word], t.spk, t.start, t.end);
        }
    }
    println!(
        "MEASURE speakers snap={snapped} words={} matched={matched} right={right} share={:.1}%",
        flat.len(),
        100.0 * right as f64 / matched.max(1) as f64
    );
}
