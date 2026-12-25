use crate::spell_effects::tests::{spell, zone_fixture};

/// `Mob::SpellFinished` refuses a target out of range (TARGET_OUT_OF_RANGE) or too close (TARGET_TOO_CLOSE) before it takes
/// anything, whoever calls it (`#castspell`, a script): `spell_finished_false` says it gave up, and the caster is told. Before,
/// such a call landed the spell at any distance.
#[tokio::test]
async fn spell_finished_refuses_a_target_out_of_range_or_too_close() {
    use std::sync::Arc;
    let (mut s, caster, npc) = zone_fixture();
    let mut nuke = spell(511, 0, -10, 0, true);
    nuke.formula.target_type = 5;
    nuke.range = 30.0;
    nuke.min_range = 25.0;
    nuke.formula.mana = 50;
    let nuke = Arc::new(nuke);
    s.spells.insert_for_test((*nuke).clone());
    // the strings the caster is told: (id, chat type) of each OP_SimpleMessage
    let said = |s: &mut crate::Server| {
        std::mem::take(&mut s.entity.clients.get_mut(&caster).unwrap().outbox)
            .into_iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_SimpleMessage)
            .map(|(_, b)| {
                (
                    u32::from_le_bytes(b[0..4].try_into().unwrap()),
                    u32::from_le_bytes(b[4..8].try_into().unwrap()),
                )
            })
            .collect::<Vec<_>>()
    };
    let at = |s: &mut crate::Server, x: f32| {
        s.entity.npcs.get_mut(&npc).unwrap().position = [x, 0.0, 0.0, 0.0];
        s.entity.clients.get_mut(&caster).unwrap().position = [0.0; 4];
    };
    let red = crate::inventory::chat_color::RED;
    s.entity.clients.get_mut(&caster).unwrap().mana = 500;
    // far: out of range, told in red, nothing taken
    at(&mut s, 80.0);
    s.spell_finished_false = false;
    let hp = s.entity.npcs[&npc].current_hp;
    s.spell_finished(caster, npc, &nuke).await;
    assert!(s.spell_finished_false, "out of range gives up");
    assert_eq!(said(&mut s), vec![(100, red)], "TARGET_OUT_OF_RANGE");
    assert_eq!(s.entity.npcs[&npc].current_hp, hp, "nothing landed");
    assert_eq!(s.entity.clients[&caster].mana, 500, "no mana taken");
    // too close
    at(&mut s, 10.0);
    s.spell_finished_false = false;
    s.spell_finished(caster, npc, &nuke).await;
    assert!(s.spell_finished_false, "too close gives up");
    assert_eq!(said(&mut s), vec![(4602, red)], "TARGET_TOO_CLOSE");
    assert_eq!(s.entity.clients[&caster].mana, 500, "no mana taken");
    // in the band, behind a wall at x = 5 (a v1 map: two triangles across y and z): CANT_SEE_TARGET
    at(&mut s, 28.0);
    let mut b = 0x0100_0000u32.to_le_bytes().to_vec();
    b.extend(2u32.to_le_bytes());
    b.extend(0u16.to_le_bytes());
    b.extend(0u32.to_le_bytes());
    for tri in [
        [
            [5.0f32, -50.0, -50.0],
            [5.0, 50.0, -50.0],
            [5.0, 50.0, 50.0],
        ],
        [[5.0, -50.0, -50.0], [5.0, 50.0, 50.0], [5.0, -50.0, 50.0]],
    ] {
        for v in tri.iter().flatten() {
            b.extend(v.to_le_bytes());
        }
        b.extend([0u8; 16]);
    }
    if s.zone.is_none() {
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
    }
    s.zone.as_mut().unwrap().spawns.map = Some(eq_map::map::Map::from_bytes(&b).unwrap());
    s.spell_finished_false = false;
    s.spell_finished(caster, npc, &nuke).await;
    assert!(s.spell_finished_false, "out of sight gives up");
    assert_eq!(said(&mut s), vec![(super::CANT_SEE_TARGET, red)]);
    assert_eq!(s.entity.clients[&caster].mana, 500, "no mana taken");
    s.zone.as_mut().unwrap().spawns.map = None;
    // in the band and in sight: it lands
    s.spell_finished_false = false;
    s.spell_finished(caster, npc, &nuke).await;
    assert!(!s.spell_finished_false, "in range goes on");
    assert!(said(&mut s).is_empty());
    // CheckWaterLoS: a target in water from dry land (the water is x > 20). Before, the spell landed.
    let mut w = b"EQEMUWATER".to_vec();
    w.extend([1u32, 2].iter().flat_map(|v| v.to_le_bytes()));
    // node 1 splits at loc.x = 20 (the lookup swaps x and y), node 2 is its water leaf
    for (number, normal_y, split, special, left) in
        [(1, 1.0f32, -20.0f32, 0, 2), (2, 0.0, 0.0, 1, 0)]
    {
        w.extend(i32::to_le_bytes(number));
        w.extend(
            [0.0, normal_y, 0.0, split]
                .iter()
                .flat_map(|v: &f32| v.to_le_bytes()),
        );
        w.extend(
            [0, special, left, 0]
                .iter()
                .flat_map(|v: &i32| v.to_le_bytes()),
        );
    }
    s.zone.as_mut().unwrap().spawns.water = Some(eq_map::water::WaterMap::from_bytes(&w).unwrap());
    s.spell_finished_false = false;
    s.spell_finished(caster, npc, &nuke).await;
    assert!(s.spell_finished_false, "into water from dry land");
    assert_eq!(said(&mut s), vec![(super::CANT_SEE_TARGET, red)]);
}

/// Spells:UseSpellImpliedTargeting for an item click (`CastSpell`, upstream spells.cpp:173-192): every click goes through it, a
/// non-bard's instant one too; a bard's instant click does not call `CastSpell` (spells.cpp:7305) and keeps its target.
#[tokio::test]
async fn an_item_click_passes_through_to_the_targets_target_except_a_bards_instant_one() {
    use std::sync::Arc;
    let (mut s, caster, npc) = zone_fixture();
    s.rules.set("Spells:UseSpellImpliedTargeting", "true");
    // a GM, so that no level restriction stops the buff
    s.entity.clients.get_mut(&caster).unwrap().pp.gm = 1;
    // the NPC targets the caster: a beneficial click at the NPC passes through to the caster
    s.entity.npcs.get_mut(&npc).unwrap().combat.target = Some(caster);
    let mut buff = spell(520, 4, 20, 10, false);
    buff.formula.target_type = 5;
    buff.formula.good_effect = 1;
    buff.range = 200.0;
    let buff = Arc::new(buff);
    s.spells.insert_for_test((*buff).clone());
    let has = |s: &mut crate::Server, id: u16| {
        s.buffs_mut(id)
            .is_some_and(|b| b.slots.iter().flatten().any(|b| b.row.spell_id == 520))
    };
    // a timed click: the cast aims at the NPC's target
    s.cast_item_slot(caster, npc, &buff, 23, 3000, false).await;
    let target = s.entity.clients[&caster]
        .casting
        .active
        .as_ref()
        .and_then(|c| c.target);
    assert_eq!(target, Some(caster), "the NPC's target");
    s.entity.clients.get_mut(&caster).unwrap().casting.active = None;
    // a non-bard's instant click lands on the NPC's target
    s.cast_item_slot(caster, npc, &buff, -1, 0, false).await;
    let (on_caster, on_npc) = (has(&mut s, caster), has(&mut s, npc));
    assert!(
        on_caster && !on_npc,
        "the instant click went to the caster: {on_caster} {on_npc}"
    );
    // a bard's instant click keeps its own target
    s.buffs_mut(caster).unwrap().slots.fill(None);
    s.cast_item_slot(caster, npc, &buff, -1, 0, true).await;
    let (on_caster, on_npc) = (has(&mut s, caster), has(&mut s, npc));
    assert!(
        on_npc && !on_caster,
        "the bard's instant click kept the NPC: {on_caster} {on_npc}"
    );
}

/// An AE duration spell is aimed on a beacon (spells.cpp:2467): the range is the bare one (no size modifier) and
/// the sight of the target is not asked for.
#[test]
fn an_ae_duration_spell_is_checked_without_the_size_modifier_or_sight() {
    let (mut s, caster, npc) = zone_fixture();
    let mut rain = spell(512, 0, -10, 0, true);
    rain.formula.target_type = crate::spell_targets::st::AE_TARGET;
    rain.range = 30.0;
    rain.aoe_range = 20.0;
    rain.extra.ints.ae_duration = 12_000;
    let mob = s.spell_mob(caster).unwrap();
    s.entity.npcs.get_mut(&npc).unwrap().position = [40.0, 0.0, 0.0, 0.0];
    s.entity.clients.get_mut(&caster).unwrap().position = [0.0; 4];
    assert_eq!(s.aim_range_check(caster, npc, &rain, &mob), Err(100));
    // the same spell without the duration: 30 + 20 (the size modifier) reaches 40
    rain.extra.ints.ae_duration = 0;
    assert_eq!(s.aim_range_check(caster, npc, &rain, &mob), Ok(npc));
}

/// SpellFinished's target checks: the range is the spell's plus GetRangeDistTargetSizeMod (20 for two small
/// mobs), beyond it TARGET_OUT_OF_RANGE (100), inside min_range TARGET_TOO_CLOSE (4602). Before, a target
/// just past the bare range was refused, min_range was not checked and the caster was told nothing.
#[test]
fn a_cast_target_is_checked_against_range_size_and_min_range() {
    let (mut s, caster, npc) = zone_fixture();
    let mut nuke = spell(510, 0, -10, 0, true);
    nuke.formula.target_type = 5;
    nuke.range = 5.0;
    let mob = s.spell_mob(caster).unwrap();
    let at = |s: &mut crate::Server, x: f32| {
        s.entity.npcs.get_mut(&npc).unwrap().position = [x, 0.0, 0.0, 0.0];
        s.entity.clients.get_mut(&caster).unwrap().position = [0.0; 4];
    };
    at(&mut s, 20.0);
    assert_eq!(s.cast_center_why(caster, npc, &nuke, &mob, false), Ok(npc));
    at(&mut s, 30.0);
    assert_eq!(s.cast_center_why(caster, npc, &nuke, &mob, false), Err(100));
    nuke.min_range = 25.0;
    at(&mut s, 20.0);
    assert_eq!(
        s.cast_center_why(caster, npc, &nuke, &mob, false),
        Err(4602)
    );
    s.tell_cast_refused(caster, 4602);
    assert!(
        s.entity.clients[&caster]
            .outbox
            .iter()
            .any(|(op, _)| *op == eq_rof2::ops::OP_SimpleMessage
                || *op == eq_rof2::ops::OP_FormattedMessage),
        "the caster is told"
    );
}

/// `CastSpell`'s mana tap check: a mana tap is blocked unless `Spells:ManaTapsOnAnyClass`; with
/// `Spells:ManaTapsRequireNPCMana` a caster class target needs mana, a pure melee one does not.
#[test]
fn a_mana_tap_is_blocked_by_the_rules() {
    let (mut s, caster, npc) = zone_fixture();
    let mut tap = spell(500, 15, -10, 0, true);
    tap.formula.target_type = 13;
    s.entity.clients.get_mut(&caster).unwrap().combat.target = Some(npc);
    assert!(
        s.mana_tap_blocked(caster, &tap),
        "any class is off by default"
    );
    s.rules.set("Spells:ManaTapsOnAnyClass", "true");
    assert!(!s.mana_tap_blocked(caster, &tap));
    s.rules.set("Spells:ManaTapsRequireNPCMana", "true");
    s.entity.npcs.get_mut(&npc).unwrap().mob.mana = 0;
    s.entity.npcs.get_mut(&npc).unwrap().class_ = 12;
    assert!(s.mana_tap_blocked(caster, &tap), "a wizard without mana");
    s.entity.npcs.get_mut(&npc).unwrap().mob.mana = 50;
    assert!(!s.mana_tap_blocked(caster, &tap));
    s.entity.npcs.get_mut(&npc).unwrap().mob.mana = 0;
    s.entity.npcs.get_mut(&npc).unwrap().class_ = 1;
    assert!(
        !s.mana_tap_blocked(caster, &tap),
        "a warrior has none to need"
    );
    // not a tap, or no target
    let nuke = spell(501, 254, -10, 0, true);
    assert!(!s.mana_tap_blocked(caster, &nuke));
    s.entity.clients.get_mut(&caster).unwrap().combat.target = None;
    assert!(!s.mana_tap_blocked(caster, &tap));
}

/// `Spells:UseSpellImpliedTargeting`: a beneficial spell at an NPC passes through to the NPC's target when that
/// is a player; without a target's target, or a suitable target, nothing changes.
#[test]
fn a_spell_passes_through_a_target_that_does_not_suit_it() {
    let (mut s, caster, npc) = zone_fixture();
    let mut heal = spell(502, 254, 10, 0, false);
    heal.formula.detrimental = false;
    heal.formula.good_effect = 1;
    // a single target spell with a range
    heal.formula.target_type = 5;
    heal.range = 100.0;
    assert_eq!(s.implied_target(caster, npc, &heal), Some(npc));
    s.entity.npcs.get_mut(&npc).unwrap().combat.target = Some(caster);
    assert_eq!(s.implied_target(caster, npc, &heal), Some(caster));
    // the target's target out of the spell's range is taken all the same (`DoCastingChecksOnTarget` asks no range)
    use crate::client::{Client, ClientState, ConnState};
    let mut far = Client::new("127.0.0.1:9".parse().unwrap(), 0, &s.rules);
    far.client_state = ClientState::Connected;
    far.conn_state = ConnState::ClientConnectFinished;
    far.position = [5000.0, 0.0, 0.0, 0.0];
    let far = s.entity.add_client(far);
    s.entity.npcs.get_mut(&npc).unwrap().combat.target = Some(far);
    assert_eq!(s.implied_target(caster, npc, &heal), Some(far));
    s.entity.npcs.get_mut(&npc).unwrap().combat.target = Some(caster);
    // a detrimental spell at the NPC suits it already
    let nuke = spell(503, 254, -10, 0, true);
    assert_eq!(s.implied_target(caster, npc, &nuke), Some(npc));
}

/// Implied targeting counts a bot, a bot's pet and a mercenary as the players' side (`IsOfClientBot`, spells.cpp:180): a
/// nuke aimed at one passes to its target. Before, only a client and a client's pet did.
#[test]
fn implied_targeting_passes_through_bots_and_mercenaries() {
    use crate::npc::Npc;
    use crate::npc_types::NpcType;
    use std::sync::Arc;
    let (mut s, caster, npc) = zone_fixture();
    let add = |s: &mut crate::Server| {
        s.add_npc(Npc::new(
            Arc::new(NpcType {
                max_hp: 100,
                current_hp: 100,
                level: 10,
                ..Default::default()
            }),
            0,
            [1.0; 4],
            None,
        ))
    };
    let nuke = spell(503, 254, -10, 0, true);
    let row = eq_db_repos::tables::bot_data::BotData {
        name: "Ownbot".into(),
        race: 1,
        class_: 1,
        level: 20,
        hp: 500,
        ..Default::default()
    };
    let bot = s.add_bot(crate::bot::spawn::bot_from_data(&row, None));
    let pet = add(&mut s);
    s.entity.npcs.get_mut(&pet).unwrap().pet =
        Some(crate::pets::PetState::new(bot, Vec::new(), 0, 0, 0));
    let merc = add(&mut s);
    s.entity.npcs.get_mut(&merc).unwrap().merc = Some(Box::default());
    for (who, name) in [(bot, "bot"), (pet, "bot's pet"), (merc, "mercenary")] {
        s.entity.npcs.get_mut(&who).unwrap().combat.target = Some(npc);
        assert_eq!(s.implied_target(caster, who, &nuke), Some(npc), "{name}");
    }
    // a swarm pet has no owner id, so `HasOwner` is false for it: the nuke stays on it
    let swarm = add(&mut s);
    let n = s.entity.npcs.get_mut(&swarm).unwrap();
    n.pet = Some(crate::pets::PetState::new(
        bot,
        Vec::new(),
        crate::pets::pet_type::SWARM,
        0,
        0,
    ));
    n.combat.target = Some(npc);
    assert_eq!(
        s.implied_target(caster, swarm, &nuke),
        Some(swarm),
        "swarm pet"
    );
}

/// `Mob::CheckSpellLevelRestriction`: a beneficial buff of a high level spell needs a recipient of the
/// level the table asks for; an NPC caster only under `Spells:NPCBuffLevelRestrictions`.
#[test]
fn a_high_level_buff_needs_a_recipient_of_the_level() {
    let (mut s, client, npc) = zone_fixture();
    // the client is level 30
    let mut buff = spell(504, 254, 10, 50, false);
    buff.formula.good_effect = 1;
    buff.formula.buff_duration_formula = 1;
    buff.formula.classes = [70; 16];
    // not restricted by the NPC rule's default
    assert!(s.check_spell_level_restriction(client, npc, &buff));
    s.rules.set("Spells:NPCBuffLevelRestrictions", "true");
    assert!(
        !s.check_spell_level_restriction(client, npc, &buff),
        "over 65 needs level 61"
    );
    buff.formula.classes = [55; 16];
    assert!(
        !s.check_spell_level_restriction(client, npc, &buff),
        "55 / 2 + 15 = 42"
    );
    buff.formula.classes = [40; 16];
    assert!(s.check_spell_level_restriction(client, npc, &buff));
    // a self spell and a detrimental one are free
    buff.formula.classes = [70; 16];
    buff.formula.target_type = 6;
    assert!(s.check_spell_level_restriction(client, npc, &buff));
    buff.formula.target_type = 5;
    buff.formula.good_effect = 0;
    assert!(s.check_spell_level_restriction(client, npc, &buff));
    // a player caster is held to the rule only for a player recipient: an NPC recipient is free
    s.rules.set("Spells:NPCBuffLevelRestrictions", "false");
    buff.formula.good_effect = 1;
    assert!(s.check_spell_level_restriction(npc, client, &buff));
}

/// DetermineSpellTargets: a ST_GroupNoPets spell aimed at the caster's pet (with /tgb) is refused with
/// NO_CAST_ON_PET, "You cannot cast this spell on your pet." Before, it was refused without a word.
#[test]
fn a_no_pets_group_spell_aimed_at_a_pet_says_so() {
    let (mut s, caster, npc) = zone_fixture();
    s.entity.npcs.get_mut(&npc).unwrap().pet =
        Some(crate::pets::PetState::new(caster, b"Rex".to_vec(), 0, 1, 0));
    s.rules.set("Character:EnableTGB", "true");
    s.entity.clients.get_mut(&caster).unwrap().tgb = true;
    // /tgb only applies to a beneficial spell with a duration (IsTGBCompatibleSpell)
    let mut heal = spell(511, 0, 1, 10, false);
    heal.formula.good_effect = 1;
    heal.aoe_range = 1000.0;
    heal.formula.target_type = crate::spell_targets::st::GROUP_NO_PETS;
    let mob = s.spell_mob(caster).unwrap();
    assert_eq!(
        s.cast_center_why(caster, npc, &heal, &mob, false),
        Err(4045)
    );
    heal.formula.target_type = crate::spell_targets::st::GROUP;
    assert_eq!(s.cast_center_why(caster, npc, &heal, &mob, false), Ok(npc));
}
