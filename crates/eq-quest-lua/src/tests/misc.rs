//! Tests: everything else.

use super::*;

#[test]
fn eq_functions_queue_actions_and_answer() {
    let (q, host, _d) = setup(
        r#"function event_spawn(e)
  eq.spawn2(8, 0, 0, 1, 2, 3, 4)
  eq.unique_spawn(8, 0, 0, 5, 6, 7, 8)
  eq.depop_all(8)
  eq.depop_with_timer(8)
  eq.signal(8, 9)
  eq.zone_emote(15, "boom")
  eq.set_next_hp_event(50)
  eq.set_next_inc_hp_event(90)
  eq.set_global("k", "v", 0, "M5")
  e.self:Say(eq.get_qglobals()["k"] .. " " .. eq.commify("1234567") .. " " .. eq.seconds("1h30m") ..
    " " .. eq.get_zone_short_name() .. " " .. eq.get_zone_id() .. " " .. eq.get_zone_instance_id() ..
    " " .. eq.say_link("hello"))
  eq.delete_global("k")
  e.self:Say(tostring(eq.get_qglobals()["k"]) .. " " .. tostring(eq.ChooseRandom(5, 5, 5)))
  local list = eq.get_entity_list()
  e.self:Say(tostring(list:IsMobSpawnedByNpcTypeID(200)) .. " " .. list:GetMobByNpcTypeID(200):GetName() ..
    " " .. #list:GetClientList().entries .. " " .. #list:GetNPCList().entries ..
    " " .. list:GetClientByName("tester"):GetID())
  e.self:Depop()
  e.self:SetHP(10)
  e.other = nil
end"#,
    );
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    use HostAction as A;
    assert_eq!(
        host.actions(),
        vec![
            A::Spawn {
                npc_type: 8,
                pos: [1.0, 2.0, 3.0, 4.0],
                unique: false,
                grid: 0,
                id: None
            },
            A::Spawn {
                npc_type: 8,
                pos: [5.0, 6.0, 7.0, 8.0],
                unique: true,
                grid: 0,
                id: None
            },
            A::DepopType {
                npc_type: 8,
                start_timer: false,
                all: true
            },
            A::DepopType {
                npc_type: 8,
                start_timer: true,
                all: false
            },
            A::SignalNpcType {
                npc_type: 8,
                signal: 9,
                wait_ms: 0
            },
            A::ZoneEmote {
                color: 15,
                msg: "boom".into()
            },
            A::SetNextHpEvent {
                npc: 7,
                percent: 50,
                inc: false
            },
            A::SetNextHpEvent {
                npc: 7,
                percent: 90,
                inc: true
            },
            A::Depop {
                id: 7,
                start_timer: true
            },
            A::SetHp { id: 7, hp: 10 },
        ]
    );
    assert_eq!(
        host.calls()
            .iter()
            .map(|c| c.trim_end_matches(" None").to_string())
            .collect::<Vec<_>>(),
        vec![
            "say 7 v 1,234,567 5400 testzone 77 3 <hello|false|hello>",
            "say 7 nil 5",
            "say 7 true mob8 1 2 3",
        ]
    );
    assert!(q.errors().is_empty(), "{:?}", q.errors());
}

#[test]
fn eq_small_lookups() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(eq.convert_money_to_string({platinum = 1500, gold = 2, copper = 3}) .. "|" ..
    eq.convert_money_to_string({silver = 5}) .. "|" .. eq.convert_money_to_string({}) .. "|" ..
    eq.convert_money_to_string({platinum = 1, gold = 1}) .. "|" .. eq.get_item_comment(5) .. "|" ..
    eq.get_item_lore(5) .. "|" .. eq.get_zone_id_by_long_name("North Qeynos") .. "|" ..
    eq.get_zone_short_name_by_long_name("North Qeynos") .. "|" .. eq.get_currency_id(7) .. "|" ..
    eq.get_player_corpse_count_by_zone_id(3, 2) .. tostring(eq.is_content_flag_enabled("x")) ..
    tostring(eq.is_disc_tome(1)) .. eq.get_zone_uptime() .. eq.count_item(9) .. tostring(eq.is_summon_pet_spell(1)))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let c = host.calls().join("|");
    assert!(
        c.contains("1,500 platinum, 2 gold, and 3 copper|5 silver||1 platinum and 1 gold|INVALID ITEM ID IN GETITEMCOMMENT|INVALID ITEM ID IN GETITEMLORE|"),
        "{c}"
    );
}

#[test]
fn exp_modifier_calls() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  c:SetEXPModifier(1.5)
  c:SetAAEXPModifier(5, 2.5)
  c:SetEXPModifier(5, 2.5, 3)
  eq.set_exp_modifier_by_char_id(3, 10, 0.5)
  eq.set_aa_exp_modifier_by_char_id(3, 10, 0.25, 2)
  e.self:Say(c:GetEXPModifier() .. "," .. c:GetAAEXPModifier(5) .. "," .. eq.get_exp_modifier_by_char_id(3, 5, 1))
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            character_id: 3,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    use crate::ExpModScope::*;
    let sets: Vec<_> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::ExpModifierSet {
                character,
                zone,
                version,
                value,
                aa,
                scope,
            } => Some((character, zone, version, value, aa, scope)),
            _ => None,
        })
        .collect();
    assert_eq!(
        sets,
        vec![
            (3, 0, -1, 1.5, false, Loaded),
            (3, 5, -1, 2.5, true, Client),
            (3, 5, 3, 2.5, false, Client),
            (3, 10, -1, 0.5, false, Row),
            (3, 10, 2, 0.25, true, Row),
        ]
    );
    // the fake host answers none of the reads: 1.0
    assert!(
        host.calls().join("|").contains("say 7 1,1,1"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn environment_damage_calls() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:SetEnvironmentDamageModifier(25)
  e.other:SetInvulnerableEnvironmentDamage(true)
  e.self:Say(e.other:GetEnvironmentDamageModifier() .. tostring(e.other:GetInvulnerableEnvironmentDamage()))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let n = host
        .actions()
        .iter()
        .filter(|a| matches!(a, HostAction::MobOp { op: crate::MobOp::Set { key, .. }, .. } if key.ends_with("EnvironmentDamage") || key.ends_with("EnvironmentDamageModifier")))
        .count();
    assert_eq!(n, 2);
}

#[test]
fn learnable_and_scribeable_lists_are_tables() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  e.self:Say(#c:GetLearnableDisciplines() .. #c:GetLearnableDisciplines(5) .. #c:GetScribeableSpells(1, 60))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls().join("|").contains("say 7 000"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn entity_lookups_initiator_and_has_skill() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local l = eq.get_entity_list()
  e.self:Say(l:GetNPCByID(8):GetName() .. " " .. tostring(l:GetNPCByID(3).valid) .. " "
    .. l:GetMob(3):GetName() .. " " .. l:GetMobID(8):GetName() .. " " .. l:GetMob("bystander"):GetID() .. " "
    .. l:GetMob("Corpse_Of_Someone"):GetID() .. " " .. tostring(l:GetMob(0).valid) .. " "
    .. eq.get_initiator():GetID() .. " "
    .. tostring(e.other:HasSkill(4)) .. tostring(e.other:HasSkill(5)) .. tostring(e.other:HasSkill(6)))
end
function event_signal(e)
  e.self:Say(tostring(eq.get_initiator().valid))
end"#,
    );
    host.add_mob(40, EntKind::Corpse, "Corpse_of_someone", [0.0; 4]);
    {
        let mut m = host.mobs.borrow_mut();
        let c = m.get_mut(&CLIENT).unwrap();
        c.skills = vec![0, 0, 0, 0, 10, 10, 0];
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    q.event_npc(Event::Signal, NPC, None, "1", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // skill 4 known and allowed; 5 known but not for the class; 6 not known
    assert_eq!(
        host.calls(),
        vec![
            "say 7 mob8 false mob3 mob8 8 40 false 3 truefalsefalse None",
            "say 7 false None"
        ]
    );
}

// zone/lua_packet.cpp: the Packet class, the Opcode constants, Client:QueuePacket and the packet of
// event_unhandled_opcode
#[test]
fn packet_class_opcodes_queue_packet_and_unhandled_opcode() {
    let d = Dir::new();
    d.put(
        "testzone/player.lua",
        r#"function event_unhandled_opcode(e)
  local p = e.packet
  local out = {tostring(e.connecting), p:GetOpcode(), p:GetProtocolOpcode(), p:GetRawOpcode(), p:GetSize(),
    p:ReadInt8(0), p:ReadInt16(0), p:ReadInt32(0), p:ReadInt8(4), p:ReadInt32(2), p:ReadInt8(-1),
    p:ReadString(1), #p:ReadFixedLengthString(0, 5), #p:ReadFixedLengthString(1, 5), tostring(p.valid)}
  e.self:Message(15, table.concat(out, ","))

  -- every write with and without an offset
  local q = Packet(Opcode.Marquee, 40)
  q:WriteInt8(0x81)
  q:WriteInt16(0x8002)
  q:WriteInt32(0x80000003)
  q:WriteFloat(1.5)
  q:WriteString("ab")
  q:WriteFixedLengthString("cd")
  local at = q:GetWritePosition()
  q:WriteInt8(30, 7)
  q:WriteInt16(31, 0x0908)
  q:WriteInt32(33, -2)
  q:WriteString(37, "ef")
  q:WriteInt32(38, 1)              -- does not fit: nothing is written
  q:WriteString(38, "xyz")         -- does not fit either
  q:WriteFixedLengthString(20, "g", 4)
  q:SetWritePosition(24)
  q:WriteDouble(2.5)
  q:WriteInt64(100, 5)             -- outside
  e.self:Message(15, table.concat({q:GetOpcode() == Opcode.Marquee and "marquee" or "?", q:GetSize(), at,
    q:GetWritePosition(), q:ReadInt8(0), q:ReadInt16(1), q:ReadInt32(3), q:ReadFloat(7), q:ReadString(11),
    q:ReadInt32(14), q:ReadString(18), q:ReadDouble(24), q:ReadInt64(24) ~= 0 and "set" or "zero"}, ","))
  e.self:QueuePacket(q)
  e.self:QueuePacket(q, false, 6, 3)

  -- a raw packet: the number is the one on the wire
  local r = Packet(0x1234, 2, true)
  r:WriteInt16(0xBEEF)
  r:WriteInt16(1)                  -- past the end: dropped, the position still moves
  e.self:Message(15, table.concat({r:GetOpcode(), r:GetRawOpcode(), r:GetWritePosition(), r:GetSize()}, ","))
  e.self:QueuePacket(r)
  r:SetOpcode(0x4321)
  r:SetRawOpcode(Opcode.Camp)
  e.self:QueuePacket(r, true, 1)

  -- the null object answers defaults and is not sent
  local n = Packet()
  n:WriteInt8(1)
  e.self:Message(15, table.concat({tostring(n.null), tostring(n.valid), n:GetSize(), n:ReadInt32(0),
    "[" .. n:ReadString(0) .. "]"}, ","))
  e.self:QueuePacket(n)
  e.self:Message(15, table.concat({Opcode.ExploreUnknown, Opcode["0x0193"], Opcode.AAAction, Opcode.ZoneEntry,
    tostring(Opcode.Unknown)}, ","))
end"#,
    );
    let (q, h) = engine(&d);
    let data = crate::unhandled_opcode_data(true, 77, 0x5a5a, &[0xff, b'h', b'i', 0, 0x7f]);
    assert_eq!(data, "1 77 23130 ff6869007f");
    q.event_player(Event::UnhandledOpcode, CLIENT, &data, 1);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let zone_entry = eq_rof2::ops::NAMES
        .iter()
        .position(|n| *n == "OP_ZoneEntry")
        .unwrap();
    let said: Vec<String> = h
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("message"))
        .collect();
    assert_eq!(
        said,
        vec![
            // the last byte alone, the first four as one number, a read that runs past the end is 0; the
            // text read at 18 in the next line runs on to the first NUL
            format!("message {CLIENT} 15 true,77,23130,0,5,-1,26879,6908159,127,0,0,hi,5,0,true"),
            format!(
                "message {CLIENT} 15 marquee,40,20,32,-127,-32766,-2147483645,1.5,ab,2,cdg,2.5,set"
            ),
            format!("message {CLIENT} 15 0,4660,4,2"),
            format!("message {CLIENT} 15 true,false,0,0,[]"),
            format!("message {CLIENT} 15 1,2,4,{zone_entry},nil"),
        ],
        "{said:#?}"
    );
    let marquee = eq_rof2::ops::NAMES
        .iter()
        .position(|n| *n == "OP_Marquee")
        .unwrap() as u16;
    let camp = eq_rof2::ops::NAMES
        .iter()
        .position(|n| *n == "OP_Camp")
        .unwrap() as u16;
    let mut body = vec![0u8; 40];
    body[0] = 0x81;
    body[1..3].copy_from_slice(&0x8002u16.to_le_bytes());
    body[3..7].copy_from_slice(&0x8000_0003u32.to_le_bytes());
    body[7..11].copy_from_slice(&1.5f32.to_le_bytes());
    body[11..14].copy_from_slice(b"ab\0");
    body[14..18].copy_from_slice(&2u32.to_le_bytes());
    body[18..20].copy_from_slice(b"cd");
    body[20] = b'g';
    body[24..32].copy_from_slice(&2.5f64.to_le_bytes());
    body[30] = 7;
    body[31..33].copy_from_slice(&0x0908u16.to_le_bytes());
    body[33..37].copy_from_slice(&(-2i32).to_le_bytes());
    body[37..40].copy_from_slice(b"ef\0");
    // the double was written last, over the bytes at 30 and 31
    body[24..32].copy_from_slice(&2.5f64.to_le_bytes());
    let queue = |opcode, bypass, data: &[u8], required_state, filter| HostAction::QueuePacket {
        client: CLIENT,
        opcode,
        bypass,
        data: data.to_vec(),
        required_state,
        filter,
    };
    assert_eq!(
        h.actions(),
        vec![
            queue(marquee, 0, &body, 1, 0),
            queue(marquee, 0, &body, 6, 3),
            queue(0, 0x1234, &[0xef, 0xbe], 1, 0),
            queue(camp, 0x4321, &[0xef, 0xbe], 1, 0),
        ]
    );
    // every name of the upstream list has a number
    let lua = q.0.lua.borrow();
    let opcode: mlua::Table = lua.globals().get("Opcode").unwrap();
    assert_eq!(
        opcode.pairs::<String, i64>().count(),
        crate::packet_api::OPCODE_NAMES.len()
    );
    assert_eq!(crate::packet_api::OPCODE_NAMES.len(), 546);
}

#[test]
fn w4f_act_calls_send_one_act_each() {
    use crate::ActOp;
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local o, me = e.other, e.self
  o:MoveZone("qeynos2")
  o:MoveZoneGroup("qeynos2", 1, 2, 3)
  o:MoveZoneInstanceRaid(5, 1, 2, 3, 4)
  me:DamageHateListClientsPercentage(10, 20)
  me:HalveAggro(o)
  me:Stun(3000)
  me:InterruptSpell()
  me:SendToFixZ(1, 2, 3)
  me:ApplySpellBuff(100, 6, 9)
  me:SetSeeInvisibleUndeadLevel(4)
  me:Attack(o, 13, false, false, true)
end"#,
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let act = |id, op| HostAction::Act { id, op };
    assert_eq!(
        host.actions(),
        vec![
            act(
                CLIENT,
                ActOp::MoveZone {
                    zone: "qeynos2".into(),
                    instance: 0,
                    pos: [0.0; 4],
                    scope: 0
                }
            ),
            act(
                CLIENT,
                ActOp::MoveZone {
                    zone: "qeynos2".into(),
                    instance: 0,
                    pos: [1.0, 2.0, 3.0, 0.0],
                    scope: 1
                }
            ),
            act(
                CLIENT,
                ActOp::MoveZone {
                    zone: String::new(),
                    instance: 5,
                    pos: [1.0, 2.0, 3.0, 4.0],
                    scope: 2
                }
            ),
            act(
                NPC,
                ActOp::DamageHateList {
                    damage: 10,
                    distance: 20,
                    filter: 1,
                    percent: true
                }
            ),
            act(
                NPC,
                ActOp::ScaleAggro {
                    other: CLIENT,
                    double: false
                }
            ),
            act(NPC, ActOp::Stun(3000)),
            act(NPC, ActOp::InterruptSpell(0)),
            act(
                NPC,
                ActOp::SendTo {
                    pos: [1.0, 2.0, 3.0],
                    fix_z: true
                }
            ),
            // the C++ binding passes the level where the duration goes: 9
            act(
                NPC,
                ActOp::ApplySpellBuff {
                    spell: 100,
                    duration: 9
                }
            ),
            act(
                NPC,
                ActOp::SetSeeInvisible {
                    level: 4,
                    undead: true
                }
            ),
            // `is_from_spell` is the fifth argument
            act(
                NPC,
                ActOp::Attack {
                    target: CLIENT,
                    hand: 13,
                    from_riposte: false,
                    from_spell: true,
                    opts: None
                }
            ),
        ]
    );
}

/// eq.train_discs(max[, min]): Client::LearnDisciplines(min = 1, max) of the initiator; 0 without one.
/// Before, the function did not exist.
#[test]
fn train_discs_learns_on_the_initiator() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(tostring(eq.train_discs(30)) .. " " .. tostring(eq.train_discs(30, 5)))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let set = |min, max| HostAction::MobOp {
        id: CLIENT,
        op: MobOp::Set {
            key: "LearnDisciplines",
            args: [min, max, 0.0, 0.0],
        },
    };
    assert_eq!(host.actions(), vec![set(1.0, 30.0), set(5.0, 30.0)]);
}

/// A number that is too long for 64 bits is the longest time there is, and no overflow.
#[test]
fn seconds_of_a_number_that_does_not_fit() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(tostring(eq.seconds("99999999999999999999999") > 1e18) .. " " ..
    tostring(eq.seconds("18446744073709551615d5h") > 1e18) .. " " .. eq.seconds("1d1h1m1s"))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert_eq!(q.errors(), Vec::<String>::new());
    assert_eq!(host.calls(), vec!["say 7 true true 90061 None"]);
}

/// `Lua_Mob::DoSpecialAttackDamage(other, skill, max_damage)`: the C++ `Mob::DoSpecialAttackDamage` defaults
/// `min_damage` to 0, `hate_override` to -1 and `ReuseTime` to 10. Before, the Lua call left out `min_damage` as 1.
#[test]
fn special_attack_damage_takes_the_cpp_defaults() {
    use crate::ActOp;
    let (q, host, _d) =
        setup("function event_say(e) e.self:DoSpecialAttackDamage(e.other, 8, 10) end");
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.actions(),
        vec![HostAction::Act {
            id: NPC,
            op: ActOp::SpecialAttackDamage {
                target: CLIENT,
                skill: 8,
                max_damage: 10,
                min_damage: 0,
                hate_override: -1,
                reuse_time: 10,
            }
        }]
    );
}

#[test]
fn is_focus_limit_is_the_whole_cpp_switch() {
    // IsFocusLimit of spdat.cpp: the limit effects 134..=144 and the ones after them
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local t = {}
  for _, id in ipairs({133, 134, 144, 145, 311, 348, 385, 403, 414, 460, 511, 512}) do t[#t + 1] = tostring(eq.is_focus_limit(id)) end
  e.self:Say(table.concat(t, ","))
end"#,
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .join("|")
            .contains("false,true,true,false,true,true,true,true,true,true,true,false"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn name_lookups_take_a_negative_id_as_the_unsigned_wrap() {
    // lua_get_faction_name / lua_get_guild_name_by_id: luabind casts the number, so -4 asks for an id no row has
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say("[" .. eq.get_faction_name(-4) .. "][" .. eq.get_guild_name_by_id(-1) .. "]")
end"#,
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // the fake host echoes what it was asked: the unsigned wrap of the number
    assert!(
        host.calls()
            .join("|")
            .contains("[faction_name-4294967292][guild_name-4294967295]"),
        "{:?}",
        host.calls()
    );
}

/// WriteFixedLengthString padded to the script's length with no limit: a huge length aborted the zone on the allocation.
#[test]
fn a_huge_fixed_string_length_is_capped_not_allocated() {
    let d = Dir::new();
    d.put(
        "testzone/player.lua",
        r#"function event_unhandled_opcode(e)
  local q = Packet(Opcode.Marquee, 8)
  q:WriteFixedLengthString(0, "ab", 2^40)
  q:WriteFixedLengthString(0, "ab", 0x7fffffffffffffff)
  q:WriteFixedLengthString(0, "ab", -5)
  e.self:Message(15, "done " .. q:GetSize())
end"#,
    );
    let (q, h) = engine(&d);
    q.event_player(Event::UnhandledOpcode, CLIENT, "1 77 1 00", 1);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(h.calls().iter().any(|c| c.ends_with("done 8")));
}
