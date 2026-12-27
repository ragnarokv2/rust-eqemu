//! npc.cpp `NPC::GetNPCEmote` / `NPC::DoNPCEmote`, zone.cpp `Zone::LoadNPCEmotes` and
//! client.cpp `Client::CheckEmoteHail` - upstream 1d9cb5c.
//!
//! `npc_types.emoteid` points at rows of `npc_emotes` (emoteid, event_, type, text). The zone says one of the
//! rows of the event (picked at random when there are several) as a say, an emote, a shout or a proximity
//! message, after the `$m...` / `$...` tokens are replaced. Events: 0 leave combat, 1 enter combat, 2 on
//! death, 3 after death, 4 hailed, 5 killed PC, 6 killed NPC, 7 on spawn, 8 on despawn.
//!
//! Kept C++ quirks: the tokens are replaced one after the other, so `$mclassp`, `$classp`, `$racep` after
//! their shorter forms come out as "<Class>p" (the shorter token goes first); the KilledPC emote is never
//! said (`Client::Death` passes the dead client's own, always 0, emote id).

use crate::Server;
use crate::chat::clean_mob_name;
use crate::db::ok;
use crate::log;
use crate::names::{class_name, race_name};
use eq_db_repos::tables::npc_emotes::NpcEmotes;

/// `EmoteEventTypes`
pub const EMOTE_LEAVE_COMBAT: u8 = 0;
pub const EMOTE_ENTER_COMBAT: u8 = 1;
pub const EMOTE_ON_DEATH: u8 = 2;
pub const EMOTE_AFTER_DEATH: u8 = 3;
pub const EMOTE_HAILED: u8 = 4;
pub const EMOTE_KILLED_NPC: u8 = 6;
pub const EMOTE_ON_SPAWN: u8 = 7;
pub const EMOTE_ON_DESPAWN: u8 = 8;

/// `EmoteTypes`
const TYPE_SAY: u8 = 0;
const TYPE_EMOTE: u8 = 1;
const TYPE_SHOUT: u8 = 2;
const TYPE_PROXIMITY: u8 = 3;

/// `NPC_Emote_Struct` (the text is cut at 1023 bytes, `NPC_Emote_Struct::text[1024]`)
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NpcEmote {
    pub emoteid: u32,
    pub event: u8,
    pub typ: u8,
    pub text: String,
}

/// What `DoNPCEmote` reads of a mob (the speaker or the target).
#[derive(Clone, Debug)]
pub struct EmoteMob {
    pub id: u16,
    pub name: String,
    pub race: u16,
    pub base_race: u16,
    pub class_: u8,
    pub pos: [f32; 3],
}

/// `Mob::GetRacePlural` (on the base race)
pub fn race_plural(base_race: u16) -> &'static str {
    match base_race {
        1 => "Humans",
        2 => "Barbarians",
        3 => "Erudites",
        4 => "Wood Elves",
        5 => "High Elves",
        6 => "Dark Elves",
        7 => "Half Elves",
        8 => "Dwarves",
        9 => "Trolls",
        10 => "Ogres",
        11 => "Halflings",
        12 => "Gnomes",
        128 => "Iksar",
        130 => "Vah Shir",
        330 => "Frogloks",
        522 => "Drakkin",
        _ => "Races",
    }
}

/// `Mob::GetClassPlural` (`old_sk`: `World:UseOldShadowKnightClassExport`)
pub fn class_plural(class_: u8, old_sk: bool) -> String {
    match class_ {
        1 => "Warriors".into(),
        2 => "Clerics".into(),
        3 => "Paladins".into(),
        4 => "Rangers".into(),
        5 => format!(
            "{}s",
            if old_sk {
                "Shadowknight"
            } else {
                "Shadow Knight"
            }
        ),
        6 => "Druids".into(),
        7 => "Monks".into(),
        8 => "Bards".into(),
        9 => "Rogues".into(),
        10 => "Shamans".into(),
        11 => "Necromancers".into(),
        12 => "Wizards".into(),
        13 => "Magicians".into(),
        14 => "Enchanters".into(),
        15 => "Beastlords".into(),
        16 => "Berserkers".into(),
        _ => "Classes".into(),
    }
}

/// The token replacement of `DoNPCEmote`, in the C++ order.
pub fn process_emote_text(
    text: &str,
    me: &EmoteMob,
    target: Option<&EmoteMob>,
    old_sk: bool,
) -> String {
    let mut p = text.to_string();
    // Mob Variables
    p = p.replace("$mname", &me.name);
    p = p.replace("$mracep", race_plural(me.base_race));
    p = p.replace("$mrace", race_name(me.race));
    p = p.replace("$mclass", class_name(me.class_));
    p = p.replace("$mclassp", &class_plural(me.class_, old_sk));
    // Target Variables
    p = p.replace("$name", target.map_or("foe", |t| t.name.as_str()));
    p = p.replace("$class", target.map_or("class", |t| class_name(t.class_)));
    let classp = target.map_or("classes".to_string(), |t| class_plural(t.class_, old_sk));
    p = p.replace("$classp", &classp);
    p = p.replace("$race", target.map_or("race", |t| race_name(t.race)));
    p = p.replace(
        "$racep",
        target.map_or("races", |t| race_plural(t.base_race)),
    );
    p
}

impl Server {
    /// `Zone::LoadNPCEmotes`
    /// False: the read failed, and what the zone had stays.
    pub(crate) async fn load_npc_emotes(&mut self) -> bool {
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            db.repo::<NpcEmotes>().get_where(&mut c, "1 = 1").await
        }
        .await;
        let Some(rows) = ok(r.map(Some), "LoadNPCEmotes") else {
            return false;
        };
        log!(
            Info,
            "Loaded [{}] NPC Emote{}",
            rows.len(),
            if rows.len() != 1 { "s" } else { "" }
        );
        if let Some(z) = self.zone.as_mut() {
            z.spawns.npc_emotes = rows
                .into_iter()
                .map(|e| NpcEmote {
                    emoteid: e.emoteid,
                    event: e.event_ as u8,
                    typ: e.r#type as u8,
                    text: e.text.chars().take(1023).collect(),
                })
                .collect();
        }
        true
    }

    /// `NPC::GetNPCEmote`: one of the rows of the emote and event, at random.
    pub(crate) fn get_npc_emote(&mut self, emote_id: u32, event: u8) -> Option<NpcEmote> {
        let z = self.zone.as_mut()?;
        let rows: Vec<&NpcEmote> = z
            .spawns
            .npc_emotes
            .iter()
            .filter(|e| e.emoteid == emote_id && e.event == event)
            .collect();
        let pick = if rows.len() <= 1 {
            0
        } else {
            let n = rows.len() as i32;
            z.spawns.random.roll0(n) as usize
        };
        rows.get(pick).map(|e| (*e).clone())
    }

    /// The `EmoteMob` of a client or an NPC in the zone.
    pub(crate) fn emote_mob(&self, id: u16) -> Option<EmoteMob> {
        let (m, base_race) = if let Some(c) = self.entity.clients.get(&id) {
            (&c.mob, c.pp.race as u16)
        } else {
            let n = self.entity.npcs.get(&id)?;
            (&n.mob, n.npc_type.race)
        };
        Some(EmoteMob {
            id,
            name: String::from_utf8_lossy(&clean_mob_name(&m.name)).into_owned(),
            race: m.race,
            base_race,
            class_: m.class_,
            pos: [m.position[0], m.position[1], m.position[2]],
        })
    }

    /// `NPC::DoNPCEmote(event, emote_id, target)` for an NPC that is in the zone.
    pub(crate) fn do_npc_emote(&mut self, nid: u16, event: u8, target: Option<u16>) {
        let Some(n) = self.entity.npcs.get(&nid) else {
            return;
        };
        let emote_id = n.npc_type.emoteid;
        if emote_id == 0 {
            return;
        }
        let Some(me) = self.emote_mob(nid) else {
            return;
        };
        let t = target.and_then(|t| self.emote_mob(t));
        self.do_npc_emote_as(&me, emote_id, event, t.as_ref());
    }

    /// `NPC::DoNPCEmote` for a speaker that may already have left the entity list (a dying NPC).
    pub(crate) fn do_npc_emote_as(
        &mut self,
        me: &EmoteMob,
        emote_id: u32,
        event: u8,
        t: Option<&EmoteMob>,
    ) {
        if emote_id == 0 {
            return;
        }
        let Some(e) = self.get_npc_emote(emote_id, event) else {
            return;
        };
        if event == EMOTE_HAILED
            && let Some(t) = t
        {
            self.npc_do_quest_pause(me.id, t.id);
        }
        let old_sk = self.rules.b("World:UseOldShadowKnightClassExport");
        let text = process_emote_text(&e.text, me, t, old_sk);
        let name = me.name.as_bytes();
        match e.typ {
            TYPE_SAY => self.emote_close(me, 1032, &[name, text.as_bytes()], 10),
            TYPE_EMOTE => self.emote_close(me, 1036, &[name, text.as_bytes()], 10),
            TYPE_SHOUT => {
                // GENERIC_SHOUT through MessageString: every client, Chat::Shout
                let args: [&[u8]; 2] = [name, text.as_bytes()];
                for c in self.entity.clients.values_mut() {
                    c.message_string_args(262, 1034, &args);
                }
            }
            // MessageCloseString(this, true, 200, Chat::NPCQuestSay, GENERIC_STRING, text)
            TYPE_PROXIMITY => self.emote_close(me, 6688, &[text.as_bytes()], 10),
            _ => {}
        }
    }

    /// `EntityList::MessageCloseString(speaker, false, 200, ...)`
    fn emote_close(&mut self, me: &EmoteMob, string_id: u32, args: &[&[u8]], typ: u32) {
        let d2 = 200.0f32 * 200.0;
        for c in self.entity.clients.values_mut() {
            let (dx, dy, dz) = (
                c.position[0] - me.pos[0],
                c.position[1] - me.pos[1],
                c.position[2] - me.pos[2],
            );
            if dx * dx + dy * dy + dz * dz <= d2 {
                c.message_string_args(typ, string_id, args);
            }
        }
    }

    /// The say path of `Client::ChannelMessageReceived`: the targeted NPC that `CheckLDoNHail` and
    /// `CheckEmoteHail` are run on, when it is within `Range:Say`, sees the speaker and is not engaged.
    pub(crate) fn say_hail_target(&self, id: u16) -> Option<u16> {
        let c = self.entity.clients.get(&id)?;
        let (pos, target) = (c.position, c.combat.target.unwrap_or(0));
        let t = self.entity.npcs.get(&target)?;
        let range = self.rules.i("Range:Say") as f32;
        let (dx, dy) = (pos[0] - t.position[0], pos[1] - t.position[1]);
        let heard = (dx * dx + dy * dy).sqrt() <= range
            && !t.is_engaged()
            && !self.is_invisible_to(id, target);
        heard.then_some(target)
    }

    /// `Client::CheckEmoteHail`: a say that starts with "hail" to a targeted, unowned NPC.
    pub(crate) fn check_emote_hail(&mut self, client: u16, npc: u16, message: &[u8]) {
        if !message.to_ascii_lowercase().starts_with(b"hail") {
            return;
        }
        if self.entity.npcs.get(&npc).is_none_or(|n| n.pet.is_some()) {
            return;
        }
        self.do_npc_emote(npc, EMOTE_HAILED, Some(client));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;
    use std::sync::Arc;

    fn mob(name: &str, race: u16, class_: u8) -> EmoteMob {
        EmoteMob {
            id: 1,
            name: name.into(),
            race,
            base_race: race,
            class_,
            pos: [0.0; 3],
        }
    }

    #[test]
    fn tokens_replace_in_the_cpp_order_with_its_quirks() {
        let me = mob("a gnoll", 1, 1);
        let t = mob("Tester", 6, 5);
        let s = process_emote_text(
            "$mname hates $name the $race $class; $mracep $mrace $mclass / $racep $classp",
            &me,
            Some(&t),
            true,
        );
        // $race goes before $racep and $class before $classp: "Dark Elfp", "Shadowknightp"
        assert_eq!(
            s,
            "a gnoll hates Tester the Dark Elf Shadowknight; Humans Human Warrior / Dark Elfp Shadowknightp"
        );
        // $mclassp goes after $mclass too
        assert_eq!(process_emote_text("$mclassp", &me, None, true), "Warriorp");
        // no target
        assert_eq!(
            process_emote_text("$name $race $racep $class $classp", &me, None, true),
            "foe race racep class classp"
        );
        assert_eq!(class_plural(5, false), "Shadow Knights");
        assert_eq!(race_plural(522), "Drakkin");
        assert_eq!(race_plural(999), "Races");
    }

    fn server() -> Server {
        let (mut s, _rx) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        s.zone = Some(z);
        s
    }

    fn row(emoteid: u32, event: u8, typ: u8, text: &str) -> NpcEmote {
        NpcEmote {
            emoteid,
            event,
            typ,
            text: text.into(),
        }
    }

    fn client(s: &mut Server, pos: [f32; 4]) -> u16 {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.position = pos;
        c.pp.race = 6;
        c.race = 6;
        c.class_ = 5;
        c.name = b"Tester".to_vec();
        s.entity.add_client(c)
    }

    fn npc(s: &mut Server, emoteid: u32) -> u16 {
        let t = NpcType {
            name: "a_gnoll".into(),
            race: 1,
            class_: 1,
            level: 10,
            emoteid,
            max_hp: 100,
            current_hp: 100,
            ..Default::default()
        };
        s.add_npc(Npc::new(Arc::new(t), 0, [0.0; 4], None))
    }

    fn texts(s: &mut Server, id: u16) -> Vec<String> {
        let c = s.entity.clients.get_mut(&id).unwrap();
        let v = c
            .outbox
            .iter()
            .map(|(_, p)| String::from_utf8_lossy(p).into_owned())
            .collect();
        c.outbox.clear();
        v
    }

    #[test]
    fn spawn_hail_and_distance_rules() {
        let mut s = server();
        let near = client(&mut s, [10.0, 0.0, 0.0, 0.0]);
        let far = client(&mut s, [500.0, 0.0, 0.0, 0.0]);
        s.zone.as_mut().unwrap().spawns.npc_emotes = vec![
            row(7, EMOTE_ON_SPAWN, TYPE_EMOTE, "$mname snarls."),
            row(7, EMOTE_HAILED, TYPE_SAY, "Hello $name the $class"),
            row(7, EMOTE_ON_DESPAWN, TYPE_PROXIMITY, "fades"),
        ];
        texts(&mut s, near);
        texts(&mut s, far);
        let n = npc(&mut s, 7);
        let got = texts(&mut s, near);
        assert!(got.iter().any(|t| t.contains("a gnoll snarls.")), "{got:?}");
        assert!(
            !texts(&mut s, far).iter().any(|t| t.contains("snarls")),
            "the far client hears nothing"
        );
        // an NPC without an emote id is silent; a hail only counts at the start of the message
        s.check_emote_hail(near, n, b"say hail");
        assert!(!texts(&mut s, near).iter().any(|t| t.contains("Hello")));
        s.check_emote_hail(near, n, b"Hail, a gnoll");
        let got = texts(&mut s, near);
        assert!(
            got.iter()
                .any(|t| t.contains("Hello Tester the Shadowknight")),
            "{got:?}"
        );
        // no row for the event: nothing
        s.do_npc_emote(n, EMOTE_ON_DEATH, None);
        assert!(!texts(&mut s, near).iter().any(|t| t.contains("a gnoll")));
        s.do_npc_emote(n, EMOTE_ON_DESPAWN, None);
        assert!(texts(&mut s, near).iter().any(|t| t.contains("fades")));
        let silent = npc(&mut s, 0);
        s.do_npc_emote(silent, EMOTE_ON_SPAWN, None);
        assert!(!texts(&mut s, near).iter().any(|t| t.contains("snarls")));
    }

    /// NPC::DoNPCEmote (npc.cpp:2799): an NPC that answers a hail with an emote does `DoQuestPause`, so it
    /// faces the speaker without a say script of its own. Before, it did not turn.
    #[test]
    fn a_hail_emote_turns_the_npc_to_the_speaker() {
        let mut s = server();
        let near = client(&mut s, [10.0, 0.0, 0.0, 0.0]);
        s.zone.as_mut().unwrap().spawns.npc_emotes = vec![row(7, EMOTE_HAILED, TYPE_SAY, "Hello")];
        let n = npc(&mut s, 7);
        s.check_emote_hail(near, n, b"hail");
        // the turn is queued for the movement pass
        assert!(!s.entity.npcs[&n].mv.commands.is_empty());
    }
}
