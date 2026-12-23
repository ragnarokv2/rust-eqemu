//! #show sub commands of zone/gm_commands/show/*.cpp (upstream 1d9cb5c): timers, flags, xtargets,
//! content_flags, version, uptime. Dispatched from `run_sub_rest`.

use crate::Server;
use crate::gmcmd::{Sep, to_int};
use crate::gmcmd_cmds::Tgt;
use crate::strings::seconds_to_time;

fn cell(s: &str) -> String {
    s.to_string()
}

impl Server {
    pub(crate) async fn run_sub_rest3(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "SetTitle" => self.set_title_cmd(id, sep, false).await,
            "SetTitleSuffix" => self.set_title_cmd(id, sep, true).await,
            "ShowTimers" => self.show_timers(id),
            "ShowFlags" => self.show_flags(id),
            "ShowXTargets" => self.show_xtargets(id, sep),
            "ShowContentFlags" => self.show_content_flags(id),
            "ShowVersion" => self.show_version(id),
            "ShowUptime" => self.show_uptime(id, sep),
            _ => return false,
        }
        true
    }

    /// the caller's client target, else the caller
    fn show_client_target(&self, id: u16) -> u16 {
        match self.gm_target(id) {
            Some(Tgt::Client(t)) => t,
            _ => id,
        }
    }

    fn show_timers(&mut self, id: u16) {
        let t = self.show_client_target(id);
        let now = crate::unix_now() as u32;
        let Some(c) = self.entity.clients.get(&t) else {
            return;
        };
        let l = c.ptimers.range(0, u32::MAX);
        if l.is_empty() {
            let who = self.target_desc(id, Tgt::Client(t), true);
            self.gm_msg(
                id,
                &format!(
                    "{who} {} no recast timers.",
                    if id == t { "have" } else { "has" }
                ),
            );
            return;
        }
        let mut rows = vec![vec![cell("Timer ID"), cell("Remaining Time")]];
        for (ty, _) in l {
            let left = c.ptimers.remaining(ty, now);
            if left != 0 {
                rows.push(vec![ty.to_string(), seconds_to_time(i64::from(left))]);
            }
        }
        // TargetDescriptionType::UCSelf: "Yourself"
        let who = if id == t {
            "Yourself".to_string()
        } else {
            self.target_desc(id, Tgt::Client(t), false)
        };
        self.send_popup(id, &format!("Recast Timers for {who}"), &Self::table(&rows));
    }

    /// Client::SendZoneFlagInfo(to)
    fn show_flags(&mut self, id: u16) {
        let t = self.show_client_target(id);
        self.send_zone_flag_info(t, id);
    }

    /// Client::SendZoneFlagInfo: the flags of client `t`, told to client `id`
    pub(crate) fn send_zone_flag_info(&mut self, t: u16, id: u16) {
        let mut flags: Vec<u32> = self
            .entity
            .clients
            .get(&t)
            .map(|c| c.zone_flags.iter().copied().collect())
            .unwrap_or_default();
        flags.sort_unstable();
        let you = self.target_desc(id, Tgt::Client(t), true);
        let has = if id == t { "have" } else { "has" };
        if flags.is_empty() {
            self.gm_msg(id, &format!("{you} {has} no zone flags."));
            return;
        }
        self.gm_msg(id, &format!("{you} {has} the following zone flags:"));
        let mut count = 0u32;
        for zone_id in flags {
            let n = count + 1;
            if let Some(z) = self.store.zone_with_fallback(&self.rules, zone_id, 0) {
                let need = if z.flag_needed.is_empty() {
                    String::new()
                } else {
                    format!(" Flag Required: {}", z.flag_needed)
                };
                let line = format!(
                    "Flag {n} | Zone: {} ({}) ID: {zone_id}{need}",
                    z.long_name, z.short_name
                );
                self.gm_msg(id, &line);
                count += 1;
            }
        }
        let d = self.target_desc(id, Tgt::Client(t), false);
        self.gm_msg(
            id,
            &format!(
                "{count} Zone flag{} found for {d}.",
                if count != 1 { "s" } else { "" }
            ),
        );
    }

    fn show_xtargets(&mut self, id: u16, sep: &Sep) {
        use crate::xtargets::HARDCAP;
        let t = self.show_client_target(id);
        if sep.argnum < 2 || !sep.is_number(2) {
            let Some(c) = self.entity.clients.get(&t) else {
                return;
            };
            let lines: Vec<String> =
                c.xt.slots
                    .iter()
                    .take(usize::from(c.xt.max))
                    .enumerate()
                    .map(|(i, s)| {
                        let name = if s.name.is_empty() {
                            "No Name".to_string()
                        } else {
                            String::from_utf8_lossy(&s.name).into_owned()
                        };
                        format!(
                            "xtarget slot [{i}] type [{}] ID [{}] name [{name}]",
                            s.kind, s.id
                        )
                    })
                    .collect();
            for l in lines {
                self.gm_msg(id, &l);
            }
            // the XTargetAutoMgr lines (a heap address and the auto haters) are not shown
            return;
        }
        let new_max = to_int(&sep.a(2)) as u8;
        if !(5..=HARDCAP as u8).contains(&new_max) {
            self.gm_msg(
                id,
                &format!("Number of XTargets must be between 5 and {HARDCAP}."),
            );
            return;
        }
        // Client::SetMaxXTargets: the slots above the new maximum go back to Auto, the client is told
        if let Some(c) = self.cl(t) {
            c.xt.max = new_max;
            for s in c.xt.slots.iter_mut().skip(usize::from(new_max)) {
                *s = Default::default();
            }
            let mut p = u32::from(new_max).to_le_bytes().to_vec();
            p.extend(0u32.to_le_bytes());
            c.queue(eq_rof2::ops::OP_XTargetResponse, p);
        }
        let d = self.target_desc(id, Tgt::Client(t), false);
        self.gm_msg(
            id,
            &format!("Max number of XTargets set to {new_max} for {d}."),
        );
    }

    fn show_content_flags(&mut self, id: u16) {
        let mut rows = vec![vec![cell("id"), cell("flag_name"), cell("enabled")]];
        for f in &self.content.content_flags {
            let on = if f.enabled != 0 {
                "<c \"#4E9258\">yes</c>"
            } else {
                "<c \"#FF0000\">no</c>"
            };
            rows.push(vec![f.id.to_string(), f.flag_name.clone(), on.to_string()]);
        }
        self.send_popup(id, "Server Content Flag Settings", &Self::table(&rows));
    }

    fn show_version(&mut self, id: u16) {
        let rows = vec![
            vec![cell("Version"), env!("CARGO_PKG_VERSION").to_string()],
            vec![cell("Compiled"), cell("rust-zone")],
        ];
        self.send_popup(id, "Server Version", &Self::table(&rows));
    }

    /// ServerUptime_Struct { adminname[64], zoneserverid u32 }
    fn show_uptime(&mut self, id: u16, sep: &Sep) {
        let who = self
            .entity
            .clients
            .get(&id)
            .map(|c| String::from_utf8_lossy(&c.name).into_owned())
            .unwrap_or_default();
        let mut p = vec![0u8; 68];
        let b = eq_db_repos::latin1_encode(&who);
        let n = b.len().min(63);
        p[..n].copy_from_slice(&b[..n]);
        if sep.is_number(2) && to_int(&sep.a(2)) > 0 {
            p[64..68].copy_from_slice(&(to_int(&sep.a(2)) as u32).to_le_bytes());
        }
        self.world.send(crate::worldops::OP_UPTIME, &p);
    }
}

impl Server {
    /// #set title / #set title_suffix (SetTitle, SetTitleSuffix); TitleManager::CreateNewPlayerTitle and
    /// CreateNewPlayerSuffix add the `titles` row when the owner has none. The world is not told to
    /// reload titles: this zone reads the rows when a client asks.
    async fn set_title_cmd(&mut self, id: u16, sep: &Sep, suffix: bool) {
        let word = if suffix { "title_suffix" } else { "title" };
        let (what, whats) = if suffix {
            ("Title suffix", "title suffix")
        } else {
            ("Title", "title")
        };
        let need = if suffix { 1 } else { 2 };
        if sep.argnum < need {
            self.gm_msg(id, &format!("Usage: #set {word} [{what}]"));
            self.gm_msg(id, "Note: Use \"-1\" to remove title.");
            return;
        }
        let raw = sep.plus(2);
        let is_remove = raw.eq_ignore_ascii_case("-1");
        let mut text = if is_remove { String::new() } else { raw };
        let t = self.show_client_target(id);
        if text.len() > 31 {
            self.gm_msg(id, &format!("{what} must be 31 characters or less."));
            return;
        }
        text = text.replace('_', " ");
        if is_remove {
            self.set_title(t, "", suffix);
        } else if !text.is_empty() {
            self.set_title(t, &text, suffix);
            if !self.create_player_title_row(t, &text, suffix).await {
                self.gm_msg(
                    id,
                    "That failed: the database could not be written. See the server log.",
                );
                return;
            }
        }
        self.client_save(t, 0).await;
        let d = self.target_desc(id, Tgt::Client(t), false);
        let tail = if is_remove {
            ".".to_string()
        } else {
            format!(" to '{text}'.")
        };
        self.gm_msg(
            id,
            &format!(
                "{what} has been {}{} for {d}{tail}",
                if is_remove { "removed" } else { "changed" },
                if is_remove { "" } else { " and saved" },
            ),
        );
        let _ = whats;
    }

    /// The `titles` row that keeps the title for the character: false when it could not be written.
    async fn create_player_title_row(&mut self, t: u16, text: &str, suffix: bool) -> bool {
        use eq_db_repos::tables::titles::Titles;
        let Some(cid) = self.entity.clients.get(&t).map(|c| c.character_id) else {
            return true;
        };
        // (no database at all, as in the unit tests: there is nothing to write)
        if self.db.is_none() {
            return true;
        }
        let col = if suffix { "suffix" } else { "prefix" };
        let filter = format!(
            "`char_id` = {cid} AND `{col}` = '{}'",
            crate::gmcmd_cmds::escape(text)
        );
        let e = Titles {
            char_id: cid as i32,
            prefix: if suffix {
                String::new()
            } else {
                text.to_string()
            },
            suffix: if suffix {
                text.to_string()
            } else {
                String::new()
            },
            ..Titles::default()
        };
        let db = self.db.clone();
        let written = async {
            let mut conn = db.conn().await?;
            let repo = db.repo::<Titles>();
            if repo.get_where(&mut conn, &filter).await?.is_empty() {
                repo.insert_one(&mut conn, e).await?;
            }
            Ok::<(), mysql_async::Error>(())
        }
        .await;
        crate::db::ok(written.map(Some), "CreateNewPlayerTitle").is_some()
    }
}

#[cfg(test)]
mod tests {
    use crate::gmcmd_rest::tests::{gm, run};

    #[tokio::test]
    async fn show_flags_timers_and_xtargets() {
        let (mut s, a, _) = gm();
        assert_eq!(
            run(&mut s, a, "#show flags").await,
            ["You have no zone flags."]
        );
        assert_eq!(
            run(&mut s, a, "#show timers").await,
            ["You have no recast timers."]
        );
        assert_eq!(
            run(&mut s, a, "#show xtargets 3").await,
            ["Number of XTargets must be between 5 and 20."]
        );
        assert_eq!(
            run(&mut s, a, "#show xtargets 10").await,
            ["Max number of XTargets set to 10 for yourself."]
        );
        assert_eq!(s.entity.clients[&a].xt.max, 10);
        let l = run(&mut s, a, "#show xtargets").await;
        assert_eq!(l.len(), 10);
        assert!(l[0].starts_with("xtarget slot [0] type ["), "{l:?}");
        s.entity.clients.get_mut(&a).unwrap().zone_flags.insert(2);
        let l = run(&mut s, a, "#show flags").await;
        assert_eq!(l[0], "You have the following zone flags:");
        assert!(l.last().unwrap().ends_with("found for yourself."), "{l:?}");
    }

    #[tokio::test]
    async fn set_title_usage_remove_and_length() {
        let (mut s, a, _) = gm();
        assert_eq!(
            run(&mut s, a, "#set title").await,
            [
                "Usage: #set title [Title]",
                "Note: Use \"-1\" to remove title."
            ]
        );
        assert_eq!(
            run(&mut s, a, "#set title -1").await,
            ["Title has been removed for yourself."]
        );
        let long = "x".repeat(32);
        assert_eq!(
            run(&mut s, a, &format!("#set title {long}")).await,
            ["Title must be 31 characters or less."]
        );
        assert_eq!(
            run(&mut s, a, "#set title_suffix -1").await,
            ["Title suffix has been removed for yourself."]
        );
    }
}
