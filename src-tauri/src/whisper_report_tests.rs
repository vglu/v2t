//! Card 114: the real chain of the application, from a failed accelerated run to what the job
//! says about it. Nothing external is started: neither whisper-cli file exists.

use super::*;

#[derive(Default)]
struct Recorded {
    /// (job, field, requested, effective, reason code)
    reasons: Mutex<Vec<[String; 5]>>,
    messages: Mutex<Vec<String>>,
}

impl crate::progress::ProgressSink for Recorded {
    fn emit(&self, event: JobEvent) {
        match event {
            JobEvent::SettingNotApplied(e) => {
                let text = |v: serde_json::Value| v.as_str().unwrap_or_default().to_string();
                self.reasons.lock().unwrap().push([
                    e.job_id,
                    e.reason.field.to_string(),
                    text(e.reason.requested),
                    text(e.reason.effective),
                    text(serde_json::to_value(e.reason.reason_code).unwrap()),
                ]);
            }
            JobEvent::QueueJobProgress(e) => self.messages.lock().unwrap().push(e.message),
            _ => {}
        }
    }
}

#[tokio::test]
async fn card114_a_failed_accelerated_run_says_so_in_the_state_of_the_job() {
    let dir = tempfile::tempdir().unwrap();
    let gpu = dir.path().join("whisper-cpp-vulkan").join("whisper-cli");
    let cpu = dir.path().join("whisper-cpp-cpu").join("whisper-cli");
    let recorded = Arc::new(Recorded::default());
    let sink: SinkHandle = recorded.clone();
    let mut repeated = false;

    let error = run_whisper_cli_accelerated(
        &Acceleration::new(WhisperAcceleration::Vulkan),
        &gpu,
        &[],
        &CancellationToken::new(),
        &sink,
        "job",
        None,
        || Some(cpu.clone()),
        || repeated = true,
        WHISPER_TIMEOUT,
    )
    .await
    .unwrap_err();

    assert!(error.starts_with("Failed to spawn whisper-cli"), "{error}");
    assert!(repeated);
    assert_eq!(
        *recorded.reasons.lock().unwrap(),
        [[
            "job",
            "whisperAcceleration",
            "vulkan",
            "cpu",
            "accelerationFailed"
        ]
        .map(String::from)]
    );
    // The words the window knows the fall-back by, and that it will be slower.
    let messages = recorded.messages.lock().unwrap();
    assert!(
        messages
            .iter()
            .any(|m| m.contains("falling back to CPU") && m.contains("slower")),
        "{messages:?}"
    );
}
