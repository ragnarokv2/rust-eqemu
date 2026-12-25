use super::*;

impl Server {
    pub(super) fn gm_msg_red26(&mut self, id: u16, m: &str) {
        if let Some(c) = self.cl(id) {
            c.message(crate::inventory::chat_color::RED, m);
        }
    }

    fn zone_short_and_version(&self) -> Option<(String, u16)> {
        self.zone
            .as_ref()
            .map(|z| (z.short_name.clone(), z.instance_version))
    }

    /// #editmassrespawn [=]npc_type_name new_respawn_seconds (apply)
    pub(crate) async fn cmd_editmassrespawn(&mut self, id: u16, sep: &Sep) {
        if sep.a(1).eq_ignore_ascii_case("usage") {
            self.gm_msg(
                id,
                "#editmassrespawn [exact_match: =]npc_type_name new_respawn_seconds (apply)",
            );
            return;
        }
        let Some((short, version)) = self.zone_short_and_version() else {
            return;
        };
        let mut search = sep.a(1);
        let seconds = if sep.is_number(2) {
            to_int(&sep.a(2))
        } else {
            0
        };
        let apply = sep.a(3).eq_ignore_ascii_case("apply");
        let mut wrap = "%";
        if search.starts_with('=') {
            search.remove(0);
            wrap = "";
        }
        let like = format!(
            "npc_types.name LIKE '{wrap}{}{wrap}'",
            eq_db_repos::escape(&search)
        );
        let from = format!(
            "FROM {s2} spawn2 INNER JOIN {se} spawnentry ON spawn2.spawngroupID = spawnentry.spawngroupID \
             INNER JOIN {nt} npc_types ON spawnentry.npcID = npc_types.id \
             WHERE spawn2.zone LIKE '{}' AND spawn2.version = '{version}' AND {like}",
            eq_db_repos::escape(&short),
            s2 = self.db.t("spawn2"),
            se = self.db.t("spawnentry"),
            nt = self.db.t("npc_types"),
        );
        let rows = self
            .db
            .raw(&format!(
                "SELECT npc_types.id, spawn2.spawngroupID, spawn2.id, npc_types.name, spawn2.respawntime {from} \
                 ORDER BY npc_types.id, spawn2.spawngroupID, spawn2.id"
            ))
            .await;
        if rows.is_empty() {
            self.gm_msg_yellow(id, "Found (0) NPC's that match this search...");
            return;
        }
        let status = if apply { "(Applying)" } else { "(Searching)" };
        for r in &rows {
            self.gm_msg_yellow(
                id,
                &format!(
                    "NPC (npcid:{}) (sgid:{}) (s2id:{}) [{}] Respawn: Current [{}] New [{seconds}] {status}",
                    cell_str(&r[0]),
                    cell_str(&r[1]),
                    cell_str(&r[2]),
                    cell_str(&r[3]),
                    cell_str(&r[4])
                ),
            );
        }
        self.gm_msg_yellow(
            id,
            &format!("Found ({}) NPC's that match this search...", rows.len()),
        );
        if seconds <= 0 {
            return;
        }
        if apply {
            let ok = self
                .db
                .raw_ok(&format!(
                    "UPDATE {s2} SET respawntime = '{seconds}' WHERE id IN (SELECT id FROM (SELECT spawn2.id {from}) t)",
                    s2 = self.db.t("spawn2"),
                ))
                .await
                .is_some();
            if ok {
                self.gm_msg_yellow(
                    id,
                    &format!("Changes applied to ({}) NPC 'Spawn2' entries", rows.len()),
                );
                Box::pin(self.zone_repop(false)).await;
            } else {
                self.gm_msg_yellow(id, "Found (0) NPC's that match this search...");
            }
        } else {
            let link = format!(
                "#editmassrespawn {}{search} {seconds} apply",
                if wrap.is_empty() { "=" } else { "" }
            );
            self.gm_msg_yellow(
                id,
                &format!("To apply these changes, click <Apply ({link})> or type [{link}]"),
            );
        }
    }

    /// #spawneditmass [Search Criteria] respawn_time [Value] [apply]
    pub(crate) async fn cmd_spawneditmass(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 3 {
            self.gm_msg_yellow(
                id,
                "Usage: #spawneditmass [Search Criteria] [Edit Option] [Edit Value] [Apply]",
            );
            return;
        }
        let (search, option, value) = (sep.a(1), sep.a(2), sep.a(3));
        let apply = sep.a(4).eq_ignore_ascii_case("apply");
        if option != "respawn_time" {
            self.gm_msg_yellow(
                id,
                "The only edit option currently implemented is \"respawn_time\", more will be added in the future.",
            );
            return;
        }
        let Some((short, version)) = self.zone_short_and_version() else {
            return;
        };
        // kept C++ quirk: GROUP BY npc_types.id keeps one spawn2 row per NPC type
        let rows = self
            .db
            .raw(&format!(
                "SELECT npc_types.id, npc_types.name, spawn2.respawntime, spawn2.id FROM {nt} npc_types \
                 JOIN {se} spawnentry ON spawnentry.npcID = npc_types.id \
                 JOIN {s2} spawn2 ON spawn2.spawngroupID = spawnentry.spawngroupID \
                 WHERE spawn2.zone = '{}' AND spawn2.version = {version} GROUP BY npc_types.id",
                eq_db_repos::escape(&short),
                nt = self.db.t("npc_types"),
                se = self.db.t("spawnentry"),
                s2 = self.db.t("spawn2"),
            ))
            .await;
        self.gm_msg_yellow(
            id,
            &format!(
                "Spawn Edit Mass ({})",
                if apply { "Applying" } else { "Searching" }
            ),
        );
        let mut ids = vec![];
        for r in &rows {
            let (npc_id, name, respawn, s2) = (
                cell_str(&r[0]),
                cell_str(&r[1]),
                cell_str(&r[2]),
                cell_str(&r[3]),
            );
            if !name.contains(&search) {
                continue;
            }
            self.gm_msg_yellow(
                id,
                &format!(
                    "Spawn2 ID: {s2} NPC ID: {npc_id} Name: {name} Respawn Time: {} ({})",
                    crate::strings::seconds_to_time(to_int(&respawn)),
                    crate::gmcmd::commify(to_int(&respawn))
                ),
            );
            ids.push(s2);
        }
        if ids.is_empty() {
            self.gm_msg_yellow(
                id,
                &format!("No NPC Spawn2 entries were found matching '{search}' in this zone."),
            );
            return;
        }
        let plural = if ids.len() != 1 { "ies" } else { "y" };
        self.gm_msg_yellow(
            id,
            &format!(
                "Found {} NPC Spawn2 entr{plural} matching '{search}' in this zone",
                ids.len()
            ),
        );
        if !apply {
            let link = format!("#spawneditmass {search} {option} {value} apply");
            self.gm_msg_yellow(
                id,
                &format!("To apply these changes, click apply ({link}) or type \"{link}\"."),
            );
            return;
        }
        if !self
            .gm_write(
                id,
                &format!(
                    "UPDATE {} SET respawntime = {} WHERE id IN ({})",
                    self.db.t("spawn2"),
                    to_int(&value),
                    ids.iter()
                        .map(|i| to_int(i).to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            )
            .await
        {
            return;
        }
        self.gm_msg_yellow(
            id,
            &format!(
                "Updated {} NPC spawn{} in this zone.",
                ids.len(),
                if ids.len() != 1 { "s" } else { "" }
            ),
        );
    }

    /// #npceditmass search_column [=]search_value change_column change_value (apply)
    pub(crate) async fn cmd_npceditmass(&mut self, id: u16, sep: &Sep) {
        if sep.a(1).eq_ignore_ascii_case("usage") {
            self.gm_msg(
                id,
                "#npceditmass search_column [exact_match: =]search_value change_column change_value (apply)",
            );
            return;
        }
        let (search_col, mut search_val, change_col, change_val) =
            (sep.a(1), sep.a(2), sep.a(3), sep.a(4));
        let columns: Vec<String> = self
            .db
            .raw(&format!(
                "SELECT COLUMN_NAME FROM INFORMATION_SCHEMA.COLUMNS WHERE table_name = '{}' \
                 AND table_schema = {} AND COLUMN_NAME != 'id'",
                self.db.bare("npc_types"),
                self.db.schema_sql("npc_types")
            ))
            .await
            .iter()
            .map(|r| cell_str(&r[0]))
            .collect();
        for (what, col) in [("search", &search_col), ("change", &change_col)] {
            if !columns.contains(col) {
                self.gm_msg_red26(
                    id,
                    &format!("You must specify a valid {what} column. [{col}] is not valid"),
                );
                self.gm_msg_yellow(id, &format!("Possible columns [{}]", columns.join(", ")));
                return;
            }
        }
        let Some((short, version)) = self.zone_short_and_version() else {
            return;
        };
        let apply = sep.a(5).eq_ignore_ascii_case("apply");
        let status = if apply { "(Applying)" } else { "(Searching)" };
        let exact = search_val.starts_with('=');
        if exact {
            search_val.remove(0);
        }
        let rows = self
            .db
            .raw(&format!(
                "SELECT id, name, `{search_col}`, `{change_col}` FROM {nt} WHERE id IN (\
                 SELECT spawnentry.npcID FROM {se} spawnentry JOIN {s2} spawn2 \
                 ON spawn2.spawngroupID = spawnentry.spawngroupID \
                 WHERE spawn2.zone = '{}' AND spawn2.version = {version})",
                eq_db_repos::escape(&short),
                nt = self.db.t("npc_types"),
                se = self.db.t("spawnentry"),
                s2 = self.db.t("spawn2"),
            ))
            .await;
        let mut ids = vec![];
        for r in &rows {
            let (npc_id, name) = (cell_str(&r[0]), cell_str(&r[1]));
            let found = cell_str(&r[2]).to_lowercase();
            let current = cell_str(&r[3]);
            let hit = if exact {
                found == search_val
            } else {
                found.contains(&search_val)
            };
            if !hit {
                continue;
            }
            self.gm_msg_yellow(
                id,
                &format!(
                    "NPC ({npc_id}) [{name}] ({search_col}) [{found}] Current ({change_col}) [{current}] New [{change_val}] {status}"
                ),
            );
            ids.push(npc_id);
        }
        let n = ids.len();
        let plural = if n != 1 { "s" } else { "" };
        let link = format!(
            "#npceditmass {search_col} {}{search_val} {change_col} {change_val} apply",
            if exact { "=" } else { "" }
        );
        if apply {
            if ids.is_empty() {
                self.gm_msg_red26(id, "Error: Ran into an unknown error compiling NPC IDs");
                return;
            }
            if !self
                .gm_write(
                    id,
                    &format!(
                        "UPDATE {} SET `{change_col}` = '{}' WHERE id IN ({})",
                        self.db.t("npc_types"),
                        eq_db_repos::escape(&change_val),
                        ids.iter()
                            .map(|i| to_int(i).to_string())
                            .collect::<Vec<_>>()
                            .join(",")
                    ),
                )
                .await
            {
                return;
            }
            self.gm_msg_yellow(id, &format!("Changes applied to {n} NPC{plural}."));
            Box::pin(self.zone_repop(false)).await;
        } else if n > 0 {
            self.gm_msg_yellow(id, &format!("{n} NPC{plural} match your search."));
            self.gm_msg_yellow(
                id,
                &format!("Would you like to apply ({link}) these changes?"),
            );
            self.gm_msg_yellow(id, &format!("You can also use '{link}'."));
        } else {
            self.gm_msg_yellow(id, "No NPCs match your search.");
        }
    }
}

impl Server {
    /// #advnpcspawn addentry|addspawn|clearbox|deletespawn|editbox|editrespawn|makegroup|makenpc|movespawn|setversion.
    /// Kept C++ quirks: the sub command is matched by `find` (any text that contains the word), and the box edit
    /// answers to `editgroup` while the usage says `editbox`. Fixed vs C++: the spawngroup name of `makegroup` is
    /// escaped (upstream pastes it into the SQL); the new spawngroup id is read back by name (the pool has no
    /// per-connection last insert id).
    pub(crate) async fn cmd_advnpcspawn(&mut self, id: u16, sep: &Sep) {
        let usage = [
            "Usage: #advnpcspawn addentry [Spawngroup ID] [NPC ID] [Spawn Chance] - Adds a new Spawngroup Entry",
            "Usage: #advnpcspawn addspawn [Spawngroup ID] - Adds a new Spawngroup Entry from an existing Spawngroup",
            "Usage: #advnpcspawn clearbox [Spawngroup ID] - Clears the roambox of a Spawngroup",
            "Usage: #advnpcspawn deletespawn - Deletes a Spawngroup",
            "Usage: #advnpcspawn editbox [Spawngroup ID] [Distance] [Minimum X] [Maximum X] [Minimum Y] [Maximum Y] [Delay]  - Edit the roambox of a Spawngroup",
            "Usage: #advnpcspawn editrespawn [Respawn Timer] [Variance] - Edit the Respawn Timer of a Spawngroup",
            "Usage: #advnpcspawn makegroup [Spawn Group Name] [Spawn Limit] [Distance] [Minimum X] [Maximum X] [Minimum Y] [Maximum Y] [Delay] - Makes a new Spawngroup",
            "Usage: #advnpcspawn makenpc - Makes a new NPC",
            "Usage: #advnpcspawn movespawn - Moves a Spawngroup to your current location",
            "Usage: #advnpcspawn setversion [Version] - Sets a Spawngroup's Version",
        ];
        let words = [
            "addentry",
            "addspawn",
            "clearbox",
            "deletespawn",
            "editgroup",
            "editrespawn",
            "makegroup",
            "makenpc",
            "movespawn",
            "setversion",
        ];
        let cmd = sep.a(1).to_lowercase();
        let Some(which) = words.iter().position(|w| cmd.contains(w)) else {
            for u in usage {
                self.gm_msg(id, u);
            }
            return;
        };
        let args = sep.argnum;
        let n1 = |i: usize| to_int(&sep.a(i)) as u32;
        let f = |i: usize| sep.a(i).parse::<f32>().unwrap_or(0.0);
        let (sg_t, s2_t, se_t) = (
            self.db.t("spawngroup"),
            self.db.t("spawn2"),
            self.db.t("spawnentry"),
        );
        let Some((short, version)) = self
            .zone
            .as_ref()
            .map(|z| (z.short_name.clone(), z.instance_version))
        else {
            return;
        };
        let me = self
            .entity
            .clients
            .get(&id)
            .map_or([0.0; 4], |c| c.position);
        match which {
            0 => {
                if args < 4 {
                    self.gm_msg(
                        id,
                        "Usage: #advnpcspawn addentry [Spawngroup ID] [NPC ID] [Spawn Chance]",
                    );
                    return;
                }
                let (sg, npc, chance) = (n1(2), n1(3), n1(4));
                let ok = self
                    .db
                    .raw_ok(&format!(
                        "INSERT INTO {se_t} (spawngroupID, npcID, chance) VALUES ({sg}, {npc}, {chance})"
                    ))
                    .await
                    .is_some();
                if !ok {
                    self.gm_msg(id, "Failed to add entry to Spawngroup.");
                    return;
                }
                let name = self
                    .db
                    .raw(&format!(
                        "SELECT name FROM {} WHERE id = {npc}",
                        self.db.t("npc_types")
                    ))
                    .await
                    .first()
                    .map(|r| {
                        eq_db_repos::latin1_decode(&crate::chat::clean_mob_name(
                            r[0].as_deref().unwrap_or_default(),
                        ))
                    })
                    .unwrap_or_default();
                self.gm_msg(
                    id,
                    &format!(
                        "{name} ({npc}) added to Spawngroup {sg}, its spawn chance is {chance}%."
                    ),
                );
            }
            1 => {
                // ZoneDatabase::AddSpawnFromSpawnGroup at the GM's position. Fixed vs C++: upstream passes a null NPC
                // and reads its spawngroup id (a crash); the group of argument 2 is used, 1200 s respawn
                let group = n1(2);
                let respawn = 1200;
                let ok = self
                    .db
                    .raw_ok(&format!(
                        "INSERT INTO {s2_t} (zone, version, x, y, z, respawntime, heading, spawngroupID) \
                         VALUES ('{}', {version}, {}, {}, {}, {respawn}, {}, {group})",
                        eq_db_repos::escape(&short),
                        me[0],
                        me[1],
                        me[2],
                        me[3]
                    ))
                    .await
                    .is_some();
                if ok {
                    self.gm_msg(
                        id,
                        &format!("Spawn Added | Added spawn from Spawngroup ID {group}."),
                    );
                }
            }
            2 => {
                if args != 2 || !sep.is_number(2) {
                    self.gm_msg(id, "Usage: #advnpcspawn clearbox [Spawngroup ID]");
                    return;
                }
                let sg = n1(2);
                let ok = self
                    .db
                    .raw_ok(&format!(
                        "UPDATE {sg_t} SET dist = 0, min_x = 0, max_x = 0, min_y = 0, max_y = 0, delay = 0 WHERE id = {sg}"
                    ))
                    .await
                    .is_some();
                if !ok {
                    self.gm_msg(id, "Failed to clear Spawngroup box.");
                    return;
                }
                for l in [
                    "Delay: 0 Distance: 0.00",
                    "Minimum X: 0.00 Maximum X: 0.00",
                    "Minimum Y: 0.00 Maximum Y: 0.00",
                ] {
                    self.gm_msg(id, &format!("Spawngroup {sg} Roambox Cleared | {l}"));
                }
            }
            3 => {
                let Some(nid) = self.target_npc(id) else {
                    return;
                };
                let s2 = self.entity.npcs.get(&nid).map_or(0, |n| n.spawn2_id);
                if s2 == 0 {
                    self.gm_msg(id, "Failed to delete spawn because NPC has no Spawn2.");
                    return;
                }
                let ok = self
                    .db
                    .raw_ok(&format!("DELETE FROM {s2_t} WHERE id = {s2}"))
                    .await
                    .is_some();
                if !ok {
                    self.gm_msg(id, "Failed to delete spawn.");
                    return;
                }
                let d = self.npc_desc(nid);
                self.gm_msg(id, &format!("Spawn2 {s2} Deleted | Name: {d}"));
                self.npc_depop(nid, false).await;
            }
            4 => {
                if args != 8 || !(3..=8).all(|i| sep.is_number(i)) {
                    self.gm_msg(
                        id,
                        "Usage: #advnpcspawn editbox [Spawngroup ID] [Distance] [Minimum X] [Maximum X] [Minimum Y] [Maximum Y] [Delay]",
                    );
                    return;
                }
                let sg = n1(2);
                let (dist, minx, maxx, miny, maxy) = (f(3), f(4), f(5), f(6), f(7));
                let delay = to_int(&sep.a(8));
                let ok = self
                    .db
                    .raw_ok(&format!(
                        "UPDATE {sg_t} SET dist = {dist:.2}, min_x = {minx:.2}, max_x = {maxx:.2}, max_y = {maxy:.2}, \
                         min_y = {miny:.2}, delay = {delay} WHERE id = {sg}"
                    ))
                    .await
                    .is_some();
                if !ok {
                    self.gm_msg(id, "Failed to edit Spawngroup box.");
                    return;
                }
                for l in [
                    format!("Delay: {delay} Distance: {dist:.2}"),
                    format!("Minimum X: {minx:.2} Maximum X: {maxx:.2}"),
                    format!("Minimum Y: {miny:.2} Maximum Y: {maxy:.2}"),
                ] {
                    self.gm_msg(id, &format!("Spawngroup {sg} Roambox Edited | {l}"));
                }
            }
            5 => {
                if args < 2 || !sep.is_number(2) {
                    self.gm_msg(
                        id,
                        "Usage: #advnpcspawn editrespawn [Respawn Timer] [Variance]",
                    );
                    return;
                }
                let Some(nid) = self.target_npc(id) else {
                    return;
                };
                let s2 = self.entity.npcs.get(&nid).map_or(0, |n| n.spawn2_id);
                let live = self.zone.as_ref().and_then(|z| {
                    z.spawns
                        .spawn2_list
                        .iter()
                        .find(|s| s.spawn2_id == s2)
                        .map(|s| s.variance)
                });
                let (true, Some(old_variance)) = (s2 != 0, live) else {
                    self.gm_msg(id, "Failed to edit respawn because NPC has no Spawn2.");
                    return;
                };
                let timer = n1(2);
                let variance = if sep.is_number(3) {
                    n1(3)
                } else {
                    old_variance
                };
                let ok = self
                    .db
                    .raw_ok(&format!(
                        "UPDATE {s2_t} SET respawntime = {timer}, variance = {variance} WHERE id = {s2}"
                    ))
                    .await
                    .is_some();
                if !ok {
                    self.gm_msg(id, "Failed to edit respawn.");
                    return;
                }
                let d = self.npc_desc(nid);
                self.gm_msg(
                    id,
                    &format!(
                        "Spawn2 {s2} Respawn Modified | Name: {d} Respawn Timer: {timer} Variance: {variance}"
                    ),
                );
                if let Some(z) = self.zone.as_mut()
                    && let Some(s) = z.spawns.spawn2_list.iter_mut().find(|s| s.spawn2_id == s2)
                {
                    s.respawn_time = timer;
                    s.variance = variance;
                }
            }
            6 => {
                if args < 2 {
                    self.gm_msg(
                        id,
                        "Usage: #advncspawn makegroup [Spawn Group Name] [Spawn Limit] [Distance] [Minimum X] [Maximum X] [Minimum Y] [Maximum Y] [Delay]",
                    );
                    return;
                }
                let name = sep.a(2);
                let opt = |i: usize| if sep.is_number(i) { f(i) } else { 0.0 };
                let limit = if sep.is_number(3) {
                    to_int(&sep.a(3))
                } else {
                    0
                };
                let (dist, minx, maxx, miny, maxy) = (opt(4), opt(5), opt(6), opt(7), opt(8));
                let delay = if sep.is_number(9) {
                    to_int(&sep.a(9))
                } else {
                    0
                };
                let ok = self
                    .db
                    .raw_ok(&format!(
                        "INSERT INTO {sg_t} (name, spawn_limit, dist, min_x, max_x, min_y, max_y, delay) \
                         VALUES ('{}', {limit}, {dist:.2}, {minx:.2}, {maxx:.2}, {miny:.2}, {maxy:.2}, {delay})",
                        eq_db_repos::escape(&name)
                    ))
                    .await
                    .is_some();
                if !ok {
                    self.gm_msg(id, "Failed to make Spawngroup.");
                    return;
                }
                let sg = self
                    .scalar(format!(
                        "SELECT id FROM {sg_t} WHERE `name` = '{}' ORDER BY id DESC LIMIT 1",
                        eq_db_repos::escape(&name)
                    ))
                    .await;
                for l in [
                    format!("Name: {name} Spawn Limit: {limit}"),
                    format!("Delay: {delay} Distance: {dist:.2}"),
                    format!("Minimum X: {minx:.2} Maximum X: {maxx:.2}"),
                    format!("Minimum Y: {miny:.2} Maximum Y: {maxy:.2}"),
                ] {
                    self.gm_msg(id, &format!("Spawngroup {sg} Created | {l}"));
                }
            }
            7 => {
                let Some(nid) = self.target_npc(id) else {
                    return;
                };
                let Some(n) = self.entity.npcs.get(&nid) else {
                    return;
                };
                let name =
                    String::from_utf8_lossy(&crate::npc::remove_numbers(&n.name)).into_owned();
                // ZoneDatabase::AddNPCTypes: an npc_types row from the target NPC
                let row = eq_db_repos::tables::npc_types::NpcTypes {
                    name: name.clone(),
                    level: n.level,
                    race: n.race,
                    class_: n.class_,
                    hp: n.max_hp,
                    gender: n.gender,
                    texture: n.texture,
                    helmtexture: n.helmtexture,
                    size: n.size,
                    loottable_id: n.npc_type.loottable_id,
                    merchant_id: n.npc_type.merchanttype,
                    face: u32::from(n.npc_type.luclinface),
                    runspeed: n.npc_type.runspeed,
                    prim_melee_type: 28,
                    sec_melee_type: 28,
                    npc_tint_id: n.npc_type.m_npc_tint_id as u16,
                    ..Default::default()
                };
                let db = self.db.clone();
                let r = async {
                    let mut c = db.conn().await?;
                    db.repo::<eq_db_repos::tables::npc_types::NpcTypes>()
                        .insert_one(&mut c, row)
                        .await
                }
                .await;
                match r {
                    Ok(e) if e.id != 0 => {
                        self.gm_msg(id, &format!("NPC Created | ID: {} Name: {name}", e.id));
                        self.gm_msg(id, "Created a new NPC.");
                    }
                    _ => {}
                }
            }
            8 => {
                let Some(nid) = self.target_npc(id) else {
                    return;
                };
                let s2 = self.entity.npcs.get(&nid).map_or(0, |n| n.spawn2_id);
                if s2 == 0 {
                    self.gm_msg(id, "Failed to move spawn because NPC has no Spawn2.");
                    return;
                }
                let ok = self
                    .db
                    .raw_ok(&format!(
                        "UPDATE {s2_t} SET x = {:.2}, y = {:.2}, z = {:.2}, heading = {:.2} WHERE id = {s2}",
                        me[0], me[1], me[2], me[3]
                    ))
                    .await
                    .is_some();
                if !ok {
                    self.gm_msg(id, "Failed to move spawn.");
                    return;
                }
                let d = self.npc_desc(nid);
                self.gm_msg(id, &format!("Spawn2 {s2} Moved | Name: {d}"));
                self.gm_msg(
                    id,
                    &format!(
                        "Spawn2 {s2} Moved | XYZ: {}, {}, {} Heading: {}",
                        me[0], me[1], me[2], me[3]
                    ),
                );
                self.gm_move_npc(nid, me);
            }
            _ => {
                if args != 2 || !sep.is_number(2) {
                    self.gm_msg(id, "Usage: #advnpcspawn setversion [Version]");
                    return;
                }
                let Some(nid) = self.target_npc(id) else {
                    return;
                };
                let sg = self.entity.npcs.get(&nid).map_or(0, |n| n.spawn_group_id);
                let v = n1(2);
                let ok = self
                    .db
                    .raw_ok(&format!(
                        "UPDATE {s2_t} SET version = {v} WHERE spawngroupID = {sg}"
                    ))
                    .await
                    .is_some();
                if !ok {
                    self.gm_msg(id, "Failed to set version.");
                    return;
                }
                let d = self.npc_desc(nid);
                self.gm_msg(
                    id,
                    &format!("Spawngroup {sg} Version Modified | Name: {d} Version: {v}"),
                );
                self.npc_depop(nid, false).await;
            }
        }
    }
}
