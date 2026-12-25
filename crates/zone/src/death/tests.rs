/// `Client::SetEXP` tells a GM the experience numbers from status 100 (exp.cpp:869, `AccountStatus::GMAdmin`).
/// Before, from 200.
#[test]
fn a_gm_from_status_100_hears_the_experience_numbers() {
    let (mut s, id, _npc) = crate::spell_effects::tests::zone_fixture();
    for (admin, told) in [(80, false), (100, true)] {
        let c = s.entity.clients.get_mut(&id).unwrap();
        let m = crate::combat::client_mob(c, &s.combat_data, &s.rules);
        let floor = s
            .rules
            .f()
            .exp_for_level(&m, &s.rules.formula, u16::from(c.level));
        (c.admin, c.pp.gm) = (admin, 1);
        c.outbox.clear();
        super::set_exp(
            c,
            &s.combat_data,
            &s.rules,
            u64::from(floor),
            super::EXP_SOURCE_GM,
        );
        let said = c
            .outbox
            .iter()
            .any(|(op, _)| *op == eq_rof2::ops::OP_FormattedMessage);
        assert_eq!(said, told, "status {admin}");
    }
}

/// `Client::SetEXP` (exp.cpp:856-866) does not clamp the bar to the level: experience past the next level's gives more
/// than 330. Before, it was cut to 330.
#[test]
fn the_exp_bar_is_not_clamped_to_the_level() {
    let (mut s, id, _npc) = crate::spell_effects::tests::zone_fixture();
    let data = &s.combat_data;
    let c = &s.entity.clients[&id];
    let m = crate::combat::client_mob(c, data, &s.rules);
    let (f, r) = (s.rules.f(), s.rules.formula_rules());
    let floor = f.exp_for_level(&m, r, u16::from(c.level));
    let next = f.exp_for_level(&m, r, u16::from(c.level) + 1);
    let rules = s.rules.clone();
    let c = s.entity.clients.get_mut(&id).unwrap();
    c.pp.exp = next + (next - floor);
    c.outbox.clear();
    super::send_exp_bar(c, &m, &rules);
    let bar = u32::from_le_bytes(c.outbox[0].1[..4].try_into().unwrap());
    assert_eq!(bar, 660);
}

use super::*;
use eq_formulas::{Formulas, Vanilla};

#[test]
fn an_npc_corpse_is_named_with_its_entity_id() {
    let mut n = Npc::new(
        std::sync::Arc::new(crate::npc_types::NpcType::default()),
        0,
        [0.0; 4],
        None,
    );
    n.name = b"a_rat003".to_vec();
    n.id = 16;
    let p = rename_packet(&n);
    assert!(p[..20].starts_with(b"a_rat's_corpse16\0"));
    assert!(p[64..].starts_with(b"a_rat's_corpse16\0"));
    assert!(p[128..].starts_with(b"a_rat`s_corpse16\0"));
}

#[test]
fn ordinary_melee_death_fields_match_upstream() {
    let hit = DamageHitInfo {
        skill: eq_formulas::mob::skill::ONE_HAND_PIERCING,
        damage_done: 17,
        ..Default::default()
    };
    let packet = death_packet(32, 55, 2, &hit, None, None);
    let (fields, remainder) = packet.as_chunks::<4>();
    assert!(remainder.is_empty());
    let fields: Vec<_> = fields.iter().copied().map(u32::from_le_bytes).collect();
    assert_eq!(fields, [32, 55, 32, 2, u32::MAX, 36, 17, 0]);
}

/// `SpecialAbility::RangedAttackImmunity` (46): an arrow or a thrown weapon takes nothing from the NPC and
/// the damage packet says invulnerable (-5); a sword and an NPC without the ability are as before.
#[tokio::test]
async fn an_npc_immune_to_ranged_attacks_takes_nothing_from_an_arrow() {
    let (mut s, client, npc) = crate::spell_effects::tests::zone_fixture();
    let hp = |s: &Server| s.entity.npcs[&npc].current_hp;
    let full = hp(&s);
    let hit = |skill| DamageHitInfo {
        damage_done: 10,
        skill,
        ..Default::default()
    };
    s.apply_damage(client, npc, &hit(7), None, false).await;
    assert_eq!(hp(&s), full - 10, "an arrow without the ability");
    s.entity.npcs.get_mut(&npc).unwrap().ai.special[46] = 1;
    s.entity.clients.get_mut(&client).unwrap().outbox.clear();
    for skill in [7, 51] {
        s.apply_damage(client, npc, &hit(skill), None, false).await;
    }
    assert_eq!(hp(&s), full - 10, "archery and throwing");
    // CombatDamage_Struct: target u16, source u16, type u8, spell u16, damage i32
    let shown: Vec<i32> = s.entity.clients[&client]
        .outbox
        .iter()
        .filter(|(o, _)| *o == OP_Damage)
        .map(|(_, b)| i32::from_le_bytes([b[7], b[8], b[9], b[10]]))
        .collect();
    assert_eq!(shown, [-5, -5]);
    s.apply_damage(client, npc, &hit(1), None, false).await;
    assert_eq!(hp(&s), full - 20, "a sword");
}

/// `Mob::CommonDamage` (attack.cpp:4489): "let regen handle buff tics unless this tic killed us". The damage of a buff
/// tic sends the client no OP_HPUpdate at once (before, it did); the update still waits for the timer, which sends
/// the own HP as it has changed since the last one. A direct hit sends it at once.
#[tokio::test]
async fn a_buff_tics_damage_sends_the_client_its_hp_later_by_the_timer() {
    let (mut s, client, npc) = crate::spell_effects::tests::zone_fixture();
    let hp_updates = |s: &mut Server| -> usize {
        std::mem::take(&mut s.entity.clients.get_mut(&client).unwrap().outbox)
            .iter()
            .filter(|(o, _)| *o == eq_rof2::ops::OP_HPUpdate)
            .count()
    };
    {
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.max_hp = 100;
        c.set_combat_hp(100);
        c.send_hp_update(true);
    }
    hp_updates(&mut s);
    // a tic of a DoT
    s.apply_spell_damage(npc, client, 10, 777, true).await;
    assert_eq!(hp_updates(&mut s), 0, "no update for a buff tic");
    assert_eq!(s.entity.clients[&client].combat_hp(), 90);
    // what the 2 s timer does in `Client::Process`: the own HP, as it differs from the last one sent
    s.entity
        .clients
        .get_mut(&client)
        .unwrap()
        .send_hp_update(false);
    assert_eq!(hp_updates(&mut s), 1, "the timer sends it");
    // a direct spell hit, not a tic: at once
    s.apply_spell_damage(npc, client, 10, 777, false).await;
    assert_eq!(hp_updates(&mut s), 1, "a direct hit sends it at once");
}

/// `Mob::CommonDamage` of an NPC whose percent changed: `SendHPUpdate(true)` at once, a buff tic's damage too: a pet's owner
/// gets its health (mob.cpp:1588-1600), though it does not target the pet. Before, only whoever targeted the NPC did.
#[tokio::test]
async fn damage_to_a_pet_tells_its_owner_its_health_even_on_a_tic() {
    let (mut s, owner, pet) = crate::spell_effects::tests::zone_fixture();
    s.entity.npcs.get_mut(&pet).unwrap().pet = Some(crate::pets::PetState::new(
        owner,
        b"Owner".to_vec(),
        crate::pets::pet_type::NORMAL,
        0,
        0,
    ));
    let health = |s: &mut Server| {
        let c = s.cl(owner).unwrap();
        let n = c
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_MobHealth)
            .count();
        c.outbox.clear();
        n
    };
    s.cl(owner).unwrap().outbox.clear();
    s.apply_spell_damage(0, pet, 10, 777, true).await;
    assert_eq!(health(&mut s), 1, "a tic's damage: the owner is told");
    s.apply_spell_damage(0, pet, 10, 777, false).await;
    assert_eq!(health(&mut s), 1, "a direct hit");
}

/// `Mob::SendHPUpdate()` without force (the heal, the regen tic of `NPC::Process`): a pet's owner is told when the percent
/// changed and not again while it has not.
#[tokio::test]
async fn an_unforced_npc_hp_update_tells_the_owner_only_when_the_percent_changed() {
    let (mut s, owner, pet) = crate::spell_effects::tests::zone_fixture();
    s.entity.npcs.get_mut(&pet).unwrap().pet = Some(crate::pets::PetState::new(
        owner,
        b"Owner".to_vec(),
        crate::pets::pet_type::NORMAL,
        0,
        0,
    ));
    let health = |s: &mut Server| {
        let c = s.cl(owner).unwrap();
        let n = c
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_MobHealth)
            .count();
        c.outbox.clear();
        n
    };
    s.entity.npcs.get_mut(&pet).unwrap().current_hp = 60;
    s.cl(owner).unwrap().outbox.clear();
    s.npc_hp_update(pet, false);
    assert_eq!(health(&mut s), 1);
    s.npc_hp_update(pet, false);
    assert_eq!(health(&mut s), 0, "the percent is the same");
    s.entity.npcs.get_mut(&pet).unwrap().current_hp = 70;
    s.npc_hp_update(pet, false);
    assert_eq!(health(&mut s), 1);
}

/// `Bot::Damage` ends in `SendHPUpdate()` (bot.cpp:5018-5025) and a bot's own hit sends `SendHPUpdate(true)` (attack.cpp:4489):
/// the bot's owner (not targeting it) is told at once, by a buff tic's damage when the percent changed, and by a hit
/// even when it did not.
#[tokio::test]
async fn a_bots_damage_tells_its_owner_at_once_a_tic_when_the_percent_changed() {
    use crate::bot::spawn::bot_from_data;
    use eq_db_repos::tables::bot_data::BotData;
    let (mut s, owner, _npc) = crate::spell_effects::tests::zone_fixture();
    let row = BotData {
        bot_id: 9,
        owner_id: 42,
        name: "Botty".into(),
        race: 1,
        class_: 1,
        level: 20,
        hp: 100,
        ..Default::default()
    };
    let bot = s.add_bot(bot_from_data(&row, None));
    {
        let n = s.entity.npcs.get_mut(&bot).unwrap();
        n.mob.max_hp = 10_000;
        n.mob.current_hp = 4950;
        n.bot.as_deref_mut().unwrap().owner = Some(owner);
    }
    let health = |s: &mut Server| {
        let c = s.cl(owner).unwrap();
        let n = c
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_MobHealth)
            .count();
        c.outbox.clear();
        n
    };
    s.bot_send_hp_update(bot);
    health(&mut s);
    // a tic that changes the percent (49 to 40): at once
    s.apply_spell_damage(0, bot, 900, 777, true).await;
    assert_eq!(health(&mut s), 1, "a tic, the percent changed");
    // a tic that does not (40 to 40): nothing
    s.apply_spell_damage(0, bot, 1, 777, true).await;
    assert_eq!(health(&mut s), 0, "a tic, the same percent");
    // a hit of its own: forced, the percent the same or not
    s.apply_spell_damage(0, bot, 1, 777, false).await;
    assert_eq!(health(&mut s), 1, "a hit, the same percent");
}

fn bot_with_owner(s: &mut Server, owner: u16, hp: i64) -> u16 {
    use crate::bot::spawn::bot_from_data;
    use eq_db_repos::tables::bot_data::BotData;
    let row = BotData {
        bot_id: 11,
        owner_id: 42,
        name: "Botty".into(),
        race: 1,
        class_: 1,
        level: 20,
        hp: 100,
        ..Default::default()
    };
    let bot = s.add_bot(bot_from_data(&row, None));
    let n = s.entity.npcs.get_mut(&bot).unwrap();
    n.mob.max_hp = 10_000;
    n.mob.current_hp = hp;
    n.bot.as_deref_mut().unwrap().owner = Some(owner);
    bot
}

fn owner_health(s: &mut Server, owner: u16) -> usize {
    let c = s.cl(owner).unwrap();
    let n = c
        .outbox
        .iter()
        .filter(|(op, _)| *op == eq_rof2::ops::OP_MobHealth)
        .count();
    c.outbox.clear();
    n
}

/// `Mob::HealDamage` ends in `SendHPUpdate()` for a bot too (it compares the bot's own last percent): its owner is told
/// when a heal changed the percent, and not by one that did not.
#[tokio::test]
async fn a_healed_bot_tells_its_owner_when_the_percent_changed() {
    let (mut s, owner, _npc) = crate::spell_effects::tests::zone_fixture();
    let bot = bot_with_owner(&mut s, owner, 4950);
    s.bot_send_hp_update(bot);
    owner_health(&mut s, owner);
    s.spell_hit_points(0, bot, 900, 777, false).await;
    assert_eq!(
        owner_health(&mut s, owner),
        1,
        "a heal that changed the percent"
    );
    s.spell_hit_points(0, bot, 1, 777, false).await;
    assert_eq!(owner_health(&mut s, owner), 0, "a heal of the same percent");
}

/// `Merc::GetOwner()` is the owning client: the pet block of `SendHPUpdate` sends it the merc's health (mob.cpp:1603).
#[tokio::test]
async fn a_mercs_owner_is_told_its_health() {
    let (mut s, owner, npc) = crate::spell_effects::tests::zone_fixture();
    {
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.merc = Some(Box::new(crate::merc::MercState {
            owner,
            ..Default::default()
        }));
        n.max_hp = 1000;
        n.current_hp = 500;
    }
    owner_health(&mut s, owner);
    s.merc_send_hp_update(npc);
    assert_eq!(
        owner_health(&mut s, owner),
        1,
        "the owner, not targeting it"
    );
    s.merc_send_hp_update(npc);
    assert_eq!(owner_health(&mut s, owner), 0, "the percent is the same");
}

/// A merc has one `last_hp_percent` in the C++: damage sends `SendHPUpdate(true)`, and the timer's unforced call afterwards
/// (merc.cpp:908-910) says nothing as the percent is the same. Before, the merc's own copy was not set by the damage.
#[tokio::test]
async fn a_mercs_timer_update_after_damage_sends_nothing() {
    let (mut s, owner, npc) = crate::spell_effects::tests::zone_fixture();
    {
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.merc = Some(Box::new(crate::merc::MercState {
            owner,
            ..Default::default()
        }));
        n.max_hp = 1000;
        n.current_hp = 1000;
    }
    s.merc_send_hp_update(npc);
    owner_health(&mut s, owner);
    s.apply_spell_damage(0, npc, 100, 777, false).await;
    assert_eq!(owner_health(&mut s, owner), 1, "the damage tells the owner");
    s.merc_send_hp_update(npc);
    assert_eq!(
        owner_health(&mut s, owner),
        0,
        "the timer at the same percent"
    );
}

/// SE_Duration_HP_Pct of a buff (spell_effects.cpp:4189): `Damage(this, amt, 0, SkillEvocation, false)` is not a tic, so
/// the client's own HP update goes out with it. Before, it waited for the timer.
#[tokio::test]
async fn the_percent_damage_of_a_buff_sends_the_hp_update_at_once() {
    let (mut s, client, _npc) = crate::spell_effects::tests::zone_fixture();
    {
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.max_hp = 100;
        c.set_combat_hp(100);
        c.send_hp_update(true);
    }
    let mut sp = crate::spell_effects::tests::spell(110, 524, -10, 100, false);
    sp.formula.target_type = 6;
    s.spells.insert_for_test(sp.clone());
    let mob = s.spell_mob(client).unwrap();
    s.land_spell(client, client, &mob, &sp).await;
    s.entity.clients.get_mut(&client).unwrap().outbox.clear();
    crate::timer::set_for_test(6001);
    s.process_spell_ticks().await;
    let sent = s.entity.clients[&client]
        .outbox
        .iter()
        .filter(|(op, _)| *op == eq_rof2::ops::OP_HPUpdate)
        .count();
    assert!(s.entity.clients[&client].combat_hp() < 100);
    assert_eq!(sent, 1);
}

/// `Mob::CommonDamage`: a hit on an invulnerable NPC (SetInvul) or one under Divine Aura does nothing, and the
/// attacker is shown the invulnerable hit (-5).
#[tokio::test]
async fn a_hit_on_an_invulnerable_mob_shows_as_one() {
    let (mut s, client, npc) = crate::spell_effects::tests::zone_fixture();
    let full = s.entity.npcs[&npc].current_hp;
    let hit = DamageHitInfo {
        damage_done: 10,
        skill: 1,
        ..Default::default()
    };
    let shown = |s: &Server| -> Vec<i32> {
        s.entity.clients[&client]
            .outbox
            .iter()
            .filter(|(o, _)| *o == OP_Damage)
            .map(|(_, b)| i32::from_le_bytes([b[7], b[8], b[9], b[10]]))
            .collect()
    };
    s.entity.npcs.get_mut(&npc).unwrap().invulnerable = true;
    s.entity.clients.get_mut(&client).unwrap().outbox.clear();
    s.apply_damage(client, npc, &hit, None, false).await;
    assert_eq!(s.entity.npcs[&npc].current_hp, full);
    assert_eq!(shown(&s), [-5]);
    let n = s.entity.npcs.get_mut(&npc).unwrap();
    n.invulnerable = false;
    n.buffs.divine_aura = true;
    s.entity.clients.get_mut(&client).unwrap().outbox.clear();
    s.apply_damage(client, npc, &hit, None, false).await;
    assert_eq!(s.entity.npcs[&npc].current_hp, full);
    assert_eq!(shown(&s), [-5]);
}

/// `Mob::CommonDamage`: a hit wakes a mezzed NPC (the mez buff fades, "%1 has been awakened by %2." to the
/// players near it) and ends the attacker's sneaking.
#[tokio::test]
async fn a_hit_wakes_a_mezzed_npc_and_ends_sneaking() {
    let (mut s, client, npc) = crate::spell_effects::tests::zone_fixture();
    let mut mez = crate::spell_effects::tests::spell(352, 31, 60, 10, true);
    mez.formula.no_resist = 1;
    mez.formula.max_value[0] = 60;
    s.spells.insert_for_test(mez.clone());
    let m = s.spell_mob(client).unwrap();
    s.land_spell(client, npc, &m, &mez).await;
    assert!(s.entity.npcs[&npc].buffs.mezzed, "mezzed");
    s.entity.clients.get_mut(&client).unwrap().combat.sneaking = true;
    s.entity.clients.get_mut(&client).unwrap().outbox.clear();
    let hit = DamageHitInfo {
        damage_done: 5,
        skill: 1,
        ..Default::default()
    };
    s.apply_damage(client, npc, &hit, None, false).await;
    assert!(!s.entity.npcs[&npc].buffs.mezzed, "awake");
    let c = &s.entity.clients[&client];
    assert!(!c.combat.sneaking);
    let awakened = c.outbox.iter().any(|(o, p)| {
        *o == OP_FormattedMessage
            && p.len() > 12
            && u32::from_le_bytes(p[4..8].try_into().unwrap()) == 9037
    });
    assert!(awakened);
    // BuffFadeBySlot SE_Mez: the Standing animation (14, 100) unfreezes it
    let standing = c.outbox.iter().any(|(o, p)| {
        *o == OP_SpawnAppearance
            && p.len() >= 8
            && u16::from_le_bytes([p[0], p[1]]) == npc
            && u16::from_le_bytes([p[2], p[3]]) == 14
            && u32::from_le_bytes(p[4..8].try_into().unwrap()) == 100
    });
    assert!(standing);
}

/// The kill belongs to the party with the most damage together: two grouped players with 30 each
/// beat a lone player with 40 (before: the lone player, the single highest entry), and a raid's
/// members count together the same way.
#[test]
fn the_kill_belongs_to_the_party_with_the_most_damage_together() {
    use crate::client::{Client, ClientState, ConnState};
    use crate::groups::{Group, GroupMember};
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    let mut ids = vec![];
    for name in ["Lone", "Bee", "Cee", "Dee"] {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = name.as_bytes().to_vec();
        c.character_id = ids.len() as u32 + 1;
        ids.push(s.entity.add_client(c));
    }
    let (lone, bee, cee, dee) = (ids[0], ids[1], ids[2], ids[3]);
    let mut hate = crate::hate_list::HateList::default();
    hate.add(bee, 1, 30);
    hate.add(lone, 1, 40);
    hate.add(cee, 1, 30);
    // nobody grouped: the highest entry
    assert_eq!(s.hate_damage_top(&hate), Some(lone));
    let mut g = Group::new(1, "Bee".into());
    for (i, n) in ["Bee", "Cee", "Away"].iter().enumerate() {
        g.members.push(GroupMember {
            name: (*n).into(),
            character_id: i as u32 + 2,
            is_merc: false,
            roles: 0,
        });
    }
    s.groups.groups.insert(1, g);
    // 60 together: the later of the two entries (>=)
    assert_eq!(s.hate_damage_top(&hate), Some(cee));
    // the lone player out-damages the group
    hate.add(lone, 0, 21);
    assert_eq!(s.hate_damage_top(&hate), Some(lone));
    // in a raid with a member who did 1 more: 62 against 60
    let mut r = crate::raids::Raid::new(7, "Lone");
    for n in ["Lone", "Dee"] {
        r.members.push(crate::raids::RaidMember {
            name: n.into(),
            ..Default::default()
        });
    }
    s.raids.raids.insert(7, r);
    hate.add(lone, 0, -21);
    hate.add(dee, 1, 22);
    assert_eq!(s.hate_damage_top(&hate), Some(dee));
}

/// `GetDamageTopOnHateList` with a bot in the group: the group's total counts the bot's damage too
/// (`GetTotalGroupDamage`), and of equal totals the later entry wins, so a bot later on the list takes the kill
/// and the kill is credited through `exp_credit_of` (the bot's owner, while the bot is in its group).
#[test]
fn a_bot_counts_in_its_groups_damage_and_can_take_the_kill() {
    use crate::client::{Client, ClientState, ConnState};
    use crate::groups::{Group, GroupMember};
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.name = b"Owner".to_vec();
    let owner = s.entity.add_client(c);
    let row = eq_db_repos::tables::bot_data::BotData {
        bot_id: 7,
        owner_id: 1,
        name: "Botty".into(),
        race: 1,
        class_: 1,
        level: 10,
        ..Default::default()
    };
    let bot = s.add_bot(crate::bot::spawn::bot_from_data(&row, None));
    let mut g = Group::new(1, "Owner".into());
    for (i, n) in ["Owner", "Botty"].iter().enumerate() {
        g.members.push(GroupMember {
            name: (*n).into(),
            character_id: i as u32,
            is_merc: false,
            roles: 0,
        });
    }
    s.groups.groups.insert(1, g);
    let mut hate = crate::hate_list::HateList::default();
    hate.add(owner, 1, 10);
    hate.add(bot, 1, 5);
    // 15 together for each: the later entry, the bot
    assert_eq!(s.hate_damage_top(&hate), Some(bot));
    // the bot first: the client
    let mut hate = crate::hate_list::HateList::default();
    hate.add(bot, 1, 5);
    hate.add(owner, 1, 10);
    assert_eq!(s.hate_damage_top(&hate), Some(owner));
    // the kill of the bot goes to its owner while the bot is in its group, to nobody when it is not
    s.rules.set("Bots:Enabled", "true");
    s.entity
        .npcs
        .get_mut(&bot)
        .unwrap()
        .bot
        .as_deref_mut()
        .unwrap()
        .owner = Some(owner);
    assert_eq!(s.exp_credit_of(bot), owner);
    s.groups.groups.clear();
    assert_eq!(s.exp_credit_of(bot), 0);
}

/// `NPC::Death` with `NPC:EnableMeritBasedFaction`: `SetFactionLevel` for every member of the killer's group
/// (attack.cpp:2735), not only the killer. Before, only the killer got the faction hits.
#[tokio::test]
async fn merit_based_faction_reaches_the_killers_group() {
    use crate::client::{Client, ClientState, ConnState};
    use crate::groups::{Group, GroupMember};
    use crate::itest::{dead_db, server, test_zone_row};
    use crate::npc_types::NpcType;
    use std::sync::Arc;

    let (mut s, _) = server(0, dead_db(), vec![test_zone_row()]);
    s.rules.set("NPC:EnableMeritBasedFaction", "true");
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    let mut ids = vec![];
    for (i, name) in ["Kil", "Mate"].iter().enumerate() {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = name.as_bytes().to_vec();
        c.character_id = i as u32 + 1;
        ids.push(s.entity.add_client(c));
    }
    let mut g = Group::new(1, "Kil".into());
    for (i, n) in ["Kil", "Mate"].iter().enumerate() {
        g.members.push(GroupMember {
            name: (*n).into(),
            character_id: i as u32 + 1,
            is_merc: false,
            roles: 0,
        });
    }
    s.groups.groups.insert(1, g);
    let cd = Arc::make_mut(&mut s.combat_data);
    cd.factions.insert(
        291,
        eq_formulas::faction::Faction {
            base: 0,
            min: -2000,
            max: 2000,
            mods: Default::default(),
        },
    );
    cd.npc_faction_entries.insert(
        5,
        vec![
            eq_db_repos::tables::npc_faction_entries::NpcFactionEntries {
                npc_faction_id: 5,
                faction_id: 291,
                value: -10,
                npc_value: 0,
                temp: 0,
            },
        ],
    );
    let mut t = NpcType::default();
    t.combat.faction = 5;
    let mut npc = Npc::new(Arc::new(t), 0, [0.0; 4], None);
    npc.id = 2000;
    npc.combat.hate.add(ids[0], 10, 10);
    s.entity.npcs.insert(2000, npc.into());
    let hit = DamageHitInfo {
        damage_done: 1_000_000,
        ..Default::default()
    };
    s.apply_melee_damage(ids[0], 2000, &hit).await;
    let mate = &s.entity.clients[&ids[1]];
    let name = b"Faction291";
    assert!(
        mate.outbox
            .iter()
            .any(|(_, b)| b.windows(name.len()).any(|w| w == name)),
        "the group mate hears of the faction hit"
    );
}

/// `NPC::Death` (attack.cpp:2657): the faction hits of a kill are skipped for a charmed NPC (`!IsCharmed()`).
/// Before, killing a charmed NPC gave the faction hits of its kind.
#[tokio::test]
async fn a_charmed_npc_gives_no_faction_hits() {
    use crate::client::{Client, ClientState, ConnState};
    use crate::itest::{dead_db, server, test_zone_row};
    use crate::npc_types::NpcType;
    use std::sync::Arc;

    let mut heard = vec![];
    for charmed in [false, true] {
        let (mut s, _) = server(0, dead_db(), vec![test_zone_row()]);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = b"Kil".to_vec();
        c.character_id = 1;
        let id = s.entity.add_client(c);
        let cd = Arc::make_mut(&mut s.combat_data);
        cd.factions.insert(
            291,
            eq_formulas::faction::Faction {
                base: 0,
                min: -2000,
                max: 2000,
                mods: Default::default(),
            },
        );
        cd.npc_faction_entries.insert(
            5,
            vec![
                eq_db_repos::tables::npc_faction_entries::NpcFactionEntries {
                    npc_faction_id: 5,
                    faction_id: 291,
                    value: -10,
                    npc_value: 0,
                    temp: 0,
                },
            ],
        );
        let mut t = NpcType::default();
        t.combat.faction = 5;
        let mut npc = Npc::new(Arc::new(t), 0, [0.0; 4], None);
        npc.id = 2000;
        npc.combat.hate.add(id, 10, 10);
        if charmed {
            npc.pet = Some(crate::pets::PetState::new(
                id,
                "Kil".into(),
                crate::pets::pet_type::CHARMED,
                0,
                0,
            ));
        }
        s.entity.npcs.insert(2000, npc.into());
        let hit = DamageHitInfo {
            damage_done: 1_000_000,
            ..Default::default()
        };
        s.apply_melee_damage(id, 2000, &hit).await;
        let name = b"Faction291";
        heard.push(
            s.entity.clients[&id]
                .outbox
                .iter()
                .any(|(_, b)| b.windows(name.len()).any(|w| w == name)),
        );
    }
    assert_eq!(heard, [true, false]);
}

#[tokio::test]
async fn client_death_stops_combat_and_sends_bind_transfer() {
    use crate::client::{Client, ClientState, ConnState};
    use crate::itest::{dead_db, server, test_zone_row};
    use crate::npc_types::NpcType;
    use std::sync::Arc;

    let (mut s, _) = server(0, dead_db(), vec![test_zone_row()]);
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.current_hp = 5;
    c.pp.binds[0].zone_id = 2;
    c.pp.binds[0].x = 10.0;
    c.combat.auto_attack = true;
    c.combat.target = Some(2);
    let client = s.entity.add_client(c);
    let mut npc = Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None);
    npc.id = 2;
    npc.combat.hate.add(client, 10, 0);
    npc.combat.target = Some(client);
    s.entity.npcs.insert(2, npc.into());

    for (damage_done, remaining) in [(5, 0), (1, -1), (9, -10)] {
        let hit = DamageHitInfo {
            damage_done,
            ..Default::default()
        };
        s.apply_melee_damage(2, client, &hit).await;
        let c = &s.entity.clients[&client];
        assert_eq!(c.combat_hp(), remaining);
        assert!(!c.combat.dead);
        assert!(s.entity.npcs[&2].combat.hate.contains(client));
    }
    let hit = DamageHitInfo {
        damage_done: 1,
        ..Default::default()
    };
    s.apply_melee_damage(2, client, &hit).await;
    let c = &s.entity.clients[&client];
    assert_eq!(c.combat_hp(), -500);
    assert!(c.combat.dead && !c.combat.auto_attack);
    assert_eq!(c.combat.target, None);
    assert_eq!(c.position[0], 10.0);
    assert_eq!(s.entity.npcs[&2].combat.hate.target(), None);
    // the NPC that hit the player counts it in at once (OP_RestState 1, before the death: hate_list.cpp:250,
    // client.cpp:5408) and out when the player leaves its hate list (OP_RestState 0 and the rest timer)
    let rest: Vec<_> = c
        .outbox
        .iter()
        .filter(|(op, _)| *op == OP_RestState)
        .collect();
    assert_eq!(
        rest.len(),
        2,
        "{:?}",
        c.outbox.iter().map(|(o, _)| *o).collect::<Vec<_>>()
    );
    assert_eq!(rest[0].1, vec![1u8]);
    assert_eq!((rest[1].1.len(), rest[1].1[0]), (5, 0));
    let ops: Vec<_> = c
        .outbox
        .iter()
        .map(|&(op, _)| op)
        .filter(|op| *op != OP_RestState)
        .collect();
    assert!(ops.ends_with(&[OP_BecomeCorpse, OP_Death, OP_ZonePlayerToBind]));
    // the packet carries the bind point (x, y, z, heading) like ZonePC's
    let (_, body) = c
        .outbox
        .iter()
        .rfind(|(op, _)| *op == OP_ZonePlayerToBind)
        .unwrap();
    assert_eq!(body[4..8], 10.0f32.to_le_bytes());
    assert_eq!(body[8..12], 0.0f32.to_le_bytes());
}

/// `Client::Death`: a client that became an NPC (`IsBecomeNPC`) loses no experience when killed, any other
/// player does. Before, it lost it too.
#[tokio::test]
async fn a_become_npc_client_loses_no_experience_at_death() {
    use crate::client::{Client, ClientState, ConnState};
    use crate::itest::{dead_db, server, test_zone_row};
    use crate::npc_types::NpcType;
    use std::sync::Arc;

    let mut left = vec![];
    for npc_cap in [None, Some(30)] {
        let (mut s, _) = server(0, dead_db(), vec![test_zone_row()]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.level = 20;
        c.pp.level = 20;
        c.class_ = 1;
        c.pp.race = 1;
        c.current_hp = 1;
        c.become_npc = npc_cap;
        c.pp.binds[0].zone_id = 2;
        let m = crate::combat::client_mob(&c, &s.combat_data, &s.rules);
        c.pp.exp = s.rules.f().exp_for_level(&m, &s.rules.formula, 20) + 200_000;
        let client = s.entity.add_client(c);
        let mut npc = Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None);
        npc.id = 2;
        s.entity.npcs.insert(2, npc.into());
        let hit = DamageHitInfo {
            damage_done: 50,
            ..Default::default()
        };
        s.apply_melee_damage(2, client, &hit).await;
        let after = s.entity.clients.values().next().unwrap().pp.exp;
        left.push(after);
    }
    let (plain, kept) = (left[0], left[1]);
    assert!(plain < kept, "{plain} vs {kept}");
}

/// A death that leaves a corpse gives the client a new entity id (the corpse keeps the old one). What
/// the zone keeps for the client by id goes with it: its quest entity variables, its last proximity
/// place and its AFK state.
#[tokio::test]
async fn what_is_kept_by_entity_id_follows_a_client_through_its_death() {
    use crate::client::{Client, ClientState, ConnState};
    use crate::itest::{dead_db, server, test_zone_row};
    use crate::npc_types::NpcType;
    use std::sync::Arc;

    let (mut s, _) = server(0, dead_db(), vec![test_zone_row()]);
    s.rules.set("Character:LeaveNakedCorpses", "true");
    s.rules.set("Character:EnableAutoAFK", "true");
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.character_id = 9;
    c.current_hp = 1;
    let old = s.entity.add_client(c);
    let mut npc = Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None);
    npc.id = 900;
    s.entity.npcs.insert(900, npc.into());
    s.quest_prox
        .npc_vars
        .insert((old, "flag".into()), "set".into());
    s.quest_prox
        .npc_vars
        .insert((900, "flag".into()), "npc".into());
    s.quest_proximity_update(old, [1.0, 2.0, 3.0]);
    // (the /afk toggle is throttled to one in 250 ms)
    crate::timer::set_for_test(10_000);
    s.reset_afk_timer(old);
    crate::timer::set_for_test(11_000);
    s.afk_appearance(old, 1);
    assert!(s.entity.clients[&old].is_afk);

    let hit = DamageHitInfo {
        damage_done: 5000,
        ..Default::default()
    };
    s.apply_melee_damage(900, old, &hit).await;
    assert!(
        !s.entity.clients.contains_key(&old),
        "the corpse keeps the id"
    );
    let new = *s.entity.clients.keys().next().unwrap();
    assert!(s.entity.clients[&new].combat.dead);
    let var = |s: &Server, id: u16| {
        s.quest_prox
            .npc_vars
            .get(&(id, "flag".to_string()))
            .cloned()
    };
    assert_eq!(var(&s, new).as_deref(), Some("set"));
    assert_eq!(var(&s, old), None, "the corpse starts with no variables");
    assert_eq!(var(&s, 900).as_deref(), Some("npc"));
    assert!(s.afk.states.contains_key(&new) && !s.afk.states.contains_key(&old));
    // the /afk toggle of the client still finds its state: off again
    crate::timer::set_for_test(12_000);
    s.afk_appearance(new, 0);
    assert!(!s.entity.clients[&new].is_afk);
}

#[tokio::test]
async fn client_died_hook_sees_the_player_and_the_killer() {
    use crate::client::{Client, ClientState, ConnState};
    use crate::itest::{dead_db, server, test_zone_row};
    use crate::npc_types::NpcType;
    use std::sync::{Arc, Mutex};

    struct Seen(Mutex<Vec<(u16, Option<u16>)>>);
    impl crate::hooks::ZoneHooks for Seen {
        fn client_died<'a>(
            &'a self,
            _z: &'a mut Server,
            client: u16,
            killer: Option<u16>,
        ) -> crate::hooks::Fut<'a, bool> {
            self.0.lock().unwrap().push((client, killer));
            Box::pin(async { true })
        }
    }
    let seen = Arc::new(Seen(Mutex::new(vec![])));
    let (mut s, _) = server(0, dead_db(), vec![test_zone_row()]);
    s.hooks = seen.clone();
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.current_hp = 1;
    let client = s.entity.add_client(c);
    let mut npc = Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None);
    npc.id = 2;
    s.entity.npcs.insert(2, npc.into());
    let hit = DamageHitInfo {
        damage_done: 600,
        ..Default::default()
    };
    s.apply_melee_damage(2, client, &hit).await;
    assert_eq!(*seen.0.lock().unwrap(), vec![(client, Some(2))]);
    // the hook took the death over: no respawn to the bind point
    assert!(
        s.entity.clients[&client]
            .outbox
            .iter()
            .all(|&(op, _)| op != OP_ZonePlayerToBind)
    );
}

/// `NPC::Death` (the XP path): the killer's `TrySpellOnKill` runs after a solo award only for a kill that is not
/// gray, and not for a player's pet that died. Before, a gray kill and a pet's death ran it too.
#[tokio::test]
async fn a_gray_solo_kill_has_no_kill_shot_of_its_own() {
    use crate::client::Client;
    use crate::itest::{dead_db, server, test_zone_row};
    use crate::npc_types::NpcType;
    use std::sync::Arc;
    let (mut s, _) = server(0, dead_db(), vec![test_zone_row()]);
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.level = 10;
    let client = s.entity.add_client(c);
    let npc = |level| {
        Npc::new(
            Arc::new(NpcType {
                level,
                ..Default::default()
            }),
            0,
            [0.0; 4],
            None,
        )
    };
    assert!(s.kill_exp_spell_on_kill(client, client, &npc(10)));
    assert!(!s.kill_exp_spell_on_kill(client, client, &npc(1)), "gray");
}

/// A solo kill tells the kill_exp hook the con level it paid at; a gray kill does not
#[tokio::test]
async fn kill_exp_hook_hears_of_a_paid_kill() {
    use crate::client::Client;
    use crate::itest::{dead_db, server, test_zone_row};
    use crate::npc_types::NpcType;
    use std::sync::{Arc, Mutex};

    struct Seen(Mutex<Vec<(u16, u8, i32)>>);
    impl crate::hooks::ZoneHooks for Seen {
        fn kill_exp<'a>(
            &'a self,
            _z: &'a mut Server,
            client: u16,
            consider: u8,
            xp_rate: i32,
        ) -> crate::hooks::Fut<'a, ()> {
            self.0.lock().unwrap().push((client, consider, xp_rate));
            Box::pin(async {})
        }
    }
    let seen = Arc::new(Seen(Mutex::new(vec![])));
    let (mut s, _) = server(0, dead_db(), vec![test_zone_row()]);
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    s.hooks = seen.clone();
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.level = 10;
    c.class_ = 1;
    c.race = 1;
    c.pp.race = 1;
    c.pp.level = 10;
    c.pp.level2 = 10;
    c.exp_enabled = true;
    c.data_loaded = true;
    let client = s.entity.add_client(c);
    // the gray kill first: a paid kill may change the client's level
    for level in [1, 10] {
        let npc = Npc::new(
            Arc::new(NpcType {
                level,
                ..Default::default()
            }),
            0,
            [0.0; 4],
            None,
        );
        s.award_kill_exp(client, &npc).await;
    }
    // the even con (white) is heard, the gray one is not
    assert_eq!(
        *seen.0.lock().unwrap(),
        vec![(client, con::WHITE as u8, 100)]
    );
}

/// The Lua mods' experience hooks (LuaMod::GetEXPForLevel, GetRequiredAAExperience, GetExperienceForKill,
/// SetEXP, SetAAEXP): the level table and the AA point size are the mods', and a kill's new experience is
/// what SetEXP returns (it sees the kill's source and the experience before).
#[tokio::test]
async fn lua_mods_set_the_experience() {
    use crate::client::Client;
    use crate::itest::{dead_db, server, test_zone_row};
    use crate::npc_types::NpcType;
    use std::sync::Arc;

    let (mut s, _) = server(0, dead_db(), vec![test_zone_row()]);
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    let dir = crate::quest::tests::mods_dir(
        "exp",
        "function GetEXPForLevel(e) return { IgnoreDefault = true, ReturnValue = e.level * 1000 } end
             function GetRequiredAAExperience(e) return { IgnoreDefault = true, ReturnValue = 777 } end
             function GetExperienceForKill(e)
               return { IgnoreDefault = true, ReturnValue = 1234 + e.other:GetLevel() }
             end
             function SetEXP(e)
               if e.exp_source ~= 2 or e.is_rezz_exp or e.current_exp ~= 10000 then return end
               return { ignore_default = true, return_value = 10000 + 4242 }
             end
             function SetAAEXP(e) return { ignore_default = false, return_value = 1 } end",
    );
    crate::quest::tests::start_with_mods(&mut s, &dir);
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.level = 10;
    c.class_ = 1;
    c.race = 1;
    c.pp.race = 1;
    c.pp.level = 10;
    c.pp.level2 = 10;
    c.pp.exp = 10_000;
    c.exp_enabled = true;
    c.data_loaded = true;
    let client = s.entity.add_client(c);
    let m = crate::combat::client_mob(&s.entity.clients[&client], &s.combat_data, &s.rules);
    let (f, r) = (s.rules.f(), &s.rules.formula);
    assert_eq!(f.exp_for_level(&m, r, 5), 5000);
    assert_eq!(f.required_aa_experience(&m, r), 777);
    let npc = Npc::new(
        Arc::new(NpcType {
            level: 10,
            ..Default::default()
        }),
        0,
        [0.0; 4],
        None,
    );
    s.award_kill_exp(client, &npc).await;
    let c = &s.entity.clients[&client];
    assert_eq!((c.pp.exp, c.level), (14_242, 14));
}

/// `Client::AddEXP(.., conlevel, resexp)` (lua_client.cpp:281): resurrection experience skips the multipliers of
/// `CalculateExp` (exp.cpp:402), the experience of the plain call goes through them.
#[tokio::test]
async fn resurrection_experience_skips_the_exp_multipliers() {
    use crate::client::Client;
    use crate::itest::{dead_db, server, test_zone_row};

    let (mut s, _) = server(0, dead_db(), vec![test_zone_row()]);
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    s.rules.set("Character:ExpMultiplier", "2.0");
    s.zone.as_mut().unwrap().newzone_data.zone_exp_multiplier = 1.0;
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.level = 10;
    c.class_ = 1;
    c.race = 1;
    c.pp.race = 1;
    c.pp.level = 10;
    c.pp.level2 = 10;
    c.pp.exp = 10_000;
    c.epp.perAA = 0;
    c.exp_enabled = true;
    c.data_loaded = true;
    let client = s.entity.add_client(c);
    let exp = |s: &crate::Server| s.entity.clients[&client].pp.exp;
    s.client_add_exp_rez(client, 1000, 0xFF, EXP_SOURCE_QUEST, false)
        .await;
    let plain = exp(&s) - 10_000;
    let before = exp(&s);
    s.client_add_exp_rez(client, 1000, 0xFF, EXP_SOURCE_QUEST, true)
        .await;
    let rez = exp(&s) - before;
    assert_eq!(rez, 1000, "resurrection experience is the raw amount");
    // doubled by the multiplier, and the 5% of a warrior (Character:UseRaceClassExpBonuses)
    assert_eq!(plain, 2100, "the plain call goes through the multipliers");
}

/// `Client::AddEXP(source, ..)`: Lua mods see the `ExpSource` the caller gave: Quest (0), LDoNChest (5), Task (6),
/// not one derived from the con level. Before, a chest and a task read as Quest or Kill.
#[tokio::test]
async fn lua_mods_see_the_exp_source_of_the_caller() {
    use crate::client::Client;
    use crate::itest::{dead_db, server, test_zone_row};

    let (mut s, _) = server(0, dead_db(), vec![test_zone_row()]);
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    let dir = crate::quest::tests::mods_dir(
        "expsource",
        "function GetEXPForLevel(e) return { IgnoreDefault = true, ReturnValue = e.level * 1000 } end
             function SetEXP(e)
               return { ignore_default = true, return_value = 10000 + e.exp_source * 100 }
             end",
    );
    crate::quest::tests::start_with_mods(&mut s, &dir);
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.level = 10;
    c.class_ = 1;
    c.race = 1;
    c.pp.race = 1;
    c.pp.level = 10;
    c.pp.level2 = 10;
    c.exp_enabled = true;
    c.data_loaded = true;
    let client = s.entity.add_client(c);
    for (source, con) in [
        (EXP_SOURCE_QUEST, 0xFF),
        (EXP_SOURCE_LDON_CHEST, 3),
        (EXP_SOURCE_TASK, 0xFF),
    ] {
        s.entity.clients.get_mut(&client).unwrap().pp.exp = 10_000;
        s.client_add_exp_con(client, 1, con, source).await;
        assert_eq!(
            { s.entity.clients[&client].pp.exp },
            10_000 + u32::from(source) * 100,
            "source {source}"
        );
    }
}

/// attack.cpp:2969 `WipeHateList()` at the end of `NPC::Death`: an engaged NPC runs `AI_Event_NoLongerEngaged`, whose two
/// draws (the walking timer, the last fighting delay) are in the seeded sequence even though the NPC is gone.
#[tokio::test]
async fn an_engaged_npc_that_dies_makes_the_no_longer_engaged_draws() {
    use crate::client::Client;
    use crate::itest::{dead_db, server};
    use crate::npc_types::NpcType;
    use std::sync::Arc;

    let (mut s, _) = server(0, dead_db(), vec![]);
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    let log = Arc::new(std::sync::Mutex::new(vec![]));
    s.zone.as_mut().unwrap().spawns.random = Box::new(crate::random::Recorded(log.clone()));
    let c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    let id = s.entity.add_client(c);
    let npc = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
    let n = s.entity.npcs.get_mut(&npc).unwrap();
    n.current_hp = 1;
    n.combat.hate.add(id, 1, 1);
    let hit = DamageHitInfo {
        damage_done: 1,
        ..Default::default()
    };
    s.apply_melee_damage(id, npc, &hit).await;
    let draws = log.lock().unwrap().clone();
    assert!(draws.contains(&(3000, 20000)), "{draws:?}");
    assert!(s.entity.corpses.contains_key(&npc));
}

#[tokio::test]
async fn npc_death_clears_limit_and_position_without_freeing_corpse_id() {
    use crate::client::Client;
    use crate::itest::{dead_db, server};
    use crate::npc_types::NpcType;
    use std::sync::Arc;

    let (mut s, _) = server(0, dead_db(), vec![]);
    let c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    let id = s.entity.add_client(c);
    let npc = Npc::new(
        Arc::new(NpcType {
            spawn_limit: 1,
            ..Default::default()
        }),
        0,
        [0.0; 4],
        None,
    );
    let npc = s.add_npc(npc);
    s.npcs.limits.insert(npc, (17, 24));
    let n = s.entity.npcs.get_mut(&npc).unwrap();
    n.current_hp = 1;
    n.combat.hate.add(id, 1, 1);
    s.entity
        .clients
        .get_mut(&id)
        .unwrap()
        .last_seen_mob_position
        .insert(npc, [0.0; 4]);
    let hit = DamageHitInfo {
        damage_done: 1,
        ..Default::default()
    };
    s.apply_melee_damage(id, npc, &hit).await;
    assert!(crate::spawngroup::limit_check_type(&s.npcs.limits, 24, 1));
    assert!(
        !s.entity.clients[&id]
            .last_seen_mob_position
            .contains_key(&npc)
    );
    assert!(s.entity.corpses.contains_key(&npc));
    assert!(!s.entity.free_ids.contains(&npc));
}

/// `NPC::Death` -> `RemoveFromTargets` -> `Mob::RemoveFromHateList` -> `SetTarget(nullptr)` for each client that had the
/// NPC targeted (a client's hate list is empty): the corpse takes the NPC's id, and nobody may keep it as a target.
#[tokio::test]
async fn a_client_that_had_a_dying_npc_targeted_has_no_target_after_it() {
    use crate::client::Client;
    use crate::itest::{dead_db, server};
    use crate::npc_types::NpcType;
    use std::sync::Arc;

    let (mut s, _) = server(0, dead_db(), vec![]);
    let mut killer = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    killer.name = b"Killer".to_vec();
    let killer = s.entity.add_client(killer);
    let mut watcher = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    watcher.name = b"Watcher".to_vec();
    let watcher = s.entity.add_client(watcher);
    let npc = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
    let n = s.entity.npcs.get_mut(&npc).unwrap();
    n.current_hp = 1;
    n.combat.hate.add(killer, 1, 1);
    for c in [killer, watcher] {
        s.entity.clients.get_mut(&c).unwrap().combat.target = Some(npc);
    }
    let hit = DamageHitInfo {
        damage_done: 1,
        ..Default::default()
    };
    s.apply_melee_damage(killer, npc, &hit).await;
    assert!(s.entity.corpses.contains_key(&npc));
    for c in [killer, watcher] {
        assert_eq!(s.entity.clients[&c].combat.target, None, "client {c}");
    }
}

/// A one hit kill: the killer is on the NPC's hate list for the length of one call, and upstream counts it in at
/// once (`HateList::AddEntToHateList` -> `IncrementAggroCount`: OP_RestState 1) and out when the NPC object goes
/// (`~NPC` -> `DecrementAggroCount`: OP_RestState 0 and the rest timer), then `Mob::~Mob` sends OP_DeleteSpawn for
/// the id 0 `NPC::Death` gave it (attack.cpp:2859, mob.cpp:556). DIFF_DEATH.md: the C++ sent all three on every
/// kill, the Rust zone none of them when the NPC died before its next AI cycle.
#[tokio::test]
async fn a_one_hit_kill_raises_and_lowers_the_combat_indicator_and_sends_the_id_zero_delete() {
    use crate::client::Client;
    use crate::itest::{dead_db, server};
    use crate::npc_types::NpcType;
    use std::sync::Arc;

    let (mut s, _) = server(0, dead_db(), vec![]);
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = crate::client::ClientState::Connected;
    let id = s.entity.add_client(c);
    let npc = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
    let n = s.entity.npcs.get_mut(&npc).unwrap();
    n.current_hp = 1;
    n.combat.hate.add(id, 1, 1);
    s.entity.clients.get_mut(&id).unwrap().outbox.clear();
    let hit = DamageHitInfo {
        damage_done: 1,
        ..Default::default()
    };
    s.apply_melee_damage(id, npc, &hit).await;
    let c = &s.entity.clients[&id];
    let ops: Vec<_> = c.outbox.iter().map(|(op, _)| *op).collect();
    let at = |op| {
        ops.iter()
            .position(|o| *o == op)
            .unwrap_or_else(|| panic!("no {op:?} in {ops:?}"))
    };
    let rest: Vec<&Vec<u8>> = c
        .outbox
        .iter()
        .filter(|(op, _)| *op == OP_RestState)
        .map(|(_, b)| b)
        .collect();
    // up before the death, down (0, then the 4 byte rest timer) after it
    assert_eq!(rest.len(), 2, "{ops:?}");
    assert_eq!(rest[0], &vec![1u8]);
    assert_eq!((rest[1].len(), rest[1][0]), (5, 0));
    let first_rest = ops.iter().position(|o| *o == OP_RestState).unwrap();
    assert!(first_rest < at(OP_Death));
    let zero = c
        .outbox
        .iter()
        .filter(|(op, _)| *op == OP_DeleteSpawn)
        .map(|(_, b)| b.clone())
        .collect::<Vec<_>>();
    assert_eq!(zero, vec![vec![0u8, 0, 0, 0, 1]]);
    assert_eq!({ s.entity.clients[&id].vitals.aggro_count }, 0);
}

/// NPC::Death only makes a corpse when the top damage dealer (GetHateDamageTop) is a client
/// or a client's pet: `#kill` of an NPC nobody fought (empty hate list) leaves none, as in
/// upstream (attack.cpp:2549, 2791).
#[tokio::test]
async fn an_npc_nobody_fought_leaves_no_corpse() {
    use crate::itest::{dead_db, server};
    use crate::npc_types::NpcType;
    use std::sync::Arc;

    let (mut s, _) = server(0, dead_db(), vec![]);
    let npc = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
    let hit = DamageHitInfo::default();
    s.npc_death(npc, npc, &hit, None, None).await;
    assert!(!s.entity.npcs.contains_key(&npc), "the NPC is gone");
    assert!(!s.entity.corpses.contains_key(&npc), "and left no corpse");
}

/// `Mob::Kill` is `Death(this, 0, SPELL_UNKNOWN, HandtoHand)`: the packet names the mob its own killer, no spell
/// (`IsValidSpell` is false for SPELL_UNKNOWN), the hand to hand damage type and no damage.
#[test]
fn a_kill_without_a_valid_spell_sends_the_skill_damage_type() {
    let hit = DamageHitInfo {
        skill: 28,
        ..Default::default()
    };
    let p = death_packet(3, 3, 0, &hit, Some(0xFFFF), None);
    let word = |i: usize| u32::from_le_bytes(p[i * 4..i * 4 + 4].try_into().unwrap());
    assert_eq!((word(0), word(1), word(2)), (3, 3, 3));
    assert_eq!(word(4), u32::MAX, "spell_id");
    assert_eq!(word(5), 4, "attack_skill is the hand to hand damage type");
    assert_eq!(word(6), 0, "damage");
    assert_eq!(death_packet(3, 3, 0, &hit, None, None), p);
}

/// The OP_Death of a buff tic's kill (attack.cpp:1879-1890): no spell id on the wire; the spell damage type for a Tiger Claw or a
/// damage discipline (`tick` = Some(false)) and the skill's damage type for the rest; a spell that is no tic names itself.
#[test]
fn the_death_packet_of_a_buff_tic_names_no_spell() {
    let hit = DamageHitInfo {
        skill: 28,
        ..Default::default()
    };
    let word = |p: &[u8], i: usize| u32::from_le_bytes(p[i * 4..i * 4 + 4].try_into().unwrap());
    let direct = death_packet(3, 3, 0, &hit, Some(5), None);
    assert_eq!((word(&direct, 4), word(&direct, 5)), (5, 0xe7));
    let tiger_claw = death_packet(3, 3, 0, &hit, Some(5), Some(false));
    assert_eq!(
        (word(&tiger_claw, 4), word(&tiger_claw, 5)),
        (u32::MAX, 0xe7)
    );
    let plain = death_packet(3, 3, 0, &hit, Some(5), Some(true));
    assert_eq!((word(&plain, 4), word(&plain, 5)), (u32::MAX, 4));
}

#[test]
fn crossing_level_boundary_applies_set_level() {
    use crate::client::Client;
    let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
    s.rules.set("Character:ExperiencePercentCapPerKill", "-1");
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.level = 1;
    c.class_ = 1;
    c.race = 1;
    c.pp.race = 1;
    c.pp.level = 1;
    c.pp.level2 = 1;
    let m = client_mob(&c, &s.combat_data, &s.rules);
    let threshold = Vanilla.exp_for_level(&m, &s.rules.formula, 2);
    c.pp.exp = threshold - 1;
    let npc = eq_formulas::Mob {
        is_npc: true,
        level: 1,
        ..Default::default()
    };
    assert!(apply_kill_exp(
        &mut c,
        &s.combat_data,
        &s.rules,
        &ExpZone::default(),
        &npc,
        0,
        Default::default(),
    ));
    assert!(c.pp.exp >= threshold);
    // SetLevel applies: the level, the profile and the points follow (5 per level)
    let profile_level = c.pp.level;
    assert_eq!((c.level, profile_level, c.pp.level2), (2, 2, 2));
    assert!(c.outbox.iter().any(|(op, _)| *op == OP_LevelUpdate));
    // the bar is re-based on the new level
    let packet = c.outbox.iter().find(|(op, _)| *op == OP_ExpUpdate).unwrap();
    assert!(u32::from_le_bytes(packet.1[..4].try_into().unwrap()) < 330);
}

/// exp.cpp:823 calls `SetLevel` before 848 `m_pp.exp = set_exp`, so the `exp` of the `OP_LevelUpdate` of a level
/// gained is `330 * (old exp - exp of the new level, as an unsigned 32 bit number) / (next - new level)`: the
/// differential run (DIFF_DEATH.md) saw 1123969 from a character that was 41,500 short of the new level.
#[test]
fn the_level_update_of_a_level_gained_is_made_from_the_experience_before_the_gain() {
    use crate::client::Client;
    let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
    s.rules.set("Character:ExperiencePercentCapPerKill", "-1");
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.level = 20;
    c.class_ = 1;
    c.race = 1;
    c.pp.race = 1;
    c.pp.level = 20;
    c.pp.level2 = 20;
    let m = client_mob(&c, &s.combat_data, &s.rules);
    let f = |l| Vanilla.exp_for_level(&m, &s.rules.formula, l);
    let (floor, next) = (f(21), f(22));
    let before = floor - 41_500;
    c.pp.exp = before;
    set_exp(
        &mut c,
        &s.combat_data,
        &s.rules,
        u64::from(floor + 10_000),
        EXP_SOURCE_KILL,
    );
    assert_eq!(c.level, 21);
    assert_eq!({ c.pp.exp }, floor + 10_000);
    let lu = c
        .outbox
        .iter()
        .find(|(op, _)| *op == OP_LevelUpdate)
        .unwrap();
    let want = (330.0 * (before.wrapping_sub(floor) as f32 / (next - floor) as f32)) as u32;
    assert_eq!(u32::from_le_bytes(lu.1[8..12].try_into().unwrap()), want);
    assert!(
        want > 1_000_000,
        "the wrapped difference, not a percentage: {want}"
    );
}

/// `Client::SetEXP` (exp.cpp:693-715) works the level out from the experience whatever the character was: a level 6
/// character that has the experience of level 2 (4265, what a differential run made of a character set to level 6 with no
/// experience, after its first kill) is level 2 after the next `SetEXP`, the experience bar and the level update included.
#[test]
fn a_character_with_too_little_experience_for_its_level_drops_to_the_level_it_is_worth() {
    let (s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
    let mut c = level_client(&s, 6);
    c.pp.level2 = 6;
    let m = client_mob(&c, &s.combat_data, &s.rules);
    let f = |l| Vanilla.exp_for_level(&m, &s.rules.formula, l);
    assert!(
        f(2) <= 4265 && 4265 < f(3),
        "4265 is level 2's: {} {}",
        f(2),
        f(3)
    );
    set_exp(&mut c, &s.combat_data, &s.rules, 4265, EXP_SOURCE_KILL);
    assert_eq!(c.level, 2);
    assert_eq!({ c.pp.exp }, 4265);
    assert!(c.outbox.iter().any(|(op, _)| *op == OP_LevelUpdate));
}

/// `Client::SetEXP` (exp.cpp:~850): a player who ends below level 51 has the AA exp percentage turned off.
/// Before, a death that dropped a level 51 player to 50 left the slider on.
#[test]
fn dropping_below_level_51_turns_the_aa_slider_off() {
    use crate::client::Client;
    let (s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.class_ = 1;
    c.race = 1;
    c.pp.race = 1;
    c.level = 51;
    c.pp.level = 51;
    c.epp.perAA = 50;
    let m = client_mob(&c, &s.combat_data, &s.rules);
    let base = Vanilla.exp_for_level(&m, &s.rules.formula, 51);
    c.pp.exp = base;
    set_exp(
        &mut c,
        &s.combat_data,
        &s.rules,
        u64::from(base) - 1,
        EXP_SOURCE_DEATH,
    );
    assert_eq!(c.level, 50);
    assert_eq!({ c.epp.perAA }, 0);
}

fn level_client(s: &crate::Server, level: u8) -> crate::client::Client {
    let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.class_ = 1;
    c.race = 1;
    c.pp.race = 1;
    c.level = level;
    c.pp.level = u32::from(level);
    c
}

/// `Client::SetEXP` (exp.cpp:~800): a player over the max level with `Character:KeepLevelOverMax` keeps the
/// level and the experience goes to the start of the next level. Before, the experience was first cut to the
/// start of the level after the max level.
#[test]
fn keep_level_over_max_keeps_the_next_levels_exp() {
    let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
    s.rules.set("Character:MaxLevel", "60");
    s.rules.set("Character:MaxExpLevel", "0");
    s.rules.set("Character:KeepLevelOverMax", "true");
    let mut c = level_client(&s, 65);
    let m = client_mob(&c, &s.combat_data, &s.rules);
    let f = |l| Vanilla.exp_for_level(&m, &s.rules.formula, l);
    c.pp.exp = f(65);
    set_exp(
        &mut c,
        &s.combat_data,
        &s.rules,
        u64::from(f(65)) + 10,
        EXP_SOURCE_KILL,
    );
    assert_eq!(c.level, 65);
    assert_eq!({ c.pp.exp }, f(66));
}

/// `Client::SetEXP`: `uint8 max_level = RuleI(Character, MaxExpLevel) + 1` wraps, so MaxExpLevel 255 means
/// "unset" and the MaxLevel rule applies. Before, the max level was 256 and the player kept levelling.
#[test]
fn max_exp_level_255_wraps_to_the_max_level_rule() {
    let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
    s.rules.set("Character:MaxLevel", "60");
    s.rules.set("Character:MaxExpLevel", "255");
    let mut c = level_client(&s, 59);
    let m = client_mob(&c, &s.combat_data, &s.rules);
    let f = |l| Vanilla.exp_for_level(&m, &s.rules.formula, l);
    c.pp.exp = f(59);
    set_exp(
        &mut c,
        &s.combat_data,
        &s.rules,
        u64::from(f(65)),
        EXP_SOURCE_KILL,
    );
    assert_eq!(c.level, 59);
    assert_eq!({ c.pp.exp }, f(61));
}

#[test]
fn kill_exp_bonus_percent_adds_a_share_of_the_gain() {
    use crate::client::Client;
    let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
    s.rules.set("Character:ExperiencePercentCapPerKill", "-1");
    let npc = eq_formulas::Mob {
        is_npc: true,
        level: 1,
        ..Default::default()
    };
    let mut gains = vec![];
    for pct in [0, 100] {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.level = 1;
        c.class_ = 1;
        c.race = 1;
        c.pp.race = 1;
        c.pp.level = 1;
        c.pp.level2 = 1;
        let z = ExpZone::default();
        assert!(apply_kill_exp(
            &mut c,
            &s.combat_data,
            &s.rules,
            &z,
            &npc,
            pct,
            Default::default()
        ));
        gains.push(c.pp.exp);
    }
    assert!(gains[0] > 0 && gains[1] > gains[0], "{gains:?}");
}

/// Character:EnableCharacterEXPMods: the character's modifier scales the kill experience
#[test]
fn the_character_exp_modifier_scales_kill_exp() {
    use crate::client::Client;
    let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
    s.rules.set("Character:ExperiencePercentCapPerKill", "-1");
    s.rules.set("Character:EnableCharacterEXPMods", "true");
    let npc = eq_formulas::Mob {
        is_npc: true,
        level: 1,
        ..Default::default()
    };
    let mut gains = vec![];
    for m in [1.0, 2.0] {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        (c.level, c.class_, c.race, c.pp.race) = (1, 1, 1, 1);
        (c.pp.level, c.pp.level2) = (1, 1);
        c.exp_mod = (1.0, m);
        let z = ExpZone::default();
        assert!(apply_kill_exp(
            &mut c,
            &s.combat_data,
            &s.rules,
            &z,
            &npc,
            0,
            Default::default()
        ));
        gains.push(c.pp.exp);
    }
    assert_eq!(gains[1], gains[0] * 2, "{gains:?}");
}

#[test]
fn kill_exp_mods_scale_the_gain_within_the_percent_cap_and_replace_the_aa_cap() {
    use crate::client::Client;
    use crate::hooks::KillExpMods;
    let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
    s.rules.set("Character:ExperiencePercentCapPerKill", "-1");
    s.rules.set("AA:ExpPerPoint", "1000000");
    s.rules.set("AA:ModernAAScalingEnabled", "false");
    let npc = eq_formulas::Mob {
        is_npc: true,
        level: 51,
        ..Default::default()
    };
    let kill = |s: &crate::Server, mods: KillExpMods| {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 1;
        c.race = 1;
        c.pp.race = 1;
        c.level = 51;
        c.pp.level = 51;
        c.epp.perAA = 50;
        let m = client_mob(&c, &s.combat_data, &s.rules);
        let base = Vanilla.exp_for_level(&m, &s.rules.formula, 51);
        c.pp.exp = base;
        assert!(apply_kill_exp(
            &mut c,
            &s.combat_data,
            &s.rules,
            &ExpZone::default(),
            &npc,
            0,
            mods,
        ));
        (u64::from(c.pp.exp - base), u64::from(c.pp.expAA))
    };
    let (xp, aa) = kill(&s, KillExpMods::default());
    assert!(xp > 0 && aa > 0, "{xp} {aa}");
    let triple = KillExpMods {
        multiplier: 3.0,
        aa_cap: None,
    };
    let (xp3, aa3) = kill(&s, triple);
    assert!(xp3 >= 3 * xp - 1 && xp3 <= 3 * xp + 1, "{xp} {xp3}");
    assert!(aa3 >= 3 * aa - 1 && aa3 <= 3 * aa + 1, "{aa} {aa3}");
    // the fork's cap replaces AA:MaxAAEXPPerKill and is raised by the multiplier
    s.rules.set("AA:MaxAAEXPPerKill", "1");
    let capped = KillExpMods {
        multiplier: 3.0,
        aa_cap: Some(10),
    };
    assert_eq!(kill(&s, capped).1, 30);
    // a negative cap caps nothing
    let uncapped = KillExpMods {
        multiplier: 1.0,
        aa_cap: Some(-5),
    };
    assert_eq!(kill(&s, uncapped).1, aa);
    // the multiplied gain stays within the percent cap of a level
    s.rules.set("Character:ExperiencePercentCapPerKill", "0");
    assert_eq!(kill(&s, triple).0, 0);
}

#[test]
fn solo_aa_gain_converts_points_and_resets_invalid_low_level_allocation() {
    use crate::client::Client;
    let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
    s.rules.set("AA:ExpPerPoint", "100");
    s.rules.set("AA:MaxAAEXPPerKill", "10");
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.class_ = 1;
    c.race = 1;
    c.pp.race = 1;
    c.level = 51;
    c.pp.level = 51;
    c.epp.perAA = 100;
    c.pp.expAA = 95;
    let m = client_mob(&c, &s.combat_data, &s.rules);
    c.pp.exp = Vanilla.exp_for_level(&m, &s.rules.formula, 51);
    let npc = eq_formulas::Mob {
        is_npc: true,
        level: 51,
        ..Default::default()
    };
    assert!(apply_kill_exp(
        &mut c,
        &s.combat_data,
        &s.rules,
        &ExpZone::default(),
        &npc,
        0,
        Default::default(),
    ));
    let (points, xp) = (c.pp.aapoints, c.pp.expAA);
    assert_eq!((points, xp), (1, 5));
    assert!(c.outbox.iter().any(|(op, _)| *op == OP_AAExpUpdate));
    // the quest events: one AA point, and the AA experience went from 95 to 5 (an unsigned change)
    let events: Vec<_> = c
        .pending_events
        .iter()
        .map(|(e, d)| (e.id(), d.clone()))
        .collect();
    assert_eq!(
        events,
        vec![
            (106, 5u32.wrapping_sub(95).to_string()),
            (105, "1".to_string())
        ]
    );

    c.level = 50;
    c.pp.level = 50;
    let m = client_mob(&c, &s.combat_data, &s.rules);
    c.pp.exp = Vanilla.exp_for_level(&m, &s.rules.formula, 50);
    assert!(apply_kill_exp(
        &mut c,
        &s.combat_data,
        &s.rules,
        &ExpZone::default(),
        &npc,
        0,
        Default::default(),
    ));
    let (points, xp, percent) = (c.pp.aapoints, c.pp.expAA, c.epp.perAA);
    assert_eq!((points, xp, percent), (1, 0, 0));
}

/// At `AA:UnusedAAPointCap` with AA experience banked, AA_CAP is said for the kill that added something and not
/// again. Before, every later kill repeated it.
#[test]
fn the_point_cap_is_told_once_while_the_banked_experience_stays() {
    use crate::client::Client;
    let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
    s.rules.set("AA:ExpPerPoint", "100");
    s.rules.set("AA:UnusedAAPointCap", "1");
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.class_ = 1;
    c.race = 1;
    c.pp.race = 1;
    c.level = 51;
    c.pp.level = 51;
    c.epp.perAA = 100;
    c.pp.aapoints = 1;
    c.pp.expAA = 40;
    let m = client_mob(&c, &s.combat_data, &s.rules);
    c.pp.exp = Vanilla.exp_for_level(&m, &s.rules.formula, 51);
    let npc = eq_formulas::Mob {
        is_npc: true,
        level: 51,
        ..Default::default()
    };
    for _ in 0..2 {
        apply_kill_exp(
            &mut c,
            &s.combat_data,
            &s.rules,
            &ExpZone::default(),
            &npc,
            0,
            Default::default(),
        );
    }
    assert_eq!((c.pp.aapoints, c.pp.expAA), (1, 40));
    let told = c
        .outbox
        .iter()
        .filter(|(_, b)| b.windows(4).any(|w| w == 1000u32.to_le_bytes()))
        .count();
    assert_eq!(told, 1);
    // a bank of more than a point (AA:ExpPerPoint lowered since it was kept) buys nothing at the cap
    c.pp.expAA = 250;
    apply_kill_exp(
        &mut c,
        &s.combat_data,
        &s.rules,
        &ExpZone::default(),
        &npc,
        0,
        Default::default(),
    );
    assert_eq!((c.pp.aapoints, c.pp.expAA), (1, 250));
    // below the cap again, the bank buys up to the cap and no more: the rest is still there after the next kill
    c.pp.aapoints = 0;
    for _ in 0..2 {
        apply_kill_exp(
            &mut c,
            &s.combat_data,
            &s.rules,
            &ExpZone::default(),
            &npc,
            0,
            Default::default(),
        );
    }
    assert_eq!({ c.pp.aapoints }, 1);
    assert!({ c.pp.expAA } >= 150);
}

/// Under a point cap the bank and the points never lose experience: a kill buys up to the cap and the rest
/// stays banked, over several kills with a point spent. Before, a kill bought points past the cap and the next
/// kill clamped them away.
#[test]
fn experience_past_the_point_cap_is_never_lost() {
    use crate::client::Client;
    let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
    s.rules.set("AA:ExpPerPoint", "100");
    s.rules.set("AA:UnusedAAPointCap", "1");
    let fresh = |bank| {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        (c.class_, c.race, c.pp.race, c.level, c.pp.level) = (1, 1, 1, 51, 51);
        (c.epp.perAA, c.pp.expAA) = (100, bank);
        let m = client_mob(&c, &s.combat_data, &s.rules);
        c.pp.exp = Vanilla.exp_for_level(&m, &s.rules.formula, 51);
        c
    };
    let mut c = fresh(90);
    let npc = eq_formulas::Mob {
        is_npc: true,
        level: 51,
        ..Default::default()
    };
    let kill = |c: &mut Client| {
        apply_kill_exp(
            c,
            &s.combat_data,
            &s.rules,
            &ExpZone::default(),
            &npc,
            0,
            Default::default(),
        );
    };
    let total = |c: &Client, spent: u32| (c.pp.aapoints + spent) * 100 + c.pp.expAA;
    // what one kill is worth, seen with no point to reach
    let mut probe = fresh(0);
    kill(&mut probe);
    let one = total(&probe, 0);
    assert!(one >= 110, "a kill is worth {one}");
    kill(&mut c);
    assert_eq!(total(&c, 0), 90 + one);
    kill(&mut c);
    assert_eq!(total(&c, 0), 90 + one, "at the cap");
    // a point is spent and AA experience turned on again (the cap turns it off)
    c.pp.aapoints -= 1;
    c.epp.perAA = 100;
    kill(&mut c);
    assert_eq!(total(&c, 1), 90 + 2 * one);
    // far past the cap, as after a reset handed back 800 spent points: nothing is taken and nothing gained
    let mut c = fresh(90);
    c.pp.aapoints = 800;
    for _ in 0..3 {
        kill(&mut c);
        assert_eq!((c.pp.aapoints, c.pp.expAA, c.epp.perAA), (800, 90, 0));
        c.epp.perAA = 100;
    }
    // all 800 spent: the kills after count again
    c.pp.aapoints = 0;
    kill(&mut c);
    assert_eq!(total(&c, 800), 800 * 100 + 90 + one);
}

#[test]
fn npc_death_flow_fits_a_1mb_stack() {
    crate::itest::small_stack(
        1 << 20,
        npc_death_clears_limit_and_position_without_freeing_corpse_id,
    );
}

/// NPC::Death's corpse gate (attack.cpp:2780-2850) and its loot rights, by the mob with the top damage: the pet of a
/// client's pet leaves a corpse nobody may loot; a client's pet and a client's swarm pet leave one the client may
/// loot; a swarm pet of a client's pet leaves none (its swarm owner is no client and it has no owner of its own);
/// a swarm pet that dies leaves none.
#[tokio::test]
async fn the_corpse_gate_follows_the_top_damage_dealer() {
    use crate::client::Client;
    use crate::itest::{dead_db, server};
    use crate::npc_types::NpcType;
    use std::sync::Arc;

    let (mut s, _) = server(0, dead_db(), vec![]);
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.character_id = 77;
    let owner = s.entity.add_client(c);
    let mk = |s: &mut crate::Server| {
        s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None))
    };
    let pet1 = mk(&mut s);
    s.entity.npcs.get_mut(&pet1).unwrap().pet = Some(crate::pets::PetState::new(
        owner,
        b"Owner".to_vec(),
        0,
        0,
        0,
    ));
    let pet2 = mk(&mut s);
    s.entity.npcs.get_mut(&pet2).unwrap().pet =
        Some(crate::pets::PetState::new(pet1, b"pet".to_vec(), 0, 0, 0));
    let swarm = |s: &mut crate::Server, of: u16| {
        let id = mk(s);
        s.entity.npcs.get_mut(&id).unwrap().swarm = Some(crate::pet_kinds::SwarmInfo {
            owner: of,
            owner_bonus: Default::default(),
            duration: crate::timer::Timer::new(60_000),
            target: 0,
        });
        id
    };
    // a bot of the client (in no group: no XP, but the client's bot still leaves its client the loot)
    let bot = {
        let row = eq_db_repos::tables::bot_data::BotData {
            bot_id: 7,
            owner_id: 77,
            name: "Botty".into(),
            race: 1,
            class_: 1,
            level: 20,
            ..Default::default()
        };
        let mut b = crate::bot::spawn::bot_from_data(&row, None);
        b.bot.as_deref_mut().unwrap().owner = Some(owner);
        s.add_bot(b)
    };
    let swarm_of_client = swarm(&mut s, owner);
    let swarm_of_pet = swarm(&mut s, pet1);
    let hit = DamageHitInfo {
        damage_done: 1,
        ..Default::default()
    };
    // killer, a corpse, who may loot it
    let cases = [
        (pet1, true, 77u32),
        (pet2, true, 0),
        (bot, true, 77),
        (swarm_of_client, true, 77),
        (swarm_of_pet, false, 0),
    ];
    for (killer, corpse, looter) in cases {
        let victim = mk(&mut s);
        let n = s.entity.npcs.get_mut(&victim).unwrap();
        n.current_hp = 1;
        n.combat.hate.add(killer, 1, 1);
        s.apply_melee_damage(killer, victim, &hit).await;
        assert_eq!(
            s.entity.corpses.contains_key(&victim),
            corpse,
            "killer {killer}"
        );
        if let Some(c) = s.entity.corpses.get(&victim) {
            assert_eq!(c.loot.allowed_looters[0], looter, "killer {killer}");
        }
    }
    // a swarm pet that dies leaves no corpse, whoever killed it
    let n = s.entity.npcs.get_mut(&swarm_of_client).unwrap();
    n.current_hp = 1;
    n.combat.hate.add(owner, 1, 1);
    s.apply_melee_damage(owner, swarm_of_client, &hit).await;
    assert!(!s.entity.corpses.contains_key(&swarm_of_client));
}

/// `NPC::Death`'s XP path: a group's split (`Group::SplitExp`, exp.cpp:1126) refuses only a dead NPC owned by a
/// client, so a bot's dead pet still pays the group; a solo kill (`!GetOwner()->IsOfClientBot()`, attack.cpp:2752)
/// refuses the pet of a bot too. Before, a bot's pet paid nobody.
#[tokio::test]
async fn the_dead_pet_of_a_bot_pays_a_group_but_not_a_solo_killer() {
    use crate::leadership_tests::fixture;
    use crate::npc_types::NpcType;
    use std::sync::Arc;
    let row = eq_db_repos::tables::bot_data::BotData {
        bot_id: 7,
        owner_id: 1,
        name: "Botty".into(),
        race: 1,
        class_: 1,
        level: 20,
        hp: 500,
        ..Default::default()
    };
    // (grouped, the owner: a bot, a client, or none, whether the kill pays)
    for (grouped, owner_is_bot, pays) in [
        (true, Some(true), true),
        (true, Some(false), false),
        (false, Some(true), false),
        (false, Some(false), false),
        (true, None, true),
        (false, None, true),
    ] {
        let (mut s, [lead, bee, _], _) = fixture();
        if !grouped {
            s.groups.groups.clear();
        }
        let owner = match owner_is_bot {
            Some(true) => Some(s.add_bot(crate::bot::spawn::bot_from_data(&row, None))),
            Some(false) => Some(lead),
            None => None,
        };
        let mut n = Npc::new(
            Arc::new(NpcType {
                level: 20,
                combat: crate::combat_data::NpcCombatData {
                    kill_exp_mod: 100,
                    ..Default::default()
                },
                ..Default::default()
            }),
            0,
            [0.0; 4],
            None,
        );
        n.pet = owner.map(|owner| {
            crate::pets::PetState::new(
                owner,
                b"Owner".to_vec(),
                crate::pets::pet_type::NORMAL,
                0,
                0,
            )
        });
        assert_eq!(
            s.kill_pays_exp(lead, &n),
            pays,
            "grouped {grouped}, owner is a bot {owner_is_bot:?}"
        );
        // a split's TrySpellOnKill has no owner check; a solo kill's refuses the pet of a client or a bot (an NPC with no owner pays and rolls)
        assert_eq!(
            s.kill_exp_spell_on_kill(lead, lead, &n),
            grouped || pays,
            "grouped {grouped}, owner is a bot {owner_is_bot:?}: the kill's spell"
        );
        // the group pays every member that is near
        if grouped && pays {
            let before = s.entity.clients[&bee].pp.exp;
            s.award_kill_exp(lead, &n).await;
            assert!(s.entity.clients[&bee].pp.exp > before);
        }
    }
}

/// `NPC::Death`: the AfterDeath emote and the adventure kill count belong to the corpse block (attack.cpp:2841,
/// 2924-2935), so a merchant without `Merchant:AllowCorpse`, or a pet, that dies has its OnDeath emote only and counts
/// for no adventure; an ordinary NPC has both. Before, the AfterDeath emote followed the merchant rule only (a pet
/// had it), and every kill a client got counted.
#[tokio::test]
async fn a_death_without_a_corpse_has_no_after_death_emote_and_no_adventure_count() {
    use crate::npc_emotes::{EMOTE_AFTER_DEATH, EMOTE_ON_DEATH};
    use crate::npc_types::NpcType;
    use eq_formulas::combat::DamageHitInfo;
    use std::sync::Arc;
    for (class_, owned, corpse) in [(41, false, false), (1, true, false), (1, false, true)] {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let row = |event, text: &str| crate::npc_emotes::NpcEmote {
            emoteid: 7,
            event,
            typ: 0,
            text: text.into(),
        };
        s.zone.as_mut().unwrap().spawns.npc_emotes = vec![
            row(EMOTE_AFTER_DEATH, "after"),
            row(EMOTE_ON_DEATH, "ondeath"),
        ];
        // a kill adventure of 5, none counted yet
        let mut adv = vec![0u8; 18];
        adv[6..10].copy_from_slice(&5u32.to_le_bytes());
        adv[10..14].copy_from_slice(&2u32.to_le_bytes());
        s.adv_data = Some(adv);
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = crate::client::ClientState::Connected;
        c.conn_state = crate::client::ConnState::ClientConnectFinished;
        c.name = b"Hero".to_vec();
        c.current_hp = 100;
        c.max_hp = 100;
        let cid = s.entity.add_client(c);
        let mut n = Npc::new(
            Arc::new(NpcType {
                name: "a_gnoll".into(),
                class_,
                level: 10,
                emoteid: 7,
                ..Default::default()
            }),
            0,
            [0.0; 4],
            None,
        );
        n.max_hp = 100;
        n.current_hp = 100;
        n.combat.hate.add(cid, 1, 1);
        if owned {
            // an NPC's pet leaves no corpse (`HasOwner()`)
            let owner = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
            n.pet = Some(crate::pets::PetState::new(
                owner,
                vec![],
                crate::pets::pet_type::NORMAL,
                0,
                0,
            ));
        }
        let nid = s.add_npc(n);
        s.entity.clients.get_mut(&cid).unwrap().outbox.clear();
        let kill = DamageHitInfo {
            damage_done: 5000,
            ..Default::default()
        };
        s.apply_damage(cid, nid, &kill, None, false).await;
        let heard: Vec<String> = s.entity.clients[&cid]
            .outbox
            .iter()
            .map(|(_, p)| String::from_utf8_lossy(p).into_owned())
            .collect();
        let said = |t: &str| heard.iter().any(|h| h.contains(t));
        assert!(said("ondeath"), "class {class_}, owned {owned}: {heard:?}");
        assert_eq!(said("after"), corpse, "class {class_}, owned {owned}");
        assert_eq!(s.entity.corpses.contains_key(&nid), corpse);
        let count = u32::from_le_bytes(s.adv_data.as_ref().unwrap()[2..6].try_into().unwrap());
        assert_eq!(count, u32::from(corpse), "class {class_}, owned {owned}");
    }
}
