//! Where items and currency move between characters or accounts: the point a fork's policy can refuse
//! (`ZoneHooks::transfer_check`). Stock EQEmu allows every one of them.

use crate::Server;
use crate::inventory::chat_color;

/// A way items or currency move from one character or account to another
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transfer {
    /// dropping an item on the ground
    GroundDrop,
    /// picking up an item another player dropped
    GroundPickup,
    /// an account-wide alternate currency (its id)
    AltCurrency(u32),
    /// sending or collecting a player parcel
    Parcel,
    /// bazaar trader, buyer/barter, merchant stock other players sold
    PlayerMarket,
    /// shared bank items and shared platinum
    SharedBank,
    /// guild bank deposit or withdrawal
    GuildBank,
    /// guild tribute donations
    GuildTribute,
}

impl Server {
    /// The id of the character with this name (0 when there is none)
    pub async fn character_id_by_name(&self, name: &str) -> u32 {
        if name.is_empty() {
            return 0;
        }
        let q = format!(
            "SELECT id FROM {} WHERE name = '{}' LIMIT 1",
            self.db.t("character_data"),
            eq_db_repos::escape(name)
        );
        self.db
            .raw(&q)
            .await
            .first()
            .and_then(|r| crate::db::cell(r, 0))
            .and_then(|s| s.parse().ok())
            .unwrap_or(0)
    }

    /// Asks `ZoneHooks::transfer_check` whether the client may do this; true = refused (the reason went
    /// to the client in red, unless `notify` is false). `other` is the other character's id when the
    /// transfer has one (a parcel's recipient or sender, a trader).
    pub async fn transfer_blocked(
        &mut self,
        id: u16,
        what: Transfer,
        other: Option<u32>,
        notify: bool,
    ) -> bool {
        let hooks = self.hooks.clone();
        let Some(msg) = hooks.transfer_check(self, id, what, other).await else {
            return false;
        };
        if notify && let Some(c) = self.entity.clients.get_mut(&id) {
            c.message(chat_color::RED, &msg);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stock_allows_every_transfer() {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        for t in [
            Transfer::GroundDrop,
            Transfer::AltCurrency(6),
            Transfer::Parcel,
            Transfer::GuildBank,
        ] {
            assert!(!s.transfer_blocked(1, t, Some(5), true).await);
        }
    }
}
