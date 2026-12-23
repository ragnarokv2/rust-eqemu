//! Zone (zone/zone.cpp): the booted zone's data, its client auth list and its process timers.
//! Bootup/Init/Shutdown live on `Server` (they touch the world link, the entity list and the
//! globals the C++ reaches through `zone`), the zone's own state lives here.

use eq_db_repos::tables::zone_points::ZonePoints as ZonePointRow;

use crate::eqtime::EqTime;
use crate::pod::{self, strcpy};
use crate::rules::Rules;
use crate::structs::emu::{NewZone_Struct, ServerZoneIncomingClient_Struct, ZonePoint_Entry};
use crate::timer::Timer;
use crate::zone_store::ZoneStore;
use crate::{log, strings};
use std::time::Instant;

/// zone/zone.h ZonePoint
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ZonePoint {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub heading: f32,
    pub number: u16,
    pub target_x: f32,
    pub target_y: f32,
    pub target_z: f32,
    pub target_heading: f32,
    pub target_zone_id: u16,
    pub target_zone_instance: i32,
    pub client_version_mask: u32,
    pub is_virtual: bool,
    pub height: i32,
    pub width: i32,
}

impl ZonePoint {
    pub fn from_row(r: &ZonePointRow) -> ZonePoint {
        ZonePoint {
            x: r.x,
            y: r.y,
            z: r.z,
            heading: r.heading,
            number: r.number,
            target_x: r.target_x,
            target_y: r.target_y,
            target_z: r.target_z,
            target_heading: r.target_heading,
            target_zone_id: r.target_zone_id as u16,
            target_zone_instance: r.target_instance as i32,
            client_version_mask: r.client_version_mask,
            is_virtual: r.is_virtual > 0,
            height: r.height,
            width: r.width,
        }
    }
}

/// zone/zone.h ZoneClientAuth_Struct
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClientAuth {
    pub ip: u32,
    pub wid: u32,
    pub accid: u32,
    pub admin: i16,
    pub charid: u32,
    pub lsid: u32,
    pub tellsoff: bool,
    pub charname: Vec<u8>,
    pub lskey: Vec<u8>,
    pub stale: bool,
    /// (not in the C++) its client has come: the entry stays in the list until the sweep, see [`Zone::expects_client`]
    pub used: bool,
}

/// EQ::constants::WeatherTypes
pub const WEATHER_NONE: u8 = 0;
pub const WEATHER_RAINING: u8 = 1;
pub const WEATHER_SNOWING: u8 = 2;

/// AUTHENTICATION_TIMEOUT (common/database.h), seconds
const AUTHENTICATION_TIMEOUT: u32 = 60;

pub struct Zone {
    pub zone_id: u32,
    pub instance_id: u32,
    pub instance_version: u16,
    pub short_name: String,
    pub long_name: String,
    pub file_name: String,
    pub static_zone: bool,
    pub zone_server_id: u32,
    pub newzone_data: NewZone_Struct,
    pub map_name: Option<String>,
    pub zone_type: u8,
    pub can_bind: bool,
    pub is_city: bool,
    pub can_combat: bool,
    pub can_levitate: bool,
    pub can_castoutdoor: bool,
    pub is_hotzone: bool,
    /// `level_exp_mod`: level -> (ExpMod, AAExpMod); loaded only with `Zone:LevelBasedEXPMods`
    pub level_exp_mod: std::collections::HashMap<u8, (f32, f32)>,
    pub client_update_range: u32,
    pub default_ruleset: u32,
    pub graveyard_id: f32,
    pub max_clients: i32,
    pub idle_when_empty: bool,
    pub seconds_before_idle: u32,
    pub safe_points: [f32; 4],
    pub pvpzone: bool,
    pub zone_time: EqTime,
    pub zone_has_current_time: bool,
    pub is_zone_time_localized: bool,
    /// ZoneSpellsBlocked rows of this zone (`LoadZoneBlockedSpells`)
    pub blocked_spells: Vec<crate::blocked_spells::BlockedSpell>,
    pub zone_weather: u8,
    pub weather_intensity: u8,
    pub weather_timer: Timer,
    pub autoshutdown_timer: Timer,
    /// since when this idle zone waits for world to confirm that it may shut down
    pub retiring: Option<Instant>,
    /// Instance_Timer: when this instance expires (None = not an instance, or one that never does)
    pub instance_timer: Option<Timer>,
    /// `Zone::instance_time_remaining` (only a script sets it) and the queue of `Zones:Signal` ids
    pub instance_time_remaining: u32,
    pub zone_signals: std::collections::VecDeque<i32>,
    /// Instance_Shutdown_Timer: the 20 s between the expiry and the zone going to sleep
    pub instance_shutdown_timer: Option<Timer>,
    /// Instance_Warning_timer
    pub instance_warning_timer: Option<Timer>,
    /// pers_instance
    pub pers_instance: bool,
    pub clientauth_timer: Timer,
    pub client_auth_list: Vec<ClientAuth>,
    pub zone_point_list: Vec<ZonePoint>,
    pub virtual_zone_point_list: Vec<ZonePointRow>,
    pub ucss_available: bool,
    pub last_ucss_update: u32,
    /// the spawn points, spawn groups, NPC types, grids, map and pathing
    pub spawns: Box<crate::zone_npcs::ZoneSpawns>,
    /// Zone::aa_abilities and aa_ranks (LoadAlternateAdvancement)
    pub aa: std::sync::Arc<crate::aa::AaData>,
    /// `Zone::merc_templates` and `merc_stance_list` (read with `Mercs:AllowMercs`)
    pub merc: crate::merc::MercTemplates,
}

impl Zone {
    /// `base` with the `level_exp_mod` entry of `level` (what the C++ reads as
    /// `zone->level_exp_mod[GetLevel()]`; no entry reads as a zero `ExpMod`).
    pub fn exp_zone(
        &self,
        base: &eq_formulas::exp::ExpZone,
        level: u8,
    ) -> eq_formulas::exp::ExpZone {
        let e = self.level_exp_mod.get(&level);
        eq_formulas::exp::ExpZone {
            level_exp_mod: e.is_some(),
            exp_mod: e.map_or(0.0, |e| e.0),
            aa_exp_mod: e.map_or(0.0, |e| e.1),
            ..base.clone()
        }
    }

    /// Zone::Zone(zoneid, instanceid, short_name): the zone-row fields the constructor reads.
    /// `server_type` is Database::GetServerType (1 = PvP server), `instance_version` GetInstanceVersion.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        store: &ZoneStore,
        rules: &Rules,
        zone_id: u32,
        instance_id: u32,
        instance_version: u16,
        short_name: &str,
        server_type: u32,
        now: i64,
    ) -> Zone {
        let short_name = short_name.to_lowercase();
        let mut z = Zone {
            zone_id,
            instance_id,
            instance_version,
            short_name: short_name.clone(),
            long_name: String::new(),
            file_name: String::new(),
            static_zone: false,
            zone_server_id: 0,
            newzone_data: pod::zeroed(),
            map_name: None,
            zone_type: 0,
            can_bind: false,
            is_city: false,
            can_combat: true, // (the zone row sets it at load; upstream leaves it unset until then)
            can_levitate: false,
            can_castoutdoor: false,
            is_hotzone: false,
            level_exp_mod: Default::default(),
            client_update_range: 0,
            default_ruleset: 0,
            graveyard_id: 0.0,
            max_clients: 0,
            idle_when_empty: true,
            seconds_before_idle: 60,
            safe_points: [0.0; 4],
            pvpzone: server_type == 1,
            zone_time: EqTime::new(now),
            zone_has_current_time: false,
            is_zone_time_localized: false,
            blocked_spells: Vec::new(),
            zone_weather: WEATHER_NONE,
            weather_intensity: 0,
            weather_timer: Timer::new(60000),
            autoshutdown_timer: Timer::new(rules.i("Zone:AutoShutdownDelay") as u32),
            retiring: None,
            instance_timer: None,
            instance_time_remaining: 0,
            zone_signals: Default::default(),
            instance_shutdown_timer: None,
            instance_warning_timer: None,
            pers_instance: false,
            clientauth_timer: Timer::new(AUTHENTICATION_TIMEOUT * 1000),
            client_auth_list: vec![],
            zone_point_list: vec![],
            virtual_zone_point_list: vec![],
            ucss_available: false,
            last_ucss_update: 0,
            spawns: Box::default(),
            aa: Default::default(),
            merc: Default::default(),
        };
        let id = store.zone_id(&short_name);
        if let Some(r) = store.zone_with_fallback(rules, id, instance_version as i32) {
            z.long_name = r.long_name.clone();
            z.safe_points = [r.safe_x, r.safe_y, r.safe_z, r.safe_heading];
            z.graveyard_id = r.graveyard_id;
            z.max_clients = r.maxclients;
            z.idle_when_empty = r.idle_when_empty != 0;
            z.seconds_before_idle = r.seconds_before_idle;
            z.file_name = if r.file_name.is_empty() {
                short_name.clone()
            } else {
                r.file_name.clone()
            };
        }
        if z.long_name.is_empty() {
            z.long_name = "Long zone missing".into();
        }
        z.weather_timer.start(0);
        z
    }

    /// LoadZoneCFG: the NewZone_Struct and the zone flags from the zone row (with version fallback).
    pub fn load_zone_cfg(
        &mut self,
        store: &ZoneStore,
        rules: &Rules,
        filename: &str,
        instance_version: u16,
    ) -> bool {
        let id = store.zone_id(filename);
        let Some(z) = store.zone_with_fallback(rules, id, instance_version as i32) else {
            log!(
                Error,
                "Failed to load zone data for [{filename}] instance_version [{instance_version}]"
            );
            return false;
        };
        let n = &mut self.newzone_data;
        *n = pod::zeroed();
        n.zone_id = self.zone_id as u16;
        n.ztype = z.ztype;
        self.zone_type = n.ztype;
        // kept C++ quirk: slot 0 is fog_X, slots 1..3 are fog_X2..4 (fog_X1 is never read)
        n.fog_red = [z.fog_red, z.fog_red2, z.fog_red3, z.fog_red4];
        n.fog_blue = [z.fog_blue, z.fog_blue2, z.fog_blue3, z.fog_blue4];
        n.fog_green = [z.fog_green, z.fog_green2, z.fog_green3, z.fog_green4];
        n.fog_minclip = [
            z.fog_minclip,
            z.fog_minclip2,
            z.fog_minclip3,
            z.fog_minclip4,
        ];
        n.fog_maxclip = [
            z.fog_maxclip,
            z.fog_maxclip2,
            z.fog_maxclip3,
            z.fog_maxclip4,
        ];
        // the int columns are narrowed to the struct's uint8 arrays
        n.rain_chance = [
            z.rain_chance1,
            z.rain_chance2,
            z.rain_chance3,
            z.rain_chance4,
        ]
        .map(|v| v as u8);
        n.rain_duration = [
            z.rain_duration1,
            z.rain_duration2,
            z.rain_duration3,
            z.rain_duration4,
        ]
        .map(|v| v as u8);
        n.snow_chance = [
            z.snow_chance1,
            z.snow_chance2,
            z.snow_chance3,
            z.snow_chance4,
        ]
        .map(|v| v as u8);
        n.snow_duration = [
            z.snow_duration1,
            z.snow_duration2,
            z.snow_duration3,
            z.snow_duration4,
        ]
        .map(|v| v as u8);
        n.fog_density = z.fog_density;
        n.sky = z.sky;
        n.zone_exp_multiplier = z.zone_exp_multiplier;
        n.safe_x = z.safe_x;
        n.safe_y = z.safe_y;
        n.safe_z = z.safe_z;
        n.safe_heading = z.safe_heading;
        n.underworld = z.underworld;
        n.minclip = z.minclip;
        n.maxclip = z.maxclip;
        n.time_type = z.time_type;
        n.gravity = z.gravity;
        n.fast_regen_hp = if z.fast_regen_hp > 0 {
            z.fast_regen_hp as u32
        } else {
            180
        };
        n.fast_regen_mana = if z.fast_regen_mana > 0 {
            z.fast_regen_mana as u32
        } else {
            180
        };
        n.fast_regen_endurance = if z.fast_regen_endurance > 0 {
            z.fast_regen_endurance as u32
        } else {
            180
        };
        n.npc_aggro_max_dist = z.npc_max_aggro_dist as u32;
        n.underworld_teleport_index = z.underworld_teleport_index as u32;
        n.lava_damage = z.lava_damage as u32;
        n.min_lava_damage = z.min_lava_damage as u32;
        n.suspend_buffs = z.suspendbuffs as u32;
        self.can_bind = z.canbind != 0;
        self.is_city = z.canbind == 2;
        self.can_combat = z.cancombat != 0;
        self.can_levitate = z.canlevitate != 0;
        self.can_castoutdoor = z.castoutdoor != 0;
        self.is_hotzone = z.hotzone != 0;
        self.client_update_range = z.client_update_range;
        self.default_ruleset = z.ruleset;
        self.graveyard_id = z.graveyard_id;
        self.max_clients = z.maxclients;
        self.idle_when_empty = z.idle_when_empty != 0;
        self.seconds_before_idle = z.seconds_before_idle;
        self.safe_points = [z.safe_x, z.safe_y, z.safe_z, z.safe_heading];
        self.map_name = Some(if z.map_file_name.is_empty() {
            z.short_name.clone()
        } else {
            z.map_file_name.clone()
        });
        let short = eq_db_repos::latin1_encode(&self.short_name);
        let long = eq_db_repos::latin1_encode(&self.long_name);
        strcpy(&mut n.zone_short_name, &short);
        strcpy(&mut n.zone_long_name, &long);
        strcpy(&mut n.zone_short_name2, &short);
        log!(
            Info,
            "Successfully loaded zone headers for zone [{}] long_name [{}] version [{}] instance_id [{}]",
            self.short_name,
            self.long_name,
            self.instance_version,
            instance_version
        );
        true
    }

    /// Handle_Connect_OP_ReqNewZone: OP_NewZone is newzone_data with the character's name.
    pub fn new_zone_packet(&self, char_name: &[u8]) -> Vec<u8> {
        let mut n = self.newzone_data;
        strcpy(&mut n.char_name, char_name);
        pod::to_vec(&n)
    }

    /// Client::SendZonePoints: OP_SendZonepoints, the points this client version can use, plus
    /// one zeroed entry at the end (zpsize counts count + 1 entries).
    pub fn zone_points_packet(&self, client_version_bit: u32) -> Vec<u8> {
        let points: Vec<&ZonePoint> = self
            .zone_point_list
            .iter()
            .filter(|p| client_version_bit & p.client_version_mask != 0)
            .collect();
        let mut out = (points.len() as u32).to_le_bytes().to_vec();
        for p in &points {
            let mut e: ZonePoint_Entry = pod::zeroed();
            e.iterator = p.number as u32;
            e.x = p.target_x;
            e.y = p.target_y;
            e.z = p.target_z;
            e.heading = p.target_heading;
            e.zoneid = p.target_zone_id;
            // same zone, instance 0: the current instance, so the client does not zone
            let mut target_instance = p.target_zone_instance;
            if p.target_zone_id as u32 == self.zone_id && p.target_zone_instance == 0 {
                target_instance = self.instance_id as i32;
            }
            e.zoneinstance = target_instance as u16;
            out.extend_from_slice(pod::bytes(&e));
        }
        out.resize(4 + (points.len() + 1) * size_of::<ZonePoint_Entry>(), 0);
        out
    }

    /// AddAuth
    pub fn add_auth(&mut self, s: &ServerZoneIncomingClient_Struct) {
        self.client_auth_list.push(ClientAuth {
            ip: s.ip,
            wid: s.wid,
            accid: s.accid,
            admin: s.admin,
            charid: s.charid,
            lsid: s.lsid,
            tellsoff: s.tellsoff != 0,
            // strn0cpy into charname[64] / lskey[30]
            charname: pod::cstr(&s.charname[..63]),
            lskey: pod::cstr(&s.lskey[..29]),
            stale: false,
            used: false,
        });
    }

    /// (guard, not in the C++) someone world sent here has not come yet
    pub fn expects_client(&self) -> bool {
        self.client_auth_list.iter().any(|a| !a.used)
    }

    /// RemoveAuth(lsid): every entry with that lsid.
    pub fn remove_auth_lsid(&mut self, lsid: u32) {
        self.client_auth_list.retain(|a| a.lsid != lsid);
    }

    /// GetAuth: the first entry whose name matches (case-insensitive); marks it stale.
    pub fn get_auth(&mut self, name: &[u8]) -> Option<ClientAuth> {
        let a = self
            .client_auth_list
            .iter_mut()
            .find(|a| a.charname.eq_ignore_ascii_case(name))?;
        a.stale = true;
        a.used = true;
        Some(a.clone())
    }

    /// Zone::Process: the clientauth sweep (two ticks of 60 s drop an unused auth).
    pub fn process_auth(&mut self) {
        if self.clientauth_timer.check() {
            self.client_auth_list.retain_mut(|a| {
                if a.stale {
                    false
                } else {
                    a.stale = true;
                    true
                }
            });
        }
    }

    /// HasWeather
    pub fn has_weather(&self) -> bool {
        let n = &self.newzone_data;
        n.rain_chance
            .iter()
            .chain(n.snow_chance.iter())
            .any(|&c| c != 0)
    }

    /// ChangeWeather (the random draws are passed in so the rules are testable). Returns true when
    /// the weather changed and must be sent to the clients (weatherSend), as the C++ does.
    pub fn change_weather(
        &mut self,
        rules: &Rules,
        slot: usize,
        roll: u8,
        intensity_roll: u8,
    ) -> bool {
        if !self.has_weather() {
            self.weather_timer.disable();
            return false;
        }
        let n = &self.newzone_data;
        let slot = slot.min(3);
        let (rain_chance, rain_duration) = (n.rain_chance[slot], n.rain_duration[slot]);
        let (snow_chance, snow_duration) = (n.snow_chance[slot], n.snow_duration[slot]);
        let mut weather_timer: u32 = 0;
        let old = self.zone_weather;
        let mut changed = false;
        // `duration` is a uint8 in the C++: duration * 3 is narrowed
        let dur = |d: u8| -> u8 { if d == 0 { 1 } else { (d as u32 * 3) as u8 } };
        if old == WEATHER_NONE {
            if rain_chance != 0 || snow_chance != 0 {
                if rain_chance >= snow_chance {
                    if rain_chance >= roll {
                        weather_timer = dur(rain_duration) as u32 * 60 * 1000;
                        self.weather_timer.start(weather_timer);
                        self.zone_weather = WEATHER_RAINING;
                        self.weather_intensity = intensity_roll;
                        changed = true;
                    }
                } else if snow_chance >= roll {
                    weather_timer = dur(snow_duration) as u32 * 60 * 1000;
                    self.weather_timer.start(weather_timer);
                    self.zone_weather = WEATHER_SNOWING;
                    self.weather_intensity = intensity_roll;
                    changed = true;
                }
            }
        } else {
            changed = true;
            if old == WEATHER_RAINING {
                weather_timer = dur(rain_duration) as u32 * 60 * 1000;
                self.weather_timer.start(weather_timer);
                self.weather_intensity = 0;
            } else if old == WEATHER_SNOWING {
                weather_timer = dur(snow_duration) as u32 * 60 * 1000;
                self.weather_timer.start(weather_timer);
                self.weather_intensity = 0;
            }
        }
        if !changed && weather_timer == 0 {
            self.weather_timer
                .start((rules.i("Zone:WeatherTimer") as u32).wrapping_mul(1000));
        }
        changed
    }

    /// After weatherSend: the C++ clears the weather once its intensity is back to 0.
    pub fn after_weather_send(&mut self) {
        if self.weather_intensity == 0 {
            self.zone_weather = WEATHER_NONE;
        }
    }

    /// weatherSend's 8-byte OP_Weather body.
    pub fn weather_packet(&self) -> Vec<u8> {
        let mut p = vec![0u8; 8];
        if self.zone_weather > WEATHER_NONE {
            p[0] = self.zone_weather - 1;
            p[4] = self.weather_intensity;
        }
        p
    }

    /// GetZoneDescription
    pub fn description(&self) -> String {
        format!(
            "PID ({}) {} ({}){}{}",
            std::process::id(),
            self.long_name,
            self.zone_id,
            if self.instance_id != 0 {
                format!(" (Instance ID {})", self.instance_id)
            } else {
                String::new()
            },
            if self.instance_version != 0 {
                format!(" (Version {})", self.instance_version)
            } else {
                String::new()
            }
        )
    }

    /// GetMaxClients != 0 && numclients >= max
    pub fn is_full(&self, numclients: u32) -> bool {
        self.max_clients != 0 && numclients as i64 >= self.max_clients as i64
    }

    /// SetUCSServerAvailable
    pub fn set_ucs_server_available(&mut self, available: bool, ts: u32) -> bool {
        if self.last_ucss_update == ts && self.ucss_available != available {
            self.ucss_available = false;
            return true; // the caller sends RequestUCSServerStatus again
        }
        if self.last_ucss_update < ts {
            self.ucss_available = available;
        }
        false
    }
}

/// The loglevel variable Bootup parses (only logged by this port).
pub fn parse_loglevel(v: &str) -> [u8; 4] {
    let i = strings::to_int(v);
    if i > 9 {
        let b = v.as_bytes();
        let mut out = [0u8; 4];
        for (k, o) in out.iter_mut().enumerate() {
            *o = match b.get(k) {
                Some(c) if c.is_ascii_digit() => c - b'0',
                _ => 0,
            };
        }
        out
    } else {
        [i as u8, 0, 0, 0]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eq_db_repos::tables::zone::Zone as ZoneRow;

    fn store() -> ZoneStore {
        ZoneStore {
            zones: vec![ZoneRow {
                zoneidnumber: 2,
                short_name: "qeynos2".into(),
                long_name: "North Qeynos".into(),
                safe_x: 1.0,
                safe_y: 2.0,
                safe_z: 3.0,
                safe_heading: 4.0,
                fog_red: 10,
                fog_red1: 11,
                fog_red2: 12,
                fog_red3: 13,
                fog_red4: 14,
                rain_chance1: 300,
                fast_regen_hp: 0,
                fast_regen_mana: 5,
                canbind: 2,
                ..Default::default()
            }],
            hooks: None,
        }
    }

    #[test]
    fn load_zone_cfg_fills_newzone_like_the_cpp() {
        let (s, r) = (store(), Rules::default());
        let mut z = Zone::new(&s, &r, 2, 0, 0, "QEYNOS2", 0, 1000);
        assert_eq!(z.short_name, "qeynos2");
        assert_eq!(z.long_name, "North Qeynos");
        assert!(z.load_zone_cfg(&s, &r, "qeynos2", 0));
        let n = z.newzone_data;
        assert_eq!(n.fog_red, [10, 12, 13, 14]);
        assert_eq!({ n.rain_chance }[0], 44); // 300 narrowed to uint8
        assert_eq!(({ n.fast_regen_hp }, { n.fast_regen_mana }), (180, 5));
        assert_eq!(
            ({ n.safe_x }, { n.safe_heading }, { n.zone_id }),
            (1.0, 4.0, 2)
        );
        assert_eq!(pod::cstr(&n.zone_short_name), b"qeynos2");
        assert_eq!(pod::cstr(&n.zone_long_name), b"North Qeynos");
        assert_eq!(pod::cstr(&n.zone_short_name2), b"qeynos2");
        assert!(z.can_bind && z.is_city);
        assert!(!z.load_zone_cfg(&s, &r, "nowhere", 0));
        let mut z = Zone::new(&s, &r, 9, 0, 0, "nowhere", 1, 1000);
        assert_eq!(z.long_name, "Long zone missing");
        assert!(z.pvpzone);
        assert!(!z.has_weather());
        z.weather_timer.start(1);
        assert!(!z.change_weather(&r, 0, 0, 1));
        assert!(!z.weather_timer.enabled());
    }

    #[test]
    fn new_zone_and_zone_points_packets() {
        let (s, r) = (store(), Rules::default());
        let mut z = Zone::new(&s, &r, 2, 5, 0, "qeynos2", 0, 1000);
        assert!(z.load_zone_cfg(&s, &r, "qeynos2", 0));
        let nz = z.new_zone_packet(b"Testchar");
        assert_eq!(nz.len(), 740); // sizeof(NewZone_Struct)
        assert_eq!(&nz[..9], b"Testchar\0");
        assert_eq!(&nz[64..72], b"qeynos2\0");
        z.zone_point_list = vec![
            ZonePoint {
                number: 1,
                target_x: 1.5,
                target_zone_id: 2,
                client_version_mask: 0xFFFF_FFFF,
                ..Default::default()
            },
            ZonePoint {
                number: 2,
                target_zone_id: 9,
                target_zone_instance: 3,
                client_version_mask: 0x20,
                ..Default::default()
            },
            ZonePoint {
                number: 3,
                target_y: -2.0,
                target_zone_id: 9,
                client_version_mask: 0x40,
                ..Default::default()
            },
        ];
        // RoF2 = bitRoF2 0x40: points 1 and 3; size 4 + (2 + 1) * 24
        let p = z.zone_points_packet(0x40);
        assert_eq!(p.len(), 4 + 3 * 24);
        assert_eq!(&p[..4], &2u32.to_le_bytes());
        // entry: iterator, y, x, z, heading, zoneid, zoneinstance (same zone, instance 0 -> ours: 5)
        assert_eq!(&p[4..8], &1u32.to_le_bytes());
        assert_eq!(&p[12..16], &1.5f32.to_le_bytes());
        assert_eq!(&p[24..28], &[2, 0, 5, 0]);
        assert_eq!(&p[28..32], &3u32.to_le_bytes());
        assert_eq!(&p[32..36], &(-2.0f32).to_le_bytes());
        assert_eq!(&p[48..52], &[9, 0, 0, 0]);
        assert_eq!(&p[52..], &[0u8; 24]);
    }

    #[test]
    fn auth_list_add_get_remove_and_sweep() {
        let (s, r) = (store(), Rules::default());
        let mut z = Zone::new(&s, &r, 2, 0, 0, "qeynos2", 0, 1000);
        let mut a: ServerZoneIncomingClient_Struct = pod::zeroed();
        a.lsid = 7;
        a.charid = 42;
        pod::strn0cpy(&mut a.charname, b"Bob");
        z.add_auth(&a);
        assert_eq!(z.get_auth(b"bob").map(|a| a.charid), Some(42));
        assert!(z.client_auth_list[0].stale);
        z.remove_auth_lsid(7);
        assert!(z.get_auth(b"bob").is_none());
        assert_eq!(parse_loglevel("7"), [7, 0, 0, 0]);
        assert_eq!(parse_loglevel("1234"), [1, 2, 3, 4]);
    }

    #[test]
    fn weather_rain_then_break() {
        let (s, r) = (store(), Rules::default());
        let mut z = Zone::new(&s, &r, 2, 0, 0, "qeynos2", 0, 1000);
        assert!(z.load_zone_cfg(&s, &r, "qeynos2", 0));
        assert!(z.has_weather());
        // rain chance 44 >= roll 10: rain for 1 minute (duration 0 -> 1)
        assert!(z.change_weather(&r, 0, 10, 5));
        assert_eq!((z.zone_weather, z.weather_intensity), (WEATHER_RAINING, 5));
        assert_eq!(z.weather_packet(), vec![0, 0, 0, 0, 5, 0, 0, 0]);
        assert_eq!(z.weather_timer.duration(), 60000);
        z.after_weather_send();
        assert!(z.change_weather(&r, 0, 99, 5));
        assert_eq!(z.weather_intensity, 0);
        z.after_weather_send();
        assert_eq!(z.zone_weather, WEATHER_NONE);
    }
}
