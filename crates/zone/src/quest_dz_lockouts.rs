//! The expedition lockouts of characters for scripts (`Client:Add/RemoveExpeditionLockout*`,
//! `eq.*_expedition_lockout*_by_char_id`, `add_expedition_lockout_all_clients`): the `character_expedition_lockouts`
//! rows (`DynamicZone::AddCharacterLockout` / `RemoveCharacterLockouts` / `AddClientsLockout`). The zone keeps no
//! per-client list (it reads the rows when it sends the timers), so a change only needs the row and the timers of a
//! client that is here; the world message that tells other zones is not needed for that reason.

use crate::Server;
use crate::dz_db::DzLockout;

impl Server {
    /// `kind`: see `HostAction::DzLockoutOp`; character 0 is every client in the zone
    pub(crate) async fn quest_dz_lockout_op(
        &mut self,
        character: u32,
        kind: u8,
        expedition: &str,
        event: &str,
        seconds: i32,
        uuid: &str,
    ) {
        let targets: Vec<u32> = if character == 0 {
            self.entity
                .clients
                .values()
                .map(|c| c.character_id)
                .collect()
        } else {
            vec![character]
        };
        if targets.is_empty() || targets.contains(&0) {
            return;
        }
        let now = crate::unix_now();
        let fresh = DzLockout {
            expedition: expedition.to_string(),
            event: event.to_string(),
            expire_time: now + i64::from(seconds.max(0)),
            duration: seconds.max(0) as u32,
            uuid: uuid.to_string(),
        };
        match kind {
            0 => self.db.dz_add_character_lockout(&targets, &fresh).await,
            1 => {
                let mult = self.rules.r("Expedition:LockoutDurationMultiplier");
                let scaled = (seconds as f32 * mult) as i32;
                // a reduction of a lockout that is not there would only insert an expired row
                if seconds > 0
                    || self
                        .db
                        .dz_character_lockouts(targets[0])
                        .await
                        .iter()
                        .any(|l| l.expedition == expedition && l.event == event)
                {
                    self.db
                        .dz_add_character_lockout_duration(&targets, &fresh, scaled)
                        .await;
                }
            }
            2 | 3 => {
                for cid in &targets {
                    let (e, ev) = if kind == 2 {
                        (expedition, event)
                    } else {
                        (expedition, "")
                    };
                    self.db.dz_remove_character_lockouts(*cid, e, ev).await;
                }
            }
            _ => return,
        }
        self.connect_seq
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let ids: Vec<u16> = self
            .entity
            .clients
            .iter()
            .filter(|(_, c)| targets.contains(&c.character_id))
            .map(|(&id, _)| id)
            .collect();
        for id in ids {
            self.dz_send_lockout_timers(id).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::data_bucket;
    use eq_quest_lua::DataCall;

    #[tokio::test]
    async fn lockout_ops_write_rows_and_the_read_lists_them() {
        crate::itest::with_scratch(&[("character_expedition_lockouts", "")], |db| async move {
            let (mut s, _) = crate::itest::server(0, db.clone(), vec![]);
            let read = |db: crate::db::Db| async move {
                data_bucket::run(&db, DataCall::DzLockouts { char_id: 7 }).await
            };
            s.quest_dz_lockout_op(7, 0, "Exp", "Boss", 600, "u1").await;
            s.quest_dz_lockout_op(7, 0, "Exp", "Other", 600, "").await;
            s.quest_dz_lockout_op(7, 0, "Two", "Boss", 600, "").await;
            let text = read(db.clone()).await.unwrap();
            assert_eq!(text.lines().count(), 3, "{text}");
            assert!(
                text.contains("Exp\tBoss\t") && text.contains("\tu1"),
                "{text}"
            );
            // a longer lockout, a shorter one, one that is not there
            s.quest_dz_lockout_op(7, 1, "Exp", "Boss", 400, "").await;
            s.quest_dz_lockout_op(7, 1, "Exp", "Missing", -50, "").await;
            let text = read(db.clone()).await.unwrap();
            let left: i64 = text
                .lines()
                .find(|l| l.starts_with("Exp\tBoss"))
                .unwrap()
                .split('\t')
                .nth(2)
                .unwrap()
                .parse()
                .unwrap();
            assert!((990..=1000).contains(&left), "{left}");
            assert!(!text.contains("Missing"));
            // remove one event, then an expedition, then everything
            s.quest_dz_lockout_op(7, 2, "Exp", "Boss", 0, "").await;
            assert_eq!(read(db.clone()).await.unwrap().lines().count(), 2);
            s.quest_dz_lockout_op(7, 3, "Exp", "", 0, "").await;
            assert_eq!(read(db.clone()).await.unwrap().lines().count(), 1);
            s.quest_dz_lockout_op(7, 3, "", "", 0, "").await;
            assert_eq!(read(db).await.unwrap(), "");
        })
        .await;
    }
}
