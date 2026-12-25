//! Factions: what a client or NPC thinks of an NPC (`Client::GetFactionLevel`,
//! `GetReverseFactionCon`, `NPC::CheckNPCFactionAlly`), faction hits on a kill
//! (`HateList::DoFactionHits`, `Client::SetFactionLevel`, `RewardFaction`, `UpdatePersonalFaction`,
//! `SendFactionMessage`) and `Client::Handle_OP_Consider`. Ported from upstream EQEmu 1d9cb5c
//! (zone/client.cpp, zone/npc.cpp, zone/hate_list.cpp, zone/client_packet.cpp, zone/zonedb.cpp).
//!
//! Upstream 1d9cb5c sends no `OP_FactionUpdate` for a faction hit: the client is told with a
//! string message (`FACTION_BETTER` ...), as here.

use eq_formulas::faction::{FactionMods, FactionTarget, value};
use eq_formulas::mob::Mob;
use eq_rof2::ops::OP_Consider;
use eq_rof2::structs::emu::Consider_Struct;

use crate::Server;
use crate::client::Client;
use crate::combat::FormulaRandom;
use crate::combat_data::CombatData;
use crate::npc::Npc;
use crate::rules::Rules;
use eq_rof2::pod;

/// string ids (zone/string_ids.h)
pub const FACTION_WORST: u32 = 469;
pub const FACTION_WORSE: u32 = 470;
pub const FACTION_BEST: u32 = 471;
pub const FACTION_BETTER: u32 = 472;
/// `Chat::Yellow`
const YELLOW: u32 = 15;
/// `Class::LDoNTreasure`
const LDON_TREASURE: u8 = 62;

/// `Mob::GetFactionRace`: a player race, tree or minor illusion keeps its (illusion) race, anything
/// else its base race.
pub(crate) fn faction_race(c: &Client) -> u32 {
    if crate::npc::is_player_race(c.race) || matches!(c.race, 142 | 143) {
        u32::from(c.race)
    } else {
        c.pp.race
    }
}

/// The client side of `GetFactionLevel` with only the fields it reads.
pub(crate) fn client_faction_mob(c: &Client, faction_id: i32, npc_on_hate_list: bool) -> Mob {
    let _ = npc_on_hate_list;
    Mob {
        is_client: true,
        char_id: c.character_id,
        char_faction: c.combat.factions.get(&faction_id).copied().unwrap_or(0),
        // Mob::GetFactionBonus: the alliance mod for the current alliance faction
        faction_bonus: if c.combat.alliance.0 == faction_id {
            c.combat.alliance.1
        } else {
            0
        },
        item_faction_bonus: crate::bonuses::item_faction_bonus(c, faction_id),
        gm: c.pp.gm,
        feigned: c.combat.feigned,
        invisible_undead: c.mob.invisible_undead != 0,
        deity: c.deity,
        faction_race: faction_race(c),
        ..Mob::default()
    }
}

/// `Client::GetFactionLevel(char_id, 0, race, class, deity, faction_id, npc)`. `owner_char` is the
/// character id of a client owning `npc` (a pet con amiably to its owner, indifferent to the
/// rest).
#[allow(clippy::too_many_arguments)]
pub(crate) fn client_faction_con(
    c: &Client,
    npc: &Npc,
    faction_id: i32,
    data: &CombatData,
    rules: &Rules,
    can_combat: bool,
    owner: Option<u32>,
    race: u32,
) -> i32 {
    let (me, target) = faction_sides(c, faction_id, Some(npc));
    let me = Mob {
        faction_race: race,
        ..me
    };
    let owner_mob = owner.map(|char_id| Mob {
        is_client: true,
        char_id,
        ..Mob::default()
    });
    rules.f().faction_level(
        &me,
        &rules.formula,
        c.character_id,
        race,
        u32::from(c.class_),
        c.deity,
        faction_id,
        data.factions.get(&faction_id),
        target.as_ref().map(|npc| FactionTarget {
            npc,
            owner: owner_mob.as_ref(),
        }),
        can_combat,
    )
}

/// The `this` and `tnpc` of `Client::GetFactionLevel`, with what it asks the two of them.
fn faction_sides(c: &Client, faction_id: i32, npc: Option<&Npc>) -> (Mob, Option<Mob>) {
    let me = Mob {
        // IsInvisible(tnpc): nothing hides from no NPC
        invisible: npc.is_some_and(|n| crate::spell_invis::client_invisible_to(c, n)),
        ..client_faction_mob(c, faction_id, false)
    };
    let target = npc.map(|n| Mob {
        is_npc: true,
        ai_controlled: true,
        merchant_type: n.npc_type.merchanttype,
        check_aggro: n.combat.hate.contains(c.id),
        see_invis_undead: n.mob.see_invis_undead != 0,
        ..Mob::default()
    });
    (me, target)
}

/// `Client::GetReverseFactionCon(npc)`: what the NPC thinks of the client, for an NPC whose
/// primary faction is `npc_faction`.
pub(crate) fn client_reverse_faction_con(
    c: &Client,
    npc: &Npc,
    npc_faction: i32,
    data: &CombatData,
    rules: &Rules,
    can_combat: bool,
) -> i32 {
    if npc_faction < 0 {
        let me = Mob::default();
        let other = Mob {
            is_npc: true,
            ai_controlled: true,
            primary_faction: npc_faction,
            ..Mob::default()
        };
        return rules.f().special_faction_con(&me, Some(&other));
    }
    if npc_faction == 0 {
        return value::INDIFFERENTLY;
    }
    client_faction_con(
        c,
        npc,
        npc_faction,
        data,
        rules,
        can_combat,
        None,
        faction_race(c),
    )
}
/// `NPC::CheckNPCFactionAlly(other_faction)`: what this NPC (faction list `entries`, primary
/// faction `own_primary`) thinks of `other_faction`.
pub(crate) fn check_npc_faction_ally(
    entries: &[eq_db_repos::tables::npc_faction_entries::NpcFactionEntries],
    own_primary: i32,
    other_faction: i32,
) -> i32 {
    for e in entries {
        if e.faction_id as i32 == other_faction {
            return match e.npc_value.signum() {
                1 => value::ALLY,
                -1 => value::SCOWLS,
                _ => value::INDIFFERENTLY,
            };
        }
    }
    // no entry: two NPCs on the same faction ally to each other
    if own_primary == other_faction {
        value::ALLY
    } else {
        value::INDIFFERENTLY
    }
}

/// The `Mob::SendFactionMessage` text decision: the string id, or `None` for no message.
pub(crate) fn faction_message(
    value: i32,
    before: i32,
    after: i32,
    temp: u8,
    min: i32,
    max: i32,
    live_message: bool,
) -> Option<u32> {
    // after a drop from max, a rise from min or a repair, the message follows the new value
    let faction_value = if before < min || before > max {
        after
    } else {
        before
    };
    if value == 0 || temp == 1 || temp == 2 {
        None
    } else if faction_value >= max {
        Some(FACTION_BEST)
    } else if faction_value <= min {
        Some(FACTION_WORST)
    } else if live_message {
        Some(0)
    } else if value > 0 {
        Some(FACTION_BETTER)
    } else {
        Some(FACTION_WORSE)
    }
}

/// The personal faction range `SetFactionLevel` allows: `(min(0, min - base), max(0, max - base))`.
pub(crate) fn personal_range(fm: &FactionMods) -> (i32, i32) {
    (
        0.min(i32::from(fm.min) - fm.base),
        0.max(i32::from(fm.max) - fm.base),
    )
}

/// `RewardFaction`'s associated hits: `max(1, |mod * amount|)` with the sign of `mod * amount`.
pub(crate) fn association_value(modifier: f32, amount: i32) -> i32 {
    let temporary = modifier * amount as f32;
    let sign = if temporary < 0.0 { -1 } else { 1 };
    (temporary.abs() as i32).max(1) * sign
}

impl Server {
    /// `Client::GetFactionLevel` of client `id` toward NPC `npc`, with the race the C++ caller passes:
    /// `GetFactionRace()` for /con, `GetRace()` for a merchant.
    pub(crate) fn client_faction_toward(&self, id: u16, npc: u16, race: u32) -> i32 {
        let (Some(c), Some(n)) = (self.entity.clients.get(&id), self.entity.npcs.get(&npc)) else {
            return value::INDIFFERENTLY;
        };
        // pFaction < 0 is GetSpecialFactionCon(tnpc); 0 is indifferent
        let pf = self.primary_faction_of(npc);
        if pf < 0 {
            return self
                .rules
                .f()
                .special_faction_con(&self.special_con_mob(id), Some(&self.special_con_mob(npc)));
        }
        if pf == 0 {
            return value::INDIFFERENTLY;
        }
        let owner = n
            .pet
            .as_ref()
            .and_then(|p| self.entity.clients.get(&p.owner))
            .map(|o| o.character_id);
        let can_combat = self.zone.as_ref().is_some_and(|z| z.can_combat);
        client_faction_con(
            c,
            n,
            pf,
            &self.combat_data,
            &self.rules,
            can_combat,
            owner,
            race,
        )
    }

    /// `Mob::GetPrimaryFaction` of an NPC (clients: 0).
    pub(crate) fn primary_faction_of(&self, id: u16) -> i32 {
        self.entity.npcs.get(&id).map_or(0, |n| {
            self.combat_data.primary_faction(n.npc_type.combat.faction)
        })
    }

    /// (Mob::GetOwnerOrSelf)
    /// `GetOwnerOrSelf`: the owner of its owner id (a pet's, a bot's, a merc's, the charmer of a charmed client), else the mob itself.
    /// A swarm pet has no owner id (aa.cpp never calls `SetOwnerID`), so it is its own.
    pub(crate) fn owner_or_self(&self, id: u16) -> u16 {
        if self.entity.npcs.get(&id).is_some_and(|n| n.is_swarm_pet()) {
            return id;
        }
        self.mob_owner_of(id).unwrap_or(id)
    }

    fn special_con_mob(&self, id: u16) -> Mob {
        Mob {
            is_npc: self.entity.npcs.contains_key(&id),
            ai_controlled: self.entity.npcs.contains_key(&id),
            primary_faction: self.primary_faction_of(id),
            ..Mob::default()
        }
    }

    /// Lua `Client:GetFactionLevel(char_id, npc_id, race, class, deity, faction, npc)`: the race,
    /// class, deity and character id are the script's, not the client's (as in C++); `npc` may be
    /// nil. Unknown client: indifferent.
    /// `Client::GetModCharacterFactionLevel`: with the alliance spell bonus and the item faction bonuses
    /// (`client_faction_mob`)
    pub(crate) fn lua_mod_faction_level(&self, client: u16, faction: i32) -> i32 {
        let Some(c) = self.entity.clients.get(&client) else {
            return 0;
        };
        let me = Mob {
            class: c.class_,
            ..client_faction_mob(c, faction, false)
        };
        self.rules
            .f()
            .mod_character_faction_level(&me, self.combat_data.factions.get(&faction))
    }

    pub(crate) fn lua_faction_level(&self, client: u16, a: eq_quest_lua::FactionArgs) -> i32 {
        let Some(c) = self.entity.clients.get(&client) else {
            return value::INDIFFERENTLY;
        };
        let can_combat = self.zone.as_ref().is_some_and(|z| z.can_combat);
        let npc = a
            .npc
            .and_then(|id| self.entity.npcs.get(&(id as u16)).map(|n| (id as u16, n)));
        let (me, mut target) = faction_sides(c, a.faction, npc.map(|(_, n)| &**n));
        if let (Some(t), Some((id, _))) = (target.as_mut(), npc) {
            t.primary_faction = self.primary_faction_of(id);
        }
        let owner = npc
            .and_then(|(_, n)| n.pet.as_ref())
            .and_then(|p| self.entity.clients.get(&p.owner))
            .map(|o| Mob {
                is_client: true,
                char_id: o.character_id,
                ..Mob::default()
            });
        self.rules.f().faction_level(
            &me,
            &self.rules.formula,
            a.char_id,
            a.race,
            a.class,
            a.deity,
            a.faction,
            self.combat_data.factions.get(&a.faction),
            target.as_ref().map(|t| FactionTarget {
                npc: t,
                owner: owner.as_ref(),
            }),
            can_combat,
        )
    }

    /// NPC::GetReverseFactionCon is the branch where `of` is an NPC
    /// `of.GetReverseFactionCon(looker)`: what `looker` (the one doing the looking, an NPC)
    /// thinks of `of` (a client or an NPC).
    pub(crate) fn reverse_faction_con(&self, of: u16, looker: u16) -> i32 {
        // Bot::GetReverseFactionCon: a bot (`of`) thinks of another bot as an ally, before the NPC rules
        let is_bot = |id: u16| self.entity.npcs.get(&id).is_some_and(|n| n.bot.is_some());
        if is_bot(of) && is_bot(looker) {
            return value::ALLY;
        }
        let looker = self.owner_or_self(looker);
        let looker_faction = self.primary_faction_of(looker);
        let can_combat = self.zone.as_ref().is_some_and(|z| z.can_combat);
        if let Some(c) = self.entity.clients.get(&of) {
            if looker_faction < 0 {
                return self.rules.f().special_faction_con(
                    &self.special_con_mob(of),
                    Some(&self.special_con_mob(looker)),
                );
            }
            if looker_faction == 0 {
                return value::INDIFFERENTLY;
            }
            let Some(n) = self.entity.npcs.get(&looker) else {
                return value::INDIFFERENTLY;
            };
            let owner = n
                .pet
                .as_ref()
                .and_then(|p| self.entity.clients.get(&p.owner))
                .map(|o| o.character_id);
            return client_faction_con(
                c,
                n,
                looker_faction,
                &self.combat_data,
                &self.rules,
                can_combat,
                owner,
                faction_race(c),
            );
        }
        let Some(n) = self.entity.npcs.get(&of) else {
            return value::INDIFFERENTLY;
        };
        let me = self.owner_or_self(of);
        if looker_faction < 0 {
            return self.rules.f().special_faction_con(
                &self.special_con_mob(me),
                Some(&self.special_con_mob(looker)),
            );
        }
        if looker_faction == 0 {
            return value::INDIFFERENTLY;
        }
        // a pet uses its owner's faction: `GetOwner()`, which finds a swarm pet's swarm owner too (npc.cpp:3089-3091)
        if let Some(own) = self.mob_owner_of(of) {
            return self.reverse_faction_con(own, looker);
        }
        let own = self.primary_faction_of(of);
        let Some(l) = self.entity.npcs.get(&looker) else {
            return value::INDIFFERENTLY;
        };
        if own == 0 {
            return value::INDIFFERENTLY;
        }
        let _ = n;
        let entries = self
            .combat_data
            .npc_faction_entries
            .get(&l.npc_type.combat.faction)
            .map_or(&[][..], |v| v.as_slice());
        check_npc_faction_ally(entries, looker_faction, own)
    }

    /// `Client::SetFactionLevel2`: a faction hit of `amount` on `faction_id`.
    pub(crate) async fn set_faction_level2(
        &mut self,
        id: u16,
        faction_id: i32,
        amount: i32,
        temp: u8,
    ) {
        if faction_id <= 0 || amount == 0 {
            return;
        }
        self.faction_hit(id, faction_id, amount, temp).await;
    }

    /// The common tail of `SetFactionLevel` and `SetFactionLevel2` for one faction.
    async fn faction_hit(&mut self, id: u16, faction_id: i32, amount: i32, temp: u8) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let class = u32::from(c.class_);
        let race = faction_race(c);
        let fm = self
            .rules
            .f()
            .faction_data(
                self.combat_data.factions.get(&faction_id),
                class,
                race,
                c.deity,
            )
            .unwrap_or_default();
        let (min, max) = personal_range(&fm);
        let before = c.combat.factions.get(&faction_id).copied().unwrap_or(0);
        let mut m = Mob {
            gm: c.pp.gm,
            ..Mob::default()
        };
        m.itembonuses.heroic_cha = crate::bonuses::ItemBonuses::calc(c, &self.rules)
            .to_stat_bonuses()
            .heroic_cha;
        let char_id = c.character_id;
        // LuaMod::UpdatePersonalFaction: a Lua mod may set the change (ignore_default + return_value)
        let amount = match self.mod_hook("UpdatePersonalFaction", &[id], |s| {
            use eq_quest_lua::ModVal::Num;
            vec![
                ("self", s.mod_mob(id)),
                ("npc_value", Num(f64::from(amount))),
                ("faction_id", Num(f64::from(faction_id))),
                ("current_value", Num(f64::from(before))),
                ("temp", Num(f64::from(temp))),
                ("this_faction_min", Num(f64::from(min))),
                ("this_faction_max", Num(f64::from(max))),
            ]
        }) {
            Some(o) if o.ignore_default => o.num().unwrap_or(0.0) as i32,
            _ => amount,
        };
        let Some(z) = self.zone.as_mut() else { return };
        let (after, write) = self.rules.f().update_personal_faction(
            &m,
            amount,
            before,
            min,
            max,
            &mut FormulaRandom(z.spawns.random.as_mut()),
        );
        if write {
            // ZoneDatabase::SetCharacterFactionLevel (temp 2 and 3 are stored as 0 and 1)
            let stored = match temp {
                2 => 0,
                3 => 1,
                t => t,
            };
            let table = self.db.t("faction_values");
            let sql = format!(
                "INSERT INTO `{table}` (`char_id`, `faction_id`, `current_value`, `temp`) VALUES ({char_id}, {faction_id}, {after}, {stored}) ON DUPLICATE KEY UPDATE `current_value`={after},`temp`={stored}"
            );
            // written behind the character's earlier saves: a kill hits several factions for a whole group, and
            // each row is a commit. The zone-in load waits for the queue.
            self.queue_sql(char_id, sql).await;
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.combat.factions.insert(faction_id, after);
            }
        }
        self.send_faction_message(id, amount, faction_id, before, after, temp, min, max);
    }

    /// `Client::SendFactionMessage`
    #[allow(clippy::too_many_arguments)]
    fn send_faction_message(
        &mut self,
        id: u16,
        amount: i32,
        faction_id: i32,
        before: i32,
        after: i32,
        temp: u8,
        min: i32,
        max: i32,
    ) {
        let name = self
            .combat_data
            .faction_names
            .get(&faction_id)
            .cloned()
            .unwrap_or_else(|| format!("Faction{faction_id}"));
        let live = self.rules.b("Client:UseLiveFactionMessage");
        let Some(msg) = faction_message(amount, before, after, temp, min, max, live) else {
            return;
        };
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        if msg == 0 {
            c.message(
                YELLOW,
                &format!("Your faction standing with {name} has been adjusted by {amount}."),
            );
        } else {
            c.message_string_args(YELLOW, msg, &[name.as_bytes()]);
        }
    }

    /// `Client::SetFactionLevel(char_id, npc_faction_id, class, race, deity, is_quest)`.
    pub(crate) async fn set_faction_level(&mut self, id: u16, npc_faction_id: i32, is_quest: bool) {
        let Some(entries) = self.combat_data.npc_faction_entries.get(&npc_faction_id) else {
            return;
        };
        for e in entries.clone() {
            if e.faction_id == 0 || e.value == 0 {
                continue;
            }
            let mut value = e.value;
            if is_quest {
                value = if value > 0 { -value.abs() } else { value.abs() };
            }
            self.faction_hit(id, e.faction_id as i32, value, e.temp as u8)
                .await;
        }
    }

    /// `Client::RewardFaction`: the hit, then the faction association's hits on related factions.
    pub(crate) async fn reward_faction(&mut self, id: u16, faction_id: i32, amount: i32) {
        self.set_faction_level2(id, faction_id, amount, 0).await;
        let Some(f) = self.combat_data.faction_associations.get(&faction_id) else {
            return;
        };
        let slots = [
            (f.id_1, f.mod_1),
            (f.id_2, f.mod_2),
            (f.id_3, f.mod_3),
            (f.id_4, f.mod_4),
            (f.id_5, f.mod_5),
            (f.id_6, f.mod_6),
            (f.id_7, f.mod_7),
            (f.id_8, f.mod_8),
            (f.id_9, f.mod_9),
            (f.id_10, f.mod_10),
        ];
        for (faction, modifier) in slots {
            if faction > 0 {
                let v = association_value(modifier, amount);
                self.set_faction_level2(id, faction, v, 0).await;
            }
        }
    }

    /// `HateList::DoFactionHits` for a dying NPC: every client on its hate list gets the NPC's
    /// faction hits (`faction_id` with `faction_amount` when both are set, else the npc_faction
    /// list). `NPC:EnableMeritBasedFaction` moves the hits to the kill credit instead.
    pub(crate) async fn do_faction_hits(&mut self, n: &Npc) {
        let npc_faction_id = n.npc_type.combat.faction;
        let faction_id = self.combat_data.primary_faction(npc_faction_id);
        let amount = n.npc_type.combat.faction_amount;
        if npc_faction_id <= 0 && faction_id <= 0 && amount == 0 {
            return;
        }
        let clients: Vec<u16> = n
            .combat
            .hate
            .ids()
            .filter(|id| self.entity.clients.contains_key(id))
            .collect();
        for id in clients {
            if faction_id != 0 && amount != 0 {
                self.reward_faction(id, faction_id, amount).await;
            } else {
                self.set_faction_level(id, npc_faction_id, false).await;
            }
        }
    }

    /// `Client::Handle_OP_Consider`
    pub(crate) fn handle_consider(&mut self, id: u16, d: &[u8]) {
        let Some(req) = pod::read::<Consider_Struct>(d)
            .ok()
            .filter(|_| d.len() == 28)
        else {
            crate::log!(
                Debug,
                "Size mismatch in Consider expected [{}] got [{}]",
                core::mem::size_of::<Consider_Struct>(),
                d.len()
            );
            return;
        };
        let target = req.targetid as u16;
        // EVENT_CONSIDER: a script that returns 1 ends the consider
        let kind = if self.entity.clients.contains_key(&target) {
            Some(eq_quest_lua::EntRef::client(u32::from(target)))
        } else if self.entity.npcs.contains_key(&target) {
            Some(eq_quest_lua::EntRef::npc(u32::from(target)))
        } else {
            None
        };
        if let Some(t) = kind
            && self.quest_event_player_ex(
                crate::quest::Event::Consider,
                id,
                &target.to_string(),
                0,
                None,
                Some(t),
            ) == 1
        {
            return;
        }
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let (target_level, npc) = if let Some(t) = self.entity.clients.get(&target) {
            (t.level, None)
        } else if let Some(n) = self.entity.npcs.get(&target) {
            // `t->IsNPC()` is false for a bot: faction 1, no feign or hate list override (client_packet.cpp:5139)
            (n.level, n.bot.is_none().then_some(n))
        } else {
            return;
        };
        if let Some(n) = npc
            && n.class_ == LDON_TREASURE
        {
            let name = String::from_utf8_lossy(&crate::chat::clean_mob_name(&n.name)).into_owned();
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.message(YELLOW, &name);
            }
            return;
        }
        let mut out: Consider_Struct = pod::zeroed();
        out.playerid = u32::from(id);
        out.targetid = req.targetid;
        let mut faction = 1;
        if npc.is_some() {
            faction = self.client_faction_toward(id, target, faction_race(c));
        }
        out.level = self
            .rules
            .f()
            .level_con(&self.rules.formula, c.level, target_level);
        if faction != value::SCOWLS
            && let Some(n) = npc
            && n.combat.hate.contains(id)
        {
            faction = value::THREATENINGLY;
        }
        out.faction = match faction {
            value::APPREHENSIVELY => value::SCOWLS,
            value::DUBIOUSLY => value::THREATENINGLY,
            value::SCOWLS => value::APPREHENSIVELY,
            value::THREATENINGLY => value::DUBIOUSLY,
            f => f,
        } as u32;
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.queue(OP_Consider, pod::to_vec(&out));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eq_db_repos::tables::npc_faction_entries::NpcFactionEntries;

    fn entry(faction_id: u32, npc_value: i8) -> NpcFactionEntries {
        NpcFactionEntries {
            faction_id,
            npc_value,
            ..Default::default()
        }
    }

    /// bot.cpp:5637 `Bot::GetReverseFactionCon`: a bot looking at another bot sees an ally.
    #[tokio::test]
    async fn a_bot_sees_another_bot_as_an_ally() {
        use crate::bot::spawn::bot_from_data;
        use eq_db_repos::tables::bot_data::BotData;
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let row = |bot_id: u32| BotData {
            bot_id,
            owner_id: 42,
            name: format!("Bot{bot_id}"),
            race: 1,
            class_: 1,
            level: 20,
            hp: 500,
            ..Default::default()
        };
        let a = s.add_bot(bot_from_data(&row(1), None));
        let b = s.add_bot(bot_from_data(&row(2), None));
        assert_eq!(s.reverse_faction_con(a, b), value::ALLY);
    }

    #[test]
    fn npc_faction_ally_follows_the_faction_list() {
        let list = [entry(10, 1), entry(11, -1), entry(12, 0)];
        assert_eq!(check_npc_faction_ally(&list, 5, 10), value::ALLY);
        assert_eq!(check_npc_faction_ally(&list, 5, 11), value::SCOWLS);
        assert_eq!(check_npc_faction_ally(&list, 5, 12), value::INDIFFERENTLY);
        // no entry: the same primary faction allies, another is indifferent
        assert_eq!(check_npc_faction_ally(&list, 5, 5), value::ALLY);
        assert_eq!(check_npc_faction_ally(&list, 5, 6), value::INDIFFERENTLY);
        assert_eq!(check_npc_faction_ally(&[], 0, 0), value::ALLY);
    }

    #[test]
    fn faction_messages_follow_send_faction_message() {
        // a hit inside the range: better / worse
        assert_eq!(
            faction_message(10, 0, 10, 0, -100, 100, false),
            Some(FACTION_BETTER)
        );
        assert_eq!(
            faction_message(-10, 0, -10, 0, -100, 100, false),
            Some(FACTION_WORSE)
        );
        // at the cap before the hit: best / worst (even when the hit changed nothing)
        assert_eq!(
            faction_message(10, 100, 100, 0, -100, 100, false),
            Some(FACTION_BEST)
        );
        assert_eq!(
            faction_message(-10, -100, -100, 0, -100, 100, false),
            Some(FACTION_WORST)
        );
        // a repair (before is out of range) reports the new value
        assert_eq!(
            faction_message(10, -500, -100, 0, -100, 100, false),
            Some(FACTION_WORST)
        );
        // temporary hits and zero hits are silent
        assert_eq!(faction_message(10, 0, 10, 1, -100, 100, false), None);
        assert_eq!(faction_message(10, 0, 10, 2, -100, 100, false), None);
        assert_eq!(faction_message(0, 0, 0, 0, -100, 100, false), None);
        // the live message
        assert_eq!(faction_message(10, 0, 10, 0, -100, 100, true), Some(0));
    }

    #[test]
    fn personal_range_is_adjusted_by_the_base() {
        let fm = FactionMods {
            base: -500,
            min: -2000,
            max: 2000,
            ..Default::default()
        };
        assert_eq!(personal_range(&fm), (-1500, 2500));
        // a base below the personal min allows no losses; a base above the max no gains
        let low = FactionMods {
            base: -3000,
            min: -2000,
            max: 2000,
            ..Default::default()
        };
        assert_eq!(personal_range(&low), (0, 5000));
        let high = FactionMods {
            base: 3000,
            min: -2000,
            max: 2000,
            ..Default::default()
        };
        assert_eq!(personal_range(&high), (-5000, 0));
    }

    #[test]
    fn association_hits_keep_the_sign_and_never_round_to_zero() {
        assert_eq!(association_value(0.5, 10), 5);
        assert_eq!(association_value(0.5, -10), -5);
        assert_eq!(association_value(0.01, 10), 1);
        assert_eq!(association_value(-0.01, 10), -1);
        assert_eq!(association_value(0.0, 10), 1);
        assert_eq!(association_value(-1.0, 7), -7);
    }

    /// LuaMod::UpdatePersonalFaction: a Lua mod sees the hit (value, faction, current value, range) and with
    /// ignore_default sets it; a hit made 0 changes nothing and says nothing.
    #[tokio::test]
    async fn a_lua_mod_sets_a_personal_faction_hit() {
        use crate::client::{ClientState, ConnState};
        use eq_formulas::faction::Faction;
        crate::timer::set_for_test(10_000);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        let id = s.entity.add_client(c);
        let f = Faction {
            base: 0,
            min: -2000,
            max: 2000,
            mods: Default::default(),
        };
        std::sync::Arc::make_mut(&mut s.combat_data)
            .factions
            .insert(291, f);
        let dir = crate::quest::tests::mods_dir(
            "faction",
            "function UpdatePersonalFaction(e)
               e.self:Message(15, 'faction ' .. e.npc_value .. ' ' .. e.faction_id .. ' '
                 .. e.current_value .. ' ' .. e.this_faction_min .. ' ' .. e.this_faction_max)
               return { ignore_default = true, return_value = 0 }
             end",
        );
        crate::quest::tests::start_with_mods(&mut s, &dir);
        s.faction_hit(id, 291, 10, 0).await;
        s.quest_flush().await;
        let out = &s.entity.clients[&id].outbox;
        let text = b"faction 10 291 0 -2000 2000";
        assert!(
            out.iter()
                .any(|(_, b)| b.windows(text.len()).any(|w| w == text))
        );
        assert_eq!(out.len(), 1, "no faction message for a hit of 0");
    }

    #[tokio::test]
    async fn a_quest_faction_hit_reaches_the_client_and_the_database() {
        use crate::client::{ClientState, ConnState};
        use eq_formulas::faction::Faction;
        crate::itest::with_scratch(&[("faction_values", "")], |db| async move {
            crate::timer::set_for_test(10_000);
            let (mut s, _) =
                crate::itest::server(0, db.clone(), vec![crate::itest::test_zone_row()]);
            s.zone = Some(crate::zone::Zone::new(
                &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
            ));
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.race = 1;
            c.pp.race = 1;
            c.class_ = 1;
            c.character_id = 4242;
            let id = s.entity.add_client(c);
            std::sync::Arc::make_mut(&mut s.combat_data)
                .factions
                .insert(
                    291,
                    Faction {
                        base: 0,
                        min: -2000,
                        max: 2000,
                        mods: Default::default(),
                    },
                );
            // Client:Faction(291, 10, 0) from a quest script
            s.quest_do(eq_quest_lua::HostAction::Faction {
                client: u32::from(id),
                faction: 291,
                value: 10,
                temp: 0,
            })
            .await;
            assert_eq!(s.entity.clients[&id].combat.factions.get(&291), Some(&10));
            let rows = db
                .raw(&format!(
                    "SELECT current_value FROM {} WHERE char_id = 4242 AND faction_id = 291",
                    db.t("faction_values")
                ))
                .await;
            assert_eq!(rows.len(), 1);
            // a temporary value does not come along into the next zone (RemoveTempFactions)
            db.raw(&format!(
                "INSERT INTO {} (char_id, faction_id, current_value, temp) VALUES (4242, 292, 50, 1)",
                db.t("faction_values")
            ))
            .await;
            let at_zone_in = crate::combat_data::character_factions(&db, 4242).await;
            assert_eq!(at_zone_in.get(&291), Some(&10));
            assert_eq!(at_zone_in.get(&292), None);
        })
        .await;
    }

    /// A faction hit does not wait for its row: with the table locked it returns, and the row is there after the
    /// queue is flushed, also when the client has left.
    #[tokio::test]
    async fn a_slow_faction_save_does_not_hold_the_zone() {
        use mysql_async::prelude::Queryable;
        crate::itest::with_scratch(&[("faction_values", "")], |db| async move {
            let (mut s, _) =
                crate::itest::server(0, db.clone(), vec![crate::itest::test_zone_row()]);
            s.zone = Some(crate::zone::Zone::new(
                &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
            ));
            s.writer.set_sync(false);
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.character_id = 4243;
            let id = s.entity.add_client(c);
            std::sync::Arc::make_mut(&mut s.combat_data)
                .factions
                .insert(
                    291,
                    eq_formulas::faction::Faction {
                        base: 0,
                        min: -2000,
                        max: 2000,
                        mods: Default::default(),
                    },
                );
            let mut lock = db.conn().await.unwrap();
            lock.query_drop(format!("LOCK TABLES {} WRITE", db.t("faction_values")))
                .await
                .unwrap();
            tokio::time::timeout(
                std::time::Duration::from_secs(2),
                s.set_faction_level2(id, 291, 10, 0),
            )
            .await
            .expect("the loop does not wait for the write");
            assert_eq!(s.entity.clients[&id].combat.factions.get(&291), Some(&10));
            s.client_destroy(id).await;
            lock.query_drop("UNLOCK TABLES").await.unwrap();
            s.writer.flush(4243).await.unwrap();
            let rows = db
                .raw(&format!(
                    "SELECT current_value FROM {} WHERE char_id = 4243",
                    db.t("faction_values")
                ))
                .await;
            assert_eq!(rows[0][0].as_deref(), Some(b"10".as_slice()));
        })
        .await;
    }
}
