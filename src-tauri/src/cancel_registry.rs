use std::collections::HashMap;
use std::sync::Mutex;

use tokio_util::sync::CancellationToken;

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

    pub fn promote_acquire(&self, job_id: &str) {
        let mut jobs = self.inner.lock().unwrap();
        if let Some(token) = jobs.remove(&format!("{job_id}:acquire")) {
            jobs.insert(format!("{job_id}:transcribe"), token);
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

    /// Cancel a job and both its named stages (`<job_id>:acquire`, `<job_id>:transcribe`).
    /// This is what `cancel_queue_job` should call so that two-stage items are fully stopped.
    pub fn cancel_job_and_stages(&self, job_id: &str) {
        let g = self.inner.lock().unwrap();
        for suffix in &["", ":acquire", ":transcribe"] {
            let key = format!("{job_id}{suffix}");
            if let Some(t) = g.get(key.as_str()) {
                t.cancel();
            }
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
        let brief = reg.register_job("j1:brief");
        reg.cancel_job_and_stages("j1");
        assert!(brief.is_cancelled());
    }

    #[test]
    fn browser_stage_start_preserves_cancellation_and_can_restart_after_release() {
        let reg = JobCancelRegistry::default();
        let acquire = reg.register_job("j1:acquire");
        reg.promote_acquire("j1");
        reg.cancel_job_and_stages("j1");
        reg.ensure_browser_stage("j1");
        assert!(acquire.is_cancelled());
        assert!(reg.token_for("j1:transcribe").unwrap().is_cancelled());

        reg.finish_job("j1:transcribe");
        reg.ensure_browser_stage("j1");
        assert!(!reg.token_for("j1:transcribe").unwrap().is_cancelled());
    }
}
