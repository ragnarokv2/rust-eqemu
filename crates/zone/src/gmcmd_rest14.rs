//! #gmzone (zone/gm_commands/gmzone.cpp, upstream 1d9cb5c): a long lived instance of a zone for the GM,
//! remembered in a data bucket.

use crate::Server;
use crate::client::ZoneMode;
use crate::gmcmd::{Sep, to_int};

impl Server {
    pub(crate) async fn run_command_rest14(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "command_gmzone" => self.cmd_gmzone(id, sep).await,
            _ => return false,
        }
        true
    }

    async fn cmd_gmzone(&mut self, id: u16, sep: &Sep) {
        use eq_quest_lua::{BucketScope, DataCall};
        if sep.argnum == 0 {
            self.gm_msg(
                id,
                "Usage: #gmzone [Zone ID|Zone Short Name] [Version] [Instance Identifier]",
            );
            return;
        }
        let short = if sep.is_number(1) {
            // ZoneName(id, true): "unknown" for a zone that does not exist
            self.store
                .zone_name(to_int(&sep.a(1)) as u32)
                .map_or_else(|| "unknown".to_string(), str::to_string)
        } else {
            sep.a(1)
        }
        .to_lowercase();
        if short.contains("unknown") {
            self.gm_msg(id, &format!("Zone {short} could not be found."));
        }
        let zone_id = self.store.zone_id(&short);
        if zone_id == 0 {
            self.gm_msg(id, &format!("Zone ID {zone_id} could not be found."));
            return;
        }
        let long = self
            .store
            .zone_long_name(zone_id)
            .unwrap_or_default()
            .to_string();
        let version = if sep.is_number(2) {
            to_int(&sep.a(2)) as u32
        } else {
            0
        };
        let identifier = if sep.argnum >= 3 {
            sep.a(3)
        } else {
            "gmzone".to_string()
        };
        let key = format!("{short}-{identifier}-{version}-instance");
        let scope = BucketScope::default();
        let existing = crate::data_bucket::run(
            &self.db,
            DataCall::BucketGet {
                scope: scope.clone(),
                key: key.clone(),
            },
        )
        .await
        .unwrap_or_default();
        let mut instance_id: u16 = 0;
        if !existing.is_empty() {
            instance_id = to_int(&existing) as u16;
            self.gm_msg(
                id,
                &format!(
                    "You already have an Instance ID of {instance_id} for Version {version} of {long} ({short})."
                ),
            );
        }
        if instance_id == 0 {
            let Some(new_id) = self.db.get_unused_instance_id(&self.rules).await else {
                self.gm_msg(id, "Failed to find an unused Instance ID.");
                return;
            };
            instance_id = new_id;
            if !self
                .db
                .create_instance(instance_id, zone_id, version, 100_000_000)
                .await
            {
                self.gm_msg(id, "Failed to create an Instance.");
                return;
            }
            self.gm_msg(
                id,
                &format!(
                    "New GM Instance ID {instance_id} for Version {version} of {long} ({short}) was created."
                ),
            );
            crate::data_bucket::run(
                &self.db,
                DataCall::BucketSet {
                    scope,
                    key,
                    value: instance_id.to_string(),
                    expires: String::new(),
                },
            )
            .await;
        }
        let Some((x, y, z, h)) = self
            .store
            .zone_with_fallback(&self.rules, zone_id, version as i32)
            .map(|z| (z.safe_x, z.safe_y, z.safe_z, z.safe_heading))
        else {
            self.gm_msg(
                id,
                &format!(
                    "Failed to find the safe coordinates for Version {version} of {long} ({short})."
                ),
            );
            return;
        };
        self.gm_msg(
            id,
            &format!(
                "Zoning to GM Instance ID {instance_id} for Version {version} of {long} ({short})."
            ),
        );
        // Client::AssignToInstance, then MovePC(.., ignore_restrictions 1)
        let cid = self.entity.clients.get(&id).map_or(0, |c| c.character_id);
        self.db.add_client_to_instance(instance_id, cid).await;
        self.zone_pc(
            id,
            zone_id,
            u32::from(instance_id),
            [x, y, z, h],
            1,
            ZoneMode::ZoneSolicited,
        );
    }
}

#[cfg(test)]
mod tests {
    use crate::gmcmd_rest::tests::{gm, run};

    #[tokio::test]
    async fn gmzone_usage_and_unknown_zone() {
        let (mut s, a, _) = gm();
        assert_eq!(
            run(&mut s, a, "#gmzone").await,
            ["Usage: #gmzone [Zone ID|Zone Short Name] [Version] [Instance Identifier]"]
        );
        assert_eq!(
            run(&mut s, a, "#gmzone 999999").await,
            [
                "Zone unknown could not be found.",
                "Zone ID 0 could not be found."
            ]
        );
    }
}
