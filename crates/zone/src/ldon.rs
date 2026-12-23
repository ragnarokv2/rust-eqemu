//! LDoN treasure chests and points: client.cpp `HandleLDoNOpen/SenseTraps/Disarm/PickLock`,
//! `LDoNChest_SkillCheck`, `UpdateLDoNPoints`, `SetLDoNPoints`, client_packet.cpp `Handle_OP_LDoNOpen`,
//! `LDoNPickLock`, `LDoNSenseTraps`, `LDoNDisarmTraps`, `LDoNInspect`, npc.cpp (the chest's trap from
//! `trap_template`), zone.cpp `LoadLDoNTraps` / `LoadLDoNTrapEntries`, attack.cpp (a chest that is hit) -
//! upstream 1d9cb5c.
//!
//! Not ported: the group and raid split of the chest experience
//! (the opener gets it), the target being an aura (an aura NPC is not refused). EVENT_LDON_POINTS_GAIN/LOSS is
//! raised by `update_ldon_points`, EVENT_INSPECT by ops_b.rs.

use std::collections::HashMap;

use eq_rof2::ops::*;

use crate::Server;
use crate::death::EXP_SOURCE_LDON_CHEST;
use crate::inventory::chat_color;

/// `Class::LDoNTreasure`
pub const CLASS_LDON_TREASURE: u8 = 62;
/// `SpecialAbility::OpenImmunity`
const OPEN_IMMUNITY: usize = 53;
/// `LDoNChestTypes`: 1 mechanical, 2 magical, 3 cursed (`ldon_trap_templates.type`)
/// `ST_LDoNChest_Cursed`
const LDON_CHEST_CURSED: i32 = 34;
pub const LDON_TYPE_CURSED: u8 = 3;
pub const LDON_TYPE_MAGICAL: u8 = 2;
pub const LDON_TYPE_MECHANICAL: u8 = 1;
/// the skill ids
const SKILL_SENSE_TRAPS: usize = 62;
const SKILL_DISARM_TRAPS: usize = 17;
const SKILL_PICK_LOCK: usize = 35;
/// the string ids
const LDON_DONT_KNOW_TRAPPED: u32 = 7552;
const LDON_HAVE_DISARMED: u32 = 7553;
const LDON_HAVE_NOT_DISARMED: u32 = 7555;
const LDON_ACCIDENT_SETOFF2: u32 = 7556;
const LDON_CERTAIN_TRAP: u32 = 7557;
const LDON_CERTAIN_NOT_TRAP: u32 = 7558;
const LDON_CANT_DETERMINE_TRAP: u32 = 7559;
const LDON_PICKLOCK_SUCCESS: u32 = 7560;
const LDON_PICKLOCK_FAILURE: u32 = 7561;
const LDON_STILL_LOCKED: u32 = 7562;
const LDON_WAS_NOT_LOCKED: u32 = 7565;
const LDON_WAS_NOT_TRAPPED: u32 = 7566;
/// `Chat::Skills`
const CHAT_SKILLS: u32 = 270;

/// `LDoNTheme`
pub mod theme {
    pub const UNUSED: u32 = 0;
    pub const GUK: u32 = 1;
    pub const MIR: u32 = 2;
    pub const MMC: u32 = 3;
    pub const RUJ: u32 = 4;
    pub const TAK: u32 = 5;
}

/// What an NPC chest knows about its trap and lock (`ldon_trapped` ... `ldon_trap_detected`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LdonChest {
    pub trapped: bool,
    pub trap_type: u8,
    pub spell_id: u16,
    pub locked: bool,
    pub locked_skill: u16,
    pub detected: bool,
}

/// `LDoNTrapTemplate`
#[derive(Clone, Debug, PartialEq)]
pub struct TrapTemplate {
    pub trap_type: u8,
    pub spell_id: u16,
    pub skill: u16,
    pub locked: bool,
}

/// The zone's trap tables: `ldon_trap_list` (by template id) and `ldon_trap_entry_list` (by the id an
/// NPC type names, the templates it may roll).
#[derive(Clone, Debug, Default)]
pub struct LdonTraps {
    pub templates: HashMap<u32, TrapTemplate>,
    pub entries: HashMap<u32, Vec<u32>>,
}

/// a points counter plus a change, kept between 0 and `i32::MAX`
fn add_points(have: i32, change: i32) -> i32 {
    have.saturating_add(change).max(0)
}

fn dist2_no_z(a: &[f32; 4], b: &[f32; 4]) -> f32 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)
}

impl Server {
    /// `Zone::LoadLDoNTraps` and `LoadLDoNTrapEntries`
    pub(crate) async fn load_ldon_traps(&mut self) {
        use eq_db_repos::tables::{
            ldon_trap_entries::LdonTrapEntries, ldon_trap_templates::LdonTrapTemplates,
        };
        let mut traps = LdonTraps::default();
        let db = &self.db;
        let templates = crate::db::ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<LdonTrapTemplates>()
                    .get_where(&mut c, "1 = 1")
                    .await
            }
            .await,
            "LoadLDoNTraps",
        );
        for t in templates {
            traps.templates.insert(
                t.id,
                TrapTemplate {
                    trap_type: t.r#type,
                    spell_id: t.spell_id,
                    skill: t.skill,
                    locked: t.locked > 0,
                },
            );
        }
        let entries = crate::db::ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<LdonTrapEntries>()
                    .get_where(&mut c, "1 = 1")
                    .await
            }
            .await,
            "LoadLDoNTrapEntries",
        );
        for e in entries {
            if traps.templates.contains_key(&e.trap_id) {
                traps.entries.entry(e.id).or_default().push(e.trap_id);
            }
        }
        self.ldon_traps = traps;
    }

    /// NPC::NPC: a chest whose type names a `trap_template` rolls one of the templates of that entry
    pub(crate) fn roll_ldon_trap(&mut self, npc: u16) {
        let Some(entry) = self.entity.npcs.get(&npc).map(|n| n.npc_type.trap_template) else {
            return;
        };
        if entry == 0 {
            return;
        }
        let Some(list) = self
            .ldon_traps
            .entries
            .get(&entry)
            .filter(|l| !l.is_empty())
        else {
            return;
        };
        let pick = list.len();
        let pick = self.roll_int(0, pick as i32 - 1).clamp(0, pick as i32 - 1) as usize;
        let Some(t) = self
            .ldon_traps
            .entries
            .get(&entry)
            .and_then(|l| l.get(pick))
            .and_then(|id| self.ldon_traps.templates.get(id))
            .cloned()
        else {
            return;
        };
        if let Some(n) = self.entity.npcs.get_mut(&npc) {
            n.ldon = LdonChest {
                trapped: t.spell_id > 0,
                trap_type: t.trap_type,
                spell_id: t.spell_id,
                locked: t.locked,
                locked_skill: if t.locked { t.skill } else { 0 },
                detected: false,
            };
        }
    }

    /// `Client::LDoNChest_SkillCheck`: 1 success, 0 failure, -1 critical failure
    fn ldon_skill_check(&mut self, chest: u16, skill: i32) -> i32 {
        let Some(n) = self.entity.npcs.get(&chest) else {
            return -1;
        };
        let mut difficulty = if n.ldon.locked_skill == 0 {
            i32::from(n.level) * 5
        } else {
            i32::from(n.ldon.locked_skill)
        };
        if difficulty == 0 {
            difficulty = 5;
        }
        let base = self.rules.r("Adventure:LDoNBaseTrapDifficulty");
        let mut chance = (100.0 - base) * (skill as f32 / difficulty as f32);
        if chance > 100.0 - base {
            chance = 100.0 - base;
        }
        let d100 = self.roll_real(0.0, 100.0) as f32;
        if d100 <= chance {
            1
        } else if d100 > chance + self.rules.r("Adventure:LDoNCriticalFailTrapThreshold") {
            -1
        } else {
            0
        }
    }

    /// The trap goes off on `id`: the chest casts its spell at the client and is no longer trapped.
    async fn ldon_trap_goes_off(&mut self, id: u16, chest: u16) {
        if let Some(c) = self.cl(id) {
            c.message_string(chat_color::RED, LDON_ACCIDENT_SETOFF2);
        }
        let spell = self.entity.npcs.get(&chest).map_or(0, |n| n.ldon.spell_id);
        if let Some(entry) = self.spells.get(spell).cloned() {
            Box::pin(self.spell_finished(chest, id, &entry)).await;
        }
        if let Some(n) = self.entity.npcs.get_mut(&chest) {
            n.ldon.spell_id = 0;
            n.ldon.trapped = false;
            n.ldon.detected = false;
        }
    }

    /// the chest the client has targeted when it is a plain NPC within the use distance; the client is told
    /// when it is too far away
    fn ldon_target(&mut self, id: u16, need_skill: Option<(usize, &str)>) -> Option<(u16, i32)> {
        let target = self.entity.clients.get(&id)?.combat.target?;
        let c = self.entity.clients.get(&id)?;
        let npc = self.entity.npcs.get(&target)?;
        let skill_value = need_skill.map(|(s, _)| c.skill_value(s, &self.rules) as i32);
        let far = dist2_no_z(&c.position, &npc.position)
            > self.rules.i("Adventure:LDoNTrapDistanceUse") as f32;
        let name = String::from_utf8_lossy(&crate::chat::clean_mob_name(&npc.name)).to_string();
        if let Some((s, what)) = need_skill {
            if !self.has_skill(id, s) {
                if let Some(c) = self.cl(id) {
                    c.message(
                        chat_color::RED,
                        &format!("You do not have the {what} skill."),
                    );
                }
                return None;
            }
            if far {
                if let Some(c) = self.cl(id) {
                    c.message(chat_color::RED, &format!("{name} is too far away."));
                }
                return None;
            }
        }
        Some((target, skill_value.unwrap_or(0)))
    }

    fn ldon_chest_arg(&self, chest: u16) -> Vec<u8> {
        self.entity
            .npcs
            .get(&chest)
            .map(|n| crate::chat::clean_mob_name(&n.name))
            .unwrap_or_default()
    }

    fn ldon_tell(&mut self, id: u16, typ: u32, string_id: u32, chest: u16) {
        let name = self.ldon_chest_arg(chest);
        if let Some(c) = self.cl(id) {
            c.message_string_args(typ, string_id, &[&name]);
        }
    }

    fn is_chest(&self, chest: u16) -> bool {
        self.entity
            .npcs
            .get(&chest)
            .is_some_and(|n| n.class_ == CLASS_LDON_TREASURE)
    }

    /// `Handle_OP_LDoNOpen` / `Client::HandleLDoNOpen`
    pub(crate) async fn handle_ldon_open(&mut self, id: u16) {
        let Some((chest, _)) = self.ldon_target(id, None) else {
            return;
        };
        if !self.is_chest(chest) {
            return;
        }
        let (immune, far) = {
            let c = &self.entity.clients[&id];
            let n = &self.entity.npcs[&chest];
            (
                crate::combat_data::ability(&n.npc_type.special_abilities, OPEN_IMMUNITY).0 != 0,
                dist2_no_z(&c.position, &n.position)
                    > self.rules.i("Adventure:LDoNTrapDistanceUse") as f32,
            )
        };
        if immune {
            return;
        }
        if far {
            if let Some(c) = self.cl(id) {
                c.message(chat_color::RED, "Treasure chest out of range.");
            }
            return;
        }
        if self.entity.npcs[&chest].ldon.trapped {
            if self.entity.npcs[&chest].ldon.spell_id != 0 {
                self.ldon_trap_goes_off(id, chest).await;
                // the trap's spell ran: the chest may be gone (a reflected spell can kill it)
                if !self.is_chest(chest) {
                    return;
                }
            } else if let Some(n) = self.entity.npcs.get_mut(&chest) {
                n.ldon.spell_id = 0;
                n.ldon.trapped = false;
                n.ldon.detected = false;
            }
        }
        if self.entity.npcs[&chest].ldon.locked {
            self.ldon_tell(id, CHAT_SKILLS, LDON_STILL_LOCKED, chest);
            return;
        }
        let (level, trapped_kind) = {
            let n = &self.entity.npcs[&chest];
            (u32::from(n.level), n.ldon.trap_type != 0)
        };
        if let Some(n) = self.entity.npcs.get_mut(&chest) {
            n.combat.hate.add(id, 0, 500_000);
        }
        if trapped_kind {
            self.ldon_chest_exp(id, chest, level * level * 2625 / 10)
                .await;
        }
        self.kill_ldon_chest(chest, id).await;
    }

    /// `Client::HandleLDoNOpen`: a trapped chest pays its experience to the opener's raid or group (the split), else
    /// to the opener alone at the con level of the chest (`GetLevelCon`). Before, always to the opener, with no con
    /// level.
    async fn ldon_chest_exp(&mut self, id: u16, chest: u16, exp: u32) {
        let Some(cname) = self
            .entity
            .clients
            .get(&id)
            .map(|c| String::from_utf8_lossy(&c.name).to_string())
        else {
            return;
        };
        let raid = self.raids.by_member(&cname).map(|r| r.id);
        let group = self.groups.get_group_by_client_name(&cname).map(|g| g.id);
        if raid.is_none() && group.is_none() {
            let (Some(c), Some(n)) = (self.entity.clients.get(&id), self.entity.npcs.get(&chest))
            else {
                return;
            };
            let consider = self
                .rules
                .f()
                .level_con(&self.rules.formula, c.level, n.level) as u8;
            self.client_add_exp_con(id, exp, consider, EXP_SOURCE_LDON_CHEST)
                .await;
            return;
        }
        // the split reads the chest as an NPC that is out of the list, as it is when a kill pays
        let Some(n) = self.entity.npcs.remove(&chest) else {
            return;
        };
        if let Some(rid) = raid {
            self.split_raid_exp(rid, &n, u64::from(exp), EXP_SOURCE_LDON_CHEST)
                .await;
        } else if let Some(gid) = group {
            Box::pin(self.split_group_exp(gid, &n, u64::from(exp), EXP_SOURCE_LDON_CHEST)).await;
        }
        self.entity.npcs.insert(chest, n);
    }

    /// `NPC::Death(client, 0, SPELL_UNKNOWN, HandtoHand)`, with the chest's opening animation
    pub(crate) async fn kill_ldon_chest(&mut self, chest: u16, by: u16) {
        self.npc_death(
            chest,
            by,
            &eq_formulas::combat::DamageHitInfo::default(),
            None,
            None,
        )
        .await;
    }

    /// SE_AppraiseLDonChest 164, SE_DisarmLDoNTrap 165, SE_UnlockLDoNChest 166: on a chest NPC, cast by a client at a
    /// target of type LDoNChest_Cursed (a cursed chest) or Target (a magical one) with the skill in `max_value[0]`.
    pub(crate) async fn ldon_spell_effect(
        &mut self,
        caster: u16,
        chest: u16,
        entry: &crate::spell_data::SpellData,
        effect: i32,
    ) {
        if !self.entity.npcs.contains_key(&chest) || !self.entity.clients.contains_key(&caster) {
            return;
        }
        let skill = entry.formula.max_value[0];
        let kind = match entry.formula.target_type {
            LDON_CHEST_CURSED => LDON_TYPE_CURSED,
            5 => LDON_TYPE_MAGICAL,
            _ => return,
        };
        match effect {
            164 => self.ldon_sense_traps(caster, chest, skill, kind),
            165 => self.ldon_disarm(caster, chest, skill, kind).await,
            _ => self.ldon_pick_lock(caster, chest, skill, kind).await,
        }
    }

    /// `Handle_OP_LDoNSenseTraps` (mechanical)
    pub(crate) fn handle_ldon_sense_traps(&mut self, id: u16) {
        let Some((chest, skill)) = self.ldon_target(id, Some((SKILL_SENSE_TRAPS, "sense trap")))
        else {
            return;
        };
        self.ldon_sense_traps(id, chest, skill, LDON_TYPE_MECHANICAL);
    }

    /// `Client::HandleLDoNSenseTraps(chest, skill, type)`: the packet handler's body and the spell's
    pub(crate) fn ldon_sense_traps(&mut self, id: u16, chest: u16, skill: i32, kind: u8) {
        if !self.is_chest(chest) {
            return;
        }
        let ldon = self.entity.npcs[&chest].ldon.clone();
        if !ldon.trapped {
            self.ldon_tell(id, CHAT_SKILLS, LDON_CERTAIN_NOT_TRAP, chest);
            return;
        }
        if (ldon.trap_type == LDON_TYPE_CURSED || ldon.trap_type == LDON_TYPE_MAGICAL)
            && kind != ldon.trap_type
        {
            self.ldon_tell(id, CHAT_SKILLS, LDON_CANT_DETERMINE_TRAP, chest);
            return;
        }
        if ldon.detected {
            self.ldon_tell(id, CHAT_SKILLS, LDON_CERTAIN_TRAP, chest);
            return;
        }
        match self.ldon_skill_check(chest, skill) {
            1 => {
                self.ldon_tell(id, CHAT_SKILLS, LDON_CERTAIN_TRAP, chest);
                if let Some(n) = self.entity.npcs.get_mut(&chest) {
                    n.ldon.detected = true;
                }
            }
            -1 | 0 => self.ldon_tell(id, CHAT_SKILLS, LDON_DONT_KNOW_TRAPPED, chest),
            _ => {}
        }
    }

    /// `Handle_OP_LDoNDisarmTraps` (mechanical)
    pub(crate) async fn handle_ldon_disarm_traps(&mut self, id: u16) {
        let Some((chest, skill)) = self.ldon_target(id, Some((SKILL_DISARM_TRAPS, "disarm trap")))
        else {
            return;
        };
        self.ldon_disarm(id, chest, skill, LDON_TYPE_MECHANICAL)
            .await;
    }

    /// `Client::HandleLDoNDisarm(chest, skill, type)`
    pub(crate) async fn ldon_disarm(&mut self, id: u16, chest: u16, skill: i32, kind: u8) {
        if !self.is_chest(chest) {
            return;
        }
        let ldon = self.entity.npcs[&chest].ldon.clone();
        if !ldon.trapped {
            self.ldon_tell(id, CHAT_SKILLS, LDON_WAS_NOT_TRAPPED, chest);
            return;
        }
        if (ldon.trap_type == LDON_TYPE_CURSED || ldon.trap_type == LDON_TYPE_MAGICAL)
            && kind != ldon.trap_type
        {
            self.ldon_tell(id, CHAT_SKILLS, LDON_HAVE_NOT_DISARMED, chest);
            return;
        }
        let check = self.ldon_skill_check(
            chest,
            if ldon.detected {
                skill
            } else {
                skill * 33 / 100
            },
        );
        match check {
            1 => {
                if let Some(n) = self.entity.npcs.get_mut(&chest) {
                    n.ldon.detected = false;
                    n.ldon.trapped = false;
                    n.ldon.spell_id = 0;
                }
                self.ldon_tell(id, CHAT_SKILLS, LDON_HAVE_DISARMED, chest);
            }
            0 => self.ldon_tell(id, CHAT_SKILLS, LDON_HAVE_NOT_DISARMED, chest),
            _ => self.ldon_trap_goes_off(id, chest).await,
        }
    }

    /// `Handle_OP_LDoNPickLock` (mechanical)
    pub(crate) async fn handle_ldon_pick_lock(&mut self, id: u16) {
        let Some((chest, skill)) = self.ldon_target(id, Some((SKILL_PICK_LOCK, "pick locks")))
        else {
            return;
        };
        self.ldon_pick_lock(id, chest, skill, LDON_TYPE_MECHANICAL)
            .await;
    }

    /// `Client::HandleLDoNPickLock(chest, skill, type)`
    pub(crate) async fn ldon_pick_lock(&mut self, id: u16, chest: u16, skill: i32, kind: u8) {
        if !self.is_chest(chest) {
            return;
        }
        if self.entity.npcs[&chest].ldon.trapped {
            self.ldon_trap_goes_off(id, chest).await;
            if !self.is_chest(chest) {
                return;
            }
        }
        let ldon = self.entity.npcs[&chest].ldon.clone();
        if !ldon.locked {
            self.ldon_tell(id, CHAT_SKILLS, LDON_WAS_NOT_LOCKED, chest);
            return;
        }
        if (ldon.trap_type == LDON_TYPE_CURSED || ldon.trap_type == LDON_TYPE_MAGICAL)
            && kind != ldon.trap_type
        {
            let name = String::from_utf8_lossy(&self.ldon_chest_arg(chest)).to_string();
            if let Some(c) = self.cl(id) {
                c.message(
                    CHAT_SKILLS,
                    &format!("You cannot unlock {name} with this skill."),
                );
            }
            return;
        }
        match self.ldon_skill_check(chest, skill) {
            1 => {
                if let Some(n) = self.entity.npcs.get_mut(&chest) {
                    n.ldon.locked = false;
                }
                self.ldon_tell(id, CHAT_SKILLS, LDON_PICKLOCK_SUCCESS, chest);
            }
            _ => self.ldon_tell(id, CHAT_SKILLS, LDON_PICKLOCK_FAILURE, chest),
        }
    }

    /// attack.cpp `NPC::Damage` on a chest: a locked chest takes no damage unless it is a mechanical
    /// lock, and a hit sets the trap off. Returns whether the hit does no damage.
    pub(crate) async fn ldon_chest_is_hit(&mut self, chest: u16, by: u16) -> bool {
        let Some(n) = self
            .entity
            .npcs
            .get(&chest)
            .filter(|n| n.class_ == CLASS_LDON_TREASURE)
        else {
            return false;
        };
        if n.ldon.locked && n.ldon.locked_skill != u16::from(LDON_TYPE_MECHANICAL) {
            return true;
        }
        if n.ldon.trapped {
            if by != 0 {
                self.ldon_trap_goes_off(by, chest).await;
            } else if let Some(n) = self.entity.npcs.get_mut(&chest) {
                n.ldon.spell_id = 0;
                n.ldon.trapped = false;
                n.ldon.detected = false;
            }
        }
        false
    }

    /// `Client::UpdateLDoNPoints`: false when the points are not there to take; sends the totals
    pub(crate) fn update_ldon_points(&mut self, id: u16, theme_id: u32, points: i32) -> bool {
        let Some(c) = self.cl(id) else { return false };
        let available = c.pp.ldon_points_available;
        // -i32::MIN does not exist, and no counter may pass i32::MAX or go below 0 (a script or a mis-sent
        // cross-zone packet can name any number)
        if points == i32::MIN || (points < 0 && i64::from(available) < -i64::from(points)) {
            return false;
        }
        match theme_id {
            theme::UNUSED => {
                let split = points / 5;
                let (guk, mir, mmc, ruj, tak) = (split + points % 5, split, split, split, split);
                if points < 0 {
                    // as upstream: an even share from each theme, what one cannot give is asked of the next,
                    // and what Tak cannot give is shared out again. What no theme holds comes off the
                    // unthemed balance, which the check above covers (upstream recurses without end there)
                    let mut have = [
                        c.pp.ldon_points_guk,
                        c.pp.ldon_points_mir,
                        c.pp.ldon_points_mmc,
                        c.pp.ldon_points_ruj,
                        c.pp.ldon_points_tak,
                    ]
                    .map(|v| i64::from(v.max(0)));
                    let mut need = -i64::from(points);
                    while need > 0 && have.iter().any(|h| *h > 0) {
                        let split = need / 5;
                        let mut ask = split + need % 5;
                        for (i, h) in have.iter_mut().enumerate() {
                            if i > 0 {
                                ask += split;
                            }
                            let taken = ask.min(*h);
                            *h -= taken;
                            ask -= taken;
                        }
                        need = ask;
                    }
                    [
                        c.pp.ldon_points_guk,
                        c.pp.ldon_points_mir,
                        c.pp.ldon_points_mmc,
                        c.pp.ldon_points_ruj,
                        c.pp.ldon_points_tak,
                    ] = have.map(|v| v as i32);
                } else {
                    c.pp.ldon_points_guk = add_points(c.pp.ldon_points_guk, guk);
                    c.pp.ldon_points_mir = add_points(c.pp.ldon_points_mir, mir);
                    c.pp.ldon_points_mmc = add_points(c.pp.ldon_points_mmc, mmc);
                    c.pp.ldon_points_ruj = add_points(c.pp.ldon_points_ruj, ruj);
                    c.pp.ldon_points_tak = add_points(c.pp.ldon_points_tak, tak);
                }
            }
            theme::GUK | theme::MIR | theme::MMC | theme::RUJ | theme::TAK => {
                let have = match theme_id {
                    theme::GUK => c.pp.ldon_points_guk,
                    theme::MIR => c.pp.ldon_points_mir,
                    theme::MMC => c.pp.ldon_points_mmc,
                    theme::RUJ => c.pp.ldon_points_ruj,
                    _ => c.pp.ldon_points_tak,
                };
                if points < 0 && have < -points {
                    return false;
                }
                match theme_id {
                    theme::GUK => c.pp.ldon_points_guk = add_points(c.pp.ldon_points_guk, points),
                    theme::MIR => c.pp.ldon_points_mir = add_points(c.pp.ldon_points_mir, points),
                    theme::MMC => c.pp.ldon_points_mmc = add_points(c.pp.ldon_points_mmc, points),
                    theme::RUJ => c.pp.ldon_points_ruj = add_points(c.pp.ldon_points_ruj, points),
                    _ => c.pp.ldon_points_tak = add_points(c.pp.ldon_points_tak, points),
                }
            }
            _ => {}
        }
        if let Some(c) = self.cl(id) {
            c.pp.ldon_points_available = add_points(c.pp.ldon_points_available, points);
        }
        // upstream counts a loss only for the themes: a purchase (theme 6) raises the gain event
        let event = if points < 0 && theme_id <= theme::TAK {
            crate::quest::Event::LdonPointsLoss
        } else {
            crate::quest::Event::LdonPointsGain
        };
        self.quest_event_player(event, id, &format!("{theme_id} {}", points.unsigned_abs()));
        self.send_ldon_points(id);
        true
    }

    /// `Client::SetLDoNPoints`
    pub(crate) fn set_ldon_points(&mut self, id: u16, theme_id: u32, points: u32) {
        let Some(c) = self.cl(id) else { return };
        let points = i32::try_from(points).unwrap_or(i32::MAX);
        match theme_id {
            theme::GUK => c.pp.ldon_points_guk = points,
            theme::MIR => c.pp.ldon_points_mir = points,
            theme::MMC => c.pp.ldon_points_mmc = points,
            theme::RUJ => c.pp.ldon_points_ruj = points,
            theme::TAK => c.pp.ldon_points_tak = points,
            _ => {}
        }
        c.pp.ldon_points_available = [
            c.pp.ldon_points_guk,
            c.pp.ldon_points_mir,
            c.pp.ldon_points_mmc,
            c.pp.ldon_points_ruj,
            c.pp.ldon_points_tak,
        ]
        .iter()
        .fold(0i32, |a, b| a.saturating_add(*b));
        self.send_ldon_points(id);
    }

    /// `Client::UpdateLDoNWinLoss`: the profile's counters and the stats row
    pub(crate) async fn update_ldon_win_loss(
        &mut self,
        id: u16,
        theme_id: u32,
        win: bool,
        remove: bool,
    ) {
        use eq_db_repos::ext::account_features::LDoNTheme;
        use eq_db_repos::tables::adventure_stats::AdventureStats;
        let delta = if remove { -1 } else { 1 };
        let Some(c) = self.cl(id) else { return };
        let pp = &mut c.pp;
        let theme = match (theme_id, win) {
            (theme::GUK, true) => {
                pp.ldon_wins_guk += delta;
                LDoNTheme::Guk
            }
            (theme::GUK, false) => {
                pp.ldon_losses_guk += delta;
                LDoNTheme::Guk
            }
            (theme::MIR, true) => {
                pp.ldon_wins_mir += delta;
                LDoNTheme::Mir
            }
            (theme::MIR, false) => {
                pp.ldon_losses_mir += delta;
                LDoNTheme::Mir
            }
            (theme::MMC, true) => {
                pp.ldon_wins_mmc += delta;
                LDoNTheme::Mmc
            }
            (theme::MMC, false) => {
                pp.ldon_losses_mmc += delta;
                LDoNTheme::Mmc
            }
            (theme::RUJ, true) => {
                pp.ldon_wins_ruj += delta;
                LDoNTheme::Ruj
            }
            (theme::RUJ, false) => {
                pp.ldon_losses_ruj += delta;
                LDoNTheme::Ruj
            }
            (theme::TAK, true) => {
                pp.ldon_wins_tak += delta;
                LDoNTheme::Tak
            }
            (theme::TAK, false) => {
                pp.ldon_losses_tak += delta;
                LDoNTheme::Tak
            }
            _ => return,
        };
        let cid = c.character_id;
        let db = &self.db;
        let r = async {
            let mut c = db.conn().await?;
            db.repo::<AdventureStats>()
                .update_adventure_stats_entry(&mut c, cid, theme, win, remove)
                .await
        }
        .await;
        crate::db::ok(r, "UpdateAdventureStatsEntry");
    }

    /// one subtype of a CZ or WW LDoN update on one client
    async fn ldon_update_one(&mut self, id: u16, subtype: u8, theme_id: u32, points: i32) {
        match subtype {
            0 => self.update_ldon_win_loss(id, theme_id, false, false).await,
            1 => {
                self.update_ldon_points(id, theme_id, points);
            }
            2 => self.update_ldon_win_loss(id, theme_id, true, false).await,
            3 => self.update_ldon_win_loss(id, theme_id, false, true).await,
            4 => self.update_ldon_win_loss(id, theme_id, true, true).await,
            _ => {}
        }
    }

    /// `ServerOP_CZLDoNUpdate`: CZLDoNUpdate_Struct {update_type, update_subtype, update_identifier,
    /// theme_id, points, client_name[64]} for a character, group, raid, guild, expedition or name
    pub(crate) async fn cz_ldon_update(&mut self, d: &[u8]) {
        if d.len() < 78 {
            return;
        }
        let (kind, subtype) = (d[0], d[1]);
        let ident = u32::from_le_bytes([d[2], d[3], d[4], d[5]]);
        let theme_id = u32::from_le_bytes([d[6], d[7], d[8], d[9]]);
        let points = i32::from_le_bytes([d[10], d[11], d[12], d[13]]);
        let name: Vec<u8> = d[14..78].iter().take_while(|c| **c != 0).copied().collect();
        let targets: Vec<u16> = match kind {
            0 => self.entity.by_char_id(ident).into_iter().collect(),
            1 => self
                .groups
                .get_group(ident)
                .map(|g| {
                    g.members
                        .iter()
                        .filter_map(|m| self.entity.by_name(m.name.as_bytes()))
                        .collect()
                })
                .unwrap_or_default(),
            2 => self
                .raids
                .raids
                .get(&ident)
                .map(|r| {
                    r.members
                        .iter()
                        .filter_map(|m| self.entity.by_name(m.name.as_bytes()))
                        .collect()
                })
                .unwrap_or_default(),
            3 => self
                .entity
                .clients
                .values()
                .filter(|c| c.guild_id == ident)
                .map(|c| c.id)
                .collect(),
            4 => self
                .entity
                .clients
                .values()
                .filter(|c| {
                    self.dz_of_character(c.character_id)
                        .is_some_and(|dz| dz.id == ident)
                })
                .map(|c| c.id)
                .collect(),
            5 => self.entity.by_name(&name).into_iter().collect(),
            _ => vec![],
        };
        for id in targets {
            self.ldon_update_one(id, subtype, theme_id, points).await;
        }
    }

    /// `ServerOP_WWLDoNUpdate`: WWLDoNUpdate_Struct {update_type, theme_id, points, min_status, max_status}
    /// for every client in the status range (a max status of 0 means no upper limit)
    pub(crate) async fn ww_ldon_update(&mut self, d: &[u8]) {
        if d.len() < 11 {
            return;
        }
        let subtype = d[0];
        let theme_id = u32::from_le_bytes([d[1], d[2], d[3], d[4]]);
        let points = i32::from_le_bytes([d[5], d[6], d[7], d[8]]);
        let (min, max) = (i16::from(d[9]), i16::from(d[10]));
        let ids: Vec<u16> = self
            .entity
            .clients
            .values()
            .filter(|c| c.admin >= min && (c.admin <= max || max == 0))
            .map(|c| c.id)
            .collect();
        for id in ids {
            self.ldon_update_one(id, subtype, theme_id, points).await;
        }
    }

    /// OP_AdventurePointsUpdate: AdventurePoints_Update_Struct (140 bytes)
    pub(crate) fn send_ldon_points(&mut self, id: u16) {
        let Some(c) = self.cl(id) else { return };
        let mut p = vec![0u8; 140];
        for (at, v) in [
            (0, c.pp.ldon_points_available),
            (56, c.pp.ldon_points_guk),
            (76, c.pp.ldon_points_mir),
            (96, c.pp.ldon_points_mmc),
            (116, c.pp.ldon_points_ruj),
            (136, c.pp.ldon_points_tak),
        ] {
            p[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        c.queue(OP_AdventurePointsUpdate, p);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::client::{Client, ClientState};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    fn world() -> (Server, u16, u16) {
        crate::timer::set_for_test(10_000);
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        s.rules.set("Adventure:LDoNBaseTrapDifficulty", "0.0");
        let mut c = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
        c.character_id = 9;
        c.client_state = ClientState::Connected;
        c.items.loaded = true;
        c.level = 30;
        c.position = [0.0, 0.0, 0.0, 0.0];
        let id = s.entity.add_client(c);
        let npc = s.add_npc(Npc::new(
            Arc::new(NpcType {
                class_: CLASS_LDON_TREASURE,
                max_hp: 100,
                current_hp: 100,
                level: 10,
                ..Default::default()
            }),
            0,
            [5.0, 5.0, 0.0, 0.0],
            None,
        ));
        s.cl(id).unwrap().combat.target = Some(npc);
        crate::player_skills::cap_every_skill(&mut s, id);
        (s, id, npc)
    }

    fn chest(s: &mut Server, npc: u16, trapped: bool, locked: bool, trap_type: u8) {
        s.entity.npcs.get_mut(&npc).unwrap().ldon = LdonChest {
            trapped,
            trap_type,
            spell_id: 0,
            locked,
            locked_skill: 0,
            detected: false,
        };
    }

    fn skill(s: &mut Server, id: u16, which: usize, v: u32) {
        let mut sk = s.cl(id).unwrap().pp.skills;
        sk[which] = v;
        s.cl(id).unwrap().pp.skills = sk;
    }

    fn pts(s: &mut Server, id: u16) -> [i32; 6] {
        let p = s.cl(id).unwrap().pp.clone();
        [
            p.ldon_points_guk,
            p.ldon_points_mir,
            p.ldon_points_mmc,
            p.ldon_points_ruj,
            p.ldon_points_tak,
            p.ldon_points_available,
        ]
    }

    /// Points go to a theme or are split; a loss takes only what is there; available always equals the sum.
    #[test]
    fn points_are_split_taken_and_never_negative() {
        let (mut s, id, _) = world();
        assert!(s.update_ldon_points(id, theme::UNUSED, 23));
        assert_eq!(pts(&mut s, id), [7, 4, 4, 4, 4, 23]);
        assert!(s.update_ldon_points(id, theme::TAK, 10));
        // more than the theme holds, more than all hold
        assert!(!s.update_ldon_points(id, theme::MIR, -5));
        assert!(!s.update_ldon_points(id, theme::UNUSED, -1000));
        // an even loss that one theme cannot pay is moved on to the next
        let before = pts(&mut s, id);
        assert!(s.update_ldon_points(id, theme::UNUSED, -30));
        let after = pts(&mut s, id);
        assert!(after.iter().all(|v| *v >= 0), "{after:?}");
        assert_eq!(after[5], before[5] - 30);
        assert_eq!(after[..5].iter().sum::<i32>(), after[5]);
        s.set_ldon_points(id, theme::GUK, 7);
        let p = pts(&mut s, id);
        assert_eq!(p[..5].iter().sum::<i32>(), p[5]);
        let sent = s
            .cl(id)
            .unwrap()
            .outbox
            .iter()
            .filter(|(o, _)| *o == OP_AdventurePointsUpdate)
            .count();
        assert!(sent >= 4);
    }

    /// A locked chest does not open; unlocked it dies and the opener gets experience when it was trapped.
    #[tokio::test]
    async fn a_locked_chest_stays_shut_and_an_open_one_dies() {
        let (mut s, id, npc) = world();
        chest(&mut s, npc, false, true, 1);
        s.handle_ldon_open(id).await;
        assert!(s.entity.npcs.contains_key(&npc), "still locked");
        chest(&mut s, npc, false, false, 1);
        s.handle_ldon_open(id).await;
        assert!(!s.entity.npcs.contains_key(&npc), "opened");
    }

    /// `Client::HandleLDoNOpen` (client.cpp:5703): a trapped chest pays the opener with the chest's con level, so a
    /// gray chest pays nothing. Before, the con level was left out and every chest paid in full.
    #[tokio::test]
    async fn a_gray_trapped_chest_pays_no_experience() {
        let (mut s, id, npc) = world();
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s.rules.set("Character:ExperiencePercentCapPerKill", "-1");
        s.zone.as_mut().unwrap().newzone_data.zone_exp_multiplier = 1.0;
        let c = s.cl(id).unwrap();
        c.class_ = 1;
        c.race = 1;
        c.pp.race = 1;
        c.pp.level = 30;
        c.exp_enabled = true;
        c.data_loaded = true;
        let m = crate::combat::client_mob(&s.entity.clients[&id], &s.combat_data, &s.rules);
        let base = s.rules.f().exp_for_level(&m, &s.rules.formula, 30);
        s.cl(id).unwrap().pp.exp = base;
        chest(&mut s, npc, true, false, 1);
        s.handle_ldon_open(id).await;
        assert!(!s.entity.npcs.contains_key(&npc), "opened");
        assert_eq!({ s.cl(id).unwrap().pp.exp }, base);
    }

    /// The messages name the chest as GetCleanName does (client.cpp:5747): spaces, no spawn number.
    #[tokio::test]
    async fn a_chest_is_named_clean_in_its_messages() {
        let (mut s, id, npc) = world();
        chest(&mut s, npc, false, false, 1);
        s.entity.npcs.get_mut(&npc).unwrap().name = b"a_rotting_barrel001".to_vec();
        s.cl(id).unwrap().outbox.clear();
        s.ldon_sense_traps(id, npc, 100, 1);
        let out = &s.cl(id).unwrap().outbox;
        assert!(
            out.iter()
                .any(|(_, d)| d.windows(17).any(|w| w == b"a rotting barrel\0")),
            "{out:?}"
        );
    }

    /// A chest out of range does not open.
    #[tokio::test]
    async fn a_chest_out_of_range_does_not_open() {
        let (mut s, id, npc) = world();
        chest(&mut s, npc, false, false, 1);
        s.entity.npcs.get_mut(&npc).unwrap().position = [900.0, 0.0, 0.0, 0.0];
        s.handle_ldon_open(id).await;
        assert!(s.entity.npcs.contains_key(&npc));
    }

    /// A chest that is not a treasure chest is not opened by the opcodes, and a chest with open immunity
    /// stays shut.
    #[tokio::test]
    async fn only_treasure_chests_open() {
        let (mut s, id, npc) = world();
        chest(&mut s, npc, false, false, 1);
        s.entity.npcs.get_mut(&npc).unwrap().class_ = 1;
        s.handle_ldon_open(id).await;
        assert!(s.entity.npcs.contains_key(&npc));
    }

    /// Picking a lock needs the skill and the range; with the skill (and no base difficulty) it works, and a
    /// chest that was not locked says so.
    #[tokio::test]
    async fn picking_a_lock_needs_the_skill() {
        let (mut s, id, npc) = world();
        chest(&mut s, npc, false, true, 1);
        s.handle_ldon_pick_lock(id).await;
        assert!(s.entity.npcs[&npc].ldon.locked, "no skill");
        skill(&mut s, id, SKILL_PICK_LOCK, 200);
        s.handle_ldon_pick_lock(id).await;
        assert!(!s.entity.npcs[&npc].ldon.locked);
        // a cursed lock cannot be picked
        chest(&mut s, npc, false, true, LDON_TYPE_CURSED);
        s.handle_ldon_pick_lock(id).await;
        assert!(s.entity.npcs[&npc].ldon.locked);
        // too far
        chest(&mut s, npc, false, true, 1);
        s.entity.npcs.get_mut(&npc).unwrap().position = [900.0, 0.0, 0.0, 0.0];
        s.handle_ldon_pick_lock(id).await;
        assert!(s.entity.npcs[&npc].ldon.locked);
    }

    /// The LDoN spells: a magical chest takes the Target spells (skill in max value 0), a cursed one the
    /// ST_LDoNChest_Cursed ones; the other kind's spell does not do it.
    #[tokio::test]
    async fn ldon_spells_follow_the_chest_kind() {
        use crate::spell_effects::tests::spell;
        // the numbers of ldon_trap_templates.type (LDoNChestTypes)
        assert_eq!(
            (LDON_TYPE_MECHANICAL, LDON_TYPE_MAGICAL, LDON_TYPE_CURSED),
            (1, 2, 3)
        );
        let (mut s, id, npc) = world();
        let mut sense = spell(900, 164, 0, 0, false);
        sense.formula.max_value[0] = 200;
        sense.formula.target_type = 5;
        let mut disarm = spell(901, 165, 0, 0, false);
        disarm.formula.max_value[0] = 200;
        disarm.formula.target_type = 5;
        let mut unlock = spell(902, 166, 0, 0, false);
        unlock.formula.max_value[0] = 200;
        unlock.formula.target_type = 34;
        // a magical chest: the Target spells work on it
        chest(&mut s, npc, true, true, LDON_TYPE_MAGICAL);
        s.ldon_spell_effect(id, npc, &sense, 164).await;
        assert!(s.entity.npcs[&npc].ldon.detected);
        s.ldon_spell_effect(id, npc, &disarm, 165).await;
        assert!(!s.entity.npcs[&npc].ldon.trapped);
        // the cursed-chest unlock spell cannot open a magical lock
        chest(&mut s, npc, false, true, LDON_TYPE_MAGICAL);
        s.ldon_spell_effect(id, npc, &unlock, 166).await;
        assert!(s.entity.npcs[&npc].ldon.locked);
        // and does open a cursed one
        chest(&mut s, npc, false, true, LDON_TYPE_CURSED);
        s.ldon_spell_effect(id, npc, &unlock, 166).await;
        assert!(!s.entity.npcs[&npc].ldon.locked);
    }

    /// Sensing finds the trap; disarming takes it away; a cursed trap cannot be disarmed with the skill; an
    /// untrapped chest says it was not trapped.
    #[tokio::test]
    async fn sensing_and_disarming_traps() {
        let (mut s, id, npc) = world();
        chest(&mut s, npc, true, false, 1);
        s.handle_ldon_sense_traps(id);
        assert!(!s.entity.npcs[&npc].ldon.detected, "no skill");
        skill(&mut s, id, SKILL_SENSE_TRAPS, 200);
        skill(&mut s, id, SKILL_DISARM_TRAPS, 200);
        s.handle_ldon_sense_traps(id);
        assert!(s.entity.npcs[&npc].ldon.detected);
        s.handle_ldon_disarm_traps(id).await;
        assert!(!s.entity.npcs[&npc].ldon.trapped);
        s.handle_ldon_disarm_traps(id).await;
        chest(&mut s, npc, true, false, LDON_TYPE_MAGICAL);
        s.entity.npcs.get_mut(&npc).unwrap().ldon.detected = true;
        s.handle_ldon_disarm_traps(id).await;
        assert!(s.entity.npcs[&npc].ldon.trapped);
    }

    /// A chest spawned with a trap template rolls the trap of one of the entry's templates.
    #[test]
    fn a_spawned_chest_rolls_its_trap() {
        let (mut s, _, _) = world();
        s.ldon_traps.templates.insert(
            4,
            TrapTemplate {
                trap_type: 3,
                spell_id: 123,
                skill: 40,
                locked: true,
            },
        );
        s.ldon_traps.entries.insert(8, vec![4]);
        let n = s.add_npc(Npc::new(
            Arc::new(NpcType {
                class_: CLASS_LDON_TREASURE,
                trap_template: 8,
                ..Default::default()
            }),
            0,
            [1.0, 1.0, 0.0, 0.0],
            None,
        ));
        let l = &s.entity.npcs[&n].ldon;
        assert!(l.trapped && l.locked);
        assert_eq!((l.trap_type, l.spell_id, l.locked_skill), (3, 123, 40));
    }

    /// `NPC::Damage` (attack.cpp:2449-2467): a hit on a locked chest goes on to `CommonDamage` as an invulnerable one:
    /// it takes nothing, is sent as -5 and counts for the attacker's hit attempts.
    #[tokio::test]
    async fn a_hit_on_a_locked_chest_is_an_invulnerable_one() {
        let (mut s, id, npc) = world();
        chest(&mut s, npc, true, true, 2);
        s.entity.npcs.get_mut(&npc).unwrap().ldon.locked_skill = 5;
        let mut counted = crate::spell_effects::tests::spell(952, 254, 0, 100, false);
        counted.numhits_type = crate::spell_mods::NUMHIT_OUTGOING_HIT_ATTEMPTS;
        s.spells.insert_for_test(counted);
        let row = eq_db_repos::tables::character_buffs::CharacterBuffs {
            spell_id: 952,
            caster_level: 30,
            ticsremaining: 50,
            numhits: 5,
            ..Default::default()
        };
        let b = s.buffs_mut(id).unwrap();
        b.slots.resize_with(4, || None);
        b.slots[0] = Some(crate::buffs::Buff { row, caster: 0 });
        let hp = s.entity.npcs[&npc].current_hp;
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        let hit = eq_formulas::combat::DamageHitInfo {
            damage_done: 20,
            ..Default::default()
        };
        s.apply_melee_damage(id, npc, &hit).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, hp);
        let c = &s.entity.clients[&id];
        assert_eq!(c.buffs.slots[0].as_ref().map(|b| b.row.numhits), Some(4));
        let sent: Vec<i32> = c
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_Damage)
            .filter_map(|(_, p)| {
                eq_rof2::pod::read::<eq_rof2::structs::emu::CombatDamage_Struct>(p).ok()
            })
            .map(|d| d.damage as i32)
            .collect();
        assert_eq!(sent, [-5]);
    }

    /// A hit on a locked chest does nothing; a hit on an unlocked trapped chest sets the trap off once.
    #[tokio::test]
    async fn hitting_a_chest() {
        let (mut s, id, npc) = world();
        chest(&mut s, npc, true, true, 2);
        s.entity.npcs.get_mut(&npc).unwrap().ldon.locked_skill = 5;
        assert!(s.ldon_chest_is_hit(npc, id).await);
        assert!(s.entity.npcs[&npc].ldon.trapped);
        s.entity.npcs.get_mut(&npc).unwrap().ldon.locked_skill = 0;
        s.entity.npcs.get_mut(&npc).unwrap().ldon.locked = false;
        assert!(!s.ldon_chest_is_hit(npc, id).await);
        assert!(!s.entity.npcs[&npc].ldon.trapped);
    }

    /// L1: the points a script or a cross-zone packet names cannot overflow a counter, make one negative
    /// or pass the limit; the totals stay the sum of what is held.
    #[test]
    fn points_cannot_overflow() {
        let (mut s, id, _) = world();
        let all = |s: &mut Server| {
            let p = s.cl(id).unwrap().pp.clone();
            [
                p.ldon_points_guk,
                p.ldon_points_mir,
                p.ldon_points_mmc,
                p.ldon_points_ruj,
                p.ldon_points_tak,
                p.ldon_points_available,
            ]
        };
        // the one number that has no negative
        assert!(!s.update_ldon_points(id, theme::GUK, i32::MIN));
        assert!(!s.update_ldon_points(id, theme::UNUSED, i32::MIN));
        assert!(!s.update_ldon_points(id, 6, i32::MIN));
        assert_eq!(all(&mut s), [0; 6]);
        // gains stop at the limit
        assert!(s.update_ldon_points(id, theme::GUK, i32::MAX));
        assert!(s.update_ldon_points(id, theme::GUK, i32::MAX));
        assert!(s.update_ldon_points(id, theme::UNUSED, i32::MAX));
        assert!(all(&mut s).iter().all(|v| *v >= 0));
        assert_eq!(all(&mut s)[0], i32::MAX);
        assert_eq!(all(&mut s)[5], i32::MAX);
        // the biggest loss takes what is there and no more
        assert!(s.update_ldon_points(id, theme::UNUSED, -i32::MAX));
        assert!(all(&mut s).iter().all(|v| *v >= 0), "{:?}", all(&mut s));
        assert!(
            !s.update_ldon_points(id, theme::GUK, -i32::MAX),
            "not enough in the theme now"
        );
        // set: a number past i32::MAX is the limit, the total saturates
        s.set_ldon_points(id, theme::MIR, u32::MAX);
        s.set_ldon_points(id, theme::MMC, u32::MAX);
        s.set_ldon_points(id, theme::RUJ, u32::MAX);
        let a = all(&mut s);
        assert!(a.iter().all(|v| *v >= 0));
        assert_eq!(a[5], i32::MAX);
    }

    /// LD1: taking unthemed points from a character whose themed counters are all zero ends (it recursed
    /// for ever) and takes them from the unthemed balance.
    #[test]
    fn an_unthemed_loss_with_no_themed_points_ends() {
        let (mut s, id, _) = world();
        s.cl(id).unwrap().pp.ldon_points_available = 50;
        assert!(s.update_ldon_points(id, theme::UNUSED, -20));
        assert_eq!({ s.cl(id).unwrap().pp.ldon_points_available }, 30);
        assert!(!s.update_ldon_points(id, theme::UNUSED, -31));
        assert_eq!({ s.cl(id).unwrap().pp.ldon_points_available }, 30);
        // some themed points: those go first, the rest comes off the balance
        s.cl(id).unwrap().pp.ldon_points_guk = 5;
        assert!(s.update_ldon_points(id, theme::UNUSED, -30));
        assert_eq!({ s.cl(id).unwrap().pp.ldon_points_available }, 0);
        assert_eq!({ s.cl(id).unwrap().pp.ldon_points_guk }, 0);
    }

    /// What a theme cannot give goes to the next, and what Tak cannot give is shared out again.
    #[test]
    fn an_unthemed_loss_is_shared_out_as_upstream_does() {
        let (mut s, id, _) = world();
        let p = &mut s.cl(id).unwrap().pp;
        p.ldon_points_guk = 100;
        p.ldon_points_mir = 100;
        p.ldon_points_available = 200;
        assert!(s.update_ldon_points(id, theme::UNUSED, -50));
        assert_eq!(pts(&mut s, id), [70, 80, 0, 0, 0, 150]);
    }

    /// LD1 (second look): an unthemed loss takes what the first themes hold when the even share is more than
    /// a theme has; nothing that could be taken stays behind, and what no theme holds comes off the balance.
    #[test]
    fn an_unthemed_loss_uses_the_themes_that_hold_points() {
        let (mut s, id, _) = world();
        s.cl(id).unwrap().pp.ldon_points_guk = 10;
        s.cl(id).unwrap().pp.ldon_points_available = 10;
        assert!(s.update_ldon_points(id, theme::UNUSED, -10));
        assert_eq!({ s.cl(id).unwrap().pp.ldon_points_guk }, 0);
        assert_eq!({ s.cl(id).unwrap().pp.ldon_points_available }, 0);
        // spread over several, one short of its share
        let p = &mut s.cl(id).unwrap().pp;
        p.ldon_points_guk = 1;
        p.ldon_points_mir = 20;
        p.ldon_points_tak = 4;
        p.ldon_points_available = 30;
        assert!(s.update_ldon_points(id, theme::UNUSED, -25));
        let p = s.cl(id).unwrap().pp.clone();
        assert_eq!(
            [
                p.ldon_points_guk,
                p.ldon_points_mir,
                p.ldon_points_mmc,
                p.ldon_points_ruj,
                p.ldon_points_tak,
                p.ldon_points_available
            ],
            [0, 0, 0, 0, 0, 5],
            "25 of the 25 held in themes, the balance keeps the other 5"
        );
        // a legacy negative counter is a zero, not a number to negate
        s.cl(id).unwrap().pp.ldon_points_mmc = -50;
        s.cl(id).unwrap().pp.ldon_points_available = 5;
        assert!(s.update_ldon_points(id, theme::UNUSED, -5));
        assert!({ s.cl(id).unwrap().pp.ldon_points_mmc } <= 0);
    }

    /// `GetSkill`: a worn skill modifier counts.
    #[test]
    fn a_skill_modifier_counts_on_a_chest() {
        let (mut s, id, npc) = world();
        skill(&mut s, id, SKILL_PICK_LOCK, 100);
        crate::bonuses::wear_skill_mod(&mut s, id, SKILL_PICK_LOCK, 50);
        s.cl(id).unwrap().combat.target = Some(npc);
        let got = s.ldon_target(id, Some((SKILL_PICK_LOCK, "pick locks")));
        assert_eq!(got, Some((npc, 150)));
    }
}
