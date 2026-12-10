//! The quest calls whose effect is a packet or a later event: `eq.do_anim` (QuestManager::doanim, Mob::DoAnim: an
//! OP_Animation of the owner, speed 0 sent as 10), `eq.fly_mode` (QuestManager::FlyMode: the appearance type 19 of
//! the initiator, else the owner), `eq.set_sky` (QuestManager::setsky: OP_NewZone with the new sky byte to every
//! client), `eq.voice_tell` (QuestManager::voicetell: a ServerOP_VoiceMacro of type 1 from the owner's clean name,
//! voice = race * 2 + gender, which the named client gets as OP_VoiceMacroOut) and `eq.set_next_inc_hp_event`
//! (Mob::SendHPUpdate: EVENT_HP with the percent once the health goes above it, then the event is off).
//! The bot parses the packets. Runs a real stack; skips without `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_phased_model;
use crate::npc_harness::{npc_type_sql, phase, run_npc_model, run_npc_script_model};

const OWNER: u32 = 1900241;

#[test]
fn do_anim_sends_the_owners_animation() {
    run_with(
        vec![npc_type_sql(OWNER, "Oeanim", "", "")],
        |st| async move {
            let phases = vec![
                // speed 0 is 10
                phase(&["eq.do_anim(44)"], &[]),
                phase(&["eq.do_anim(5, 20)"], &[("1", "1")]),
            ];
            let m = run_npc_model(&st, "Animgm", &[OWNER], OWNER, &phases).await;
            let owner = m
                .spawns
                .iter()
                .find(|(_, s)| s.info.name.starts_with("Oeanim"))
                .map(|(id, _)| *id)
                .expect("the owner spawned");
            assert!(
                m.animations.contains(&(owner, 44, 10)),
                "{:?}",
                m.animations
            );
            assert!(m.animations.contains(&(owner, 5, 20)), "{:?}", m.animations);
        },
    );
}

#[test]
fn voice_tell_reaches_the_named_client() {
    run_with(
        vec![npc_type_sql(OWNER, "Oevoice", "", "")],
        |st| async move {
            // race 3, gender 1: voice 7; macro 12
            let phases = vec![phase(
                &["eq.voice_tell('Voicegm', 12, 3, 1)"],
                &[("1", "1")],
            )];
            let m = run_npc_model(&st, "Voicegm", &[OWNER], OWNER, &phases).await;
            let v = m
                .voice_macros
                .iter()
                .find(|v| v.from.starts_with("Oevoice"))
                .unwrap_or_else(|| panic!("no voice macro: {:?}", m.voice_macros));
            assert_eq!((v.kind, v.voice, v.number), (1, 7, 12), "{v:?}");
        },
    );
}

#[test]
fn set_next_inc_hp_event_fires_once_when_the_health_rises_past_it() {
    run_with(
        vec![npc_type_sql(OWNER, "Oeinc", "", "")],
        |st| async move {
            let script = format!(
                "local n = 0\n\
function event_spawn(e)\n  if e.self:GetNPCTypeID() == {OWNER} then eq.set_timer('a', 1500) end\nend\n\
function event_hp(e)\n  n = n + 1\n  eq.set_data('oe:q0', tostring(e.inc_hp_event) .. ':' .. tostring(e.hp_event))\n  eq.set_data('oe:q1', tostring(n))\nend\n\
function event_timer(e)\n\
  eq.stop_timer(e.timer)\n\
  if e.timer == 'a' then\n    eq.set_next_inc_hp_event(70)\n    e.self:SetHP(40000)\n    eq.set_timer('b', 1500)\n\
  elseif e.timer == 'b' then\n    e.self:SetHP(80000)\n    eq.set_timer('c', 1500)\n\
  elseif e.timer == 'c' then\n    e.self:SetHP(30000)\n    eq.set_timer('d', 1500)\n\
  elseif e.timer == 'd' then\n    e.self:SetHP(90000)\n    eq.set_timer('e', 1500)\n\
  else\n    eq.set_data('oe:done', '1')\n  end\nend\n"
            );
            // the heal past 70 percent raised it (inc 70, no low event); the later one found it off
            let cases: Vec<(String, String)> = vec![
                ("the event".into(), "70:-1".into()),
                ("how many".into(), "1".into()),
            ];
            run_npc_script_model(&st, "Incgm", &[OWNER], &script, &cases).await;
        },
    );
}

#[test]
fn fly_mode_and_set_sky_reach_the_clients() {
    run_with(vec![], |st| async move {
        let setup = ["eq.fly_mode(2)", "eq.set_sky(5)"];
        let m = run_phased_model(
            &st,
            "Skyflyer",
            "",
            &setup,
            &[("1".into(), "1".into())],
            &[],
        )
        .await;
        // AppearanceType::FlyMode is 19; the initiator is told its own mode
        assert!(
            m.appearances
                .iter()
                .any(|&(id, t, p)| t == 19 && p == 2 && id == m.me.id),
            "{:?}",
            m.appearances
        );
        // the NewZone of the new sky reached the initiator too (QueueClients without ignore_sender)
        assert_eq!(m.sky, Some(5));
    });
}
