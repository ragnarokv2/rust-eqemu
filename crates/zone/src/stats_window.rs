//! `Mob::SendStatsWindow` and the player form of `Mob::ShowStats` (zone/mob.cpp): the report of a client's stats, as
//! a popup window (`Character:UseNewStatsWindow`, the stats button's `POPUPID_UPDATE_SHOWSTATSWINDOW`) or, with the
//! rule off or a text of 4096 characters or more, as chat lines; then the lines every ShowStats ends with.
//! Also `Client::LevelRegen` (`Character:BaseHPRegenBonusRaces`), which the window shows as the base health regen.
//!
//! A client's texture and helmet texture are 0xFF (this port keeps no illusion textures for a client). A bot's window reads
//! its `BotState::calc` and its npc item bonuses (`View` holds what either gives).

use crate::Server;
use crate::bonuses::ItemBonuses;
use crate::client::{Client, ClientState};
use crate::combat::client_mob;
use crate::gmcmd::commify;
use crate::inventory_profile::invslot;
use eq_formulas::StatBonuses;
use eq_formulas::mob::{Mob, skill as sk};

/// `POPUPID_UPDATE_SHOWSTATSWINDOW`
pub(crate) const POPUPID_UPDATE_SHOWSTATSWINDOW: u32 = 1_000_000;

fn cell(s: &str) -> String {
    if s.is_empty() {
        "<td></td>".to_string()
    } else {
        format!("<td>{s}</td>")
    }
}

fn row(s: &str) -> String {
    if s.is_empty() {
        String::new()
    } else {
        format!("<tr>{s}</tr>")
    }
}

fn table(s: &str) -> String {
    if s.is_empty() {
        String::new()
    } else {
        format!("<table>{s}</table>")
    }
}

/// `DialogueWindow::ColorMessage`
fn color(name: &str, text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    match crate::dialogue_tables::HTML_COLORS
        .iter()
        .find(|(n, _)| *n == name)
    {
        Some((_, hex)) => format!("<c \"{hex}\">{text}</c>"),
        None => text.to_string(),
    }
}

fn br(n: usize) -> String {
    "<br>".repeat(n)
}

/// `DialogueWindow::CenterMessage`
fn center(msg: &str) -> String {
    if msg.is_empty() {
        return String::new();
    }
    let mut plain = String::new();
    let mut in_tag = false;
    for ch in msg.chars() {
        if ch == '<' {
            in_tag = true;
        } else if ch == '>' && in_tag {
            in_tag = false;
        } else if !in_tag {
            plain.push(ch);
        }
    }
    let initial = 53.0 - (plain.len() as f64 * 0.80);
    let mut pad = String::new();
    let mut i = 0.0;
    while i < initial {
        pad.push_str("&nbsp;");
        i += 1.0;
    }
    format!("{pad} {msg}")
}

fn race_abbreviation(race: u16) -> &'static str {
    match race {
        1 => "HUM",
        2 => "BAR",
        3 => "ERU",
        4 => "ELF",
        5 => "HIE",
        6 => "DEF",
        7 => "HEF",
        8 => "DWF",
        9 => "TRL",
        10 => "OGR",
        11 => "HFL",
        12 => "GNM",
        128 => "IKS",
        130 => "VAH",
        330 => "FRG",
        522 => "DRK",
        _ => "UNK",
    }
}

fn class_abbreviation(class: u8) -> &'static str {
    match class {
        1 => "WAR",
        2 => "CLR",
        3 => "PAL",
        4 => "RNG",
        5 => "SHD",
        6 => "DRU",
        7 => "MNK",
        8 => "BRD",
        9 => "ROG",
        10 => "SHM",
        11 => "NEC",
        12 => "WIZ",
        13 => "MAG",
        14 => "ENC",
        15 => "BST",
        16 => "BER",
        _ => "UNK",
    }
}

/// `GetPlayerRaceBit(race)` for the races that have a bit (`races.cpp`): 1 << (index of the playable races)
pub(crate) fn player_race_bit(race: u16) -> u32 {
    match race {
        1 => 1,
        2 => 2,
        3 => 4,
        4 => 8,
        5 => 16,
        6 => 32,
        7 => 64,
        8 => 128,
        9 => 256,
        10 => 512,
        11 => 1024,
        12 => 2048,
        128 => 4096,
        130 => 8192,
        330 => 16384,
        522 => 32768,
        _ => 0,
    }
}

/// One row of the regeneration table.
#[derive(Clone, Copy)]
pub(crate) struct Regen {
    pub base: i64,
    pub cap: i64,
    pub total: i64,
}

/// The lines only a client has (`IsClient()`).
struct ClientLine {
    afk: bool,
    lfg: bool,
    anon: bool,
    pvp: bool,
    gm: bool,
    flymode: u8,
    gmspeed: bool,
    hide_me: bool,
    invul: bool,
    link_dead: bool,
    tellsoff: bool,
}

/// What `SendStatsWindow` reads of a client or bot.
struct View {
    m: Mob,
    ib: ItemBonuses,
    sp: StatBonuses,
    st: [i32; 7],
    skill: usize,
    hp: i64,
    max_hp: i64,
    mana: i64,
    max_mana: i64,
    end: i64,
    max_end: i64,
    /// health, mana, endurance
    regen: [Regen; 3],
    mana_regen_chat: i64,
    runes: (u32, u32),
    shield_ac: i32,
    runspeed: i32,
    extra_haste: i32,
    total_atk: i64,
    name: Vec<u8>,
    lastname: Vec<u8>,
    base_race: u16,
    race: u16,
    class: u8,
    level: u8,
    size: f32,
    weight: i32,
    client: Option<ClientLine>,
}

impl Client {
    /// `Client::LevelRegen`: the base health regeneration of the level (the races of
    /// `Character:BaseHPRegenBonusRaces` get more of it).
    pub(crate) fn level_regen(&self, bonus_races: i32) -> i64 {
        let level = i32::from(self.level);
        let sitting = self.is_sitting();
        let feigned = self.combat.feigned;
        let bonus = player_race_bit(self.pp.race as u16) & (bonus_races as u32) != 0;
        let multiplier1: i32 = if bonus { 2 } else { 1 };
        let mut hp: i64 = 0;
        if level < 51 {
            if sitting {
                hp += i64::from(
                    match level {
                        ..=19 => 2,
                        20..=49 => 3,
                        _ => 4,
                    } * multiplier1,
                );
            } else {
                hp += i64::from(multiplier1);
            }
        } else {
            let (tmp, multiplier2) = match level {
                51..=55 => (2, if bonus { 3.0f32 } else { 1.0 }),
                56..=59 => (3, if bonus { 3.34 } else { 1.0 }),
                60 => (4, if bonus { 3.0 } else { 1.0 }),
                61 | 62 => (5, if bonus { 2.8 } else { 1.0 }),
                63 | 64 => (6, if bonus { 2.67 } else { 1.0 }),
                _ => (7, if bonus { 2.58 } else { 1.0 }),
            };
            hp += (tmp as f32 * multiplier2) as i64;
            if sitting {
                hp += i64::from(3 * multiplier1);
            } else if feigned {
                hp += i64::from(multiplier1);
            }
        }
        hp
    }

    /// `Client::GetRawACNoShield`: the AC of items, spells and AAs without the shield (and its augments); the shield's.
    fn raw_ac_no_shield(
        &self,
        data: &crate::combat_data::CombatData,
        rules: &crate::rules::Rules,
    ) -> (i32, i32) {
        let m = client_mob(self, data, rules);
        let mut ac = m.itembonuses.ac + m.spellbonuses.ac + m.aabonuses.ac;
        let mut shield_ac = 0;
        if let Some(inst) = self.items.inv.get(invslot::slotSecondary)
            && inst.item.ItemType == 8
        {
            ac -= inst.item.AC;
            shield_ac = inst.item.AC;
            for i in 0..6u8 {
                if let Some(a) = inst.augment(i) {
                    ac -= a.item.AC;
                    shield_ac += a.item.AC;
                }
            }
        }
        (ac, shield_ac)
    }

    /// The skill of the primary weapon (hand to hand without one) the window computes its attack numbers for.
    fn stats_skill(&self) -> usize {
        use eq_formulas::mob::skill as sk;
        match self.items.inv.get(invslot::slotPrimary) {
            Some(inst) => match inst.item.ItemType {
                0 => sk::ONE_HAND_SLASHING,
                1 => sk::TWO_HAND_SLASHING,
                2 => sk::ONE_HAND_PIERCING,
                3 => sk::ONE_HAND_BLUNT,
                4 => sk::TWO_HAND_BLUNT,
                35 => sk::TWO_HAND_PIERCING,
                _ => sk::HAND_TO_HAND,
            },
            None => sk::HAND_TO_HAND,
        }
    }
}

impl Server {
    /// `Mob::ShowStats(c)` of a player: `SendStatsWindow(c, Character:UseNewStatsWindow)`, which ends with the lines
    /// every stats report ends with.
    pub(crate) fn show_client_stats(&mut self, to: u16, who: u16) {
        let window = self.rules.b("Character:UseNewStatsWindow");
        self.send_stats_window(to, who, window);
    }

    /// The `extra_info:` label at the end of `Mob::SendStatsWindow` (mob.cpp:2834), after the window and after the chat
    /// lines alike: the base race line and, for a GM viewer, the ids line. A player's.
    fn client_stats_extra_info(&mut self, to: u16, who: u16) {
        let Some(c) = self.entity.clients.get(&who) else {
            return;
        };
        let gender_name = |g: u8| match g {
            0 => "Male",
            1 => "Female",
            _ => "Neuter",
        };
        let base_race = c.pp.race as u16;
        let line = format!(
            "Base Race: {} ({base_race}) Gender: {} ({}) Base Gender: {} ({}) Texture: {} Helmet Texture: {}",
            crate::names::race_name(base_race),
            gender_name(c.gender),
            c.gender,
            gender_name(c.pp.gender as u8),
            c.pp.gender as u8,
            255u8, // a client's texture and helmet texture are 0xFF unless an illusion sets them
            255u8,
        );
        let gm_line = (self.entity.clients.get(&to).map_or(0, |t| t.admin) >= 80).then(|| {
            format!(
                "ID: {} Entity ID: {} Pet ID: {} Owner ID: {} AI Controlled: {} Targeted: 0",
                c.character_id,
                who,
                self.pet_of(who).unwrap_or(0),
                0,
                if self.client_ai_controlled(who) {
                    "Yes"
                } else {
                    "No"
                },
            )
        });
        if let Some(t) = self.entity.clients.get_mut(&to) {
            t.message(crate::worldserver::chat::WHITE, &line);
            if let Some(l) = gm_line {
                t.message(crate::worldserver::chat::WHITE, &l);
            }
        }
    }

    /// What `SendStatsWindow` reads of the client or bot `who`.
    fn stats_view(&self, who: u16) -> Option<View> {
        let (data, rules) = (&*self.combat_data, &self.rules);
        if let Some(c) = self.entity.clients.get(&who) {
            let m = client_mob(c, data, rules);
            let (_, shield_ac) = c.raw_ac_no_shield(data, rules);
            let mut runes = (0, 0);
            for b in c.mob.buffs.slots.iter().flatten() {
                runes.0 += b.row.melee_rune;
                runes.1 += b.row.magic_rune;
            }
            return Some(View {
                ib: {
                    // `itembonuses` holds the worn effects' regeneration with the items'
                    let mut ib = c.vitals.item.clone();
                    ib.hp_regen += c.worn_regen(0) as i32;
                    ib.mana_regen += c.worn_regen(15) as i32;
                    ib.end_regen += c.worn_regen(189) as i32;
                    ib
                },
                sp: c.mob.buffs.stats.clone(),
                st: c.vitals.stats,
                skill: c.stats_skill(),
                hp: c.combat_hp(),
                max_hp: c.max_hp,
                mana: c.mana,
                max_mana: c.max_mana,
                end: c.endurance,
                max_end: c.max_end,
                // the window shows the regeneration in combat, the chat lines the mana regeneration out of it
                regen: [
                    Regen {
                        base: c.level_regen(rules.i("Character:BaseHPRegenBonusRaces")),
                        cap: c.calc_hp_regen_cap(rules),
                        total: c.calc_hp_regen(data, rules, true),
                    },
                    Regen {
                        base: c.calc_base_mana_regen(data, rules),
                        cap: c.calc_mana_regen_cap(rules),
                        total: c.calc_mana_regen(rules, true),
                    },
                    Regen {
                        base: 0,
                        cap: c.calc_end_regen_cap(rules),
                        total: c.calc_end_regen(data, rules, true),
                    },
                ],
                mana_regen_chat: c.calc_mana_regen(rules, false),
                runes,
                shield_ac,
                runspeed: self.client_run_speed(who).unwrap_or(0),
                extra_haste: c.extra_haste,
                total_atk: i64::from(crate::stats_record::stats_record(c, data, rules).attack),
                name: c.name.clone(),
                lastname: c.mob.lastname.clone(),
                base_race: c.pp.race as u16,
                race: c.mob.race,
                class: c.class_,
                level: c.level,
                size: c.mob.size,
                weight: c.vitals.weight,
                client: Some(ClientLine {
                    afk: c.is_afk,
                    lfg: c.lfg,
                    anon: c.pp.anon != 0,
                    pvp: c.pp.pvp != 0,
                    gm: c.pp.gm != 0,
                    flymode: c.flymode,
                    gmspeed: c.gmspeed,
                    hide_me: c.gm_hide_me,
                    invul: c.gminvul,
                    link_dead: c.client_state == ClientState::LinkDead,
                    tellsoff: c.tellsoff,
                }),
                m,
            });
        }
        let n = self.entity.npcs.get(&who)?;
        let b = n.bot.as_deref()?;
        let m = crate::combat::npc_mob(n, data, rules);
        let regen = self.bot_regen_totals(who)?;
        let ib = ItemBonuses::from_stat_bonuses(&m.itembonuses);
        let mut runes = (0, 0);
        for s in n.mob.buffs.slots.iter().flatten() {
            runes.0 += s.row.melee_rune;
            runes.1 += s.row.magic_rune;
        }
        // Bot::GetRunspeed: `_GetRunSpeed() * 1.785714285`
        let speed = crate::run_speed::SpeedIn {
            base_run: n.base_runspeed,
            buff_speed: n.buffs.speed,
            immobile: n.buffs.rooted || n.buffs.mezzed || n.combat.stun.is_active(),
            gm_speed: false,
            horse: false,
            rule_cap: rules.i("Character:BaseRunSpeedCap"),
        };
        let runspeed = (crate::run_speed::client_run_speed(&m, &speed) as f32 * 1.785_714_3) as i32;
        let skill = match &n.item_source()[crate::inventory_profile::invslot::slotPrimary as usize]
        {
            Some(it) => match it.ItemType {
                0 => sk::ONE_HAND_SLASHING,
                1 => sk::TWO_HAND_SLASHING,
                2 => sk::ONE_HAND_PIERCING,
                3 => sk::ONE_HAND_BLUNT,
                4 => sk::TWO_HAND_BLUNT,
                35 => sk::TWO_HAND_PIERCING,
                _ => sk::HAND_TO_HAND,
            },
            None => sk::HAND_TO_HAND,
        };
        Some(View {
            ib,
            sp: n.mob.buffs.stats.clone(),
            st: b.calc.stats,
            skill,
            hp: n.mob.current_hp,
            max_hp: n.mob.max_hp,
            mana: n.mob.mana,
            max_mana: n.mob.max_mana,
            end: n.mob.endurance,
            max_end: n.mob.max_end,
            mana_regen_chat: regen.rows[1].total,
            regen: regen.rows,
            runes,
            shield_ac: b.calc.shield_ac,
            runspeed,
            extra_haste: n.extra_haste,
            total_atk: i64::from(b.calc.total_atk),
            name: n.name.clone(),
            lastname: n.lastname.clone(),
            base_race: b.base_race,
            race: n.race,
            class: n.class_,
            level: n.level,
            size: n.mob.size,
            weight: b.calc.weight as i32,
            client: None,
            m,
        })
    }

    /// `Mob::ShowStats(c)` of a bot: `SendStatsWindow`, which ends with the lines every stats report ends with.
    pub(crate) fn show_bot_stats(&mut self, to: u16, bot: u16) {
        let window = self.rules.b("Character:UseNewStatsWindow");
        self.send_stats_window(to, bot, window);
    }

    /// The `extra_info:` lines of `Mob::SendStatsWindow` for a bot.
    fn bot_stats_extra_info(&mut self, to: u16, bot: u16) {
        let Some(n) = self.entity.npcs.get(&bot) else {
            return;
        };
        let Some(b) = n.bot.as_deref() else { return };
        let gender_name = |g: u8| match g {
            0 => "Male",
            1 => "Female",
            _ => "Neuter",
        };
        let line = format!(
            "Base Race: {} ({}) Gender: {} ({}) Base Gender: {} ({}) Texture: {} Helmet Texture: {}",
            crate::names::race_name(b.base_race),
            b.base_race,
            gender_name(n.mob.gender),
            n.mob.gender,
            gender_name(b.base_gender),
            b.base_gender,
            n.texture,
            n.helmtexture,
        );
        let gm_line = (self.entity.clients.get(&to).map_or(0, |t| t.admin) >= 80).then(|| {
            format!(
                "ID: {} Entity ID: {} Pet ID: {} Owner ID: {} AI Controlled: Yes Targeted: 0",
                b.bot_id,
                bot,
                self.pet_of(bot).unwrap_or(0),
                self.mob_owner_of(bot).unwrap_or(0),
            )
        });
        if let Some(t) = self.entity.clients.get_mut(&to) {
            t.message(crate::worldserver::chat::WHITE, &line);
            if let Some(l) = gm_line {
                t.message(crate::worldserver::chat::WHITE, &l);
            }
        }
    }

    /// `Mob::SendStatsWindow(c, use_window)` for the client or bot `who`, shown to `to`.
    pub(crate) fn send_stats_window(&mut self, to: u16, who: u16, use_window: bool) {
        let Some(v) = self.stats_view(who) else {
            return;
        };
        self.render_stats_window(to, &v, use_window);
        // every path of the C++ function ends at `extra_info:`: the stats button's update (`OP_PopupResponse`) too
        if self.entity.clients.contains_key(&who) {
            self.client_stats_extra_info(to, who);
        } else {
            self.bot_stats_extra_info(to, who);
        }
    }

    fn render_stats_window(&mut self, to: u16, v: &View, use_window: bool) {
        let rules = &self.rules;
        let m = &v.m;
        let f = rules.f();
        let r = &rules.formula;
        let ib = &v.ib;
        let sp = &v.sp;
        let aa = &m.aabonuses;
        let st = v.st;
        let skill = v.skill;
        let rule_i = |n: &str| rules.i(n);
        let (red, blue, green, bright_green, bright_red, gold) = (
            "red_1",
            "royal_blue",
            "forest_green",
            "green",
            "red",
            "gold",
        );

        // Health, Mana and Endurance
        let mut hme_rows = String::new();
        let vitals = [
            ("Health ", v.hp, v.max_hp, red, true),
            ("Mana ", v.mana, v.max_mana, blue, v.max_mana != 0),
            ("Endurance ", v.end, v.max_end, green, true),
        ];
        for (name, cur, max, hme_color, shown) in vitals {
            if !shown {
                continue;
            }
            let (cur_field, total_field) = (commify(cur), commify(max));
            let cur_color = if cur_field == total_field {
                bright_green
            } else {
                bright_red
            };
            hme_rows += &row(&format!(
                "{}{}",
                cell(&color(hme_color, name)),
                cell(&format!(
                    "{} / {}",
                    color(cur_color, &cur_field),
                    color(bright_green, &total_field)
                ))
            ));
        }

        // Regen
        let mut regen = String::new();
        // Mob::ProcessItemCaps holds a client's itembonuses regens to their caps (bonuses.cpp:226-228), so the item column
        // shows the capped value
        let item_regen = |raw: i32, cap: i64| {
            let raw = i64::from(raw);
            if v.client.is_some() {
                raw.min(cap)
            } else {
                raw
            }
        };
        let rows = [
            (
                "Health",
                red,
                v.regen[0].base,
                item_regen(ib.hp_regen, v.regen[0].cap) + ib.heroic_hp_regen,
                v.regen[0].cap,
                sp.hp_regen,
                aa.hp_regen,
                v.regen[0].total,
                true,
            ),
            (
                "Mana",
                blue,
                v.regen[1].base,
                item_regen(ib.mana_regen, v.regen[1].cap) + ib.heroic_mana_regen,
                v.regen[1].cap,
                sp.more.mana_regen,
                aa.more.mana_regen,
                v.regen[1].total,
                v.max_mana > 0,
            ),
            (
                "Endurance",
                green,
                i64::from(v.level) * 4 / 10 + 2,
                item_regen(ib.end_regen, v.regen[2].cap) + ib.heroic_end_regen,
                v.regen[2].cap,
                sp.endurance_regen,
                aa.endurance_regen,
                v.regen[2].total,
                true,
            ),
        ];
        for (header, col, base, item, cap, spell, aa_r, total, shown) in rows {
            if !shown {
                continue;
            }
            regen += &row(&format!(
                "{}{}{}{}{}{}",
                cell(&color(col, header)),
                cell(&color(col, &commify(base))),
                cell(&color(
                    col,
                    &format!("{} ({})", commify(item), commify(cap))
                )),
                cell(&color(col, &commify(spell))),
                cell(&color(col, &commify(aa_r))),
                cell(&color(col, &commify(total)))
            ));
        }

        // Stats and resists
        use eq_formulas::stats::ResistKind as K;
        let resist = |k: K| i64::from(f.calc_resist(m, k));
        let heroic = |i: usize, spell: i32| i64::from(ib.heroic[i] + spell);
        let hres = |i: usize, spell: i32| i64::from(ib.heroic_resist[i] + spell);
        let stat_rows = [
            (
                "Agility",
                "Cold",
                i64::from(st[3]),
                heroic(3, sp.heroic_agi),
                resist(K::Cold),
                hres(2, sp.more.heroic_cr),
            ),
            (
                "Charisma",
                "Corruption",
                i64::from(st[6]),
                heroic(6, sp.heroic_cha),
                resist(K::Corruption),
                hres(5, sp.more.heroic_corrup),
            ),
            (
                "Dexterity",
                "Disease",
                i64::from(st[2]),
                heroic(2, sp.heroic_dex),
                resist(K::Disease),
                hres(4, sp.more.heroic_dr),
            ),
            (
                "Intelligence",
                "Fire",
                i64::from(st[4]),
                heroic(4, sp.more.heroic_int),
                resist(K::Fire),
                hres(1, sp.more.heroic_fr),
            ),
            (
                "Stamina",
                "Magic",
                i64::from(st[1]),
                heroic(1, sp.more.heroic_sta),
                resist(K::Magic),
                hres(0, sp.more.heroic_mr),
            ),
            (
                "Strength",
                "Physical",
                i64::from(st[0]),
                heroic(0, sp.more.heroic_str),
                i64::from(m.phr),
                0,
            ),
            (
                "Wisdom",
                "Poison",
                i64::from(st[5]),
                heroic(5, sp.more.heroic_wis),
                resist(K::Poison),
                hres(3, sp.more.heroic_pr),
            ),
        ];
        let mut stat_table = String::new();
        for (sn, rn, s, hs, rv, hr) in stat_rows {
            stat_table += &row(&format!(
                "{}{}{}{}",
                cell(sn),
                cell(&format!(
                    "{} {}",
                    commify(s),
                    color(gold, &format!("+{}", commify(hs)))
                )),
                cell(rn),
                cell(&format!(
                    "{} {}",
                    commify(rv),
                    color(gold, &format!("+{}", commify(hr)))
                ))
            ));
        }

        // Mod 2
        let mod2 = [
            (
                "Avoidance",
                i64::from(ib.avoid_melee_chance),
                "Character:ItemAvoidanceCap",
                "Combat Effects",
                i64::from(ib.proc_chance),
                "Character:ItemCombatEffectsCap",
            ),
            (
                "Accuracy",
                i64::from(ib.hit_chance),
                "Character:ItemAccuracyCap",
                "Strikethrough",
                i64::from(ib.strike_through),
                "Character:ItemStrikethroughCap",
            ),
            (
                "Shielding",
                i64::from(ib.melee_mitigation),
                "Character:ItemShieldingCap",
                "Spell Shielding",
                i64::from(ib.spell_shield),
                "Character:ItemSpellShieldingCap",
            ),
            (
                "Stun Resist",
                i64::from(ib.stun_resist),
                "Character:ItemStunResistCap",
                "DOT Shielding",
                i64::from(ib.dot_shielding),
                "Character:ItemDoTShieldingCap",
            ),
        ];
        let mut mod2_table = String::new();
        for (an, av, ac, bn, bv, bc) in mod2 {
            mod2_table += &row(&format!(
                "{}{}",
                cell(&format!(
                    "{an}: {} / {}",
                    commify(av),
                    commify(i64::from(rule_i(ac)))
                )),
                cell(&format!(
                    "{bn}: {} / {}",
                    commify(bv),
                    commify(i64::from(rule_i(bc)))
                ))
            ));
        }

        // runes of the buffs
        let (rune, magic_rune) = v.runes;
        let shield_ac = v.shield_ac;

        let skill_name = |s: usize| {
            crate::gm_names::SKILL_NAMES
                .iter()
                .find(|(k, _)| usize::from(*k) == s)
                .map_or("", |(_, n)| *n)
        };
        let mut skill_mods = String::new();
        for (&j, &v) in ib.skillmod.iter() {
            if v != 0 {
                let sign = if v >= 0 { "+" } else { "-" };
                skill_mods += &format!(
                    "{}: {sign}{}%%{}",
                    skill_name(j),
                    commify(i64::from(v)),
                    br(1)
                );
            }
        }
        let mut skill_dmgs = String::new();
        for j in 0..=77usize {
            let v = ib.skill_damage_amount.get(&j).copied().unwrap_or(0)
                + sp.skill_damage_amount.get(j).copied().unwrap_or(0);
            if v != 0 {
                let sign = if v >= 0 { "+" } else { "-" };
                skill_dmgs += &format!(
                    "{}: {sign}{}{}",
                    skill_name(j),
                    commify(i64::from(v)),
                    br(1)
                );
            }
        }
        // the faction bonuses of the worn items (the sign is printed and the number keeps its own: a cut shows "--5")
        let mut faction_text = String::new();
        for (&fid, &v) in &ib.faction {
            if v != 0 {
                let name = self
                    .combat_data
                    .faction_names
                    .get(&(fid as i32))
                    .filter(|n| !n.is_empty())
                    .map_or("Unknown Faction", String::as_str);
                faction_text += &format!("{name}: {}{v}{}", if v >= 0 { "+" } else { "-" }, br(1));
            }
        }
        let mut bard_info = String::new();
        if v.class == 8 {
            for (name, v) in [
                ("Brass", ib.bard[1]),
                ("Percussion", ib.bard[3]),
                ("Singing", ib.bard[0]),
                ("String", ib.bard[2]),
                ("Wind", ib.bard[4]),
            ] {
                if v != 0 {
                    bard_info += &format!("{name}: {}{}", commify(i64::from(v)), br(1));
                }
            }
        }

        let tohit = i64::from(f.compute_tohit(m, r, skill));
        let total_tohit = i64::from(f.total_to_hit(m, r, skill, 0));
        let offense = i64::from(f.offense(m, r, skill));
        let haste_total = f.haste(m, r, None);
        let runspeed = v.runspeed;
        let mut text = String::new();
        // Class, Level and Race
        text += &table(&row(&format!(
            "{}{}{}",
            cell(&format!("Race: {}", race_abbreviation(v.base_race))),
            cell(&format!("Class: {}", class_abbreviation(v.class))),
            cell(&format!("Level: {}", v.level))
        )));
        if rune != 0 || magic_rune != 0 {
            text += &table(&row(&format!(
                "{}{}{}",
                cell(&format!("Rune: {rune}")),
                cell(""),
                cell(&format!("Spell Rune: {magic_rune}"))
            )));
            text += &br(1);
        }
        text += &table(&hme_rows);
        text += &color(
            "green_yellow",
            &format!("To Hit: {} / {}", commify(tohit), commify(total_tohit)),
        );
        text += &br(1);
        text += &format!(
            "Offense: {}{}{}{}",
            commify(offense),
            if ib.atk != 0 {
                format!(
                    " | Item: {} / {} | Used: {}",
                    commify(i64::from(ib.atk)),
                    commify(i64::from(rule_i("Character:ItemATKCap"))),
                    commify((f64::from(ib.atk) * 1.342) as i64)
                )
            } else {
                String::new()
            },
            if sp.atk != 0 {
                format!(" | Spell: {}", commify(i64::from(sp.atk)))
            } else {
                String::new()
            },
            br(1)
        );
        text += &format!(
            "{}{}",
            color(
                "green_yellow",
                &format!("Mitigation AC: {}", commify(i64::from(m.mitigation_ac)))
            ),
            br(1)
        );
        text += &format!(
            "Defense: {} / {}{}{}{}",
            commify(i64::from(f.compute_defense(m, r))),
            commify(i64::from(f.total_defense(m, r))),
            if sp.ac != 0 {
                format!(" | Spell: {}", commify(i64::from(sp.ac)))
            } else {
                String::new()
            },
            if shield_ac != 0 {
                format!(" | Shield: {}", commify(i64::from(shield_ac)))
            } else {
                String::new()
            },
            br(1)
        );
        text += &format!(
            "{}{}",
            color("green_yellow", &format!("Runspeed: {runspeed}")),
            br(1)
        );
        text += &center("Haste");
        text += &table(&format!(
            "{}{}",
            row(&format!(
                "{}{}{}{}",
                cell("Item"),
                cell("Spell"),
                cell("Over"),
                cell("Total (Cap)")
            )),
            row(&format!(
                "{}{}{}{}",
                cell(&commify(i64::from(ib.haste))),
                cell(&commify(i64::from(sp.haste + sp.hastetype2))),
                cell(&commify(i64::from(sp.hastetype3 + v.extra_haste))),
                cell(&format!(
                    "{} ({})",
                    commify(i64::from(haste_total)),
                    commify(i64::from(rule_i("Character:HasteCap")))
                ))
            ))
        ));
        text += &center("Regen");
        text += &table(&format!(
            "{}{}",
            row(&format!(
                "{}{}{}{}{}{}",
                cell("Type"),
                cell("Base"),
                cell("Items (Cap)"),
                cell("Spell"),
                cell("AAs"),
                cell("Total")
            )),
            regen
        ));
        text += &br(1);
        text += &table(&stat_table);
        text += &br(1);
        text += &table(&mod2_table);
        text += &br(1);
        if ib.heal_amt != 0 {
            text += &format!(
                "Heal Amount: {} / {}{}",
                commify(i64::from(ib.heal_amt)),
                commify(i64::from(rule_i("Character:ItemHealAmtCap"))),
                br(1)
            );
        }
        if ib.spell_dmg != 0 {
            text += &format!(
                "Spell Damage: {} / {}{}",
                commify(i64::from(ib.spell_dmg)),
                commify(i64::from(rule_i("Character:ItemSpellDmgCap"))),
                br(1)
            );
        }
        if ib.damage_shield != 0 || sp.more.damage_shield != 0 {
            text += &format!(
                "Damage Shield: {}{}{}{}",
                commify(i64::from(ib.damage_shield + sp.more.damage_shield)),
                if sp.more.damage_shield != 0 {
                    format!(" | Spell: {}", commify(i64::from(sp.more.damage_shield)))
                } else {
                    String::new()
                },
                if ib.damage_shield != 0 {
                    format!(
                        " | Item: {} / {}",
                        commify(i64::from(ib.damage_shield)),
                        commify(i64::from(rule_i("Character:ItemDamageShieldCap")))
                    )
                } else {
                    String::new()
                },
                br(2)
            );
        }
        if ib.clairvoyance != 0 {
            text += &format!(
                "Clairvoyance: {} / {}{}",
                commify(i64::from(ib.clairvoyance)),
                commify(i64::from(rule_i("Character:ItemClairvoyanceCap"))),
                br(1)
            );
        }
        if ib.ds_mitigation != 0 {
            text += &format!(
                "DS Mitigation: {} / {}{}",
                commify(i64::from(ib.ds_mitigation)),
                commify(i64::from(rule_i("Character:ItemDSMitigationCap"))),
                br(1)
            );
        }
        if ib.clairvoyance != 0 || ib.ds_mitigation != 0 {
            text += &br(1);
        }
        if v.class == 8 {
            text += &(bard_info.clone() + &br(1));
        }
        if !skill_mods.is_empty() {
            text += &(skill_mods + &br(1));
        }
        if !skill_dmgs.is_empty() {
            text += &(skill_dmgs + &br(1));
        }

        if !faction_text.is_empty() {
            text += &faction_text;
        }

        // the window (vsnprintf turns "%%" into "%"), or the chat lines
        let mut lines: Vec<String> = vec![];
        if use_window {
            if text.len() < 4096 {
                let title = {
                    let mut t = eq_db_repos::latin1_decode(&v.name);
                    let last = eq_db_repos::latin1_decode(&v.lastname);
                    if !last.is_empty() {
                        t.push(' ');
                        t.push_str(&last);
                    }
                    t
                };
                let r = crate::dialogue_window::Rendered {
                    title,
                    text: text.replace("%%", "%"),
                    button_one: "Close".into(),
                    button_two: "Update".into(),
                    // Buttons 1 for SoD and later
                    window_type: 1,
                    // SendWindow(0, POPUPID_UPDATE_SHOWSTATSWINDOW, ...): button one's id is PopupID, button two's
                    // NegativeID
                    popup_id: 0,
                    negative_id: POPUPID_UPDATE_SHOWSTATSWINDOW,
                    expire_seconds: 0,
                    ..Default::default()
                };
                if let Some(p) = crate::dialogue_window::popup_packet(&r)
                    && let Some(t) = self.cl(to)
                {
                    t.queue(eq_rof2::ops::OP_OnLevelMessage, p);
                }
                return;
            }
            lines.push(
                "The window has exceeded its character limit, displaying stats to chat window:"
                    .into(),
            );
        }
        let name = crate::chat::clean_mob_name(&v.name);
        let name = eq_db_repos::latin1_decode(&name);
        let cl = v.class;
        lines.push(format!(
            "Statistics Information for {name} {}",
            eq_db_repos::latin1_decode(&v.lastname)
        ));
        lines.push(format!(
            "Level: {} Class: {} ({cl}) Race: {} ({}) Damage Shield: {}/{} Size: {:.1} Run Speed: {runspeed} Weight: {:.1}/{}",
            v.level,
            crate::names::class_name(cl),
            crate::names::race_name(v.race),
            v.race,
            commify(i64::from(ib.damage_shield)),
            commify(i64::from(rule_i("Character:ItemDamageShieldCap"))),
            v.size,
            v.weight as f32 / 10.0,
            commify(i64::from(st[0])),
        ));
        lines.push(format!(
            "Health: {}/{} Regen: {}/{}",
            v.hp,
            v.max_hp,
            commify(v.regen[0].total),
            v.regen[0].cap
        ));
        lines.push(format!(
            "To Hit: {} Total: {}",
            commify(tohit),
            commify(total_tohit)
        ));
        lines.push(format!(
            "Defense: {} Total: {}",
            commify(i64::from(f.compute_defense(m, r))),
            commify(i64::from(f.total_defense(m, r)))
        ));
        lines.push(format!(
            "Offense: {} Mitigation AC: {}",
            commify(offense),
            commify(i64::from(m.mitigation_ac))
        ));
        if let Some(x) = &v.client {
            lines.push(format!(
                " AFK: {} LFG: {} Anon: {} PVP: {} GM: {} Fly Mode: {} ({}) GM Speed: {} Hide Me: {} Invulnerability: {} LD: {} Client Version: {} Tells Off: {}",
                yn(x.afk),
                yn(x.lfg),
                yn(x.anon),
                yn(x.pvp),
                if x.gm { "On" } else { "Off" },
                fly_mode_name(x.flymode),
                x.flymode,
                if x.gmspeed { "On" } else { "Off" },
                if x.hide_me { "On" } else { "Off" },
                if x.invul { "On" } else { "Off" },
                yn(x.link_dead),
                0x40,
                yn(x.tellsoff),
            ));
        }
        if v.max_mana != 0 {
            lines.push(format!(
                "Mana: {}/{} Regen: {}/{}",
                commify(v.mana),
                commify(v.max_mana),
                commify(v.mana_regen_chat),
                commify(v.regen[1].cap)
            ));
        }
        lines.push(format!(
            "Endurance: {}/{} Regen: {}/{}",
            commify(v.end),
            commify(v.max_end),
            commify(v.regen[2].total),
            commify(v.regen[2].cap)
        ));
        lines.push(format!(
            "Attack: {} Item and Spell Attack: {}/{} Server Side Attack: {}",
            commify(v.total_atk),
            commify(i64::from(ib.atk + sp.atk)),
            commify(i64::from(rule_i("Character:ItemATKCap"))),
            // `GetATK()`: `m.atk` already holds the item and spell attack twice (see `client_mob`)
            commify(i64::from(m.atk))
        ));
        if haste_total != 0 {
            lines.push(format!(
                "Haste: {}/{} (Item: {} + Spell: {} + Over: {})",
                commify(i64::from(haste_total)),
                commify(i64::from(rule_i("Character:HasteCap"))),
                commify(i64::from(ib.haste)),
                commify(i64::from(sp.haste + sp.hastetype2)),
                commify(i64::from(sp.hastetype3 + v.extra_haste))
            ));
        }
        let seven = |label: &str, v: [i64; 7]| {
            format!(
                "{label} | Agility: {} Charisma: {} Dexterity: {} Intelligence: {} Stamina: {} Strength: {} Wisdom: {}",
                commify(v[3]),
                commify(v[6]),
                commify(v[2]),
                commify(v[4]),
                commify(v[1]),
                commify(v[0]),
                commify(v[5])
            )
        };
        lines.push(seven(
            "Statistics",
            std::array::from_fn(|i| i64::from(st[i])),
        ));
        lines.push(seven(
            "Heroic Statistics",
            [
                heroic(0, sp.more.heroic_str),
                heroic(1, sp.more.heroic_sta),
                heroic(2, sp.heroic_dex),
                heroic(3, sp.heroic_agi),
                heroic(4, sp.more.heroic_int),
                heroic(5, sp.more.heroic_wis),
                heroic(6, sp.heroic_cha),
            ],
        ));
        lines.push(format!(
            "Resistances | Cold: {} Corruption: {} Disease: {} Fire: {} Magic: {} Poison: {} Physical: {}",
            commify(resist(K::Cold)),
            commify(resist(K::Corruption)),
            commify(resist(K::Disease)),
            commify(resist(K::Fire)),
            commify(resist(K::Magic)),
            commify(resist(K::Poison)),
            commify(i64::from(m.phr))
        ));
        lines.push(format!(
            "Heroic Resistances | Cold: {} Corruption: {} Disease: {} Fire: {} Magic: {} Poison: {}",
            hres(2, sp.more.heroic_cr),
            commify(hres(5, sp.more.heroic_corrup)),
            hres(4, sp.more.heroic_dr),
            hres(1, sp.more.heroic_fr),
            hres(0, sp.more.heroic_mr),
            hres(3, sp.more.heroic_pr)
        ));
        lines.push(format!(
            "Accuracy: {} Avoidance: {} Combat Effects: {} DOT Shielding: {} Shielding: {} Spell Shield: {} Strikethrough: {} Stun Resist: {}",
            commify(i64::from(ib.hit_chance)),
            commify(i64::from(ib.avoid_melee_chance)),
            commify(i64::from(ib.proc_chance)),
            commify(i64::from(ib.dot_shielding)),
            commify(i64::from(ib.melee_mitigation)),
            commify(i64::from(ib.spell_shield)),
            commify(i64::from(ib.strike_through)),
            commify(i64::from(ib.stun_resist))
        ));
        if ib.heal_amt != 0 || ib.spell_dmg != 0 {
            lines.push(format!(
                "Heal Amount: {} Spell Damage: {}",
                commify(i64::from(ib.heal_amt)),
                commify(i64::from(ib.spell_dmg))
            ));
        }
        if ib.clairvoyance != 0 || ib.ds_mitigation != 0 {
            lines.push(format!(
                "Clairvoyance: {} Damage Shield Mitigation: {}",
                commify(i64::from(ib.clairvoyance)),
                commify(i64::from(ib.ds_mitigation))
            ));
        }
        if v.class == 8 && ib.bard.iter().any(|v| *v != 0) {
            lines.push(format!(
                "Brass: {} Percussion: {} Singing: {} String: {} Wind: {}",
                commify(i64::from(ib.bard[1])),
                commify(i64::from(ib.bard[3])),
                commify(i64::from(ib.bard[0])),
                commify(i64::from(ib.bard[2])),
                commify(i64::from(ib.bard[4]))
            ));
        }
        if let Some(t) = self.cl(to) {
            for (i, l) in lines.iter().enumerate() {
                // the first line of the overflow notice is yellow (Chat::Yellow), the rest white
                let yellow = use_window && i == 0 && l.starts_with("The window has exceeded");
                t.message(
                    if yellow {
                        15
                    } else {
                        crate::worldserver::chat::WHITE
                    },
                    l,
                );
            }
        }
    }
}

/// `EQ::constants::GetFlyModeName` (empty outside 0..=5)
fn fly_mode_name(mode: u8) -> &'static str {
    match mode {
        0 => "Ground",
        1 => "Flying",
        2 => "Levitating",
        3 => "Water",
        4 => "Floating",
        5 => "Levitating While Running",
        _ => "",
    }
}

fn yn(b: bool) -> &'static str {
    if b { "Yes" } else { "No" }
}
