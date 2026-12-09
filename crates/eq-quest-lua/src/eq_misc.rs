//! More `eq.*` functions of lua_general.cpp: the expansion checks (`is_<expansion>_enabled`,
//! `is_current_expansion_<expansion>`), `get_zone_time`, `target_global` and `attack_npc_type`.

use crate::Inner;
use crate::host::{DataCall, EntKind, HostAction};
use mlua::{Lua, Value};
use std::rc::Weak;

/// Expansion::ExpansionNumber in order (Classic = 0): the two Lua function names of each
const EXPANSIONS: &[(&str, &str)] = &[
    ("is_classic_enabled", "is_current_expansion_classic"),
    (
        "is_the_ruins_of_kunark_enabled",
        "is_current_expansion_the_ruins_of_kunark",
    ),
    (
        "is_the_scars_of_velious_enabled",
        "is_current_expansion_the_scars_of_velious",
    ),
    (
        "is_the_shadows_of_luclin_enabled",
        "is_current_expansion_the_shadows_of_luclin",
    ),
    (
        "is_the_planes_of_power_enabled",
        "is_current_expansion_the_planes_of_power",
    ),
    (
        "is_the_legacy_of_ykesha_enabled",
        "is_current_expansion_the_legacy_of_ykesha",
    ),
    (
        "is_lost_dungeons_of_norrath_enabled",
        "is_current_expansion_lost_dungeons_of_norrath",
    ),
    (
        "is_gates_of_discord_enabled",
        "is_current_expansion_gates_of_discord",
    ),
    (
        "is_omens_of_war_enabled",
        "is_current_expansion_omens_of_war",
    ),
    (
        "is_dragons_of_norrath_enabled",
        "is_current_expansion_dragons_of_norrath",
    ),
    (
        "is_depths_of_darkhollow_enabled",
        "is_current_expansion_depths_of_darkhollow",
    ),
    (
        "is_prophecy_of_ro_enabled",
        "is_current_expansion_prophecy_of_ro",
    ),
    (
        "is_the_serpents_spine_enabled",
        "is_current_expansion_the_serpents_spine",
    ),
    (
        "is_the_buried_sea_enabled",
        "is_current_expansion_the_buried_sea",
    ),
    (
        "is_secrets_of_faydwer_enabled",
        "is_current_expansion_secrets_of_faydwer",
    ),
    (
        "is_seeds_of_destruction_enabled",
        "is_current_expansion_seeds_of_destruction",
    ),
    ("is_underfoot_enabled", "is_current_expansion_underfoot"),
    (
        "is_house_of_thule_enabled",
        "is_current_expansion_house_of_thule",
    ),
    (
        "is_veil_of_alaris_enabled",
        "is_current_expansion_veil_of_alaris",
    ),
    (
        "is_rain_of_fear_enabled",
        "is_current_expansion_rain_of_fear",
    ),
    (
        "is_call_of_the_forsaken_enabled",
        "is_current_expansion_call_of_the_forsaken",
    ),
    (
        "is_the_darkened_sea_enabled",
        "is_current_expansion_the_darkened_sea",
    ),
    (
        "is_the_broken_mirror_enabled",
        "is_current_expansion_the_broken_mirror",
    ),
    (
        "is_empires_of_kunark_enabled",
        "is_current_expansion_empires_of_kunark",
    ),
    (
        "is_ring_of_scale_enabled",
        "is_current_expansion_ring_of_scale",
    ),
    (
        "is_the_burning_lands_enabled",
        "is_current_expansion_the_burning_lands",
    ),
    (
        "is_torment_of_velious_enabled",
        "is_current_expansion_torment_of_velious",
    ),
];

/// Expansion::EXPANSION_ALL
const EXPANSION_ALL: i32 = -1;

/// An integer field of an item (`Lua_Item`), None for an unknown item.
fn item_int(host: &dyn crate::host::QuestHost, id: u32, name: &str) -> Option<i64> {
    match host.item_field(id, name)? {
        crate::host::ItemVal::Int(v) => Some(v),
        _ => None,
    }
}

/// `QuestManager::DoesAugmentFit`: the socket of `inst` the augment fits (`slot` 255: the first free
/// one, `ItemInstance::AvailableAugmentSlot`), -1 when none.
fn augment_fit(
    host: &dyn crate::host::QuestHost,
    inst: &crate::api::ItemInst,
    augment: u32,
    slot: u8,
) -> i8 {
    let Some(info) = &inst.info else { return -1 };
    let Some(aug_type) = item_int(host, augment, "AugType") else {
        return -1;
    };
    let invisible = host
        .rule("Items:AugmentItemAllowInvisibleAugments")
        .is_some_and(|v| v == "true");
    // ItemInstance::IsAugmentSlotAvailable: a common item, an empty socket of a matching type
    let fits = |s: u8| {
        let i = usize::from(s);
        if i >= 6
            || item_int(host, info.id, "ItemClass") != Some(0)
            || inst.augments.get(i).is_some_and(Option::is_some)
        {
            return false;
        }
        let t = item_int(host, info.id, &format!("AugSlotType:{i}")).unwrap_or(0);
        let visible = item_int(host, info.id, &format!("AugSlotVisible:{i}")).unwrap_or(0);
        (aug_type == -1 || (t != 0 && (1i64 << ((t - 1) & 31)) & aug_type != 0))
            && (invisible || visible != 0)
    };
    if slot != 255 {
        return if fits(slot) { slot as i8 } else { -1 };
    }
    (0..6).find(|&s| fits(s)).map_or(-1, |s| s as i8)
}

pub(crate) fn install(lua: &Lua, eq: &mlua::Table, me: Weak<Inner>) -> mlua::Result<()> {
    // QuestManager::DoAugmentSlotsMatch: both items exist and their six socket types are the same
    let m = me.clone();
    eq.set(
        "do_augment_slots_match",
        lua.create_function(move |_, (a, b): (u32, u32)| {
            let Some(inn) = m.upgrade() else {
                return Ok(false);
            };
            let h = &*inn.host;
            Ok(item_int(h, a, "ID").is_some()
                && item_int(h, b, "ID").is_some()
                && (0..6).all(|i| {
                    let k = format!("AugSlotType:{i}");
                    item_int(h, a, &k) == item_int(h, b, &k)
                }))
        })?,
    )?;
    for (name, slotted) in [("does_augment_fit", false), ("does_augment_fit_slot", true)] {
        let m = me.clone();
        eq.set(
            name,
            lua.create_function(
                move |_, (inst, aug, slot): (mlua::AnyUserData, u32, Option<u8>)| {
                    let Some(inn) = m.upgrade() else {
                        return Ok(-1);
                    };
                    let inst = inst.borrow::<crate::api::ItemInst>()?;
                    let slot = if slotted { slot.unwrap_or(255) } else { 255 };
                    Ok(augment_fit(&*inn.host, &inst, aug, slot))
                },
            )?,
        )?;
    }
    let current = |me: &Weak<Inner>| -> i32 {
        me.upgrade()
            .and_then(|i| i.host.rule("Expansion:CurrentExpansion"))
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(EXPANSION_ALL)
    };
    for (n, (enabled, current_is)) in EXPANSIONS.iter().enumerate() {
        let n = n as i32;
        let m = me.clone();
        eq.set(
            *enabled,
            lua.create_function(move |_, ()| {
                let c = current(&m);
                Ok(c >= n || c == EXPANSION_ALL)
            })?,
        )?;
        let m = me.clone();
        eq.set(
            *current_is,
            lua.create_function(move |_, ()| Ok(current(&m) == n))?,
        )?;
    }
    // get_zone_time(): the EQ clock of the zone: {zone_hour, zone_minute, zone_time}
    let m = me.clone();
    eq.set(
        "get_zone_time",
        lua.create_function(move |lua, ()| {
            let (hour, minute) = m.upgrade().map_or((1, 0), |i| i.host.eq_time());
            let t = lua.create_table()?;
            t.set("zone_hour", i32::from(hour) - 1)?;
            t.set("zone_minute", minute)?;
            t.set("zone_time", (i32::from(hour) - 1) * 100 + i32::from(minute))?;
            Ok(t)
        })?,
    )?;
    // target_global(name, value, duration, npc_id, char_id, zone_id)
    let m = me.clone();
    eq.set(
        "target_global",
        lua.create_function(
            move |_,
                  (name, value, duration, npc_id, char_id, zone_id): (
                String,
                Value,
                String,
                u32,
                i32,
                u32,
            )| {
                if let Some(i) = m.upgrade() {
                    i.host.data_call(DataCall::GlobalSet {
                        name,
                        value: match value {
                            Value::String(s) => s.to_string_lossy().to_string(),
                            Value::Integer(n) => n.to_string(),
                            Value::Number(n) => n.to_string(),
                            _ => String::new(),
                        },
                        npc_id,
                        char_id,
                        zone_id,
                        duration,
                    });
                }
                Ok(())
            },
        )?,
    )?;
    // get_characters_in_instance(instance_id): a table of character ids
    let m2 = me.clone();
    eq.set(
        "get_characters_in_instance",
        lua.create_function(move |lua, instance: u32| {
            let t = lua.create_table()?;
            if let Some(i) = m2.upgrade()
                && let Some(s) = i.host.data_call(DataCall::InstanceCharacters { instance })
            {
                for (k, id) in s
                    .split(',')
                    .filter_map(|v| v.parse::<u32>().ok())
                    .enumerate()
                {
                    t.set(k + 1, id)?;
                }
            }
            Ok(t)
        })?,
    )?;
    // attack_npc(entity_id): the running NPC takes that mob on its hate list (QuestManager::attacknpc)
    let m = me.clone();
    eq.set(
        "attack_npc",
        lua.create_function(move |_, entity_id: u32| {
            let Some(i) = m.upgrade() else { return Ok(()) };
            let Some(owner) =
                i.st.borrow()
                    .running
                    .last()
                    .and_then(|r| r.owner)
                    .filter(|o| o.kind == EntKind::Npc)
            else {
                return Ok(());
            };
            let target = i
                .host
                .mob_info(entity_id)
                .filter(|t| matches!(t.kind, Some(EntKind::Npc | EntKind::Client)));
            match target {
                // IsAttackAllowed (true for itself), then AddToHateList (which ignores the owner itself)
                Some(t)
                    if i.host
                        .mob_get(owner.id, "IsAttackAllowed", [f64::from(entity_id), 0.0])
                        .is_some_and(|v| v != 0.0) =>
                {
                    if entity_id != owner.id {
                        i.host.act(HostAction::Attack {
                            npc: owner.id,
                            target: entity_id,
                        });
                    }
                    let _ = t;
                }
                Some(t) => i.host.mob_say(
                    owner.id,
                    &format!("I am unable to attack {}.", t.name),
                    None,
                ),
                None => i.host.mob_say(
                    owner.id,
                    &format!("I am unable to locate NPC entity {entity_id}"),
                    None,
                ),
            }
            Ok(())
        })?,
    )?;
    // pause(seconds): the running NPC stops wandering for that long (QuestManager::pause)
    let m = me.clone();
    eq.set(
        "pause",
        lua.create_function(move |_, duration: i32| {
            let Some(i) = m.upgrade() else { return Ok(()) };
            let Some(owner) =
                i.st.borrow()
                    .running
                    .last()
                    .and_then(|r| r.owner)
                    .filter(|o| o.kind == EntKind::Npc)
            else {
                return Ok(());
            };
            i.host.act(HostAction::MobOp {
                id: owner.id,
                op: crate::host::MobOp::PauseWandering(duration),
            });
            Ok(())
        })?,
    )?;
    // attack_npc_type(npc_type_id): the running NPC takes the first NPC of that type on its hate list
    let m = me;
    eq.set(
        "attack_npc_type",
        lua.create_function(move |_, npc_type: u32| {
            let Some(i) = m.upgrade() else { return Ok(()) };
            let Some(owner) =
                i.st.borrow()
                    .running
                    .last()
                    .and_then(|r| r.owner)
                    .filter(|o| o.kind == EntKind::Npc)
            else {
                return Ok(());
            };
            let target = i
                .host
                .entities(EntKind::Npc)
                .into_iter()
                .find(|r| i.host.npc_type_id(r.id) == npc_type);
            match target {
                Some(t)
                    if i.host
                        .mob_get(owner.id, "IsAttackAllowed", [f64::from(t.id), 0.0])
                        .is_some_and(|v| v != 0.0) =>
                {
                    if t.id != owner.id {
                        i.host.act(HostAction::Attack {
                            npc: owner.id,
                            target: t.id,
                        });
                    }
                }
                Some(t) => {
                    let name = i.host.mob_name(t.id);
                    i.host
                        .mob_say(owner.id, &format!("I am unable to attack {name}."), None);
                }
                None => i.host.mob_say(
                    owner.id,
                    &format!("I am unable to locate NPC type {npc_type}"),
                    None,
                ),
            }
            Ok(())
        })?,
    )?;
    Ok(())
}
