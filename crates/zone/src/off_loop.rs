//! Reads that only answer the asking client (the searches) run on a task and the handler finishes on the loop when
//! the answer is there, so the other clients of the zone do not wait for the database. Nothing in the C++
//! corresponds to it.

use std::collections::HashMap;
use std::future::Future;

use std::sync::Arc;

use tokio::sync::Semaphore;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::JoinHandle;

use crate::Server;

pub type Finish = Box<dyn FnOnce(&mut Server) + Send>;

/// Reads of one client that may be open, the running one included. More are dropped: no player gets there by hand.
const OPEN: usize = 10;
/// Reads of the zone that run at once: the rest of the pool stays with the loop and the saves.
const AT_ONCE: usize = 8;
/// A read that takes longer gets no answer; the client's next one goes on.
const LIMIT: std::time::Duration = std::time::Duration::from_secs(30);

/// A character's latest read, and a token that each of its open reads holds.
type Latest = (JoinHandle<()>, Arc<()>);

pub struct Answers {
    tx: UnboundedSender<Finish>,
    /// taken by the loop (`serve`)
    pub rx: Option<UnboundedReceiver<Finish>>,
    /// character id -> its latest read: the next one starts after it, so a client is answered in request order and
    /// a flood of searches takes one connection
    last: HashMap<u32, Latest>,
    running: Arc<Semaphore>,
}

impl Default for Answers {
    fn default() -> Answers {
        let (tx, rx) = unbounded_channel();
        Answers {
            tx,
            rx: Some(rx),
            last: HashMap::new(),
            running: Arc::new(Semaphore::new(AT_ONCE)),
        }
    }
}

impl Answers {
    /// For a task that hands the loop what it waited for.
    pub(crate) fn sender(&self) -> UnboundedSender<Finish> {
        self.tx.clone()
    }
}

impl Server {
    /// Runs `read` on a task, then `finish` on the loop with what it gave, if the client `id` is then still the same
    /// character. Only for reads: nothing that moves items or coin goes through here. In tests with inline saves (and
    /// without a database) both run at once, like the write-behind queue.
    pub(crate) async fn off_loop<T: Send + 'static>(
        &mut self,
        id: u16,
        read: impl Future<Output = T> + Send + 'static,
        finish: impl FnOnce(&mut Server, T) + Send + 'static,
    ) {
        let Some(cid) = self.cl(id).map(|c| c.character_id) else {
            return;
        };
        if self.writer.is_sync() || self.db.pool.is_none() {
            let v = read.await;
            finish(self, v);
            return;
        }
        let a = &mut self.answers;
        a.last.retain(|_, (task, _)| !task.is_finished());
        let (before, token) = a.last.remove(&cid).unzip();
        let token = token.unwrap_or_default();
        if Arc::strong_count(&token) > OPEN {
            a.last.extend(before.map(|b| (cid, (b, token))));
            return;
        }
        let (tx, running, open) = (a.tx.clone(), a.running.clone(), token.clone());
        let task = tokio::spawn(async move {
            let _open = open;
            if let Some(b) = before {
                let _ = b.await;
            }
            let Ok(_permit) = running.acquire().await else {
                return;
            };
            let Ok((v, _)) = tokio::time::timeout(LIMIT, crate::db::waiting(read)).await else {
                crate::log!(Error, "A search of character {cid} took too long");
                return;
            };
            let _ = tx.send(Box::new(move |s: &mut Server| {
                if s.cl(id).is_some_and(|c| c.character_id == cid) {
                    finish(s, v);
                    // the reply leaves now, not with the next tick's packets (no socket: tests read the outbox)
                    if s.net.is_some() {
                        s.send_client_now(id);
                    }
                }
            }));
        });
        a.last.insert(cid, (task, token));
    }

    /// Tests: waits for the next answer and finishes it, as the loop does.
    #[cfg(test)]
    pub(crate) async fn finish_one(&mut self) {
        let rx = self.answers.rx.as_mut().expect("no loop runs");
        let f = tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv())
            .await
            .expect("an answer")
            .expect("the sender is in the server");
        f(self);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use std::sync::{Arc, Mutex};

    /// The answer of a search is sent when it is finished. Before, it waited in the client's outbox for the next
    /// 32 ms tick.
    #[tokio::test]
    async fn a_search_answer_does_not_wait_for_the_tick() {
        crate::itest::with_scratch(&[], |db| async move {
            let (mut s, _) = crate::itest::server(0, db.clone(), vec![]);
            s.writer.set_sync(false);
            let sock = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
            let ops = eq_rof2::OpcodeMap::parse("");
            s.net = Some(crate::net::Net::new(sock, Default::default(), ops));
            let c = crate::client::Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
            let id = s.entity.add_client(c);
            s.off_loop(id, async {}, move |s, ()| {
                let c = s.entity.clients.get_mut(&id).unwrap();
                c.outbox.push((eq_rof2::EmuOp(1), vec![]));
            })
            .await;
            s.finish_one().await;
            assert!(s.entity.clients[&id].outbox.is_empty());
        })
        .await;
    }

    /// A small answer is not held to be combined with what follows it. Before, it left at the next stream tick.
    #[tokio::test]
    async fn a_small_search_answer_leaves_at_once() {
        crate::itest::with_scratch(&[], |db| async move {
            let (mut s, mut peer, addr) = crate::zoning::wake_tests::streamed_with(db).await;
            s.writer.set_sync(false);
            let c = crate::client::Client::new(addr, 0, &s.rules);
            let id = s.entity.add_client(c);
            s.off_loop(id, async {}, move |s, ()| {
                let c = s.entity.clients.get_mut(&id).unwrap();
                c.outbox.push((eq_rof2::ops::OP_Emote, vec![0; 8]));
            })
            .await;
            s.finish_one().await;
            let p = s.net.as_mut().unwrap().peers.get_mut(&addr).unwrap();
            p.conn.flush_held(std::time::Instant::now());
            assert!(p.conn.outgoing.is_empty(), "the answer was still held");
            peer.close(std::time::Instant::now());
        })
        .await;
    }

    /// A client's reads run one after another and are answered in order; a flood of them is cut.
    #[tokio::test]
    async fn a_flood_of_searches_runs_one_at_a_time_and_is_cut() {
        crate::itest::with_scratch(&[], |db| async move {
            let (mut s, _) = crate::itest::server(0, db.clone(), vec![]);
            s.writer.set_sync(false);
            let mut c = crate::client::Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
            c.character_id = 4245;
            let id = s.entity.add_client(c);
            let (now, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
            let answered = Arc::new(Mutex::new(vec![]));
            for i in 0..100 {
                let (now, most, answered) = (now.clone(), most.clone(), answered.clone());
                s.off_loop(
                    id,
                    async move {
                        most.fetch_max(now.fetch_add(1, SeqCst) + 1, SeqCst);
                        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                        now.fetch_sub(1, SeqCst);
                    },
                    move |_, ()| answered.lock().unwrap().push(i),
                )
                .await;
            }
            for _ in 0..super::OPEN {
                s.finish_one().await;
            }
            assert_eq!(most.load(SeqCst), 1);
            assert_eq!(*answered.lock().unwrap(), Vec::from_iter(0..super::OPEN));
            // the next search is answered: the cut is not for good
            let last = answered.clone();
            s.off_loop(id, async {}, move |_, ()| last.lock().unwrap().push(1000))
                .await;
            s.finish_one().await;
            assert_eq!(
                answered.lock().unwrap().last(),
                Some(&1000),
                "the rest was dropped"
            );
        })
        .await;
    }
}
