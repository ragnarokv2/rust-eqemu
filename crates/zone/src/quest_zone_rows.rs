//! `eq.get_zone_*(zone_id[, slot][, version])` of lua_general.cpp: the `ZoneStore::GetZone*` getters over
//! the `zone` table row of any zone (the version with the fall back to version 0). A zone the table does
//! not have answers the upstream defaults (`DEFAULT_MINIMUM_CLIP` ... in common/zone_store.cpp).

use eq_db_repos::tables::zone::Zone as ZoneRow;
use eq_quest_lua::ItemVal;

/// `name` is the Lua name without `eq.get_zone_`; `slot` is the fog / rain / snow slot (0 = the base fog
/// or the first weather slot). None: not one of these.
pub(crate) fn row_field(row: Option<&ZoneRow>, name: &str, slot: u8) -> Option<ItemVal> {
    use ItemVal::{Float, Int, Str};
    let i = |f: &dyn Fn(&ZoneRow) -> i64, d: i64| Int(row.map_or(d, f));
    let f = |g: &dyn Fn(&ZoneRow) -> f32, d: f32| Float(f64::from(row.map_or(d, g)));
    let s = |g: &dyn Fn(&ZoneRow) -> &str| Str(row.map_or("", g).to_string());
    // the four weather slots (1-based in the column names; slot 0 and an unknown slot read the first)
    let pick = |a: [i32; 4]| i64::from(a[(slot as usize).saturating_sub(1).min(3)]);
    Some(match name {
        "bypass_expansion_check" => i(&|z| i64::from(z.bypass_expansion_check), 0),
        "can_bind" => i(&|z| i64::from(z.canbind), 0),
        "can_combat" => i(&|z| i64::from(z.cancombat), 0),
        "can_levitate" => i(&|z| i64::from(z.canlevitate), 0),
        "cast_outdoor" => i(&|z| i64::from(z.castoutdoor), 0),
        "content_flags" => s(&|z| &z.content_flags),
        "content_flags_disabled" => s(&|z| &z.content_flags_disabled),
        "expansion" => i(&|z| i64::from(z.expansion), 0),
        "experience_multiplier" => f(&|z| z.zone_exp_multiplier, 1.0),
        "fast_regen_endurance" => i(&|z| i64::from(z.fast_regen_endurance), 180),
        "fast_regen_hp" => i(&|z| i64::from(z.fast_regen_hp), 180),
        "fast_regen_mana" => i(&|z| i64::from(z.fast_regen_mana), 180),
        "flag_needed" => s(&|z| &z.flag_needed),
        "fog_density" => f(&|z| z.fog_density, 0.0),
        "graveyard_id" => f(&|z| z.graveyard_id, 0.0),
        "gravity" => f(&|z| z.gravity, 0.4),
        "hotzone" => i(&|z| i64::from(z.hotzone), 0),
        "idle_when_empty" => i(&|z| i64::from(z.idle_when_empty), 1),
        "instance_type" => i(&|z| i64::from(z.insttype), 0),
        "lava_damage" => i(&|z| i64::from(z.lava_damage), 0),
        "maximum_clip" => f(&|z| z.maxclip, 175.0),
        "maximum_expansion" => i(&|z| i64::from(z.max_expansion), -1),
        "maximum_level" => i(&|z| i64::from(z.max_level), 255),
        "maximum_players" => i(&|z| i64::from(z.maxclients), 0),
        "minimum_clip" => f(&|z| z.minclip, 50.0),
        "minimum_expansion" => i(&|z| i64::from(z.min_expansion), -1),
        "minimum_lava_damage" => i(&|z| i64::from(z.min_lava_damage), 0),
        "minimum_level" => i(&|z| i64::from(z.min_level), 0),
        "minimum_status" => i(&|z| i64::from(z.min_status), 0),
        "note" => s(&|z| &z.note),
        "npc_maximum_aggro_distance" => i(&|z| i64::from(z.npc_max_aggro_dist), 600),
        "peqzone" => i(&|z| i64::from(z.peqzone), 0),
        "rule_set" => i(&|z| i64::from(z.ruleset), 0),
        "seconds_before_idle" => i(&|z| i64::from(z.seconds_before_idle), 60),
        "shutdown_delay" => i(&|z| z.shutdowndelay as i64, 3_600_000),
        "sky" => i(&|z| i64::from(z.sky), 0),
        "sky_lock" => i(&|z| i64::from(z.skylock), 0),
        "suspend_buffs" => i(&|z| i64::from(z.suspendbuffs), 0),
        "time_type" => i(&|z| i64::from(z.time_type), 0),
        "time_zone" => i(&|z| i64::from(z.timezone), 0),
        "type" => i(&|z| i64::from(z.r#type), 1),
        "underworld" => f(&|z| z.underworld, 0.0),
        "underworld_teleport_index" => i(&|z| i64::from(z.underworld_teleport_index), 0),
        "walk_speed" => f(&|z| z.walkspeed, 0.4),
        "ztype" => i(&|z| i64::from(z.ztype), 0),
        // fog slot 0 (any other slot number too) is the zone's own fog, 1-4 the four fog slots
        "fog_red" => i(
            &|z| match slot {
                1 => i64::from(z.fog_red1),
                2 => i64::from(z.fog_red2),
                3 => i64::from(z.fog_red3),
                4 => i64::from(z.fog_red4),
                _ => i64::from(z.fog_red),
            },
            0,
        ),
        "fog_green" => i(
            &|z| match slot {
                1 => i64::from(z.fog_green1),
                2 => i64::from(z.fog_green2),
                3 => i64::from(z.fog_green3),
                4 => i64::from(z.fog_green4),
                _ => i64::from(z.fog_green),
            },
            0,
        ),
        "fog_blue" => i(
            &|z| match slot {
                1 => i64::from(z.fog_blue1),
                2 => i64::from(z.fog_blue2),
                3 => i64::from(z.fog_blue3),
                4 => i64::from(z.fog_blue4),
                _ => i64::from(z.fog_blue),
            },
            0,
        ),
        "fog_minimum_clip" => f(
            &|z| match slot {
                1 => z.fog_minclip1,
                2 => z.fog_minclip2,
                3 => z.fog_minclip3,
                4 => z.fog_minclip4,
                _ => z.fog_minclip,
            },
            50.0,
        ),
        "fog_maximum_clip" => f(
            &|z| match slot {
                1 => z.fog_maxclip1,
                2 => z.fog_maxclip2,
                3 => z.fog_maxclip3,
                4 => z.fog_maxclip4,
                _ => z.fog_maxclip,
            },
            175.0,
        ),
        "rain_chance" => i(
            &|z| {
                pick([
                    z.rain_chance1,
                    z.rain_chance2,
                    z.rain_chance3,
                    z.rain_chance4,
                ])
            },
            0,
        ),
        "rain_duration" => i(
            &|z| {
                pick([
                    z.rain_duration1,
                    z.rain_duration2,
                    z.rain_duration3,
                    z.rain_duration4,
                ])
            },
            0,
        ),
        "snow_chance" => i(
            &|z| {
                pick([
                    z.snow_chance1,
                    z.snow_chance2,
                    z.snow_chance3,
                    z.snow_chance4,
                ])
            },
            0,
        ),
        "snow_duration" => i(
            &|z| {
                pick([
                    z.snow_duration1,
                    z.snow_duration2,
                    z.snow_duration3,
                    z.snow_duration4,
                ])
            },
            0,
        ),
        _ => return None,
    })
}

/// QuestManager::UpdateZoneHeader: one field of the zone's NewZone_Struct by name (any case); an unknown
/// name changes nothing (the caller resends the header either way)
pub(crate) fn update_zone_header(
    n: &mut crate::structs::emu::NewZone_Struct,
    key: &str,
    value: &str,
) {
    use eq_db_repos::cparse::{atoi, strtof};
    let (i, f) = (atoi(value.as_bytes()), strtof(value.as_bytes()));
    match key.to_ascii_lowercase().as_str() {
        "ztype" => n.ztype = i as u8,
        "fog_red" => n.fog_red = [i as u8; 4],
        "fog_green" => n.fog_green = [i as u8; 4],
        "fog_blue" => n.fog_blue = [i as u8; 4],
        "fog_minclip" => n.fog_minclip = [f; 4],
        "fog_maxclip" => n.fog_maxclip = [f; 4],
        "gravity" => n.gravity = f,
        "time_type" => n.time_type = i as u8,
        "rain_chance" => n.rain_chance = [i as u8; 4],
        "rain_duration" => n.rain_duration = [i as u8; 4],
        "snow_chance" => n.snow_chance = [i as u8; 4],
        "snow_duration" => n.snow_duration = [i as u8; 4],
        "sky" => n.sky = i as u8,
        "safe_x" => n.safe_x = f,
        "safe_y" => n.safe_y = f,
        "safe_z" => n.safe_z = f,
        "safe_heading" => n.safe_heading = f,
        "max_z" => n.max_z = f,
        "underworld" => n.underworld = f,
        "minclip" => n.minclip = f,
        "maxclip" => n.maxclip = f,
        "fog_density" => n.fog_density = f,
        "suspendbuffs" => n.suspend_buffs = i as u32,
        "lavadamage" => n.lava_damage = i as u32,
        "minlavadamage" => n.min_lava_damage = i as u32,
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_and_defaults() {
        let z = ZoneRow {
            min_level: 7,
            note: "n".into(),
            fog_red2: 9,
            fog_red: 4,
            rain_chance3: 33,
            ..Default::default()
        };
        assert_eq!(
            row_field(Some(&z), "minimum_level", 0),
            Some(ItemVal::Int(7))
        );
        assert_eq!(
            row_field(Some(&z), "note", 0),
            Some(ItemVal::Str("n".into()))
        );
        assert_eq!(row_field(Some(&z), "fog_red", 2), Some(ItemVal::Int(9)));
        assert_eq!(row_field(Some(&z), "fog_red", 0), Some(ItemVal::Int(4)));
        assert_eq!(
            row_field(Some(&z), "rain_chance", 3),
            Some(ItemVal::Int(33))
        );
        // no such zone: the upstream defaults
        assert_eq!(row_field(None, "maximum_level", 0), Some(ItemVal::Int(255)));
        assert_eq!(
            row_field(None, "seconds_before_idle", 0),
            Some(ItemVal::Int(60))
        );
        assert_eq!(
            row_field(None, "gravity", 0),
            Some(ItemVal::Float(f64::from(0.4f32)))
        );
        assert_eq!(row_field(None, "bogus", 0), None);
    }
}
