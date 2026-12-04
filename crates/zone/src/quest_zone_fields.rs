//! The `Lua_Zone` getters over the running zone and its `zone` table row (`ZoneStore::GetZone*`).
//!
//! Not bound: the zone timers (`GetTimerDuration`...), `HasGraveyard` and the graveyard point (the
//! graveyard table is not read), `GetInstanceTimeRemaining` and the experience modifier setters.

use eq_db_repos::tables::zone::Zone as ZoneRow;
use eq_quest_lua::ItemVal;

use crate::zone::Zone;

/// `Lua_Zone::<name>` (None = not bound here).
pub(crate) fn zone_field(z: &Zone, row: Option<&ZoneRow>, name: &str) -> Option<ItemVal> {
    use ItemVal::*;
    let int = |v: i64| Int(v);
    let r = |f: &dyn Fn(&ZoneRow) -> ItemVal, default: ItemVal| row.map_or(default, f);
    Some(match name {
        "CanBind" => Bool(z.can_bind),
        "CanCastOutdoor" => Bool(z.can_castoutdoor),
        "CanDoCombat" => Bool(z.can_combat),
        "CanLevitate" => Bool(z.can_levitate),
        "GetZoneTotalBlockedSpells" => int(z.blocked_spells.len() as i64),
        "GetFileName" => Str(z.file_name.clone()),
        "GetMaxClients" => int(i64::from(z.max_clients)),
        "GetSecondsBeforeIdle" => int(i64::from(z.seconds_before_idle)),
        "GetSafeX" => Float(f64::from(z.safe_points[0])),
        "GetSafeY" => Float(f64::from(z.safe_points[1])),
        "GetSafeZ" => Float(f64::from(z.safe_points[2])),
        "GetSafeHeading" => Float(f64::from(z.safe_points[3])),
        "HasMap" => Bool(z.spawns.map.is_some()),
        "HasWaterMap" => Bool(z.spawns.water.is_some()),
        "IsUCSServerAvailable" => Bool(z.ucss_available),
        "GetFogRed" => r(&|w| Int(i64::from(w.fog_red)), Int(0)),
        "GetFogGreen" => r(&|w| Int(i64::from(w.fog_green)), Int(0)),
        "GetFogBlue" => r(&|w| Int(i64::from(w.fog_blue)), Int(0)),
        "GetFogMinimumClip" => r(&|w| Float(f64::from(w.fog_minclip)), Float(0.0)),
        "GetFogMaximumClip" => r(&|w| Float(f64::from(w.fog_maxclip)), Float(0.0)),
        "GetRainChance" => r(&|w| Int(i64::from(w.rain_chance1)), Int(0)),
        "GetRainDuration" => r(&|w| Int(i64::from(w.rain_duration1)), Int(0)),
        "GetSnowChance" => r(&|w| Int(i64::from(w.snow_chance1)), Int(0)),
        "GetSnowDuration" => r(&|w| Int(i64::from(w.snow_duration1)), Int(0)),
        "GetSkyLock" => r(&|w| Int(i64::from(w.skylock)), Int(0)),
        "GetLavaDamage" => r(&|w| Int(i64::from(w.lava_damage)), Int(0)),
        "GetMinimumLavaDamage" => r(&|w| Int(i64::from(w.min_lava_damage)), Int(0)),
        "GetUnderworldTeleportIndex" => r(&|w| Int(i64::from(w.underworld_teleport_index)), Int(0)),
        "BuffTimersSuspended" => r(&|w| Bool(w.suspendbuffs != 0), Bool(false)),
        // Zone::HasWeather: any rain or snow chance in the zone's row
        "HasWeather" => r(
            &|w| {
                Bool(
                    [
                        w.rain_chance1,
                        w.rain_chance2,
                        w.rain_chance3,
                        w.rain_chance4,
                    ]
                    .iter()
                    .chain(&[
                        w.snow_chance1,
                        w.snow_chance2,
                        w.snow_chance3,
                        w.snow_chance4,
                    ])
                    .any(|&c| c != 0),
                )
            },
            Bool(false),
        ),
        "GetZoneType" => int(i64::from(z.zone_type)),
        "GetInstanceTimeRemaining" => int(i64::from(z.instance_time_remaining)),
        "GetGraveyardID" => int(z.graveyard_id as i64),
        "IsCity" => Bool(z.is_city),
        "IsHotzone" => Bool(z.is_hotzone),
        "IsIdleWhenEmpty" => Bool(z.idle_when_empty),
        "IsPVPZone" => Bool(z.pvpzone),
        "IsStaticZone" => Bool(z.static_zone),
        "IsInstancePersistent" => Bool(z.pers_instance),
        "IsRaining" => Bool(z.zone_weather == crate::zone::WEATHER_RAINING),
        "IsSnowing" => Bool(z.zone_weather == crate::zone::WEATHER_SNOWING),
        "BypassesExpansionCheck" => r(&|w| Bool(w.bypass_expansion_check != 0), Bool(false)),
        "GetContentFlags" => r(&|w| Str(w.content_flags.clone()), Str(String::new())),
        "GetContentFlagsDisabled" => r(
            &|w| Str(w.content_flags_disabled.clone()),
            Str(String::new()),
        ),
        "GetExperienceMultiplier" => r(&|w| Float(f64::from(w.zone_exp_multiplier)), Float(0.0)),
        "GetExpansion" => r(&|w| Int(i64::from(w.expansion)), Int(0)),
        "GetFastRegenEndurance" => r(&|w| Int(i64::from(w.fast_regen_endurance)), Int(0)),
        "GetFastRegenHP" => r(&|w| Int(i64::from(w.fast_regen_hp)), Int(0)),
        "GetFastRegenMana" => r(&|w| Int(i64::from(w.fast_regen_mana)), Int(0)),
        "GetFlagNeeded" => r(&|w| Str(w.flag_needed.clone()), Str(String::new())),
        "GetFogDensity" => r(&|w| Float(f64::from(w.fog_density)), Float(0.0)),
        "GetGravity" => r(&|w| Float(f64::from(w.gravity)), Float(0.0)),
        "GetInstanceType" => r(&|w| Int(i64::from(w.insttype)), Int(0)),
        "GetMaximumClip" => r(&|w| Float(f64::from(w.maxclip)), Float(0.0)),
        "GetMaximumExpansion" => r(&|w| Int(i64::from(w.max_expansion)), Int(0)),
        "GetMaximumLevel" => r(&|w| Int(i64::from(w.max_level)), Int(0)),
        "GetMinimumClip" => r(&|w| Float(f64::from(w.minclip)), Float(0.0)),
        "GetMinimumExpansion" => r(&|w| Int(i64::from(w.min_expansion)), Int(0)),
        "GetMinimumLevel" => r(&|w| Int(i64::from(w.min_level)), Int(0)),
        "GetMinimumStatus" => r(&|w| Int(i64::from(w.min_status)), Int(0)),
        "GetNote" => r(&|w| Str(w.note.clone()), Str(String::new())),
        "GetNPCMaximumAggroDistance" => r(&|w| Int(i64::from(w.npc_max_aggro_dist)), Int(0)),
        "GetPEQZone" => r(&|w| Int(i64::from(w.peqzone)), Int(0)),
        "GetRuleSet" => r(&|w| Int(i64::from(w.ruleset)), Int(0)),
        "GetShutdownDelay" => r(&|w| Int(w.shutdowndelay as i64), Int(0)),
        "GetSky" => r(&|w| Int(i64::from(w.sky)), Int(0)),
        "GetTimeType" => r(&|w| Int(i64::from(w.time_type)), Int(0)),
        "GetTimeZone" => r(&|w| Int(i64::from(w.timezone)), Int(0)),
        "GetUnderworld" => r(&|w| Float(f64::from(w.underworld)), Float(0.0)),
        "GetWalkSpeed" => r(&|w| Float(f64::from(w.walkspeed)), Float(0.0)),
        "GetZoneZType" => r(&|w| Int(i64::from(w.ztype)), Int(0)),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_getters_read_the_zone_and_its_row() {
        let (s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut z = Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        z.safe_points = [1.0, 2.0, 3.0, 4.0];
        z.is_city = true;
        let row = eq_db_repos::tables::zone::Zone {
            min_level: 7,
            note: "hi".into(),
            ..Default::default()
        };
        assert_eq!(zone_field(&z, None, "GetSafeY"), Some(ItemVal::Float(2.0)));
        assert_eq!(zone_field(&z, None, "IsCity"), Some(ItemVal::Bool(true)));
        assert_eq!(
            zone_field(&z, None, "GetZoneTotalBlockedSpells"),
            Some(ItemVal::Int(0))
        );
        z.blocked_spells.push(crate::blocked_spells::BlockedSpell {
            spellid: 5,
            kind: 1,
            location: [0.0; 3],
            difference: [0.0; 3],
            message: String::new(),
        });
        assert_eq!(
            zone_field(&z, None, "GetZoneTotalBlockedSpells"),
            Some(ItemVal::Int(1))
        );
        assert_eq!(
            zone_field(&z, Some(&row), "GetMinimumLevel"),
            Some(ItemVal::Int(7))
        );
        assert_eq!(
            zone_field(&z, Some(&row), "GetNote"),
            Some(ItemVal::Str("hi".into()))
        );
        assert_eq!(
            zone_field(&z, None, "GetMinimumLevel"),
            Some(ItemVal::Int(0))
        );
        assert_eq!(zone_field(&z, None, "Bogus"), None);
        // the row's fog, weather, lava and map reads
        let row = eq_db_repos::tables::zone::Zone {
            fog_red: 9,
            rain_chance1: 20,
            lava_damage: 5,
            skylock: 1,
            ..Default::default()
        };
        assert_eq!(
            zone_field(&z, Some(&row), "GetFogRed"),
            Some(ItemVal::Int(9))
        );
        assert_eq!(
            zone_field(&z, Some(&row), "HasWeather"),
            Some(ItemVal::Bool(true))
        );
        assert_eq!(
            zone_field(&z, None, "HasWeather"),
            Some(ItemVal::Bool(false))
        );
        assert_eq!(
            zone_field(&z, Some(&row), "GetLavaDamage"),
            Some(ItemVal::Int(5))
        );
        assert_eq!(
            zone_field(&z, Some(&row), "GetSkyLock"),
            Some(ItemVal::Int(1))
        );
        assert_eq!(zone_field(&z, None, "HasMap"), Some(ItemVal::Bool(false)));
        assert_eq!(
            zone_field(&z, None, "IsUCSServerAvailable"),
            Some(ItemVal::Bool(false))
        );
    }
}
