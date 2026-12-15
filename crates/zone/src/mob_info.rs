//! `Mob::DisplayInfo` (zone/mob_info.cpp): a GM over GMMgmt with the dev tools on sees, whenever the target
//! changes, the target's numbers in a popup (`#devtools window`) and, for an NPC, a line with its scaling type
//! and a menu of the commands about it. The values are the ones the Lua getters give (`quest_mob_get`).

use crate::Server;

/// `Strings::Commify`
fn commify(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    if n < 0 { format!("-{out}") } else { out }
}

/// `WriteDisplayInfoSection`'s label: "_min_max" dropped, "total_to_hit" as "Total To Hit ", up to three
/// letters upper case, the first letter upper case, "Proximity" and "Roambox" dropped.
fn attribute_label(attribute: &str) -> String {
    let mut name = attribute.replace("_min_max", "");
    if name.contains('_') {
        name = name
            .split('_')
            .map(|w| {
                let mut c = w.chars();
                c.next().map_or(String::new(), |f| {
                    f.to_uppercase().collect::<String>() + c.as_str()
                }) + " "
            })
            .collect();
    }
    if name.len() <= 3 {
        name = name.to_uppercase();
    } else {
        let mut c = name.chars();
        name = c.next().map_or(String::new(), |f| {
            f.to_uppercase().collect::<String>() + c.as_str()
        });
    }
    name.replace("Proximity", "").replace("Roambox", "")
}

impl Server {
    /// The number a `Mob` getter of `key` gives: the Lua getter when the zone answers it, else read here
    fn info_num(&self, id: u16, key: &str) -> i64 {
        if let Some(v) = self.quest_mob_get(id, key, [0.0, 0.0]) {
            return v as i64;
        }
        self.info_fallback(id, key).unwrap_or(0)
    }

    fn info_fallback(&self, id: u16, key: &str) -> Option<i64> {
        let ms = self.entity.mob_ref(id)?;
        let npc = self.entity.npcs.get(&id);
        let client = self.entity.clients.get(&id);
        let (f, r) = (self.rules.f(), &self.rules.formula);
        // built once and boxed: a formula Mob is large
        let boxed = std::cell::OnceCell::new();
        let fm = || {
            boxed
                .get_or_init(|| self.spell_mob(id).map(Box::new))
                .as_deref()
        };
        let ib = || client.map(|c| crate::bonuses::ItemBonuses::calc(c, &self.rules));
        let hand_to_hand = 28;
        Some(match key {
            "GetHP" => ms.current_hp,
            "GetMaxHP" => ms.max_hp,
            "GetMaxMana" => ms.max_mana,
            "GetEndurance" => ms.endurance,
            "GetMaxEndurance" => ms.max_end,
            "GetLevel" => i64::from(ms.level),
            "GetClass" => i64::from(ms.class_),
            "GetRace" => i64::from(ms.race),
            "GetGender" => i64::from(ms.gender),
            "GetBodyType" => i64::from(ms.bodytype),
            "GetSize" => ms.size as i64,
            "GetSTR" => i64::from(fm()?.str),
            "GetSTA" => i64::from(fm()?.sta),
            "GetDEX" => i64::from(fm()?.dex),
            "GetAGI" => i64::from(fm()?.agi),
            "GetINT" => i64::from(fm()?.int),
            "GetWIS" => i64::from(fm()?.wis),
            "GetCHA" => i64::from(fm()?.cha),
            "GetMR" => i64::from(fm()?.mr),
            "GetFR" => i64::from(fm()?.fr),
            "GetCR" => i64::from(fm()?.cr),
            "GetPR" => i64::from(fm()?.pr),
            "GetDR" => i64::from(fm()?.dr),
            // Mob::GetMaxSTR ..: the stat itself for an NPC; Mob::GetMaxMR ..: 255
            "GetMaxSTR" => i64::from(fm()?.str),
            "GetMaxSTA" => i64::from(fm()?.sta),
            "GetMaxDEX" => i64::from(fm()?.dex),
            "GetMaxAGI" => i64::from(fm()?.agi),
            "GetMaxINT" => i64::from(fm()?.int),
            "GetMaxWIS" => i64::from(fm()?.wis),
            "GetMaxCHA" => i64::from(fm()?.cha),
            // `Client::GetMaxMR ..`: `GetMaxResist()` (500, 5 more per level over 65) and the item, spell and AA cap mods
            "GetMaxMR" | "GetMaxFR" | "GetMaxCR" | "GetMaxPR" | "GetMaxDR" if client.is_some() => {
                let m = fm()?;
                let (i, sp, aa) = (&m.itembonuses, &m.spellbonuses, &m.aabonuses);
                let cap = match key {
                    "GetMaxMR" => i.mr_cap_mod + sp.mr_cap_mod + aa.mr_cap_mod,
                    "GetMaxFR" => i.fr_cap_mod + sp.fr_cap_mod + aa.fr_cap_mod,
                    "GetMaxCR" => i.cr_cap_mod + sp.cr_cap_mod + aa.cr_cap_mod,
                    "GetMaxPR" => i.pr_cap_mod + sp.pr_cap_mod + aa.pr_cap_mod,
                    _ => i.dr_cap_mod + sp.dr_cap_mod + aa.dr_cap_mod,
                };
                i64::from(self.rules.f().max_resist(m) + cap)
            }
            "GetMaxMR" | "GetMaxFR" | "GetMaxCR" | "GetMaxPR" | "GetMaxDR" => 255,
            "GetHeroicSTR" => i64::from(fm()?.itembonuses.more.heroic_str),
            "GetHeroicSTA" => i64::from(fm()?.itembonuses.more.heroic_sta),
            "GetHeroicDEX" => i64::from(fm()?.itembonuses.heroic_dex),
            "GetHeroicAGI" => i64::from(fm()?.itembonuses.heroic_agi),
            "GetHeroicINT" => i64::from(fm()?.itembonuses.more.heroic_int),
            "GetHeroicWIS" => i64::from(fm()?.itembonuses.more.heroic_wis),
            "GetHeroicCHA" => i64::from(fm()?.itembonuses.heroic_cha),
            "GetHeroicMR" => i64::from(fm()?.itembonuses.more.heroic_mr),
            "GetHeroicFR" => i64::from(fm()?.itembonuses.more.heroic_fr),
            "GetHeroicCR" => i64::from(fm()?.itembonuses.more.heroic_cr),
            "GetHeroicPR" => i64::from(fm()?.itembonuses.more.heroic_pr),
            "GetHeroicDR" => i64::from(fm()?.itembonuses.more.heroic_dr),
            "GetToHit" => i64::from(f.compute_tohit(fm()?, r, hand_to_hand)),
            "GetTotalToHit" => i64::from(f.total_to_hit(fm()?, r, hand_to_hand, 0)),
            "GetDefense" => i64::from(f.compute_defense(fm()?, r)),
            "GetTotalDefense" => i64::from(f.total_defense(fm()?, r)),
            "GetOffense" => i64::from(f.offense(fm()?, r, hand_to_hand)),
            "GetMitigationAC" => i64::from(fm()?.mitigation_ac),
            "GetFlyMode" => i64::from(npc.map_or(0, |n| n.flymode)),
            // NPC: Spells:MaxBuffSlotsNPC; Client::GetCurrentBuffSlots: 15, the buff slot bonuses, +1 over 70 and 74
            "GetMaxBuffSlots" | "GetCurrentBuffSlots" if npc.is_some() => {
                i64::from(self.rules.i("Spells:MaxBuffSlotsNPC"))
            }
            "GetMaxBuffSlots" => 42,
            "GetCurrentBuffSlots" => {
                let m = fm()?;
                let inc = [&m.aabonuses, &m.spellbonuses, &m.itembonuses]
                    .iter()
                    .map(|b| i64::from(b.more.buff_slot_increase))
                    .sum::<i64>();
                (15 + inc + i64::from(ms.level > 70) + i64::from(ms.level > 74)).min(42)
            }
            // NPC: an animal opens no doors unless NPC:AnimalsOpenDoors
            "CanOpenDoors" => i64::from(
                npc.is_none_or(|_| ms.bodytype != 21 || self.rules.b("NPC:AnimalsOpenDoors")),
            ),
            "GetNPCTypeID" => i64::from(npc?.npc_type.npc_id),
            "GetTexture" => i64::from(npc?.texture),
            "GetSpawnGroupId" => i64::from(npc?.spawn_group_id),
            "GetGrid" => i64::from(npc?.wp.grid),
            "GetEmoteID" => i64::from(npc?.npc_type.emoteid),
            "GetLoottableID" => i64::from(npc?.npc_type.loottable_id),
            "GetMeleeTexture1" => i64::from(npc?.npc_type.d_melee_texture1),
            "GetMeleeTexture2" => i64::from(npc?.npc_type.d_melee_texture2),
            "GetMinDMG" => i64::from(npc?.npc_type.combat.min_damage),
            "GetMaxDMG" => i64::from(npc?.npc_type.combat.max_damage),
            "GetHPRegenPerSecond" => npc?.npc_type.combat.hp_regen_per_second,
            "GetHPRegen" => match client {
                Some(c) => c.calc_hp_regen(&self.combat_data, &self.rules, false),
                None => npc?.npc_type.combat.hp_regen,
            },
            "GetManaRegen" => client?.calc_mana_regen(&self.rules, false),
            "CalcEnduranceRegen" => client?.calc_end_regen(&self.combat_data, &self.rules, false),
            "CalcEnduranceRegenCap" => client?.calc_end_regen_cap(&self.rules),
            "GetRoamboxMinX" => npc?.roambox.min_x as i64,
            "GetRoamboxMaxX" => npc?.roambox.max_x as i64,
            "GetRoamboxMinY" => npc?.roambox.min_y as i64,
            "GetRoamboxMaxY" => npc?.roambox.max_y as i64,
            "GetRoamboxMinDelay" => i64::from(npc?.roambox.min_delay),
            "GetRoamboxDelay" => i64::from(npc?.roambox.delay),
            "GetRoamboxDistance" => npc?.roambox.distance as i64,
            "GetProximityMinX" => self.quest_prox.npcs.get(&id)?.min[0] as i64,
            "GetProximityMaxX" => self.quest_prox.npcs.get(&id)?.max[0] as i64,
            "GetProximityMinY" => self.quest_prox.npcs.get(&id)?.min[1] as i64,
            "GetProximityMaxY" => self.quest_prox.npcs.get(&id)?.max[1] as i64,
            "GetProximityMinZ" => self.quest_prox.npcs.get(&id)?.min[2] as i64,
            "GetProximityMaxZ" => self.quest_prox.npcs.get(&id)?.max[2] as i64,
            "GetNPCScalingType" => i64::from(crate::npc_scale::scaling_type(npc?)),
            // Client::GetShielding ..: the item bonuses
            "GetShielding" => i64::from(ib()?.melee_mitigation),
            "GetSpellShield" => i64::from(ib()?.spell_shield),
            "GetDoTShield" => i64::from(ib()?.dot_shielding),
            "GetStunResist" => i64::from(ib()?.stun_resist),
            "GetDS" => i64::from(ib()?.damage_shield),
            "GetAvoidance" => i64::from(ib()?.avoid_melee_chance),
            "GetStrikeThrough" => i64::from(ib()?.strike_through),
            "GetAccuracy" => i64::from(ib()?.hit_chance),
            "GetCombatEffects" => i64::from(ib()?.proc_chance),
            "GetHealAmt" => i64::from(ib()?.heal_amt),
            "GetSpellDmg" => i64::from(ib()?.spell_dmg),
            "GetClair" => i64::from(ib()?.clairvoyance),
            "GetDSMit" => i64::from(ib()?.ds_mitigation),
            _ => return None,
        })
    }

    /// `GetMobAttributeByString`: an attribute of the mob as the window shows it ("null" when unknown). A stat a
    /// script changed (`modify_stat_<name>` entity variable) is marked " *".
    pub(crate) fn mob_attribute(&self, id: u16, attribute: &str) -> String {
        let var = |k: &str| {
            self.quest_prox
                .npc_vars
                .contains_key(&(id, format!("modify_stat_{k}")))
        };
        let star = |k: &str| if var(k) { " *" } else { "" };
        let n = |k: &str| self.info_num(id, k);
        let c = |k: &str| commify(n(k));
        let stat = |get: &str, max: &str, heroic: &str| {
            format!("{}{} / {} +{}", c(get), star(attribute), c(max), c(heroic))
        };
        let pct = |cur: i64, max: i64| if max > 0 { cur * 100 / max } else { 0 };
        let is_npc = self.entity.npcs.contains_key(&id);
        let is_client = self.entity.clients.contains_key(&id);
        match attribute {
            "ac" => format!(
                "{}{}",
                c("GetAC"),
                if var("ac") || var("max_hp") { " *" } else { "" }
            ),
            "atk" => format!("{}{}", n("GetATK"), star("atk")),
            "end" => commify(if is_client { n("GetEndurance") } else { 0 }),
            "hp" => c("GetHP"),
            "hp_min_max" => format!(
                "{}{} / {} ({}%)",
                c("GetHP"),
                if var("max_hp") { " *" } else { "" },
                c("GetMaxHP"),
                pct(n("GetHP"), n("GetMaxHP"))
            ),
            "mana" => c("GetMana"),
            "mp_min_max" => format!(
                "{} / {} ({}%)",
                c("GetMana"),
                c("GetMaxMana"),
                pct(n("GetMana"), n("GetMaxMana"))
            ),
            "end_min_max" => format!(
                "{} / {} ({}%)",
                c("GetEndurance"),
                c("GetMaxEndurance"),
                pct(n("GetEndurance"), n("GetMaxEndurance"))
            ),
            "str" => stat("GetSTR", "GetMaxSTR", "GetHeroicSTR"),
            "sta" => stat("GetSTA", "GetMaxSTA", "GetHeroicSTA"),
            "dex" => stat("GetDEX", "GetMaxDEX", "GetHeroicDEX"),
            "agi" => stat("GetAGI", "GetMaxAGI", "GetHeroicAGI"),
            "int" => stat("GetINT", "GetMaxINT", "GetHeroicINT"),
            "wis" => stat("GetWIS", "GetMaxWIS", "GetHeroicWIS"),
            "cha" => stat("GetCHA", "GetMaxCHA", "GetHeroicCHA"),
            "mr" => stat("GetMR", "GetMaxMR", "GetHeroicMR"),
            "cr" => stat("GetCR", "GetMaxCR", "GetHeroicCR"),
            "fr" => stat("GetFR", "GetMaxFR", "GetHeroicFR"),
            "pr" => stat("GetPR", "GetMaxPR", "GetHeroicPR"),
            "dr" => stat("GetDR", "GetMaxDR", "GetHeroicDR"),
            "cor" => format!("{}{}", c("GetCorruption"), star("cor")),
            "phy" => format!("{}{}", c("GetPhR"), star("phy")),
            "name" => eq_db_repos::latin1_decode(&self.clean_name(id)),
            "surname" => {
                let last = self
                    .entity
                    .mob_ref(id)
                    .map(|m| eq_db_repos::latin1_decode(&crate::pod::cstr_u8(&m.lastname)))
                    .unwrap_or_default();
                if last.is_empty() { " ".into() } else { last }
            }
            "race" => crate::names::race_name(n("GetRace") as u16).into(),
            "class" => crate::names::class_name(n("GetClass") as u8).into(),
            "level" => n("GetLevel").to_string(),
            "flymode" => n("GetFlyMode").to_string(),
            "maxbuffslots" => n("GetMaxBuffSlots").to_string(),
            "curbuffslots" => n("GetCurrentBuffSlots").to_string(),
            "can_open_doors" => n("CanOpenDoors").to_string(),
            "tohit" => n("GetToHit").to_string(),
            "total_to_hit" => n("GetTotalToHit").to_string(),
            "defense" => n("GetDefense").to_string(),
            "total_defense" => n("GetTotalDefense").to_string(),
            "offense" => n("GetOffense").to_string(),
            "mitigation_ac" => n("GetMitigationAC").to_string(),
            "haste" => c("GetHaste"),
            "type" => if is_client {
                "Client"
            } else if is_npc {
                "NPC"
            } else if self.entity.corpses.contains_key(&id) {
                "Corpse"
            } else {
                "Mob"
            }
            .into(),
            _ if is_npc => self
                .npc_attribute(id, attribute)
                .unwrap_or_else(|| "null".into()),
            _ if is_client => self
                .client_attribute(id, attribute)
                .unwrap_or_else(|| "null".into()),
            _ => "null".into(),
        }
    }

    fn npc_attribute(&self, id: u16, attribute: &str) -> Option<String> {
        let var = |k: &str| {
            self.quest_prox
                .npc_vars
                .contains_key(&(id, format!("modify_stat_{k}")))
        };
        let star = |k: &str| if var(k) { " *" } else { "" };
        let n = |k: &str| self.info_num(id, k);
        let plain: &[(&str, &str)] = &[
            ("npcid", "GetNPCTypeID"),
            ("texture", "GetTexture"),
            ("bodytype", "GetBodyType"),
            ("gender", "GetGender"),
            ("size", "GetSize"),
            ("spawngroup", "GetSpawnGroupId"),
            ("grid", "GetGrid"),
            ("emote", "GetEmoteID"),
            ("see_invis", "SeeInvisible"),
            ("see_invis_undead", "SeeInvisibleUndead"),
            ("faction", "GetNPCFactionID"),
            ("loottable", "GetLoottableID"),
            ("prim_skill", "GetPrimSkill"),
            ("sec_skill", "GetSecSkill"),
            ("melee_texture_1", "GetMeleeTexture1"),
            ("melee_texture_2", "GetMeleeTexture2"),
            ("aggrorange", "GetAggroRange"),
            ("assistrange", "GetAssistRange"),
            ("findable", "IsFindable"),
            ("trackable", "IsTrackable"),
            ("spells_id", "GetNPCSpellsID"),
            ("roambox_min_x", "GetRoamboxMinX"),
            ("roambox_max_x", "GetRoamboxMaxX"),
            ("roambox_min_y", "GetRoamboxMinY"),
            ("roambox_max_y", "GetRoamboxMaxY"),
            ("roambox_min_delay", "GetRoamboxMinDelay"),
            ("roambox_delay", "GetRoamboxDelay"),
            ("roambox_distance", "GetRoamboxDistance"),
            ("proximity_min_x", "GetProximityMinX"),
            ("proximity_max_x", "GetProximityMaxX"),
            ("proximity_min_y", "GetProximityMinY"),
            ("proximity_max_y", "GetProximityMaxY"),
            ("proximity_min_z", "GetProximityMinZ"),
            ("proximity_max_z", "GetProximityMaxZ"),
        ];
        if let Some((_, key)) = plain.iter().find(|(a, _)| *a == attribute) {
            return Some(n(key).to_string());
        }
        // `std::to_string(npc->GetRunspeed())`: Mob::GetRunspeed and GetWalkspeed return an int
        if let Some(key) = match attribute {
            "runspeed" => Some("GetRunspeed"),
            "walkspeed" => Some("GetWalkspeed"),
            _ => None,
        } {
            return Some(
                (self.quest_mob_get(id, key, [0.0, 0.0]).unwrap_or(0.0) as i64).to_string(),
            );
        }
        let scaled: &[(&str, &str)] = &[
            ("slow_mitigation", "GetSlowMitigation"),
            ("min_hit", "GetMinDMG"),
            ("max_hit", "GetMaxDMG"),
            ("hp_regen", "GetHPRegen"),
            ("hp_regen_per_second", "GetHPRegenPerSecond"),
            ("attack_delay", "GetAttackDelay"),
            ("spell_scale", "GetSpellScale"),
            ("heal_scale", "GetHealScale"),
            ("avoidance", "GetAvoidanceRating"),
            ("heroic_strikethrough", "GetHeroicStrikethrough"),
        ];
        if attribute == "accuracy" {
            return Some(format!("{}{}", n("GetAccuracyRating"), star("accuracy")));
        }
        let (_, key) = scaled.iter().find(|(a, _)| *a == attribute)?;
        let v = n(key);
        Some(if attribute == "slow_mitigation" {
            format!("{v}{}", star(attribute))
        } else {
            format!("{}{}", commify(v), star(attribute))
        })
    }

    fn client_attribute(&self, id: u16, attribute: &str) -> Option<String> {
        let n = |k: &str| self.info_num(id, k);
        let capped: &[(&str, &str, &str)] = &[
            ("shielding", "GetShielding", "Character:ItemShieldingCap"),
            (
                "spell_shielding",
                "GetSpellShield",
                "Character:ItemSpellShieldingCap",
            ),
            (
                "dot_shielding",
                "GetDoTShield",
                "Character:ItemDoTShieldingCap",
            ),
            (
                "stun_resist",
                "GetStunResist",
                "Character:ItemStunResistCap",
            ),
            ("damage_shield", "GetDS", "Character:ItemDamageShieldCap"),
            ("avoidance", "GetAvoidance", "Character:ItemAvoidanceCap"),
            (
                "strikethrough",
                "GetStrikeThrough",
                "Character:ItemStrikethroughCap",
            ),
            ("accuracy", "GetAccuracy", "Character:ItemAccuracyCap"),
            (
                "combat_effects",
                "GetCombatEffects",
                "Character:ItemCombatEffectsCap",
            ),
            ("heal_amount", "GetHealAmt", "Character:ItemHealAmtCap"),
            ("spell_dmg", "GetSpellDmg", "Character:ItemSpellDmgCap"),
            ("clairvoyance", "GetClair", "Character:ItemClairvoyanceCap"),
            ("ds_mitigation", "GetDSMit", "Character:ItemDSMitigationCap"),
            ("hp_regen", "GetHPRegen", "Character:ItemHealthRegenCap"),
            ("mana_regen", "GetManaRegen", "Character:ItemManaRegenCap"),
        ];
        if let Some((_, key, rule)) = capped.iter().find(|(a, _, _)| *a == attribute) {
            return Some(format!(
                "{} / {}",
                commify(n(key)),
                commify(i64::from(self.rules.i(rule)))
            ));
        }
        (attribute == "end_regen").then(|| {
            format!(
                "{} / {}",
                commify(n("CalcEnduranceRegen")),
                commify(n("CalcEnduranceRegenCap"))
            )
        })
    }

    /// `WriteDisplayInfoSection`: a table of the attributes, `columns + 1` to a row
    fn display_info_section(
        &self,
        id: u16,
        name: &str,
        attributes: &[&str],
        columns: usize,
        show_name: bool,
    ) -> String {
        let mut text = String::new();
        if show_name {
            text += &format!("<c \"#FFFF66\">{name}</c><br>");
        }
        text += "<table><tbody>";
        let (mut index, mut first) = (0, true);
        for a in attributes {
            if index == 0 {
                text += if first { "<tr>\n" } else { "</tr><tr>\n" };
                first = false;
            }
            let value = self.mob_attribute(id, a);
            if value.is_empty() {
                continue;
            }
            text += &format!("<td>{}</td><td>{value}</td>", attribute_label(a));
            if index == columns {
                index = 0;
                continue;
            }
            index += 1;
        }
        text + "</tr></tbody></table>"
    }

    /// `Mob::DisplayInfo(target)` for a client GM (over GMMgmt) with the dev tools on.
    pub(crate) fn display_info(&mut self, client: u16, target: u16) {
        const GM_MGMT: i16 = 200;
        const MOB_INFO_DISMISS: u32 = 2_000_000_001;
        let Some(c) = self.entity.clients.get(&client) else {
            return;
        };
        // Client::IsDevToolsEnabled: the flag, a GM, and `World:EnableDevTools`
        let dev_tools = c.dev_tools_enabled && c.get_gm() && self.rules.b("World:EnableDevTools");
        if c.admin <= GM_MGMT || !dev_tools || self.entity.mob_ref(target).is_none() {
            return;
        }
        let window = c.display_mob_info_window;
        let mut text =
            String::from("<c \"#FFFF66\">*Drag window open vertically to see all</c><br>");
        let sections: [(&str, &[&str], bool); 5] = [
            ("Info", &["name", "race", "surname", "class"], false),
            (
                "Main",
                &[
                    "type",
                    "level",
                    "hp_min_max",
                    "ac",
                    "mp_min_max",
                    "atk",
                    "end_min_max",
                ],
                false,
            ),
            (
                "Statistics",
                &["str", "sta", "agi", "dex", "wis", "int", "cha"],
                false,
            ),
            (
                "Resists",
                &["pr", "mr", "dr", "fr", "cr", "cor", "phy"],
                false,
            ),
            (
                "Calculations",
                &[
                    "tohit",
                    "total_to_hit",
                    "defense",
                    "total_defense",
                    "offense",
                    "mitigation_ac",
                    "haste",
                ],
                true,
            ),
        ];
        for (name, attrs, show) in sections {
            text += &self.display_info_section(target, name, attrs, 1, show);
        }
        if self.entity.clients.contains_key(&target) {
            let more: [(&str, &[&str]); 3] = [
                (
                    "Mods",
                    &[
                        "hp_regen",
                        "mana_regen",
                        "end_regen",
                        "heal_amount",
                        "spell_dmg",
                        "clairvoyance",
                    ],
                ),
                (
                    "Mod Defensive",
                    &[
                        "shielding",
                        "spell_shielding",
                        "dot_shielding",
                        "stun_resist",
                        "damage_shield",
                        "ds_mitigation",
                        "avoidance",
                    ],
                ),
                (
                    "Mod Offensive",
                    &["strikethrough", "accuracy", "combat_effects"],
                ),
            ];
            for (name, attrs) in more {
                text += &self.display_info_section(target, name, attrs, 1, true);
            }
        }
        if self.entity.npcs.contains_key(&target) {
            text += &self.display_info_section(
                target,
                "NPC Stats",
                &[
                    "accuracy",
                    "slow_mitigation",
                    "min_hit",
                    "max_hit",
                    "hp_regen",
                    "hp_regen_per_second",
                    "attack_delay",
                    "spell_scale",
                    "heal_scale",
                    "avoidance",
                    "heroic_strikethrough",
                ],
                1,
                true,
            );
            text += &self.display_info_section(
                target,
                "NPC Attributes",
                &[
                    "npcid",
                    "texture",
                    "bodytype",
                    "gender",
                    "size",
                    "runspeed",
                    "walkspeed",
                    "spawngroup",
                    "grid",
                    "emote",
                    "see_invis",
                    "see_invis_undead",
                    "faction",
                    "loottable",
                    "prim_skill",
                    "sec_skill",
                    "melee_texture_1",
                    "melee_texture_2",
                    "aggrorange",
                    "assistrange",
                    "findable",
                    "trackable",
                    "flymode",
                    "spells_id",
                    "curbuffslots",
                    "maxbuffslots",
                    "can_open_doors",
                ],
                1,
                true,
            );
            let n = |k: &str| self.info_num(target, k);
            if n("GetRoamboxMaxX") != 0 && n("GetRoamboxMinX") != 0 {
                text += &self.display_info_section(
                    target,
                    "Roambox",
                    &[
                        "roambox_min_x",
                        "roambox_max_x",
                        "roambox_min_y",
                        "roambox_max_y",
                        "roambox_min_delay",
                        "roambox_delay",
                        "roambox_distance",
                    ],
                    1,
                    true,
                );
            }
            if self.quest_prox.npcs.contains_key(&target) {
                text += &self.display_info_section(
                    target,
                    "Proximity",
                    &[
                        "proximity_min_x",
                        "proximity_max_x",
                        "proximity_min_y",
                        "proximity_max_y",
                        "proximity_min_z",
                        "proximity_max_z",
                    ],
                    1,
                    true,
                );
            }
            // NpcScaleManager::GetNPCScalingType and NpcScaleManager::GetNPCScalingTypeName
            let ty = n("GetNPCScalingType");
            let raid = self
                .entity
                .npcs
                .get(&target)
                .is_some_and(|n| n.npc_type.raid_target);
            let ty_name = if ty == 1 {
                "Named"
            } else if raid {
                "Raid"
            } else {
                "Trash"
            };
            let line = format!(
                "| # Target: {} Type: {ty} ({ty_name})",
                self.mob_attribute(target, "name")
            );
            if let Some(c) = self.entity.clients.get_mut(&client) {
                c.message(0, &line);
            }
            self.npc_commands_menu(client, target);
        }
        if window {
            let r = crate::dialogue_window::Rendered {
                title: "GM: Entity Info".into(),
                text,
                popup_id: MOB_INFO_DISMISS,
                negative_id: 0,
                window_type: 100,
                expire_seconds: 0,
                button_one: "Snooze".into(),
                button_two: "OK".into(),
                ..Default::default()
            };
            if let Some(p) = crate::dialogue_window::popup_packet(&r)
                && let Some(c) = self.entity.clients.get_mut(&client)
            {
                c.queue(eq_rof2::ops::OP_OnLevelMessage, p);
            }
        }
    }

    /// `NPCCommandsMenu`: the commands about the NPC that have something to show (links as plain text, as the
    /// `#devtools` menu)
    fn npc_commands_menu(&mut self, client: u16, npc: u16) {
        let n = |k: &str| self.info_num(npc, k);
        let link = |cmd: &str, label: &str| format!("[{label} ({cmd})] ");
        let mut menu = String::new();
        if n("GetGrid") > 0 {
            menu += &link("#grid show", "Grid Points");
        }
        let emote = n("GetEmoteID");
        if emote > 0 {
            menu += &link(&format!("#emotesearch {emote}"), "Emotes");
        }
        if n("GetLoottableID") > 0 {
            menu += &link("#npcloot show", "Loot");
            let items = self.entity.npcs.get(&npc).map_or(0, |n| n.loot_items.len());
            menu += &format!(" Item(s) ({items}) ");
        }
        if self.quest_prox.npcs.contains_key(&npc) {
            menu += &link("#proximity show", "Proximity");
        }
        if !menu.is_empty()
            && let Some(c) = self.entity.clients.get_mut(&client)
        {
            c.message(
                0,
                &format!("| [DevTools (#devtools)] [Show Commands] {menu}"),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_and_numbers_read_as_upstream_writes_them() {
        assert_eq!(commify(1234567), "1,234,567");
        assert_eq!(commify(-1000), "-1,000");
        assert_eq!(commify(999), "999");
        assert_eq!(attribute_label("hp_min_max"), "HP");
        assert_eq!(attribute_label("total_to_hit"), "Total To Hit ");
        assert_eq!(attribute_label("avoidance"), "Avoidance");
        assert_eq!(attribute_label("roambox_min_x"), " Min X ");
    }

    /// Mob::SetTarget -> Mob::DisplayInfo: a GM over GMMgmt with the dev tools on who targets an NPC gets the
    /// "GM: Entity Info" window with the NPC's numbers and the line with its scaling type; a lesser GM nothing.
    #[tokio::test]
    async fn a_gm_targeting_an_npc_sees_its_info() {
        let (mut s, c, npc) = crate::spell_effects::tests::zone_fixture();
        let popups = |s: &mut Server| {
            let cl = s.entity.clients.get_mut(&c).unwrap();
            let out = std::mem::take(&mut cl.outbox);
            out.into_iter()
                .filter(|(op, _)| *op == eq_rof2::ops::OP_OnLevelMessage)
                .map(|(_, b)| String::from_utf8_lossy(&b).into_owned())
                .collect::<Vec<_>>()
        };
        s.entity.clients.get_mut(&c).unwrap().admin = 200;
        s.display_info(c, npc);
        assert!(popups(&mut s).is_empty());
        s.entity.clients.get_mut(&c).unwrap().admin = 250;
        // `IsDevToolsEnabled` also wants the GM flag: a status 250 account that is not flagged GM sees nothing
        s.entity.clients.get_mut(&c).unwrap().pp.gm = 0;
        s.display_info(c, npc);
        assert!(popups(&mut s).is_empty());
        s.entity.clients.get_mut(&c).unwrap().pp.gm = 1;
        s.display_info(c, npc);
        let p = popups(&mut s);
        assert_eq!(p.len(), 1);
        assert!(p[0].starts_with("GM: Entity Info"));
        assert!(p[0].contains("<td>Level</td><td>10</td>"), "{}", p[0]);
        assert!(
            p[0].contains("<td>HP</td><td>100 / 100 (100%)</td>"),
            "{}",
            p[0]
        );
        assert!(p[0].contains("NPC Attributes"));
        assert_eq!(s.mob_attribute(npc, "type"), "NPC");
        assert_eq!(s.mob_attribute(c, "type"), "Client");
        assert_eq!(s.mob_attribute(npc, "nonsense"), "null");
        // `std::to_string(int)`: no decimals
        assert!(!s.mob_attribute(npc, "runspeed").contains('.'));
        // the window switched off: only the line
        let cl = s.entity.clients.get_mut(&c).unwrap();
        cl.display_mob_info_window = false;
        cl.outbox.clear();
        s.display_info(c, npc);
        let out = &s.entity.clients[&c].outbox;
        assert!(
            !out.iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_OnLevelMessage)
        );
        assert!(
            out.iter()
                .any(|(_, b)| String::from_utf8_lossy(b).contains("| # Target:"))
        );
    }

    /// `Client::GetMaxMR ..` is `GetMaxResist()` (500 at level 65 and below) plus the cap mods; an NPC stays 255.
    #[tokio::test]
    async fn a_client_resist_maximum_is_the_resist_cap_and_an_npcs_is_255() {
        let (s, c, npc) = crate::spell_effects::tests::zone_fixture();
        assert_eq!(s.info_num(npc, "GetMaxMR"), 255);
        assert!(s.info_num(c, "GetMaxMR") >= 500);
        assert_eq!(s.info_num(c, "GetMaxFR"), s.info_num(c, "GetMaxDR"));
    }
}
