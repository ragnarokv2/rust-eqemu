use super::*;

impl Server {
    /// #evolvingitems item [item id] | target. Fixed vs C++: `GetTimers().at("evolve")` throws for an item that
    /// has no evolve timer (an item id that is not an evolving item); it prints `false` and 0 here.
    pub(crate) fn cmd_evolvingitems(&mut self, id: u16, sep: &Sep) {
        let usage = |s: &mut Self| {
            s.gm_msg(
                id,
                "#evolve item item_id (Shows evolve values within the iteminstance)",
            );
            s.gm_msg(
                id,
                "#evolve target (Shows evolve values within the target's cache - Must have a player target selected.)",
            );
        };
        let sub = sep.a(1).to_ascii_lowercase();
        if sep.argnum == 0 || (sub != "item" && sub != "target") {
            usage(self);
            return;
        }
        let t = match self.gm_target(id) {
            Some(Tgt::Client(t)) => t,
            _ => id,
        };
        let yes = |b: bool| if b { "Yes" } else { "No" };
        let timer_lines = |inst: &crate::item_instance::ItemInstance| {
            let (on, left) = inst
                .evolve_timer
                .as_ref()
                .map_or((false, 0), |t| (t.enabled(), t.remaining()));
            [format!("Timer | {on}"), format!("Timer Remaining | {left}")]
        };
        let yellow = crate::inventory::chat_color::YELLOW;
        let mut out: Vec<(u32, String)> = vec![];
        if sub == "target" {
            if sep.argnum > 1 {
                self.gm_msg(id, "Usage: #evolve target");
                return;
            }
            let Some(c) = self.entity.clients.get(&t) else {
                return;
            };
            for (title, map) in [
                ("Worn Items", &c.items.inv.worn),
                ("Personal Items", &c.items.inv.inv),
            ] {
                out.push((crate::inventory::chat_color::RED, title.to_string()));
                for inst in map.values().filter(|i| i.item.EvolvingItem != 0) {
                    let detail = crate::evolving_items::with_cache(|c| {
                        c.get(&inst.id())
                            .map(|d| (d.required_amount, d.r#type, d.sub_type.clone()))
                    })
                    .unwrap_or_default();
                    let e = &inst.evolving;
                    let mut lines = vec![
                        format!("Evolving Items | {}", inst.id()),
                        format!("Unique ID | {}", e.id),
                        format!("Final Item ID | {}", e.final_item_id),
                        format!("Activated | {}", yes(e.activated)),
                        format!("Equipped | {}", yes(e.equipped)),
                        format!("Current Amount | {}", e.current_amount),
                        format!("Required Amount | {}", detail.0),
                        format!("Progression (%) | {:.2}", e.progression),
                        format!("Type | {}", detail.1),
                        format!("Subtype | {}", detail.2),
                    ];
                    lines.extend(timer_lines(inst));
                    out.extend(lines.into_iter().map(|l| (yellow, l)));
                }
            }
        } else if sep.argnum > 2 {
            self.gm_msg(id, "Usage: #evolve item item_id");
            return;
        } else if sep.is_number(2) {
            let item_id = to_int(&sep.a(2)) as u32;
            let Some(c) = self.entity.clients.get(&id) else {
                return;
            };
            let slot = c.items.inv.has_item(item_id, 0, 0xFF);
            match c.items.inv.get(slot) {
                Some(inst) => {
                    let e = &inst.evolving;
                    let mut lines = vec![
                        format!("Evolving Items | {}", inst.id()),
                        format!("Slot | {slot}"),
                        format!("Activated | {}", yes(e.activated)),
                        format!("Equipped | {}", yes(e.equipped)),
                        format!("Unique ID | {}", e.id),
                        format!("Progression (%) | {:.2}", e.progression),
                    ];
                    lines.extend(timer_lines(inst));
                    out.extend(lines.into_iter().map(|l| (yellow, l)));
                }
                None => out.push((
                    crate::inventory::chat_color::RED,
                    format!("Item {item_id} could not be found in your inventory."),
                )),
            }
        } else {
            usage(self);
            return;
        }
        if let Some(c) = self.cl(id) {
            for (color, l) in out {
                c.message(color, &l);
            }
        }
    }
}

/// Client::InterrogateInventory_error: the shape rules of the in-memory item tree, by the head slot and depth
fn interrogate_error(
    head: i16,
    index: i16,
    inst: Option<&crate::item_instance::ItemInstance>,
    parent: Option<&crate::item_instance::ItemInstance>,
    depth: u32,
) -> bool {
    use crate::inventory_profile::{invbag, invslot};
    use crate::item_data::ItemDataExt;
    let within = |v: i16, a: i16, b: i16| v >= a && v <= b;
    let is_aug = |i: &crate::item_instance::ItemInstance| { i.item.AugType } > 0;
    if within(head, invslot::EQUIPMENT_BEGIN, invslot::EQUIPMENT_END)
        || within(head, invslot::TRIBUTE_BEGIN, invslot::TRIBUTE_END)
        || within(
            head,
            invslot::GUILD_TRIBUTE_BEGIN,
            invslot::GUILD_TRIBUTE_END,
        )
        || within(head, invslot::WORLD_BEGIN, invslot::WORLD_END)
        || within(head, invbag::CURSOR_BAG_BEGIN, invbag::CURSOR_BAG_END)
    {
        match depth {
            0 => inst.is_none(),
            1 => match (parent, inst) {
                (Some(p), Some(_)) => {
                    !p.is_class_common() || index > crate::inventory_profile::invaug::SOCKET_END
                }
                _ => true,
            },
            _ => true,
        }
    } else if within(head, invslot::GENERAL_BEGIN, invslot::GENERAL_END)
        || head == invslot::slotCursor
        || within(head, invslot::BANK_BEGIN, invslot::BANK_END)
        || within(head, invslot::SHARED_BANK_BEGIN, invslot::SHARED_BANK_END)
        || within(head, invslot::TRADE_BEGIN, invslot::TRADE_END)
    {
        match depth {
            0 => inst.is_none(),
            1 => {
                let (Some(p), Some(i)) = (parent, inst) else {
                    return true;
                };
                if p.is_class_bag() {
                    return false;
                }
                // EQ::ItemInstance::IsClassBook
                if p.item.is_class_book() {
                    return true;
                }
                p.is_class_common()
                    && (!is_aug(i) || index > crate::inventory_profile::invaug::SOCKET_END)
            }
            2 => {
                let (Some(p), Some(i)) = (parent, inst) else {
                    return true;
                };
                if p.is_class_bag() || p.item.is_class_book() {
                    return true;
                }
                p.is_class_common()
                    && (!is_aug(i) || index > crate::inventory_profile::invaug::SOCKET_END)
            }
            _ => true,
        }
    } else {
        true
    }
}

impl Server {
    /// #interrogateinv [log] [silent]: Client::InterrogateInventory over the in-memory item tree of the GM or the
    /// targeted player. Not ported: the world-container items of an open tradeskill object, the tribute and guild
    /// tribute slots (not kept in the inventory map), the per-client interrogation flag (always FALSE; the command
    /// never trips it), the log file lines (the error log gets one line).
    pub(crate) fn cmd_interrogateinv(&mut self, id: u16, sep: &Sep) {
        use crate::inventory_profile::{invbag, invslot};
        if sep.a(1).eq_ignore_ascii_case("help") {
            self.gm_msg(id, "Usage: #interrogateinv [log] [silent]");
            self.gm_msg(
                id,
                "  Displays your or your Player target inventory's current in-memory nested storage references",
            );
            self.gm_msg(id, "  [log] - Logs interrogation to file");
            self.gm_msg(
                id,
                "  [silent] - Omits the in-game message portion of the interrogation",
            );
        }
        let t = match self.gm_target(id) {
            None => id,
            Some(Tgt::Client(t)) => t,
            Some(_) => {
                self.gm_msg(id, "Use of this command is limited to Client entities");
                return;
            }
        };
        let log = sep.a(1).eq_ignore_ascii_case("log");
        let silent = sep.a(2).eq_ignore_ascii_case("silent");
        let Some(c) = self.entity.clients.get(&t) else {
            return;
        };
        let inv = &c.items.inv;
        let mut map: std::collections::BTreeMap<i16, &crate::item_instance::ItemInstance> =
            Default::default();
        for (a, b) in [
            (invslot::POSSESSIONS_BEGIN, invslot::POSSESSIONS_END),
            (invslot::BANK_BEGIN, invslot::BANK_END),
            (invslot::SHARED_BANK_BEGIN, invslot::SHARED_BANK_END),
            (invslot::TRADE_BEGIN, invslot::TRADE_END),
        ] {
            for s in a..=b {
                if let Some(i) = inv.get(s) {
                    map.insert(s, i);
                }
            }
        }
        for (limbo, i) in inv.cursor.iter().enumerate().skip(1) {
            map.insert(invbag::CURSOR_BAG_BEGIN + limbo as i16, i);
        }
        #[allow(clippy::too_many_arguments)]
        fn walk<'a>(
            report: bool,
            out: &mut Vec<String>,
            error: &mut bool,
            head: i16,
            index: i16,
            inst: &'a crate::item_instance::ItemInstance,
            parent: Option<&'a crate::item_instance::ItemInstance>,
            depth: u32,
        ) {
            if depth >= 10 {
                return;
            }
            let bad = interrogate_error(head, index, Some(inst), parent, depth);
            if !report {
                if bad {
                    *error = true;
                    return;
                }
            } else {
                let name = |i: &crate::item_instance::ItemInstance| {
                    format!(
                        "{} (id: {}, cls: {}, aug_t: {})",
                        eq_db_repos::latin1_decode(&crate::pod::cstr(&i.item.Name)),
                        { i.item.ID },
                        { i.item.ItemClass },
                        { i.item.AugType }
                    )
                };
                let p = parent.map_or("NONE".to_string(), |p| {
                    format!("{}, index: {index}", name(p))
                });
                out.push(format!(
                    "{head}:{depth} - inst: {} - parent: {p}{}",
                    name(inst),
                    if bad { " [ERROR]" } else { "" }
                ));
            }
            for (sub, it) in &inst.contents {
                walk(
                    report,
                    out,
                    error,
                    head,
                    i16::from(*sub),
                    it,
                    Some(inst),
                    depth + 1,
                );
                if !report && *error {
                    return;
                }
            }
        }
        let mut error = false;
        let mut sink = vec![];
        for (head, inst) in &map {
            walk(false, &mut sink, &mut error, *head, -1, inst, None, 0);
            if error {
                break;
            }
        }
        let mut report = vec![];
        for (head, inst) in &map {
            walk(true, &mut report, &mut error, *head, -1, inst, None, 0);
        }
        let me = eq_db_repos::latin1_decode(&self.entity.clients[&id].name);
        let target = eq_db_repos::latin1_decode(&self.entity.clients[&t].name);
        let flag = if error { "TRUE" } else { "FALSE" };
        if log {
            crate::log!(
                Error,
                "Client::InterrogateInventory() called for [{target}] by [{me}] with an error state of [{flag}]"
            );
        }
        // Client::InterrogateInventory: the headers are Chat::Default (1), each item line Chat::Gray (6)
        let say = |s: &mut Self, color: u32, m: &str| {
            if let Some(c) = s.cl(id) {
                c.message(color, m);
            }
        };
        if !silent {
            say(
                self,
                1,
                &format!(
                    "--- Inventory Interrogation Report for {target} (requested by: {me}, error state: {flag}) ---"
                ),
            );
            for l in &report {
                say(self, 6, l);
            }
        }
        if error && let Some(c) = self.cl(t) {
            c.message(
                crate::inventory::chat_color::RED,
                "An error has been discovered in your inventory!",
            );
            c.message(
                crate::inventory::chat_color::RED,
                "Do not log out, zone or re-arrange items until this",
            );
            c.message(
                crate::inventory::chat_color::RED,
                "issue has been resolved or item loss may occur!",
            );
        }
        if !silent {
            say(self, 1, "Target interrogation flag: FALSE");
            say(self, 1, "--- End of Interrogation Report ---");
        }
    }
}

impl Server {
    /// #invsnapshot help|gcount|gclear|capture|count|clear|list|parse|compare|restore over `inventory_snapshots`.
    /// Kept C++ quirk: the two `compare` queries join on columns that do not exist (`slot_id` on the snapshot table,
    /// `slotid` on the inventory), so the SQL fails, is logged, and the comparison lists nothing.
    pub(crate) async fn cmd_invsnapshot(&mut self, id: u16, sep: &Sep) {
        let sub = sep.a(1);
        if sep.argnum == 0 || sub == "help" {
            let rows: [(&str, &str, &str); 9] = [
                ("#FFFF00", "help", "this menu"),
                (
                    "#00FF00",
                    "capture",
                    "takes snapshot of character inventory",
                ),
                ("#00FF00", "gcount", "returns global snapshot count"),
                (
                    "#00FF00",
                    "gclear",
                    "delete all snapshots - rule<br>delete all snapshots - now",
                ),
                ("#00FF00", "count", "returns character snapshot count"),
                (
                    "#00FF00",
                    "clear",
                    "delete character snapshots - rule<br>delete character snapshots - now",
                ),
                (
                    "#00FF00",
                    "list",
                    "lists entry ids for current character<br>limits to count",
                ),
                ("#00FF00", "parse", "displays slots and items in snapshot"),
                ("#00FF00", "compare", "compares inventory against snapshot"),
            ];
            let mut text = String::from(
                "<table><tr><td><c \"#FFFFFF\">Usage:</td><td></td>\
                 <td>#invsnapshot arguments<br>(<c \"#00FF00\">required <c \"#FFFF00\">optional<c \"#FFFFFF\">)</td></tr>",
            );
            for (color, word, what) in rows {
                let arg = match word {
                    "gclear" | "clear" => "<c \"#FFFF00\"><br>now",
                    "list" => "<br><c \"#FFFF00\">count",
                    "parse" | "compare" => "<c \"#00FF00\">tstmp",
                    _ => "",
                };
                text.push_str(&format!(
                    "<tr><td><c \"{color}\">{word}</td><td>{arg}</td><td><c \"#AAAAAA\">{what}</td></tr>"
                ));
            }
            text.push_str(
                "<tr><td><c \"#00FF00\">restore</td><td><c \"#00FF00\">tstmp</td>\
                 <td><c \"#AAAAAA\">restores slots and items in snapshot</td></tr></table>",
            );
            self.send_popup(id, "Inventory Snapshot Argument Help Menu", &text);
            return;
        }
        let table = self.db.t("inventory_snapshots");
        let now = crate::unix_now();
        let days = i64::from(self.rules.i("Character:InvSnapshotHistoryD"));
        if sub == "gcount" {
            let n = self.scalar(format!("SELECT COUNT(*) FROM {table}")).await;
            self.gm_msg(
                id,
                &format!(
                    "There {} {n} inventory snapshot{}.",
                    if n == 1 { "is" } else { "are" },
                    if n == 1 { "" } else { "s" }
                ),
            );
            return;
        }
        if sub == "gclear" {
            let now_flag = sep.a(2) == "now";
            let cut = if now_flag { now } else { now - days * 86400 };
            if !self
                .gm_write(
                    id,
                    &format!("DELETE FROM {table} WHERE `time_index` <= {cut}"),
                )
                .await
            {
                return;
            }
            self.gm_msg(
                id,
                &if now_flag {
                    "Inventory snapshots cleared using current time.".to_string()
                } else {
                    format!(
                        "Inventory snapshots cleared using RuleI(Character, InvSnapshotHistoryD) ({days} day{}).",
                        if days == 1 { "" } else { "s" }
                    )
                },
            );
            return;
        }
        let Some(Tgt::Client(t)) = self.gm_target(id) else {
            self.gm_msg(id, "Target must be a client.");
            return;
        };
        let (cid, tname) = {
            let Some(c) = self.entity.clients.get(&t) else {
                return;
            };
            (c.character_id, eq_db_repos::latin1_decode(&c.name))
        };
        let interval = self.rules.i("Character:InvSnapshotMinIntervalM");
        let retry = self.rules.i("Character:InvSnapshotMinRetryM");
        let plural = |n: i64| if n == 1 { "" } else { "s" };
        match sub.as_str() {
            "capture" => {
                if !self.gm_saves_written(id).await {
                    return;
                }
                let db = self.db.clone();
                let ok = match db.conn().await {
                    Ok(mut c) => db.save_character_inv_snapshot(&mut c, cid).await.is_ok(),
                    Err(_) => false,
                };
                let m = if ok { interval } else { retry };
                if let Some(c) = self.cl(t) {
                    c.epp.next_invsnapshot_time = (now as u32).wrapping_add(m as u32 * 60);
                }
                self.gm_msg(
                    id,
                    &if ok {
                        format!(
                            "Successful inventory snapshot taken of {tname} - setting next interval for {m} minute{}.",
                            plural(i64::from(m))
                        )
                    } else {
                        format!(
                            "Failed to take inventory snapshot of {tname} - retrying in {m} minute{}.",
                            plural(i64::from(m))
                        )
                    },
                );
            }
            "count" => {
                let n = self
                    .scalar(format!(
                        "SELECT COUNT(*) FROM (SELECT * FROM {table} a WHERE `charid` = {cid} GROUP BY `time_index`) b"
                    ))
                    .await;
                self.gm_msg(
                    id,
                    &format!(
                        "{tname} (id: {cid}) has {n} inventory snapshot{}.",
                        plural(n)
                    ),
                );
            }
            "clear" => {
                let now_flag = sep.a(2) == "now";
                let cut = if now_flag { now } else { now - days * 86400 };
                if !self
                    .gm_write(
                        id,
                        &format!(
                            "DELETE FROM {table} WHERE `charid` = {cid} AND `time_index` <= {cut}"
                        ),
                    )
                    .await
                {
                    return;
                }
                self.gm_msg(
                    id,
                    &if now_flag {
                        format!("{tname}'s (id: {cid}) inventory snapshots cleared using current time.")
                    } else {
                        format!(
                            "{tname}'s (id: {cid}) inventory snapshots cleared using RuleI(Character, InvSnapshotHistoryD) ({days} day{}).",
                            plural(days)
                        )
                    },
                );
            }
            "list" => {
                let rows = self
                    .db
                    .raw(&format!(
                        "SELECT `time_index`, COUNT(*) FROM {table} WHERE `charid` = {cid} GROUP BY `time_index` ORDER BY `time_index` DESC"
                    ))
                    .await;
                if rows.is_empty() {
                    self.gm_msg(
                        id,
                        &format!("No inventory snapshots for {tname} (id: {cid})"),
                    );
                    return;
                }
                let mut n: i64 = if sep.is_number(2) {
                    to_int(&sep.a(2))
                } else {
                    0
                };
                if n < 1 || n as usize > rows.len() {
                    n = rows.len() as i64;
                }
                let mut text =
                    String::from("<table><tr><td>Timestamp</td><td>Entry Count</td></tr>");
                for r in rows.iter().take(n as usize) {
                    text.push_str(&format!(
                        "<tr><td>{}</td><td>{}</td></tr>",
                        cell_str(&r[0]),
                        cell_str(&r[1])
                    ));
                }
                text.push_str("</table>");
                self.send_popup(id, &format!("Snapshots for {tname}"), &text);
            }
            "parse" | "compare" | "restore" => {
                if !sep.is_number(2) {
                    self.gm_msg(id, "A timestamp is required to use this option.");
                    return;
                }
                let ts = to_int(&sep.a(2)) as u32;
                let valid = ts != 0
                    && !self
                        .db
                        .raw(&format!(
                            "SELECT * FROM {table} WHERE `charid` = {cid} AND `time_index` = {ts} LIMIT 1"
                        ))
                        .await
                        .is_empty();
                if !valid {
                    self.gm_msg(
                        id,
                        &format!("No inventory snapshots for {tname} (id: {cid}) exist at {ts}."),
                    );
                    return;
                }
                match sub.as_str() {
                    "parse" => self.invsnapshot_parse(id, cid, &tname, ts).await,
                    "compare" => self.invsnapshot_compare(id, cid, &tname, ts).await,
                    _ => {
                        self.invsnapshot_restore(id, t, cid, &tname, ts, interval)
                            .await
                    }
                }
            }
            _ => {}
        }
    }

    async fn invsnapshot_parse(&mut self, id: u16, cid: u32, tname: &str, ts: u32) {
        let rows = self
            .db
            .raw(&format!(
                "SELECT `slotid`, `itemid` FROM {} WHERE `charid` = {cid} AND `time_index` = {ts} ORDER BY `slotid`",
                self.db.t("inventory_snapshots")
            ))
            .await;
        let mut text = String::from("Slot: ItemID - Description<br>");
        for r in &rows {
            let item = to_int(&cell_str(&r[1])) as u32;
            self.load_items(vec![item]).await;
            let name = self.get_item(item).map_or("[error]".to_string(), |i| {
                eq_db_repos::latin1_decode(&crate::pod::cstr(&i.Name))
            });
            let line = format!("{}: {item} - {name}<br>", cell_str(&r[0]));
            if text.len() + line.len() < 4095 {
                text.push_str(&line);
            } else {
                self.gm_msg(id, "Too many snapshot entries to list...");
                break;
            }
        }
        self.send_popup(id, &format!("Snapshot Parse for {tname} @ {ts}"), &text);
    }

    async fn invsnapshot_compare(&mut self, id: u16, cid: u32, tname: &str, ts: u32) {
        let (snap, inv) = (self.db.t("inventory_snapshots"), self.db.t("inventory"));
        let list = |rows: Vec<Vec<Option<Vec<u8>>>>| -> Vec<(i64, u32)> {
            rows.iter()
                .map(|r| (to_int(&cell_str(&r[0])), to_int(&cell_str(&r[1])) as u32))
                .collect()
        };
        // DivergeCharacterInventoryFromInvSnapshot and DivergeCharacterInvSnapshotFromInventory, the SQL as upstream
        let inv_list = list(
            self.db
                .raw(&format!(
                    "SELECT `slotid`, `itemid` FROM `{inv}` WHERE `character_id` = {cid} AND `slotid` NOT IN \
                     (SELECT a.`slotid` FROM `{inv}` a JOIN `{snap}` b USING (`slotid`, `itemid`) \
                      WHERE b.`time_index` = {ts} AND b.`charid` = {cid} AND a.`character_id` = {cid})"
                ))
                .await,
        );
        let snap_list = list(
            self.db
                .raw(&format!(
                    "SELECT slotid, itemid FROM `{snap}` WHERE `time_index` = {ts} AND `charid` = {cid} AND `slotid` NOT IN \
                     (SELECT a.`slotid` FROM `{snap}` a JOIN `{inv}` b USING (`slot_id`, `item_id`) \
                      WHERE a.`time_index` = {ts} AND a.`charid` = {cid} AND b.`character_id` = {cid})"
                ))
                .await,
        );
        let mut text = String::from("Slot: (action) Snapshot -&gt; Inventory<br>");
        let (mut i, mut s) = (0, 0);
        loop {
            let line = match (inv_list.get(i), snap_list.get(s)) {
                (None, None) => break,
                (Some(a), None) => {
                    i += 1;
                    format!("{}: (delete) [empty] -&gt; {}<br>", a.0, a.1)
                }
                (None, Some(b)) => {
                    s += 1;
                    format!("{}: (insert) {} -&gt; [empty]<br>", b.0, b.1)
                }
                (Some(a), Some(b)) if a.0 < b.0 => {
                    i += 1;
                    format!("{}: (delete) [empty] -&gt; {}<br>", a.0, a.1)
                }
                (Some(a), Some(b)) if a.0 > b.0 => {
                    s += 1;
                    format!("{}: (insert) {} -&gt; [empty]<br>", b.0, b.1)
                }
                (Some(a), Some(b)) => {
                    i += 1;
                    s += 1;
                    format!("{}: (replace) {} -&gt; {}<br>", b.0, b.1, a.1)
                }
            };
            if text.len() + line.len() < 4095 {
                text.push_str(&line);
            } else {
                self.gm_msg(id, "Too many comparison entries to list...");
                break;
            }
        }
        self.send_popup(
            id,
            &format!("Snapshot Comparison for {tname} @ {ts}"),
            &text,
        );
    }

    async fn invsnapshot_restore(
        &mut self,
        id: u16,
        t: u16,
        cid: u32,
        tname: &str,
        ts: u32,
        interval: i32,
    ) {
        if !self.gm_saves_written(id).await {
            return;
        }
        let db = self.db.clone();
        let saved = match db.conn().await {
            Ok(mut c) => db.save_character_inv_snapshot(&mut c, cid).await.is_ok(),
            Err(_) => false,
        };
        if !saved {
            self.gm_msg_red26(
                id,
                &format!("Failed to take pre-restore inventory snapshot of {tname} (id: {cid})."),
            );
            return;
        }
        if let Some(c) = self.cl(t) {
            c.epp.next_invsnapshot_time =
                (crate::unix_now() as u32).wrapping_add(interval as u32 * 60);
        }
        let (snap, inv) = (self.db.t("inventory_snapshots"), self.db.t("inventory"));
        let ok = self
            .db
            .raw_ok(&format!("DELETE FROM `{inv}` WHERE `character_id` = {cid}"))
            .await
            .is_some()
            && self
                .db
                .raw_ok(&format!(
                    "INSERT INTO `{inv}` (`character_id`, `slot_id`, `item_id`, `charges`, `color`, `augment_one`, \
                     `augment_two`, `augment_three`, `augment_four`, `augment_five`, `augment_six`, `instnodrop`, \
                     `custom_data`, `ornament_icon`, `ornament_idfile`, `ornament_hero_model`, `guid`) \
                     SELECT `charid`, `slotid`, `itemid`, `charges`, `color`, `augslot1`, `augslot2`, `augslot3`, \
                     `augslot4`, `augslot5`, `augslot6`, `instnodrop`, `custom_data`, `ornamenticon`, \
                     `ornamentidfile`, `ornament_hero_model`, `guid` FROM `{snap}` \
                     WHERE `charid` = {cid} AND `time_index` = {ts}"
                ))
                .await
                .is_some();
        if ok {
            // cannot delete all valid item slots from the client, so it is kicked
            if let Some(c) = self.cl(t) {
                c.world_kick();
            }
            self.gm_msg(
                id,
                &format!("Successfully applied snapshot {ts} to {tname}'s (id: {cid}) inventory."),
            );
        } else {
            self.gm_msg_red26(
                id,
                &format!("Failed to apply snapshot {ts} to {tname}'s (id: {cid}) inventory."),
            );
        }
    }
}

const ITEM_TYPE_AUG_SOLVENT: u8 = 55;
const BAG_TYPE_AUG_SEALER: i32 = 53;
const AUGMENT_RESTRICTED_STRING: u32 = 5480;

impl Server {
    /// `Object::HandleAugmentation(user, AugmentItem_Struct, worldo)`: the augmentation sealer (a world container, or a
    /// sealer bag of the inventory) with the item to augment and the augment or solvent in it. Raises the item
    /// quest events (`EVENT_AUGMENT_ITEM`, `EVENT_AUGMENT_INSERT`, `EVENT_UNAUGMENT_ITEM`, `EVENT_AUGMENT_REMOVE`) and
    /// `EVENT_AUGMENT_INSERT_CLIENT` (item slot -1); a removal has no player event there and its slot is the C++ `slot`
    /// that stays -1.
    pub(crate) async fn handle_augmentation(
        &mut self,
        id: u16,
        container_slot: i32,
        augment_slot: i32,
        world: bool,
    ) {
        use crate::inventory::chat_color::RED;
        let red = |s: &mut Self, m: &str| {
            if let Some(c) = s.cl(id) {
                c.message(RED, m);
            }
        };
        let container = if world {
            self.world_inst(id).cloned()
        } else {
            let alt = self.rules.i("Inventory:AlternateAugmentationSealer");
            let inst = self
                .entity
                .clients
                .get(&id)
                .and_then(|c| c.items.inv.get(container_slot as i16).cloned());
            match inst {
                Some(i)
                    if i.is_class_bag()
                        && (i32::from(i.item.BagType) == BAG_TYPE_AUG_SEALER
                            || i32::from(i.item.BagType) == alt) =>
                {
                    let found = (0..10u8).filter(|s| i.contents.contains_key(s)).count();
                    if found < 2 {
                        red(self, "Error: Too few items in augmentation container.");
                        return;
                    }
                    if found > 2 {
                        red(self, "Error: Too many items in augmentation container.");
                        return;
                    }
                    Some(i)
                }
                _ => None,
            }
        };
        let Some(container) = container else {
            crate::log!(
                Error,
                "Player tried to augment an item without a container set"
            );
            red(self, "Error: This item is not a container!");
            return;
        };
        let (Some(c0), Some(c1)) = (container.contents.get(&0), container.contents.get(&1)) else {
            if !container.contents.contains_key(&0) {
                red(self, "Error: No item in the first slot of sealer.");
            }
            if !container.contents.contains_key(&1) {
                red(self, "Error: No item in the second slot of sealer.");
            }
            return;
        };
        let (mut tobe, with) = match (c0.is_augmentable(), c1.is_augmentable()) {
            (true, false) => (c0.clone(), c1.clone()),
            (false, true) => (c1.clone(), c0.clone()),
            _ => {
                red(
                    self,
                    "Error: There must be 1 augmentable item in the sealer.",
                );
                return;
            }
        };
        if self.rules.b("Inventory:EnforceAugmentRestriction")
            && crate::inventory::is_augment_restricted(tobe.item.ItemType, with.item.AugRestrict)
        {
            if let Some(c) = self.cl(id) {
                c.message_string(RED, AUGMENT_RESTRICTED_STRING);
            }
            return;
        }
        if !self.rules.b("Inventory:AllowMultipleOfSameAugment")
            && tobe.contains_augment_by_id(with.item.ID)
        {
            red(
                self,
                "Error: Cannot put multiple of the same augment in an item.",
            );
            return;
        }
        let mut push: Vec<ItemInstance> = vec![];
        if augment_slot == -1 {
            let allow_invisible = self.rules.b("Items:AugmentItemAllowInvisibleAugments");
            let slot = tobe.available_augment_slot(with.item.AugType as i32, allow_invisible);
            if slot != -1 && tobe.available_wear_slot(with.item.Slots) {
                tobe.put_augment(slot as u8, with.clone());
                if let Some(aug) = tobe.augment(slot as u8).cloned() {
                    self.quest_augment_insert(id, &tobe, &aug, slot as u32, -1);
                }
                push.push(tobe.clone());
            } else {
                red(self, "Error: No available slot for augment.");
                return;
            }
        } else {
            let is_solvent = with.item.ItemType == ITEM_TYPE_AUG_SOLVENT;
            if !is_solvent && with.item.ItemType != 56 {
                crate::log!(
                    Error,
                    "Player tried to remove an augment without a solvent or distiller"
                );
                red(
                    self,
                    "Error: Missing an augmentation solvent or distiller for removing this augment.",
                );
                return;
            }
            let idx = augment_slot as u8;
            if let Some(aug) = tobe.augment(idx)
                && !is_solvent
                && with.item.ID != aug.item.AugDistiller
            {
                crate::log!(
                    Error,
                    "Player tried to safely remove an augment with the wrong distiller"
                );
                red(
                    self,
                    "Error: Wrong augmentation distiller for safely removing this augment.",
                );
                return;
            }
            if let Some(aug) = tobe.augment(idx).cloned() {
                self.quest_augment_remove(id, &tobe, &aug, u32::MAX, -1, is_solvent, false);
            }
            let old = tobe.remove_augment(idx);
            push.push(tobe.clone());
            if !is_solvent && let Some(o) = old {
                push.push(o);
            }
        }
        // the sealer is emptied: the world container clears, an inventory sealer loses its two items
        if world {
            let obj = self.tradeskills.objects.get(&id).map_or(0, |w| w.id);
            self.clear_world_container(id, obj).await;
        } else {
            self.delete_container_items(id, container_slot as i16, &(0..10u8).collect::<Vec<_>>())
                .await;
        }
        // pushed after the deletes, because of lore items
        for i in push {
            self.push_item_on_cursor(id, i, true).await;
        }
    }

    /// #augmentitem: the C++ passes `container_slot` 1000 and `augment_slot` -1, and only acts on an open tradeskill object
    pub(crate) async fn cmd_augmentitem(&mut self, id: u16) {
        if self.tradeskills.objects.contains_key(&id) {
            self.handle_augmentation(id, 1000, -1, true).await;
        }
    }
}
