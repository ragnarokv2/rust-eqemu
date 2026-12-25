//! Who hears a failed Feign Death: `entity_list.MessageCloseString(this, false, 200, 10, STRING_FEIGNFAILED, GetName())`
//! tells every client within 200 units, the one who failed included. One monk with a poor skill fails over and over,
//! listeners stand at distances around 200 (in the plane, and with a height difference that makes the true distance
//! longer than the plane's).

use super::skills::formatted_args;
use super::*;

/// (name of the listener's role, dx, dz): the listeners stand dx east of the monk and dz above.
pub const LISTENERS: &[(&str, f32, f32)] = &[
    ("near", 100.0, 0.0),
    ("edge in", 195.0, 0.0),
    ("edge out", 205.0, 0.0),
    ("far", 400.0, 0.0),
    ("above, 3D in", 100.0, 150.0),
    ("above, 3D out", 100.0, 190.0),
];

#[derive(Clone, Debug, Default)]
pub struct Heard {
    /// the monk's failures
    pub failures: usize,
    pub attempts: usize,
    /// per listener: how many failures of the monk it heard
    pub heard: Vec<usize>,
    pub err: Option<String>,
}

pub async fn run(side: Side, attempts: usize) -> Heard {
    let mut out = Heard {
        heard: vec![0; LISTENERS.len()],
        ..Default::default()
    };
    let a = side.arena.clone();
    let r: Result<(), String> = async {
        let mut hs = vec![];
        // the listeners first, the monk last; a listener does nothing but stand and keep what it hears
        for (i, (_, dx, dz)) in LISTENERS.iter().enumerate() {
            let (s, a, dx, dz) = (side.clone(), a.clone(), *dx, *dz);
            hs.push(tokio::spawn(async move {
                let (bot, cap) = enter(&s, 1 + i, 1, &move |p, name| {
                    vec![format!(
                        "UPDATE {p}character_data SET level = 60, cur_hp = 999999, zone_id = {}, zone_instance = 0, x = {}, y = {}, z = {} WHERE name = '{name}'",
                        a.zone_id, a.x + dx, a.y, a.z + dz
                    )]
                })
                .await?;
                Ok::<_, String>((bot, cap))
            }));
        }
        let a2 = a.clone();
        let (monk, mcap) = enter(&side, 0, 7, &move |p, name| {
            vec![
                format!(
                    "UPDATE {p}character_data SET level = 60, cur_hp = 999999, zone_id = {}, zone_instance = 0, x = {}, y = {}, z = {} WHERE name = '{name}'",
                    a2.zone_id, a2.x, a2.y, a2.z
                ),
                format!("DELETE FROM {p}timers WHERE char_id = (SELECT id FROM {p}character_data WHERE name = '{name}')"),
                format!("DELETE FROM {p}character_skills WHERE id = (SELECT id FROM {p}character_data WHERE name = '{name}')"),
                // a skill of 20: about one try in eight works
                format!("INSERT INTO {p}character_skills (id, skill_id, value) SELECT id, 25, 20 FROM {p}character_data WHERE name = '{name}'"),
            ]
        })
        .await?;
        let mut listeners = vec![];
        for h in hs {
            listeners.push(h.await.map_err(|e| e.to_string())??);
        }
        eq_bot::time::sleep(Duration::from_secs(2)).await;
        let monk_name = monk.with_model(|m| m.me.name.clone());
        let marks: Vec<usize> = listeners.iter().map(|(_, c)| cap_len(c)).collect();
        let mark = cap_len(&mcap);
        for _ in 0..attempts {
            monk.send_raw(eq_rof2::ops::OP_FeignDeath, vec![]);
            out.attempts += 1;
            eq_bot::time::sleep(Duration::from_secs(10)).await;
        }
        let count = |c: &Capture, from: usize| {
            received(c, from)
                .iter()
                .filter(|(n, b)| n == "OP_FormattedMessage" && b.len() > 12 && u32::from_le_bytes(b[4..8].try_into().unwrap()) == 1456 && formatted_args(b).first() == Some(&monk_name))
                .count()
        };
        out.failures = count(&mcap, mark);
        let pk = received(&mcap, mark);
        eprintln!("AUDIENCE {}: the monk got string ids {:?}, skill updates {:?}, ops {}", side.name(), string_ids(&pk), skill_updates(&pk), {
            let mut m = std::collections::BTreeMap::<&str, usize>::new();
            for (n, _) in &pk {
                *m.entry(n.as_str()).or_default() += 1;
            }
            format!("{m:?}")
        });
        for (i, (_, c)) in listeners.iter().enumerate() {
            out.heard[i] = count(c, marks[i]);
        }
        Ok(())
    }
    .await;
    out.err = r.err();
    out
}

pub fn compare(cpp: &Heard, rust: &Heard) -> Vec<String> {
    let mut bad = vec![];
    for (s, h) in [("C++", cpp), ("Rust", rust)] {
        eprintln!(
            "AUDIENCE {s}: {} attempts, {} failures heard by the monk, listeners {:?}",
            h.attempts, h.failures, h.heard
        );
        if let Some(e) = &h.err {
            bad.push(format!("{s}: {e}"));
        }
        // every listener inside 200 hears every failure, the others none
        for (i, (name, dx, dz)) in LISTENERS.iter().enumerate() {
            let inside = (dx * dx + dz * dz).sqrt() <= 200.0;
            let want = if inside { h.failures } else { 0 };
            if h.heard[i] != want {
                bad.push(format!(
                    "{s}: listener '{name}' heard {} of {} failures, expected {want}",
                    h.heard[i], h.failures
                ));
            }
        }
    }
    bad
}
