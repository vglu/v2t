use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use tokio_util::sync::CancellationToken;

const SEPARATION: &str = ":speakers";

#[derive(Default)]
pub struct JobCancelRegistry {
    inner: Mutex<HashMap<String, CancellationToken>>,
}

impl JobCancelRegistry {
    pub fn register_job(&self, job_id: &str) -> CancellationToken {
        let t = CancellationToken::new();
        self.inner
            .lock()
            .unwrap()
            .insert(job_id.to_string(), t.clone());
        t
    }

    pub fn finish_job(&self, job_id: &str) {
        self.inner.lock().unwrap().remove(job_id);
    }

    /// Whether any stage, of the window or of the REST API, is being worked on.
    pub fn has_work(&self) -> bool {
        !self.inner.lock().unwrap().is_empty()
    }

    pub fn register_brief_retry(&self, job_id: &str) -> Result<CancellationToken, String> {
        let mut jobs = self.inner.lock().unwrap();
        match jobs.entry(format!("{job_id}:brief")) {
            std::collections::hash_map::Entry::Vacant(slot) => {
                Ok(slot.insert(CancellationToken::new()).clone())
            }
            std::collections::hash_map::Entry::Occupied(_) => {
                Err("Brief generation is already running for this item".to_string())
            }
        }
    }

    /// One separation of speakers at a time (card 156): heavy work does not run beside itself.
    /// `None` while another one runs. It counts as work, so closing the window asks first.
    pub fn register_separation(&self, record_id: &str) -> Option<CancellationToken> {
        let mut jobs = self.inner.lock().unwrap();
        if jobs.keys().any(|key| key.ends_with(SEPARATION)) {
            return None;
        }
        let token = CancellationToken::new();
        jobs.insert(format!("{record_id}{SEPARATION}"), token.clone());
        Some(token)
    }

    pub fn cancel_separation(&self, record_id: &str) -> bool {
        self.cancel_job(&format!("{record_id}{SEPARATION}"))
    }

    pub fn finish_separation(&self, record_id: &str) {
        self.finish_job(&format!("{record_id}{SEPARATION}"));
    }

    /// For an exit that does not close the window first: until the separation has ended its
    /// process, or `limit` has passed. Blocks the thread.
    pub fn wait_for_separation(&self, limit: Duration) {
        let started = std::time::Instant::now();
        while started.elapsed() < limit
            && self.inner.lock().unwrap().keys().any(|key| key.ends_with(SEPARATION))
        {
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Keep the browser job's slot from Acquire to Transcribe. The token is new:
    /// a token lives for one stage, so a Stop of the download does not cancel
    /// the transcription (I11).
    pub fn promote_acquire(&self, job_id: &str) {
        let mut jobs = self.inner.lock().unwrap();
        if jobs.remove(&format!("{job_id}:acquire")).is_some() {
            jobs.insert(format!("{job_id}:transcribe"), CancellationToken::new());
        }
    }

    pub fn ensure_browser_stage(&self, job_id: &str) {
        let mut jobs = self.inner.lock().unwrap();
        jobs.entry(format!("{job_id}:transcribe"))
            .or_insert_with(CancellationToken::new);
    }

    pub fn token_for(&self, job_id: &str) -> Option<CancellationToken> {
        self.inner.lock().unwrap().get(job_id).cloned()
    }

    /// Idempotent: returns true if a token existed for this job.
    pub fn cancel_job(&self, job_id: &str) -> bool {
        let g = self.inner.lock().unwrap();
        if let Some(t) = g.get(job_id) {
            t.cancel();
            true
        } else {
            false
        }
    }

    /// Cancel a job and its named stages, including a standalone Brief retry.
    pub fn cancel_job_and_stages(&self, job_id: &str) {
        let g = self.inner.lock().unwrap();
        for suffix in &["", ":acquire", ":transcribe", ":brief"] {
            let key = format!("{job_id}{suffix}");
            if let Some(t) = g.get(key.as_str()) {
                t.cancel();
            }
        }
    }

    /// Cancel everything and wait until every stage has let go of its slot, so
    /// that its child processes are gone. `false`: some did not within `limit`.
    pub async fn cancel_all_and_wait(&self, limit: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + limit;
        loop {
            // Again on each turn: a stage may register while we wait.
            self.cancel_all();
            if !self.has_work() {
                return true;
            }
            if tokio::time::Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Cancel every active job (e.g. app exit).
    pub fn cancel_all(&self) {
        let g = self.inner.lock().unwrap();
        for t in g.values() {
            t.cancel();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Card 97: closing the window asks only while something is being worked on.
    #[test]
    fn closing_asks_only_while_work_goes_on() {
        let reg = JobCancelRegistry::default();
        assert!(!reg.has_work());
        reg.register_job("j1:acquire");
        assert!(reg.has_work());
        reg.finish_job("j1:acquire");
        assert!(!reg.has_work());
        reg.register_brief_retry("j1").unwrap();
        assert!(reg.has_work());
    }

    /// Card 156: one separation at a time; it is work the window asks about, and Stop reaches it.
    #[test]
    fn one_separation_at_a_time_and_it_can_be_stopped() {
        let reg = JobCancelRegistry::default();
        let token = reg.register_separation("r1").expect("the place is free");
        assert!(reg.has_work());
        assert!(reg.register_separation("r2").is_none());
        assert!(!reg.cancel_separation("r2"));
        assert!(reg.cancel_separation("r1"));
        assert!(token.is_cancelled());
        reg.finish_separation("r1");
        assert!(!reg.has_work());
        assert!(reg.register_separation("r2").is_some());
    }

    /// Card 97: closing waits for the stages to end, not only asks them to.
    #[tokio::test(start_paused = true)]
    async fn closing_waits_until_the_cancelled_stages_are_gone() {
        let reg = std::sync::Arc::new(JobCancelRegistry::default());
        let token = reg.register_job("j1:acquire");
        let stage = {
            let reg = reg.clone();
            tokio::spawn(async move {
                token.cancelled().await;
                tokio::time::sleep(Duration::from_secs(1)).await;
                reg.finish_job("j1:acquire");
            })
        };
        assert!(reg.cancel_all_and_wait(Duration::from_secs(3)).await);
        assert!(!reg.has_work());
        stage.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn closing_does_not_wait_for_ever_on_a_stuck_stage() {
        let reg = JobCancelRegistry::default();
        let token = reg.register_job("stuck");
        let before = tokio::time::Instant::now();
        assert!(!reg.cancel_all_and_wait(Duration::from_secs(3)).await);
        assert!(before.elapsed() >= Duration::from_secs(3));
        assert!(before.elapsed() < Duration::from_secs(4));
        assert!(token.is_cancelled());
    }

    #[test]
    fn cancel_marks_token() {
        let reg = JobCancelRegistry::default();
        let t = reg.register_job("j1");
        assert!(reg.cancel_job("j1"));
        assert!(t.is_cancelled());
    }

    #[test]
    fn cancel_all_marks_all() {
        let reg = JobCancelRegistry::default();
        let a = reg.register_job("a");
        let b = reg.register_job("b");
        reg.cancel_all();
        assert!(a.is_cancelled());
        assert!(b.is_cancelled());
    }

    #[test]
    fn card47_queue_stop_cancels_the_brief_retry_stage() {
        let reg = JobCancelRegistry::default();
        let brief = reg.register_brief_retry("j1").unwrap();
        assert!(reg.register_brief_retry("j1").is_err());
        reg.cancel_job_and_stages("j1");
        assert!(brief.is_cancelled());
        reg.finish_job("j1:brief");
        assert!(!reg.register_brief_retry("j1").unwrap().is_cancelled());
    }

    /// Card 60: Stop downloads cancels `:acquire`, but the download still
    /// succeeds. Its transcription must not start already cancelled.
    #[test]
    fn a_cancelled_acquire_does_not_cancel_the_browser_transcription() {
        let reg = JobCancelRegistry::default();
        reg.register_job("j1:acquire");
        reg.cancel_job("j1:acquire");
        reg.promote_acquire("j1");
        reg.ensure_browser_stage("j1");
        assert!(!reg.token_for("j1:transcribe").unwrap().is_cancelled());
        assert!(reg.token_for("j1:acquire").is_none());
    }

    #[test]
    fn browser_stage_start_preserves_cancellation_and_can_restart_after_release() {
        let reg = JobCancelRegistry::default();
        reg.register_job("j1:acquire");
        reg.promote_acquire("j1");
        reg.cancel_job_and_stages("j1");
        reg.ensure_browser_stage("j1");
        assert!(reg.token_for("j1:transcribe").unwrap().is_cancelled());

        reg.finish_job("j1:transcribe");
        reg.ensure_browser_stage("j1");
        assert!(!reg.token_for("j1:transcribe").unwrap().is_cancelled());
    }
}
