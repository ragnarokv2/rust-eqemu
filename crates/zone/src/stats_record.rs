//! `Client::RecordStats` (client_packet.cpp:16868): a snapshot of the character's stats without what the buffs add,
//! written to `character_stats_record` (one row per character: updated when the row exists, inserted otherwise).
//! Upstream runs it twice and gates it with no rule: at the end of `Client::CompleteConnect` (the zone-in is
//! finished) and in `Client::OnDisconnect` (before `Disconnect()`). Every column is the client's getter minus the
//! spell bonus of the same name (`GetSTR() - GetSpellBonuses().STR`), so the row shows the character as its items,
//! AA and base values make it.

use eq_db_repos::tables::character_stats_record::CharacterStatsRecord;
use eq_formulas::stats::ResistKind;

use crate::Server;
use crate::client::Client;
use crate::combat::client_mob;
use crate::combat_data::CombatData;
use crate::db::{Db, R, ok};
use crate::rules::Rules;

/// `EQ::skills::HIGHEST_SKILL` (Skill2HPiercing)
const HIGHEST_SKILL: usize = 77;
const SKILL_OFFENSE: usize = 33;
const SKILL_HAND_TO_HAND: usize = 28;
const SKILL_FISHING: usize = 55;
const SKILL_TINKERING: usize = 57;
const SKILL_ALCHEMY: usize = 59;
const SKILL_BAKING: usize = 60;
const SKILL_TAILORING: usize = 61;
const SKILL_BLACKSMITHING: usize = 63;
const SKILL_FLETCHING: usize = 64;
const SKILL_BREWING: usize = 65;
const SKILL_ALCOHOL_TOLERANCE: usize = 66;
const SKILL_JEWELRY_MAKING: usize = 68;
const SKILL_POTTERY: usize = 69;

/// `Client::GetPrimarySkillValue`: the skill of the weapon in the primary slot (hand to hand without one),
/// 0 for the unknown skill of a type that has none.
pub(crate) fn primary_skill_value(c: &Client) -> u32 {
    use eq_formulas::mob::skill as sk;
    let skill = match c
        .items
        .inv
        .get(crate::inventory_profile::invslot::slotPrimary)
    {
        None => SKILL_HAND_TO_HAND,
        Some(inst) => match inst.item.ItemType {
            0 => sk::ONE_HAND_SLASHING,
            1 => sk::TWO_HAND_SLASHING,
            2 => sk::ONE_HAND_PIERCING,
            3 => sk::ONE_HAND_BLUNT,
            4 => sk::TWO_HAND_BLUNT,
            // a RoF2 client has the two handed piercing skill
            35 => sk::TWO_HAND_PIERCING,
            _ => SKILL_HAND_TO_HAND,
        },
    };
    {
        let skills = c.pp.skills;
        skills.get(skill).copied().unwrap_or(0)
    }
}

/// `Client::GetATKRating`: offense, strength over 66 and the primary weapon's skill, at least 10
pub(crate) fn atk_rating(c: &Client) -> u32 {
    let skills = c.pp.skills;
    let offense = skills.get(SKILL_OFFENSE).copied().unwrap_or(0);
    let rating = (f64::from(offense) * 1.345
        + (f64::from(c.vitals.stats[0]) - 66.0) * 0.9
        + f64::from(primary_skill_value(c)) * 2.69)
        .max(0.0) as u32;
    rating.max(10)
}

/// The row `Client::RecordStats` fills (without `character_id`, `created_at` and `updated_at`).
pub(crate) fn stats_record(c: &Client, data: &CombatData, rules: &Rules) -> CharacterStatsRecord {
    let m = client_mob(c, data, rules);
    let f = rules.f();
    let r = &rules.formula;
    let sp = &c.mob.buffs.stats;
    let ib = &c.vitals.item;
    let skills = c.pp.skills;
    let skill = |i: usize| skills.get(i).copied().unwrap_or(0) as i32;
    let st = c.vitals.stats;
    let display_ac = 1000 * (f.ac_sum(&m, r, true) + f.compute_defense(&m, r)) / 847;
    // Client::GetTotalATK
    let mut atk = (f64::from(ib.atk) * 1.342
        + f64::from(skill(SKILL_OFFENSE)) * 1.345
        + (f64::from(st[0]) - 66.0) * 0.9
        + f64::from(primary_skill_value(c)) * 2.69) as u32;
    atk = atk.wrapping_add((m.aabonuses.atk + c.lead_bonus.offense) as u32);
    if atk < 10 {
        atk = 10;
    }
    atk = atk.wrapping_add(sp.atk as u32);
    let resist = |k: ResistKind| f.calc_resist(&m, k);
    CharacterStatsRecord {
        status: i32::from(c.admin),
        name: String::from_utf8_lossy(&crate::chat::clean_mob_name(&c.name)).into_owned(),
        aa_points: (c.pp.aapoints + c.pp.aapoints_spent) as i32,
        level: i32::from(c.level),
        class_: i32::from(c.class_),
        race: c.pp.race as i32,
        hp: c.max_hp - sp.flat_max_hp_change,
        mana: c.max_mana - sp.mana,
        endurance: c.max_end - sp.endurance,
        ac: display_ac - sp.ac,
        strength: st[0] - sp.str,
        stamina: st[1] - sp.sta,
        dexterity: st[2] - sp.dex,
        agility: st[3] - sp.agi,
        intelligence: st[4] - sp.int,
        wisdom: st[5] - sp.wis,
        charisma: st[6] - sp.cha,
        magic_resist: resist(ResistKind::Magic) - sp.mr,
        fire_resist: resist(ResistKind::Fire) - sp.fr,
        cold_resist: resist(ResistKind::Cold) - sp.cr,
        poison_resist: resist(ResistKind::Poison) - sp.pr,
        disease_resist: resist(ResistKind::Disease) - sp.dr,
        corruption_resist: resist(ResistKind::Corruption) - sp.corrup,
        // no spell effect fills spellbonuses.Heroic* upstream (bonuses.cpp sets them from items only), so the
        // spell side below is always 0 and the column is the item part
        heroic_strength: ib.heroic[0] - sp.more.heroic_str,
        heroic_stamina: ib.heroic[1] - sp.more.heroic_sta,
        heroic_dexterity: ib.heroic[2] - sp.heroic_dex,
        heroic_agility: ib.heroic[3] - sp.heroic_agi,
        heroic_intelligence: ib.heroic[4] - sp.more.heroic_int,
        heroic_wisdom: ib.heroic[5] - sp.more.heroic_wis,
        heroic_charisma: ib.heroic[6] - sp.heroic_cha,
        heroic_magic_resist: ib.heroic_resist[0] - sp.more.heroic_mr,
        heroic_fire_resist: ib.heroic_resist[1] - sp.more.heroic_fr,
        heroic_cold_resist: ib.heroic_resist[2] - sp.more.heroic_cr,
        heroic_poison_resist: ib.heroic_resist[3] - sp.more.heroic_pr,
        heroic_disease_resist: ib.heroic_resist[4] - sp.more.heroic_dr,
        heroic_corruption_resist: ib.heroic_resist[5] - sp.more.heroic_corrup,
        haste: f.haste(&m, r, None),
        accuracy: ib.hit_chance - sp.accuracy.get(HIGHEST_SKILL + 1).copied().unwrap_or(0),
        attack: atk as i32,
        avoidance: ib.avoid_melee_chance - sp.avoid_melee_chance,
        clairvoyance: ib.clairvoyance - sp.clairvoyance,
        combat_effects: ib.proc_chance - sp.more.proc_chance,
        damage_shield_mitigation: ib.ds_mitigation - sp.more.ds_mitigation,
        damage_shield: ib.damage_shield - sp.more.damage_shield,
        dot_shielding: ib.dot_shielding - sp.more.do_t_shielding,
        // Mob::GetHPRegen / GetManaRegen return the `hp_regen` / `mana_regen` members, which only bots, mercs and
        // NPCs fill (a client's stay at the constructor's 0), and Mob::GetEnduranceRegen is "not implemented" (0):
        // the record holds minus the spell bonus
        hp_regen: (-sp.hp_regen) as i32,
        mana_regen: (-sp.more.mana_regen) as i32,
        endurance_regen: (-sp.endurance_regen) as i32,
        shielding: ib.melee_mitigation - sp.more.melee_mitigation,
        spell_damage: ib.spell_dmg - sp.more.spell_dmg,
        heal_amount: ib.heal_amt - sp.more.heal_amt,
        spell_shielding: ib.spell_shield - sp.more.spell_shield,
        strikethrough: ib.strike_through - sp.strike_through,
        stun_resist: ib.stun_resist - sp.more.stun_resist,
        backstab: 0,
        wind: ib.bard[4],
        brass: ib.bard[1],
        string: ib.bard[2],
        percussion: ib.bard[3],
        singing: ib.bard[0],
        baking: skill(SKILL_BAKING),
        alchemy: skill(SKILL_ALCHEMY),
        jewelry: skill(SKILL_JEWELRY_MAKING),
        tailoring: skill(SKILL_TAILORING),
        blacksmithing: skill(SKILL_BLACKSMITHING),
        fletching: skill(SKILL_FLETCHING),
        brewing: skill(SKILL_BREWING),
        fishing: skill(SKILL_FISHING),
        pottery: skill(SKILL_POTTERY),
        alcohol: skill(SKILL_ALCOHOL_TOLERANCE),
        tinkering: skill(SKILL_TINKERING),
        ..CharacterStatsRecord::default()
    }
}

impl Db {
    /// The write of `Client::RecordStats`: `FindOne`, then `UpdateOne` of the row that exists or `InsertOne` of
    /// a new one (`created_at` now). The row's `updated_at` is now either way.
    pub async fn record_stats(&self, character_id: u32, row: CharacterStatsRecord) {
        ok(self.record_stats_r(character_id, row).await, "RecordStats");
    }

    async fn record_stats_r(&self, character_id: u32, mut row: CharacterStatsRecord) -> R<()> {
        async {
            let mut c = self.conn().await?;
            let repo = self.repo::<CharacterStatsRecord>();
            let old = repo.find_one(&mut c, character_id as i32).await?;
            row.updated_at = eq_db_repos::now();
            if old.character_id > 0 {
                row.character_id = old.character_id;
                row.created_at = old.created_at;
                repo.update_one(&mut c, &row).await?;
            } else {
                row.character_id = character_id as i32;
                row.created_at = eq_db_repos::now();
                repo.insert_one(&mut c, row).await?;
            }
            Ok(())
        }
        .await
    }
}

impl Server {
    /// `Client::RecordStats`
    pub(crate) async fn record_stats(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let cid = c.character_id;
        if cid == 0 {
            return;
        }
        let row = stats_record(c, &self.combat_data, &self.rules);
        self.writer
            .submit(cid, move |db| {
                let row = row.clone();
                async move { db.record_stats(cid, row).await }
            })
            .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use mysql_async::prelude::Queryable;

    /// `Client::GetATKRating`: offense * 1.345 + (STR - 66) * 0.9 + the hand to hand skill * 2.69 unarmed,
    /// never under 10.
    #[test]
    fn atk_rating_from_offense_strength_and_the_weapon_skill() {
        let rules = crate::rules::Rules::default();
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &rules);
        c.vitals.stats[0] = 100;
        c.pp.skills[SKILL_OFFENSE] = 100;
        c.pp.skills[SKILL_HAND_TO_HAND] = 50;
        // 134.5 + 30.6 + 134.5 = 299.6
        assert_eq!(atk_rating(&c), 299);
        c.vitals.stats[0] = 10;
        c.pp.skills[SKILL_OFFENSE] = 0;
        c.pp.skills[SKILL_HAND_TO_HAND] = 0;
        assert_eq!(atk_rating(&c), 10);
    }

    fn fixture() -> (Server, u16) {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = b"Rec_Ord".to_vec();
        c.character_id = 7;
        c.admin = 80;
        c.level = 30;
        c.class_ = 1;
        c.pp.race = 1;
        c.pp.aapoints = 5;
        c.pp.aapoints_spent = 3;
        c.pp.skills[SKILL_BAKING] = 12;
        c.pp.skills[SKILL_ALCOHOL_TOLERANCE] = 40;
        let id = s.entity.add_client(c);
        s.entity
            .clients
            .get_mut(&id)
            .unwrap()
            .calc_bonuses(&s.combat_data, &s.rules);
        (s, id)
    }

    /// The row holds the identity columns and the crafting skills, and the stat columns are the getter minus
    /// the spell bonus: a buff of +20 STR and +100 mana changes the live stat, not the record.
    #[tokio::test(flavor = "current_thread")]
    async fn the_record_leaves_the_buff_bonuses_out() {
        let (mut s, id) = fixture();
        let before = stats_record(&s.entity.clients[&id], &s.combat_data, &s.rules);
        assert_eq!(
            (
                before.name.as_str(),
                before.status,
                before.level,
                before.class_,
                before.race
            ),
            ("Rec Ord", 80, 30, 1, 1)
        );
        assert_eq!(before.aa_points, 8);
        assert_eq!(
            (before.baking, before.alcohol, before.blacksmithing),
            (12, 40, 0)
        );
        assert_eq!(before.backstab, 0);
        // a buff: the stat grows, and so does what the record subtracts
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.mob.buffs.stats.str = 20;
        c.mob.buffs.stats.mana = 100;
        c.vitals.stats[0] += 20;
        c.max_mana += 100;
        c.mob.buffs.stats.hp_regen = 5;
        c.mob.buffs.stats.more.mana_regen = 3;
        c.mob.buffs.stats.endurance_regen = 2;
        c.vitals.item.heroic[0] = 7;
        let after = stats_record(&s.entity.clients[&id], &s.combat_data, &s.rules);
        assert_eq!(after.strength, before.strength);
        assert_eq!(after.mana, before.mana);
        // the regen members of a client are 0 upstream: the record holds minus the spell bonus
        assert_eq!(
            (after.hp_regen, after.mana_regen, after.endurance_regen),
            (-5, -3, -2)
        );
        // heroic stats are the items' (no spell effect makes any)
        assert_eq!(after.heroic_strength, 7);
    }

    /// The write: the first call inserts (created_at and updated_at set), the next one updates the same row and
    /// keeps created_at.
    #[tokio::test(flavor = "current_thread")]
    async fn the_record_is_inserted_then_updated() {
        let tables = [("character_stats_record", "")];
        crate::itest::with_scratch(&tables, |db| async move {
            let mut c = db.conn().await.unwrap();
            let t = db.t("character_stats_record");
            // database update 2025_08_13_character_stats_record_heal_amount (a database that did not run it has no
            // such column: RecordStats fails there, as the C++ does)
            c.query_drop(format!(
                "ALTER TABLE {t} ADD COLUMN IF NOT EXISTS `heal_amount` int(11) NULL DEFAULT 0 AFTER `spell_damage`"
            ))
            .await
            .unwrap();
            let (s, id) = fixture();
            let mut row = stats_record(&s.entity.clients[&id], &s.combat_data, &s.rules);
            db.record_stats_r(7, row.clone()).await.unwrap();
            let first: Vec<(u32, String, i32, i64, i64)> = c
                .query(format!(
                    "SELECT character_id, name, level, UNIX_TIMESTAMP(created_at), UNIX_TIMESTAMP(updated_at) FROM {t}"
                ))
                .await
                .unwrap();
            assert_eq!(first.len(), 1);
            assert_eq!((first[0].0, first[0].1.as_str(), first[0].2), (7, "Rec Ord", 30));
            assert!(first[0].3 > 0 && first[0].4 > 0);
            row.level = 31;
            row.strength += 1;
            db.record_stats_r(7, row.clone()).await.unwrap();
            let second: Vec<(u32, i32, i32, i64)> = c
                .query(format!(
                    "SELECT character_id, level, strength, UNIX_TIMESTAMP(created_at) FROM {t}"
                ))
                .await
                .unwrap();
            assert_eq!(second.len(), 1, "one row per character");
            assert_eq!((second[0].0, second[0].1, second[0].2), (7, 31, row.strength));
            assert_eq!(second[0].3, first[0].3, "created_at stays");
        })
        .await;
    }
}
