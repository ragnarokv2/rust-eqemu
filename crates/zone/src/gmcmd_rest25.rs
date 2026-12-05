//! #set hero_model and #set temporary_name (zone/gm_commands/set, upstream 1d9cb5c).
//! Fixed vs C++: `#set hero_model [Model] [Slot]` and the model-only form dereference the target without a
//! check upstream (a crash with no target); without a target they do nothing here.
//! `#set temporary_name` renames a player too, as upstream (`Mob::TempName`): the mob name changes and goes to
//! every client, the saved name (`pp.name`) stays.

use eq_rof2::ops::OP_WearChange;
use eq_rof2::structs::emu::WearChange_Struct;

use crate::Server;
use crate::gmcmd::{Sep, to_int};
use crate::structs::emu::Spawn_Struct;

impl Server {
    pub(crate) async fn run_sub_rest25(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "SetHeroModel" => self.set_hero_model(id, sep),
            "SetTemporaryName" => self.set_temporary_name(id, sep),
            _ => return false,
        }
        true
    }

    /// Mob::SendTextureWC: one OP_WearChange to everyone, the colour of the slot as it is worn; the mob keeps
    /// the texture (SetMobTextureProfile)
    fn send_texture_wc(&mut self, t: u16, slot: u8, texture: u32, hero_forge_model: u32) {
        let color = self.entity.clients.get(&t).map_or(0, |c| {
            let mut s: Spawn_Struct = crate::pod::zeroed();
            c.fill_equipment(&mut s);
            s.equipment_tint
                .Slot
                .get(usize::from(slot))
                .map_or(0, |x| x.Color)
        });
        let mut w: WearChange_Struct = eq_rof2::pod::zeroed();
        w.spawn_id = t;
        w.material = texture;
        w.hero_forge_model = hero_forge_model;
        w.color.Color = color;
        w.wear_slot_id = slot;
        if let Some(m) = self.entity.mob_mut(t) {
            m.set_texture_profile(slot, texture);
        }
        self.entity
            .queue_clients(Some(t), false, OP_WearChange, eq_rof2::pod::bytes(&w));
    }

    fn set_hero_model(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 || !sep.is_number(2) {
            self.gm_msg(id, "Usage: #set hero_model [Hero Model]");
            self.gm_msg(id, "Usage: #set hero_model [Hero Model] [Slot]");
            self.gm_msg(id, "Example: #heromodel 63");
            return;
        }
        let Some(t) = self.gm_target(id) else { return };
        let model = to_int(&sep.a(2)) as u32;
        if sep.argnum > 2 {
            let slot = to_int(&sep.a(3)) as u8;
            self.send_texture_wc(t.id(), slot, 0, model);
        } else {
            if model == 0 {
                self.gm_msg(id, "Hero's Forge Model must be greater than 0.");
                return;
            }
            // model * 1000 + texture * 100 + wearslot: the command takes the model, the packet wants model * 100
            let model = model.wrapping_mul(100);
            for slot in 0..7u8 {
                self.send_texture_wc(t.id(), slot, 0, model.wrapping_add(u32::from(slot)));
            }
        }
    }

    fn set_temporary_name(&mut self, id: u16, sep: &Sep) {
        let usage = |s: &mut Self| {
            s.gm_msg(id, "Usage: #set temporary_name [New Name]");
            s.gm_msg(
                id,
                "Note: This command requires a target, even if the target is yourself.",
            );
        };
        if sep.argnum < 2 {
            usage(self);
            return;
        }
        let Some(t) = self.gm_target(id) else {
            usage(self);
            return;
        };
        let name = sep.a(2);
        let current = self.gm_name(t);
        self.quest_temp_name(
            t.id(),
            if name.is_empty() {
                None
            } else {
                Some(name.clone())
            },
        );
        if name.is_empty() {
            self.gm_msg(id, "Restored your target's original name.");
        } else {
            self.gm_msg(id, &format!("Renamed {current} to {name} temporarily."));
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::gmcmd_rest::tests::{gm, run};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    #[tokio::test]
    async fn temporary_name_and_hero_model() {
        let (mut s, a, _b) = gm();
        assert_eq!(
            run(&mut s, a, "#set temporary_name").await,
            [
                "Usage: #set temporary_name [New Name]",
                "Note: This command requires a target, even if the target is yourself."
            ]
        );
        assert_eq!(run(&mut s, a, "#set hero_model").await.len(), 3);
        let n = s.add_npc(Npc::new(
            std::sync::Arc::new(NpcType {
                name: "a_bat".into(),
                ..NpcType::default()
            }),
            0,
            [0.0; 4],
            None,
        ));
        s.entity.clients.get_mut(&a).unwrap().combat.target = Some(n);
        let r = run(&mut s, a, "#set temporary_name Fluffy").await;
        assert!(r[0].ends_with("to Fluffy temporarily."), "{r:?}");
        assert!(s.entity.npcs[&n].name.starts_with(b"Fluffy"));
        // a player: the mob name changes, the saved one does not
        let b = s.entity.clients.keys().copied().find(|&i| i != a).unwrap();
        s.entity.clients.get_mut(&b).unwrap().combat.target = None;
        s.entity.clients.get_mut(&a).unwrap().combat.target = Some(b);
        let r = run(&mut s, a, "#set temporary_name Zed").await;
        assert_eq!(r, ["Renamed Other to Zed temporarily."]);
        assert!(s.entity.clients[&b].name.starts_with(b"Zed"));
        assert_eq!(s.entity.clients[&a].name, b"Admin");
        assert_eq!(
            run(&mut s, a, "#set hero_model 0").await,
            ["Hero's Forge Model must be greater than 0."]
        );
    }
}
