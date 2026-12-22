//! Spell projectiles (the mage bolt line and other `ST_TargetOptional` spells): `Mob::TrySpellProjectile`
//! (spell_effects.cpp:9621) fires a visible bolt and `Mob::ProjectileAttack` (special_attacks.cpp:1250) lands the spell
//! when the bolt has flown for the time predicted from its speed and the distance (recalculated while the target
//! moves). `Mob::ProjectileAnimation` is the bolt's `OP_SomeItemPacketMaybe` picture: the spell file's graphic
//! (`Spells:UseLiveSpellProjectileGFX`), a fire item for fire spells (`Spells:FRProjectileItem_NPC` for an NPC, the
//! SoF one for a player) or an arrow.
//!
//! The archery and throwing projectile attacks of a player (`ProjectileAtk` skill 7 and 51) fly here too
//! (`try_projectile_attack` and `land_ranged_projectile` in special_attacks.rs).
//! Not ported: the casting animation override of `DoAnim`.

use eq_rof2::ops::OP_SomeItemPacketMaybe;

use crate::Server;
use crate::item_data::ItemData;
use crate::spell_data::SpellData;
use eq_rof2::structs::emu::Arrow_Struct;

/// MAX_SPELL_PROJECTILE: the bolts one mob can have in the air
const MAX_SPELL_PROJECTILE: usize = 10;
/// the arrow item of `ProjectileAnimation` without an item
const ARROW_ITEM: u32 = 8005;
const RESIST_FIRE: i32 = 2;
/// the 3.14 the C++ uses for the arc length (not pi)
#[allow(clippy::approx_constant)]
const ARC_PI: f32 = 3.14;

/// The items of a ranged shot (`tProjatk` `ranged_id`, `ammo_id`, `ammo_slot`): what the procs of the
/// hit look at when the shot arrives. A thrown item is the range item and `ammo_id` is 0.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShotItems {
    pub range_id: u32,
    pub ammo_id: u32,
    pub ammo_slot: i16,
}

/// One bolt in flight (`tProjatk` for a spell).
#[derive(Clone, Debug)]
pub struct SpellProjectile {
    pub target: u16,
    pub spell: u16,
    /// ms flown so far
    pub increment: u32,
    /// ms the flight takes (`hit_increment`)
    pub hit_increment: u16,
    pub origin: [f32; 3],
    pub tlast: [f32; 2],
    pub speed: f32,
    /// a ranged attack in flight (`Combat:ProjectileDmgOnImpact`): (skill, weapon damage); `spell` is then 0
    pub ranged: Option<(usize, i64)>,
    /// the items of that ranged attack
    pub shot: ShotItems,
}

/// The flight time of a bolt over `distance` (`TrySpellProjectile` / `ProjectileAttack`): the distance is
/// adjusted for the speed up to 125, an arc length up to 200 and a tightened arc over that. Returns
/// (hit time in ms, arc angle).
fn flight(mut distance: f32, speed: f32) -> (f32, f32) {
    let mut arc = 0.0f32;
    if distance <= 125.0 {
        let distance_mod = (speed - 4.0) * -20.0;
        distance += distance * distance_mod / 100.0;
    } else if distance <= 200.0 {
        distance = ARC_PI * (distance / 2.0);
    } else {
        arc = (50.0 - ((distance - 200.0) * 0.266)).max(20.0);
        distance *= 1.30;
        distance = ARC_PI * (distance / 2.0);
    }
    (1200.0 + (10.0 * distance / speed), arc)
}

fn distance3(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

impl Server {
    /// `Mob::ProjectileAnimation(to, item_id, is_arrow, speed, angle, tilt, arc, idfile)` for a spell bolt: the
    /// picture of a bolt flying from `from` to `to`, shown to the clients near.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn projectile_animation(
        &mut self,
        from: u16,
        to: u16,
        item_id: u32,
        is_arrow: bool,
        speed: f32,
        arc: f32,
        id_file: Option<&str>,
    ) {
        self.projectile_animation_aimed(from, to, item_id, is_arrow, speed, 0.0, 0.0, arc, id_file)
            .await;
    }

    /// `Mob::ProjectileAnimation` with the angle and tilt of the call (0: the heading to the target, 125)
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn projectile_animation_aimed(
        &mut self,
        from: u16,
        to: u16,
        item_id: u32,
        is_arrow: bool,
        speed: f32,
        angle: f32,
        tilt: f32,
        arc: f32,
        id_file: Option<&str>,
    ) {
        // `skillInUse` defaults to `SkillArchery` (mob.h:340): the picture flies as the item type of an archery shot (27), not
        // as the type of the item that gives it
        self.projectile_animation_skill(
            from,
            to,
            item_id,
            is_arrow,
            speed,
            angle,
            tilt,
            arc,
            id_file,
            eq_formulas::mob::skill::ARCHERY,
        )
        .await;
    }

    /// `Mob::SendItemAnimation`: the picture of a client's arrow or thrown item flying at the target (its own item
    /// type and model, the heading to the target, tilt 125, arc 50), when the damage is done at once.
    pub(crate) fn send_item_animation(&mut self, from: u16, to: u16, slot: i16, skill: usize) {
        let Some(item) = (self.entity.clients.get(&from))
            .and_then(|c| c.items.inv.get(slot))
            .map(|i| i.item.clone())
        else {
            return;
        };
        self.send_arrow(
            from,
            to,
            &item,
            item.ItemType,
            skill,
            4.0,
            0.0,
            0.0,
            0.0,
            None,
        );
    }

    /// `Mob::ProjectileAnimation` with its `skillInUse`: a skill (not 0) shows the item type of the skill
    /// (`GetItemTypeBySkill`) in place of the arrow's 27 and of the item's own.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn projectile_animation_skill(
        &mut self,
        from: u16,
        to: u16,
        item_id: u32,
        is_arrow: bool,
        speed: f32,
        angle: f32,
        tilt: f32,
        arc: f32,
        id_file: Option<&str>,
        skill: usize,
    ) {
        let wanted = if item_id == 0 { ARROW_ITEM } else { item_id };
        self.load_items(vec![wanted]).await;
        let Some(item) = self.get_item(wanted) else {
            return;
        };
        // (`if (IsArrow) item_type = 27; if (!item_type && !skillInUse) item_type = item->ItemType; else if (skillInUse) ...`)
        let item_type = if skill != 0 {
            crate::combat::item_type_by_skill(skill)
        } else if is_arrow {
            27
        } else {
            item.ItemType
        };
        self.send_arrow(
            from, to, &item, item_type, skill, speed, angle, tilt, arc, id_file,
        );
    }

    /// The `Arrow_Struct` of ProjectileAnimation / SendItemAnimation to the clients near `from`.
    #[allow(clippy::too_many_arguments)]
    fn send_arrow(
        &mut self,
        from: u16,
        to: u16,
        item: &ItemData,
        item_type: u8,
        skill: usize,
        speed: f32,
        angle: f32,
        tilt: f32,
        arc: f32,
        id_file: Option<&str>,
    ) {
        let (Some(src), Some(dst)) = (self.combat_body(from), self.combat_body(to)) else {
            return;
        };
        let speed = if speed == 0.0 { 4.0 } else { speed };
        // CalculateHeadingToTarget
        let angle = if angle == 0.0 {
            eq_map::position::calculate_heading_angle_between_positions(
                src.pos[0], src.pos[1], dst.pos[0], dst.pos[1],
            )
        } else {
            angle
        };
        // (a skill past the stock ids (a fork's own ranged skill, as a gun's) is no animation of the client's, so it flies as
        // Archery. Skill 0 goes out as 0: the Archery default is the callers' (`projectile_animation_aimed`), as upstream's is
        // `ProjectileAnimation`'s parameter)
        let skill = if skill > eq_formulas::mob::HIGHEST_SKILL {
            eq_formulas::mob::skill::ARCHERY
        } else {
            skill
        };
        let mut p: Arrow_Struct = eq_rof2::pod::zeroed();
        p.r#type = 1;
        // the packet carries y before x
        (p.src_y, p.src_x, p.src_z) = (src.pos[1], src.pos[0], src.pos[2]);
        p.source_id = u32::from(from);
        p.target_id = u32::from(to);
        p.item_id = item.ID;
        p.item_type = item_type;
        p.skill = skill as u8;
        p.velocity = speed;
        p.launch_angle = angle;
        p.tilt = if tilt == 0.0 { 125.0 } else { tilt };
        p.arc = if arc == 0.0 { 50.0 } else { arc };
        p.unknown088 = 125;
        p.unknown092 = 16;
        // the item's model, or the spell's when it is an item model ("IT...")
        let model = id_file.filter(|f| f.starts_with("IT")).map_or_else(
            || eq_db_repos::latin1_decode(&crate::pod::cstr(&item.IDFile)),
            str::to_string,
        );
        crate::pod::strn0cpy(&mut p.model_name, model.as_bytes());
        self.entity.queue_close_clients(
            from,
            false,
            200.0,
            OP_SomeItemPacketMaybe,
            eq_rof2::pod::bytes(&p),
        );
    }

    /// `Mob::TryProjectileAttack`: the shot of a ranged attack flies at the target and its damage is done when it
    /// arrives (`Combat:ProjectileDmgOnImpact`). `item` is the picture (the ammo), 0 for the arrow. False when the
    /// mob has all its shots in the air.
    pub(crate) async fn try_projectile_attack(
        &mut self,
        source: u16,
        target: u16,
        skill: usize,
        damage: i64,
        item: u32,
        speed: f32,
    ) -> bool {
        let (Some(src), Some(dst)) = (self.combat_body(source), self.combat_body(target)) else {
            return false;
        };
        let slots = self.spell_projectiles.entry(source).or_default();
        if slots.len() >= MAX_SPELL_PROJECTILE {
            return false;
        }
        let from = [src.pos[0], src.pos[1], src.pos[2]];
        let (hit, _) = flight(distance3(from, [dst.pos[0], dst.pos[1], dst.pos[2]]), speed);
        slots.push(SpellProjectile {
            target,
            spell: 0,
            increment: 1,
            hit_increment: hit as u16,
            origin: from,
            tlast: [0.0, 0.0],
            speed,
            ranged: Some((skill, damage)),
            shot: ShotItems::default(),
        });
        // `SendItemAnimation(other, item, skillInUse, speed)`: the shot item's own type and model and the skill
        // (the wire skill is the animation, the item's skill: Archery for a bow, Throwing for a thrown item)
        self.load_items(vec![item]).await;
        if let Some(it) = self.get_item(item).filter(|_| item != 0) {
            self.send_arrow(
                source,
                target,
                &it,
                it.ItemType,
                skill,
                speed,
                0.0,
                0.0,
                0.0,
                None,
            );
        } else {
            // an NPC's shot (`NPC::DoRangedAttackDmg`): the ammo model "IT10" showing its skill's item type
            Box::pin(self.projectile_animation_skill(
                source,
                target,
                0,
                false,
                speed,
                0.0,
                0.0,
                0.0,
                Some("IT10"),
                skill,
            ))
            .await;
        }
        true
    }

    /// The items of the shot `source` fired last (after a `try_projectile_attack` that was true).
    pub(crate) fn set_shot_items(&mut self, source: u16, shot: ShotItems) {
        if let Some(p) = self
            .spell_projectiles
            .get_mut(&source)
            .and_then(|l| l.last_mut())
        {
            p.shot = shot;
        }
    }

    /// `Mob::TrySpellProjectile(spell_target, spell_id, speed)`: a bolt of the spell flies at the target. False when
    /// the mob has all its bolts in the air.
    pub(crate) async fn try_spell_projectile(
        &mut self,
        caster: u16,
        target: u16,
        spell: &SpellData,
        speed: f32,
    ) -> bool {
        let (Some(src), Some(dst)) = (self.combat_body(caster), self.combat_body(target)) else {
            return false;
        };
        let slots = self.spell_projectiles.entry(caster).or_default();
        if slots.len() >= MAX_SPELL_PROJECTILE {
            return false;
        }
        let from = [src.pos[0], src.pos[1], src.pos[2]];
        let mut arc = 0.0;
        // no line of sight check: a bolt without one simply goes into whatever barrier is there, and the mana is lost
        if self.melee_los(src, dst) {
            let (hit, a) = flight(distance3(from, [dst.pos[0], dst.pos[1], dst.pos[2]]), speed);
            arc = a;
            self.spell_projectiles
                .entry(caster)
                .or_default()
                .push(SpellProjectile {
                    target,
                    spell: spell.id,
                    increment: 1,
                    hit_increment: hit as u16,
                    origin: from,
                    tlast: [0.0, 0.0],
                    speed,
                    ranged: None,
                    shot: ShotItems::default(),
                });
        }
        // the graphic: the spell file's (Spells:UseLiveSpellProjectileGFX), a fire bolt, or an arrow
        if self.rules.b("Spells:UseLiveSpellProjectileGFX") {
            let file = spell.extra.player_1.clone();
            Box::pin(self.projectile_animation(caster, target, 0, false, speed, arc, Some(&file)))
                .await;
        } else if spell.formula.resist_type == RESIST_FIRE {
            let rule = if self.entity.clients.contains_key(&caster) {
                "Spells:FRProjectileItem_SOF"
            } else {
                "Spells:FRProjectileItem_NPC"
            };
            // (`GetItem(uint32)` finds no item for a negative id: nothing is shown. 0 is the arrow.)
            if let Ok(item) = u32::try_from(self.rules.i(rule)) {
                Box::pin(self.projectile_animation(caster, target, item, false, speed, arc, None))
                    .await;
            }
        } else {
            Box::pin(self.projectile_animation(caster, target, 0, true, speed, arc, None)).await;
        }
        true
    }

    /// `Mob::ProjectileAttack` for every caster with bolts in the air: a bolt's time is recalculated while the
    /// target moves, and a bolt that has flown its time lands the spell.
    pub(crate) async fn process_spell_projectiles(&mut self) {
        if self.spell_projectiles.is_empty() {
            return;
        }
        let frame_ms = self
            .zone
            .as_ref()
            .map_or(0.0, |z| z.spawns.frame_time * 1000.0);
        let casters: Vec<u16> = self.spell_projectiles.keys().copied().collect();
        for caster in casters {
            // (AI_Process: a sleeping caster's projectiles stay where they are)
            if self.entity.npcs.get(&caster).is_some_and(|n| n.asleep) {
                continue;
            }
            let Some(mut slots) = self.spell_projectiles.remove(&caster) else {
                continue;
            };
            let mut landed: Vec<(u16, u16)> = vec![];
            let mut landed_ranged: Vec<(u16, usize, i64, ShotItems)> = vec![];
            slots.retain_mut(|p| {
                if let Some(t) = self.combat_body(p.target)
                    && self.entity.mob_ref(p.target).is_some_and(|m| m.moving)
                    && (p.tlast[0] != t.pos[0] || p.tlast[1] != t.pos[1])
                {
                    p.tlast = [t.pos[0], t.pos[1]];
                    let d = distance3([t.pos[0], t.pos[1], t.pos[2]], p.origin);
                    // the same distance rules as the cast (without the arc angle)
                    let (hit, _) = flight(d, p.speed);
                    p.hit_increment = hit as u16;
                }
                if p.hit_increment <= p.increment as u16 {
                    if let Some((skill, damage)) = p.ranged {
                        landed_ranged.push((p.target, skill, damage, p.shot));
                    } else {
                        landed.push((p.target, p.spell));
                    }
                    false
                } else {
                    p.increment += frame_ms as u32;
                    true
                }
            });
            if !slots.is_empty() {
                self.spell_projectiles
                    .entry(caster)
                    .or_default()
                    .extend(slots);
            }
            for (target, skill, damage, shot) in landed_ranged {
                Box::pin(self.land_ranged_projectile(caster, target, skill, damage, shot)).await;
            }
            for (target, spell) in landed {
                let Some(entry) = self.spells.get(spell).cloned() else {
                    continue;
                };
                if self.entity.mob_ref(target).is_none() {
                    continue;
                }
                if let Some(mob) = self.spell_mob_for(caster, &entry) {
                    // ProjectileAttack: SpellOnTarget(.., isproc = true)
                    let before = std::mem::replace(&mut self.cast_is_proc, true);
                    Box::pin(self.land_spell(caster, target, &mob, &entry)).await;
                    self.cast_is_proc = before;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spell_effects::tests::{spell, zone_fixture};

    /// The flight time: 1200 ms plus 10 * distance / speed, the distance changed by the speed up to 125 (a speed of 4 is
    /// the baseline), and an arc beyond.
    #[test]
    fn the_flight_time_follows_the_distance_and_speed() {
        // speed 4: no change under 125
        assert_eq!(flight(100.0, 4.0).0, 1200.0 + 10.0 * 100.0 / 4.0);
        // slower than 4 stretches a short distance: (1.5 - 4) * -20 = +50 percent
        assert_eq!(flight(100.0, 1.5).0, 1200.0 + 10.0 * 150.0 / 1.5);
        // 150: the arc of half the circumference
        assert_eq!(flight(150.0, 4.0).0, 1200.0 + 10.0 * (ARC_PI * 75.0) / 4.0);
        // over 200 the arc angle falls (never under 20) and the distance grows by 30 percent first
        let (hit, arc) = flight(300.0, 4.0);
        assert!((20.0..50.0).contains(&arc));
        assert_eq!(hit, 1200.0 + 10.0 * (ARC_PI * (300.0 * 1.30 / 2.0)) / 4.0);
    }

    /// A spell's projectile (`ProjectileAnimation` without `skillInUse`, which defaults to Archery) is the item type of an archery
    /// shot, 27, whatever the item that gives the picture is (spell_effects.cpp:9700-9719, special_attacks.cpp:1811-1818). Before, a
    /// picture item of another type (a fire ball item, type 45) sent its own.
    #[tokio::test]
    async fn a_spell_projectile_has_the_item_type_of_an_archery_shot() {
        let (mut s, client, npc) = zone_fixture();
        let mut src = crate::item_data::DbItems::default();
        let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        d.ID = 1005;
        d.ItemType = 45;
        src.insert(d);
        s.items.source = Box::new(src);
        s.entity.clients.get_mut(&client).unwrap().position = [0.0; 4];
        s.entity.npcs.get_mut(&npc).unwrap().position = [10.0, 0.0, 0.0, 0.0];
        s.projectile_animation(npc, client, 1005, false, 0.0, 0.0, None)
            .await;
        let (_, b) = std::mem::take(&mut s.entity.clients.get_mut(&client).unwrap().outbox)
            .into_iter()
            .rfind(|(op, _)| *op == OP_SomeItemPacketMaybe)
            .unwrap();
        let p: Arrow_Struct = eq_rof2::pod::read(&b).unwrap();
        assert_eq!(({ p.item_type }, { p.skill }), (27, 7));
    }

    /// Lua `Mob:ProjectileAnimation(to, item, arrow, speed, angle, tilt)`: the angle and tilt of the call go out
    /// (0 still means the heading and 125). Before, the call was nil and the two were always computed.
    #[tokio::test]
    async fn a_script_projectile_keeps_its_angle_and_tilt() {
        let (mut s, client, npc) = zone_fixture();
        let mut src = crate::item_data::DbItems::default();
        let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        d.ID = ARROW_ITEM;
        src.insert(d);
        s.items.source = Box::new(src);
        s.entity.clients.get_mut(&client).unwrap().position = [0.0; 4];
        s.entity.npcs.get_mut(&npc).unwrap().position = [10.0, 0.0, 0.0, 0.0];
        let sent = |s: &mut crate::Server| {
            let c = s.entity.clients.get_mut(&client).unwrap();
            let (op, b) = std::mem::take(&mut c.outbox).pop().unwrap();
            assert_eq!(op, OP_SomeItemPacketMaybe);
            let p: Arrow_Struct = eq_rof2::pod::read(&b).unwrap();
            ({ p.launch_angle }, { p.tilt })
        };
        s.projectile_animation_aimed(npc, client, 0, true, 0.0, 90.0, 200.0, 0.0, None)
            .await;
        assert_eq!(sent(&mut s), (90.0, 200.0));
        s.projectile_animation_aimed(npc, client, 0, true, 0.0, 0.0, 0.0, 0.0, None)
            .await;
        assert_eq!(sent(&mut s).1, 125.0);
    }

    /// `Mob::TryProjectileAttack` -> `SendItemAnimation`: the packet carries the shot's skill (the client picks the
    /// attack animation from it), the item's own type and model; an NPC's shot is `ProjectileAnimation` with "IT10".
    #[tokio::test]
    async fn a_ranged_shot_packet_carries_skill_item_type_and_model() {
        use eq_formulas::mob::skill as sk;
        let (mut s, client, npc) = zone_fixture();
        let mut src = crate::item_data::DbItems::default();
        for (id, ty, file) in [(1001u32, 27u8, "IT90010"), (1002, 19, "IT63")] {
            let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
            d.ID = id;
            d.ItemType = ty;
            crate::pod::strn0cpy(&mut d.IDFile, file.as_bytes());
            src.insert(d);
        }
        s.items.source = Box::new(src);
        s.entity.clients.get_mut(&client).unwrap().position = [0.0; 4];
        s.entity.npcs.get_mut(&npc).unwrap().position = [10.0, 0.0, 0.0, 0.0];
        // (skill, item, wire skill, item type, model); the shot flies from the client at the NPC
        let cases = [
            (sk::ARCHERY, 1001, 7u8, 27u8, "IT90010"),
            (sk::THROWING, 1002, 51, 19, "IT63"),
        ];
        for (skill, item, wire, ty, model) in cases {
            assert!(
                s.try_projectile_attack(client, npc, skill, 5, item, 4.0)
                    .await
            );
            s.spell_projectiles.clear();
            // the NPC is the one near the shooter that gets the packet: read it from the client's outbox
            let (op, b) = std::mem::take(&mut s.entity.clients.get_mut(&client).unwrap().outbox)
                .pop()
                .unwrap();
            assert_eq!(op, OP_SomeItemPacketMaybe);
            let p: Arrow_Struct = eq_rof2::pod::read(&b).unwrap();
            assert_eq!(
                ({ p.skill }, { p.item_type }, { p.item_id }),
                (wire, ty, item)
            );
            assert_eq!(crate::pod::cstr(&{ p.model_name }), model.as_bytes());
        }
    }

    /// A spell bolt or a quest's ProjectileAnimation flies as Archery (upstream's default skillInUse), and a skill
    /// past the stock ids (a fork's own gun skill) never reaches the wire.
    #[tokio::test]
    async fn a_bolt_and_a_fork_skill_send_the_archery_animation() {
        let (mut s, client, npc) = zone_fixture();
        let mut src = crate::item_data::DbItems::default();
        let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        d.ID = ARROW_ITEM;
        d.ItemType = 27;
        src.insert(d);
        s.items.source = Box::new(src);
        s.entity.clients.get_mut(&client).unwrap().position = [0.0; 4];
        s.entity.npcs.get_mut(&npc).unwrap().position = [10.0, 0.0, 0.0, 0.0];
        // (an arrow is item type 27; a skill replaces that too)
        // (skill 0 goes out as 0; a skill past the stock ids flies as Archery, 7)
        for (skill, item_type, wire) in [(0usize, 27u8, 0u8), (78, 45, 7)] {
            s.projectile_animation_skill(client, npc, 0, true, 0.0, 0.0, 0.0, 0.0, None, skill)
                .await;
            let (_, b) = std::mem::take(&mut s.entity.clients.get_mut(&client).unwrap().outbox)
                .into_iter()
                .rfind(|(op, _)| *op == OP_SomeItemPacketMaybe)
                .unwrap();
            let p: Arrow_Struct = eq_rof2::pod::read(&b).unwrap();
            assert_eq!({ p.skill }, wire, "skill {skill}");
            assert_eq!({ p.item_type }, item_type, "skill {skill}");
        }
    }

    /// A fire bolt's picture is the rule's item (`FRProjectileItem_SOF` for a client), 0 the arrow, and a negative id nothing:
    /// `GetItem(uint32)` finds none (special_attacks.cpp:1801-1810). Before, a negative id was the arrow.
    #[tokio::test]
    async fn a_fire_bolt_with_a_negative_item_rule_shows_nothing() {
        for (rule, item) in [(-1, None), (0, Some(ARROW_ITEM)), (5000, Some(5000))] {
            let (mut s, caster, npc) = zone_fixture();
            let mut src = crate::item_data::DbItems::default();
            for id in [ARROW_ITEM, 5000] {
                let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
                d.ID = id;
                src.insert(d);
            }
            s.items.source = Box::new(src);
            s.rules
                .set("Spells:FRProjectileItem_SOF", &rule.to_string());
            let mut bolt = spell(901, 0, -30, 0, true);
            bolt.formula.resist_type = RESIST_FIRE;
            s.spells.insert_for_test(bolt.clone());
            s.entity.clients.get_mut(&caster).unwrap().position = [0.0; 4];
            s.entity.npcs.get_mut(&npc).unwrap().position = [50.0, 0.0, 0.0, 0.0];
            s.entity.clients.get_mut(&caster).unwrap().outbox.clear();
            assert!(s.try_spell_projectile(caster, npc, &bolt, 1.5).await);
            let shown = s.entity.clients[&caster]
                .outbox
                .iter()
                .find(|(op, _)| *op == OP_SomeItemPacketMaybe)
                .map(|(_, b)| {
                    let p: Arrow_Struct = eq_rof2::pod::read(b).unwrap();
                    p.item_id
                });
            assert_eq!(shown, item, "rule {rule}");
        }
    }

    /// A target optional spell is not landed at once: the bolt takes its time, and the spell lands when it arrives.
    #[tokio::test]
    async fn a_bolt_lands_its_spell_when_it_has_flown_its_time() {
        let (mut s, caster, npc) = zone_fixture();
        let bolt = spell(900, 0, -30, 0, true);
        s.spells.insert_for_test(bolt.clone());
        s.entity.clients.get_mut(&caster).unwrap().position = [0.0, 0.0, 0.0, 0.0];
        s.entity.npcs.get_mut(&npc).unwrap().position = [50.0, 0.0, 0.0, 0.0];
        assert!(s.try_spell_projectile(caster, npc, &bolt, 1.5).await);
        assert_eq!(s.entity.npcs[&npc].current_hp, 100, "nothing yet");
        assert_eq!(s.spell_projectiles[&caster].len(), 1);
        // a long frame: the flight is over
        s.zone.as_mut().unwrap().spawns.frame_time = 10.0;
        s.process_spell_projectiles().await;
        s.process_spell_projectiles().await;
        assert!(s.spell_projectiles.is_empty());
        assert_eq!(s.entity.npcs[&npc].current_hp, 70);
    }

    /// `SpellFinished` gives up a target optional spell when `TrySpellProjectile` finds no bolt left (spells.cpp:2585-2587): the
    /// cast is over, with no EVENT_CAST. EVENT_CAST names the caster's level (`GetCasterLevel`) and a Mob that is null for a target
    /// id naming none, for a client's script too (lua_parser_events.cpp:956-961).
    #[tokio::test]
    async fn a_cast_with_no_bolt_left_ends_there_with_no_cast_event() {
        let (mut s, client, npc) = zone_fixture();
        let mut bolt = spell(904, 0, -30, 0, true);
        bolt.formula.target_type = crate::spell_targets::st::TARGET_OPTIONAL;
        bolt.formula.cast_time = 0;
        let entry = std::sync::Arc::new(bolt);
        s.spells.insert_for_test((*entry).clone());
        let dir = std::env::temp_dir().join(format!("zz_bolt_event_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        let script = "function event_cast(e) e.self:SetEntityVariable('cast', e.caster_level .. ':' .. e.target:GetID()) end\n";
        std::fs::write(dir.join("global/player.lua"), script).unwrap();
        std::fs::write(dir.join("global/global_npc.lua"), script).unwrap();
        s.quests = Some(crate::quest::Quests::start(
            vec![dir.clone()],
            vec![],
            "qeynos2",
            0,
            s.spells.valid(),
            std::collections::HashMap::new(),
            (2, 0, "North Qeynos".into()),
            None,
        ));
        s.entity.clients.get_mut(&client).unwrap().position = [0.0; 4];
        s.entity.npcs.get_mut(&npc).unwrap().position = [50.0, 0.0, 0.0, 0.0];
        let level = s.entity.npcs[&npc].level;
        let var = |s: &crate::Server, id: u16| {
            s.quest_prox
                .npc_vars
                .get(&(id, "cast".to_string()))
                .cloned()
        };
        async fn cast(s: &mut crate::Server, npc: u16, client: u16) {
            s.quest_do(eq_quest_lua::HostAction::CastSpell {
                caster: u32::from(npc),
                target: u32::from(client),
                spell: 904,
                cast_time: 0,
            })
            .await;
            s.quest_flush().await;
        }
        // nine bolts in the air: the tenth flies, and the cast raises its event
        for _ in 0..9 {
            assert!(s.try_spell_projectile(npc, client, &entry, 1.5).await);
        }
        cast(&mut s, npc, client).await;
        assert!(!s.spell_finished_false);
        assert_eq!(var(&s, npc), Some(format!("{level}:{client}")));
        // all ten in the air: nothing flies, the cast is over, no event
        s.quest_prox.npc_vars.remove(&(npc, "cast".to_string()));
        cast(&mut s, npc, client).await;
        assert!(s.spell_finished_false, "SpellFinished gave up");
        assert_eq!(var(&s, npc), None, "no EVENT_CAST");
        // a target id that names no mob: a null Mob for a client's script
        let level = s.entity.clients[&client].level;
        s.cast_event(client, 904, 9999, None);
        s.quest_flush().await;
        assert_eq!(var(&s, client), Some(format!("{level}:0")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A cast that runs its time (`CastedSpellFinished`) hands a target optional spell to `TrySpellProjectile` too (spells.cpp:2582-2587):
    /// the bolt flies and lands when it arrives; with no bolt left the cast is over, with no EVENT_CAST. Before, only a script's
    /// instant `SpellFinished` did, and a client's or an NPC's finished cast landed the spell at once.
    #[tokio::test]
    async fn a_finished_cast_of_a_bolt_flies_it_and_ends_when_none_is_left() {
        let (mut s, client, npc) = zone_fixture();
        let mut bolt = spell(905, 0, -30, 0, true);
        bolt.formula.target_type = crate::spell_targets::st::TARGET_OPTIONAL;
        bolt.formula.cast_time = 500;
        let entry = std::sync::Arc::new(bolt);
        s.spells.insert_for_test((*entry).clone());
        let dir = std::env::temp_dir().join(format!("zz_bolt_cast_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        let script = "function event_cast(e) e.self:SetEntityVariable('cast', '1') end\n";
        std::fs::write(dir.join("global/player.lua"), script).unwrap();
        std::fs::write(dir.join("global/global_npc.lua"), script).unwrap();
        s.quests = Some(crate::quest::Quests::start(
            vec![dir.clone()],
            vec![],
            "qeynos2",
            0,
            s.spells.valid(),
            std::collections::HashMap::new(),
            (2, 0, "North Qeynos".into()),
            None,
        ));
        s.entity.clients.get_mut(&client).unwrap().position = [0.0; 4];
        s.entity.npcs.get_mut(&npc).unwrap().position = [50.0, 0.0, 0.0, 0.0];
        s.entity.npcs.get_mut(&npc).unwrap().max_hp = 1000;
        s.entity.npcs.get_mut(&npc).unwrap().current_hp = 1000;
        let cast_var = |s: &crate::Server, id: u16| {
            s.quest_prox
                .npc_vars
                .contains_key(&(id, "cast".to_string()))
        };
        // the client: a cast of the bolt (instant here) flies it
        s.cast_item_slot(client, npc, &entry, -1, 0, false).await;
        s.quest_flush().await;
        assert_eq!(
            s.spell_projectiles[&client].len(),
            1,
            "the bolt is in the air"
        );
        assert_eq!(s.entity.npcs[&npc].current_hp, 1000, "nothing landed yet");
        assert!(cast_var(&s, client), "EVENT_CAST once it flew");
        // all the client's slots full: the cast is over
        s.quest_prox.npc_vars.remove(&(client, "cast".to_string()));
        for _ in 0..9 {
            assert!(s.try_spell_projectile(client, npc, &entry, 1.5).await);
        }
        crate::timer::set_for_test(crate::timer::current_time().wrapping_add(1000));
        s.cast_item_slot(client, npc, &entry, -1, 0, false).await;
        s.quest_flush().await;
        assert_eq!(s.spell_projectiles[&client].len(), 10, "no eleventh bolt");
        assert!(!cast_var(&s, client), "no EVENT_CAST");
        // an NPC's timed cast: the same
        s.entity.clients.get_mut(&client).unwrap().position = [50.0, 0.0, 0.0, 0.0];
        s.entity.npcs.get_mut(&npc).unwrap().position = [0.0; 4];
        for want_flight in [true, false] {
            if !want_flight {
                for _ in 0..9 {
                    assert!(s.try_spell_projectile(npc, client, &entry, 1.5).await);
                }
            }
            s.quest_prox.npc_vars.remove(&(npc, "cast".to_string()));
            s.quest_do(eq_quest_lua::HostAction::CastSpell {
                caster: u32::from(npc),
                target: u32::from(client),
                spell: 905,
                cast_time: 500,
            })
            .await;
            crate::timer::set_for_test(crate::timer::current_time().wrapping_add(2000));
            s.process_npc_spells().await;
            s.quest_flush().await;
            assert_eq!(
                s.spell_projectiles.get(&npc).map_or(0, Vec::len),
                if want_flight { 1 } else { 10 },
                "the NPC's bolts (flight {want_flight})"
            );
            assert_eq!(
                cast_var(&s, npc),
                want_flight,
                "EVENT_CAST (flight {want_flight})"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A proc (`SpellFinished(.., isproc = true)`: `ExecWeaponProc`, the defensive procs) of a target optional spell lands
    /// at once with `SpellOnTarget`; only an ordinary cast of it sends a projectile.
    #[tokio::test]
    async fn a_proc_of_a_target_optional_spell_lands_at_once() {
        let (mut s, caster, npc) = zone_fixture();
        let mut bolt = spell(903, 0, -30, 0, true);
        bolt.formula.target_type = crate::spell_targets::st::TARGET_OPTIONAL;
        let entry = std::sync::Arc::new(bolt);
        s.entity.npcs.get_mut(&npc).unwrap().max_hp = 1000;
        s.entity.npcs.get_mut(&npc).unwrap().current_hp = 1000;
        s.spell_finished_ex(caster, npc, &entry, true).await;
        assert_eq!(
            s.entity.npcs[&npc].current_hp, 970,
            "a proc lands the bolt's damage at once"
        );
        assert!(s.spell_projectiles.is_empty(), "and sends no projectile");
        s.spell_finished(caster, npc, &entry).await;
        assert_eq!(
            s.entity.npcs[&npc].current_hp, 970,
            "an ordinary cast flies first"
        );
        assert_eq!(s.spell_projectiles[&caster].len(), 1);
    }

    /// `SpellOnTarget(.., isproc)` hands `CheckAggroAmount` its `is_proc`: the hate a proc (or a bolt that lands) adds for a
    /// spell without damage is capped by `Aggro:MaxScalingProcAggro` (400) where a cast gets 1200 on a target with at
    /// least 18000 hit points.
    #[tokio::test]
    async fn a_proc_adds_the_capped_default_aggro_to_a_big_target() {
        let (mut s, caster, npc) = zone_fixture();
        s.entity.npcs.get_mut(&npc).unwrap().max_hp = 20_000;
        s.entity.npcs.get_mut(&npc).unwrap().current_hp = 20_000;
        // a stun: no damage, so the hate is the target's default aggro
        let stun = std::sync::Arc::new(spell(904, 21, 1000, 0, true));
        let hate = |s: &crate::Server| s.entity.npcs[&npc].combat.hate.hate_of(caster);
        s.spell_finished_ex(caster, npc, &stun, true).await;
        let proc_hate = hate(&s);
        s.entity.npcs.get_mut(&npc).unwrap().combat.hate.clear();
        s.spell_finished_ex(caster, npc, &stun, false).await;
        let cast_hate = hate(&s);
        assert!(proc_hate > 0, "the proc made hate: {proc_hate}");
        assert!(
            proc_hate < cast_hate,
            "the proc's default aggro is capped (400) below a cast's (1200): {proc_hate} against {cast_hate}"
        );
        assert!(!s.cast_is_proc, "the flag is back to normal");
    }

    /// A worn item whose focus is the real Burning Affliction II (+100 % damage, max level 44, detrimental) doubles
    /// the damage of a landed nuke of the caster's class (the bot scenario of the same name drives it over the wire).
    #[tokio::test]
    async fn a_worn_damage_focus_doubles_a_landed_nukes_damage() {
        use crate::item_instance::{ItemInstance, Serials};
        let (mut s, caster, npc) = zone_fixture();
        let class = s.entity.clients[&caster].class_;
        let mut focus = spell(2367, 124, 100, 0, false);
        focus.limit_value[0] = 100;
        focus.formula.effect_id[1] = 134;
        focus.formula.base_value[1] = 44;
        focus.limit_value[1] = 5;
        focus.formula.effect_id[2] = 138;
        focus.formula.base_value[2] = 0;
        s.spells.insert_for_test(focus);
        let mut nuke = spell(901, 0, -30, 0, true);
        nuke.formula.classes = [255; 16];
        nuke.formula.classes[usize::from(class) - 1] = 32;
        s.spells.insert_for_test(nuke.clone());
        let mob = s.spell_mob_for(caster, &nuke).unwrap();
        s.entity.npcs.get_mut(&npc).unwrap().max_hp = 1000;
        s.entity.npcs.get_mut(&npc).unwrap().current_hp = 1000;
        s.land_spell(caster, npc, &mob, &nuke).await;
        let plain = 1000 - s.entity.npcs[&npc].current_hp;
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 1501;
        d.Slots = 4;
        d.Focus.Effect = 2367;
        s.entity
            .clients
            .get_mut(&caster)
            .unwrap()
            .items
            .inv
            .put_item(
                2,
                ItemInstance::new(std::sync::Arc::new(d), 0, &mut Serials::default()),
            );
        let mob = s.spell_mob_for(caster, &nuke).unwrap();
        s.entity.npcs.get_mut(&npc).unwrap().max_hp = 1000;
        s.entity.npcs.get_mut(&npc).unwrap().current_hp = 1000;
        s.land_spell(caster, npc, &mob, &nuke).await;
        let focused = 1000 - s.entity.npcs[&npc].current_hp;
        assert_eq!(plain, 30);
        assert_eq!(focused, 60, "the focus item doubles it");
    }
}
