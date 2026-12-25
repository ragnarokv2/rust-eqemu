//! The `StatBonuses` getters of lua_stat_bonuses.cpp (gate G7): a character with one worn item of the real table
//! (one that has stats, heroic stats, attack, endurance ...) reads every getter of `GetItemBonuses()`, the
//! values are the item's (`AddItemBonuses` adds the item's `astr`, `attack`, `endur` ... into the bonus), every
//! other getter reads 0 (the ranges -1), and a bare spell and AA bonus set is read too. Runs a real stack (scratch tables); skips
//! without `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

/// The getters, as `:Name`.
const GETTERS: &[&str] = &[
    ":AGI",
    ":AGICapMod",
    ":AStacker",
    ":ATK",
    ":AbsorbMagicAtt",
    ":AggroRange",
    ":AlterNPCLevel",
    ":Ambidexterity",
    ":Amplification",
    ":AntiGate",
    ":ArcheryDamageModifier",
    ":Assassinate",
    ":AssassinateLevel",
    ":AssistRange",
    ":AvoidMeleeChance",
    ":AvoidMeleeChanceEffect",
    ":BStacker",
    ":BaseMovementSpeed",
    ":BerserkSPA",
    ":BindWound",
    ":BlockBehind",
    ":BlockNextSpell",
    ":BuffSlotIncrease",
    ":CHA",
    ":CHACapMod",
    ":CRCapMod",
    ":CStacker",
    ":ChannelChanceItems",
    ":ChannelChanceSpells",
    ":CharmBreakChance",
    ":CombatStability",
    ":ConsumeProjectile",
    ":Corrup",
    ":CorrupCapMod",
    ":CrippBlowChance",
    ":CritDmgMod",
    ":CriticalDoTChance",
    ":CriticalDotDecay",
    ":CriticalHealChance",
    ":CriticalHealDecay",
    ":CriticalHealOverTime",
    ":CriticalHitChance",
    ":CriticalMend",
    ":CriticalRegenDecay",
    ":CriticalSpellChance",
    ":DEX",
    ":DEXCapMod",
    ":DRCapMod",
    ":DSMitigationOffHand",
    ":DStacker",
    ":DamageModifier",
    ":DamageModifier2",
    ":DamageShieldSpellID",
    ":DamageShieldType",
    ":DeathSave",
    ":DelayDeath",
    ":DistanceRemoval",
    ":DivineAura",
    ":DivineSaveChance",
    ":DoTShielding",
    ":DodgeChance",
    ":DotCritDmgIncrease",
    ":DoubleAttackChance",
    ":DoubleRangedAttack",
    ":DoubleRiposte",
    ":DoubleSpecialAttack",
    ":DualWieldChance",
    ":EndPercCap",
    ":Endurance",
    ":EnduranceReduction",
    ":ExtraAttackChance",
    ":FRCapMod",
    ":FactionModPct",
    ":Fearless",
    ":FeignedCastOnChance",
    ":FinishingBlow",
    ":FinishingBlowLvl",
    ":FlatMaxHPChange",
    ":FlurryChance",
    ":FocusEffects",
    ":FocusEffectsWorn",
    ":ForageAdditionalItems",
    ":FrenziedDevastation",
    ":FrontalBackstabChance",
    ":FrontalBackstabMinDmg",
    ":FrontalStunResist",
    ":GiveDoubleAttack",
    ":GiveDoubleRiposte",
    ":GivePetGroupTarget",
    ":GravityEffect",
    ":HPPercCap",
    ":HPRegen",
    ":HPToManaConvert",
    ":HSLevel",
    ":HeadShot",
    ":HealRate",
    ":HeroicAGI",
    ":HeroicCHA",
    ":HeroicCorrup",
    ":HeroicDEX",
    ":HeroicINT",
    ":HeroicSTA",
    ":HeroicSTR",
    ":HeroicWIS",
    ":HitChance",
    ":HitChanceEffect",
    ":HundredHands",
    ":INT",
    ":INTCapMod",
    ":IllusionPersistence",
    ":ImmuneToFlee",
    ":ImprovedReclaimEnergy",
    ":ImprovedTaunt",
    ":IncreaseBlockChance",
    ":IncreaseChanceMemwipe",
    ":IncreaseRunSpeedCap",
    ":IsBlind",
    ":ItemATKCap",
    ":ItemHPRegenCap",
    ":ItemManaRegenCap",
    ":LimitToSkill",
    ":MRCapMod",
    ":MagicWeapon",
    ":ManaAbsorbPercentDamage",
    ":ManaPercCap",
    ":MasteryofPast",
    ":MaxBindWound",
    ":MaxHP",
    ":MaxHPChange",
    ":MeleeLifetap",
    ":MeleeMitigation",
    ":MeleeMitigationEffect",
    ":MeleeRune",
    ":MeleeSkillCheck",
    ":MeleeSkillCheckSkill",
    ":MeleeThresholdGuard",
    ":Metabolism",
    ":MinDamageModifier",
    ":MitigateDotRune",
    ":MitigateMeleeRune",
    ":MitigateSpellRune",
    ":NegateAttacks",
    ":NegateEffects",
    ":NegateIfCombat",
    ":NoBreakAESneak",
    ":OffhandRiposteFail",
    ":PC_Pet_Flurry",
    ":PC_Pet_Rampage",
    ":PRCapMod",
    ":Packrat",
    ":ParryChance",
    ":PersistantCasting",
    ":PetAvoidance",
    ":PetCriticalHit",
    ":PetFlurry",
    ":PetMaxHP",
    ":PetMeleeMitigation",
    ":ProcChance",
    ":ProcChanceSPA",
    ":RaiseSkillCap",
    ":ReduceFallDamage",
    ":ReduceTradeskillFail",
    ":ResistFearChance",
    ":ResistSpellChance",
    ":ReverseDamageShield",
    ":ReverseDamageShieldSpellID",
    ":ReverseDamageShieldType",
    ":RiposteChance",
    ":Root",
    ":RootBreakChance",
    ":SEResist",
    ":STA",
    ":STACapMod",
    ":STR",
    ":STRCapMod",
    ":SalvageChance",
    ":Sanctuary",
    ":Screech",
    ":SecondaryDmgInc",
    ":SeeInvis",
    ":ShieldBlock",
    ":ShieldEquipDmgMod",
    ":ShroudofStealth",
    ":SkillAttackProc",
    ":SkillDamageAmount",
    ":SkillDamageAmount2",
    ":SkillDmgTaken",
    ":SkillProc",
    ":SkillProcSuccess",
    ":SkillReuseTime",
    ":SlayUndead",
    ":SongRange",
    ":SpellCritDmgIncNoStack",
    ":SpellCritDmgIncrease",
    ":SpellDamageShield",
    ":SpellOnDeath",
    ":SpellOnKill",
    ":SpellProcChance",
    ":SpellThresholdGuard",
    ":SpellTriggers",
    ":StunBashChance",
    ":TradeSkillMastery",
    ":TriggerMeleeThreshold",
    ":TriggerOnValueAmount",
    ":TriggerSpellThreshold",
    ":TripleAttackChance",
    ":TripleBackstab",
    ":TwoHandBluntBlock",
    ":UnfailingDivinity",
    ":Vampirism",
    ":VoiceGraft",
    ":WIS",
    ":WISCapMod",
    ":XPRateMod",
    ":adjusted_casting_skill",
    ":brassMod",
    ":effective_casting_level",
    ":extra_xtargets",
    ":haste",
    ":hastetype2",
    ":hastetype3",
    ":hatemod",
    ":inhibitmelee",
    ":movementspeed",
    ":percussionMod",
    ":reflect_chance",
    ":singingMod",
    ":skillmod",
    ":skillmodmax",
    ":songModCap",
    ":stringedMod",
    ":windMod",
];

/// (getter, the item column its bonus adds)
const FROM_ITEM: &[(&str, &str)] = &[
    ("STR", "astr"),
    ("STA", "asta"),
    ("AGI", "aagi"),
    ("DEX", "adex"),
    ("CHA", "acha"),
    ("INT", "aint"),
    ("WIS", "awis"),
    ("ATK", "attack"),
    ("Endurance", "endur"),
    ("HeroicSTR", "heroic_str"),
    ("HeroicSTA", "heroic_sta"),
    ("HeroicAGI", "heroic_agi"),
    ("HeroicDEX", "heroic_dex"),
    ("HeroicINT", "heroic_int"),
    ("HeroicWIS", "heroic_wis"),
    ("HeroicCHA", "heroic_cha"),
    ("Corrup", "svcorruption"),
    ("HeroicCorrup", "heroic_svcorrup"),
    ("HPRegen", "regen"),
    ("haste", "haste"),
];

/// Predicates on `items`, the most demanding first: the first one that has a row is the worn item
const PICKS: &[&str] = &[
    "astr > 0 AND asta > 0 AND aagi > 0 AND adex > 0 AND acha > 0 AND aint > 0 AND awis > 0 AND attack > 0 AND endur > 0 AND heroic_str > 0 AND heroic_sta > 0 AND slots > 0 AND reqlevel BETWEEN 1 AND 60",
    "astr > 0 AND asta > 0 AND aagi > 0 AND adex > 0 AND attack > 0 AND heroic_str > 0 AND slots > 0 AND reqlevel BETWEEN 1 AND 60",
    "astr > 0 AND asta > 0 AND aagi > 0 AND adex > 0 AND slots > 0 AND reqlevel BETWEEN 1 AND 60",
];

#[test]
fn group7c_stat_bonuses() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    let tweaks: Vec<String> = PICKS
        .iter()
        .map(|w| {
            format!(
                "INSERT IGNORE INTO {{p}}items SELECT * FROM items WHERE id = (SELECT MIN(id) FROM (SELECT id FROM items WHERE id < 30000 AND {w}) t)"
            )
        })
        .chain(std::iter::once(
            // the bot's class and race may not use the item: open it up (the scratch copy only)
            "UPDATE {p}items SET classes = 65535, races = 65535, reqlevel = 1, reclevel = 0 WHERE id < 30000".to_string(),
        ))
        .collect();
    run_with(tweaks, |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let mut pick = None;
        for w in PICKS {
            let row: Option<(u32, i64)> = c
                .query_first(format!(
                    "SELECT id, slots FROM {p}items WHERE id < 30000 AND {w} ORDER BY id LIMIT 1"
                ))
                .await
                .unwrap();
            if row.is_some() {
                pick = row;
                break;
            }
        }
        let (item, slots) = pick.expect("an item with stats in the table");
        let slot = slots.trailing_zeros();
        let mut bot = st.new_character("statbot", "Statbot").await;
        c.query_drop(format!(
            "UPDATE {p}character_data SET level = 70 WHERE name = 'Statbot'"
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "DELETE FROM {p}inventory WHERE character_id = (SELECT id FROM {p}character_data WHERE name = 'Statbot')"
        ))
        .await
        .unwrap();
        let mut script = String::from(
            "local function g(k, f)\n  local ok, v = pcall(f)\n  eq.set_data('g7c:b' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))\nend\nfunction event_command(e)\n  if e.command == 'g7cbs' then\n",
        );
        script += &format!("    e.self:AddItem({{item_id = {item}, slot_id = {slot}}})\n");
        script += "  elseif e.command == 'g7cbg' then\n";
        for (kind, getter) in [
            ("i", ":GetItemBonuses"),
            ("s", ":GetSpellBonuses"),
            ("a", ":GetAABonuses"),
        ] {
            script += &format!("    local {kind}b = e.self{getter}()\n");
            for (i, n) in GETTERS.iter().enumerate() {
                script += &format!("    g('{kind}{i}', function() return {kind}b{n}() end)\n");
            }
        }
        script += "    eq.set_data('g7c:done', '1')\n  end\nend\n";
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        st.enter(&mut bot, "Statbot").await;
        bot.say("#g7cbs");
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        bot.say("#g7cbg");
        let mut have: HashMap<String, String> = HashMap::new();
        for _ in 0..100 {
            let rows: Vec<(String, String)> = c
                .query(format!(
                    "SELECT `key`, `value` FROM {p}data_buckets WHERE `key` LIKE '%g7c:%'"
                ))
                .await
                .unwrap();
            have = rows
                .into_iter()
                .map(|(k, v)| (k.rsplit("g7c:").next().unwrap().to_string(), v))
                .collect();
            if have.contains_key("done") {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(300)).await;
        }
        assert!(have.contains_key("done"), "the script never finished");
        let mut bad = Vec::new();
        let norm = |s: &str| -> String {
            let s = match s {
                "true" => "1",
                "false" => "0",
                s => s,
            };
            match s.parse::<f64>() {
                Ok(f) => format!("{f:.3}"),
                Err(_) => s.to_string(),
            }
        };
        for (i, n) in GETTERS.iter().enumerate() {
            let m = &n[1..];
            // the worn item's bonuses
            let want = match FROM_ITEM.iter().find(|x| x.0 == m) {
                Some((_, col)) => c
                    .query_first::<Option<String>, _>(format!(
                        "SELECT CAST(`{col}` AS CHAR) FROM {p}items WHERE id = {item}"
                    ))
                    .await
                    .unwrap()
                    .flatten()
                    .unwrap_or_default(),
                // an unset range is -1 in every bonus set
                None if m == "AggroRange" || m == "AssistRange" => "-1".to_string(),
                None => "0".to_string(),
            };
            let got = have.get(&format!("bi{i}")).cloned().unwrap_or_default();
            if norm(&got) != norm(&want) {
                bad.push(format!("item {item} {m}: want {want:?} got {got:?}"));
            }
            // a bare spell and AA bonus set
            for (kind, name) in [("s", "spell"), ("a", "AA")] {
                let got = have
                    .get(&format!("b{kind}{i}"))
                    .cloned()
                    .unwrap_or_default();
                let zero = if m == "AggroRange" || m == "AssistRange" {
                    "-1.000"
                } else {
                    "0.000"
                };
                if norm(&got) != zero {
                    bad.push(format!("{name} bonuses {m}: got {got:?}"));
                }
            }
        }
        assert!(
            bad.is_empty(),
            "{} wrong: {:#?}",
            bad.len(),
            &bad[..bad.len().min(120)]
        );
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
