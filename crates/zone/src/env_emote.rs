//! client_packet.cpp `Handle_OP_EnvDamage` and `Handle_OP_Emote` - upstream 1d9cb5c.
//!
//! The client reports the damage it took from lava, drowning, falling and traps; the server applies it
//! (the zone cannot see a fall), so the report is checked before it counts: the packet size, a damage type
//! the client really sends, a damage that did not wrap negative, no falling damage in water, GM and
//! invulnerability, the tutorial and loading zones, and (beyond upstream) no more than one report of a kind
//! every 250 ms, so a script cannot replay the damage of one fall. A report that is refused never heals.
//!
//! Ported too: the character's environment damage modifier and invulnerable-environment flag (Lua only),
//! the fall damage reduction of spell, item and AA bonuses (`ReduceFallDamage`), breaking the invisibility
//! spells on a trap (`common_break_invisible`).

use eq_formulas::combat::DamageHitInfo;
use eq_rof2::ops::*;

use crate::Server;
use crate::inventory::chat_color;

/// `EnvironmentalDamage`
const LAVA: u8 = 250;
const DROWNING: u8 = 251;
const FALLING: u8 = 252;
const TRAP: u8 = 253;
/// `Zones::TUTORIAL`, `Zones::LOAD`
const ZONE_TUTORIAL: u32 = 183;
const ZONE_LOAD: u32 = 184;
/// EnvDamage2_Struct (31 bytes): damage at 6, the type at 22
const ENV_DAMAGE_SIZE: usize = 31;
/// the shortest time between two reports of one kind
const ENV_MIN_GAP_MS: u32 = 250;
/// `SkillHandtoHand`
const SKILL_HAND_TO_HAND: usize = 28;
/// the longest emote the zone sends on (the C++ cuts at 512)
const EMOTE_MAX: usize = 512;

/// the tutorial and the loading zone have no environmental damage
fn no_env_damage_zone(zone_id: u32) -> bool {
    zone_id == ZONE_TUTORIAL || zone_id == ZONE_LOAD
}

fn type_name(t: u8) -> &'static str {
    match t {
        LAVA => "Lava",
        DROWNING => "Drowning",
        FALLING => "Falling",
        TRAP => "Trap",
        _ => "Unknown",
    }
}

impl Server {
    /// `Handle_OP_EnvDamage`
    pub(crate) async fn handle_env_damage(&mut self, id: u16, d: &[u8]) {
        if d.len() != ENV_DAMAGE_SIZE {
            crate::log!(
                Error,
                "Received invalid sized OP_EnvDamage: got [{}], expected [{ENV_DAMAGE_SIZE}]",
                d.len()
            );
            return;
        }
        let kind = d[22];
        let raw = u32::from_le_bytes([d[6], d[7], d[8], d[9]]);
        if !(LAVA..=TRAP).contains(&kind) {
            crate::log!(Debug, "OP_EnvDamage of an unknown type [{kind}] ignored");
            return;
        }
        let modifier = self
            .entity
            .clients
            .get(&id)
            .map_or(0, |c| c.env_damage_mod.0);
        // a damage that wrapped negative (the C++ `damage < 0`) is the fixed 31337
        let mut damage = i64::from(raw as i32);
        // GetEnvironmentDamageModifier: a percent more (or less), in int32 math
        if modifier != 0 {
            let d = raw as i32;
            damage = i64::from(d.wrapping_add(d.wrapping_mul(modifier) / 100));
        }
        if damage < 0 {
            damage = 31337;
        }
        let now = crate::timer::current_time();
        let zone_id = self.zone.as_ref().map_or(0, |z| z.zone_id);
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let slot = usize::from(kind - LAVA);
        if c.env_damage_at[slot] != 0 && now.wrapping_sub(c.env_damage_at[slot]) < ENV_MIN_GAP_MS {
            return;
        }
        c.env_damage_at[slot] = now.max(1);
        if kind == FALLING {
            // no falling damage into water
            let p = eq_map::Vec3::new(c.position[0], c.position[1], c.position[2]);
            let in_water = self
                .zone
                .as_ref()
                .and_then(|z| z.spawns.water.as_ref())
                .is_some_and(|w| w.in_liquid(&p));
            if in_water {
                return;
            }
            // ReduceFallDamage (SE 228): `damage -= damage * mod / 100` on unsigned math
            let m = self.bonus_sum_limit(id, 228, None) as u32;
            let d = damage as u32;
            damage = i64::from(d.wrapping_sub(d.wrapping_mul(m) / 100) as i32);
            if damage < 0 {
                damage = 31337;
            }
            let taken = self.mod_value("GetFallDamage", &[id], |s| {
                vec![
                    ("self", s.mod_mob(id)),
                    ("damage", eq_quest_lua::ModVal::Num(damage as f64)),
                ]
            });
            damage = taken.map_or(damage, |v| v as i64);
        }
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let gm = c.get_gm();
        let protected = gm || c.gminvul;
        if protected {
            let why = if gm {
                "Your GM status"
            } else {
                "Your invulnerability"
            };
            c.message(
                chat_color::RED,
                &format!(
                    "{why} protects you from {damage} points of {} (Type {kind}) damage.",
                    type_name(kind)
                ),
            );
            // the C++ takes a point off so that the client acknowledges
            let hp = c.combat_hp();
            c.set_combat_hp(hp - 1);
            return;
        }
        // GetInvulnerableEnvironmentDamage: a point off for the acknowledgement, nothing more
        if self
            .entity
            .clients
            .get(&id)
            .is_some_and(|c| c.env_damage_mod.1)
        {
            if let Some(c) = self.entity.clients.get_mut(&id) {
                let hp = c.combat_hp();
                c.set_combat_hp(hp - 1);
            }
            return;
        }
        if no_env_damage_zone(zone_id) {
            return;
        }
        let multiplier = f64::from(self.rules.r("Character:EnvironmentDamageMulipliter"));
        let final_damage = (damage as f64 * multiplier) as i64;
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let hp = c.combat_hp() - final_damage;
        c.set_combat_hp(hp);
        if kind == TRAP {
            // BreakInvisibleSpells, hiding and sneaking end
            self.common_break_invisible(id);
            if let Some(c) = self.cl(id) {
                c.combat.sneaking = false;
            }
        }
        self.quest_event_player(
            crate::quest::Event::EnvironmentalDamage,
            id,
            &format!("{damage} {kind} {final_damage}"),
        );
        if hp <= 0 {
            let hit = DamageHitInfo {
                damage_done: 32000,
                skill: SKILL_HAND_TO_HAND,
                ..Default::default()
            };
            self.client_melee_death(id, 0, &hit, None, None).await;
            return;
        }
        let Some(c) = self.cl(id) else { return };
        let health = c.send_hp_update(false);
        self.send_health_to_targeters(id, health);
    }

    /// `Handle_OP_Emote`: Emote_Struct {type, message[1024]}; the text goes to the clients within
    /// `Range:Emote` as "<name><text>" (the client adds the space it wants)
    pub(crate) fn handle_emote(&mut self, id: u16, d: &[u8]) {
        if d.len() != 1028 {
            crate::log!(
                Error,
                "Received invalid sized OP_Emote: got [{}], expected [1028]",
                d.len()
            );
            return;
        }
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let name = crate::npc::remove_numbers(&c.name);
        let mut msg: Vec<u8> = d[4..1027]
            .iter()
            .take_while(|b| **b != 0)
            .copied()
            .collect();
        msg.truncate(EMOTE_MAX);
        let mut p = d[0..4].to_vec();
        p.extend_from_slice(&name);
        p.extend_from_slice(&msg);
        p.push(0);
        let range = self.rules.i("Range:Emote") as f32;
        // QueueCloseClients(.., FilterSocials)
        self.queue_close_filtered(
            id,
            OP_Emote,
            &p,
            true,
            range,
            None,
            crate::filtered_msgs::F_SOCIALS,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState};

    fn world() -> (Server, u16, u16, u16) {
        crate::timer::set_for_test(10_000);
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut ids = vec![];
        for (i, name) in ["Walker", "Near", "Far"].iter().enumerate() {
            let mut c = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
            c.character_id = i as u32 + 1;
            c.name = name.as_bytes().to_vec();
            c.client_state = ClientState::Connected;
            c.items.loaded = true;
            c.max_hp = 1000;
            c.set_combat_hp(1000);
            c.position = if i == 2 {
                [900.0, 0.0, 0.0, 0.0]
            } else {
                [0.0, 0.0, 0.0, 0.0]
            };
            ids.push(s.entity.add_client(c));
        }
        (s, ids[0], ids[1], ids[2])
    }

    fn env(damage: u32, kind: u8) -> Vec<u8> {
        let mut d = vec![0u8; ENV_DAMAGE_SIZE];
        d[6..10].copy_from_slice(&damage.to_le_bytes());
        d[22] = kind;
        d[27] = 0xFF;
        d[28] = 0xFF;
        d
    }

    fn hp(s: &mut Server, id: u16) -> i64 {
        s.cl(id).unwrap().combat_hp()
    }

    /// `Handle_OP_TargetCommand` for somebody who is not there: `MessageString(Chat::Red, DONT_SEE_TARGET)` (303), then
    /// the reject; the Rust zone sent only the reject.
    #[test]
    fn a_target_command_at_nobody_says_it_cannot_see_the_target_and_rejects() {
        use eq_rof2::ops::{OP_SimpleMessage, OP_TargetReject};
        let (mut s, a, b, _) = world();
        s.cl(a).unwrap().outbox.clear();
        s.handle_melee_target(a, eq_rof2::ops::OP_TargetCommand, &65000u32.to_le_bytes());
        let out = &s.cl(a).unwrap().outbox;
        let ops: Vec<_> = out.iter().map(|(o, _)| *o).collect();
        assert_eq!(ops, [OP_SimpleMessage, OP_TargetReject]);
        // SimpleMessage_Struct: string id, color
        assert_eq!(u32::from_le_bytes(out[0].1[0..4].try_into().unwrap()), 303);
        assert_eq!(u32::from_le_bytes(out[0].1[4..8].try_into().unwrap()), 13);
        // somebody in range is simply echoed back
        s.cl(b).unwrap().spawned = true;
        s.cl(a).unwrap().outbox.clear();
        s.handle_melee_target(
            a,
            eq_rof2::ops::OP_TargetCommand,
            &u32::from(b).to_le_bytes(),
        );
        assert_eq!(
            s.cl(a)
                .unwrap()
                .outbox
                .iter()
                .map(|(o, _)| *o)
                .collect::<Vec<_>>(),
            [eq_rof2::ops::OP_TargetCommand]
        );
    }

    /// `Mob::SetTarget` sends `GetTarget()->SendHPUpdate(true)`: a client that is targeted, itself too, gets an OP_HPUpdate of its own
    /// hit points; the same target again changes nothing.
    #[test]
    fn targeting_a_client_sends_that_client_its_hit_points() {
        use eq_rof2::ops::{OP_HPUpdate, OP_TargetMouse};
        let (mut s, a, b, _) = world();
        s.cl(a).unwrap().spawned = true;
        s.cl(b).unwrap().spawned = true;
        let count = |s: &mut Server, id: u16| {
            std::mem::take(&mut s.cl(id).unwrap().outbox)
                .iter()
                .filter(|(o, _)| *o == OP_HPUpdate)
                .count()
        };
        count(&mut s, a);
        count(&mut s, b);
        s.handle_melee_target(a, OP_TargetMouse, &u32::from(b).to_le_bytes());
        assert_eq!(count(&mut s, b), 1, "the target is told its hit points");
        s.handle_melee_target(a, OP_TargetMouse, &u32::from(b).to_le_bytes());
        assert_eq!(count(&mut s, b), 0, "the same target: no change, no update");
        s.handle_melee_target(a, OP_TargetMouse, &u32::from(a).to_le_bytes());
        assert_eq!(count(&mut s, a), 1, "targeting oneself too");
    }

    /// Lava, drowning and falling take the reported damage; the quest event gets the numbers.
    #[tokio::test]
    async fn the_reported_damage_is_taken() {
        let (mut s, a, _, _) = world();
        s.handle_env_damage(a, &env(100, FALLING)).await;
        assert_eq!(hp(&mut s, a), 900);
        s.rules.set("Character:EnvironmentDamageMulipliter", "0.5");
        crate::timer::set_for_test(11_000);
        s.handle_env_damage(a, &env(100, LAVA)).await;
        assert_eq!(hp(&mut s, a), 850);
        assert!(
            s.cl(a)
                .unwrap()
                .outbox
                .iter()
                .any(|(o, _)| *o == OP_HPUpdate)
        );
    }

    /// The script's environment damage modifier (a percent more) and the invulnerable flag (a point, nothing more)
    #[tokio::test]
    async fn the_environment_damage_modifier_and_invulnerable_flag_of_a_script() {
        let (mut s, a, _, _) = world();
        s.quest_mob_set(a, "SetEnvironmentDamageModifier", [50.0, 0.0, 0.0, 0.0]);
        assert_eq!(s.cl(a).unwrap().env_damage_mod.0, 50);
        s.handle_env_damage(a, &env(100, LAVA)).await;
        assert_eq!(hp(&mut s, a), 850);
        s.quest_mob_set(a, "SetEnvironmentDamageModifier", [-50.0, 0.0, 0.0, 0.0]);
        crate::timer::set_for_test(11_000);
        s.handle_env_damage(a, &env(100, LAVA)).await;
        assert_eq!(hp(&mut s, a), 800);
        s.quest_mob_set(a, "SetInvulnerableEnvironmentDamage", [1.0, 0.0, 0.0, 0.0]);
        assert!(s.cl(a).unwrap().env_damage_mod.1);
        crate::timer::set_for_test(12_000);
        s.handle_env_damage(a, &env(100, LAVA)).await;
        assert_eq!(hp(&mut s, a), 799);
    }

    /// ReduceFallDamage (SE 228) takes that percent off a fall.
    #[tokio::test]
    async fn reduce_fall_damage_applies_to_falls_only() {
        let (mut s, a, _, _) = world();
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s.spells
            .insert_for_test(crate::spell_effects::tests::spell(930, 228, 40, 100, false));
        crate::bonus_consumers::tests::put(&mut s, a, 0, 930);
        s.handle_env_damage(a, &env(100, FALLING)).await;
        assert_eq!(hp(&mut s, a), 940);
        s.handle_env_damage(a, &env(100, LAVA)).await;
        assert_eq!(hp(&mut s, a), 840);
    }

    #[tokio::test]
    async fn a_mod_sets_the_fall_damage() {
        let (mut s, a, _, _) = world();
        let lua = "function GetFallDamage(e) return { ignore_default = true, return_value = e.damage / 4 } end";
        let dir = crate::quest::tests::mods_dir("fall", lua);
        crate::quest::tests::start_with_mods(&mut s, &dir);
        s.handle_env_damage(a, &env(100, FALLING)).await;
        assert_eq!(hp(&mut s, a), 975);
        s.handle_env_damage(a, &env(100, LAVA)).await;
        assert_eq!(hp(&mut s, a), 875);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A report of the same kind inside 250 ms is not counted again; another kind is.
    #[tokio::test]
    async fn a_replayed_report_does_not_count_twice() {
        let (mut s, a, _, _) = world();
        s.handle_env_damage(a, &env(100, FALLING)).await;
        s.handle_env_damage(a, &env(100, FALLING)).await;
        assert_eq!(hp(&mut s, a), 900);
        s.handle_env_damage(a, &env(10, DROWNING)).await;
        assert_eq!(hp(&mut s, a), 890);
        crate::timer::set_for_test(10_300);
        s.handle_env_damage(a, &env(100, FALLING)).await;
        assert_eq!(hp(&mut s, a), 790);
    }

    /// Hostile packets: the wrong size, a damage type nobody sends, a wrapped (negative) damage, a GM, an
    /// invulnerable player, the tutorial zone.
    #[tokio::test]
    async fn hostile_reports_are_refused_or_bounded() {
        let (mut s, a, b, _) = world();
        s.handle_env_damage(a, &[0u8; 30]).await;
        s.handle_env_damage(a, &[0u8; 32]).await;
        s.handle_env_damage(a, &env(100, 9)).await;
        s.handle_env_damage(a, &env(100, 254)).await;
        assert_eq!(hp(&mut s, a), 1000);
        // heals never: a damage of zero changes nothing
        s.handle_env_damage(a, &env(0, LAVA)).await;
        assert_eq!(hp(&mut s, a), 1000);
        // a wrapped damage is 31337, which kills at 1000 HP
        crate::timer::set_for_test(12_000);
        s.handle_env_damage(a, &env(u32::MAX, TRAP)).await;
        assert!(s.cl(a).unwrap().combat.dead, "31337 points of damage");
        // an invulnerable player takes a point and no damage
        s.cl(b).unwrap().gminvul = true;
        s.handle_env_damage(b, &env(500, LAVA)).await;
        assert_eq!(hp(&mut s, b), 999);
        s.cl(b).unwrap().gminvul = false;
        assert!(
            no_env_damage_zone(ZONE_TUTORIAL)
                && no_env_damage_zone(ZONE_LOAD)
                && !no_env_damage_zone(2)
        );
    }

    /// A fall that ends in death leaves a dead client, not a negative-HP one that plays on.
    #[tokio::test]
    async fn a_fatal_fall_kills() {
        let (mut s, a, _, _) = world();
        s.handle_env_damage(a, &env(5_000, FALLING)).await;
        assert!(s.cl(a).unwrap().combat.dead);
    }

    /// An emote reaches those within range as "<name><text>", is cut at 512 and ignored at the wrong size.
    #[test]
    fn an_emote_goes_to_those_near() {
        let (mut s, a, b, far) = world();
        let mut d = vec![0u8; 1028];
        d[0..4].copy_from_slice(&0u32.to_le_bytes());
        d[4..4 + 6].copy_from_slice(b" waves");
        s.handle_emote(a, &d);
        let near = &s
            .cl(b)
            .unwrap()
            .outbox
            .iter()
            .find(|(o, _)| *o == OP_Emote)
            .unwrap()
            .1
            .clone();
        assert_eq!(&near[4..], b"Walker waves\0");
        assert!(
            s.cl(far)
                .unwrap()
                .outbox
                .iter()
                .all(|(o, _)| *o != OP_Emote),
            "out of range"
        );
        assert!(
            s.cl(a).unwrap().outbox.iter().all(|(o, _)| *o != OP_Emote),
            "not to oneself"
        );
        // a receiver that hides socials gets no emote
        let before = s.cl(b).unwrap().outbox.len();
        s.cl(b).unwrap().filters[crate::filtered_msgs::F_SOCIALS] = crate::live_opcodes::HIDE;
        s.handle_emote(a, &d);
        assert_eq!(s.cl(b).unwrap().outbox.len(), before);
        s.cl(b).unwrap().filters[crate::filtered_msgs::F_SOCIALS] = crate::live_opcodes::SHOW;
        // a long one is cut
        d[4..1027].fill(b'x');
        s.handle_emote(a, &d);
        let long = s
            .cl(b)
            .unwrap()
            .outbox
            .iter()
            .filter(|(o, _)| *o == OP_Emote)
            .nth(1)
            .unwrap()
            .1
            .clone();
        assert_eq!(long.len(), 4 + 6 + 512 + 1);
        s.handle_emote(a, &d[..10]);
        assert_eq!(
            s.cl(b)
                .unwrap()
                .outbox
                .iter()
                .filter(|(o, _)| *o == OP_Emote)
                .count(),
            2
        );
    }
}
