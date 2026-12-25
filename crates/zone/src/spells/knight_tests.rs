use std::sync::Arc;

use eq_db_repos::tables::spells_new::SpellsNew;

use super::*;
const ABILITY_SLOT: u32 = 20;
use crate::client::{Client, ClientState, ConnState};
use crate::npc::Npc;
use crate::npc_types::NpcType;

fn spell(id: u16, damage: i32, target_type: i32, detrimental: bool) -> SpellData {
    let mut n = SpellData::from_row(SpellsNew::default(), id);
    n.formula.effect_id = [254; 12];
    // SE_CurrentHPOnce
    n.formula.effect_id[0] = 79;
    n.formula.formula[0] = 100;
    n.formula.base_value[0] = damage;
    n.formula.target_type = target_type;
    n.formula.detrimental = detrimental;
    n.formula.classes = [1; 16];
    n.range = 100.0;
    n
}

fn world(class: u8) -> (Server, u16, u16) {
    crate::timer::set_for_test(10_000);
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
    z.can_combat = true;
    s.zone = Some(z);
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.class_ = class;
    c.level = 45;
    // a GM never fizzles: the casts here are deterministic
    c.pp.gm = 1;
    c.max_hp = 1000;
    c.set_combat_hp(1000);
    let client = s.entity.add_client(c);
    let npc = s.add_npc(Npc::new(
        Arc::new(NpcType {
            max_hp: 10_000,
            current_hp: 10_000,
            level: 45,
            ..Default::default()
        }),
        0,
        [1.0, 1.0, 0.0, 0.0],
        None,
    ));
    s.entity.clients.get_mut(&client).unwrap().combat.target = Some(npc);
    (s, client, npc)
}

fn ability_cast(s: &mut Server, spell: u16, target: u16) -> Vec<u8> {
    let mut r: eq_rof2::structs::emu::CastSpell_Struct = eq_rof2::pod::zeroed();
    r.slot = ABILITY_SLOT;
    r.spell_id = u32::from(spell);
    r.inventoryslot = 0xFFFF;
    r.target_id = u32::from(target);
    let _ = s;
    eq_rof2::pod::to_vec(&r)
}

/// A Bind Sight cast at the caster's pet takes hold on the caster, and the cast counts as taken: the mana is spent
/// (`SpellFinished`, spells.cpp:2590; the buff is looked for on the caster, not on the target).
#[tokio::test]
async fn a_bind_sight_cast_from_a_gem_takes_the_mana() {
    let (mut s, client, _npc) = world(5);
    let mut pet = Npc::new(
        Arc::new(NpcType {
            max_hp: 100,
            current_hp: 100,
            level: 10,
            ..Default::default()
        }),
        0,
        [1.0, 6.0, 0.0, 0.0],
        None,
    );
    pet.pet = Some(crate::pets::PetState::new(
        client,
        b"Owner".to_vec(),
        crate::pets::pet_type::NORMAL,
        0,
        0,
    ));
    let pet = s.add_npc(pet);
    let mut sp = spell(704, 1, 5, false);
    sp.formula.effect_id[0] = 73;
    sp.formula.good_effect = 1;
    sp.formula.mana = 20;
    sp.formula.buff_duration = 50;
    sp.formula.buff_duration_formula = 3;
    s.spells.insert_for_test(sp);
    {
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.position = [1.0, 6.0, 0.0, 0.0];
        c.pp.mem_spells[0] = 704;
        c.pp.mana = 500;
        c.mana = 500;
        c.max_mana = 500;
        c.buffs.slots.resize_with(25, || None);
    }
    let mut p: eq_rof2::structs::emu::CastSpell_Struct = eq_rof2::pod::zeroed();
    p.slot = 0;
    p.spell_id = 704;
    p.target_id = u32::from(pet);
    p.inventoryslot = 0xFFFF;
    s.handle_cast_spell(client, &eq_rof2::pod::to_vec(&p)).await;
    crate::timer::set_for_test(crate::timer::current_time() + 10_000);
    s.process_client_spells().await;
    let c = &s.entity.clients[&client];
    assert!(
        c.buffs
            .slots
            .iter()
            .flatten()
            .any(|b| b.row.spell_id == 704),
        "the caster holds it"
    );
    assert!(c.mana < 500, "and the cast took its mana: {}", c.mana);
}

/// A bard's instant item click never calls `CastSpell` (`DoBardCastingFromItemClick`, spells.cpp:7298-7302: only the item
/// restriction and `DoCastingChecksOnCaster`), so the cast-start fades (spells.cpp:207-213) do not run: the Sanctuary and
/// negate-if-combat buffs stay. Any other click, a bard's timed one too, goes through `CastSpell` and fades them.
#[tokio::test]
async fn a_bards_instant_item_click_keeps_the_sanctuary_and_negate_if_combat_buffs() {
    for (bard_path, cast_time, kept) in [(true, 0, true), (false, 0, false), (true, 3000, false)] {
        let (mut s, client, npc) = world(8);
        let sp = Arc::new(spell(703, -50, 5, true));
        s.spells.insert_for_test((*sp).clone());
        {
            let c = s.entity.clients.get_mut(&client).unwrap();
            c.buffs.slots.resize_with(25, || None);
            for (slot, id) in [(0, 700), (1, 701)] {
                c.buffs.slots[slot] = Some(crate::buffs::Buff {
                    row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                        spell_id: id,
                        caster_level: 10,
                        ticsremaining: 50,
                        ..Default::default()
                    },
                    caster: 0,
                });
            }
            c.buffs.stats.negate_if_combat = true;
            c.buffs.stats.more.sanctuary = true;
        }
        for (id, effect) in [(700, 94), (701, 312)] {
            let mut b = spell(id, 0, 6, false);
            b.formula.effect_id[0] = effect;
            b.formula.buff_duration = 50;
            b.formula.buff_duration_formula = 3;
            s.spells.insert_for_test(b);
        }
        s.cast_item_slot(client, npc, &sp, -1, cast_time, bard_path)
            .await;
        let held = |slot: usize| s.entity.clients[&client].buffs.slots[slot].is_some();
        assert_eq!(
            (held(0), held(1)),
            (kept, kept),
            "bard {bard_path}, cast time {cast_time}: negate-if-combat and Sanctuary"
        );
    }
}

/// A bard's instant item click asks the item first and `DoCastingChecksOnCaster` after it (spells.cpp:7302): with both failing the
/// item's message is the one said. Any other click runs the caster's checks first and says nothing of the item.
#[tokio::test]
async fn a_bards_instant_click_asks_the_item_before_the_caster_requirement() {
    for (bard_path, item_said) in [(true, true), (false, false)] {
        let (mut s, client, npc) = world(8);
        let mut sp = spell(703, -50, 5, true);
        // the caster requirement fails: the spell asks for combat and the caster is at peace
        sp.extra.ints.in_combat = 1;
        s.spells.insert_for_test(sp.clone());
        // an item of warriors only, in the hands of a bard
        let item = crate::item_instance::test_item(4100, |d| {
            d.Classes = 1;
            d.Races = 0xffff;
            d.Slots = 0x7f_ffff;
            d.Click.Type = 5;
        });
        let inst = crate::item_instance::ItemInstance::new(
            item,
            1,
            &mut crate::item_instance::Serials::default(),
        );
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.pp.gm = 0;
        c.items.inv.put_item(23, inst);
        c.outbox.clear();
        s.cast_item_slot(client, npc, &Arc::new(sp), 23, 0, bard_path)
            .await;
        let said = s.entity.clients[&client]
            .outbox
            .iter()
            .any(|(_, b)| b.windows(20).any(|w| w == b"cannot use this item"));
        assert_eq!(said, item_said, "bard path {bard_path}");
    }
}

/// The item's own restriction is asked after the fades (spells.cpp:207-246): a click an item refuses has ended the buff already.
#[tokio::test]
async fn an_item_click_the_item_refuses_has_ended_the_negate_if_combat_buff() {
    let (mut s, client, _npc) = world(5);
    let mut sp = spell(703, 50, 6, false);
    sp.formula.target_type = 6;
    s.spells.insert_for_test(sp.clone());
    let mut sanct = spell(702, 0, 6, false);
    sanct.formula.effect_id[0] = 94;
    sanct.formula.buff_duration = 50;
    sanct.formula.buff_duration_formula = 3;
    s.spells.insert_for_test(sanct);
    // a click item of warriors only, in the hands of a shadow knight
    let item = crate::item_instance::test_item(4100, |d| {
        d.Classes = 1;
        d.Races = 0xffff;
        d.Slots = 0x7f_ffff;
        d.Click.Type = 5;
    });
    let inst = crate::item_instance::ItemInstance::new(
        item,
        1,
        &mut crate::item_instance::Serials::default(),
    );
    {
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.items.inv.put_item(23, inst);
        c.buffs.slots.resize_with(25, || None);
        c.buffs.slots[0] = Some(crate::buffs::Buff {
            row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                spell_id: 702,
                caster_level: 10,
                ticsremaining: 50,
                ..Default::default()
            },
            caster: 0,
        });
        c.buffs.stats.negate_if_combat = true;
    }
    s.cast_spell_from_item_slot(client, 0, &Arc::new(sp), 23, 1000)
        .await;
    assert!(
        s.entity.clients[&client].buffs.slots[0].is_none(),
        "the buff ended before the item said no"
    );
    assert!(
        s.entity.clients[&client].casting.active.is_none(),
        "and the click did not start"
    );
}

/// `CastSpell` runs the caster, zone and target checks first and only then fades the negate-if-combat buffs (spells.cpp:196-211):
/// a spell refused by its requirement keeps them.
#[tokio::test]
async fn a_refused_cast_keeps_the_negate_if_combat_buff() {
    for (refused, kept) in [(true, true), (false, false)] {
        let (mut s, client, _npc) = world(5);
        let mut heal = spell(701, 50, 6, false);
        heal.extra.ints.in_combat = i32::from(refused);
        s.spells.insert_for_test(heal);
        let mut negate = spell(700, 0, 6, false);
        negate.formula.effect_id[0] = 94;
        negate.formula.buff_duration = 50;
        negate.formula.buff_duration_formula = 3;
        s.spells.insert_for_test(negate);
        {
            let c = s.entity.clients.get_mut(&client).unwrap();
            c.pp.mem_spells[0] = 701;
            c.pp.mana = 500;
            c.mana = 500;
            c.buffs.slots.resize_with(25, || None);
            c.buffs.slots[0] = Some(crate::buffs::Buff {
                row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                    spell_id: 700,
                    caster_level: 10,
                    ticsremaining: 50,
                    ..Default::default()
                },
                caster: 0,
            });
            c.buffs.stats.negate_if_combat = true;
        }
        let mut p: eq_rof2::structs::emu::CastSpell_Struct = eq_rof2::pod::zeroed();
        p.slot = 0;
        p.spell_id = 701;
        p.target_id = u32::from(client);
        p.inventoryslot = 0xFFFF;
        s.handle_cast_spell(client, &eq_rof2::pod::to_vec(&p)).await;
        let has = s.entity.clients[&client].buffs.slots[0].is_some();
        assert_eq!(has, kept, "refused {refused}");
    }
}

/// A Shadow Knight casts the Harm Touch the level asks for through the Ability slot, once per 4300 s; a
/// Paladin cannot.
#[tokio::test]
async fn harm_touch_goes_through_the_ability_slot_and_its_timer() {
    // level 45: the better one, whichever of the two the client names
    let (mut s, client, npc) = world(5);
    s.spells.insert_for_test(spell(88, -100, 5, true));
    s.spells.insert_for_test(spell(2821, -300, 5, true));
    let p = ability_cast(&mut s, 88, npc);
    s.handle_cast_spell(client, &p).await;
    assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 300);
    // the timer: "Ability recovery time not yet met."
    s.handle_cast_spell(client, &p).await;
    assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 300);
    assert!(
        s.entity.clients[&client]
            .outbox
            .iter()
            .any(|(_, b)| String::from_utf8_lossy(b).contains("recovery time"))
    );
    // below level 40: the first one
    let (mut s, client, npc) = world(5);
    s.spells.insert_for_test(spell(88, -100, 5, true));
    s.spells.insert_for_test(spell(2821, -300, 5, true));
    s.entity.clients.get_mut(&client).unwrap().level = 30;
    let p = ability_cast(&mut s, 2821, npc);
    s.handle_cast_spell(client, &p).await;
    assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 100);
    // after 4300 s it works again
    let now = crate::unix_now() as u32;
    let c = s.entity.clients.get_mut(&client).unwrap();
    // the cast read the clock first: a second may have passed since
    assert!((4299..=4300).contains(&c.ptimers.remaining(crate::ptimer::HARM_TOUCH, now)));
    // the next zone shows the ability with the time that is left
    c.pp.class_ = 5;
    c.restore_spell_recasts(now + 300);
    assert!((3_999_000..=4_000_000).contains(&{ c.pp.abilitySlotRefresh }));
    c.ptimers.start(crate::ptimer::HARM_TOUCH, 4300, now - 4301);
    // past the 10 ms rapid recast delay of the first cast
    crate::timer::set_for_test(11_000);
    s.handle_cast_spell(client, &p).await;
    assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 200);
    // not the class's ability
    let (mut s, client, npc) = world(3);
    s.spells.insert_for_test(spell(88, -100, 5, true));
    let p = ability_cast(&mut s, 88, npc);
    s.handle_cast_spell(client, &p).await;
    assert_eq!(s.entity.npcs[&npc].current_hp, 10_000);
}

fn gem_cast(gem: u32, spell: u16, target: u16) -> Vec<u8> {
    let mut r: eq_rof2::structs::emu::CastSpell_Struct = eq_rof2::pod::zeroed();
    r.slot = gem;
    r.spell_id = u32::from(spell);
    r.inventoryslot = 0xFFFF;
    r.target_id = u32::from(target);
    eq_rof2::pod::to_vec(&r)
}

/// StopCastSpell (spells.cpp:196-199) answers a silenced caster (550-553) and an invisibility spell outside the
/// group with the spell bar, not OP_InterruptCast; CastSpell has no level refusal (memorizing has it).
#[tokio::test]
async fn refusals_before_a_cast_send_no_interrupt() {
    let sent = |s: &Server, id: u16, op| s.entity.clients[&id].outbox.iter().any(|(o, _)| *o == op);
    for invis in [false, true] {
        let (mut s, client, npc) = world(2);
        let mut sp = spell(712, -10, 5, !invis);
        if invis {
            s.rules.set("Spells:InvisRequiresGroup", "true");
            sp.formula.effect_id[0] = 12;
        }
        s.spells.insert_for_test(sp);
        let other = s
            .entity
            .add_client(Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules));
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.pp.mem_spells[0] = 712;
        c.buffs.silenced = !invis;
        c.outbox.clear();
        let target = if invis { other } else { npc };
        s.handle_cast_spell(client, &gem_cast(0, 712, target)).await;
        assert!(
            !sent(&s, client, eq_rof2::ops::OP_InterruptCast),
            "invis={invis}"
        );
        assert!(
            sent(&s, client, eq_rof2::ops::OP_ManaChange),
            "invis={invis}"
        );
    }

    let (mut s, client, npc) = world(2);
    let mut high = spell(712, -10, 5, true);
    high.formula.classes = [60; 16];
    s.spells.insert_for_test(high);
    s.entity.clients.get_mut(&client).unwrap().pp.mem_spells[0] = 712;
    s.handle_cast_spell(client, &gem_cast(0, 712, npc)).await;
    assert!(!sent(&s, client, eq_rof2::ops::OP_InterruptCast));
    assert!(
        sent(&s, client, eq_rof2::ops::OP_BeginCast),
        "the cast begins"
    );
}

/// Client::CheckManaEndUpdate (zone/client.cpp:2433): the OP_ManaChange carries `casting_spell_id`, which is still
/// set while the cast that costs the mana finishes.
#[tokio::test]
async fn the_mana_report_names_the_spell_being_finished() {
    let (mut s, client, _npc) = world(5);
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.outbox.clear();
    c.casting.finishing_spell = 702;
    c.mana -= 3;
    c.check_mana_end_update();
    let (_, mc) = c
        .outbox
        .iter()
        .find(|(o, _)| *o == eq_rof2::ops::OP_ManaChange)
        .expect("a mana change");
    assert_eq!(mc[8..12], 702u32.to_le_bytes());
    c.casting.finishing_spell = 0;
    c.outbox.clear();
    c.mana -= 1;
    c.check_mana_end_update();
    let (_, mc) = c
        .outbox
        .iter()
        .find(|(o, _)| *o == eq_rof2::ops::OP_ManaChange)
        .unwrap();
    assert_eq!(mc[8..12], 0u32.to_le_bytes());
}

/// CalcBuffDuration (zone/spells.cpp:2968) goes by the caster's level, not by 1: formula 11 (30 * (level + 3), capped
/// by the spell's duration) of a level 30 caster is the cap.
#[tokio::test]
async fn a_buff_lasts_by_the_level_of_its_caster() {
    let (mut s, client, _npc) = world(5);
    s.entity.clients.get_mut(&client).unwrap().level = 30;
    let m = s.spell_mob(client).unwrap();
    assert_eq!(m.caster_level, 30);
    let mut sp = spell(703, -100, 5, false);
    sp.formula.buff_duration_formula = 11;
    sp.formula.buff_duration = 270;
    let d = s
        .rules
        .f()
        .calc_buff_duration(&s.rules.formula, 703, &sp.formula, &m, &m, 0);
    assert_eq!(d, 270);
}

/// Mob::CastSpell's fizzle (zone/spells.cpp:321-352): the fizzle line and an OP_ManaChange for the caster, the
/// "fizzles" line for those near, and no OP_InterruptCast.
#[tokio::test]
async fn a_fizzle_says_so_and_frees_the_spell_bar_without_an_interrupt() {
    let (mut s, client, _npc) = world(5);
    let mut c = Client::new("127.0.0.1:9".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    let other = s.entity.add_client(c);
    s.send_cast_fizzle(client, 702, 0, FIZZLE);
    let ops_of = |s: &Server, id: u16| -> Vec<(eq_rof2::EmuOp, Vec<u8>)> {
        s.entity.clients[&id].outbox.clone()
    };
    let mine = ops_of(&s, client);
    assert!(
        mine.iter()
            .any(|(o, b)| *o == eq_rof2::ops::OP_SimpleMessage && b[..4] == 173u32.to_le_bytes())
    );
    assert!(mine.iter().any(|(o, _)| *o == eq_rof2::ops::OP_ManaChange));
    assert!(
        !mine
            .iter()
            .any(|(o, _)| *o == eq_rof2::ops::OP_InterruptCast)
    );
    assert!(
        !ops_of(&s, other)
            .iter()
            .any(|(o, _)| *o == eq_rof2::ops::OP_InterruptCast)
    );
}

/// CastedSpellFinished (spells.cpp:1478): a bard's pulsing song starts when its cast finishes, not when it begins.
#[tokio::test]
async fn a_pulsing_song_starts_at_the_finish_of_its_cast() {
    let (mut s, client, npc) = world(8);
    let mut song = spell(704, -100, 5, true);
    song.formula.cast_time = 3000;
    s.spells.insert_for_test(song);
    s.entity.clients.get_mut(&client).unwrap().pp.mem_spells[0] = 704;
    s.handle_cast_spell(client, &gem_cast(0, 704, npc)).await;
    let c = &s.entity.clients[&client];
    assert!(c.casting.active.is_some(), "the cast runs");
    assert!(c.casting.song.is_none(), "no pulses yet");
    let cast = s
        .entity
        .clients
        .get_mut(&client)
        .unwrap()
        .casting
        .active
        .take()
        .unwrap();
    s.finish_client_spell(client, cast).await;
    assert!(s.entity.clients[&client].casting.song.is_some());
}

/// Client::ActivateAlternateAdvancementAbility -> CastSpell (aa.cpp:1348): a spell AA with a cast time runs
/// DoCastingChecksOnCaster, so a silenced caster cannot start it.
#[tokio::test]
async fn a_silenced_caster_cannot_start_a_spell_aa() {
    let (mut s, client, npc) = world(5);
    let mut sp = spell(705, -100, 5, true);
    sp.formula.cast_time = 3000;
    let entry = Arc::new(sp);
    s.spells.insert_for_test((*entry).clone());
    s.entity.clients.get_mut(&client).unwrap().buffs.silenced = true;
    assert!(!s.begin_aa_cast(client, entry.clone(), npc, 1, (0, 0)).await);
    assert!(s.entity.clients[&client].casting.active.is_none());
    s.entity.clients.get_mut(&client).unwrap().buffs.silenced = false;
    assert!(s.begin_aa_cast(client, entry, npc, 1, (0, 0)).await);
}

/// DetermineSpellTargets: a pet spell with no pet says NO_PET (255); a corpse spell aimed at a living mob says
/// ONLY_ON_CORPSES (221) and at nothing SPELL_NEED_TAR (214) (spells.cpp:2048, 2076).
#[tokio::test]
async fn a_pet_or_corpse_spell_without_its_target_says_why() {
    let (s, client, npc) = world(5);
    let mob = s.spell_mob(client).unwrap();
    let pet = spell(706, -100, 14, false);
    assert_eq!(s.cast_center_why(client, 0, &pet, &mob, false), Err(255));
    let corpse = spell(707, -100, 15, false);
    assert_eq!(
        s.cast_center_why(client, npc, &corpse, &mob, false),
        Err(221)
    );
    assert_eq!(s.cast_center_why(client, 0, &corpse, &mob, false), Err(214));
}

/// SpellFinished (spells.cpp:2508): a group buff aimed with /tgb at a player past its AE range is refused.
#[tokio::test]
async fn a_group_buff_with_tgb_on_a_distant_player_is_out_of_range() {
    let (mut s, client, _npc) = world(5);
    s.rules.set("Character:EnableTGB", "true");
    s.entity.clients.get_mut(&client).unwrap().tgb = true;
    let mut c = Client::new("127.0.0.1:9".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.position = [500.0, 0.0, 0.0, 0.0];
    let far = s.entity.add_client(c);
    let mut buff = spell(708, 4, 41, false);
    buff.formula.good_effect = 1;
    buff.formula.buff_duration = 100;
    buff.formula.buff_duration_formula = 3;
    buff.aoe_range = 40.0;
    buff.formula.classes[7] = 255;
    let mob = s.spell_mob(client).unwrap();
    assert_eq!(
        s.cast_center_why(client, far, &buff, &mob, false),
        Err(TARGET_OUT_OF_RANGE)
    );
}

/// An item click whose item left its slot while the cast ran says so and stops: the C++ (spells.cpp:1734 with
/// GetItemSlotToConsumeCharge, 7399) interrupts but still lands the spell, which would give a clicky for free;
/// the cast stops here instead (a guard kept beyond the C++).
#[tokio::test]
async fn a_click_whose_item_is_gone_does_not_land() {
    let (mut s, client, npc) = world(5);
    let sp = Arc::new(spell(709, -100, 5, true));
    s.spells.insert_for_test((*sp).clone());
    let cast = Cast {
        spell: sp,
        target: Some(npc),
        slot: 22,
        origin: s.entity.clients[&client].position,
        attacks: 0,
        mana: 0,
        timer: Timer::new(0),
        ai_index: 0,
        resist_adjust: 0,
        item_slot: 23,
        item_pays: false,
        aa_rank: 0,
        recast: None,
        event_target: None,
        no_cast_event: false,
    };
    assert!(!s.finish_client_spell_inner(client, &cast, true).await);
    assert_eq!(s.entity.npcs[&npc].current_hp, 10_000);
    assert!(
        s.entity.clients[&client]
            .outbox
            .iter()
            .any(|(_, b)| String::from_utf8_lossy(b).contains("Active casting item not found"))
    );
}

/// Another item moved into the slot while the cast ran is not the one that was clicked: the click lands
/// only when the item there, or an augment of it, has this click effect (no free charge).
#[tokio::test]
async fn a_click_lands_only_with_an_item_of_its_effect_in_the_slot() {
    let item = |effect: i32| {
        crate::item_instance::ItemInstance::new(
            crate::item_instance::test_item(4100, |d| d.Click.Effect = effect),
            1,
            &mut crate::item_instance::Serials::default(),
        )
    };
    for (own, augment, lands) in [(0, None, false), (709, None, true), (0, Some(709), true)] {
        let (mut s, client, npc) = world(5);
        let sp = Arc::new(spell(709, -100, 5, true));
        s.spells.insert_for_test((*sp).clone());
        let mut there = item(own);
        if let Some(effect) = augment {
            there.contents.insert(0, item(effect));
        }
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.items.inv.put_item(23, there);
        let cast = Cast {
            spell: sp,
            target: Some(npc),
            slot: 22,
            origin: c.position,
            attacks: 0,
            mana: 0,
            timer: Timer::new(0),
            ai_index: 0,
            resist_adjust: 0,
            item_slot: 23,
            item_pays: false,
            aa_rank: 0,
            recast: None,
            event_target: None,
            no_cast_event: false,
        };
        s.finish_client_spell_inner(client, &cast, true).await;
        assert_eq!(
            s.entity.npcs[&npc].current_hp < 10_000,
            lands,
            "item {own}, augment {augment:?}"
        );
    }
}

/// A click that would pay a charge when it began lands only with an item that pays one: not a copy with no
/// charge left or an augment of the same effect swapped in; another stack or copy with charges does.
#[tokio::test]
async fn a_click_that_began_with_a_charge_pays_one() {
    let item = |effect: i32, charges: i16| {
        crate::item_instance::ItemInstance::new(
            crate::item_instance::test_item(4100, |d| {
                (d.Click.Effect, d.MaxCharges) = (effect, 5);
                (d.Classes, d.Races, d.Slots) = (0xffff, 0xffff, 0xff_ffff);
            }),
            charges,
            &mut crate::item_instance::Serials::default(),
        )
    };
    for (own, augment, charges, left) in [
        (709, false, 0, None),
        (0, true, 1, None),
        (709, false, 3, Some(2)),
    ] {
        let (mut s, client, npc) = world(5);
        let sp = Arc::new(spell(709, -100, 5, true));
        s.spells.insert_for_test((*sp).clone());
        let inv = &mut s.entity.clients.get_mut(&client).unwrap().items.inv;
        inv.put_item(23, item(709, 5));
        s.cast_spell_from_item_slot(client, npc, &sp, 23, 1000)
            .await;
        let c = s.entity.clients.get_mut(&client).unwrap();
        let cast = c.casting.active.take().expect("casting");
        let mut there = item(own, charges);
        if augment {
            there.contents.insert(0, item(709, 1));
        }
        c.items.inv.put_item(23, there);
        s.finish_client_spell_inner(client, &cast, true).await;
        assert_eq!(
            s.entity.npcs[&npc].current_hp < 10_000,
            left.is_some(),
            "item {own}, augment {augment}, charges {charges}"
        );
        if let Some(left) = left {
            let inv = &s.entity.clients[&client].items.inv;
            assert_eq!(inv.get(23).unwrap().charges, left);
        }
    }
}

/// SpellFinished starts a spell reuse timer only for a recast_time over 1000 ms (spells.cpp:2812).
#[tokio::test]
async fn a_spell_with_a_short_recast_starts_no_reuse_timer() {
    let (mut s, client, npc) = world(5);
    let mut sp = spell(710, -100, 5, true);
    sp.formula.recast_time = 500;
    s.spells.insert_for_test(sp);
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.pp.mem_spells[0] = 710;
    c.max_mana = 100;
    c.mana = 100;
    s.handle_cast_spell(client, &gem_cast(0, 710, npc)).await;
    assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 100, "it landed");
    assert!(!s.entity.clients[&client].casting.recast.contains_key(&710));
}

/// CastedSpellFinished: Client::MemorizeSpell takes any slot inside the spellbook (spells.cpp:1824, client.cpp:3346),
/// so an item click refreshes its slot too.
#[tokio::test]
async fn an_item_click_sends_the_memorize_refresh_of_its_slot() {
    let (mut s, client, _npc) = world(5);
    let sp = spell(711, 5, 6, false);
    s.spells.insert_for_test(sp.clone());
    s.entity.clients.get_mut(&client).unwrap().outbox.clear();
    s.cast_spell_from_item_slot(client, client, &Arc::new(sp), -1, 0)
        .await;
    let memorized = s.entity.clients[&client]
        .outbox
        .iter()
        .any(|(op, b)| *op == eq_rof2::ops::OP_MemorizeSpell && b[0..4] == 22u32.to_le_bytes());
    assert!(memorized);
}

/// Client::CheckFizzle: a GM's gem cast says why it cannot fizzle. InterruptSpell: the players near a bard who
/// misses a note read MISSED_NOTE_OTHER (1219), not the plain interrupt line.
#[tokio::test]
async fn a_gm_hears_why_it_cannot_fizzle_and_a_missed_note_reads_as_one() {
    let (mut s, client, npc) = world(5);
    s.spells.insert_for_test(spell(702, -100, 5, true));
    s.entity.clients.get_mut(&client).unwrap().pp.mem_spells[0] = 702;
    s.handle_cast_spell(client, &gem_cast(0, 702, npc)).await;
    assert!(s.entity.clients[&client].outbox.iter().any(|(_, b)| {
        String::from_utf8_lossy(b).contains("GM flag prevents you from fizzling")
    }));
    let mut c = Client::new("127.0.0.1:9".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    let other = s.entity.add_client(c);
    s.send_cast_interrupt(client, 702, 0, crate::bard::MISS_NOTE);
    let seen: Vec<u32> = s.entity.clients[&other]
        .outbox
        .iter()
        .filter(|(o, _)| *o == eq_rof2::ops::OP_InterruptCast)
        .map(|(_, b)| u32::from_le_bytes(b[4..8].try_into().unwrap()))
        .collect();
    assert_eq!(seen, [1219]);
}

/// DoCastSpell: a cast without the mana for it is INSUFFICIENT_MANA (199) and does not land.
#[tokio::test]
async fn too_little_mana_says_so() {
    let (mut s, client, npc) = world(5);
    let mut sp = spell(703, -100, 5, true);
    sp.formula.mana = 50;
    s.spells.insert_for_test(sp);
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.pp.mem_spells[0] = 703;
    c.mana = 10;
    s.handle_cast_spell(client, &gem_cast(0, 703, npc)).await;
    assert_eq!(s.entity.npcs[&npc].current_hp, 10_000);
    assert!(s.entity.clients[&client].outbox.iter().any(|(o, p)| {
        *o == eq_rof2::ops::OP_SimpleMessage
            && u32::from_le_bytes(p[0..4].try_into().unwrap()) == INSUFFICIENT_MANA
    }));
}

/// CastedSpellFinished (spells.cpp:1417): the spell's reuse timer is read when the cast finishes, not when it begins:
/// a gem spell that still recasts is begun, and when its cast time is over says "Spell recast time not yet
/// met." (SPELL_RECAST) and frees the gem with no mana taken. Before, the cast was refused at once.
#[tokio::test]
async fn a_spell_that_still_recasts_says_so_when_its_cast_finishes() {
    let (mut s, client, npc) = world(5);
    let mut sp = spell(710, -100, 5, true);
    sp.formula.recast_time = 60_000;
    sp.formula.mana = 5;
    s.spells.insert_for_test(sp);
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.pp.mem_spells[0] = 710;
    c.max_mana = 100;
    c.mana = 100;
    s.handle_cast_spell(client, &gem_cast(0, 710, npc)).await;
    assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 100);
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.casting.recovery = None;
    let mana = c.mana;
    c.outbox.clear();
    s.handle_cast_spell(client, &gem_cast(0, 710, npc)).await;
    let c = &s.entity.clients[&client];
    assert_eq!(
        s.entity.npcs[&npc].current_hp,
        10_000 - 100,
        "not cast again"
    );
    assert_eq!(c.mana, mana, "no mana taken");
    let has = |op, first: Option<u32>| {
        c.outbox
            .iter()
            .any(|(o, b)| *o == op && first.is_none_or(|f| b[..4] == f.to_le_bytes()))
    };
    assert!(
        has(eq_rof2::ops::OP_SimpleMessage, Some(236)),
        "SPELL_RECAST"
    );
    assert!(has(eq_rof2::ops::OP_ManaChange, None), "the gem is free");
}

/// Handle_OP_CastSpell / CastSpell (client_packet.cpp:4396, spells.cpp:741): a gem that does not hold the spell is
/// answered with nothing, and a cast with no target at all frees the spell bar and says nothing (the client itself
/// stops a cast it has no target for): no interrupt and no message. Before, both sent OP_InterruptCast.
#[tokio::test]
async fn a_cast_that_cannot_begin_is_answered_with_the_spell_bar_only() {
    let (mut s, client, npc) = world(5);
    s.spells.insert_for_test(spell(712, -10, 5, true));
    s.entity.clients.get_mut(&client).unwrap().pp.mem_spells[0] = 712;
    let quiet = |s: &Server| {
        s.entity.clients[&client]
            .outbox
            .iter()
            .all(|(op, _)| *op == eq_rof2::ops::OP_ManaChange)
    };
    s.entity.clients.get_mut(&client).unwrap().outbox.clear();
    s.handle_cast_spell(client, &gem_cast(3, 712, npc)).await;
    assert!(
        s.entity.clients[&client].outbox.is_empty(),
        "a gem of another spell"
    );
    s.handle_cast_spell(client, &gem_cast(0, 712, 0)).await;
    let out = &s.entity.clients[&client].outbox;
    assert!(
        !out.is_empty() && quiet(&s),
        "no target: only the spell bar"
    );
    assert_eq!(s.entity.npcs[&npc].current_hp, 10_000);
}

/// SpellFinished hands a single target to SpellOnTarget as it is (spells.cpp:2574): a heal a player casts at a
/// hostile NPC plays its cast action, says SPELL_NO_HOLD (263) and takes the mana. Before, the cast ended when the
/// target list came out empty, with only the spell bar enabled.
#[tokio::test]
async fn a_heal_cast_at_an_enemy_does_not_take_hold_and_costs_mana() {
    let (mut s, client, npc) = world(5);
    let mut heal = spell(716, 50, 5, false);
    heal.formula.good_effect = 1;
    heal.formula.buff_duration = 0;
    heal.formula.buff_duration_formula = 0;
    heal.formula.mana = 5;
    s.spells.insert_for_test(heal);
    s.entity.npcs.get_mut(&npc).unwrap().allow_beneficial = false;
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.pp.gm = 0;
    c.pp.mem_spells[0] = 716;
    c.max_mana = 100;
    c.mana = 100;
    c.outbox.clear();
    // the fizzle roll of a player who is no GM passes only above the chance: a roll of 100 always does
    s.zone.as_mut().unwrap().spawns.random = Box::new(crate::random::Scripted::new(&[100.0; 64]));
    s.handle_cast_spell(client, &gem_cast(0, 716, npc)).await;
    let c = &s.entity.clients[&client];
    let has = |op, first: Option<u32>| {
        c.outbox
            .iter()
            .any(|(o, b)| *o == op && first.is_none_or(|f| b[..4] == f.to_le_bytes()))
    };
    assert!(has(eq_rof2::ops::OP_Action, None), "the cast action");
    assert!(
        has(eq_rof2::ops::OP_SimpleMessage, Some(263)),
        "SPELL_NO_HOLD"
    );
    assert_eq!(c.mana, 95, "the mana is taken");
}

/// SpellOnTarget (spells.cpp:3915-3924): a damage spell a player casts at its own pet is an attack `IsAttackAllowed` refuses
/// ("can't damage own pet"): it says SPELL_NO_HOLD, sends no cast action, lands nothing and still takes the mana. Before,
/// the cast ended in silence.
#[tokio::test]
async fn a_detrimental_spell_on_the_casters_own_pet_does_not_take_hold() {
    let (mut s, client, npc) = world(5);
    let mut dot = spell(717, -100, 5, true);
    dot.formula.mana = 5;
    s.spells.insert_for_test(dot);
    s.entity.npcs.get_mut(&npc).unwrap().pet =
        Some(crate::pets::PetState::new(client, Vec::new(), 0, 0, 0));
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.pp.gm = 0;
    c.pp.mem_spells[0] = 717;
    c.max_mana = 100;
    c.mana = 100;
    c.outbox.clear();
    // the fizzle roll of a player who is no GM passes only above the chance: a roll of 100 always does
    s.zone.as_mut().unwrap().spawns.random = Box::new(crate::random::Scripted::new(&[100.0; 64]));
    s.handle_cast_spell(client, &gem_cast(0, 717, npc)).await;
    let c = &s.entity.clients[&client];
    let has = |op, first: Option<u32>| {
        c.outbox
            .iter()
            .any(|(o, b)| *o == op && first.is_none_or(|f| b[..4] == f.to_le_bytes()))
    };
    assert!(
        has(eq_rof2::ops::OP_SimpleMessage, Some(263)),
        "SPELL_NO_HOLD"
    );
    assert!(!has(eq_rof2::ops::OP_Action, None), "no cast action");
    assert_eq!(c.mana, 95, "the mana is taken");
    assert_eq!(s.entity.npcs[&npc].current_hp, 10_000);
}

/// SpellOnTarget (spells.cpp:3915-3924) asks all of `IsAttackAllowed`: a player's nuke on their own bot (aggro.cpp:766,
/// `Bot::IsBotAttackAllowed`) or on a mount (:759) says SPELL_NO_HOLD, sends no cast action, lands nothing and still takes
/// the mana. Before, only the PVP matrix, the damage immunities and the own pet were asked: the nuke hit the bot.
#[tokio::test]
async fn a_detrimental_spell_on_an_own_bot_or_a_mount_does_not_take_hold() {
    for mount in [false, true] {
        let (mut s, client, npc) = world(5);
        let mut nuke = spell(717, -100, 0, true);
        nuke.formula.mana = 5;
        s.spells.insert_for_test(nuke);
        let victim = if mount {
            s.entity.npcs.get_mut(&npc).unwrap().is_horse = true;
            npc
        } else {
            let row = eq_db_repos::tables::bot_data::BotData {
                name: "Ownbot".into(),
                race: 1,
                class_: 1,
                level: 20,
                hp: 500,
                ..Default::default()
            };
            let bot = s.add_bot(crate::bot::spawn::bot_from_data(&row, None));
            let n = s.entity.npcs.get_mut(&bot).unwrap();
            n.bot.as_mut().unwrap().owner = Some(client);
            n.position = [1.0, 1.0, 0.0, 0.0];
            bot
        };
        let hp = s.entity.npcs[&victim].current_hp;
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.pp.gm = 0;
        c.pp.mem_spells[0] = 717;
        c.max_mana = 100;
        c.mana = 100;
        c.outbox.clear();
        s.zone.as_mut().unwrap().spawns.random =
            Box::new(crate::random::Scripted::new(&[100.0; 64]));
        s.handle_cast_spell(client, &gem_cast(0, 717, victim)).await;
        let c = &s.entity.clients[&client];
        let has = |op, first: Option<u32>| {
            c.outbox
                .iter()
                .any(|(o, b)| *o == op && first.is_none_or(|f| b[..4] == f.to_le_bytes()))
        };
        assert!(
            has(eq_rof2::ops::OP_SimpleMessage, Some(263)),
            "SPELL_NO_HOLD, mount {mount}"
        );
        assert!(
            !has(eq_rof2::ops::OP_Action, None),
            "no cast action, mount {mount}"
        );
        assert_eq!(c.mana, 95, "the mana is taken, mount {mount}");
        assert_eq!(s.entity.npcs[&victim].current_hp, hp, "mount {mount}");
    }
}

/// A bot's pet answers through its bot, which is no NPC to `IsAttackAllowed`'s matrix (bot.h:326,
/// `Bot::IsBotAttackAllowed` bot.cpp:5663): no player, and no bot, may attack it, nor it them, without the PVP flags; an
/// NPC may. Before, the pet counted as its own owner: a player's nuke and melee hit it, and its spells the player.
#[test]
fn a_bots_pet_is_attacked_as_its_bot_is() {
    let (mut s, client, npc) = world(5);
    let row = |name: &str| eq_db_repos::tables::bot_data::BotData {
        name: name.into(),
        race: 1,
        class_: 1,
        level: 20,
        hp: 500,
        ..Default::default()
    };
    let [bot, other] = ["Ownbot", "Otherbot"].map(|name| {
        let id = s.add_bot(crate::bot::spawn::bot_from_data(&row(name), None));
        s.entity
            .npcs
            .get_mut(&id)
            .unwrap()
            .bot
            .as_mut()
            .unwrap()
            .owner = Some(client);
        id
    });
    let pet = s.add_npc(Npc::new(
        Arc::new(NpcType {
            max_hp: 100,
            current_hp: 100,
            level: 10,
            ..Default::default()
        }),
        0,
        [1.0, 1.0, 0.0, 0.0],
        None,
    ));
    s.entity.npcs.get_mut(&pet).unwrap().pet =
        Some(crate::pets::PetState::new(bot, Vec::new(), 0, 0, 0));
    assert!(!s.attack_allowed_rules(client, pet), "a player on the pet");
    assert!(!s.attack_allowed_rules(pet, client), "the pet on a player");
    assert!(!s.attack_allowed_rules(other, pet), "a bot on the pet");
    assert!(s.attack_allowed_rules(npc, pet), "an NPC on the pet");
    assert!(s.attack_allowed_rules(pet, npc), "the pet on an NPC");
    s.entity.clients.get_mut(&client).unwrap().pp.pvp = 1;
    assert!(s.attack_allowed_rules(client, pet), "both flagged");
}

/// aggro.cpp:730 asks the zone before :739's "you can attack yourself": where no combat is done, a detrimental spell on
/// oneself does not take hold either, nor does an NPC's on a player (`SpellOnTarget` asks every caster). Before, both
/// landed.
#[tokio::test]
async fn a_detrimental_spell_on_oneself_needs_a_combat_zone() {
    for can_combat in [false, true] {
        let (mut s, client, npc) = world(5);
        s.zone.as_mut().unwrap().can_combat = can_combat;
        s.entity.clients.get_mut(&client).unwrap().pp.gm = 0;
        let nuke = spell(719, -100, 0, true);
        s.spells.insert_for_test(nuke.clone());
        let mob = s.spell_mob(client).unwrap();
        assert_eq!(
            s.land_spell(client, client, &mob, &nuke).await,
            can_combat,
            "combat {can_combat}"
        );
        let mob = s.spell_mob(npc).unwrap();
        assert_eq!(
            s.land_spell(npc, client, &mob, &nuke).await,
            can_combat,
            "an NPC, combat {can_combat}"
        );
    }
}

/// An implied target that fails the checks is `StopCastSpell` (spells.cpp:186): the spell bar is freed, nothing is
/// interrupted. Before, the client read that its spell was interrupted.
#[tokio::test]
async fn a_refused_implied_target_is_not_an_interrupt() {
    let (mut s, client, _npc) = world(5);
    s.rules.set("Spells:UseSpellImpliedTargeting", "true");
    let mut nuke = spell(720, -100, 0, true);
    nuke.pcnpc_only = 2;
    s.spells.insert_for_test(nuke);
    let mut c = Client::new("127.0.0.1:9".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.combat.target = Some(client);
    let friend = s.entity.add_client(c);
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.pp.mem_spells[0] = 720;
    c.outbox.clear();
    s.handle_cast_spell(client, &gem_cast(0, 720, friend)).await;
    let c = &s.entity.clients[&client];
    assert!(
        !c.outbox
            .iter()
            .any(|(o, _)| *o == eq_rof2::ops::OP_InterruptCast),
        "no interrupt"
    );
    assert!(
        c.outbox
            .iter()
            .any(|(o, _)| *o == eq_rof2::ops::OP_ManaChange),
        "the spell bar is enabled"
    );
}

/// CastSpell (spells.cpp:196-201): a cast the target checks refuse (a charm while the caster has a pet) says why
/// (ONLY_ONE_PET) and `StopCastSpell(spell_id, true)` frees the spell bar: no OP_InterruptCast and no "Your spell is
/// interrupted". Before, the interrupt went out too.
#[tokio::test]
async fn a_cast_the_target_checks_refuse_is_not_an_interrupt() {
    let (mut s, client, npc) = world(5);
    let mut charm = spell(718, 0, 5, true);
    charm.formula.effect_id[0] = 22;
    charm.formula.mana = 5;
    s.spells.insert_for_test(charm);
    s.entity.npcs.get_mut(&npc).unwrap().pet =
        Some(crate::pets::PetState::new(client, Vec::new(), 0, 0, 0));
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.pp.mem_spells[0] = 718;
    c.max_mana = 100;
    c.mana = 100;
    c.outbox.clear();
    s.handle_cast_spell(client, &gem_cast(0, 718, npc)).await;
    let c = &s.entity.clients[&client];
    let has = |op, first: Option<u32>| {
        c.outbox
            .iter()
            .any(|(o, b)| *o == op && first.is_none_or(|f| b[..4] == f.to_le_bytes()))
    };
    assert!(
        has(eq_rof2::ops::OP_SimpleMessage, Some(246)),
        "ONLY_ONE_PET"
    );
    assert!(!has(eq_rof2::ops::OP_InterruptCast, None), "no interrupt");
    assert!(
        has(eq_rof2::ops::OP_ManaChange, None),
        "the spell bar is free"
    );
    assert_eq!(c.mana, 100, "no mana taken");
}

/// DetermineSpellTargets (spells.cpp:1936-2002): a body type spell (here an undead one) aimed at a mob of another body
/// is refused when the cast finishes with CANNOT_AFFECT_NPC (251); a gem of another spell is answered with nothing even
/// for a silenced caster. Before, the first was refused without a word and the second with the silence line.
#[tokio::test]
async fn a_body_type_refusal_is_told_and_a_wrong_gem_stays_silent() {
    let (mut s, client, npc) = world(5);
    let mut sp = spell(715, -10, crate::spell_targets::st::UNDEAD, true);
    sp.formula.mana = 5;
    s.spells.insert_for_test(sp);
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.pp.mem_spells[0] = 715;
    c.max_mana = 100;
    c.mana = 100;
    c.outbox.clear();
    s.handle_cast_spell(client, &gem_cast(0, 715, npc)).await;
    let told = |s: &Server, id: u32| {
        s.entity.clients[&client]
            .outbox
            .iter()
            .any(|(o, b)| *o == eq_rof2::ops::OP_SimpleMessage && b[..4] == id.to_le_bytes())
    };
    assert!(told(&s, 251), "CANNOT_AFFECT_NPC");
    assert_eq!(s.entity.npcs[&npc].current_hp, 10_000);
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.buffs.silenced = true;
    c.outbox.clear();
    s.handle_cast_spell(client, &gem_cast(4, 715, npc)).await;
    assert!(s.entity.clients[&client].outbox.is_empty());
}

/// SpellFinished (spells.cpp:2518): the target's range is looked at when the cast finishes, after the cast began and
/// its time ran: "Your target is out of range" (TARGET_OUT_OF_RANGE) and StopCasting, with no interrupt and no mana
/// taken. Before, the cast was refused at once with OP_InterruptCast.
#[tokio::test]
async fn a_target_out_of_range_is_told_when_the_cast_finishes() {
    let (mut s, client, npc) = world(5);
    let mut sp = spell(713, -10, 5, true);
    sp.formula.mana = 5;
    s.spells.insert_for_test(sp);
    s.entity.npcs.get_mut(&npc).unwrap().position = [5000.0, 0.0, 0.0, 0.0];
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.pp.mem_spells[0] = 713;
    c.max_mana = 100;
    c.mana = 100;
    c.outbox.clear();
    s.handle_cast_spell(client, &gem_cast(0, 713, npc)).await;
    let c = &s.entity.clients[&client];
    let sent = |op, first: Option<u32>| {
        c.outbox
            .iter()
            .any(|(o, b)| *o == op && first.is_none_or(|f| b[..4] == f.to_le_bytes()))
    };
    assert!(sent(eq_rof2::ops::OP_SimpleMessage, Some(100)));
    assert!(!sent(eq_rof2::ops::OP_InterruptCast, None));
    assert!(sent(eq_rof2::ops::OP_ManaChange, None), "StopCasting");
    assert_eq!(c.mana, 100);
}

/// `Mob::SpellFinished` takes the mana with `Mob::SetMana` (mob.h:671, not virtual), which reports nothing: the client
/// gets StopCasting's OP_ManaChange (keepcasting 0, the spell, its gem) first, and the report of `CheckManaEndUpdate`
/// (keepcasting 1, no spell, slot -1) with the next `mana_timer` tick. Found by the differential `spells` scenario:
/// the zone reported the new mana at once, with the spell, before StopCasting's packet.
#[tokio::test]
async fn the_mana_a_cast_costs_is_reported_by_the_timer_after_stop_casting() {
    let (mut s, client, npc) = world(5);
    let mut sp = spell(703, -100, 5, true);
    sp.formula.mana = 50;
    s.spells.insert_for_test(sp);
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.pp.mem_spells[0] = 703;
    c.mana = 100;
    c.max_mana = 100;
    c.vitals.last_reported_mana = 100;
    c.outbox.clear();
    s.handle_cast_spell(client, &gem_cast(0, 703, npc)).await;
    let changes = |s: &Server| -> Vec<Vec<u8>> {
        s.entity.clients[&client]
            .outbox
            .iter()
            .filter(|(o, _)| *o == eq_rof2::ops::OP_ManaChange)
            .map(|(_, b)| b.clone())
            .collect()
    };
    assert_eq!(s.entity.clients[&client].mana, 50);
    let first = changes(&s);
    assert_eq!(first.len(), 1, "{first:?}");
    assert_eq!(first[0][12], 0, "StopCasting's keepcasting");
    assert_eq!(first[0][8..12], 703u32.to_le_bytes());
    // the timer's report
    s.entity
        .clients
        .get_mut(&client)
        .unwrap()
        .check_mana_end_update();
    let second = changes(&s);
    assert_eq!(second.len(), 2);
    assert_eq!(second[1][12], 1);
    assert_eq!(second[1][8..12], 0u32.to_le_bytes());
}

/// A spell's reuse time of more than a second is a persistent timer (`pTimerSpellStart + spell`): it
/// is stored with the character, and the next zone shows the gem with the time that is left and
/// refuses the cast. (Before: the timer lived in the zone only, so a zone change made the spell ready.)
/// Spells that share a reuse timer (`EndurTimerIndex`) wait together: the client is told with
/// OP_LinkedReuse, and the other spell's cast is refused.
#[tokio::test]
async fn a_spell_reuse_timer_follows_the_character_and_linked_spells_wait_together() {
    use crate::ptimer::{LINKED_SPELL_REUSE_START, SPELL_START};
    let (mut s, client, npc) = world(5);
    for id in [700, 701] {
        let mut sp = spell(id, -100, 5, true);
        sp.formula.recast_time = 60_000;
        sp.extra.ints.endur_timer_index = 3;
        s.spells.insert_for_test(sp);
    }
    {
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.pp.mem_spells[0] = 700;
        c.pp.mem_spells[1] = 701;
    }
    s.handle_cast_spell(client, &gem_cast(0, 700, npc)).await;
    assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 100);
    let now = crate::unix_now() as u32;
    let c = s.entity.clients.get_mut(&client).unwrap();
    // 59 when the clock's second ticked between the cast and `now`
    assert!((59..=60).contains(&c.ptimers.remaining(SPELL_START + 700, now)));
    assert!((59..=60).contains(&c.ptimers.remaining(LINKED_SPELL_REUSE_START + 3, now)));
    let start = crate::timer::current_time() / 1000;
    let linked: Vec<_> = c
        .outbox
        .iter()
        .filter(|(op, _)| *op == eq_rof2::ops::OP_LinkedReuse)
        .map(|(_, b)| b.to_vec())
        .collect();
    assert_eq!(
        linked,
        vec![
            [
                3u32.to_le_bytes(),
                (start + 60).to_le_bytes(),
                start.to_le_bytes()
            ]
            .concat()
        ],
        "timer 3, its end, its start"
    );
    // the gem's refresh: slot 0, the spell, memSpellSpellbar, no reduction
    let bar: Vec<_> = c
        .outbox
        .iter()
        .filter(|(op, _)| *op == eq_rof2::ops::OP_MemorizeSpell)
        .map(|(_, b)| b.to_vec())
        .collect();
    assert_eq!(
        bar,
        vec![
            [
                0u32.to_le_bytes(),
                700u32.to_le_bytes(),
                3u32.to_le_bytes(),
                0u32.to_le_bytes()
            ]
            .concat()
        ]
    );
    // the spell that shares the timer waits too, and the cast bar is free again (StopCastSpell)
    c.casting.recovery = None;
    c.outbox.clear();
    s.handle_cast_spell(client, &gem_cast(1, 701, npc)).await;
    assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 100);
    assert!(
        s.entity.clients[&client]
            .outbox
            .iter()
            .any(|(op, _)| *op == eq_rof2::ops::OP_ManaChange)
    );
    // the next zone: the timers came with the character
    let ptimers = s.entity.clients[&client].ptimers.clone();
    let mut next = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    next.pp.mem_spells[0] = 700;
    next.pp.mem_spells[1] = 701;
    next.pp.mem_spells[2] = u32::MAX;
    next.ptimers = ptimers;
    next.restore_spell_recasts(now + 20);
    // a feared caster casts nothing, and its spell bar is freed
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.pp.mem_spells[2] = 702;
    c.buffs.feared = true;
    c.outbox.clear();
    s.spells.insert_for_test(spell(702, -100, 5, true));
    s.handle_cast_spell(client, &gem_cast(2, 702, npc)).await;
    assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 100);
    let c = s.entity.clients.get_mut(&client).unwrap();
    assert!(
        c.outbox
            .iter()
            .any(|(op, _)| *op == eq_rof2::ops::OP_ManaChange)
    );
    c.buffs.feared = false;
    // a cast of the spell itself is refused at once, the cast bar freed and nothing said: its linked reuse timer
    // is not ready (DoCastingChecksOnCaster, spells.cpp:574)
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.outbox.clear();
    s.handle_cast_spell(client, &gem_cast(0, 700, npc)).await;
    assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 100);
    let out = &s.entity.clients[&client].outbox;
    assert!(out.iter().any(|(op, _)| *op == eq_rof2::ops::OP_ManaChange));
    assert_eq!({ next.pp.spellSlotRefresh }[..3], [40_000, 0, 0]);
    assert_eq!(next.casting.recast[&700].remaining(), 40_000);
    assert!(!next.casting.recast.contains_key(&701));
    // a script's reset of the cast bar clears both and tells the client the linked timer is over
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.outbox.clear();
    s.quest_cooldown_set(client, "ResetAllCastbarCooldowns", [0.0; 4])
        .await;
    let c = s.entity.clients.get_mut(&client).unwrap();
    assert_eq!(c.ptimers.remaining(SPELL_START + 700, now), 0);
    assert!(s.linked_spell_reuse_ready(client, 3));
    let c = s.entity.clients.get_mut(&client).unwrap();
    assert!(
        c.outbox
            .iter()
            .any(|(op, _)| *op == eq_rof2::ops::OP_LinkedReuse)
    );
}

/// `Mob::StopCasting` (zone/spells.cpp:1364): `casting_slot` of the OP_ManaChange is the gem when the cast came from
/// one (`casting_spell_slot < MaxGems`) and -1 for everything else (an AA is slot 0xFF, an item 22).
/// Before, the AA and item casts told the client slot 255 / 22.
#[tokio::test]
async fn the_mana_report_of_an_aa_or_item_cast_names_no_gem() {
    let (mut s, client, _npc) = world(5);
    for (slot, wire) in [
        (3, 3i32),
        (11, 11),
        (12, -1),
        (22, -1),
        (0xFF, -1),
        (-1, -1),
    ] {
        s.entity.clients.get_mut(&client).unwrap().outbox.clear();
        s.send_spell_mana(client, 700, slot, false);
        let (_, mc) = s.entity.clients[&client]
            .outbox
            .iter()
            .find(|(o, _)| *o == eq_rof2::ops::OP_ManaChange)
            .expect("a mana change");
        assert_eq!(mc[16..20], wire.to_le_bytes(), "slot {slot}");
    }
}

/// `Mob::CastedSpellFinished` (spells.cpp:1419): a gem spell's reuse is the persistent timer's, in whole seconds, and `SpellFinished`
/// cuts the recast time to whole seconds (spells.cpp:2813: 4500 ms is 4 s). A recast of 4.5 s asked for 4.4 s after the request of
/// the cast before (3 s of casting and 1.4 s later) lands, where the millisecond timer of the zone said 3.1 s are left.
/// Before, the millisecond timer answered and every other request of such a spell was refused.
#[tokio::test]
async fn a_recast_of_four_and_a_half_seconds_is_over_after_four() {
    let (mut s, client, npc) = world(5);
    let mut sp = spell(700, -100, 5, true);
    sp.formula.recast_time = 4500;
    s.spells.insert_for_test(sp);
    s.entity.clients.get_mut(&client).unwrap().pp.mem_spells[2] = 700;
    s.handle_cast_spell(client, &gem_cast(2, 700, npc)).await;
    assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 100);
    let ty = crate::ptimer::SPELL_START + 700;
    let now = crate::unix_now() as u32;
    let c = s.entity.clients.get_mut(&client).unwrap();
    assert_eq!(c.ptimers.remaining(ty, now), 4, "4500 ms are 4 s");
    // 4 s on the persistent timer's clock: the zone's timer of 4.5 s has 0.4 s to run
    c.ptimers.start(ty, 4, now - 4);
    c.casting.recovery = None;
    s.handle_cast_spell(client, &gem_cast(2, 700, npc)).await;
    assert_eq!(
        s.entity.npcs[&npc].current_hp,
        10_000 - 200,
        "the second cast lands"
    );
    // a timer that still runs refuses
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.casting.recovery = None;
    s.handle_cast_spell(client, &gem_cast(2, 700, npc)).await;
    assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 200, "refused");
}

/// `Mob::CastSpell` refuses a cast while one is going on or the last one is still recovering with
/// `StopCastSpell`, which sends `SendSpellBarEnable`: OP_ManaChange for the gem the spell is memorised in
/// (`FindMemmedSpellBySpellID`), keepcasting 0. Before, the refusal was silent, and the client, which
/// locks the gem when it sends the cast, left it grey for good ("You haven't recovered yet...").
#[tokio::test]
async fn a_refused_cast_frees_the_gem_it_came_from() {
    let (mut s, client, npc) = world(5);
    let mut sp = spell(700, -100, 5, true);
    sp.formula.recovery_time = 1500;
    sp.formula.recast_time = 7000;
    s.spells.insert_for_test(sp);
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.pp.mem_spells[2] = 700;
    s.handle_cast_spell(client, &gem_cast(2, 700, npc)).await;
    let c = s.entity.clients.get_mut(&client).unwrap();
    assert!(
        c.casting.recovery.is_some(),
        "the cast finished and recovers"
    );

    // the recast timer would answer first: take it away to reach the recovery refusal
    c.casting.recast.clear();
    c.outbox.clear();
    s.handle_cast_spell(client, &gem_cast(2, 700, npc)).await;
    assert_eq!(
        s.entity.npcs[&npc].current_hp,
        10_000 - 100,
        "no second landing"
    );
    let freed: Vec<_> = s.entity.clients[&client]
        .outbox
        .iter()
        .filter(|(op, _)| *op == eq_rof2::ops::OP_ManaChange)
        .map(|(_, b)| (b[8..10].to_vec(), b[12], b[16..20].to_vec()))
        .collect();
    assert_eq!(
        freed,
        vec![(
            700u16.to_le_bytes().to_vec(),
            0,
            2i32.to_le_bytes().to_vec()
        )]
    );
    // it holds for the 10 ms of CastedSpellFinished's delaytimer (spells.cpp:1847), not for the spell's
    // recovery_time of 1500 ms, which upstream never enforces
    crate::timer::set_for_test(10_020);
    let c = s.entity.clients.get_mut(&client).unwrap();
    assert!(c.casting.recovery.as_mut().unwrap().check());
}

fn discipline_cast(spell: u16, target: u16) -> Vec<u8> {
    let mut r: eq_rof2::structs::emu::CastSpell_Struct = eq_rof2::pod::zeroed();
    r.slot = DISCIPLINE_SLOT;
    r.spell_id = u32::from(spell);
    r.inventoryslot = 0xFFFF;
    r.target_id = u32::from(target);
    eq_rof2::pod::to_vec(&r)
}

/// `Handle_OP_CastSpell` and `CastSpell` have no endurance check: a gem spell that has an endurance cost is cast like any
/// other and pays the endurance when it is done ("there are non disc stuff that have end cost", spells.cpp:2770-2776), and one
/// that has more than the caster has pays what it has (`ClampUpper`). Before, such a cast was interrupted at once.
#[tokio::test]
async fn a_gem_spell_with_an_endurance_cost_is_cast_and_pays_it() {
    for (have, left) in [(100, 90), (4, 0)] {
        let (mut s, client, npc) = world(1);
        let mut d = spell(5225, -100, 5, true);
        d.formula.endurance_cost = 10;
        s.spells.insert_for_test(d);
        {
            let c = s.entity.clients.get_mut(&client).unwrap();
            c.position = [1.0, 6.0, 0.0, 0.0];
            c.pp.mem_spells[0] = 5225;
            c.max_end = 200;
            c.endurance = have;
        }
        let mut p: eq_rof2::structs::emu::CastSpell_Struct = eq_rof2::pod::zeroed();
        p.slot = 0;
        p.spell_id = 5225;
        p.target_id = u32::from(npc);
        p.inventoryslot = 0xFFFF;
        s.handle_cast_spell(client, &eq_rof2::pod::to_vec(&p)).await;
        crate::timer::set_for_test(crate::timer::current_time() + 10_000);
        s.process_client_spells().await;
        let c = &s.entity.clients[&client];
        assert!(
            c.outbox
                .iter()
                .all(|(op, _)| *op != eq_rof2::ops::OP_InterruptCast),
            "not interrupted"
        );
        assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 100, "it landed");
        assert_eq!(c.endurance, left, "endurance {have}");
    }
}

/// `Mob::SpellFinished` takes `endurance_cost` as it is (spells.cpp:2772-2776): a negative one gives endurance back, up to
/// the maximum, in a gem cast and in a scripted one (`CastSpell` from a quest). Before, it was taken as 0.
#[tokio::test]
async fn a_negative_endurance_cost_gives_endurance_back() {
    for (have, left) in [(100, 130), (190, 200)] {
        let (mut s, client, npc) = world(1);
        let mut d = spell(5226, -100, 5, true);
        d.formula.endurance_cost = -30;
        s.spells.insert_for_test(d.clone());
        {
            let c = s.entity.clients.get_mut(&client).unwrap();
            c.position = [1.0, 6.0, 0.0, 0.0];
            c.pp.mem_spells[0] = 5226;
            c.max_end = 200;
            c.endurance = have;
        }
        let mut p: eq_rof2::structs::emu::CastSpell_Struct = eq_rof2::pod::zeroed();
        p.slot = 0;
        p.spell_id = 5226;
        p.target_id = u32::from(npc);
        p.inventoryslot = 0xFFFF;
        s.handle_cast_spell(client, &eq_rof2::pod::to_vec(&p)).await;
        crate::timer::set_for_test(crate::timer::current_time() + 10_000);
        s.process_client_spells().await;
        assert_eq!(s.entity.clients[&client].endurance, left, "a gem, {have}");
        s.entity.clients.get_mut(&client).unwrap().endurance = have;
        s.script_spell_costs(client, &Arc::new(d), 0, 0, false)
            .await;
        assert_eq!(
            s.entity.clients[&client].endurance, left,
            "a scripted cast, {have}"
        );
    }
}

/// `Client::UseDiscipline`: a discipline the character has learned is cast through the Discipline slot.
/// It costs its endurance, the client is told the reuse time, and until that time is over a second use
/// is refused with the time left. One that is not learned is interrupted. (Before: every cast through
/// this slot was interrupted, and no spell took endurance.)
#[tokio::test]
async fn a_learned_discipline_costs_endurance_and_starts_its_reuse_timer() {
    let (mut s, client, npc) = world(1);
    let mut d = spell(4500, -100, 5, true);
    d.formula.endurance_cost = 50;
    d.formula.recast_time = 60_000;
    d.extra.ints.endur_timer_index = 2;
    d.extra.ints.is_discipline = 1;
    s.spells.insert_for_test(d);
    {
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.max_end = 200;
        c.endurance = 200;
    }
    let p = discipline_cast(4500, npc);
    // not learned: interrupted, nothing spent
    s.handle_cast_spell(client, &p).await;
    assert_eq!(s.entity.npcs[&npc].current_hp, 10_000);
    assert_eq!(s.entity.clients[&client].endurance, 200);
    assert!(
        s.entity.clients[&client]
            .outbox
            .iter()
            .any(|(op, _)| *op == eq_rof2::ops::OP_InterruptCast)
    );
    // learned
    {
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.pp.disciplines.values[3] = 4500;
        c.outbox.clear();
    }
    s.handle_cast_spell(client, &p).await;
    assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 100);
    let c = &s.entity.clients[&client];
    assert_eq!(c.endurance, 150, "the endurance cost");
    let timer: Vec<_> = c
        .outbox
        .iter()
        .filter(|(op, _)| *op == eq_rof2::ops::OP_DisciplineTimer)
        .map(|(_, b)| b.to_vec())
        .collect();
    assert_eq!(
        timer,
        vec![[2u32.to_le_bytes(), 60u32.to_le_bytes(), 0u32.to_le_bytes()].concat()],
        "timer 2, 60 seconds: the 12 bytes of Client::SendDisciplineTimer (effects.cpp:1015-1027)"
    );
    let now = crate::unix_now() as u32;
    assert_eq!(c.ptimers.remaining(DISCIPLINE_REUSE_START + 2, now), 60);
    assert!(
        !c.outbox.iter().any(|(op, _)| *op == OP_BeginCast),
        "no cast bar for the others"
    );
    // again while the timer runs: refused with the time left, nothing spent
    s.entity.clients.get_mut(&client).unwrap().outbox.clear();
    s.handle_cast_spell(client, &p).await;
    assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 100);
    let c = &s.entity.clients[&client];
    assert_eq!(c.endurance, 150);
    assert!(
        c.outbox
            .iter()
            .any(|(_, b)| String::from_utf8_lossy(b).contains("You can use this discipline in"))
    );
    // too tired
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.ptimers.clear(DISCIPLINE_REUSE_START + 2);
    c.endurance = 49;
    c.outbox.clear();
    s.handle_cast_spell(client, &p).await;
    assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 100);
    assert!(
        s.entity.clients[&client]
            .outbox
            .iter()
            .any(|(_, b)| String::from_utf8_lossy(b).contains("too fatigued"))
    );
}

/// Lua `Client:UseDiscipline(spell, target)`: the script's question runs the checks (not learned: false),
/// and the cast that follows is the Discipline slot's, as the client's own.
#[tokio::test]
async fn a_script_uses_a_learned_discipline() {
    let (mut s, client, npc) = world(1);
    let mut d = spell(4501, -100, 5, true);
    d.extra.ints.is_discipline = 1;
    s.spells.insert_for_test(d);
    let q = |spell| eq_quest_lua::MobQuery::UseDiscipline {
        spell,
        target: u32::from(npc),
    };
    assert_eq!(s.quest_mob_query_mut(client, q(4501)), Some(0));
    s.entity
        .clients
        .get_mut(&client)
        .unwrap()
        .pp
        .disciplines
        .values[0] = 4501;
    assert_eq!(s.quest_mob_query_mut(client, q(4501)), Some(1));
    s.quest_use_discipline(client, 4501, u32::from(npc)).await;
    assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 100);
}

/// `Client::UseDiscipline`: a bard in the middle of a song uses a discipline without a cast time. It lands
/// at once, its reuse timer starts and the song goes on. Any other class that is casting uses nothing.
#[tokio::test]
async fn a_bard_uses_an_instant_discipline_in_the_middle_of_a_song() {
    for class in [crate::bard::BARD, 1] {
        let (mut s, client, npc) = world(class);
        let mut d = spell(4500, -100, 5, true);
        d.formula.recast_time = 60_000;
        d.extra.ints.endur_timer_index = 2;
        d.extra.ints.is_discipline = 1;
        s.spells.insert_for_test(d);
        let song = std::sync::Arc::new(spell(700, -1, 5, true));
        {
            let c = s.entity.clients.get_mut(&client).unwrap();
            c.pp.disciplines.values[3] = 4500;
            c.casting.active = Some(Cast::npc(song, npc, 3000, 0, 0));
        }
        s.handle_cast_spell(client, &discipline_cast(4500, npc))
            .await;
        let bard = class == crate::bard::BARD;
        assert_eq!(
            s.entity.npcs[&npc].current_hp,
            10_000 - if bard { 100 } else { 0 },
            "class {class}"
        );
        let c = &s.entity.clients[&client];
        assert_eq!(c.casting.active.as_ref().map(|a| a.spell.id), Some(700));
        let now = crate::unix_now() as u32;
        assert_eq!(
            c.ptimers.remaining(DISCIPLINE_REUSE_START + 2, now),
            if bard { 60 } else { 0 }
        );
        assert_eq!(
            c.outbox
                .iter()
                .filter(|(op, _)| *op == eq_rof2::ops::OP_DisciplineTimer)
                .count(),
            usize::from(bard)
        );
    }
}

/// The pass over the clients' running casts: a cast that ends kills another player, whose death (it leaves a
/// corpse, which keeps the entity id) gives it a new id. The pass goes on with the clients that are still
/// there instead of stopping the zone at the id that is gone.
#[tokio::test]
async fn a_cast_that_kills_a_later_client_does_not_stop_the_pass() {
    let (mut s, caster, _npc) = world(5);
    let mut v = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    v.client_state = ClientState::Connected;
    v.conn_state = ConnState::ClientConnectFinished;
    v.name = b"Victim".to_vec();
    v.character_id = 7;
    v.level = 45;
    v.max_hp = 100;
    v.set_combat_hp(100);
    v.position = [1.0, 1.0, 0.0, 0.0];
    v.pp.binds[0].zone_id = 2;
    let victim = s.entity.add_client(v);
    assert!(victim > caster, "the victim comes later in the pass");
    for (me, other) in [(caster, victim), (victim, caster)] {
        let c = s.entity.clients.get_mut(&me).unwrap();
        c.dueling = true;
        c.duel_target = other;
    }
    s.rules.set("Character:LeaveNakedCorpses", "true");
    crate::timer::set_for_test(10_000);
    let nuke = Arc::new(spell(9000, -5_000, 5, true));
    let origin = s.entity.clients[&caster].position;
    s.entity.clients.get_mut(&caster).unwrap().casting.active = Some(Cast {
        spell: nuke,
        target: Some(victim),
        slot: 0,
        origin,
        attacks: 0,
        mana: 0,
        timer: Timer::new(1_000),
        ai_index: 0,
        resist_adjust: 0,
        item_slot: -1,
        item_pays: false,
        aa_rank: 0,
        recast: None,
        event_target: None,
        no_cast_event: false,
    });
    crate::timer::set_for_test(12_000);
    s.process_client_spells().await;
    assert!(
        !s.entity.clients.contains_key(&victim) && s.entity.corpses.contains_key(&victim),
        "the corpse has the victim's id"
    );
    let now = s
        .entity
        .clients
        .values()
        .find(|c| c.name == b"Victim")
        .expect("the victim is still a client");
    assert!(now.combat.dead && now.id != victim);
}

/// Lay on Hands heals through the same slot with its own timer, which dying clears; the AA heals it all.
#[tokio::test]
async fn lay_on_hands_heals_and_death_resets_its_timer() {
    let (mut s, client, _npc) = world(3);
    s.spells.insert_for_test(spell(87, 300, 5, false));
    s.entity
        .clients
        .get_mut(&client)
        .unwrap()
        .set_combat_hp(100);
    let p = ability_cast(&mut s, 87, client);
    s.handle_cast_spell(client, &p).await;
    assert_eq!(s.entity.clients[&client].combat_hp(), 400);
    let now = crate::unix_now() as u32;
    let c = s.entity.clients.get_mut(&client).unwrap();
    assert!(!c.ptimers.expired(crate::ptimer::LAY_HANDS, false, now));
    // the Improved Lay on Hands AA: all the hit points
    c.ptimers.clear(crate::ptimer::LAY_HANDS);
    s.entity
        .clients
        .get_mut(&client)
        .unwrap()
        .aa
        .ranks
        .insert(189, (1, 0));
    crate::timer::set_for_test(11_000);
    s.handle_cast_spell(client, &p).await;
    assert!(s.entity.clients[&client].combat_hp() >= 1000, "all of it");
}

/// `Character:PetsUseReagents` off: a pet summon needs no reagents; on, a missing one interrupts. A
/// casting skill trains on a finished cast (and Channeling with it), an item click only with
/// `Character:SkillUpFromItems`.
#[tokio::test]
async fn pet_reagents_and_cast_skill_ups_follow_the_rules() {
    let (mut s, client, _npc) = world(11);
    let mut sp = spell(900, 10, 5, false);
    sp.formula.effect_id[0] = 33;
    sp.components[0] = 5000;
    sp.component_counts[0] = 1;
    sp.no_expend[0] = -1;
    sp.formula.skill = 18;
    let sp = Arc::new(sp);
    let origin = s.entity.clients[&client].position;
    let cast = |item_slot: i16| Cast {
        mana: 0,
        spell: sp.clone(),
        target: Some(client),
        slot: 0,
        origin,
        attacks: 0,
        timer: Timer::new(0),
        ai_index: 0,
        resist_adjust: 0,
        item_slot,
        item_pays: false,
        aa_rank: 0,
        recast: None,
        event_target: None,
        no_cast_event: false,
    };
    // the reagent is missing: the rule on interrupts (a GM would finish the cast), off summons anyway
    s.entity.clients.get_mut(&client).unwrap().pp.gm = 0;
    let c = cast(-1);
    assert!(!s.finish_client_spell_inner(client, &c, true).await);
    s.rules.set("Character:PetsUseReagents", "false");
    let c = cast(-1);
    assert!(s.finish_client_spell_inner(client, &c, true).await);
}

use eq_rof2::structs::emu::ItemData;

fn reagent_item(id: u32, name: &str, f: impl FnOnce(&mut ItemData)) -> ItemData {
    let mut d: ItemData = eq_rof2::pod::zeroed();
    d.ID = id;
    for (to, from) in d.Name.iter_mut().zip(name.bytes()) {
        *to = from as i8;
    }
    d.Slots = 0xff_ffff;
    d.Races = 0xffff;
    d.Classes = 0xffff;
    d.ItemClass = 0;
    d.Stackable = 1;
    d.StackSize = 20;
    f(&mut d);
    d
}

fn give(s: &mut Server, id: u16, slot: i16, d: &ItemData, charges: i16) {
    let mut inst = crate::item_instance::ItemInstance::create_base(
        Arc::new(*d),
        charges,
        &mut s.items.serials,
    );
    inst.charges = charges;
    s.entity
        .clients
        .get_mut(&id)
        .unwrap()
        .items
        .inv
        .put_item(slot, inst);
}

fn reagent_cast(s: &Server, client: u16, sp: &Arc<SpellData>, item_slot: i16) -> Cast {
    Cast {
        mana: 0,
        spell: sp.clone(),
        target: Some(client),
        slot: if item_slot >= 0 { 22 } else { 0 },
        origin: s.entity.clients[&client].position,
        attacks: 0,
        timer: Timer::new(0),
        ai_index: 0,
        resist_adjust: 0,
        item_slot,
        item_pays: false,
        aa_rank: 0,
        recast: None,
        event_target: None,
        no_cast_event: false,
    }
}

/// `Mob::CastedSpellFinished` rolls `zone->random.Roll(reg_focus)` (spells.cpp:1583) for every cast that is not an
/// instant click, whatever the reagent focus is, so the seeded draws of the two stacks stay in step.
#[tokio::test]
async fn the_reagent_focus_roll_is_drawn_without_a_focus() {
    let (mut s, client, _npc) = world(11);
    let log = Arc::new(std::sync::Mutex::new(vec![]));
    s.zone.as_mut().unwrap().spawns.random = Box::new(crate::random::Recorded(log.clone()));
    let mut sp = spell(912, 10, 6, false);
    sp.formula.classes = [255; 16];
    let sp = Arc::new(sp);
    let c = reagent_cast(&s, client, &sp, -1);
    let _ = s.finish_client_spell_inner(client, &c, true).await;
    assert!(
        log.lock().unwrap().contains(&(0, 99)),
        "{:?}",
        log.lock().unwrap()
    );
}

/// `Mob::CastedSpellFinished`, the reagents of a cast: a count that is spread over two stacks is found
/// and used up one at a time, a component named by `NoexpendReagent` stays. A missing component is
/// named to the caster ("You are missing some required spell components." 272, "You are missing %1."
/// 433) and the cast is interrupted; a GM is told and finishes the cast. An instant click item needs
/// none. (Before: a count over two stacks interrupted the cast, and nothing was said.)
#[tokio::test]
async fn reagents_come_from_several_stacks_and_a_missing_one_is_named() {
    use eq_rof2::ops::{OP_FormattedMessage, OP_SimpleMessage};
    let (mut s, client, _npc) = world(11);
    s.entity.clients.get_mut(&client).unwrap().pp.gm = 0;
    let chips = reagent_item(5000, "Bone Chips", |_| {});
    let pearl = reagent_item(5001, "Pearl", |_| {});
    let mut src = crate::item_data::DbItems::default();
    src.insert(chips);
    src.insert(pearl);
    s.items.source = Box::new(src);
    let mut sp = spell(910, 10, 6, false);
    sp.formula.classes = [255; 16];
    sp.formula.classes[10] = 1;
    sp.components[..2].copy_from_slice(&[5000, 5001]);
    sp.component_counts[..2].copy_from_slice(&[3, 1]);
    sp.no_expend = [-1, 5001, -1, -1];
    let sp = Arc::new(sp);
    let have = |s: &Server, item: u32, n: u8| {
        s.entity.clients[&client].items.inv.has_item(item, n, 3) >= 0
    };
    give(&mut s, client, 23, &chips, 2);
    give(&mut s, client, 24, &chips, 2);
    // the pearl is missing
    s.entity.clients.get_mut(&client).unwrap().outbox.clear();
    let c = reagent_cast(&s, client, &sp, -1);
    assert!(!s.finish_client_spell_inner(client, &c, true).await);
    let out = &s.entity.clients[&client].outbox;
    assert!(out.iter().any(|(o, b)| *o == OP_SimpleMessage
        && b[..4] == 272u32.to_le_bytes()
        && b[4..8] == 13u32.to_le_bytes()));
    let named: Vec<_> = out
        .iter()
        .filter(|(o, b)| *o == OP_FormattedMessage && b[4..8] == 433u32.to_le_bytes())
        .collect();
    assert_eq!(named.len(), 1);
    assert!(named[0].1.windows(5).any(|w| w == b"Pearl"));
    assert!(have(&s, 5000, 4), "nothing was used");
    // a GM finishes the cast, and nothing is used
    s.entity.clients.get_mut(&client).unwrap().pp.gm = 1;
    let c = reagent_cast(&s, client, &sp, -1);
    assert!(s.finish_client_spell_inner(client, &c, true).await);
    assert!(have(&s, 5000, 4));
    s.entity.clients.get_mut(&client).unwrap().pp.gm = 0;
    // an instant click item asks for nothing
    let wand = reagent_item(5002, "Wand", |d| {
        (d.Stackable, d.Click.Effect) = (0, 910);
    });
    give(&mut s, client, 25, &wand, 0);
    let c = reagent_cast(&s, client, &sp, 25);
    assert!(s.finish_client_spell_inner(client, &c, true).await);
    assert!(have(&s, 5000, 4));
    // with the pearl: three bone chips go (two stacks), the pearl stays
    give(&mut s, client, 26, &pearl, 1);
    let c = reagent_cast(&s, client, &sp, -1);
    assert!(s.finish_client_spell_inner(client, &c, true).await);
    assert!(
        have(&s, 5000, 1) && !have(&s, 5000, 2),
        "one of four is left"
    );
    assert!(have(&s, 5001, 1));
}

/// A bard's song from a gem asks for an instrument type, not for the item its row names: a song with
/// the Wooden Flute (13001) in `NoexpendReagent1` is sung with any item that gives a wind modifier,
/// and without one the bard reads SONG_NEEDS_WIND (406) and the song stops. (Before: the bard needed
/// the Wooden Flute itself in a bag.)
#[tokio::test]
async fn a_song_needs_its_instrument_type_not_the_item_of_its_row() {
    use eq_rof2::ops::OP_SimpleMessage;
    let (mut s, client, _npc) = world(8);
    {
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.pp.gm = 0;
        c.pp.race = 1;
    }
    let mut song = spell(920, 10, 6, false);
    song.formula.buff_duration = 3;
    song.components[0] = 13001;
    song.component_counts[0] = 1;
    song.no_expend[0] = 13001;
    let song = Arc::new(song);
    s.entity.clients.get_mut(&client).unwrap().outbox.clear();
    let c = reagent_cast(&s, client, &song, -1);
    assert!(!s.finish_client_spell_inner(client, &c, true).await);
    assert!(
        s.entity.clients[&client]
            .outbox
            .iter()
            .any(|(o, b)| *o == OP_SimpleMessage
                && b[..4] == 406u32.to_le_bytes()
                && b[4..8] == 13u32.to_le_bytes())
    );
    // without one a bard's song ends as a song does (spells.cpp:1299-1300), not as a spell
    let mut bard = (*song).clone();
    bard.formula.classes = [255; 16];
    bard.formula.classes[7] = 1;
    s.spells.insert_for_test(bard.clone());
    let c = reagent_cast(&s, client, &Arc::new(bard), -1);
    // those around hear it (12689) by their filter for other PC spells (spells.cpp:1344): shown, hidden, or
    // only from their group
    let watchers = [1, 0, 2].map(|filter| {
        let mut w = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        w.client_state = ClientState::Connected;
        w.conn_state = ConnState::ClientConnectFinished;
        w.filters[crate::filtered_msgs::F_PC_SPELLS] = filter;
        s.entity.add_client(w)
    });
    s.entity.clients.get_mut(&client).unwrap().outbox.clear();
    assert!(!s.finish_client_spell_inner(client, &c, true).await);
    let heard = watchers.map(|w| {
        s.entity.clients[&w].outbox.iter().any(|(o, b)| {
            *o == eq_rof2::ops::OP_InterruptCast && b.get(4..8) == Some(&12689u32.to_le_bytes())
        })
    });
    assert_eq!(heard, [true, false, false]);
    assert!(s.entity.clients[&client].outbox.iter().any(|(o, b)| {
        *o == eq_rof2::ops::OP_InterruptCast && b.get(4..8) == Some(&12686u32.to_le_bytes())
    }));
    // a wind instrument that is not the Wooden Flute, in the secondary slot
    let pipes = reagent_item(5003, "Pipes", |d| {
        d.Stackable = 0;
        d.BardType = 23;
        d.BardValue = 18;
    });
    give(&mut s, client, 14, &pipes, 0);
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.calc_bonuses(&s.combat_data, &s.rules);
    let c = reagent_cast(&s, client, &song, -1);
    assert!(s.finish_client_spell_inner(client, &c, true).await);
    assert!(
        s.entity.clients[&client].items.inv.get(14).is_some(),
        "the instrument stays"
    );
}

/// The casting skills train the right skills (not Defense or Dodge), a regained concentration
/// says so, and `CheckSpecializeIncrease` maps each school to its specialization skill.
#[tokio::test]
async fn regained_concentration_speaks_and_specialization_maps_the_schools() {
    assert_eq!(casting_specialize_skill(24), Some(47));
    assert_eq!(casting_specialize_skill(4), Some(43));
    assert_eq!(
        casting_specialize_skill(15),
        None,
        "Defense is no casting skill"
    );
    let (mut s, client, _npc) = world(11);
    let mut sp = spell(901, 10, 5, false);
    sp.uninterruptible = true;
    sp.formula.skill = 24;
    let sp = Arc::new(sp);
    let origin = s.entity.clients[&client].position;
    let c = Cast {
        mana: 0,
        spell: sp,
        target: Some(client),
        slot: 0,
        origin,
        attacks: 3,
        timer: Timer::new(0),
        ai_index: 0,
        resist_adjust: 0,
        item_slot: -1,
        item_pays: false,
        aa_rank: 0,
        recast: None,
        event_target: None,
        no_cast_event: false,
    };
    s.entity.clients.get_mut(&client).unwrap().outbox.clear();
    assert!(s.finish_client_spell_inner(client, &c, true).await);
    let said = s.entity.clients[&client]
        .outbox
        .iter()
        .filter(|(o, b)| *o == eq_rof2::ops::OP_SimpleMessage && b[..4] == 270u32.to_le_bytes())
        .count();
    assert_eq!(said, 1);
}

/// A Harm Touch criticals harder (Spells:HarmTouchCritRatio 200 on top of 100), another nuke does not.
#[test]
fn harm_touch_has_its_own_critical_ratio() {
    let (mut s, client, _npc) = world(5);
    s.rules.set("Spells:BaseCritChance", "100");
    let mut ht = spell(88, -100, 5, true);
    ht.formula.classes[7] = 255;
    let mut other = spell(101, -100, 5, true);
    other.formula.classes[7] = 255;
    assert_eq!(s.act_spell_damage(client, &ht, -100, client), -300);
    assert_eq!(s.act_spell_damage(client, &other, -100, client), -100);
}

/// The AA constants (aa.h) are rank ids and the client's ranks are kept by ability id: with Mnemonic Retention's
/// ability id not its first rank id, four ranks still open gem 12. Before, the rank id was read as the ability id
/// and the character had no ranks.
#[tokio::test]
async fn mnemonic_retention_ranks_are_found_through_the_rank_id() {
    use eq_db_repos::tables::aa_ability::AaAbility;
    let (mut s, client, npc) = world(5);
    s.spells.insert_for_test(spell(88, -100, 5, true));
    let ability = AaAbility {
        id: 50,
        first_rank_id: 1071,
        classes: 65535,
        ..Default::default()
    };
    s.zone.as_mut().unwrap().aa = Arc::new(crate::aa::AaData::from_rows(
        vec![ability],
        vec![crate::aa_tests::rank(1071, 1, 1, -1)],
        vec![],
        vec![],
    ));
    s.entity
        .clients
        .get_mut(&client)
        .unwrap()
        .aa
        .ranks
        .insert(50, (4, 0));
    assert_eq!(s.aa_ranks_of(client, 1071), 4);
    s.handle_cast_spell(client, &gem_cast(11, 88, npc)).await;
    assert!(
        !s.entity.clients[&client]
            .outbox
            .iter()
            .any(|(_, b)| String::from_utf8_lossy(b).contains("required AA"))
    );
}

/// An NPC Shadow Knight touches its target, an NPC Paladin lays hands on itself below 20 percent, each then
/// waits 4300 s; a healthy Paladin looks again in two seconds.
#[tokio::test]
async fn npc_knights_cast_harm_touch_and_lay_on_hands() {
    let (mut s, client, npc) = world(1);
    s.spells.insert_for_test(spell(929, -250, 5, true));
    s.entity.npcs.get_mut(&npc).unwrap().class_ = 5;
    crate::timer::set_for_test(11_100);
    s.npc_knight_attack(npc, client).await;
    assert_eq!(s.entity.clients[&client].combat_hp(), 1000 - 250);
    crate::timer::set_for_test(12_200);
    s.npc_knight_attack(npc, client).await;
    assert_eq!(
        s.entity.clients[&client].combat_hp(),
        1000 - 250,
        "waits its reuse"
    );
    // the Paladin
    let (mut s, client, npc) = world(1);
    s.spells.insert_for_test(spell(87, 500, 6, false));
    s.entity.npcs.get_mut(&npc).unwrap().class_ = 3;
    crate::timer::set_for_test(11_100);
    s.npc_knight_attack(npc, client).await;
    assert_eq!(s.entity.npcs[&npc].current_hp, 10_000, "healthy: nothing");
    s.entity.npcs.get_mut(&npc).unwrap().current_hp = 1000;
    crate::timer::set_for_test(13_200);
    s.npc_knight_attack(npc, client).await;
    assert_eq!(s.entity.npcs[&npc].current_hp, 1500);
}

/// `Mob::AI_Process` calls `NPC::DoClassAttacks` on every tick in reach, after both hands (mob_ai.cpp:1315), so a knight's Harm
/// Touch does not wait for the main hand. Before, it was cast only in a tick whose primary timer was up.
#[tokio::test]
async fn an_npc_knights_touch_does_not_wait_for_its_swing() {
    let (mut s, client, npc) = world(1);
    s.spells.insert_for_test(spell(929, -250, 5, true));
    s.zone.as_mut().unwrap().can_combat = true;
    let n = s.entity.npcs.get_mut(&npc).unwrap();
    n.class_ = 5;
    n.combat.target = Some(client);
    n.combat.timers.timed_for = Some(client);
    crate::timer::set_for_test(11_100);
    n.combat.timers.primary.start(60_000);
    s.npc_melee_tick(npc).await;
    // the touch's 250, plus what the off hand may hit for
    assert!(s.entity.clients[&client].combat_hp() <= 1000 - 250);
}

/// The knight's casts are `CastSpell`s (special_attacks.cpp:1882, 1889): a silenced or feared knight is refused
/// (spells.cpp:536-570) and tries again in a second. Before, the spell landed anyway.
#[tokio::test]
async fn a_silenced_or_feared_knight_keeps_its_touch_and_tries_again() {
    for feared in [false, true] {
        // Harm Touch on the client, then Lay on Hands on the Paladin itself
        for (class, spell_id, value, detrimental) in [(5, 929, -250, true), (3, 87, 500, false)] {
            let (mut s, client, npc) = world(1);
            s.spells
                .insert_for_test(spell(spell_id, value, 5, detrimental));
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.class_ = class;
            n.current_hp = 1000;
            (n.buffs.feared, n.buffs.silenced) = (feared, !feared);
            let hp = |s: &Server| match class {
                5 => s.entity.clients[&client].combat_hp(),
                _ => s.entity.npcs[&npc].current_hp,
            };
            let before = hp(&s);
            crate::timer::set_for_test(11_100);
            s.npc_knight_attack(npc, client).await;
            assert_eq!(hp(&s), before, "class {class} feared {feared}");
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            (n.buffs.feared, n.buffs.silenced) = (false, false);
            crate::timer::set_for_test(12_200);
            s.npc_knight_attack(npc, client).await;
            assert_ne!(hp(&s), before, "class {class} feared {feared}");
        }
    }
}

/// `Class::ShadowKnightGM` (24) and `PaladinGM` (22) share their class's case in `NPC::DoClassAttacks`
/// (special_attacks.cpp:1881, 1887). Before, a guildmaster never touched.
#[tokio::test]
async fn a_guildmaster_knight_touches_too() {
    let (mut s, client, npc) = world(1);
    s.spells.insert_for_test(spell(929, -250, 5, true));
    s.entity.npcs.get_mut(&npc).unwrap().class_ = 24;
    crate::timer::set_for_test(11_100);
    s.npc_knight_attack(npc, client).await;
    assert_eq!(s.entity.clients[&client].combat_hp(), 1000 - 250);
}

/// Handle_OP_CastSpell (client_packet.cpp:4388): gem 9 needs a rank of Mnemonic Retention (AA 1071); without it the
/// cast is refused with a red line, with it the line is not sent.
#[tokio::test]
async fn gems_nine_to_twelve_need_mnemonic_retention() {
    let said = |s: &Server, c: u16| {
        s.entity.clients[&c]
            .outbox
            .iter()
            .any(|(_, b)| String::from_utf8_lossy(b).contains("required AA"))
    };
    let (mut s, client, npc) = world(5);
    s.spells.insert_for_test(spell(88, -100, 5, true));
    s.handle_cast_spell(client, &gem_cast(8, 88, npc)).await;
    assert!(said(&s, client));
}
