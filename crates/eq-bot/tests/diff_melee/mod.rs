//! The melee differential scenarios (kinds `m_*`): the same bot steps against the vanilla C++ zone and the Rust zone,
//! one scenario per melee skill, each against an ordinary NPC: a swing with every weapon type and the fists, dual wield,
//! double attack, the combat abilities of OP_CombatAbility (kick, bash, backstab from behind and from the front, the
//! monk's attacks, frenzy), taunt, disarm, intimidation, archery and throwing.
//!
//! Both stacks draw from the same seeded generator (`RNG_SEED` in diff_cpp.rs), so the hit roll, the damage dice and the
//! critical hits are compared byte for byte (no mask). What is still taken out of the setup:
//! - The NPC cannot hit back (special ability 39, disable melee), but for `m_hit_counter`, where it is the point: there
//!   each stack is held to the counter's own rule (`check_counter`) and no packet is compared across them, since which
//!   swing lands and when a swing falls are the stack's own.
//! - The character is level 12 (before a class gets double attack or dual wield; the scenarios that need more say so) with every skill at 600 (above any cap: no skill-up roll) except double attack, dual
//!   wield and triple attack, which a scenario sets itself where it wants the extra swing (each is a roll that skill
//!   values high enough make certain), and no other gear than the scenario's items.
//! - The items are rows of the scenario's own (a copy of a stock item with the fields the scenario needs), so what the
//!   scenario says is what the weapon is and not what the stock item happens to have.
//! - The NPC is the only spawn of the zone, so entity ids agree.
//!
//! Every step also checks what the bot saw against what the upstream C++ does (the comment at each scenario names the
//! function), so a run where both stacks are wrong in the same way fails too.

use std::time::Duration;

use eq_bot::diff::{self, Mask};
use eq_bot::net::Capture;
use eq_bot::{Bot, CharSpec};
use mysql_async::prelude::Queryable;

/// The short name the Rust tables of a run carry (a table name is 64 characters at most)
pub fn tag(kind: &str) -> String {
    format!(
        "m{}",
        KINDS.iter().position(|k| *k == kind).expect("a known kind")
    )
}

pub fn is(kind: &str) -> bool {
    kind.starts_with("m_")
}

const KINDS: &[&str] = &[
    "m_1h_slash",
    "m_2h_slash",
    "m_1h_blunt",
    "m_2h_blunt",
    "m_1h_pierce",
    "m_2h_pierce",
    "m_hand_to_hand",
    "m_dual_wield",
    "m_double_attack",
    "m_kick",
    "m_bash_shield",
    "m_bash_2h",
    "m_backstab_behind",
    "m_backstab_front",
    "m_round_kick",
    "m_tiger_claw",
    "m_eagle_strike",
    "m_dragon_punch",
    "m_flying_kick",
    "m_frenzy",
    "m_taunt",
    "m_archery",
    "m_throwing",
    "m_no_combat",
    "m_disarm",
    "m_intimidation",
    "m_rounds",
    "m_hit_counter",
];

/// The buff of `m_hit_counter`: Full Weakening, counted in successful incoming hits (`numhitstype` 6), and the hits the
/// character's row starts with
const COUNTED_SPELL: u32 = 6396;
/// Eight: about one swing in six or fewer does damage here, so a run with no miss among them (the check needs one) does
/// not happen, and the counter is out long before the step gives up
const COUNTED_HITS: u32 = 8;

/// The opcodes whose count and bytes (after `masks`) must agree.
pub const WATCHED: &[&str] = &[
    "OP_Damage",
    "OP_Animation",
    "OP_FormattedMessage",
    "OP_SimpleMessage",
    "OP_SpecialMesg",
    "OP_DeleteCharge",
    "OP_DeleteItem",
    "OP_ItemPacket",
    "OP_MoveItem",
];

/// Used by `diff_pets`: the pets' swings are masked there as before (the melee scenarios compare them whole).
/// OP_Damage (RoF2 `CombatDamage_Struct`): the damage at 9..13 (i32), then the knock-back force, heading and pitch at
/// 13..25, which upstream derives from the damage that was rolled. A swing that was not avoided (0 for a miss, any
/// positive number for a hit) becomes 1 with a zero force: the hit roll and the damage dice are random on both
/// stacks and cannot be seeded. -5 (invulnerable), -1 (blocked), -2 (parried), -3 (riposted), -4 (dodged) stay as
/// they are, so an NPC that was hit where it is immune, or avoided where it cannot, is a difference.
fn fold_damage(b: &mut [u8]) {
    if b.len() < 25 {
        return;
    }
    let dmg = i32::from_le_bytes([b[9], b[10], b[11], b[12]]);
    if dmg >= 0 {
        b[9..13].copy_from_slice(&1i32.to_le_bytes());
        b[13..25].fill(0);
    }
}

pub fn masks() -> Vec<Mask> {
    vec![Mask {
        op: "OP_Damage",
        from: 0,
        len: 0,
        after_name: false,
        custom: Some(fold_damage),
        why: "the hit roll and the damage dice (and the knock-back derived from them) are random on both stacks: a swing that was not avoided is one class; invulnerable and avoided swings keep their own values",
    }]
}

/// What the bot must have seen of its own swings at the NPC.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Exp {
    /// at least one damage packet from the bot, none of them -5 (invulnerable); a dodge, parry, block or riposte of the
    /// NPC (-1 to -4) is a roll like any other and agrees between the stacks
    Hits,
    /// not a packet of damage: the zone does no combat
    Nothing,
    /// the outcome is a dice roll (taunt, disarm...): whatever came is compared between the stacks, nothing is expected
    Any,
}

/// Where the bot stands for an ability.
#[derive(Clone, Copy)]
enum Pos {
    /// two units short of the NPC, facing it
    Melee,
    /// 3 units behind it (`Mob::MobAngle` over 90 degrees)
    Behind,
    /// 3 units in front of it
    Front,
    /// 40 units away: past the minimum range (Combat:MinRangedAttackDist, 25), inside the bow's
    Range,
}

#[derive(Clone, Copy)]
enum Act {
    /// auto attack until this many swings were seen
    Swings(usize),
    /// OP_CombatAbility (target, m_atk, skill) twice: the first does its work, the second comes inside the recast time
    /// and is answered with a message
    Ability { skill: u32, atk: u32, pos: Pos },
    /// OP_Taunt, OP_Disarm or OP_InstillDoubt (intimidation), twice
    Skill(&'static str),
    /// auto attack, so the NPC fights back, until the character's hit counter buff is used up
    Counted,
}

/// A row cloned from a stock item (`template` picks it) with `set` applied, worn in `slot`.
struct Item {
    id: u32,
    slot: u32,
    template: &'static str,
    set: &'static str,
    charges: u32,
}

struct Def {
    class: u32,
    level: u32,
    items: Vec<Item>,
    /// skills that differ from the 600 every scenario starts with (and 0 for double attack, dual wield, triple attack)
    skills: Vec<(u32, u32)>,
    act: Act,
    expect: Exp,
    /// the zone's `cancombat`
    combat: bool,
}

const NPC_NAME: &str = "Dummy0";
const FIRST_ID: u32 = 99990001;
/// 39 = disable melee: the NPC does not hit back (it still dodges, parries, blocks and ripostes: those rolls are the
/// same on both stacks now)
const ABILITIES: &str = "39,1";

const H1: &str = "(slots & 8192) > 0 AND stackable = 0 AND bagtype = 0 AND itemclass = 0";
fn template(itemtype: u32) -> &'static str {
    Box::leak(format!("itemtype = {itemtype} AND {H1}").into_boxed_str())
}
const OFFHAND: &str = "itemtype = 2 AND (slots & 8192) > 0 AND (slots & 16384) > 0 AND stackable = 0 AND bagtype = 0 AND itemclass = 0";
const BOW: &str = "itemclass = 0 AND itemtype = 5 AND slots = 2048";
const ARROW: &str = "itemclass = 0 AND itemtype = 27 AND (slots & 2097152) > 0";
const THROWN: &str = "itemclass = 0 AND itemtype IN (7, 19) AND (slots & 2048) > 0";
const BOOTS: &str = "itemclass = 0 AND itemtype = 10 AND (slots & 524288) > 0";
const SHIELD: &str = "itemclass = 0 AND itemtype = 8 AND (slots & 16384) > 0";
/// what every cloned item gets: wearable by anyone, no level, nothing to carry, no effects
const COMMON: &str = "classes = 65535, races = 65535, reqlevel = 0, reclevel = 0, lore = '', loregroup = 0, weight = 0, nodrop = 1, attuneable = 0, \
    elemdmgamt = 0, banedmgamt = 0, banedmgraceamt = 0, banedmgbody = 0, banedmgrace = 0, magic = 0, procrate = 0, proceffect = 0, clickeffect = 0, worneffect = 0, focuseffect = 0";

fn item(id: u32, slot: u32, template: &'static str, set: &'static str) -> Item {
    Item {
        id,
        slot,
        template,
        set,
        charges: 0,
    }
}

/// Something to carry (upstream's `GetInventory` reports an error for a character with no inventory rows at all) that
/// is neither held nor worn
fn junk() -> Item {
    item(99990109, 23, BOOTS, "damage = 0")
}

const WARRIOR: u32 = 1;
const RANGER: u32 = 4;
const MONK: u32 = 7;
const ROGUE: u32 = 9;
const BERSERKER: u32 = 16;

fn def(kind: &str) -> Def {
    use Exp::*;
    let one = |class, itemtype, set| Def {
        class,
        level: 12,
        items: vec![item(99990101, 13, template(itemtype), set)],
        skills: vec![],
        act: Act::Swings(3),
        expect: Hits,
        combat: true,
    };
    let ability = |class, items, skill, atk, pos| Def {
        class,
        level: 12,
        items,
        skills: vec![],
        act: Act::Ability { skill, atk, pos },
        expect: Hits,
        combat: true,
    };
    // the monk's attacks use the hands and the feet: no items
    // (the monk's special attacks come at levels up to 50 or so)
    let monk = |skill| Def {
        level: 60,
        ..ability(MONK, vec![junk()], skill, 100, Pos::Melee)
    };
    const D1: &str = "damage = 20, delay = 25";
    const D2: &str = "damage = 40, delay = 30";
    match kind {
        // Mob::Attack, attack.cpp:1564: a swing with each weapon type (its skill) and with the fists
        "m_1h_slash" => one(WARRIOR, 0, D1),
        // 40 swings of the same: the hit roll, the damage, the critical hits and the dodges, parries, blocks and ripostes of
        // the NPC, all from the seeded generator
        "m_rounds" => Def {
            act: Act::Swings(40),
            ..one(WARRIOR, 0, D1)
        },
        // the NPC (level 40, so that it lands against the character's defences) hits a character that carries a hit counter
        // buff until it is gone
        "m_hit_counter" => Def {
            act: Act::Counted,
            expect: Any,
            ..one(WARRIOR, 0, D1)
        },
        "m_2h_slash" => one(WARRIOR, 1, D2),
        "m_1h_blunt" => one(WARRIOR, 3, D1),
        "m_2h_blunt" => one(WARRIOR, 4, D2),
        "m_1h_pierce" => one(WARRIOR, 2, D1),
        "m_2h_pierce" => one(WARRIOR, 35, D2),
        // a monk dual wields from level 1 even with empty hands (Mob::CanThisClassDualWield), certain with the skill at 400
        "m_hand_to_hand" => Def {
            items: vec![junk()],
            skills: vec![(22, 400)],
            act: Act::Swings(6),
            ..one(MONK, 0, "")
        },
        // a successful dual wield roll is certain with the skill above 375 - level (Client::CheckDualWield, attack.cpp:6869:
        // the roll is 1..375): two hands swing every round
        "m_dual_wield" => Def {
            level: 14,
            items: vec![
                item(99990101, 13, template(2), D1),
                // (not the same delay: with equal delays the primary hand's animation is a coin flip, Mob::AttackAnimation attack.cpp:132)
                item(99990102, 14, OFFHAND, "damage = 20, delay = 26"),
            ],
            skills: vec![(22, 400)],
            act: Act::Swings(6),
            ..one(ROGUE, 2, "")
        },
        // a double attack is certain with (skill + level) / 500 >= 1 (Client::CheckDoubleAttack, attack.cpp:3917)
        "m_double_attack" => Def {
            level: 20,
            skills: vec![(20, 500)],
            act: Act::Swings(6),
            ..one(WARRIOR, 0, D1)
        },
        // the kick uses the boots (special_attacks.cpp:587), the bash the shield or, without one, the hands
        // (special_attacks.cpp:437); a backstab needs a piercer, from behind (special_attacks.cpp:713)
        "m_kick" => ability(
            WARRIOR,
            vec![item(99990103, 19, BOOTS, "damage = 0")],
            30,
            100,
            Pos::Melee,
        ),
        "m_bash_shield" => ability(
            WARRIOR,
            vec![item(99990104, 14, SHIELD, "damage = 0")],
            10,
            100,
            Pos::Melee,
        ),
        "m_bash_2h" => ability(
            WARRIOR,
            vec![item(99990101, 13, template(1), D2)],
            10,
            100,
            Pos::Melee,
        ),
        "m_backstab_behind" => ability(
            ROGUE,
            vec![item(99990101, 13, template(2), D1)],
            8,
            100,
            Pos::Behind,
        ),
        // from the front it is a plain swing of the primary hand (special_attacks.cpp:809)
        "m_backstab_front" => ability(
            ROGUE,
            vec![item(99990101, 13, template(2), D1)],
            8,
            100,
            Pos::Front,
        ),
        // a zone that does no combat (`cancombat` 0, West Freeport): Mob::IsAttackAllowed is false first thing (aggro.cpp:730), so
        // a kick (and every other attack) does nothing
        "m_no_combat" => Def {
            expect: Nothing,
            combat: false,
            ..ability(
                WARRIOR,
                vec![item(99990103, 19, BOOTS, "damage = 0")],
                30,
                100,
                Pos::Melee,
            )
        },
        // the monk's attacks, MonkSpecialAttack (special_attacks.cpp:565): round kick, tiger claw, eagle strike, dragon punch, flying kick
        "m_round_kick" => monk(38),
        "m_tiger_claw" => monk(52),
        "m_eagle_strike" => monk(23),
        "m_dragon_punch" => monk(21),
        "m_flying_kick" => monk(26),
        // frenzy: a berserker's second round is certain with level * 2 + skill >= 450 (special_attacks.cpp:468)
        "m_frenzy" => Def {
            level: 60,
            skills: vec![(74, 400)],
            ..ability(
                BERSERKER,
                vec![item(99990101, 13, template(1), D2)],
                74,
                100,
                Pos::Melee,
            )
        },
        // intimidation (the Instill Doubt AA's skill), disarm and taunt end in a roll: what the zone sends is compared
        // and only the messages that tell how the roll went are left out of the packets watched
        "m_disarm" => Def {
            act: Act::Skill("disarm"),
            expect: Any,
            ..ability(
                WARRIOR,
                vec![item(99990101, 13, template(0), D1)],
                16,
                0,
                Pos::Melee,
            )
        },
        "m_intimidation" => Def {
            act: Act::Skill("intimidation"),
            expect: Any,
            ..ability(
                ROGUE,
                vec![item(99990101, 13, template(2), D1)],
                71,
                0,
                Pos::Melee,
            )
        },
        "m_taunt" => Def {
            act: Act::Skill("taunt"),
            expect: Any,
            ..ability(
                WARRIOR,
                vec![item(99990101, 13, template(0), D1)],
                73,
                0,
                Pos::Melee,
            )
        },
        // archery: Client::RangedAttack (special_attacks.cpp:862) with a bow and arrows; the arrow flies
        // (Combat:ProjectileDmgOnImpact) and hits when it arrives
        "m_archery" => ability(
            RANGER,
            vec![
                item(99990106, 11, BOW, "damage = 20, delay = 25, `range` = 150"),
                Item {
                    charges: 1,
                    ..item(
                        99990107,
                        22,
                        ARROW,
                        "damage = 5, `range` = 0, slots = 6291456",
                    )
                },
            ],
            7,
            11,
            Pos::Range,
        ),
        // throwing: Client::ThrowingAttack
        "m_throwing" => ability(
            ROGUE,
            vec![Item {
                charges: 20,
                ..item(
                    99990108,
                    11,
                    THROWN,
                    "damage = 20, delay = 25, `range` = 100, stackable = 1, stacksize = 100",
                )
            }],
            51,
            11,
            Pos::Range,
        ),
        _ => panic!("unknown melee scenario {kind}"),
    }
}

pub fn class_of(kind: &str) -> u32 {
    def(kind).class
}

/// The character: its level, the class, every skill at 600 (above any cap: no skill-up roll) but double attack, dual
/// wield and triple attack (an extra swing is a roll), the scenario's items and nothing else in the inventory.
pub fn seed_sql(kind: &str, p: &str, name: &str) -> Vec<String> {
    let d = def(kind);
    let mut v = vec![format!(
        "UPDATE {p}character_data SET level = {}, mana = 0, endurance = 9999, cur_hp = 99999 WHERE name = '{name}'",
        d.level
    )];
    // not the specializations (43 to 47): upstream resets them to 1 when more than one is above 50, at a time of its own
    let mut skills: Vec<(u32, u32)> = (0..=77)
        .filter(|s| !(43..=47).contains(s) && ![20, 22, 76].contains(s))
        .map(|s| (s, 600))
        .collect();
    skills.extend(d.skills.iter().copied());
    for (skill, value) in skills {
        v.push(format!(
            "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT id, {skill}, {value} FROM {p}character_data WHERE name = '{name}'"
        ));
    }
    v.push(format!(
        "DELETE FROM {p}inventory WHERE character_id = (SELECT id FROM {p}character_data WHERE name = '{name}')"
    ));
    if matches!(d.act, Act::Counted) {
        v.push(format!(
            "REPLACE INTO {p}character_buffs (character_id, slot_id, spell_id, caster_level, caster_name, ticsremaining, \
             counters, numhits, melee_rune, magic_rune, persistent) \
             SELECT id, 0, {COUNTED_SPELL}, {}, '{name}', 1000, 0, {COUNTED_HITS}, 0, 0, 0 FROM {p}character_data WHERE name = '{name}'",
            d.level
        ));
    }
    for i in &d.items {
        v.push(format!(
            "REPLACE INTO {p}inventory (character_id, slot_id, item_id, charges) \
             SELECT id, {}, {}, {} FROM {p}character_data WHERE name = '{name}'",
            i.slot, i.id, i.charges
        ));
    }
    v
}

/// The scratch database's rows (before either stack starts): the cloned items, the NPC 15 units north of the start
/// point, and no other spawn in the zone (so entity ids agree).
pub async fn prepare(c: &mut mysql_async::Conn, kind: &str, short: &str, spec: &CharSpec) {
    let d = def(kind);
    let mut qs: Vec<String> = vec![];
    for i in &d.items {
        qs.push(format!(
            "CREATE TEMPORARY TABLE t_i{id} SELECT * FROM items WHERE {t} ORDER BY id LIMIT 1",
            id = i.id,
            t = i.template
        ));
        qs.push(format!(
            "UPDATE t_i{id} SET id = {id}, Name = 'diffitem{id}', {COMMON}{set}",
            id = i.id,
            set = if i.set.is_empty() {
                String::new()
            } else {
                format!(", {}", i.set)
            }
        ));
        qs.push(format!("INSERT INTO items SELECT * FROM t_i{}", i.id));
    }
    // (a start zone that does no combat, West Freeport for a monk, would fail every scenario of the class)
    qs.push(format!(
        "UPDATE zone SET cancombat = {} WHERE short_name = '{short}'",
        u8::from(d.combat)
    ));
    for q in qs {
        c.query_drop(&q)
            .await
            .unwrap_or_else(|e| panic!("{q}: {e}"));
    }
    npcs(
        c,
        short,
        spec,
        d.level,
        &[NpcRow {
            name: NPC_NAME,
            // an intimidation that works makes the NPC flee, which dereferences the map the upstream zone does not have
            // here (Mob::CalculateNewFearpoint -> Map::FindCeiling on null: the oracle crashes), so it is fear immune
            abilities: if kind == "m_intimidation" { "17,1" } else { "" },
            resist: 0,
        }],
    )
    .await;
    if matches!(d.act, Act::Counted) {
        let q = format!(
            "UPDATE npc_types SET special_abilities = '', level = 40, mindmg = 1, maxdmg = 2, attack_delay = 10 \
             WHERE id = {FIRST_ID}"
        );
        c.query_drop(&q)
            .await
            .unwrap_or_else(|e| panic!("{q}: {e}"));
    }
}

/// An NPC of a scenario: its name, special abilities beyond the 39 (no melee) every one has, and
/// the value of all five resists.
pub struct NpcRow {
    pub name: &'static str,
    pub abilities: &'static str,
    pub resist: i32,
}

/// The NPCs of a scenario (the first 15 units north of the start point, the second 15 south, the third 15 east) and no
/// other spawn in the zone, so that entity ids agree.
pub async fn npcs(
    c: &mut mysql_async::Conn,
    short: &str,
    spec: &CharSpec,
    level: u32,
    rows: &[NpcRow],
) {
    let (x, y, z): (f32, f32, f32) = c
        .query_first(format!(
            "SELECT x, y, z FROM start_zones WHERE zone_id = {} AND player_race = {} AND player_class = {} AND player_deity = {} LIMIT 1",
            spec.start_zone, spec.race, spec.class, spec.deity
        ))
        .await
        .unwrap()
        .expect("the start point");
    let mut qs = vec![
        format!(
            "CREATE TEMPORARY TABLE t_sp SELECT * FROM spawn2 WHERE zone = '{short}' AND version = 0 LIMIT 1"
        ),
        format!(
            "DELETE FROM spawn2 WHERE zone = '{short}' AND id NOT BETWEEN {FIRST_ID} AND {}",
            FIRST_ID + 2
        ),
    ];
    for (i, r) in rows.iter().enumerate() {
        let id = FIRST_ID + i as u32;
        let (dx, dy) = [(0.0, 15.0), (0.0, -15.0), (15.0, 0.0)][i];
        let abilities = if r.abilities.is_empty() {
            ABILITIES.to_string()
        } else {
            format!("{ABILITIES}^{}", r.abilities)
        };
        qs.push(format!(
            "INSERT INTO npc_types (id, name, level, race, class, hp, gender, bodytype, mindmg, maxdmg, ac, \
             npc_aggro, aggroradius, assistradius, runspeed, special_abilities, MR, CR, DR, FR, PR) \
             VALUES ({id}, '{}', {level}, 1, 1, 100000000, 0, 1, 0, 0, 0, 0, 0, 0, 0, '{abilities}', {r}, {r}, {r}, {r}, {r})",
            r.name,
            r = r.resist
        ));
        qs.push(format!(
            "INSERT INTO spawngroup (id, name) VALUES ({id}, 'diffnpc{i}')"
        ));
        qs.push(format!(
            "INSERT INTO spawnentry (spawngroupID, npcID, chance) VALUES ({id}, {id}, 100)"
        ));
        qs.push(format!(
            "UPDATE t_sp SET id = {id}, spawngroupID = {id}, x = {}, y = {}, z = {z}, heading = {HEADING}, respawntime = 6400, variance = 0, pathgrid = 0",
            x + dx,
            y + dy
        ));
        qs.push("INSERT INTO spawn2 SELECT * FROM t_sp".to_string());
    }
    for q in qs {
        c.query_drop(&q)
            .await
            .unwrap_or_else(|e| panic!("{q}: {e}"));
    }
}

/// every NPC faces this way (upstream heading units: 512 to the circle), the backstab walks round to the back of it
const HEADING: f32 = 128.0;

/// Run the scenario; the error names what was seen when it is not what upstream does.
pub async fn step(bot: &mut Bot, kind: &str, cap: &Capture) -> Result<(), String> {
    let d = def(kind);
    let me = bot.with_model(|m| m.me.id);
    bot.wait_until(
        |m| m.spawn_by_name(NPC_NAME).is_some(),
        Duration::from_secs(10),
    )
    .await
    .map_err(|e| format!("{NPC_NAME} did not spawn: {e}"))?;
    let (id, nx, ny, nz) = bot
        .with_model(|m| {
            m.spawn_by_name(NPC_NAME)
                .map(|s| (s.info.id as u16, s.info.x, s.info.y, s.info.z))
        })
        .ok_or("no spawn")?;
    let before = bot.with_model(|m| m.damage_seen.len());
    let mine = |bot: &Bot| -> Vec<i32> {
        bot.with_model(|m| {
            m.damage_seen[before..]
                .iter()
                .filter(|s| s.1 == me && s.0 == id)
                .map(|s| s.3)
                .collect()
        })
    };
    match d.act {
        Act::Counted => {
            let start = cap.lock().unwrap().len();
            super::walk_to_npc(bot, NPC_NAME, 2.0).await?;
            bot.auto_attack(true);
            let mut got: Result<u32, String> = Err("no packets".to_string());
            for _ in 0..180 {
                eq_bot::time::sleep(Duration::from_secs(1)).await;
                let t = diff::trace(&cap.lock().unwrap()[start..]);
                got = check_counter(&t, me, id);
                if got.is_ok() {
                    break;
                }
            }
            bot.auto_attack(false);
            eprintln!("diff_cpp {kind}: {} swings did no damage", got?);
        }
        Act::Swings(k) => {
            super::walk_to_npc(bot, NPC_NAME, 2.0).await?;
            bot.auto_attack(true);
            let seen = bot
                .wait_until(
                    |m| {
                        m.damage_seen[before..]
                            .iter()
                            .filter(|s| s.1 == me && s.0 == id)
                            .count()
                            >= k
                    },
                    Duration::from_secs(40 + 3 * k as u64),
                )
                .await;
            bot.auto_attack(false);
            seen.map_err(|e| {
                format!(
                    "{k} swings never came: {e}, seen {:?}; the bot heard {}",
                    mine(bot),
                    heard(bot, id)
                )
            })?;
            eq_bot::time::sleep(Duration::from_millis(2500)).await;
        }
        Act::Ability { skill, atk, pos } => {
            let (bx, by) = match pos {
                Pos::Melee => {
                    super::walk_to_npc(bot, NPC_NAME, 2.0).await?;
                    bot.with_model(|m| (m.me.x, m.me.y))
                }
                Pos::Behind => around(nx, ny, 3.0, -1.0),
                Pos::Front => around(nx, ny, 3.0, 1.0),
                Pos::Range => (nx - 40.0, ny),
            };
            if !matches!(pos, Pos::Melee) {
                bot.move_to_and_wait(bx, by, nz, Duration::from_secs(20))
                    .await
                    .map_err(|e| format!("walk to the spot: {e}"))?;
            }
            bot.face(nx, ny);
            bot.target_id(id);
            eq_bot::time::sleep(Duration::from_millis(500)).await;
            let bytes = [u32::from(id), atk, skill]
                .iter()
                .flat_map(|n| n.to_le_bytes())
                .collect();
            bot.send_raw(eq_rof2::ops::OP_CombatAbility, bytes);
            // a monk's or a berserker's attack is at once, an arrow flies before it hits
            eq_bot::time::sleep(Duration::from_millis(if matches!(pos, Pos::Range) {
                6000
            } else {
                500
            }))
            .await;
            let first = mine(bot);
            if !matches!(pos, Pos::Range) {
                // inside the recast time (a bash or a kick is hasted to 2 seconds): upstream answers with
                // "Ability recovery time not yet met."
                let again = [u32::from(id), atk, skill]
                    .iter()
                    .flat_map(|n| n.to_le_bytes())
                    .collect();
                bot.send_raw(eq_rof2::ops::OP_CombatAbility, again);
                eq_bot::time::sleep(Duration::from_secs(3)).await;
            }
            eprintln!(
                "diff_cpp {kind}: first {first:?}, after the second press {:?}",
                mine(bot)
            );
        }
        Act::Skill(which) => {
            super::walk_to_npc(bot, NPC_NAME, 2.0).await?;
            let word = |n: u32| n.to_le_bytes();
            let (op, body) = match which {
                "taunt" => (eq_rof2::ops::OP_Taunt, word(u32::from(id)).to_vec()),
                // Disarm_Struct: source, target, the skill value it must equal, unknown
                "disarm" => (
                    eq_rof2::ops::OP_Disarm,
                    [u32::from(me), u32::from(id), 600, 0]
                        .iter()
                        .flat_map(|n| word(*n))
                        .collect(),
                ),
                // the packet is empty
                _ => (eq_rof2::ops::OP_InstillDoubt, vec![]),
            };
            for _ in 0..2 {
                bot.send_raw(op, body.clone());
                eq_bot::time::sleep(Duration::from_secs(2)).await;
            }
        }
    }
    let got = mine(bot);
    eprintln!("diff_cpp {kind}: damage {got:?}");
    match d.expect {
        Exp::Nothing if !got.is_empty() => Err(format!(
            "damage {got:?}: upstream attacks nothing in a zone that does no combat"
        )),
        Exp::Hits if got.is_empty() || got.contains(&-5) => Err(format!(
            "damage {got:?}: upstream swings and the NPC is not immune (no -5, at least one packet); the bot heard {}",
            heard(bot, id)
        )),
        _ => Ok(()),
    }
}

/// `Mob::CommonDamage` counts an incoming hit success inside `if (damage > 0)` (attack.cpp:4086, :4173): each damaging
/// swing of the NPC, and no miss or avoided one, takes one hit off the buff (`SendBuffNumHitPacket`, a one entry
/// OP_BuffCreate, sent before the swing's OP_Damage) until the buff fades. So the trace reads 7, hit, 6, hit, ..., 1,
/// hit, fade, hit, whatever the dice and the swing timers did; a damaging swing before the first counter is one too. A swing that did no damage has to be
/// among them, or the run says nothing about it.
fn check_counter(t: &[diff::Entry], me: u16, npc: u16) -> Result<u32, String> {
    let u16_at = |b: &[u8], i: usize| b.get(i..i + 2).map(|x| u16::from_le_bytes([x[0], x[1]]));
    let u32_at = |b: &[u8], i: usize| {
        b.get(i..i + 4)
            .map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]))
    };
    // `missed`: the swings before the fade that did no damage
    let (mut seen, mut missed) = (vec![], 0);
    for e in t.iter().filter(|e| e.link == "zone" && !e.sent) {
        let b = &e.body;
        match e.op.as_str() {
            // BuffIcon_Struct: entity, tic timer, all_buffs u8, count u16, then slot, spell, tics, hits, caster
            "OP_BuffCreate"
                if u32_at(b, 0) == Some(u32::from(me))
                    && b.get(8) == Some(&0)
                    && u32_at(b, 15) == Some(COUNTED_SPELL) =>
            {
                seen.push(u32_at(b, 23).map_or_else(String::new, |n| n.to_string()));
            }
            // SpellBuffPacket_Struct: the spell at 12, the fade flag at 96
            "OP_Buff" if u32_at(b, 12) == Some(COUNTED_SPELL) && u32_at(b, 96) == Some(1) => {
                seen.push("fade".into());
            }
            // CombatDamage_Struct: target, source, type u8, spell u32, damage
            "OP_Damage" if u16_at(b, 0) == Some(me) && u16_at(b, 2) == Some(npc) => {
                let damaging = u32_at(b, 9).is_some_and(|d| d as i32 > 0);
                if damaging {
                    seen.push("hit".into());
                } else if !seen.iter().any(|x| x == "fade") {
                    missed += 1;
                }
            }
            _ => {}
        }
        if seen.last().is_some_and(|x| x == "hit") && seen.iter().any(|x| x == "fade") {
            break;
        }
    }
    let mut want = vec![];
    for n in (1..COUNTED_HITS).rev() {
        want.extend([n.to_string(), "hit".into()]);
    }
    want.extend(["fade".into(), "hit".into()]);
    if seen != want {
        return Err(format!("the hit counter went {seen:?}, upstream {want:?}"));
    }
    if missed == 0 {
        return Err(
            "every swing did damage: the run does not show that a miss costs nothing".into(),
        );
    }
    Ok(missed)
}

/// `d` units from (x, y) on the side the NPC (heading `HEADING`) faces (`side` 1) or away from it (-1):
/// `Mob::MobAngle` (mob.cpp:4576) mirrors x and turns the heading by 90 degrees.
fn around(x: f32, y: f32, d: f32, side: f32) -> (f32, f32) {
    let mut deg = HEADING * 360.0 / 512.0;
    deg += if deg < 270.0 { 90.0 } else { -270.0 };
    let r = deg.to_radians();
    (x - side * d * r.cos(), y + side * d * r.sin())
}

/// What the zone told the bot in words, for the message of a step that failed.
pub fn heard(bot: &Bot, id: u16) -> String {
    bot.with_model(|m| {
        format!(
            "me {:?} npc {:?}, carrying {:?}, message ids {:?}, formatted {:?}, texts {:?}",
            (m.me.x, m.me.y, m.me.z, m.me.heading),
            m.spawns.get(&id).map(|s| (s.info.x, s.info.y, s.info.z)),
            m.inv.iter().take(12).collect::<Vec<_>>(),
            m.messages.iter().rev().take(5).collect::<Vec<_>>(),
            m.formatted.iter().rev().take(3).collect::<Vec<_>>(),
            m.texts.iter().rev().take(3).collect::<Vec<_>>()
        )
    })
}

#[cfg(test)]
mod tests {
    use super::{COUNTED_HITS, COUNTED_SPELL, check_counter};
    use eq_bot::diff::Entry;

    fn entry(op: &str, len: usize, put: &[(usize, &[u8])]) -> Entry {
        let mut body = vec![0u8; len];
        for (at, bytes) in put {
            body[*at..*at + bytes.len()].copy_from_slice(bytes);
        }
        Entry {
            link: "zone",
            sent: false,
            op: op.into(),
            body,
        }
    }

    #[test]
    fn every_damaging_swing_takes_one_hit_off_the_counter_and_a_miss_none() {
        let (me, npc) = (5u16, 7u16);
        let swing = |damage: u32| {
            let put: [(usize, &[u8]); 3] = [
                (0, &me.to_le_bytes()),
                (2, &npc.to_le_bytes()),
                (9, &damage.to_le_bytes()),
            ];
            entry("OP_Damage", 27, &put)
        };
        let count = |left: u32| {
            let put: [(usize, &[u8]); 3] = [
                (0, &u32::from(me).to_le_bytes()),
                (15, &COUNTED_SPELL.to_le_bytes()),
                (23, &left.to_le_bytes()),
            ];
            entry("OP_BuffCreate", 30, &put)
        };
        let fade = entry(
            "OP_Buff",
            100,
            &[
                (12, &COUNTED_SPELL.to_le_bytes()),
                (96, &1u32.to_le_bytes()),
            ],
        );
        let mut right = vec![swing(0)];
        for left in (1..COUNTED_HITS).rev() {
            right.extend([count(left), swing(2)]);
        }
        right.extend([fade, swing(2)]);
        assert_eq!(check_counter(&right, me, npc), Ok(1));
        // a first hit the counter did not see
        let mut late = right.clone();
        late.insert(0, swing(2));
        assert!(check_counter(&late, me, npc).is_err());
        // a miss that took one off
        let mut eager = right.clone();
        eager.remove(2);
        assert!(check_counter(&eager, me, npc).is_err());
        // no miss: nothing shown
        assert!(check_counter(&right[1..], me, npc).is_err());
    }
}
