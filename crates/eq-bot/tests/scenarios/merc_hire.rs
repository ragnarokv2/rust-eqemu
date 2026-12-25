//! M2/M3 of docs/bots-mercs-plan.md: with `Mercs:AllowMercs` on, a player hires a mercenary from a
//! Mercenary Liaison (`Handle_OP_MercenaryHire`, zone/client_packet.cpp:10650), sees the merc spawn at
//! its side in a group with it (`Client::SpawnMerc`, `Merc::MercJoinClientGroup`, zone/merc.cpp), and
//! dismisses it (`Handle_OP_MercenaryDismiss`, :10625), which takes it away and deletes its row. The
//! `merc_*` tables are made by `eq_db_repos::merc_scratch` (the PEQ dump has none); the liaison is a warrior
//! npc type turned class 71. A quest script (lua_merc.cpp) then reads the merc through `IsMerc`, `CastToMerc` and
//! the getters of `Lua_Merc` and sits it. Skips without EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

#[test]
fn a_player_hires_and_dismisses_a_mercenary() {
    let mut tweaks = eq_db_repos::merc_scratch::statements("{p}");
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Mercs:AllowMercs', 'true')"
            .to_string(),
    );
    // the liaison: the first warrior npc type, which the merchant entries name
    tweaks.push(
        "INSERT IGNORE INTO {p}merc_merchant_entries (merc_merchant_entry_id, merc_merchant_template_id, merchant_id) \
         SELECT 1, 1, MIN(id) FROM {p}npc_types WHERE class = 1"
            .to_string(),
    );
    tweaks.push(
        "UPDATE {p}npc_types SET class = 71 WHERE id = (SELECT merchant_id FROM {p}merc_merchant_entries WHERE merc_merchant_entry_id = 1)"
            .to_string(),
    );
    // lua_merc.cpp: a script finds the merc in the entity list and reads and drives it
    let quest = "function event_say(e)\n\
  if e.message ~= 'mercinfo' and e.message ~= 'mercsit' then return end\n\
  for _, mob in ipairs(eq.get_entity_list():GetMobList().entries) do\n\
    if mob:IsMerc() then\n\
      local m = mob:CastToMerc()\n\
      if e.message == 'mercsit' then m:Sit() return end\n\
      e.self:Message(15, string.format('MERC t=%d p=%d tier=%d caster=%s owner=%s sit=%s npc=%s', m:GetMercenaryTemplateID(), m:GetProficiencyID(), m:GetTierID(), tostring(m:IsMercenaryCaster()), tostring(m:GetMercenaryOwner():GetName() == e.self:GetName()), tostring(m:IsSitting()), tostring(e.self:CastToMerc().null)))\n\
    end\n\
  end\n\
end\n";
    // zone/entity.cpp:771 (EVENT_SPAWN of EntityList::AddMerc) and client.cpp:1628 (EVENT_SAY to a targeted merc,
    // EventBotMercNPC): global/global_merc.lua (GetQIByGlobalMercQuest)
    let merc_script = "function event_spawn(e) eq.zone_emote(15, 'merc script saw spawn') end\n\
function event_say(e) eq.zone_emote(15, 'merc script heard ' .. e.message) end\n";
    let files = [
        ("global/global_player.lua", quest.to_string()),
        ("global/global_merc.lua", merc_script.to_string()),
        // a merc is never IsBot(): global_bot.lua hears none of its events
        (
            "global/global_bot.lua",
            "function event_spawn(e) eq.zone_emote(15, 'BOT SCRIPT HEARD A MERC') end\n\
function event_say(e) eq.zone_emote(15, 'BOT SCRIPT HEARD A MERC') end\n"
                .to_string(),
        ),
    ];
    run_with_quests(tweaks, &files, |st| async move {
        let mut gm = st.new_gm("merchiregm", "Merchiregm").await;
        st.enter(&mut gm, "Merchiregm").await;
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let liaison_type: u32 = c
            .query_first(format!(
                "SELECT merchant_id FROM {p}merc_merchant_entries WHERE merc_merchant_entry_id = 1"
            ))
            .await
            .unwrap()
            .expect("the liaison's npc type");
        let known: std::collections::HashSet<u16> =
            gm.with_model(|m| m.spawns.keys().copied().collect());
        gm.say(&format!("#npctypespawn {liaison_type}"));
        gm.wait_until(
            |m| m.spawns.keys().any(|k| !known.contains(k)),
            Duration::from_secs(10),
        )
        .await
        .expect("the liaison spawns");
        let liaison = gm
            .with_model(|m| m.spawns.keys().copied().find(|k| !known.contains(k)))
            .unwrap();
        let known: std::collections::HashSet<u16> =
            gm.with_model(|m| m.spawns.keys().copied().collect());

        // OP_MercenaryHire: MercenaryMerchantRequest_Struct {MercID (the template), MercMerchantID, 2 unknown}
        let mut hire = Vec::new();
        for v in [1u32, u32::from(liaison), 0, 0] {
            hire.extend_from_slice(&v.to_le_bytes());
        }
        gm.send_raw(ops::OP_MercenaryHire, hire);
        gm.wait_until(
            |m| {
                m.spawns
                    .iter()
                    .any(|(k, s)| !known.contains(k) && s.info.last_name.ends_with("'s Mercenary"))
            },
            Duration::from_secs(15),
        )
        .await
        .expect("the hired mercenary spawns");
        let (merc_id, merc_name) = gm.with_model(|m| {
            let (k, s) = m
                .spawns
                .iter()
                .find(|(k, s)| !known.contains(k) && s.info.last_name.ends_with("'s Mercenary"))
                .unwrap();
            // Merc::FillSpawnStruct: an NPC spawn of the template's class, the owner's level 1 stats
            assert!(s.info.is_npc);
            assert_eq!((s.info.class, s.info.level), (1, 1));
            assert_eq!(s.info.last_name, "Merchiregm's Mercenary");
            (*k, s.info.name.clone())
        });
        // Merc::MercJoinClientGroup: the owner and the merc are a group
        gm.wait_until(
            |m| m.group_members.iter().any(|n| n == &merc_name),
            Duration::from_secs(15),
        )
        .await
        .expect("the group update lists the mercenary");
        let rows: Vec<(String, u8)> = c
            .query(format!("SELECT Name, Slot FROM {p}mercs"))
            .await
            .unwrap();
        assert_eq!(rows.len(), 1, "the hire is saved");
        assert_eq!(rows[0].1, 0);

        assert!(gm.target_name(&merc_name));
        gm.say("hail merc");
        gm.wait_until(
            |m| {
                m.texts
                    .iter()
                    .any(|t| t.contains("merc script heard hail merc"))
            },
            Duration::from_secs(10),
        )
        .await
        .unwrap_or_else(|_| panic!("the merc script's say: {:?}", gm.model().texts));

        gm.wait_until(
            |m| m.texts.iter().any(|t| t.contains("merc script saw spawn")),
            Duration::from_secs(10),
        )
        .await
        .unwrap_or_else(|_| panic!("the merc script's spawn: {:?}", gm.model().texts));
        assert!(
            !gm.model()
                .texts
                .iter()
                .any(|t| t.contains("BOT SCRIPT HEARD A MERC")),
            "{:?}",
            gm.model().texts
        );
        // lua_merc.cpp: Entity::IsMerc, CastToMerc and the getters of Lua_Merc; the template's class is a warrior
        // (not a caster) of proficiency 1, tier 1; Sit sits it
        // (the change a script asks for happens after its event: the Sit shows in the next one)
        gm.say("mercsit");
        eq_bot::time::sleep(Duration::from_millis(1500)).await;
        gm.say("mercinfo");
        gm.wait_until(
            |m| {
                m.texts
                    .iter()
                    .any(|t| t == "MERC t=1 p=1 tier=1 caster=false owner=true sit=true npc=true")
            },
            Duration::from_secs(10),
        )
        .await
        .unwrap_or_else(|_| panic!("the script's answer: {:?}", gm.model().texts));

        // OP_MercenaryDismiss: no payload
        gm.send_raw(ops::OP_MercenaryDismiss, vec![]);
        gm.wait_until(
            |m| !m.spawns.contains_key(&merc_id),
            Duration::from_secs(15),
        )
        .await
        .expect("the dismissed mercenary is gone");
        let left: Vec<u32> = c
            .query(format!("SELECT MercID FROM {p}mercs"))
            .await
            .unwrap();
        assert!(left.is_empty(), "the dismissal deletes the row");
        gm.camp(Duration::from_millis(500)).await.expect("camp");
    });
}
