//! The zone controller (`Zone:UseZoneController`, `NPC::SpawnZoneController`, `Mob::DispatchZoneControllerEvent`): an
//! invisible, untargetable NPC of type 10 that every zone gets. Its script (`<zone>/zone_controller.lua`,
//! `global/zone_controller.lua`) hears the zone events of every NPC: `event_spawn_zone`, `event_despawn_zone`,
//! `event_death_zone` and `event_loot_zone` (a non-zero return stops the loot).
//!
//! `Zone:EnableZoneControllerGlobals`: upstream gives the controller a quest global cache only with it. Here quest
//! globals are read from the `quest_globals` table at each call, so the controller always sees them (kept as a
//! known difference).

use std::sync::Arc;

use eq_quest_lua::EntRef;

use crate::Server;
use crate::npc::Npc;
use crate::npc_types::NpcType;
use crate::quest::Event;

/// `ZONE_CONTROLLER_NPC_ID` (common/features.h)
pub const ZONE_CONTROLLER_NPC_ID: u32 = 10;

/// The special abilities of the controller NPC (`NPC::SpawnZoneController`)
const ABILITIES: &str = "1,1,3000,50^12,1^14,1^16,1^18,1^19,1^20,1^21,1^22,1^23,1^24,1^25,1^26,1^32,1^33,1^35,1^46,1^47,1^48,1^49,1^50,1^52,1^53,1^54,1^55,1^56,1^57,1";

impl Server {
    /// `NPC::SpawnZoneController`: the controller NPC of the zone (false when the rule is off).
    pub(crate) fn spawn_zone_controller(&mut self) -> bool {
        if !self.rules.b("Zone:UseZoneController") {
            return false;
        }
        let globals = self.rules.b("Zone:EnableZoneControllerGlobals");
        crate::log!(Debug, "zone controller: quest globals {globals}");
        let mut t = NpcType {
            npc_id: ZONE_CONTROLLER_NPC_ID,
            name: "zone_controller".into(),
            current_hp: 2_000_000_000,
            max_hp: 2_000_000_000,
            race: 240,
            size: 0.1,
            gender: 2,
            class_: 1,
            deity: 1,
            level: 200,
            texture: 3,
            runspeed: 0.0,
            bodytype: 11,
            skip_global_loot: true,
            findable: false,
            trackable: false,
            untargetable: true,
            // the memset type's flymode 0 overrides the constructor's GravityBehavior::Flying
            flymode: 0,
            special_abilities: ABILITIES.into(),
            ..Default::default()
        };
        // prim_melee_type / sec_melee_type 28: the weapon models are not used
        t.combat.hp_regen = 100_000_000;
        let n = Npc::new(Arc::new(t), 0, [30000.0, 10000.0, -10000.0, 0.0], None);
        self.add_npc(n);
        true
    }

    /// `Mob::IsZoneController`
    pub(crate) fn is_zone_controller(&self, id: u16) -> bool {
        self.entity
            .npcs
            .get(&id)
            .is_some_and(|n| n.npc_type.npc_id == ZONE_CONTROLLER_NPC_ID)
    }

    /// `entity_list.GetNPCByNPCTypeID(ZONE_CONTROLLER_NPC_ID)` when `Zone:UseZoneController` is on
    fn zone_controller_entity(&self) -> Option<u16> {
        if !self.rules.b("Zone:UseZoneController") {
            return None;
        }
        self.entity
            .npcs
            .iter()
            .find(|(_, n)| n.npc_type.npc_id == ZONE_CONTROLLER_NPC_ID)
            .map(|(id, _)| *id)
    }

    /// `parse->HasQuestSub(ZONE_CONTROLLER_NPC_ID, event)` for the controller of this zone
    fn zone_controller_listens(&self, controller: u16, event: Event) -> bool {
        self.quests.as_ref().is_some_and(|q| {
            q.npc_has_sub_cached(ZONE_CONTROLLER_NPC_ID, event, || {
                let mut snap = self.snap_begin();
                self.snap_add(&mut snap, u32::from(controller));
                snap
            })
        })
    }

    /// `Mob::DispatchZoneControllerEvent`: the controller's script hears an event about `init` (the mob the event is
    /// about: a spawned or despawned NPC, a killer). Not for the controller's own events.
    pub(crate) fn dispatch_zone_controller_event(
        &mut self,
        event: Event,
        init: Option<EntRef>,
        data: &str,
        extra: &[EntRef],
    ) -> i32 {
        let Some(c) = self.zone_controller_for(event, init) else {
            return 0;
        };
        self.quest_event_npc(event, c, init, data, 0, extra)
    }

    /// The controller that hears `event` about `init`, if there is one with a script for it
    pub(crate) fn zone_controller_for(&self, event: Event, init: Option<EntRef>) -> Option<u16> {
        let c = self.zone_controller_entity()?;
        (!init.is_some_and(|i| self.is_zone_controller(i.id as u16))
            && self.zone_controller_listens(c, event))
        .then_some(c)
    }

    /// `Corpse::LootItem`'s `EVENT_LOOT_ZONE` for the controller: true when its script stops the loot.
    pub(crate) fn zone_controller_loot(
        &mut self,
        looter: u16,
        data: &str,
        item: eq_quest_lua::ItemInfo,
        corpse: EntRef,
    ) -> bool {
        let Some(c) = self.zone_controller_entity() else {
            return false;
        };
        if !self.zone_controller_listens(c, Event::LootZone) {
            return false;
        }
        self.quest_event_npc_loot_zone(c, looter, data, item, corpse) != 0
    }
}
