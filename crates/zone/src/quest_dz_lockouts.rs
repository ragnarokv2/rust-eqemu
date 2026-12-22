//! The expedition lockouts of characters for scripts (`Client:Add/RemoveExpeditionLockout*`,
//! `eq.*_expedition_lockout*_by_char_id`, `add_expedition_lockout_all_clients`): the `character_expedition_lockouts`
//! rows (`DynamicZone::AddCharacterLockout` / `RemoveCharacterLockouts` / `AddClientsLockout`). The zone keeps no
//! per-client list (it reads the rows when it sends the timers), so a change only needs the row and the timers of a
//! client that is here; the world message that tells other zones is not needed for that reason.

use crate::Server;
use crate::db::Db;
use crate::dz_db::DzLockout;

/// The rows of one change (`kind`: see `HostAction::DzLockoutOp`) for these characters; false: nothing to change.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn write(
    db: &Db,
    targets: &[u32],
    kind: u8,
    expedition: &str,
    event: &str,
    seconds: i32,
    uuid: &str,
    mult: f32,
) -> bool {
    let now = crate::unix_now();
    let fresh = DzLockout::create(expedition, event, seconds.max(0) as u32, uuid, mult, now);
    match kind {
        0 | 4 => db.dz_add_character_lockout(targets, &fresh).await,
        1 => {
            let scaled = (seconds as f32 * mult) as i32;
            // a reduction of a lockout that is not there would only insert an expired row
            if seconds > 0
                || db
                    .dz_character_lockouts(targets[0])
                    .await
                    .iter()
                    .any(|l| l.expedition == expedition && l.event == event)
            {
                db.dz_add_character_lockout_duration(targets, &fresh, scaled)
                    .await;
            }
        }
        2 | 3 => {
            let event = if kind == 2 { event } else { "" };
            for cid in targets {
                db.dz_remove_character_lockouts(*cid, expedition, event)
                    .await;
            }
        }
        _ => return false,
    }
    true
}

impl Server {
    /// The characters a lockout change is for (`kind` 4: every client in the zone); empty: nobody.
    /// Character 0, a client that has left, is nobody (`DynamicZone::RemoveCharacterLockouts`).
    pub(crate) fn dz_lockout_targets(&self, character: u32, kind: u8) -> Vec<u32> {
        let mut targets: Vec<u32> = if kind == 4 {
            self.entity
                .clients
                .values()
                .map(|c| c.character_id)
                .collect()
        } else {
            vec![character]
        };
        targets.retain(|&c| c != 0);
        targets
    }

    /// The zone's half of a lockout change: the timers of the characters that are here.
    pub(crate) async fn dz_lockout_written(&mut self, targets: &[u32]) {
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

    pub(crate) async fn quest_dz_lockout_op(
        &mut self,
        character: u32,
        kind: u8,
        expedition: &str,
        event: &str,
        seconds: i32,
        uuid: &str,
    ) {
        let targets = self.dz_lockout_targets(character, kind);
        let mult = self.rules.r("Expedition:LockoutDurationMultiplier");
        if !targets.is_empty()
            && write(
                &self.db, &targets, kind, expedition, event, seconds, uuid, mult,
            )
            .await
        {
            self.dz_lockout_written(&targets).await;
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
            assert_eq!(read(db.clone()).await.unwrap(), "");
            // character 0 (a client that has left) is nobody, not everybody (DynamicZone::RemoveCharacterLockouts)
            let mut c = crate::client::Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
            c.character_id = 7;
            s.entity.add_client(c);
            // kind 4: the add for every client in the zone
            s.quest_dz_lockout_op(0, 4, "Exp", "Boss", 600, "").await;
            s.quest_dz_lockout_op(0, 2, "Exp", "Boss", 0, "").await;
            s.quest_dz_lockout_op(0, 3, "", "", 0, "").await;
            s.quest_dz_lockout_op(0, 0, "Exp", "Zero", 600, "").await;
            s.quest_dz_lockout_op(0, 1, "Exp", "Boss", 600, "").await;
            let text = read(db).await.unwrap();
            assert_eq!(text.lines().count(), 1, "{text}");
            let left: i64 = text.split('\t').nth(2).unwrap().parse().unwrap();
            assert!((590..=600).contains(&left), "{left}");
        })
        .await;
    }
}
