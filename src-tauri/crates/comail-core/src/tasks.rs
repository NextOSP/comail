//! The background tasks of one [`Core`](crate::Core), so they can all be
//! stopped without ending the process.

use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;
use tokio::task::JoinHandle;

#[derive(Clone)]
pub struct Tasks(Arc<Inner>);

struct Inner {
    /// Set once; nothing starts afterwards.
    closed: Mutex<bool>,
    /// Ends the tasks that may be dropped at any point.
    stop: watch::Sender<bool>,
    /// Ends the tasks that were given time to finish.
    kill: watch::Sender<bool>,
    live: watch::Sender<usize>,
}

/// Counts a task as running until it ends, panics included.
struct Running(Arc<Inner>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.live.send_modify(|n| *n -= 1);
    }
}

impl Default for Tasks {
    fn default() -> Self {
        Tasks(Arc::new(Inner {
            closed: Mutex::new(false),
            stop: watch::Sender::new(false),
            kill: watch::Sender::new(false),
            live: watch::Sender::new(0),
        }))
    }
}

impl Tasks {
    /// Run `task` until it ends or the Core stops, whichever is first. It is
    /// then dropped wherever it waits, as if the process had been killed.
    pub fn spawn(&self, task: impl Future<Output = ()> + Send + 'static) -> JoinHandle<()> {
        self.start(task, self.0.stop.subscribe())
    }

    /// Like [`Tasks::spawn`], for a task that must not be cut off halfway, such
    /// as handing a message to a mail server. It has to end by itself once the
    /// Core stops, and is dropped only when the grace period runs out.
    pub fn spawn_finishing(
        &self,
        task: impl Future<Output = ()> + Send + 'static,
    ) -> JoinHandle<()> {
        self.start(task, self.0.kill.subscribe())
    }

    fn start(
        &self,
        task: impl Future<Output = ()> + Send + 'static,
        mut end: watch::Receiver<bool>,
    ) -> JoinHandle<()> {
        let closed = self.0.closed.lock().unwrap();
        if *closed {
            return tokio::spawn(async {});
        }
        self.0.live.send_modify(|n| *n += 1);
        let running = Running(self.0.clone());
        tokio::spawn(async move {
            // Declared first, so dropped last: `task` is gone when it counts.
            let _running = running;
            let task = std::pin::pin!(task);
            tokio::select! {
                biased;
                _ = end.wait_for(|end| *end) => {}
                _ = task => {}
            }
        })
    }

    /// Stop everything. True when every finishing task ended within `grace`.
    pub async fn stop(&self, grace: Duration) -> bool {
        *self.0.closed.lock().unwrap() = true;
        self.0.stop.send_replace(true);
        let mut live = self.0.live.subscribe();
        let clean = tokio::time::timeout(grace, live.wait_for(|n| *n == 0))
            .await
            .is_ok();
        if !clean {
            self.0.kill.send_replace(true);
            let _ = live.wait_for(|n| *n == 0).await;
        }
        clean
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[tokio::test]
    async fn stop_drops_waiting_tasks_and_lets_finishing_ones_end() {
        let tasks = Tasks::default();
        tasks.spawn(std::future::pending());
        tasks.spawn(async { panic!("a panicking task still counts as ended") });
        let finished = Arc::new(AtomicBool::new(false));
        let flag = finished.clone();
        tasks.spawn_finishing(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            flag.store(true, Ordering::SeqCst);
        });
        assert!(tasks.stop(Duration::from_secs(10)).await);
        assert!(finished.load(Ordering::SeqCst));

        let ran = Arc::new(AtomicBool::new(false));
        let flag = ran.clone();
        let late = tasks.spawn(async move { flag.store(true, Ordering::SeqCst) });
        late.await.unwrap();
        assert!(!ran.load(Ordering::SeqCst), "nothing starts after a stop");
    }

    #[tokio::test]
    async fn a_stuck_finishing_task_is_dropped_after_the_grace_period() {
        let tasks = Tasks::default();
        tasks.spawn_finishing(std::future::pending());
        assert!(!tasks.stop(Duration::from_millis(20)).await);
    }
}
