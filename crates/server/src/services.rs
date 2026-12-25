//! The other server programs as threads of the host: the loginserver, the chat server (ucs) and
//! QueryServ. Each is its own crate's `run_hosted` on a thread and a current-thread runtime of its own,
//! talking to world and the zones over the same local sockets as when it is a process: nothing in them
//! is shared with world or the zones, they only stop being separate programs to start and watch.
//!
//! A service that ends (its start failed: a port is taken, a file is missing) or panics is started
//! again after a wait that doubles up to a minute; world and the zones run on meanwhile.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;

/// One run of a service on the calling thread's runtime, until it ends by itself (its exit code).
pub type ServiceMain = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = i32>>> + Send + Sync>;

/// The wait before a service that ended is started again; doubles up to `HOLDOFF_MAX`.
const HOLDOFF: Duration = Duration::from_secs(2);
const HOLDOFF_MAX: Duration = Duration::from_secs(60);
/// A service that ran this long before it ended starts again after `HOLDOFF`.
const SETTLED: Duration = Duration::from_secs(60);

pub struct Service {
    pub name: &'static str,
    stop: watch::Sender<bool>,
    thread: std::thread::JoinHandle<()>,
}

fn panic_text(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a panic without a message".into())
}

/// Runs `main` once. `None`: the host said stop.
fn run_once(main: &ServiceMain, stop: &mut watch::Receiver<bool>) -> Result<Option<i32>, String> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("unable to build its runtime: {e}"))?;
    let code = rt.block_on(async {
        let stopped = async {
            loop {
                if *stop.borrow() || stop.changed().await.is_err() {
                    return;
                }
            }
        };
        tokio::select! {
            code = main() => Some(code),
            _ = stopped => None,
        }
    });
    // the runtime ends here with every task and socket of the service
    Ok(code)
}

impl Service {
    pub fn start(name: &'static str, main: ServiceMain) -> std::io::Result<Service> {
        Self::start_with(name, main, HOLDOFF)
    }

    /// `start` with another first wait (tests).
    pub fn start_with(
        name: &'static str,
        main: ServiceMain,
        first_wait: Duration,
    ) -> std::io::Result<Service> {
        let (stop, mut stopped) = watch::channel(false);
        let thread = std::thread::Builder::new()
            .name(name.into())
            .stack_size(16 << 20)
            .spawn(move || {
                let mut wait = first_wait;
                loop {
                    let started = eq_clock::real::now();
                    let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        run_once(&main, &mut stopped)
                    }));
                    // what follows is the host speaking, not the service
                    eq_log::instance().leave_thread_scope();
                    match ended {
                        Ok(Ok(None)) => return,
                        Ok(Ok(Some(code))) => {
                            eq_log::error!("[host] [{name}] ended with code [{code}]")
                        }
                        Ok(Err(e)) => eq_log::error!("[host] [{name}]: {e}"),
                        Err(p) => eq_log::log!(
                            General,
                            Crash,
                            "[host] [{name}] panicked: {}",
                            panic_text(p.as_ref())
                        ),
                    }
                    if started.elapsed() >= SETTLED {
                        wait = first_wait;
                    }
                    eq_log::info!("[host] Starting [{name}] again in {wait:?}");
                    let until = eq_clock::real::now() + wait;
                    while eq_clock::real::now() < until {
                        if *stopped.borrow() || stopped.has_changed().is_err() {
                            return;
                        }
                        eq_clock::real::thread_sleep(Duration::from_millis(20).min(wait));
                    }
                    wait = (wait * 2).min(HOLDOFF_MAX);
                }
            })?;
        Ok(Service { name, stop, thread })
    }

    pub fn is_finished(&self) -> bool {
        self.thread.is_finished()
    }

    /// Stops the service and waits for its thread, at most `wait`. `false`: it did not end in time.
    pub async fn stop(self, wait: Duration) -> bool {
        let _ = self.stop.send(true);
        let end = eq_clock::real::now() + wait;
        while !self.thread.is_finished() && eq_clock::real::now() < end {
            eq_clock::real::sleep(Duration::from_millis(10)).await;
        }
        if !self.thread.is_finished() {
            eq_log::error!("[host] [{}] did not end in {wait:?}", self.name);
            return false;
        }
        let _ = self.thread.join();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Instant;

    /// A service whose start fails, then one that panics, is started again; a running one is stopped
    /// by the host, with everything it had running.
    #[tokio::test(flavor = "current_thread")]
    async fn a_service_that_ends_is_started_again_and_a_running_one_is_stopped() {
        let runs = Arc::new(AtomicU32::new(0));
        let alive = Arc::new(AtomicU32::new(0));
        let (r, a) = (runs.clone(), alive.clone());
        let main: ServiceMain = Arc::new(move || {
            let (r, a) = (r.clone(), a.clone());
            Box::pin(async move {
                match r.fetch_add(1, Ordering::SeqCst) {
                    // "cannot bind the port"
                    0 => 1,
                    1 => panic!("the service crashed"),
                    _ => {
                        // a task of the service: it ends with the service's runtime
                        struct Alive(Arc<AtomicU32>);
                        impl Drop for Alive {
                            fn drop(&mut self) {
                                self.0.fetch_sub(1, Ordering::SeqCst);
                            }
                        }
                        a.fetch_add(1, Ordering::SeqCst);
                        let guard = Alive(a.clone());
                        tokio::spawn(async move {
                            let _guard = guard;
                            std::future::pending::<()>().await
                        });
                        std::future::pending::<i32>().await
                    }
                }
            })
        });
        let s = Service::start_with("svc", main, Duration::from_millis(10)).unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        while alive.load(Ordering::SeqCst) == 0 && Instant::now() < end {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(runs.load(Ordering::SeqCst), 3, "third start runs");
        assert!(!s.is_finished());
        assert!(s.stop(Duration::from_secs(10)).await);
        assert_eq!(alive.load(Ordering::SeqCst), 0, "its tasks ended with it");
        assert_eq!(runs.load(Ordering::SeqCst), 3, "not started again");
    }

    /// A service that waits to be started again is stopped at once.
    #[tokio::test(flavor = "current_thread")]
    async fn a_service_between_two_starts_is_stopped_too() {
        let main: ServiceMain = Arc::new(|| Box::pin(async { 1 }));
        let s = Service::start_with("svc", main, Duration::from_secs(3600)).unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(s.stop(Duration::from_secs(10)).await);
    }
}
