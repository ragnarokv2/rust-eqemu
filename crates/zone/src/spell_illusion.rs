//! SE_Illusion (58) and SE_IllusionCopy (156): `Mob::ApplySpellEffectIllusion` and the reset to the base look
//! when the buff fades (`BuffFadeBySlot`). The look itself is `Server::send_illusion` (illusion.rs).
//! Not ported: `SetFaceAppearance` for a Drakkin illusion (the heritage goes into the packet only), the
//! wear change of an NPC (only clients have materials here), `GetCasterLevel` bonuses.

use crate::Server;
use crate::illusion::Appearance;

/// SE_Illusion
pub(crate) const SE_ILLUSION: i32 = 58;
const SPELL_MINOR_ILLUSION: u16 = 287;
const SPELL_ILLUSION_TREE: u16 = 601;
const SPELL_ILLUSION_FEMALE: u16 = 1731;
const SPELL_ILLUSION_MALE: u16 = 1732;
const RACE_ELEMENTAL: i32 = 75;
const RACE_DRAKKIN: i32 = 522;
/// `AppearanceType::Size`
const AT_SIZE: u16 = 29;
/// `EQ::textures::LastTintableTexture` (tintFeet)
const LAST_TINTABLE_TEXTURE: usize = 6;

impl Server {
    fn target_look(&self, caster: u16) -> Option<(u16, u8, u8, u16, u8)> {
        let t = self.target_of(caster)?;
        // shortcut: the corpse's race is its spawn's, not `use_model` of an NPC's type; the texture is `mount_color`, which is 0xFF
        // for a player corpse and a multitexture or Hero's Forge NPC, and `apply_illusion_to_corpse` does not write it back.
        // a corpse is a mob too (`GetTarget()` of a caster that targets one): its spawn has the race, gender and texture
        // (equip_chest2, the union with mount_color) it was made with
        if let Some(c) = self.entity.corpses.get(&t) {
            let sp = &c.spawn.spawn;
            let race = sp.race as u16;
            return Some((race, sp.gender, sp.mount_color, race, 0));
        }
        let (race, gender, texture) = if let Some(n) = self.entity.npcs.get(&t) {
            (n.race, n.gender, n.texture)
        } else {
            let c = self.entity.clients.get(&t)?;
            (c.race, c.gender, u8::MAX)
        };
        let base_race = self.entity.npcs.get(&t).map_or_else(
            || {
                self.entity
                    .clients
                    .get(&t)
                    .map_or(race, |c| c.pp.race as u16)
            },
            |n| {
                if n.use_model != 0 {
                    n.use_model
                } else {
                    n.npc_type.race
                }
            },
        );
        Some((race, gender, texture, base_race, 0))
    }

    fn target_of(&self, id: u16) -> Option<u16> {
        self.entity
            .clients
            .get(&id)
            .and_then(|c| c.combat.target)
            .or_else(|| self.entity.npcs.get(&id).and_then(|n| n.combat.target))
    }

    /// `Mob::SetFaceAppearance` with the look the mob has and a new Drakkin heritage: OP_SetFace to every client
    /// (the sender too). shortcut: the heritage is sent, not kept on the mob (`Mob::drakkin_heritage`), so a later
    /// illusion packet shows the old one.
    fn set_face_appearance(&mut self, id: u16, heritage: u32) {
        let Some(cur) = self.illusion_cur(id) else {
            return;
        };
        let mut b = vec![0u8; 24];
        b[0] = cur.hair_color;
        b[1] = cur.beard_color;
        b[2] = cur.eye1;
        b[3] = cur.eye2;
        b[4] = cur.hair;
        b[5] = cur.beard;
        b[6] = cur.face;
        b[8..12].copy_from_slice(&heritage.to_le_bytes());
        b[12..16].copy_from_slice(&cur.tattoo.to_le_bytes());
        b[16..20].copy_from_slice(&cur.details.to_le_bytes());
        b[20..24].copy_from_slice(&u32::from(id).to_le_bytes());
        self.entity
            .queue_clients(None, false, eq_rof2::ops::OP_SetFace, &b);
    }

    fn wear_changes(&mut self, id: u16) {
        for slot in 0..=LAST_TINTABLE_TEXTURE {
            self.send_wear_change(id, slot);
        }
    }

    /// `Mob::ApplyIllusionToCorpse(spell_id, corpse)`: the first SE_Illusion of the spell the mob died under
    /// goes to its new corpse (`ApplySpellEffectIllusion` without a caster: a gender illusion, which copies
    /// the caster's target, sends no look). The corpse's spawn takes the look, so who zones in sees it too.
    // shortcut: the C++ goes on to the size appearance packet (a racial illusion) and to the wear change of every tintable
    // slot (spell_effects.cpp:10428, 10559-10561), also for a gender illusion, which is why this returns early for base -1.
    // Port them with the corpse's own `GetEquipmentMaterial` and `GetHerosForgeModel`: `corpse_slot_wear_change` would blank
    // the worn items of an NPC corpse, whose loot holds no equip slots.
    pub(crate) fn apply_illusion_to_corpse(&mut self, spell_id: u16, corpse: u16) {
        let Some(s) = self.spells.get(spell_id) else {
            return;
        };
        let Some(i) = s.formula.effect_id.iter().position(|&e| e == 58) else {
            return;
        };
        let (base, limit, max) = (
            s.formula.base_value[i],
            s.limit_value[i],
            s.formula.max_value[i],
        );
        if base == -1 {
            return;
        }
        let Some(c) = self.entity.corpses.get_mut(&corpse) else {
            return;
        };
        let sp = &mut c.spawn.spawn;
        let (a, size) = racial_illusion(base, limit, max, sp.gender);
        sp.race = u32::from(a.race_id);
        sp.gender = a.gender_id;
        c.loot.illusion = Some((a.race_id, a.gender_id));
        sp.size = size;
        if a.helmet_texture != u8::MAX {
            sp.helm = a.helmet_texture;
        }
        // Mob::SendIllusionPacket: the corpse keeps its own features
        let mut p: eq_rof2::structs::emu::Illusion_Struct = eq_rof2::pod::zeroed();
        p.spawnid = u32::from(corpse);
        p.charname.copy_from_slice(&sp.name);
        p.race = a.race_id;
        p.gender = a.gender_id;
        p.size = size;
        p.texture = a.texture;
        p.helmtexture = a.helmet_texture;
        p.face = u32::from(sp.face);
        p.hairstyle = sp.hairstyle;
        p.haircolor = sp.haircolor;
        p.beard = sp.beard;
        p.beardcolor = sp.beardcolor;
        p.eyecolor1 = sp.eyecolor1;
        p.eyecolor2 = sp.eyecolor2;
        p.drakkin_heritage = if a.drakkin_heritage != u32::MAX {
            a.drakkin_heritage
        } else {
            sp.drakkin_heritage
        };
        p.drakkin_tattoo = sp.drakkin_tattoo;
        p.drakkin_details = sp.drakkin_details;
        self.entity.queue_clients(
            None,
            false,
            eq_rof2::ops::OP_Illusion,
            eq_rof2::pod::bytes(&p),
        );
    }

    /// `Mob::ApplySpellEffectIllusion(spell_id, caster, buffslot, base, limit, max)` on `target`.
    pub(crate) fn apply_spell_effect_illusion(
        &mut self,
        spell_id: u16,
        caster: u16,
        target: u16,
        buffslot: i32,
        (base, limit, max): (i32, i32, i32),
    ) {
        if base == -1 {
            // gender illusions: they copy the caster's target; with none nothing is sent, and the wear changes and the
            // persistence below still follow (spell_effects.cpp:10559-10580)
            if let Some((race, gender, texture, base_race, _)) = self.target_look(caster) {
                let a = if spell_id == SPELL_ILLUSION_MALE || spell_id == SPELL_ILLUSION_FEMALE {
                    Appearance {
                        gender_id: u8::from(spell_id == SPELL_ILLUSION_FEMALE),
                        race_id: base_race,
                        texture,
                        ..Default::default()
                    }
                } else {
                    Appearance {
                        gender_id: u8::from(gender == 0),
                        race_id: race,
                        texture,
                        ..Default::default()
                    }
                };
                self.send_illusion(target, &a);
            }
        } else {
            let current_gender = self
                .entity
                .npcs
                .get(&target)
                .map(|n| n.gender)
                .or_else(|| self.entity.clients.get(&target).map(|c| c.gender))
                .unwrap_or(0);
            let (mut a, race_size) = racial_illusion(base, limit, max, current_gender);
            // a Drakkin takes its heritage with a second packet, OP_SetFace (`SetFaceAppearance`, spell_effects.cpp:10532):
            // the illusion packet itself keeps the heritage the mob has
            let heritage = std::mem::replace(&mut a.drakkin_heritage, u32::MAX);
            self.send_illusion(target, &a);
            if base == RACE_DRAKKIN {
                self.set_face_appearance(target, heritage);
            }
            self.send_appearance(target, AT_SIZE, race_size as u32, true);
        }
        self.wear_changes(target);
        self.illusion_persistence(spell_id, caster, target, buffslot);
    }

    /// The tail of `ApplySpellEffectIllusion`: the buff persists through death when the caster cast it on
    /// itself and has illusion persistence (or the rule is on); Minor Illusion and Illusion: Tree never do.
    fn illusion_persistence(&mut self, spell_id: u16, caster: u16, target: u16, buffslot: i32) {
        let Ok(slot) = usize::try_from(buffslot) else {
            return;
        };
        let persists = caster == target
            && spell_id != SPELL_MINOR_ILLUSION
            && spell_id != SPELL_ILLUSION_TREE
            && (self.rules.b("Spells:IllusionsAlwaysPersist")
                || self.entity.clients.get(&target).is_some_and(|c| {
                    c.mob.buffs.stats.illusion_persistence != 0
                        || c.aa.bonuses.illusion_persistence != 0
                })
                || self
                    .entity
                    .npcs
                    .get(&target)
                    .is_some_and(|n| n.mob.buffs.stats.illusion_persistence != 0)
                // itembonuses.IllusionPersistence: a worn effect (spell_effects.cpp:10570)
                // (a client that is dead or zoning has no spell_mob, so its own mob is built)
                || self
                    .entity
                    .clients
                    .get(&target)
                    .map(|c| crate::combat::client_mob(c, &self.combat_data, &self.rules))
                    .or_else(|| self.spell_mob(target))
                    .is_some_and(|m| m.itembonuses.illusion_persistence != 0));
        if let Some(b) = self
            .buffs_mut(target)
            .and_then(|b| b.slots.get_mut(slot))
            .and_then(Option::as_mut)
        {
            b.row.persistent = u8::from(persists);
        }
    }

    /// SE_IllusionCopy: the caster takes the look and size of its target.
    pub(crate) fn illusion_copy(&mut self, caster: u16, target: u16) {
        if self
            .entity
            .clients
            .get(&target)
            .is_some_and(|c| c.illusion_block)
            && self.entity.clients.contains_key(&caster)
        {
            return;
        }
        let Some((race, gender, texture, _, _)) = self.target_look(caster) else {
            return;
        };
        self.send_illusion(
            target,
            &Appearance {
                gender_id: gender,
                race_id: race,
                texture,
                ..Default::default()
            },
        );
        let size = self
            .target_of(caster)
            .and_then(|t| {
                self.entity
                    .npcs
                    .get(&t)
                    .map(|n| n.size)
                    .or_else(|| self.entity.clients.get(&t).map(|c| c.size))
                    // a corpse has the size it was made with (`GetSize()` of the targeted mob)
                    .or_else(|| self.entity.corpses.get(&t).map(|c| c.spawn.spawn.size))
            })
            .unwrap_or(0.0);
        self.send_appearance(caster, AT_SIZE, size as u32, true);
        self.wear_changes(caster);
    }

    /// `BuffFadeBySlot`'s SE_Illusion / SE_IllusionCopy: the base race, gender and size come back.
    pub(crate) fn illusion_faded(&mut self, id: u16) {
        // SendIllusionPacket(AppearanceStruct{gender_id = GetBaseGender(), race_id = GetBaseRace(), size = GetDefaultRaceSize(..),
        // texture = 0}) (spell_effects.cpp:4342-4351): a race that is not 0, so the profile is not restored and C++ keeps the features
        // the illusion left; here they are the profile's or the type's (`illusion_cur`), which differs only after a Drakkin face
        // change (the shortcut of `set_face_appearance`)
        let Some(cur) = self.illusion_cur(id) else {
            return;
        };
        let size = crate::npc::race_gender_default_height(
            i32::from(cur.raw_race),
            i32::from(cur.base_gender),
        );
        self.send_illusion(
            id,
            &Appearance {
                gender_id: cur.base_gender,
                race_id: cur.raw_race,
                size,
                texture: 0,
                ..Default::default()
            },
        );
        self.wear_changes(id);
    }
}

/// The racial half of `Mob::ApplySpellEffectIllusion` (base is a race): the look and the size of it.
fn racial_illusion(base: i32, limit: i32, max: i32, current_gender: u8) -> (Appearance, f32) {
    let gender_id = if max > 0 && (max != 3 || limit == 0) {
        (max - 1) as u8
    } else {
        crate::default_gender::default_gender(base as u16, current_gender)
    };
    let race_size = crate::npc::race_gender_default_height(base, i32::from(gender_id));
    let mut a = Appearance {
        gender_id,
        race_id: base as u16,
        ..Default::default()
    };
    if base != RACE_ELEMENTAL && base != RACE_DRAKKIN {
        if max > 0 {
            if limit != 0 {
                a.texture = limit as u8;
                a.helmet_texture = if max != 3 { max as u8 } else { limit as u8 };
            }
        } else {
            a.texture = limit as u8;
            a.helmet_texture = max as u8;
        }
    } else if base == RACE_ELEMENTAL {
        a.texture = limit as u8;
    } else {
        a.drakkin_heritage = limit as u32;
    }
    (a, race_size)
}

#[cfg(test)]
mod tests {
    use crate::client::{Client, ClientState};
    use crate::death::Corpse;
    use crate::player_corpse::PlayerCorpseData;

    /// `BuffFadeBySlot` of an illusion sends `AppearanceStruct{gender_id = GetBaseGender(), race_id = GetBaseRace(), size =
    /// GetDefaultRaceSize(..), texture = 0}` (spell_effects.cpp:4342-4351): the base race and gender, the default size and texture
    /// 0 (not 255). Before, it sent the default appearance (texture 255, size 0, which took the illusion race's height).
    #[test]
    fn a_faded_illusion_sends_the_base_look_with_texture_zero() {
        let (mut s, c, _npc) = crate::spell_effects::tests::zone_fixture();
        {
            let cl = s.entity.clients.get_mut(&c).unwrap();
            cl.pp.race = 1;
            cl.pp.gender = 0;
            // under an illusion: another race, size and gender
            cl.race = 128;
            cl.gender = 1;
            cl.size = 9.0;
            cl.outbox.clear();
        }
        s.illusion_faded(c);
        let ill = s.entity.clients[&c]
            .outbox
            .iter()
            .find(|(o, _)| *o == eq_rof2::ops::OP_Illusion)
            .expect("an illusion packet")
            .1
            .clone();
        assert_eq!(u16::from_le_bytes([ill[68], ill[69]]), 1, "the base race");
        assert_eq!(ill[72], 0, "the base gender");
        assert_eq!(ill[73], 0, "texture 0");
        let size = f32::from_le_bytes([ill[88], ill[89], ill[90], ill[91]]);
        assert_eq!(
            size,
            crate::npc::race_gender_default_height(1, 0),
            "the default size"
        );
        assert_eq!(s.entity.clients[&c].race, 1);
    }

    /// `ApplySpellEffectIllusion` marks the buff persistent for `IllusionPersistence` of the items too (spell_effects.cpp:10570):
    /// a worn effect with SE_IllusionPersistence (238). Before, only the spell buffs and the AAs counted.
    #[test]
    fn a_worn_illusion_persistence_makes_the_buff_persistent() {
        use crate::buffs::Buff;
        use eq_db_repos::tables::character_buffs::CharacterBuffs;
        for (worn, persistent) in [(false, 0u8), (true, 1)] {
            let (mut s, c, _npc) = crate::spell_effects::tests::zone_fixture();
            let mut ill = crate::spell_effects::tests::spell(4400, 58, 0, 10, false);
            ill.formula.good_effect = 1;
            s.spells.insert_for_test(ill);
            if worn {
                s.entity.clients.get_mut(&c).unwrap().vitals.worn_fx =
                    vec![crate::spell_bonuses::Fx {
                        id: 238,
                        value: 1,
                        ..Default::default()
                    }];
            }
            let b = s.buffs_mut(c).unwrap();
            b.slots.resize_with(6, || None);
            b.slots[0] = Some(Buff {
                row: CharacterBuffs {
                    spell_id: 4400,
                    caster_level: 30,
                    ticsremaining: 50,
                    ..Default::default()
                },
                caster: c,
            });
            // (a gender illusion with nobody to copy ends at the persistence)
            s.apply_spell_effect_illusion(4400, c, c, 0, (-1, 0, 0));
            let flag = s.buffs_mut(c).unwrap().slots[0]
                .as_ref()
                .unwrap()
                .row
                .persistent;
            assert_eq!(flag, persistent, "worn {worn}");
        }
    }

    /// An NPC's faded illusion goes back to the race of its type, not to its model (`GetBaseRace()`; `use_model` is only what
    /// `Race::Doug` becomes), with texture 0 and the base height.
    #[test]
    fn a_faded_illusion_of_an_npc_returns_to_the_type_race() {
        let (mut s, _c, npc) = crate::spell_effects::tests::zone_fixture();
        {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            let mut t = (*n.npc_type).clone();
            t.race = 12;
            t.gender = 0;
            n.npc_type = std::sync::Arc::new(t);
            // under an illusion of another race, with a model of its own
            n.use_model = 77;
            n.race = 99;
            n.texture = 5;
            n.size = 9.0;
        }
        s.illusion_faded(npc);
        let n = &s.entity.npcs[&npc];
        assert_eq!(n.race, 12, "the type's race");
        assert_eq!(n.texture, 0);
        assert_eq!(n.size, crate::npc::race_gender_default_height(12, 0));
    }

    /// A gender illusion copies the look of the caster's target, whichever mob that is: a corpse too (`GetTarget()` is any
    /// mob). Before, a corpse target counted as none.
    #[test]
    fn a_gender_illusion_copies_a_targeted_corpse() {
        let (mut s, c, _npc) = crate::spell_effects::tests::zone_fixture();
        let mut spawn: crate::structs::emu::NewSpawn_Struct = crate::pod::zeroed();
        spawn.spawn.race = 130;
        spawn.spawn.gender = 1;
        s.entity.corpses.insert(
            4000,
            crate::death::Corpse {
                position: [0.0; 4],
                spawn,
                decay: crate::timer::Timer::new(60_000),
                loot: crate::corpse::CorpseLoot::empty(10, 0),
                player: None,
            },
        );
        s.entity.clients.get_mut(&c).unwrap().combat.target = Some(4000);
        s.entity.clients.get_mut(&c).unwrap().outbox.clear();
        // Illusion: Male (1732) takes the corpse's race with the male gender
        s.apply_spell_effect_illusion(super::SPELL_ILLUSION_MALE, c, c, -1, (-1, 0, 0));
        let (_, b) = s.entity.clients[&c]
            .outbox
            .iter()
            .find(|(op, _)| *op == eq_rof2::ops::OP_Illusion)
            .expect("an illusion packet")
            .clone();
        let p: eq_rof2::structs::emu::Illusion_Struct = eq_rof2::pod::read(&b).unwrap();
        assert_eq!(({ p.race }, p.gender), (130, 0));
    }

    /// SE_IllusionCopy takes the look and the size of the caster's target, a corpse too (spell_effects.cpp:1510-1519). Before,
    /// a corpse sent the size 0.
    #[test]
    fn an_illusion_copy_of_a_targeted_corpse_takes_its_look_and_size() {
        let (mut s, c, _npc) = crate::spell_effects::tests::zone_fixture();
        let mut spawn: crate::structs::emu::NewSpawn_Struct = crate::pod::zeroed();
        spawn.spawn.race = 130;
        spawn.spawn.gender = 1;
        spawn.spawn.size = 7.0;
        s.entity.corpses.insert(
            4000,
            crate::death::Corpse {
                position: [0.0; 4],
                spawn,
                decay: crate::timer::Timer::new(60_000),
                loot: crate::corpse::CorpseLoot::empty(10, 0),
                player: None,
            },
        );
        s.entity.clients.get_mut(&c).unwrap().combat.target = Some(4000);
        s.entity.clients.get_mut(&c).unwrap().outbox.clear();
        s.illusion_copy(c, c);
        let out = &s.entity.clients[&c].outbox;
        let (_, b) = out
            .iter()
            .find(|(op, _)| *op == eq_rof2::ops::OP_Illusion)
            .expect("an illusion packet");
        let p: eq_rof2::structs::emu::Illusion_Struct = eq_rof2::pod::read(b).unwrap();
        assert_eq!(({ p.race }, p.gender), (130, 1));
        // the size: OP_SpawnAppearance of the size type with 7
        let sized = out
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_SpawnAppearance)
            .any(|(_, b)| {
                u16::from_le_bytes([b[2], b[3]]) == super::AT_SIZE
                    && u32::from_le_bytes([b[4], b[5], b[6], b[7]]) == 7
            });
        assert!(sized, "the corpse's size is sent");
    }

    /// A gender illusion with no target to copy sends no illusion packet, but `ApplySpellEffectIllusion` goes on to send every
    /// tintable slot's wear change (spell_effects.cpp:10559-10561). Before, it returned at once.
    #[test]
    fn a_gender_illusion_with_no_target_still_sends_the_wear_changes() {
        use crate::client::{Client, ClientState, ConnState};
        let (mut s, c, _npc) = crate::spell_effects::tests::zone_fixture();
        s.entity.clients.get_mut(&c).unwrap().race = 1;
        let mut o = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        o.client_state = ClientState::Connected;
        o.conn_state = ConnState::ClientConnectFinished;
        let watcher = s.entity.add_client(o);
        s.apply_spell_effect_illusion(4400, c, c, -1, (-1, 0, 0));
        let out = &s.entity.clients[&watcher].outbox;
        let count = |op| out.iter().filter(|(o, _)| *o == op).count();
        assert_eq!(count(eq_rof2::ops::OP_Illusion), 0);
        // every tintable slot (the loop to LastTintableTexture, spell_effects.cpp:10559)
        assert_eq!(
            count(eq_rof2::ops::OP_WearChange),
            super::LAST_TINTABLE_TEXTURE + 1
        );
    }

    /// A Drakkin illusion sends the illusion packet with the heritage the mob has and then OP_SetFace with the spell's
    /// (spell_effects.cpp:10532-10548; found by the `spst` scenario with Illusion: Drakkin of Draton`ra).
    #[test]
    fn a_drakkin_illusion_sets_the_heritage_with_a_face_packet() {
        let (mut s, c, _npc) = crate::spell_effects::tests::zone_fixture();
        s.entity.clients.get_mut(&c).unwrap().outbox.clear();
        s.apply_spell_effect_illusion(10605, c, c, -1, (522, 1, 0));
        let out = &s.entity.clients[&c].outbox;
        let ill = out
            .iter()
            .find(|(o, _)| *o == eq_rof2::ops::OP_Illusion)
            .expect("an illusion");
        // Illusion_Struct.drakkin_heritage (244): the mob's own, not the spell's
        assert_eq!(&ill.1[244..248], [0, 0, 0, 0]);
        let face = out
            .iter()
            .find(|(o, _)| *o == eq_rof2::ops::OP_SetFace)
            .expect("a face change");
        assert_eq!(&face.1[8..12], [1, 0, 0, 0]);
        assert_eq!(&face.1[20..24], u32::from(c).to_le_bytes());
    }

    /// `EntityList::SendIllusionWearChange`: a client that zones in gets the slot looks of an NPC under an
    /// illusion buff (one wear change per tintable slot), and none of an NPC without one.
    #[tokio::test(flavor = "current_thread")]
    async fn a_client_zoning_in_sees_the_wear_changes_of_an_illusioned_npc() {
        let (mut s, c, npc) = crate::spell_effects::tests::zone_fixture();
        // a player's beneficial spell holds on an NPC only when it allows that
        s.entity.npcs.get_mut(&npc).unwrap().ai.special[38] = 1;
        let mut sp = crate::spell_effects::tests::spell(591, 58, 60, 100, false);
        sp.formula.good_effect = 1;
        sp.formula.no_resist = 1;
        s.spells.insert_for_test(sp.clone());
        let count = |s: &crate::Server| {
            s.entity.clients[&c]
                .outbox
                .iter()
                .filter(|(o, p)| {
                    *o == eq_rof2::ops::OP_WearChange && u16::from_le_bytes([p[0], p[1]]) == npc
                })
                .count()
        };
        s.entity.clients.get_mut(&c).unwrap().outbox.clear();
        s.send_illusion_wear_changes(c);
        assert_eq!(count(&s), 0, "no illusion, no wear changes");
        let m = s.spell_mob(c).unwrap();
        s.land_spell(c, npc, &m, &sp).await;
        s.entity.clients.get_mut(&c).unwrap().outbox.clear();
        s.send_illusion_wear_changes(c);
        assert_eq!(count(&s), 7);
    }

    /// Mob::ApplyIllusionToCorpse: the corpse of a player who died as a skeleton (SE_Illusion base 60) is a
    /// skeleton too, in its spawn and to the clients there. Before, the corpse kept the player's own race.
    #[tokio::test(flavor = "current_thread")]
    async fn a_corpse_keeps_the_illusion_its_player_died_under() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        let watcher = s.entity.add_client(c);
        let mut sp = crate::spell_effects::tests::spell(590, 58, 60, 100, false);
        sp.limit_value[0] = 0;
        s.spells.insert_for_test(sp);
        let mut corpse = Corpse {
            position: [0.0; 4],
            spawn: crate::pod::zeroed(),
            decay: crate::timer::Timer::new(600_000),
            loot: crate::corpse::CorpseLoot::empty(20, 0),
            player: Some(PlayerCorpseData::for_test(7, b"Player")),
        };
        corpse.spawn.spawn.race = 1;
        corpse.loot.race = 1;
        let id = s.add_player_corpse(corpse, None);
        s.apply_illusion_to_corpse(590, id);
        assert_eq!({ s.entity.corpses[&id].spawn.spawn.race }, 60);
        // the illusion changes the race, not the base race
        let i = s.corpse_info(&s.entity.corpses[&id]);
        assert_eq!((i.race, i.base_race), (60, 1));
        let p = s.entity.clients[&watcher]
            .outbox
            .iter()
            .find(|(op, _)| *op == eq_rof2::ops::OP_Illusion)
            .map(|(_, b)| b.clone())
            .expect("an illusion packet");
        assert_eq!(
            u32::from_le_bytes(p[..4].try_into().unwrap()),
            u32::from(id)
        );
    }
}
