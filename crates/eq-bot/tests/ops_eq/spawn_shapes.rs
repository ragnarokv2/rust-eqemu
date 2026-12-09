//! `eq.spawn_circle` and `eq.spawn_grid` against `QuestManager::SpawnCircle` / `SpawnGrid` (zone/questmgr.cpp):
//! a circle puts `points` NPCs at `2 * pi * i / points` on a circle of the given radius; a grid has
//! `ceil(sqrt(count))` columns and `ceil(count / columns)` rows with the INTEGER division of unsigned numbers, so
//! 5 NPCs make 3 (one row of three) and 7 make 6, while 4 and 9 make all of them; the grid is centred on the
//! given point and `spacing` apart. An NPC type that does not exist spawns nothing. Runs a real stack; skips
//! without `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_phased;

const TYPES: [u32; 5] = [1900041, 1900042, 1900043, 1900044, 1900045];

#[test]
fn spawn_circle_and_grid_shapes() {
    let tweaks: Vec<String> = TYPES
        .iter()
        .map(|t| {
            format!(
                "INSERT INTO {{p}}npc_types (id, name, level, race, class, hp, gender, bodytype) VALUES ({t}, 'Oeshape_{t}', 5, 1, 1, 10, 0, 1)"
            )
        })
        .collect();
    run_with(tweaks, |st| async move {
        let [c, g5, g7, g4, g9] = TYPES;
        let setup = [
            "local x, y, z = e.self:GetX() + 40, e.self:GetY() + 40, e.self:GetZ()".to_string(),
            "eq.set_data('oe:cx', tostring(x)) eq.set_data('oe:cy', tostring(y))".to_string(),
            format!("eq.spawn_circle({c}, x, y, z, 0, 20, 5)"),
            format!("eq.spawn_grid({g5}, x, y, z, 0, 10, 5)"),
            format!("eq.spawn_grid({g7}, x, y, z, 0, 10, 7)"),
            format!("eq.spawn_grid({g4}, x, y, z, 0, 10, 4)"),
            format!("eq.spawn_grid({g9}, x, y, z, 0, 10, 9)"),
            "eq.spawn_circle(777777, x, y, z, 0, 20, 5) eq.spawn_grid(777777, x, y, z, 0, 10, 4)"
                .to_string(),
        ];
        let setup: Vec<&str> = setup.iter().map(String::as_str).collect();
        // the offsets of the NPCs of a type from the centre, rounded, sorted, as "dx,dy;"
        let offsets = |t: u32| {
            format!(
                "(function() local cx, cy = tonumber(eq.get_data('oe:cx')), tonumber(eq.get_data('oe:cy')) local t = {{}} for _, n in ipairs(eq.get_entity_list():GetNPCList().entries) do if n:GetNPCTypeID() == {t} then t[#t + 1] = string.format('%d,%d', math.floor(n:GetX() - cx + 0.5), math.floor(n:GetY() - cy + 0.5)) end end table.sort(t) return table.concat(t, ';') end)()"
            )
        };
        let cases: Vec<(String, String)> = vec![
            (format!("eq.count_spawned_npcs({{{c}}})"), "5".into()),
            // angle 2 * pi * i / 5 at radius 20: (20, 0), (6, 19), (-16, 12), (-16, -12), (6, -19)
            (offsets(c), "-16,-12;-16,12;20,0;6,-19;6,19".into()),
            (format!("eq.count_spawned_npcs({{{g5}}})"), "3".into()),
            (format!("eq.count_spawned_npcs({{{g7}}})"), "6".into()),
            (format!("eq.count_spawned_npcs({{{g4}}})"), "4".into()),
            (format!("eq.count_spawned_npcs({{{g9}}})"), "9".into()),
            (
                offsets(g9),
                "-10,-10;-10,0;-10,10;0,-10;0,0;0,10;10,-10;10,0;10,10".into(),
            ),
            // two columns of two, centred: -5 and 5
            (offsets(g4), "-5,-5;-5,5;5,-5;5,5".into()),
            // one row of three for 5 NPCs: the y of the centre
            (offsets(g5), "-10,0;0,0;10,0".into()),
            ("eq.count_spawned_npcs({777777})".into(), "0".into()),
        ];
        run_phased(&st, "Shapeone", "", &setup, &cases).await;
    });
}
