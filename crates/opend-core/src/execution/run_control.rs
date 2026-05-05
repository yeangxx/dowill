use opend_protocol::RunId;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use thiserror::Error;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunControlState {
    Active,
    PauseRequested,
    Paused,
    ResumeRequested,
    Cancelled,
}

#[derive(Debug, Error)]
pub enum RunControlError {
    #[error("run was cancelled")]
    Cancelled,
}

#[derive(Clone, Debug)]
pub struct RunControlHandle {
    run_id: RunId,
    state: Arc<Mutex<RunControlState>>,
    notify: Arc<Notify>,
}

impl RunControlHandle {
    pub fn new(run_id: RunId) -> Self {
        Self {
            run_id,
            state: Arc::new(Mutex::new(RunControlState::Active)),
            notify: Arc::new(Notify::new()),
        }
    }

    pub fn run_id(&self) -> &RunId {
        &self.run_id
    }

    pub fn state(&self) -> RunControlState {
        *self.state.lock().unwrap()
    }

    pub fn request_pause(&self) {
        let mut state = self.state.lock().unwrap();
        if matches!(
            *state,
            RunControlState::Active | RunControlState::ResumeRequested
        ) {
            *state = RunControlState::PauseRequested;
            self.notify.notify_waiters();
        }
    }

    pub fn request_resume(&self) {
        let mut state = self.state.lock().unwrap();
        if matches!(
            *state,
            RunControlState::Paused | RunControlState::PauseRequested
        ) {
            *state = RunControlState::ResumeRequested;
            self.notify.notify_waiters();
        }
    }

    pub fn cancel(&self) {
        *self.state.lock().unwrap() = RunControlState::Cancelled;
        self.notify.notify_waiters();
    }

    pub fn enter_pause_if_requested(&self) -> bool {
        let mut state = self.state.lock().unwrap();
        if *state == RunControlState::PauseRequested {
            *state = RunControlState::Paused;
            true
        } else {
            false
        }
    }

    pub async fn wait_until_resumed(
        &self,
        cancellation: CancellationToken,
    ) -> Result<(), RunControlError> {
        loop {
            match self.state() {
                RunControlState::Active => return Ok(()),
                RunControlState::ResumeRequested => {
                    *self.state.lock().unwrap() = RunControlState::Active;
                    return Ok(());
                }
                RunControlState::Cancelled => return Err(RunControlError::Cancelled),
                RunControlState::PauseRequested | RunControlState::Paused => {
                    tokio::select! {
                        _ = cancellation.cancelled() => return Err(RunControlError::Cancelled),
                        _ = self.notify.notified() => {}
                    }
                }
            }
        }
    }
}

#[derive(Default)]
pub struct RunControlRegistry {
    handles: Mutex<BTreeMap<RunId, RunControlHandle>>,
}

impl RunControlRegistry {
    pub fn register(&self, run_id: RunId) -> RunControlHandle {
        let mut handles = self.handles.lock().unwrap();
        handles
            .entry(run_id.clone())
            .or_insert_with(|| RunControlHandle::new(run_id))
            .clone()
    }

    pub fn get(&self, run_id: &RunId) -> Option<RunControlHandle> {
        self.handles.lock().unwrap().get(run_id).cloned()
    }

    pub fn unregister(&self, run_id: &RunId) {
        self.handles.lock().unwrap().remove(run_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn run_control_pauses_and_resumes() {
        let handle = RunControlHandle::new(RunId::from("run-1"));
        handle.request_pause();
        assert!(handle.enter_pause_if_requested());
        assert_eq!(handle.state(), RunControlState::Paused);
        handle.request_resume();
        handle
            .wait_until_resumed(CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(handle.state(), RunControlState::Active);
    }
}
