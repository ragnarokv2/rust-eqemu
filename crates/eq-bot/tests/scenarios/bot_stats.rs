//! `#showstats` on a bot (`Mob::ShowStats` -> `Mob::SendStatsWindow`, zone/mob.cpp:1750, :2867; the stats window of a bot
//! shows its race, class and level, its to-hit, offense (attack) and mitigation AC). The owner (a GM) creates and spawns
//! a warrior bot, targets it and says `#showstats`: the window is the bot's, not the owner's. In this crate "bot" is the
//! test client: the EQEmu bot is Botstat. Skips without EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_bot::Event;

#[test]
fn showstats_on_a_bot_shows_the_window_of_the_bot() {
    let mut tweaks = eq_db_repos::bot_scratch::statements("{p}");
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Bots:Enabled', 'true')"
            .to_string(),
    );
    tweaks.push("UPDATE {p}bot_create_combinations SET classes = 65535".to_string());
    run_with(tweaks, |st| async move {
        let mut owner = st.new_gm("botstatown", "Botstatown").await;
        st.enter(&mut owner, "Botstatown").await;
        owner.say("^create Botstat 1 1 male");
        owner
            .wait_until(
                |m| {
                    m.texts
                        .iter()
                        .any(|t| t.contains("Bot Created | Name: Botstat"))
                },
                Duration::from_secs(10),
            )
            .await
            .expect("the bot is created");
        owner.say("^spawn Botstat");
        owner
            .wait_until(
                |m| {
                    m.spawns
                        .values()
                        .any(|s| s.info.name.starts_with("Botstat"))
                },
                Duration::from_secs(10),
            )
            .await
            .expect("the bot is in the zone");
        assert!(owner.target_name("Botstat"), "the bot is targetable");
        eq_bot::time::sleep(Duration::from_millis(500)).await;
        let mut ev = owner.events();
        owner.say("#showstats");
        let window = ev
            .wait_for(
                |e| matches!(e, Event::Window(_, t) if t.contains("Mitigation AC")),
                Duration::from_secs(10),
            )
            .await;
        let Ok(Event::Window(title, text)) = window else {
            panic!(
                "no stats window: {:?}",
                owner.with_model(|m| m.texts.clone())
            );
        };
        assert!(title.starts_with("Botstat"), "the bot's window: {title}");
        assert!(text.contains("Class: WAR"), "{text}");
        assert!(text.contains("Race: HUM"), "{text}");
        assert!(text.contains("Level: 1<"), "{text}");
        // a warrior has no mana row: health and endurance only
        assert!(text.contains("Health") && !text.contains("Mana "), "{text}");
        let after = |marker: &str| -> i64 {
            let rest = &text[text.find(marker).expect(marker) + marker.len()..];
            rest.chars()
                .take_while(|c| c.is_ascii_digit() || *c == ',')
                .filter(char::is_ascii_digit)
                .collect::<String>()
                .parse()
                .expect(marker)
        };
        assert!(
            after("Mitigation AC: ") > 0,
            "the bot's armor class: {text}"
        );
        assert!(after("Offense: ") > 0, "the bot's attack: {text}");
        owner.camp(Duration::from_millis(500)).await.expect("camp");
    });
}
