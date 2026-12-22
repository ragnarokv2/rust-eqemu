//! Reads that only answer the asking client (the searches) run on a task and the handler finishes on the loop when
//! the answer is there, so the other clients of the zone do not wait for the database. Nothing in the C++
//! corresponds to it.

use std::collections::HashMap;
use std::future::Future;

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::JoinHandle;

use crate::Server;

pub type Finish = Box<dyn FnOnce(&mut Server) + Send>;

pub struct Answers {
    tx: UnboundedSender<Finish>,
    /// taken by the loop (`serve`)
    pub rx: Option<UnboundedReceiver<Finish>>,
    /// client id -> its latest read: the next one waits for it, so a client is answered in request order
    last: HashMap<u16, JoinHandle<()>>,
}

impl Default for Answers {
    fn default() -> Answers {
        let (tx, rx) = unbounded_channel();
        Answers {
            tx,
            rx: Some(rx),
            last: HashMap::new(),
        }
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
        let tx = self.answers.tx.clone();
        let before = self.answers.last.remove(&id);
        let task = tokio::spawn(async move {
            let v = read.await;
            if let Some(b) = before {
                let _ = b.await;
            }
            let _ = tx.send(Box::new(move |s: &mut Server| {
                if s.cl(id).is_some_and(|c| c.character_id == cid) {
                    finish(s, v);
                }
            }));
        });
        self.answers.last.insert(id, task);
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
