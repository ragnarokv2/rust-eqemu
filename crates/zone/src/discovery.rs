//! Item discovery (`Client::CheckItemDiscoverability`, `IsDiscovered`, `DiscoverItem`): the first time any
//! character gets an item (a merchant, a corpse, fishing, foraging, a ground spawn, a tradeskill, a task
//! reward, an evolve) its row goes into `discovered_items` with the character's name and status, the
//! DISCOVER_ITEM player event is recorded and `EVENT_DISCOVER_ITEM` is raised. A GM only gets a message.
//! Rule: `Character:EnableDiscoveredItems`. Upstream sends no server-wide message; quests do (from the event).
//! shortcut: the discovered ids are cached in the `Server` (the C++ keeps them per `Zone`), so they are kept
//! when the zone changes; the table only ever grows, so that is the same answer.

use crate::Server;
use eq_db_repos::tables::discovered_items::DiscoveredItems;

impl Server {
    /// `Client::IsDiscovered`: the cache, else the table (a hit is cached).
    pub(crate) async fn is_discovered(&mut self, item_id: u32) -> bool {
        if self.discovered_items.contains(&item_id) {
            return true;
        }
        let rows = self
            .db
            .raw(&format!(
                "SELECT item_id FROM {} WHERE `item_id` = {item_id} LIMIT 1",
                self.db.t("discovered_items")
            ))
            .await;
        if rows.is_empty() {
            return false;
        }
        self.discovered_items.insert(item_id);
        true
    }

    /// `Client::CheckItemDiscoverability`
    pub async fn check_item_discoverability(&mut self, id: u16, item_id: u32) {
        if !self.rules.b("Character:EnableDiscoveredItems") || self.is_discovered(item_id).await {
            return;
        }
        let gm = self.entity.clients.get(&id).is_some_and(|c| c.get_gm());
        if gm {
            self.load_items(vec![item_id]).await;
            let link = crate::inventory::item_link(self.get_item(item_id).as_deref());
            if let Some(c) = self.cl(id) {
                c.message(
                    crate::inventory::chat_color::WHITE,
                    &format!("Your GM flag prevents {link} from being added to discovered items."),
                );
            }
            return;
        }
        self.discover_item(id, item_id).await;
    }

    /// `Client::DiscoverItem`
    pub(crate) async fn discover_item(&mut self, id: u16, item_id: u32) {
        let Some((name, admin)) = self.entity.clients.get(&id).map(|c| {
            (
                eq_db_repos::latin1_decode(&crate::npc::remove_numbers(&c.name)),
                c.admin,
            )
        }) else {
            return;
        };
        let row = DiscoveredItems {
            item_id,
            char_name: name,
            discovered_date: crate::unix_now() as u32,
            account_status: i32::from(admin),
        };
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            db.repo::<DiscoveredItems>().insert_one(&mut c, row).await
        }
        .await;
        crate::db::ok(r.map(|_| ()), "DiscoveredItemsRepository::InsertOne");
        self.discovered_items.insert(item_id);
        self.load_items(vec![item_id]).await;
        let Some(item) = self.get_item(item_id) else {
            return;
        };
        self.pe_discover(
            id,
            item_id,
            &eq_db_repos::latin1_decode(&crate::pod::cstr(&{ item.Name })),
        );
        let info = crate::quest::ItemInfo {
            id: item_id,
            charges: 0,
            name: crate::item_data::ItemDataExt::name(&*item),
            stackable: item.Stackable != 0,
            ..Default::default()
        };
        self.quest_event_player_ex(
            crate::quest::Event::DiscoverItem,
            id,
            "",
            item_id,
            Some(info),
            None,
        );
    }
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn a_known_item_or_a_disabled_rule_does_nothing() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        s.discovered_items.insert(5);
        // known: no database query is needed (the db is dead) and nothing is raised
        s.check_item_discoverability(1, 5).await;
        s.rules.set("Character:EnableDiscoveredItems", "false");
        s.check_item_discoverability(1, 6).await;
        assert!(!s.discovered_items.contains(&6));
    }
}
