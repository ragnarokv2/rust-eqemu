//! The `Merc` mob and the hire flow (zone/merc.cpp, zone/zonedb.cpp, zone/client_packet.cpp):
//! `GetMercenaryType`, `Merc::LoadMercenary`, `Client::SpawnMerc`, `Merc::Spawn`/`Suspend`/`Unsuspend`/
//! `Depop`/`Save`, `MercJoinClientGroup`, `Client::CheckCanHireMerc`, the upkeep timer and
//! `Handle_OP_MercenaryHire`. A merc is an `Npc` whose `merc` is `Some` (merc.rs `MercState`).
//!
//! Not yet: the merc's equipment (`LoadMercenaryEquipment`), its buffs, its spells and the AI (M4), the
//! suspend request and switch handlers (M5).

use std::sync::Arc;

use eq_db_repos::tables::mercs::Mercs;
use eq_db_repos::tables::npc_types_tint::NpcTypesTint;

use crate::group_npc::GroupNpcKind;
use crate::groups::{Group, MAX_GROUP_MEMBERS};
use crate::merc::*;
use crate::npc::Npc;
use crate::npc_types::NpcType;
use crate::worldserver::chat;
use crate::{Server, log};

/// `PTimerTypes::pTimerMercSuspend` (common/ptimer.h:58)
pub const PTIMER_MERC_SUSPEND: u32 = 902;

/// `Zone::AllowMercs()`: upstream sets `allow_mercs = true` when the zone loads and never changes it.
const ZONE_ALLOWS_MERCS: bool = true;

/// `Merc::ScaleStats` (zone/merc.cpp:4510) applied to the type the `Merc` is built from: every base stat
/// that is not 0 times the rate, health, mana and endurance set to their maxima.
pub fn scale_merc_type(t: &mut NpcType, scalepercent: i32) {
    if scalepercent <= 0 {
        return;
    }
    let rate = scalepercent as f32 / 100.0;
    let sc = |v: i32| (v as f32 * rate) as i32;
    let c = &mut t.combat;
    if (t.max_hp as f32 * rate) as i64 > 1 {
        t.max_hp = (t.max_hp as f32 * rate) as i64;
        t.current_hp = t.max_hp;
    }
    if c.mana != 0 {
        c.mana = (c.mana as f32 * rate) as i64;
    }
    for v in [
        &mut c.ac,
        &mut c.atk,
        &mut c.strength,
        &mut c.stamina,
        &mut c.agility,
        &mut c.dexterity,
        &mut c.intelligence,
        &mut c.wisdom,
        &mut c.charisma,
    ] {
        if *v != 0 {
            *v = sc(*v);
        }
    }
    for v in c.resists.iter_mut().take(6) {
        if *v != 0 {
            *v = sc(*v);
        }
    }
    if c.max_damage != 0 {
        c.max_damage = sc(c.max_damage as i32) as u32;
    }
    if c.min_damage != 0 {
        c.min_damage = sc(c.min_damage as i32) as u32;
    }
}

/// `Merc::CalcMaxHP` and `Merc::CalcMaxMana` (zone/merc.cpp:473, 506): the base values are the type's
/// (scaled) health and mana; mana only for the caster classes. (The group leadership AA enhancements and
/// the `HPPercCap`/`ManaPercCap` caps come with the AA and spell phases.)
pub fn merc_calc_vitals(n: &mut Npc) {
    let item = n.item_bonuses.as_deref();
    let spell = &n.mob.buffs.stats;
    let mut hp = n.npc_type.max_hp + item.map_or(0, |b| b.hp);
    let nd = 10000 + spell.percent_max_hp_change + item.map_or(0, |b| b.percent_max_hp_change);
    hp = (hp as f32 * nd as f32 / 10000.0) as i64;
    hp += spell.flat_max_hp_change + item.map_or(0, |b| b.flat_max_hp_change);
    let mana = if matches!(n.class_, 5 | 8 | 11..=14 | 2..=4 | 6 | 10 | 15) {
        (n.npc_type.combat.mana + item.map_or(0, |b| b.mana) + spell.mana).max(0)
    } else {
        0
    };
    n.mob.max_hp = hp;
    n.mob.current_hp = n.mob.current_hp.min(hp);
    n.mob.max_mana = mana;
    n.mob.mana = n.mob.mana.min(mana);
}

/// The `merc_buffs` rows of a merc become `rows`, in one transaction: a failed insert keeps the old.
async fn replace_merc_buffs(
    db: &crate::db::Db,
    merc_id: u32,
    rows: &[eq_db_repos::tables::merc_buffs::MercBuffs],
) -> bool {
    let what = format!("SaveMercenaryBuffs: merc [{merc_id}], the stored buffs stay");
    crate::db::ok(
        async {
            use eq_db_repos::repo::query_affected;
            let mut c = db.conn().await?;
            query_affected(&mut c, "START TRANSACTION").await?;
            let w: crate::db::R<()> = async {
                let sql = format!(
                    "DELETE FROM `{}` WHERE `MercID` = {merc_id}",
                    db.t("merc_buffs")
                );
                query_affected(&mut c, &sql).await?;
                if !rows.is_empty() {
                    db.repo::<eq_db_repos::tables::merc_buffs::MercBuffs>()
                        .insert_many(&mut c, rows)
                        .await?;
                }
                Ok(())
            }
            .await;
            query_affected(&mut c, if w.is_ok() { "COMMIT" } else { "ROLLBACK" }).await?;
            w
        }
        .await
        .map(Some),
        &what,
    )
    .is_some()
}

impl Server {
    /// `Merc::GetRandomName` (zone/merc.cpp:4132): a pronounceable name of 5 to 10 letters that passes
    /// the name filter and is not in use.
    pub async fn merc_random_name(&mut self) -> String {
        // upstream's char arrays are one or two bytes longer than their text: the picks that land past
        // the text (Int(0, 16) for a vowel, the top of the consonant ranges) give a NUL, which ends the
        // name (zone/merc.cpp:4135-4137)
        const fn pad<const N: usize>(s: &[u8]) -> [u8; N] {
            let mut a = [0u8; N];
            let mut i = 0;
            while i < s.len() {
                a[i] = s[i];
                i += 1;
            }
            a
        }
        const VOWELS: [u8; 18] = pad(b"aeiouyaeiouaeioe");
        const CONS: [u8; 48] = pad(b"bcdfghjklmnpqrstvwxzybcdgklmnprstvwbcdgkpstrkd");
        const PAIRCONS: [u8; 33] = pad(b"ngrkndstshthphsktrdrbrgrfrclcr");
        loop {
            let name = {
                let Some(z) = self.zone.as_mut() else {
                    return String::new();
                };
                let rng = z.spawns.random.as_mut();
                let mut rndname = [0u8; 17];
                let mut rndnum = rng.int(0, 75);
                let mut n = 1usize;
                let mut vwl = false;
                let mut dbl = false;
                if rndnum > 63 {
                    // 64-75 is a consonant pair; the name can't start with "ng" "nd" or "rk"
                    rndnum = (rndnum - 61) * 2;
                    rndname[0] = PAIRCONS[rndnum as usize];
                    rndname[1] = PAIRCONS[rndnum as usize + 1];
                    n = 2;
                } else if rndnum > 16 {
                    rndname[0] = CONS[(rndnum - 17) as usize];
                } else {
                    rndname[0] = VOWELS[rndnum as usize];
                    vwl = true;
                }
                let namlen = rng.int(5, 10) as usize;
                let mut i = n;
                while i < namlen {
                    let mut dlc = false;
                    if vwl {
                        let mut r = rng.int(0, 62);
                        if r > 46 {
                            if i as i32 > namlen as i32 - 3 {
                                // the last 2 chars end in "rk" "st" "sh" "th" "ph" "sk" "nd" or "ng"
                                r = rng.int(0, 7) * 2;
                            } else {
                                r = (r - 47) * 2;
                            }
                            rndname[i] = PAIRCONS[r as usize];
                            rndname[i + 1] = PAIRCONS[r as usize + 1];
                            dlc = true;
                            i += 1;
                        } else {
                            rndname[i] = CONS[r as usize];
                        }
                    } else {
                        rndname[i] = VOWELS[rng.int(0, 16) as usize];
                    }
                    vwl = !vwl;
                    if !dbl && !dlc && rng.int(0, i as i32 + 9) == 0 {
                        rndname[i + 1] = rndname[i];
                        dbl = true;
                        i += 1;
                    }
                    i += 1;
                }
                rndname[0] = rndname[0].to_ascii_uppercase();
                let end = rndname.iter().position(|&c| c == 0).unwrap_or(17);
                String::from_utf8_lossy(&rndname[..end]).into_owned()
            };
            // (upstream's "begins with an upper-case letter" test, `< 'A' && > 'Z'`, never fails)
            if crate::titles::check_name_filter(&self.db, &name, false).await
                && !self.is_name_used(&name).await
            {
                return name;
            }
        }
    }

    /// `ZoneDatabase::GetMercenaryType` (zone/zonedb.cpp:1952): the stats of a merc template for an owner
    /// level, as an NPC type; None for no row or template 0.
    pub async fn get_mercenary_type(
        &self,
        merc_npc_type_id: u32,
        race_id: u16,
        owner_level: u32,
    ) -> Option<NpcType> {
        if merc_npc_type_id == 0 {
            return None;
        }
        let db = &self.db;
        let rows = db
            .raw(&format!(
                "SELECT m_stats.merc_npc_type_id, '' AS name, m_stats.level, m_types.race_id, \
                 m_subtypes.class_id, m_stats.hp, m_stats.mana, 0 AS gender, m_armorinfo.texture, \
                 m_armorinfo.helmtexture, m_stats.attack_delay, m_stats.STR, m_stats.STA, m_stats.DEX, \
                 m_stats.AGI, m_stats._INT, m_stats.WIS, m_stats.CHA, m_stats.MR, m_stats.CR, \
                 m_stats.DR, m_stats.FR, m_stats.PR, m_stats.Corrup, m_stats.mindmg, m_stats.maxdmg, \
                 m_stats.attack_count, m_stats.special_abilities, m_weaponinfo.d_melee_texture1, \
                 m_weaponinfo.d_melee_texture2, m_weaponinfo.prim_melee_type, \
                 m_weaponinfo.sec_melee_type, m_stats.runspeed, m_stats.hp_regen_rate, \
                 m_stats.mana_regen_rate, 1 AS bodytype, m_armorinfo.armortint_id, \
                 m_armorinfo.armortint_red, m_armorinfo.armortint_green, m_armorinfo.armortint_blue, \
                 m_stats.AC, m_stats.ATK, m_stats.Accuracy, m_stats.statscale, m_stats.spellscale, \
                 m_stats.healscale \
                 FROM {} m_stats \
                 INNER JOIN {} m_armorinfo \
                 ON m_stats.merc_npc_type_id = m_armorinfo.merc_npc_type_id \
                 AND m_armorinfo.minlevel <= m_stats.level AND m_armorinfo.maxlevel >= m_stats.level \
                 INNER JOIN {} m_weaponinfo \
                 ON m_stats.merc_npc_type_id = m_weaponinfo.merc_npc_type_id \
                 AND m_weaponinfo.minlevel <= m_stats.level AND m_weaponinfo.maxlevel >= m_stats.level \
                 INNER JOIN {} m_templates \
                 ON m_templates.merc_npc_type_id = m_stats.merc_npc_type_id \
                 INNER JOIN {} m_types \
                 ON m_templates.merc_type_id = m_types.merc_type_id \
                 INNER JOIN {} m_subtypes \
                 ON m_templates.merc_subtype_id = m_subtypes.merc_subtype_id \
                 WHERE m_templates.merc_npc_type_id = {merc_npc_type_id} AND m_types.race_id = {race_id} \
                 AND m_stats.clientlevel = {owner_level}",
                db.t("merc_stats"),
                db.t("merc_armorinfo"),
                db.t("merc_weaponinfo"),
                db.t("merc_templates"),
                db.t("merc_types"),
                db.t("merc_subtypes"),
            ))
            .await;
        let row = rows.first()?;
        let i = |k: usize| {
            crate::db::cell(row, k).map_or(0, |v| eq_db_repos::cparse::atoi(v.as_bytes()))
        };
        let f = |k: usize| {
            crate::db::cell(row, k).map_or(0.0, |v| v.trim().parse::<f32>().unwrap_or(0.0))
        };
        let mut t = NpcType {
            npc_id: i(0) as u32,
            level: i(2) as u8,
            race: i(3) as u16,
            class_: i(4) as u8,
            max_hp: i64::from(i(5)),
            current_hp: i64::from(i(5)),
            gender: i(7) as u8,
            texture: i(8) as u8,
            helmtexture: i(9) as u8,
            d_melee_texture1: i(28) as u32,
            d_melee_texture2: i(29) as u32,
            runspeed: f(32),
            aggroradius: self.rules.i("Mercs:AggroRadius"),
            bodytype: crate::db::cell(row, 35)
                .filter(|v| !v.is_empty())
                .map_or(1, |v| eq_db_repos::cparse::atoi(v.as_bytes()) as u8),
            scalerate: i(43),
            skip_global_loot: true,
            ..NpcType::default()
        };
        t.special_abilities = crate::db::cell(row, 27).unwrap_or_default();
        let c = &mut t.combat;
        c.mana = i64::from(i(6));
        c.attack_delay = (i(10) * 100) as u32; // TODO: fix DB
        c.strength = i(11);
        c.stamina = i(12);
        c.dexterity = i(13);
        c.agility = i(14);
        c.intelligence = i(15);
        c.wisdom = i(16);
        c.charisma = i(17);
        // MR CR DR FR PR Corrup -> [mr, fr, cr, pr, dr, corrup, 0]
        c.resists = [i(18), i(21), i(19), i(22), i(20), i(23), 0];
        c.min_damage = i(24) as u32;
        c.max_damage = i(25) as u32;
        c.attack_count = i(26) as i16;
        c.skill = i(30) as usize;
        c.secondary_skill = i(31) as usize;
        c.hp_regen = i64::from(i(33));
        c.mana_regen = i64::from(i(34));
        c.ac = i(40);
        c.atk = i(41);
        c.accuracy = i(42);
        c.spell_scale = f(44);
        c.heal_scale = f(45);
        // the armor tint: slot 0 from the three columns, the others a copy of it, or the npc_types_tint row
        let tint_id = i(36) as u32;
        let mut head = (((i(37) & 0xFF) as u32) << 16)
            | (((i(38) & 0xFF) as u32) << 8)
            | (i(39) & 0xFF) as u32;
        if head != 0 {
            head |= 0xFF << 24;
        }
        t.armor_tint[0] = head;
        let mut tint_id = tint_id;
        if tint_id == 0 {
            for tint in t.armor_tint.iter_mut().skip(1) {
                *tint = head;
            }
        } else if head == 0 {
            let row = {
                let Ok(mut c) = db.conn().await else {
                    return Some(t);
                };
                db.repo::<NpcTypesTint>()
                    .find_one(&mut c, tint_id)
                    .await
                    .ok()
            };
            match row {
                Some(e) if e.id != 0 => {
                    // upstream assigns the three parts to the same Color one after the other, so the
                    // blue part is what stays (zonedb.cpp:2114-2155)
                    let blues = [
                        e.blu1h, e.blu2c, e.blu3a, e.blu4b, e.blu5g, e.blu6l, e.blu7f, e.blu8x,
                        e.blu9x,
                    ];
                    // Head, Chest, Arms, Wrist, Hands, Legs, Feet, Primary, Secondary
                    for (s, b) in blues.iter().enumerate() {
                        t.armor_tint[s] = u32::from(*b);
                    }
                }
                _ => tint_id = 0,
            }
        }
        let _ = tint_id;
        Some(t)
    }

    /// `ZoneDatabase::LoadMercenaryEquipment` (zone/zonedb.cpp:2492): the `merc_inventory` rows of the merc's
    /// subtype and level fill `equipment[]` from slot 0 up, in row order and not by item slot (upstream
    /// quirk); then `Merc::UpdateEquipmentLight` and the vitals the items change.
    async fn merc_load_equipment(&mut self, n: &mut Npc) {
        let Some(ms) = n.merc.as_deref() else { return };
        let tier = ms.tier_id;
        let db = self.db.clone();
        let rows = async {
            let mut c = db.conn().await.ok()?;
            let subtype = db
                .repo::<eq_db_repos::tables::merc_subtypes::MercSubtypes>()
                .get_subtype(&mut c, n.class_, tier)
                .await
                .ok()?;
            db.repo::<eq_db_repos::tables::merc_inventory::MercInventory>()
                .get_where(
                    &mut c,
                    &format!(
                        "`merc_subtype_id` = {subtype} AND `min_level` <= {l} AND `max_level` >= {l}",
                        l = n.level
                    ),
                )
                .await
                .ok()
        }
        .await
        .unwrap_or_default();
        let ids: Vec<u32> = rows.iter().map(|r| r.item_id).filter(|&i| i != 0).collect();
        self.load_items(ids.clone()).await;
        // EQ::invslot::EQUIPMENT_COUNT
        for (slot, id) in ids.iter().take(n.equipment.len()).enumerate() {
            // (an id with no item is stored upstream and skipped by the light and the bonuses)
            n.equipment[slot] = self.get_item(*id);
        }
        let source = &self.items.source;
        crate::loot::update_equipment_light(n, &|i| source.get_item(i));
        self.merc_set_item_bonuses(n);
    }

    /// `Merc::LoadMercenarySpells` (zone/merc.cpp:4180): the zone's spells of the merc's class that are for its
    /// proficiency and level, the highest slot first; an attack proc becomes the merc's melee proc.
    ///
    /// shortcut: `AddProcToWeapon` fills one of several `PermaProcs` slots; an NPC here holds one innate melee
    /// proc, so the first proc entry wins. Upgrade with the merc combat phase if a template has two.
    fn merc_load_spells(&self, n: &mut Npc) {
        let Some(proficiency) = n.merc.as_deref().map(|m| m.proficiency_id) else {
            return;
        };
        let Some(z) = self.zone.as_ref() else { return };
        let level = n.level;
        let mut spells: Vec<MercSpell> = z
            .merc
            .spell_list
            .get(&u32::from(n.class_))
            .map(|l| l.as_slice())
            .unwrap_or_default()
            .iter()
            .filter(|e| {
                e.proficiency_id == proficiency
                    && level >= e.min_level
                    && level <= e.max_level
                    && e.spell_id > 0
            })
            .map(|e| MercSpell {
                spell_id: e.spell_id,
                kind: e.kind,
                stance: e.stance,
                slot: e.slot,
                proc_chance: e.proc_chance,
                time_cancast: 0,
            })
            .collect();
        spells.sort_by_key(|a| std::cmp::Reverse(a.slot));
        if let Some(p) = spells
            .iter()
            .find(|s| s.proc_chance > 0 && self.spells.is_valid(u32::from(s.spell_id)))
            && n.innate_procs.melee.is_none()
        {
            n.innate_procs.melee = Some((p.spell_id, i32::from(p.proc_chance)));
        }
        if let Some(ms) = n.merc.as_deref_mut() {
            // an empty list disables the AI's autocast timer; a loaded one fires it at once
            if spells.is_empty() {
                ms.ai.autocast.disable();
            } else {
                ms.ai.autocast.trigger();
            }
            ms.spells = spells;
        }
    }

    /// `ZoneDatabase::LoadMercenaryBuffs` (zone/zonedb.cpp:2406)
    async fn merc_load_buffs(&mut self, n: &mut Npc, merc_id: u32) {
        let db = self.db.clone();
        let rows = async {
            let mut c = db.conn().await.ok()?;
            db.repo::<eq_db_repos::tables::merc_buffs::MercBuffs>()
                .get_where(&mut c, &format!("`MercID` = {merc_id}"))
                .await
                .ok()
        }
        .await
        .unwrap_or_default();
        if rows.is_empty() {
            return;
        }
        n.mob.buffs.slots = crate::merc_buffs::load_slots(&rows, &self.spells);
        let _ = db
            .raw(&format!(
                "DELETE FROM `{}` WHERE `MercID` = {merc_id}",
                db.t("merc_buffs")
            ))
            .await;
    }

    /// `Merc::CalcBonuses` for the part that exists: the item bonuses, then `CalcMaxHP`/`CalcMaxMana`
    /// (zone/merc.cpp:473, 506) from the scaled base values.
    pub(crate) fn merc_set_item_bonuses(&self, n: &mut Npc) {
        if n.equipment.iter().any(Option::is_some) {
            let ib = crate::bonuses::ItemBonuses::calc_merc(n.level, &n.equipment, &self.rules);
            n.item_bonuses = Some(Box::new(ib.to_stat_bonuses()));
        } else {
            n.item_bonuses = None;
        }
        crate::merc_calc::calc_max_vitals(n, crate::merc_calc::Leadership::default());
    }

    /// `Client::GetMerc` (zone/merc.cpp:5575): the entity id of the owner's spawned merc; clears the link
    /// when the merc is gone or is another's.
    pub fn get_merc(&mut self, id: u16) -> Option<u16> {
        let mid = self.entity.clients.get(&id)?.merc_id;
        if mid == 0 {
            return None;
        }
        let ok = self
            .entity
            .npcs
            .get(&mid)
            // a merc that was depopped is out of the entity list upstream (`Merc::Depop`)
            .is_some_and(|n| !n.p_depop && n.merc.as_deref().is_some_and(|m| m.owner == id));
        if !ok {
            if let Some(c) = self.cl(id) {
                c.merc_id = 0;
            }
            return None;
        }
        Some(mid)
    }

    /// `Client::MercOnlyOrNoGroup` (zone/merc.cpp:5255): no group, or a group of the client and its own
    /// merc (fewer than 3). Such a client can still be invited to a group.
    pub fn merc_only_or_no_group(&self, id: u16) -> bool {
        let name = self.name_of(id);
        let Some(g) = self.groups.get_group_by_client_name(&name) else {
            return true;
        };
        let Some(c) = self.entity.clients.get(&id) else {
            return false;
        };
        let merc_in_group = self
            .entity
            .npcs
            .get(&c.merc_id)
            .filter(|n| c.merc_id != 0 && !n.p_depop)
            .filter(|n| n.merc.as_deref().is_some_and(|m| m.owner == id))
            .is_some_and(|n| {
                g.has_member(&String::from_utf8_lossy(&crate::chat::clean_mob_name(
                    &n.name,
                )))
            });
        merc_in_group && g.count() < 3
    }

    fn merc_state(&self, merc: u16) -> Option<&MercState> {
        self.entity.npcs.get(&merc)?.merc.as_deref()
    }

    /// `Merc::LoadMercenary` (zone/merc.cpp:4283): a merc for client `c` from `template`, not yet in the
    /// zone. `merchant_id` is the liaison's entity id (0 when none); `update_from_db` takes the look,
    /// health and state of the slot's `mercs` row.
    pub async fn merc_load_mercenary(
        &mut self,
        c: u16,
        template: MercTemplate,
        merchant_id: u32,
        update_from_db: bool,
    ) -> Option<Npc> {
        // a client with a spawned merc takes that merc's template
        let template = match self.entity.clients.get(&c) {
            Some(cl) if cl.merc_id != 0 => {
                let tid = cl.merc_info[cl.merc_slot as usize].merc_template_id;
                self.zone.as_mut()?.merc.get_or_insert(tid).clone()
            }
            _ => template,
        };
        let level = self.entity.clients.get(&c)?.level;
        let mut t = self
            .get_mercenary_type(template.merc_npc_id, template.race_id, u32::from(level))
            .await?;
        let slot = self.entity.clients.get(&c)?.merc_slot as usize;
        let mut name = self.entity.clients.get(&c)?.merc_info[slot]
            .merc_name
            .clone();
        if !update_from_db {
            if name.is_empty() {
                name = self.merc_random_name().await; //sanity check.
            }
            if let Some(cl) = self.cl(c) {
                cl.merc_info[slot].merc_name = name.clone();
            }
            t.name = name.chars().take(63).collect();
        }
        t.race = template.race_id;
        // the gender and size of the liaison
        let (gender, size) = if merchant_id > 0 {
            match self.entity.npcs.get(&(merchant_id as u16)) {
                Some(n) => (n.gender, n.size),
                None => (
                    crate::default_gender::default_gender(
                        t.race,
                        self.entity.clients.get(&c)?.merc_info[slot].gender,
                    ),
                    6.0,
                ),
            }
        } else {
            let i = &self.entity.clients.get(&c)?.merc_info[slot];
            (i.gender, i.merc_size)
        };
        let owner_name = String::from_utf8_lossy(&self.entity.clients.get(&c)?.name).into_owned();
        let lastname = format!("{owner_name}'s Mercenary");
        if lastname.len() < 64 {
            t.lastname = lastname;
        }
        t.gender = gender;
        t.size = size;
        t.loottable_id = 0; // Loottable has to be 0, otherwise we'll be leavin' some corpses!
        t.npc_id = 0;
        t.class_ = template.class_id;
        t.maxlevel = 0;
        t.no_target_hotkey = true;
        // UpdateMercStats(c, true): the scaled stats
        let scalepercent = t.scalerate * self.rules.i("Mercs:ScaleRate") / 100;
        scale_merc_type(&mut t, scalepercent);
        if update_from_db {
            self.load_current_mercenary(c).await;
            let i = self.entity.clients.get(&c)?.merc_info[slot].clone();
            t.name = i.merc_name.chars().take(63).collect();
            t.gender = i.gender;
            t.size = i.merc_size;
            t.luclinface = i.face;
            t.hairstyle = i.luclin_hair_style as u8;
            t.haircolor = i.luclin_hair_color as u8;
            t.eyecolor1 = i.luclin_eye_color as u8;
            t.eyecolor2 = i.luclin_eye_color2 as u8;
            t.beardcolor = i.luclin_beard_color as u8;
            t.beard = i.luclin_beard as u8;
            t.drakkin_heritage = i.drakkin_heritage;
            t.drakkin_tattoo = i.drakkin_tattoo;
            t.drakkin_details = i.drakkin_details;
        } else if let Some(a) = self.roll_features(t.race, t.gender) {
            // RandomizeFeatures(false, true): newly hired mercs get random features
            t.luclinface = a.face;
            t.hairstyle = a.hair;
            t.haircolor = a.hair_color;
            t.eyecolor1 = a.eye_color_one;
            t.eyecolor2 = a.eye_color_two;
            t.beardcolor = a.beard_color;
            t.beard = a.beard;
            t.drakkin_heritage = a.drakkin_heritage;
            t.drakkin_tattoo = a.drakkin_tattoo;
            t.drakkin_details = a.drakkin_details;
        }
        let max_end = t.max_hp; // Hack since Endurance does not exist for NPCType yet
        let pos = {
            let p = self.entity.clients.get(&c)?.position;
            [p[0], p[1], p[2], 0.0]
        };
        let mut n = Npc::new(Arc::new(t), 0, pos, None);
        n.max_end = max_end;
        n.endurance = 0; // cur_end = 0, then RestoreEndurance in Unsuspend (when the group is joined)
        let i = self.entity.clients.get(&c)?.merc_info[slot].clone();
        if update_from_db {
            n.current_hp = if i.hp <= 0 { n.max_hp } else { i64::from(i.hp) };
            // upstream tests hp, not mana, for the mana too
            n.mana = if i.hp <= 0 {
                n.max_mana
            } else {
                i64::from(i.mana)
            };
            n.endurance = i64::from(i.endurance);
        }
        let mut state = MercState {
            merc_id: if update_from_db { i.mercid } else { 0 },
            owner: 0,
            owner_character_id: 0,
            suspended: update_from_db && i.is_suspended,
            stance: STANCE_BALANCED,
            spells: vec![],
            ai: crate::merc_ai::MercAi::new(n.class_),
            ..Default::default()
        };
        crate::merc_update::set_merc_data(&mut state, &template);
        n.merc = Some(Box::new(state));

        self.merc_load_equipment(&mut n).await;
        // LoadMercenaryBuffs: with a merc id the saved buffs come back and their rows are deleted
        let db_id = n.merc.as_deref().map_or(0, |m| m.merc_id);
        if db_id != 0 {
            self.merc_load_buffs(&mut n, db_id).await;
        }
        self.merc_load_spells(&mut n);
        log!(
            Mercenaries,
            "LoadMerc Successful for {} ({}).",
            String::from_utf8_lossy(&n.name),
            owner_name
        );
        Some(n)
    }

    /// `ZoneDatabase::LoadCurrentMercenary` (zone/zonedb.cpp:2223): the slot's row into the owner's info.
    async fn load_current_mercenary(&mut self, c: u16) -> bool {
        let Some(cl) = self.entity.clients.get(&c) else {
            return false;
        };
        let (cid, slot) = (cl.character_id, cl.merc_slot);
        if slot as usize >= MAXMERCS {
            return false;
        }
        let db = self.db.clone();
        let e = {
            let Ok(mut conn) = db.conn().await else {
                return false;
            };
            db.repo::<Mercs>()
                .get_mercenary_by_slot(&mut conn, cid, slot)
                .await
                .ok()
                .flatten()
        };
        let Some(e) = e.filter(|e| e.MercID != 0) else {
            return false;
        };
        if let Some(cl) = self.cl(c) {
            cl.merc_info[slot as usize] = merc_info_from_row(&e, e.StanceID.into());
        }
        true
    }

    /// `ZoneDatabase::LoadMercenaryInfo` (zone/zonedb.cpp:2173): every row of the owner's mercs.
    pub(crate) async fn load_mercenary_info(&mut self, c: u16) -> bool {
        let Some(cid) = self.entity.clients.get(&c).map(|c| c.character_id) else {
            return false;
        };
        let db = self.db.clone();
        let rows = {
            let Ok(mut conn) = db.conn().await else {
                return false;
            };
            db.repo::<Mercs>()
                .get_where(
                    &mut conn,
                    &format!("`OwnerCharacterID` = {cid} ORDER BY `Slot`"),
                )
                .await
                .unwrap_or_default()
        };
        if rows.is_empty() {
            return false;
        }
        if let Some(cl) = self.cl(c) {
            for e in rows.iter().filter(|e| (e.Slot as usize) < MAXMERCS) {
                // the state is 5 (normal) here, the stance the row's
                let mut i = merc_info_from_row(e, MERC_STATE_NORMAL as i32);
                i.stance = u32::from(e.StanceID);
                cl.merc_info[e.Slot as usize] = i;
            }
        }
        true
    }

    /// `Client::CheckCanSpawnMerc` (zone/merc.cpp:4928)
    pub fn check_can_spawn_merc(&mut self, id: u16, template_id: u32) -> bool {
        if !self.rules.b("Mercs:AllowMercs") {
            return false;
        }
        if !ZONE_ALLOWS_MERCS {
            self.send_merc_response_packets(id, 3);
            return false;
        }
        let client_version = self
            .zone
            .as_mut()
            .map(|z| z.merc.get_or_insert(template_id).client_version);
        let Some(client_version) = client_version else {
            return false;
        };
        if u32::from(crate::client::CLIENT_VERSION_ROF2) < client_version {
            self.send_merc_response_packets(id, 3);
            return false;
        }
        if self.raid_of_client(id).is_some() {
            self.send_merc_response_packets(id, 4);
            return false;
        }
        let name = self.name_of(id);
        if self
            .groups
            .get_group_by_client_name(&name)
            .is_some_and(|g| g.count() >= MAX_GROUP_MEMBERS)
        {
            self.send_merc_response_packets(id, 8);
            return false;
        }
        if self
            .entity
            .clients
            .get(&id)
            .is_some_and(|c| c.vitals.aggro_count > 0)
        {
            self.send_merc_response_packets(id, 9);
            return false;
        }
        log!(Mercenaries, "CheckCanSpawnMerc True for {}.", name);
        true
    }

    /// `Client::GetFirstFreeMercSlot`
    fn first_free_merc_slot(&self, id: u16) -> Option<usize> {
        let max = (self.rules.i("Mercs:MaxMercSlots").max(0) as usize).min(MAXMERCS);
        let c = self.entity.clients.get(&id)?;
        (0..max).find(|&s| c.merc_info[s].mercid == 0)
    }

    /// `Client::CheckCanHireMerc` (zone/merc.cpp:4879)
    pub fn check_can_hire_merc(
        &mut self,
        id: u16,
        merchant: Option<u16>,
        template_id: u32,
    ) -> bool {
        if !self.check_can_spawn_merc(id, template_id) {
            return false;
        }
        if self.first_free_merc_slot(id).is_none() {
            self.send_merc_response_packets(id, 6);
            return false;
        }
        let Some(merchant) = merchant else {
            self.send_merc_response_packets(id, 17);
            return false;
        };
        let (Some(c), Some(n)) = (
            self.entity.clients.get(&id),
            self.entity.npcs.get(&merchant),
        ) else {
            self.send_merc_response_packets(id, 17);
            return false;
        };
        let d: f32 = (0..3)
            .map(|i| (c.position[i] - n.position[i]).powi(2))
            .sum();
        if d > crate::inventory::USE_NPC_RANGE2 {
            self.send_merc_response_packets(id, 18);
            return false;
        }
        if self.rules.b("Mercs:ChargeMercPurchaseCost") {
            let level = c.level;
            let carried = c.get_carried_money();
            let cost = u64::from(
                self.zone
                    .as_ref()
                    .map_or(0, |z| calc_cost(&z.merc, template_id, level, 0)),
            ) * 100;
            if cost > 0 && carried < cost {
                self.send_merc_response_packets(id, 1);
                return false;
            }
        }
        log!(
            Mercenaries,
            "CheckCanHireMerc True for {}.",
            self.name_of(id)
        );
        true
    }

    /// `Merc::Spawn` (zone/merc.cpp:4667): into the entity list with its spawn packet.
    pub fn merc_spawn(&mut self, mut n: Npc, owner: u16) -> Option<u16> {
        self.entity.clients.get(&owner)?;
        let tid = n.merc.as_deref()?.template_id;
        self.zone.as_mut()?.merc.get_or_insert(tid);
        n.targetable = true;
        let name = String::from_utf8_lossy(&n.name).into_owned();
        let id = self.add_bot(n);
        // (EntityList::AddMerc's EVENT_SPAWN is add_bot's)
        log!(Mercenaries, "Spawn Mercenary {}.", name);
        Some(id)
    }

    /// `Client::SetMerc(newmerc)` (zone/merc.cpp:5642)
    pub fn client_set_merc(&mut self, id: u16, merc: Option<u16>) {
        let old = self.get_merc(id);
        if let Some(o) = old
            && let Some(m) = self
                .entity
                .npcs
                .get_mut(&o)
                .and_then(|n| n.merc.as_deref_mut())
        {
            m.owner = 0;
        }
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let (slot, cid) = (c.merc_slot as usize, c.character_id);
        let name = self.name_of(id);
        match merc {
            None => {
                if let Some(c) = self.cl(id) {
                    c.merc_id = 0;
                    let i = &mut c.merc_info[slot];
                    i.mercid = 0;
                    i.merc_template_id = 0;
                    i.is_suspended = false;
                    i.suspended_time = 0;
                    i.gender = 0;
                    i.state = 0;
                    i.merc_name.clear();
                }
                log!(Mercenaries, "SetMerc No Merc for {}.", name);
            }
            Some(m) => {
                let Some(n) = self.entity.npcs.get_mut(&m) else {
                    return;
                };
                let (gender, mname) = (n.gender, String::from_utf8_lossy(&n.name).into_owned());
                let Some(ms) = n.merc.as_deref_mut() else {
                    return;
                };
                ms.owner = id;
                ms.owner_character_id = cid;
                let (db_id, tid, susp) = (ms.merc_id, ms.template_id, ms.suspended);
                if let Some(c) = self.cl(id) {
                    c.merc_id = m;
                    let i = &mut c.merc_info[slot];
                    i.mercid = db_id;
                    i.merc_template_id = tid;
                    i.is_suspended = susp;
                    i.suspended_time = 0;
                    i.gender = gender;
                    i.state = if susp {
                        MERC_STATE_SUSPENDED as i32
                    } else {
                        MERC_STATE_NORMAL as i32
                    };
                    i.merc_name = mname;
                }
                log!(Mercenaries, "SetMerc New Merc for {}.", name);
            }
        }
    }

    /// `Merc::Save` (zone/merc.cpp:4274) = `ZoneDatabase::SaveMercenary` (zone/zonedb.cpp:2265)
    pub async fn merc_save(&mut self, merc: u16) -> bool {
        let Some(n) = self.entity.npcs.get(&merc) else {
            return false;
        };
        let Some(ms) = n.merc.as_deref() else {
            return false;
        };
        let owner = ms.owner;
        let Some(c) = self.entity.clients.get(&owner) else {
            return false;
        };
        let info = &c.merc_info[c.merc_slot as usize];
        let t = &n.npc_type;
        let mut e = Mercs {
            OwnerCharacterID: ms.owner_character_id,
            Slot: c.merc_slot,
            Name: String::from_utf8_lossy(&crate::chat::clean_mob_name(&n.name)).into_owned(),
            TemplateID: ms.template_id,
            SuspendedTime: info.suspended_time,
            IsSuspended: u8::from(ms.suspended),
            TimerRemaining: info.merc_timer_remaining,
            Gender: n.gender,
            MercSize: n.size,
            StanceID: ms.stance as u8,
            HP: n.current_hp as u32,
            Mana: n.mana as u32,
            Endurance: n.endurance as u32,
            Face: u32::from(t.luclinface),
            LuclinHairStyle: u32::from(t.hairstyle),
            LuclinHairColor: u32::from(t.haircolor),
            LuclinEyeColor: u32::from(t.eyecolor1),
            LuclinEyeColor2: u32::from(t.eyecolor2),
            LuclinBeardColor: u32::from(t.beardcolor),
            LuclinBeard: u32::from(t.beard),
            DrakkinHeritage: t.drakkin_heritage,
            DrakkinTattoo: t.drakkin_tattoo,
            DrakkinDetails: t.drakkin_details,
            ..Default::default()
        };
        let merc_db_id = ms.merc_id;
        let db = self.db.clone();
        let saved = async {
            let mut conn = db.conn().await.ok()?;
            if merc_db_id == 0 {
                let row = db
                    .repo::<Mercs>()
                    .insert_one(&mut conn, e.clone())
                    .await
                    .ok()?;
                Some(row.MercID)
            } else {
                e.MercID = merc_db_id;
                let n = db.repo::<Mercs>().update_one(&mut conn, &e).await.ok()?;
                (n > 0).then_some(merc_db_id)
            }
        }
        .await;
        let Some(new_id) = saved.filter(|&i| i != 0) else {
            if let Some(c) = self.cl(owner) {
                c.message(chat::RED, "Unable to save mercenary to the database.");
            }
            return false;
        };
        if let Some(ms) = self
            .entity
            .npcs
            .get_mut(&merc)
            .and_then(|n| n.merc.as_deref_mut())
        {
            ms.merc_id = new_id;
        }
        self.merc_update_info(merc);
        // SaveMercenaryBuffs: the rows of the merc are replaced by its buffs
        let rows = self
            .entity
            .npcs
            .get(&merc)
            .map(|n| crate::merc_buffs::save_rows(new_id, &n.mob.buffs.slots, &self.spells))
            .unwrap_or_default();
        replace_merc_buffs(&db, new_id, &rows).await;
        true
    }

    /// `Merc::UpdateMercInfo` (zone/merc.cpp:4410): the owner's slot learns what the merc is now.
    fn merc_update_info(&mut self, merc: u16) {
        let Some(n) = self.entity.npcs.get(&merc) else {
            return;
        };
        let Some(ms) = n.merc.as_deref() else {
            return;
        };
        let t = &n.npc_type;
        let upd = (
            String::from_utf8_lossy(&n.name).into_owned(),
            ms.merc_id,
            ms.suspended,
            n.gender,
            n.size,
            n.current_hp as i32,
            n.mana as i32,
            n.endurance as i32,
            t.luclinface,
            t.hairstyle,
            t.haircolor,
            t.eyecolor1,
            t.eyecolor2,
            t.beardcolor,
            t.beard,
            (t.drakkin_heritage, t.drakkin_tattoo, t.drakkin_details),
        );
        let owner = ms.owner;
        let Some(c) = self.cl(owner) else { return };
        let i = &mut c.merc_info[c.merc_slot as usize];
        i.merc_name = upd.0;
        i.mercid = upd.1;
        i.is_suspended = upd.2;
        i.gender = upd.3;
        i.merc_size = upd.4;
        i.hp = upd.5;
        i.mana = upd.6;
        i.endurance = upd.7;
        i.face = upd.8;
        i.luclin_hair_style = u32::from(upd.9);
        i.luclin_hair_color = u32::from(upd.10);
        i.luclin_eye_color = u32::from(upd.11);
        i.luclin_eye_color2 = u32::from(upd.12);
        i.luclin_beard_color = u32::from(upd.13);
        i.luclin_beard = u32::from(upd.14);
        i.drakkin_heritage = upd.15.0;
        i.drakkin_tattoo = upd.15.1;
        i.drakkin_details = upd.15.2;
    }

    /// `Merc::Depop` (zone/merc.cpp:4369) for what exists: out of the group, then removed from the zone.
    pub async fn merc_depop(&mut self, merc: u16) {
        self.merc_leave_group(merc).await;
        if let Some(n) = self.entity.npcs.get_mut(&merc) {
            n.p_depop = true;
        }
    }

    /// `Merc::RemoveMercFromGroup` (zone/merc.cpp:5395) for a merc that is not the leader (the owner
    /// leads its merc's group); a group of two or fewer is disbanded.
    pub(crate) async fn merc_leave_group(&mut self, merc: u16) {
        let Some(n) = self.entity.npcs.get(&merc) else {
            return;
        };
        let (Some(ms), name) = (
            n.merc.as_deref(),
            String::from_utf8_lossy(&crate::chat::clean_mob_name(&n.name)).into_owned(),
        ) else {
            return;
        };
        let merc_id = ms.merc_id;
        let Some(gid) = self
            .groups
            .groups
            .values()
            .find(|g| g.has_member(&name))
            .map(|g| g.id)
        else {
            return;
        };
        if let Some(n) = self.entity.npcs.get_mut(&merc) {
            n.follow_id = 0;
        }
        if self.groups.get_group(gid).is_some_and(|g| g.count() <= 2) {
            self.disband_group(gid, true).await;
        } else {
            self.remove_group_npc_member(gid, &name, 0, merc_id).await;
        }
    }

    /// `Merc::MercJoinClientGroup` (zone/merc.cpp:5455) for a merc without a group: false when the merc
    /// was suspended instead.
    pub async fn merc_join_client_group(&mut self, merc: u16) -> bool {
        let Some(owner) = self
            .merc_state(merc)
            .map(|m| m.owner)
            .filter(|&o| self.entity.clients.contains_key(&o))
        else {
            self.merc_suspend(merc).await;
            return false;
        };
        let (merc_id, cid) = {
            let m = self.merc_state(merc).expect("merc");
            (m.merc_id, m.owner_character_id)
        };
        let owner_name = self.name_of(owner);
        let kind = GroupNpcKind::Merc {
            merc_id,
            owner_character_id: cid,
        };
        let existing = self
            .groups
            .get_group_by_client_name(&owner_name)
            .map(|g| g.id);
        match existing {
            None => {
                // nobody from our group is here: a new group led by the owner
                let gid = self.groups.next_group_id(&mut self.world);
                if gid == 0 {
                    return false;
                }
                let mut g = Group::new(gid, owner_name.clone());
                g.add_member(owner_name.clone(), cid, false);
                self.groups.groups.insert(gid, g);
                // Merc::AddMercToGroup: the member is added, then the merc follows its owner
                if self.group_add_npc_member(gid, merc, kind).await {
                    self.group_add_to_group_row(gid, &owner_name, cid, 0, 0)
                        .await;
                    self.group_set_leader_row(gid, &owner_name).await;
                    self.merc_refresh_group(owner, gid);
                    self.group_aas_changed(gid).await;
                    log!(
                        Mercenaries,
                        "Mercenary joined new group: {} ({}).",
                        String::from_utf8_lossy(&self.entity.npcs[&merc].name),
                        owner_name
                    );
                } else {
                    self.disband_group(gid, true).await;
                    self.merc_suspend(merc).await;
                    return true;
                }
            }
            Some(gid) => {
                // Merc::AddMercToGroup again, for the owner's group
                if self.group_add_npc_member(gid, merc, kind).await {
                    if let Some(n) = self.entity.npcs.get_mut(&merc) {
                        n.follow_id = owner;
                    }
                    self.merc_refresh_group(owner, gid);
                    self.group_send_join_ooz(
                        gid,
                        &crate::chat::clean_mob_name(&self.entity.npcs[&merc].name),
                    );
                } else {
                    self.merc_suspend(merc).await;
                    log!(
                        Mercenaries,
                        "Mercenary failed to join the group - Suspending {} for ({}).",
                        String::from_utf8_lossy(&self.entity.npcs[&merc].name),
                        owner_name
                    );
                }
                return true;
            }
        }
        if let Some(n) = self.entity.npcs.get_mut(&merc) {
            n.follow_id = owner;
        }
        true
    }

    /// `database.RefreshGroupFromDB(client)`: the group as the member list now is
    fn merc_refresh_group(&mut self, owner: u16, gid: u32) {
        let Some(g) = self.groups.get_group(gid).cloned() else {
            return;
        };
        if let Some(c) = self.cl(owner) {
            crate::groups::send_group_update_packet(c, &g);
        }
    }

    /// `Merc::Suspend` (zone/merc.cpp:5160 region): the merc goes away until it is unsuspended.
    pub async fn merc_suspend(&mut self, merc: u16) -> bool {
        let Some(owner) = self
            .merc_state(merc)
            .map(|m| m.owner)
            .filter(|o| self.entity.clients.contains_key(o))
        else {
            return false;
        };
        let suspend_s = self.rules.i("Mercs:SuspendIntervalS");
        let now = crate::unix_now();
        let stance = self.merc_state(merc).map_or(0, |m| m.stance);
        if let Some(m) = self
            .entity
            .npcs
            .get_mut(&merc)
            .and_then(|n| n.merc.as_deref_mut())
        {
            m.suspended = true;
        }
        let timer_now = crate::unix_now() as u32;
        let Some(c) = self.cl(owner) else {
            return false;
        };
        let slot = c.merc_slot as usize;
        c.merc_info[slot].is_suspended = true;
        c.merc_info[slot].suspended_time = (now + i64::from(suspend_s)) as u32;
        c.merc_info[slot].merc_timer_remaining = c.merc_timer.remaining();
        c.merc_info[slot].stance = stance;
        let suspended_time = c.merc_info[slot].suspended_time;
        self.merc_save(merc).await;
        if let Some(c) = self.cl(owner) {
            c.merc_timer.disable();
        }
        self.send_merc_suspend_response_packet(owner, suspended_time);
        self.send_merc_timer(owner, Some((merc, true)));
        self.merc_depop(merc).await;
        // the timer that refreshes the Unsuspend button
        if let Some(c) = self.cl(owner) {
            c.ptimers
                .start(PTIMER_MERC_SUSPEND, suspend_s.max(0) as u32, timer_now);
        }
        log!(Mercenaries, "Suspend Complete for {}.", self.name_of(owner));
        true
    }

    /// `Merc::Unsuspend(setMaxStats)` (zone/merc.cpp:5272)
    pub async fn merc_unsuspend(&mut self, merc: u16, set_max_stats: bool) -> bool {
        let Some(owner) = self
            .merc_state(merc)
            .map(|m| m.owner)
            .filter(|o| self.entity.clients.contains_key(o))
        else {
            return false;
        };
        let upkeep_ms = self.rules.i("Mercs:UpkeepIntervalMS");
        let (db_id, tid) = {
            let m = self.merc_state(merc).expect("merc");
            (m.merc_id, m.template_id)
        };
        if let Some(m) = self
            .entity
            .npcs
            .get_mut(&merc)
            .and_then(|n| n.merc.as_deref_mut())
        {
            m.suspended = false;
        }
        let now = crate::unix_now() as u32;
        if let Some(c) = self.cl(owner) {
            let slot = c.merc_slot as usize;
            c.merc_info[slot].mercid = db_id;
            c.merc_info[slot].is_suspended = false;
        }
        self.send_mercenary_unsuspend_packet(owner, 0);
        self.send_mercenary_unknown_packet(owner, 1);
        if let Some(c) = self.cl(owner) {
            let slot = c.merc_slot as usize;
            c.merc_info[slot].suspended_time = 0;
            // reset the upkeep timer
            c.merc_info[slot].merc_timer_remaining = upkeep_ms.max(0) as u32;
            c.merc_timer.start(upkeep_ms.max(0) as u32);
        }
        self.send_merc_timer(owner, Some((merc, false)));
        if let Some(c) = self.cl(owner)
            && !c.ptimers.expired(PTIMER_MERC_SUSPEND, false, now)
        {
            c.ptimers.clear(PTIMER_MERC_SUSPEND);
        }
        if self.merc_join_client_group(merc).await {
            if !self.merc_state(merc).is_some_and(|m| m.owner != 0) {
                return true; // it was suspended on the way
            }
            if set_max_stats && let Some(n) = self.entity.npcs.get_mut(&merc) {
                n.current_hp = n.max_hp;
                n.mana = n.max_mana;
                n.endurance = n.max_end;
            }
            if self.rules.b("Mercs:ChargeMercUpkeepCost") {
                let level = self.entity.npcs.get(&merc).map_or(0, |n| n.level);
                let cost = u64::from(
                    self.zone
                        .as_ref()
                        .map_or(0, |z| calc_cost(&z.merc, tid, level, 0)),
                ) * 100;
                let carried = self
                    .entity
                    .clients
                    .get(&owner)
                    .map_or(0, |c| c.get_carried_money());
                if cost > 0 && carried < cost {
                    self.send_merc_response_packets(owner, 1);
                    self.merc_suspend(merc).await;
                    return false;
                }
            }
            self.merc_save(merc).await;
        }
        true
    }

    /// `Client::SpawnMerc(merc, setMaxStats)` (zone/merc.cpp:5207)
    pub async fn client_spawn_merc(&mut self, id: u16, n: Npc, set_max_stats: bool) {
        let tid = n.merc.as_deref().map_or(0, |m| m.template_id);
        if !self.check_can_spawn_merc(id, tid) {
            // upstream suspends the merc it was given, which has no owner yet: nothing happens
            return;
        }
        let Some(merc) = self.merc_spawn(n, id) else {
            return;
        };
        if let Some(m) = self
            .entity
            .npcs
            .get_mut(&merc)
            .and_then(|n| n.merc.as_deref_mut())
        {
            m.suspended = false;
        }
        self.client_set_merc(id, Some(merc));
        self.merc_unsuspend(merc, set_max_stats).await;
        let stance = self
            .entity
            .clients
            .get(&id)
            .map_or(0, |c| c.merc_info[c.merc_slot as usize].stance);
        if let Some(m) = self
            .entity
            .npcs
            .get_mut(&merc)
            .and_then(|n| n.merc.as_deref_mut())
        {
            m.stance = stance;
        }
        log!(Mercenaries, "SpawnMerc Success for {}.", self.name_of(id));
    }

    /// `Client::TakeMoneyFromPP(copper, true)` for a mercenary's price: the coin is taken and saved.
    async fn merc_take_money(&mut self, id: u16, copper: u64) {
        if let Some(c) = self.cl(id)
            && c.take_money_from_pp(copper, true)
        {
            let (cid, pp) = (c.character_id, c.saved_pp());
            crate::writer::save_currency(&self.writer, cid, &pp).await;
        }
    }

    /// `Client::UpdateMercTimer` (zone/merc.cpp:4830): the upkeep, every `Mercs:UpkeepIntervalMS`.
    pub async fn update_merc_timer(&mut self, id: u16) {
        let Some(merc) = self.get_merc(id) else {
            return;
        };
        if self.merc_state(merc).is_none_or(|m| m.suspended) {
            return;
        }
        if !self.cl(id).is_some_and(|c| c.merc_timer.check()) {
            return;
        }
        let (tid, level) = {
            let c = &self.entity.clients[&id];
            (self.merc_state(merc).map_or(0, |m| m.template_id), c.level)
        };
        let upkeep = self
            .zone
            .as_ref()
            .map_or(0, |z| calc_cost(&z.merc, tid, level, 0));
        let charge_upkeep = self.rules.b("Mercs:ChargeMercUpkeepCost");
        if !self.client_check_can_retain_merc(id, upkeep) {
            self.merc_suspend(merc).await;
            return;
        }
        if charge_upkeep {
            self.merc_take_money(id, u64::from(upkeep) * 100).await;
        }
        // reset the upkeep timer
        let interval = self.rules.i("Mercs:UpkeepIntervalMS").max(0) as u32;
        if let Some(c) = self.cl(id) {
            let slot = c.merc_slot as usize;
            c.merc_info[slot].merc_timer_remaining = interval;
            c.merc_timer.start(interval);
            c.merc_timer.set_timer(interval);
        }
        self.send_merc_timer(id, Some((merc, false)));
        self.send_merc_response_packets(id, 12);
        let carried = self
            .entity
            .clients
            .get(&id)
            .map_or(0, |c| c.get_carried_money());
        if charge_upkeep && upkeep > 0 && carried < u64::from(upkeep) * 100 {
            self.send_merc_response_packets(id, 16);
        }
        log!(
            Mercenaries,
            "UpdateMercTimer Complete for {}.",
            self.name_of(id)
        );
    }

    /// `if (GetMerc()) { GetMerc()->Save(); GetMerc()->Depop(); }`: the owner is camping or gone
    pub async fn merc_save_and_depop(&mut self, id: u16) {
        if let Some(m) = self.get_merc(id) {
            self.merc_zone(m).await;
        }
    }

    /// `Client::CheckMercSuspendTimer` (zone/merc.cpp:5015)
    pub fn check_merc_suspend_timer(&mut self, id: u16) {
        let now = crate::unix_now() as u32;
        let Some(c) = self.cl(id) else { return };
        let slot = c.merc_slot as usize;
        if c.merc_info[slot].suspended_time == 0
            || !c.ptimers.expired(PTIMER_MERC_SUSPEND, false, now)
        {
            return;
        }
        c.merc_info[slot].suspended_time = 0;
        self.send_merc_response_packets(id, 0);
        self.send_merc_suspend_response_packet(id, 0);
        log!(
            Mercenaries,
            "CheckMercSuspendTimer Ready for {}.",
            self.name_of(id)
        );
    }

    /// `Client::CheckCanUnsuspendMerc` (zone/merc.cpp:4993)
    pub fn check_can_unsuspend_merc(&mut self, id: u16) -> bool {
        let Some(c) = self.entity.clients.get(&id) else {
            return false;
        };
        let tid = c.merc_info[c.merc_slot as usize].merc_template_id;
        if !self.check_can_spawn_merc(id, tid) {
            return false;
        }
        let now = crate::unix_now() as u32;
        let Some(c) = self.cl(id) else { return false };
        if !c.ptimers.expired(PTIMER_MERC_SUSPEND, false, now) {
            let left = c.ptimers.remaining(PTIMER_MERC_SUSPEND, now);
            self.send_merc_response_packets(id, 10);
            // TODO upstream: find this packet response and tell them properly
            if let Some(c) = self.cl(id) {
                c.message(
                    0,
                    &format!("You must wait {left} seconds before unsuspending your mercenary."),
                );
            }
            return false;
        }
        log!(
            Mercenaries,
            "CheckCanUnsuspendMerc True for {}.",
            self.name_of(id)
        );
        true
    }

    /// `Client::SuspendMercCommand` (zone/merc.cpp:5030): suspend the merc, or unsuspend it.
    pub async fn suspend_merc_command(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let slot = c.merc_slot as usize;
        let (tid, suspended) = (
            c.merc_info[slot].merc_template_id,
            c.merc_info[slot].is_suspended,
        );
        let name = self.name_of(id);
        if tid != 0 {
            if suspended {
                if !self.check_can_unsuspend_merc(id) {
                    log!(
                        Mercenaries,
                        "SuspendMercCommand Unable to Unsuspend Merc for {}.",
                        name
                    );
                    return;
                }
                // suspend any active merc before unsuspending this one
                if let Some(active) = self.get_merc(id) {
                    self.merc_suspend(active).await;
                    self.client_set_merc(id, None);
                }
                // (the slot's template id is 0 after SetMerc(nullptr): upstream's lookup then fails)
                let tid = self
                    .entity
                    .clients
                    .get(&id)
                    .map_or(0, |c| c.merc_info[c.merc_slot as usize].merc_template_id);
                let template = self
                    .zone
                    .as_ref()
                    .and_then(|z| z.merc.templates.get(&tid).cloned());
                let Some(template) = template else {
                    self.send_merc_response_packets(id, 3);
                    log!(
                        Mercenaries,
                        "SuspendMercCommand Invalid template for {}.",
                        name
                    );
                    return;
                };
                match self.merc_load_mercenary(id, template, 0, true).await {
                    Some(n) => {
                        self.client_spawn_merc(id, n, false).await;
                        log!(
                            Mercenaries,
                            "SuspendMercCommand Successful Unsuspend for {}.",
                            name
                        );
                    }
                    None => {
                        self.send_merc_response_packets(id, 3);
                        log!(
                            Mercenaries,
                            "SuspendMercCommand Failed to Spawn Merc for {}.",
                            name
                        );
                    }
                }
            } else {
                let current = self.get_merc(id);
                if !self.rules.b("Mercs:AllowMercSuspendInCombat")
                    && !self.check_can_spawn_merc(id, tid)
                {
                    return;
                }
                let has_id = self.entity.clients.get(&id).is_some_and(|c| c.merc_id != 0);
                if let Some(cur) = current.filter(|_| has_id) {
                    self.merc_suspend(cur).await;
                    log!(
                        Mercenaries,
                        "SuspendMercCommand Successful Suspend for {}.",
                        name
                    );
                } else {
                    // reset the merc's suspend state
                    let st = self
                        .entity
                        .clients
                        .get(&id)
                        .map_or(0, |c| c.merc_info[slot].suspended_time);
                    if let Some(c) = self.cl(id) {
                        c.merc_info[slot].is_suspended = true;
                        c.merc_timer.disable();
                    }
                    self.send_merc_suspend_response_packet(id, st);
                    self.send_merc_timer(id, None);
                    log!(
                        Mercenaries,
                        "SuspendMercCommand Failed to Get Merc to Suspend. Resetting Suspend State for {}.",
                        name
                    );
                }
            }
        } else {
            self.spawn_merc_on_zone(id).await;
            log!(
                Mercenaries,
                "SuspendMercCommand Request Failed to Load Merc for {}.  Trying SpawnMercOnZone.",
                name
            );
        }
    }

    /// `Client::SpawnMercOnZone` (zone/merc.cpp:5119): zone-in with the owner's mercs.
    pub async fn spawn_merc_on_zone(&mut self, id: u16) {
        if !self.rules.b("Mercs:AllowMercs") || self.get_merc(id).is_some() {
            return;
        }
        if !self.load_mercenary_info(id).await {
            log!(
                Mercenaries,
                "SpawnMercOnZone No merc info in database for {}.",
                self.name_of(id)
            );
            return;
        }
        let max_slots = (self.rules.i("Mercs:MaxMercSlots").max(0) as usize).min(MAXMERCS);
        let (mut active, mut first_owned) = (None, None);
        if let Some(c) = self.entity.clients.get(&id) {
            for (slot, i) in c.merc_info.iter().enumerate().take(max_slots) {
                if i.mercid != 0 {
                    first_owned.get_or_insert(slot);
                    if !i.is_suspended {
                        active = Some(slot);
                        break;
                    }
                }
            }
        }
        let name = self.name_of(id);
        if let Some(slot) = active {
            let tid = {
                let Some(c) = self.cl(id) else { return };
                c.merc_slot = slot as u8;
                c.merc_info[slot].suspended_time = 0;
                c.merc_info[slot].merc_template_id
            };
            let template = self
                .zone
                .as_ref()
                .and_then(|z| z.merc.templates.get(&tid).cloned());
            if let Some(t) = template
                && let Some(n) = self.merc_load_mercenary(id, t, 0, true).await
            {
                self.client_spawn_merc(id, n, false).await;
            }
            log!(
                Mercenaries,
                "SpawnMercOnZone Normal Merc (slot {}) for {}.",
                slot,
                name
            );
        } else if let Some(slot) = first_owned {
            let now = crate::unix_now();
            let ptnow = crate::unix_now() as u32;
            if let Some(c) = self.cl(id) {
                c.merc_slot = slot as u8;
                let diff = i64::from(c.merc_info[slot].suspended_time) - now;
                if diff > 0 && c.ptimers.remaining(PTIMER_MERC_SUSPEND, ptnow) == 0 {
                    c.ptimers.start(PTIMER_MERC_SUSPEND, diff as u32, ptnow);
                }
            }
            let merc = self.get_merc(id).map(|m| (m, false));
            self.send_merc_timer(id, merc);
            log!(
                Mercenaries,
                "SpawnMercOnZone Suspended Merc (slot {}) for {}.",
                slot,
                name
            );
        } else {
            log!(
                Mercenaries,
                "SpawnMercOnZone No valid merc slots found for {}.",
                name
            );
        }
        // the Manage tab shows every owned merc
        if self.number_of_mercenaries(id) > 0 {
            self.send_merc_personal_info(id);
        }
    }

    /// Handle_OP_MercenarySwitch after the rule check (zone/client_packet.cpp:10763)
    pub(crate) async fn merc_switch(&mut self, id: u16, ui_index: u32) {
        let max_slots = (self.rules.i("Mercs:MaxMercSlots").max(0) as usize).min(MAXMERCS);
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let active = c.merc_slot as usize;
        log!(
            Mercenaries,
            "Switch request to UI index {} received from {}.",
            ui_index,
            self.name_of(id)
        );
        // the UI index counts the active slot first, then the others in order
        let mut target = None;
        let mut pos = 0u32;
        if active < max_slots && c.merc_info[active].mercid != 0 {
            if pos == ui_index {
                target = Some(active);
            }
            pos += 1;
        }
        if target.is_none() {
            for slot in (0..max_slots).filter(|&s| s != active) {
                if c.merc_info[slot].mercid != 0 {
                    if pos == ui_index {
                        target = Some(slot);
                        break;
                    }
                    pos += 1;
                }
            }
        }
        let Some(target) = target else {
            log!(
                Mercenaries,
                "Switch request denied — UI index {} has no corresponding merc for {}.",
                ui_index,
                self.name_of(id)
            );
            self.send_merc_response_packets(id, 0);
            return;
        };
        if target == active {
            log!(
                Mercenaries,
                "Switch request ignored — already on slot {} for {}.",
                target,
                self.name_of(id)
            );
            return;
        }
        // suspend the active merc; the slot data stays
        if let Some(cur) = self.get_merc(id) {
            self.merc_suspend(cur).await;
            if let Some(m) = self
                .entity
                .npcs
                .get_mut(&cur)
                .and_then(|n| n.merc.as_deref_mut())
            {
                m.owner = 0;
            }
            if let Some(c) = self.cl(id) {
                c.merc_id = 0;
            }
        }
        // the cooldown is for rapid suspend/unsuspend of the same merc, not for switching
        let now = crate::unix_now() as u32;
        if let Some(c) = self.cl(id)
            && !c.ptimers.expired(PTIMER_MERC_SUSPEND, false, now)
        {
            c.ptimers.clear(PTIMER_MERC_SUSPEND);
        }
        if let Some(c) = self.cl(id) {
            c.merc_slot = target as u8;
        }
        log!(
            Mercenaries,
            "Switched active merc slot to {} (UI index {}) for {}.",
            target,
            ui_index,
            self.name_of(id)
        );
        self.suspend_merc_command(id).await;
    }

    /// The part of `Handle_OP_MercenaryHire` (zone/client_packet.cpp:10650) after the rule check.
    pub(crate) async fn merc_hire(&mut self, id: u16, template_id: u32, merchant_id: u32) {
        let Some(z) = self.zone.as_mut() else { return };
        // GetMercTemplate inserts: there is always a template
        let template = z.merc.get_or_insert(template_id).clone();
        let merchant = u16::try_from(merchant_id)
            .ok()
            .filter(|m| self.entity.npcs.contains_key(m));
        if !self.check_can_hire_merc(id, merchant, template_id) {
            return;
        }
        // suspend the active merc before hiring into a new slot
        if let Some(cur) = self.get_merc(id) {
            self.merc_suspend(cur).await;
            if let Some(m) = self
                .entity
                .npcs
                .get_mut(&cur)
                .and_then(|n| n.merc.as_deref_mut())
            {
                m.owner = 0;
            }
            if let Some(c) = self.cl(id) {
                c.merc_id = 0;
            }
        }
        let Some(slot) = self.first_free_merc_slot(id) else {
            self.send_merc_response_packets(id, 6);
            return;
        };
        let upkeep = self.rules.i("Mercs:UpkeepIntervalMS").max(0) as u32;
        if let Some(c) = self.cl(id) {
            c.merc_slot = slot as u8;
            c.merc_info[slot].merc_timer_remaining = upkeep;
        }
        let Some(n) = self
            .merc_load_mercenary(id, template.clone(), merchant_id, false)
            .await
        else {
            // the merc failed to spawn
            self.send_merc_merchant_response_packet(id, 3);
            return;
        };
        self.client_spawn_merc(id, n, true).await;
        let Some(merc) = self.get_merc(id) else {
            self.send_merc_merchant_response_packet(id, 3);
            return;
        };
        self.merc_save(merc).await;
        if self.rules.b("Mercs:ChargeMercPurchaseCost") {
            let level = self.entity.clients.get(&id).map_or(0, |c| c.level);
            let cost = u64::from(self.zone.as_ref().map_or(0, |z| {
                calc_cost(&z.merc, template.merc_template_id, level, 0)
            })) * 100;
            self.merc_take_money(id, cost).await;
        }
        // approved hire request
        self.send_merc_merchant_response_packet(id, 0);
        // update the client's Manage tab with the newly hired merc info
        self.send_merc_personal_info(id);
        self.send_merc_timer(id, Some((merc, false)));
    }
}

/// `MercStanceInfo`'s `Stance::Balanced` (common/emu_constants.h)
const STANCE_BALANCED: u32 = 2;

/// A slot of `m_mercinfo` from a `mercs` row (zone/zonedb.cpp:2190-2217)
fn merc_info_from_row(e: &Mercs, state: i32) -> MercInfo {
    MercInfo {
        mercid: e.MercID,
        slot: e.Slot,
        merc_name: e.Name.chars().take(63).collect(),
        merc_template_id: e.TemplateID,
        suspended_time: e.SuspendedTime,
        is_suspended: e.IsSuspended != 0,
        merc_timer_remaining: e.TimerRemaining,
        gender: e.Gender,
        merc_size: e.MercSize,
        state,
        stance: u32::from(e.StanceID),
        hp: e.HP as i32,
        mana: e.Mana as i32,
        endurance: e.Endurance as i32,
        face: e.Face as u8,
        luclin_hair_style: e.LuclinHairStyle,
        luclin_hair_color: e.LuclinHairColor,
        luclin_eye_color: e.LuclinEyeColor,
        luclin_eye_color2: e.LuclinEyeColor2,
        luclin_beard_color: e.LuclinBeardColor,
        luclin_beard: e.LuclinBeard,
        drakkin_heritage: e.DrakkinHeritage,
        drakkin_tattoo: e.DrakkinTattoo,
        drakkin_details: e.DrakkinDetails,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::itest;
    use eq_rof2::ops::*;

    fn server() -> Server {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![itest::test_zone_row()]);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s
    }

    fn client(s: &mut Server) -> u16 {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = b"Owner".to_vec();
        c.level = 20;
        s.entity.add_client(c)
    }

    fn liaison(s: &mut Server) -> u16 {
        let t = NpcType {
            class_: CLASS_MERCENARY_LIAISON,
            ..Default::default()
        };
        let mut n = Npc::new(Arc::new(t), 0, [0.0; 4], None);
        let id = s.entity.get_free_id();
        n.id = id;
        s.entity.npcs.insert(id, n.into());
        id
    }

    fn hire_packet(template: u32, merchant: u16) -> Vec<u8> {
        let mut d = Vec::new();
        for v in [template, u32::from(merchant), 0, 0] {
            d.extend_from_slice(&v.to_le_bytes());
        }
        d
    }

    /// `Merc::ScaleStats` (zone/merc.cpp:4510): a stat that is not 0 is multiplied by the rate (truncated),
    /// health and mana scale, a rate of 0 or less changes nothing.
    #[test]
    fn stats_scale_by_the_rate() {
        let mut t = NpcType {
            max_hp: 1000,
            current_hp: 10,
            ..Default::default()
        };
        t.combat.mana = 200;
        t.combat.ac = 99;
        t.combat.strength = 0;
        t.combat.resists = [25, 0, 0, 0, 0, 0, 7];
        t.combat.max_damage = 50;
        scale_merc_type(&mut t, 150);
        assert_eq!((t.max_hp, t.current_hp, t.combat.mana), (1500, 1500, 300));
        assert_eq!((t.combat.ac, t.combat.strength), (148, 0));
        assert_eq!(t.combat.resists, [37, 0, 0, 0, 0, 0, 7]);
        assert_eq!(t.combat.max_damage, 75);
        let before = t.max_hp;
        scale_merc_type(&mut t, 0);
        assert_eq!(t.max_hp, before);
    }

    /// Handle_OP_MercenaryHire (zone/client_packet.cpp:10650): with `Mercs:AllowMercs` off the client's
    /// target and its target are cleared and nothing else is sent.
    #[tokio::test]
    async fn hire_with_the_rule_off_only_clears_the_target() {
        let mut s = server();
        let c = client(&mut s);
        let m = liaison(&mut s);
        s.handle_mercenary_hire(c, &hire_packet(1, m)).await;
        let ops: Vec<_> = s.cl(c).unwrap().outbox.iter().map(|o| o.0).collect();
        assert_eq!(ops, [OP_TargetHoTT, OP_TargetCommand]);
    }

    /// Handle_OP_MercenaryHire with the rule on and a template the zone does not have: GetMercTemplate
    /// inserts it (zeroed), CheckCanHireMerc passes, no merc can be loaded for npc type 0, so the client is
    /// told the merc failed to spawn (response 3, zone/client_packet.cpp:10733).
    #[tokio::test]
    async fn hire_of_an_unknown_template_fails_to_spawn() {
        let mut s = server();
        s.rules.set("Mercs:AllowMercs", "true");
        let c = client(&mut s);
        let m = liaison(&mut s);
        s.handle_mercenary_hire(c, &hire_packet(77, m)).await;
        let out = &s.cl(c).unwrap().outbox;
        let last = out.last().unwrap();
        assert_eq!(
            (last.0, last.1.clone()),
            (OP_MercenaryHire, 3i32.to_le_bytes().to_vec())
        );
        assert!(s.zone.as_ref().unwrap().merc.templates.contains_key(&77));
        // no merc exists, and the slot is not taken
        assert!(s.entity.npcs.values().all(|n| n.merc.is_none()));
        assert_eq!(s.number_of_mercenaries(c), 0);
    }

    /// A hired merc of `owner` (entity id) standing in the zone, in a group with it.
    async fn owner_with_merc(s: &mut Server) -> (u16, u16) {
        let owner = client(s);
        let t = NpcType {
            name: "Soldier".into(),
            ..Default::default()
        };
        let mut n = Npc::new(Arc::new(t), 0, [0.0; 4], None);
        n.name = b"Soldier".to_vec();
        n.merc = Some(Box::new(MercState {
            merc_id: 5,
            template_id: 1,
            owner,
            owner_character_id: 9,
            ..Default::default()
        }));
        let m = s.entity.get_free_id();
        n.id = m;
        s.entity.npcs.insert(m, n.into());
        s.cl(owner).unwrap().merc_id = m;
        let mut g = Group::new(5, "Owner".into());
        g.add_member("Owner".into(), 9, false);
        g.add_member("Soldier".into(), 9, true);
        s.groups.groups.insert(5, g);
        (owner, m)
    }

    /// `Client::OnDisconnect(true)` (client_process.cpp:697-700) saves and depops the merc: a GM's camp, a kick, an error.
    /// Before, it stayed in the zone.
    #[tokio::test]
    async fn a_hard_disconnect_takes_the_merc_with_it() {
        let mut s = server();
        let (owner, _) = owner_with_merc(&mut s).await;
        s.on_disconnect(owner, false).await;
        assert!(s.get_merc(owner).is_some(), "a zone change handles its own");
        s.on_disconnect(owner, true).await;
        assert!(s.get_merc(owner).is_none());
    }

    /// The mercenary goes with its owner: it is saved and depopped when world says yes to the zone request
    /// (zone/worldserver.cpp:426), not when it says no; and it does not outlive its owner's client
    /// (zone/client.cpp:729). Before, it stayed standing in the zone its owner had left.
    #[tokio::test]
    async fn the_merc_leaves_the_zone_with_its_owner() {
        let gone = |s: &Server, m: u16| s.entity.npcs.get(&m).is_none_or(|n| n.p_depop);
        for yes in [true, false] {
            let mut s = server();
            let (owner, merc) = owner_with_merc(&mut s).await;
            let mut reply: crate::structs::emu::ZoneToZone_Struct = crate::pod::zeroed();
            crate::pod::strn0cpy(&mut reply.name, &s.cl(owner).unwrap().name.clone());
            reply.response = i8::from(yes);
            reply.requested_zone_id = 1;
            s.cl(owner).unwrap().zone_request =
                crate::client::ZoneRequest::Asked(std::time::Instant::now());
            s.zone_to_zone_reply(&reply).await;
            assert_eq!(gone(&s, merc), yes, "world said {yes}");
        }
        let mut s = server();
        let (owner, merc) = owner_with_merc(&mut s).await;
        s.client_destroy(owner).await;
        assert!(gone(&s, merc));
    }

    /// A GM whose stream is lost leaves at once: the merc is saved first (client_process.cpp:587-591).
    #[tokio::test]
    async fn a_linkdead_gms_merc_is_saved() {
        let mut s = server();
        let (owner, merc) = owner_with_merc(&mut s).await;
        let c = s.cl(owner).unwrap();
        c.admin = 255;
        c.client_state = crate::client::ClientState::Connected;
        assert!(!s.client_process(owner).await);
        // the database is dead, so the save says it failed
        let said = s
            .cl(owner)
            .unwrap()
            .outbox
            .iter()
            .any(|(_, d)| String::from_utf8_lossy(d).contains("Unable to save mercenary"));
        assert!(said);
        assert!(s.entity.npcs.get(&merc).is_none_or(|n| n.p_depop));
    }

    /// `Client::UpdateMercTimer` (zone/merc.cpp:4830): the upkeep is taken with `TakeMoneyFromPP`, which saves
    /// the currency. Before, the coin was taken in memory only, and a crash gave it back.
    #[tokio::test]
    async fn the_upkeep_of_a_merc_is_saved() {
        let mut s = server();
        s.rules.set("Mercs:ChargeMercUpkeepCost", "true");
        let (owner, _) = owner_with_merc(&mut s).await;
        let c = s.cl(owner).unwrap();
        c.character_id = 9;
        c.merc_timer.trigger();
        s.update_merc_timer(owner).await;
        assert_eq!(s.writer.submitted(9), 1);
    }

    /// Every way a client leaves takes its merc along: a death suspends it (`Client::Death`), a zone change
    /// saves and depops it (worldserver.cpp:426), so does a hard disconnect (`Client::OnDisconnect`), and
    /// `~Client` depops it (client.cpp:729-731). Before, only the camp and the linkdead timer did: the merc
    /// stayed standing in the zone with nobody's id for an owner.
    #[tokio::test]
    async fn every_way_a_client_leaves_takes_its_merc() {
        for exit in ["destroy", "disconnect", "zone change", "death"] {
            let mut s = server();
            s.rules.set("Mercs:AllowMercs", "true");
            s.rules.set("Character:LeaveNakedCorpses", "true");
            let (owner, merc) = owner_with_merc(&mut s).await;
            let c = s.cl(owner).unwrap();
            c.character_id = 9;
            c.current_hp = 1;
            match exit {
                "destroy" => s.client_destroy(owner).await,
                "disconnect" => s.on_disconnect(owner, true).await,
                "zone change" => {
                    let mut z: crate::structs::emu::ZoneToZone_Struct = crate::pod::zeroed();
                    crate::pod::strn0cpy(&mut z.name, b"Owner");
                    z.response = 1;
                    s.cl(owner).unwrap().zone_request =
                        crate::client::ZoneRequest::Asked(std::time::Instant::now());
                    s.zone_to_zone_reply(&z).await;
                }
                _ => {
                    let hit = eq_formulas::combat::DamageHitInfo {
                        damage_done: 5000,
                        ..Default::default()
                    };
                    s.client_melee_death(owner, 0, &hit, None, None).await;
                    let state = s.entity.npcs.get(&merc).and_then(|n| n.merc.as_deref());
                    assert!(state.is_none_or(|m| m.suspended), "{exit}: suspended");
                }
            }
            assert!(
                s.entity.npcs.get(&merc).is_none_or(|n| n.p_depop),
                "{exit}: the merc is gone"
            );
        }
    }

    /// `Handle_OP_GroupDisband` (client_packet.cpp:7306-7330): a group of two that is disbanded suspends the
    /// mercenary; a larger one disbanded by its leader without a target starts again with it.
    #[tokio::test]
    async fn a_disband_suspends_or_regroups_the_mercenary() {
        let d = [0u8; std::mem::size_of::<eq_rof2::structs::emu::GroupGeneric_Struct>()];
        let mut s = server();
        let (owner, merc) = owner_with_merc(&mut s).await;
        s.handle_group_disband(owner, &d).await;
        assert!(
            s.entity
                .npcs
                .get(&merc)
                .is_none_or(|n| n.merc.as_ref().unwrap().suspended)
        );

        let mut s = server();
        let (owner, _) = owner_with_merc(&mut s).await;
        s.groups
            .get_group_mut(5)
            .unwrap()
            .add_member("Friend".into(), 3, false);
        s.handle_group_disband(owner, &d).await;
        let g = s.groups.get_group_by_client_name("Owner").expect("a group");
        assert!(g.has_member("Soldier") && !g.has_member("Friend"));
    }

    /// `Client::MercOnlyOrNoGroup` (zone/merc.cpp:5255): no group, or the client's own merc and nobody else.
    #[tokio::test]
    async fn a_client_with_only_its_merc_has_no_group() {
        let mut s = server();
        let (owner, _) = owner_with_merc(&mut s).await;
        assert!(s.merc_only_or_no_group(owner));
        s.groups
            .get_group_mut(5)
            .unwrap()
            .add_member("Friend".into(), 3, false);
        assert!(!s.merc_only_or_no_group(owner));
        let lone = {
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.name = b"Lone".to_vec();
            s.entity.add_client(c)
        };
        assert!(s.merc_only_or_no_group(lone));
    }

    /// `Client::GroupFollow` (zone/client.cpp:5183-5216): a client with a merc joins another's group; the merc
    /// leaves the old group first and joins the new one.
    #[tokio::test]
    async fn the_merc_follows_its_owner_into_another_group() {
        let mut s = server();
        s.rules.set("Mercs:AllowMercs", "true");
        let (owner, merc) = owner_with_merc(&mut s).await;
        let inviter = {
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.name = b"Inviter".to_vec();
            c.character_id = 77;
            s.entity.add_client(c)
        };
        s.cl(owner).unwrap().pending_group_invite = Some("Inviter".into());
        let mut gg: eq_rof2::structs::emu::GroupGeneric_Struct = crate::pod::zeroed();
        crate::pod::strcpy(&mut gg.name1, b"Inviter");
        crate::pod::strcpy(&mut gg.name2, b"Owner");
        s.handle_group_follow(owner, crate::pod::bytes(&gg)).await;
        let g = s
            .groups
            .get_group_by_client_name("Inviter")
            .expect("a group");
        let names: Vec<_> = g.members.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["Inviter", "Owner", "Soldier"]);
        assert!(
            s.groups
                .get_group(5)
                .is_none_or(|g| g.count() > 2 || g.id != 5)
        );
        assert_eq!(s.entity.npcs[&merc].follow_id, owner);
        let _ = inviter;
    }

    /// `Client::GroupFollow` (zone/client.cpp:5062): a client that follows an inviter in a raid has its merc
    /// suspended ("maybe a rule could be added for this").
    #[tokio::test]
    async fn the_merc_is_suspended_when_its_owner_joins_a_raid() {
        let mut s = server();
        s.rules.set("Mercs:AllowMercs", "true");
        let (owner, merc) = owner_with_merc(&mut s).await;
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = b"Inviter".to_vec();
        s.entity.add_client(c);
        let mut r = crate::raids::Raid::new(3, "Inviter");
        r.members.push(crate::raids::RaidMember {
            name: "Inviter".into(),
            ..Default::default()
        });
        s.raids.raids.insert(3, r);
        s.cl(owner).unwrap().pending_group_invite = Some("Inviter".into());
        let mut gg: eq_rof2::structs::emu::GroupGeneric_Struct = crate::pod::zeroed();
        crate::pod::strcpy(&mut gg.name1, b"Inviter");
        crate::pod::strcpy(&mut gg.name2, b"Owner");
        s.handle_group_follow(owner, crate::pod::bytes(&gg)).await;
        assert!(s.entity.npcs[&merc].p_depop, "the merc is gone");
        assert!(s.entity.npcs[&merc].merc.as_deref().unwrap().suspended);
        assert!(s.get_merc(owner).is_none());
    }

    #[tokio::test]
    async fn a_failed_merc_buff_save_keeps_the_stored_buffs() {
        use eq_db_repos::tables::merc_buffs::MercBuffs;
        use mysql_async::prelude::Queryable;
        if crate::itest::db_pool().await.is_none() {
            return;
        }
        crate::itest::with_scratch(&[("merc_buffs", "")], |db| async move {
            let row = |spell| MercBuffs {
                MercId: 7,
                SpellId: spell,
                ..Default::default()
            };
            assert!(super::replace_merc_buffs(&db, 7, &[row(5)]).await);
            let t = db.t("merc_buffs");
            let mut c = db.conn().await.unwrap();
            c.query_drop(format!(
                "ALTER TABLE {t} ADD CONSTRAINT zz_merc CHECK (SpellId <> 100)"
            ))
            .await
            .unwrap();
            assert!(!super::replace_merc_buffs(&db, 7, &[row(100)]).await);
            let left: Vec<u32> = c.query(format!("SELECT SpellId FROM {t}")).await.unwrap();
            assert_eq!(left, [5]);
        })
        .await;
    }
}
