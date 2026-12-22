//! Zone scripts (`LuaParser::EventZone` / `ZoneHasQuestSub`): `zone.lua` of the zone
//! (`<zone>/v<ver>/zone`, `<zone>/zone_v<ver>`, `<zone>/zone`, `global/zone`) and
//! `global/global_zone.lua`. `e.self` is the zone object; each event adds its own fields.

use std::path::PathBuf;

use mlua::{Function, Lua, Table};

use crate::host::{EntKind, EntRef, ItemInfo};
use crate::{Event, Inner, Running, api, first_existing};

/// What a zone event passes besides its data string: the entities and the item of the event.
#[derive(Clone, Debug, Default)]
pub struct ZoneArgs {
    /// `e.other`: the client (or NPC) the event is about
    pub other: Option<EntRef>,
    /// `e.corpse`
    pub corpse: Option<EntRef>,
    /// `e.killed` (the NPC of a death)
    pub killed: Option<EntRef>,
    /// `e.item`
    pub item: Option<ItemInfo>,
    /// `e.door`: a door id
    pub door: Option<u32>,
}

fn n(f: &[i64], i: usize) -> i64 {
    f.get(i).copied().unwrap_or(0)
}

impl Inner {
    fn find_zone_script(&self) -> Option<PathBuf> {
        let zone = self.host.zone_short_name();
        let ver = self.host.instance_version();
        for dir in self.dirs() {
            let c = [
                format!("{dir}/{zone}/v{ver}/zone"),
                format!("{dir}/{zone}/zone_v{ver}"),
                format!("{dir}/{zone}/zone"),
                format!("{dir}/global/zone"),
            ];
            if let Some(p) = first_existing(&c) {
                return Some(p);
            }
        }
        None
    }

    fn ensure_zone_script(&self, global: bool) -> bool {
        // `GetQIByZoneQuest`: nothing is found, and nothing remembered, until the zone is loaded
        if !global && !self.host.zone_loaded() {
            return false;
        }
        let cached = {
            let st = self.st.borrow();
            if global {
                st.global_zone
            } else {
                st.zone_script
            }
        };
        if let Some(v) = cached {
            return v;
        }
        let file = if global {
            self.find_global("global_zone")
        } else {
            self.find_zone_script()
        };
        {
            let mut st = self.st.borrow_mut();
            let slot = if global {
                &mut st.global_zone
            } else {
                &mut st.zone_script
            };
            *slot = Some(file.is_some());
        }
        if let Some(f) = &file {
            self.load_script(f, if global { "global_zone" } else { "zone" });
        }
        file.is_some()
    }

    pub(crate) fn zone_has_sub(&self, event: Event) -> bool {
        let name = event.lua_name();
        (self.ensure_zone_script(false) && self.has_function(name, "zone"))
            || (self.ensure_zone_script(true) && self.has_function(name, "global_zone"))
    }

    /// `QuestParserCollection::EventZone`: the zone's script, the global one, then the handlers
    /// encounters registered for `zone`; the first non-zero result wins.
    pub(crate) fn event_zone(
        &self,
        event: Event,
        data: &str,
        extra_data: u32,
        a: &ZoneArgs,
    ) -> i32 {
        let mut results = vec![];
        for (global, package) in [(false, "zone"), (true, "global_zone")] {
            if self.ensure_zone_script(global)
                && let Some(f) = self.package_function(event.lua_name(), package)
            {
                results.push(self.run_zone(package, event, f, data, extra_data, a));
            }
        }
        for r in self.registered_for("zone", event) {
            results.push(self.run_zone("zone", event, r.func, data, extra_data, a));
        }
        results.into_iter().find(|r| *r != 0).unwrap_or(0)
    }

    fn run_zone(
        &self,
        script: &str,
        event: Event,
        func: Function,
        data: &str,
        extra_data: u32,
        a: &ZoneArgs,
    ) -> i32 {
        let running = Running {
            owner: None,
            initiator: None,
            encounter: String::new(),
            ..Default::default()
        };
        self.run((script, event), func, running, |lua, t| {
            t.set(
                "self",
                lua.create_userdata(crate::data_api::Zone::new(self.host.clone()))?,
            )?;
            self.fill_zone_args(lua, t, event, data, extra_data, a)
        })
    }

    fn fill_zone_args(
        &self,
        lua: &Lua,
        t: &Table,
        event: Event,
        data: &str,
        _extra_data: u32,
        a: &ZoneArgs,
    ) -> mlua::Result<()> {
        let f: Vec<i64> = data
            .split_whitespace()
            .map(|s| s.parse().unwrap_or(0))
            .collect();
        let ent = |r: Option<EntRef>| {
            self.ent(
                lua,
                r.unwrap_or(EntRef {
                    id: 0,
                    kind: EntKind::Null,
                }),
            )
        };
        match event {
            Event::ClickDoor => {
                t.set(
                    "door",
                    lua.create_userdata(crate::data_api::Door::new(
                        self.host.clone(),
                        a.door.unwrap_or(0),
                    ))?,
                )?;
                t.set("other", ent(a.other)?)?;
            }
            Event::EnterZone | Event::SpawnZone | Event::DespawnZone => {
                t.set("other", ent(a.other)?)?
            }
            Event::DeathZone => {
                t.set("other", ent(a.other)?)?;
                t.set("killer_id", n(&f, 0))?;
                t.set("damage", n(&f, 1))?;
                let sid = n(&f, 2) as u32;
                t.set(
                    "spell",
                    lua.create_userdata(crate::bindings::Spell {
                        id: sid,
                        valid: self.host.is_valid_spell(sid),
                    })?,
                )?;
                t.set("skill_id", n(&f, 3))?;
                t.set("killed_entity_id", n(&f, 4))?;
                t.set("combat_start_time", n(&f, 5))?;
                t.set("combat_end_time", n(&f, 6))?;
                t.set("damage_received", n(&f, 7))?;
                t.set("healing_received", n(&f, 8))?;
                if a.corpse.is_some() {
                    t.set("corpse", ent(a.corpse)?)?;
                }
                if a.killed.is_some() {
                    t.set("killed", ent(a.killed)?)?;
                }
            }
            Event::LootZone => {
                t.set("other", ent(a.other)?)?;
                if let Some(it) = a.item.clone() {
                    t.set("item", lua.create_userdata(api::ItemInst::new(it))?)?;
                }
                t.set("corpse", ent(a.corpse)?)?;
            }
            Event::PlayerPickup => {
                if let Some(it) = a.item.clone() {
                    t.set("item", lua.create_userdata(api::ItemInst::new(it))?)?;
                }
                t.set("other", ent(a.other)?)?;
            }
            Event::PopupResponse => {
                t.set("popup_id", data.trim().parse::<i64>().unwrap_or(0))?;
                t.set("other", ent(a.other)?)?;
            }
            Event::Signal => t.set("signal", data.trim().parse::<i64>().unwrap_or(0))?,
            Event::Timer | Event::TimerStop => t.set("timer", data)?,
            // handle_zone_timer_pause_resume_start: "name duration"
            Event::TimerStart | Event::TimerPause | Event::TimerResume => {
                let mut parts = data.split_whitespace();
                t.set("timer", parts.next().unwrap_or(""))?;
                t.set(
                    "duration",
                    parts
                        .next()
                        .and_then(|s| s.parse::<u32>().ok())
                        .unwrap_or(0),
                )?;
            }
            Event::Payload => crate::set_payload_args(t, data)?,
            _ => {}
        }
        Ok(())
    }
}
