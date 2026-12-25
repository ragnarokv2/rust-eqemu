//! The save queue of the process: one `rust_zone::writer::DbWriter` for all zone threads, with its own
//! thread, runtime and database pool.
//!
//! A zone of its own process queues its saves on its own runtime; when that zone dies the queue dies with
//! it. Here the jobs a zone queued run on this thread, so they are written whatever becomes of the zone:
//! a zone thread that panics loses what it had not queued yet (the state since each character's last
//! save), not what it had. And a character's saves run in the order they were queued across zones.

use std::time::Duration;

use rust_zone::config::DbCfg;
use rust_zone::db::Db;
use rust_zone::writer::DbWriter;

/// How long the ended queue's thread is waited for.
const JOIN_WAIT: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 5 });

pub struct Saves {
    /// what every zone gets a clone of
    pub writer: DbWriter,
    stop: tokio::sync::oneshot::Sender<()>,
    thread: std::thread::JoinHandle<()>,
}

impl Saves {
    /// Starts the thread; the pool connects on the first save.
    pub fn start(db: DbCfg) -> std::io::Result<Saves> {
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let (up, writer) = std::sync::mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("saves".into())
            .spawn(move || {
                let ls = eq_log::instance();
                ls.enter_thread_scope(eq_log::Platform::Zone);
                ls.set_origination_info(eq_log::OriginationInfo {
                    zone_short_name: "saves".into(),
                    ..Default::default()
                });
                ls.start_file_logs("saves");
                let rt = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(rt) => rt,
                    Err(e) => {
                        eq_log::error!("[host] Unable to build the save queue's runtime: {e}");
                        return;
                    }
                };
                let writer = DbWriter::shared(Db::connect(&db), rt.handle().clone());
                if up.send(writer).is_err() {
                    return;
                }
                // the jobs run here until the host says stop (or is gone)
                let _ = rt.block_on(stopped);
            })?;
        match writer.recv() {
            Ok(writer) => Ok(Saves {
                writer,
                stop,
                thread,
            }),
            Err(_) => Err(std::io::Error::other("the save queue did not start")),
        }
    }

    /// Waits for everything queued (at most `wait`), then ends the thread. `false`: saves were still
    /// queued after `wait` and are lost.
    pub async fn stop(self, wait: Duration) -> bool {
        // not `flush_all`: the zones' shutdown limit ends that one, written or not
        let written = eq_clock::real::timeout(wait, async {
            while self.writer.queued() > 0 {
                eq_clock::real::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .is_ok();
        if let Some(lost) = self.writer.unwritten() {
            eq_log::error!(
                "[host] [{}] queued save(s) were not written within {wait:?} and are lost: {lost}",
                self.writer.queued()
            );
        }
        let _ = self.stop.send(());
        // the runtime ends with whatever still runs on it; joining it may take a query's time, and is
        // not waited for past a limit (the process's end takes the thread)
        let join = tokio::task::spawn_blocking(move || self.thread.join());
        let _ = eq_clock::real::timeout(JOIN_WAIT, join).await;
        written
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nowhere() -> DbCfg {
        DbCfg {
            host: "127.0.0.1".into(),
            port: 1,
            user: "nobody".into(),
            pass: String::new(),
            name: "none".into(),
            ..Default::default()
        }
    }

    /// The queue runs jobs on its own thread, also those of a zone thread that is gone, and `stop`
    /// waits for them.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_queue_writes_what_a_dead_zone_left() {
        let saves = Saves::start(nowhere()).unwrap();
        let ran = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let (w, r) = (saves.writer.clone(), ran.clone());
        // a zone: its own thread and runtime, three saves queued, then a panic
        let zone = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            rt.block_on(async {
                for i in 0..3u32 {
                    let r = r.clone();
                    w.submit(7, move |_| {
                        let r = r.clone();
                        async move {
                            eq_clock::real::sleep(Duration::from_millis(30)).await;
                            let on = std::thread::current().name().map(str::to_string);
                            r.lock().unwrap().push((i, on));
                        }
                    })
                    .await;
                }
            });
            std::panic::resume_unwind(Box::new("the zone crashed"));
        });
        assert!(zone.join().is_err());
        assert!(saves.stop(Duration::from_secs(10)).await);
        let ran = ran.lock().unwrap();
        assert_eq!(
            ran.iter().map(|(i, _)| *i).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        assert!(ran.iter().all(|(_, on)| on.as_deref() == Some("saves")));
    }

    /// The zones' own limit has passed (their flushes end) and the database is away: `stop` waits for
    /// the writes all the same and says they are not made.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_queue_that_cannot_write_is_not_taken_as_written() {
        let saves = Saves::start(nowhere()).unwrap();
        saves
            .writer
            .submit(7, |_| async { rust_zone::db::note_fail() })
            .await;
        saves.writer.close(Duration::ZERO);
        assert!(!saves.stop(Duration::from_millis(300)).await);
    }

    /// A job that holds the thread (no await to leave at) does not hold the host's shutdown.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_thread_that_does_not_end_is_not_waited_for_for_ever() {
        let saves = Saves::start(nowhere()).unwrap();
        saves
            .writer
            .submit(7, |_| async {
                eq_clock::real::thread_sleep(Duration::from_secs(6))
            })
            .await;
        eq_clock::real::sleep(Duration::from_millis(100)).await;
        let t0 = eq_clock::real::now();
        assert!(!saves.stop(Duration::from_millis(100)).await);
        assert!(t0.elapsed() < Duration::from_secs(4), "{:?}", t0.elapsed());
    }
}
