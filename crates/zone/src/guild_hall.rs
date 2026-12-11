//! Client::SendToGuildHall (upstream client.cpp): the guild's own instance of the guild hall zone.

use eq_quest_lua::{BucketScope, DataCall};

use crate::Server;
use crate::inventory::chat_color;

/// The zone and arrival point `MovePC(345, instance, -1, -1, 3.34, 0)` uses
const GUILD_HALL_ZONE: u32 = 345;
const ARRIVAL: [f32; 4] = [-1.0, -1.0, 3.34, 0.0];

fn scope() -> BucketScope {
    BucketScope {
        account_id: 0,
        character_id: 0,
        npc_id: 0,
        bot_id: 0,
        zone_id: 0,
        instance_id: 0,
    }
}

/// The data bucket that holds a guild's hall instance id
pub fn instance_key(guild_id: u32) -> String {
    format!("guild-hall-instance-{guild_id}")
}

impl Server {
    /// Client::SendToGuildHall: finds or creates the guild's hall instance (kept in the bucket
    /// `guild-hall-instance-<guild>` for `Instances:GuildHallExpirationDays`), assigns the client
    /// to it and moves it to the hall.
    pub async fn send_to_guild_hall(&mut self, id: u16) {
        let zone_id = self.store.zone_id("guildhall");
        if zone_id == 0 {
            return;
        }
        let Some(guild) = self.entity.clients.get(&id).map(|c| c.guild_id) else {
            return;
        };
        let (Some(character_id), expiration) = (
            self.entity.clients.get(&id).map(|c| c.character_id),
            (self.rules.i("Instances:GuildHallExpirationDays").max(0) as u32) * 86400,
        ) else {
            return;
        };
        let key = instance_key(guild);
        let got = crate::data_bucket::run(
            &self.db,
            DataCall::BucketGet {
                scope: scope(),
                key: key.clone(),
            },
        )
        .await
        .unwrap_or_default();
        let mut instance = got.trim().parse::<u16>().unwrap_or(0);
        if instance == 0 {
            let Some(new) = self.db.get_unused_instance_id(&self.rules).await else {
                self.guild_hall_msg(id, "Server was unable to find a free instance id.");
                return;
            };
            if !self.db.create_instance(new, zone_id, 1, expiration).await {
                self.guild_hall_msg(id, "Server was unable to create a new instance.");
                return;
            }
            instance = new;
            crate::data_bucket::run(
                &self.db,
                DataCall::BucketSet {
                    scope: scope(),
                    key,
                    value: instance.to_string(),
                    expires: expiration.to_string(),
                },
            )
            .await;
        }
        self.db.add_client_to_instance(instance, character_id).await;
        self.move_pc(id, GUILD_HALL_ZONE, u32::from(instance), ARRIVAL);
    }

    fn guild_hall_msg(&mut self, id: u16, m: &str) {
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.message(chat_color::RED, m);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bucket_key_is_the_guild_id() {
        assert_eq!(instance_key(7), "guild-hall-instance-7");
    }
}
