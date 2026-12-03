//! `Group:` / `Raid:` calls of a script that act (`SplitExp`, `SetLeader`, `CastGroupSpell`).

use crate::Server;

impl Server {
    /// `Group::SplitExp(ExpSource::Quest, exp, other)` / `Raid::SplitExp`: `other` is an NPC (the
    /// con level of the split is against it); any other mob does nothing.
    pub(crate) async fn quest_split_exp(&mut self, raid: bool, id: u32, exp: u64, mob: u16) {
        // the split wants the NPC by reference while it borrows the zone: out of the list for the call
        let Some(npc) = self.entity.npcs.remove(&mob) else {
            return;
        };
        if raid {
            self.split_raid_exp(id, &npc, exp).await;
        } else {
            Box::pin(self.split_group_exp(id, &npc, exp)).await;
        }
        self.entity.npcs.insert(mob, npc);
    }

    /// `Group::SetLeader(mob)`: inline `leader = c` in the C++, the pointer only. shortcut: the zone keeps
    /// the leader by name, so the name changes too (nothing is saved or sent to the clients).
    pub(crate) fn quest_group_set_leader(&mut self, gid: u32, mob: u16) {
        let Some(name) = self
            .entity
            .clients
            .get(&mob)
            .map(|c| String::from_utf8_lossy(&c.name).to_string())
        else {
            return;
        };
        if let Some(g) = self.groups.get_group_mut(gid)
            && g.has_member(&name)
        {
            g.leader_name = name;
        }
    }

    /// `Group::CastGroupSpell(caster, spell)` / `Raid::CastGroupSpell(caster, spell, group)`: the spell lands on
    /// the caster and on every member of the caster's group within the spell's area range (the group's
    /// own range test; the C++ range also adds a bard song bonus and `GetActSpellRange`, not ported).
    /// GROUP_BUFF_PETS is not defined upstream: no pets.
    pub(crate) async fn quest_cast_group_spell(
        &mut self,
        raid: bool,
        id: u32,
        caster: u16,
        spell: u32,
        group: u32,
    ) {
        let Some(entry) = u16::try_from(spell)
            .ok()
            .and_then(|s| self.spells.get(s).cloned())
        else {
            return;
        };
        let Some(cpos) = self.mob_pos(caster) else {
            return;
        };
        let cname = self.name_of(caster);
        let (names, caster_in): (Vec<String>, bool) = if raid {
            self.raids.raids.get(&id).map_or((vec![], false), |r| {
                (
                    r.members
                        .iter()
                        .filter(|m| m.group == group)
                        .map(|m| m.name.clone())
                        .collect(),
                    r.member(&cname).is_some(),
                )
            })
        } else {
            self.groups.get_group(id).map_or((vec![], false), |g| {
                (
                    g.members
                        .iter()
                        .filter(|m| !m.is_merc)
                        .map(|m| m.name.clone())
                        .collect(),
                    g.has_member(&cname),
                )
            })
        };
        if !caster_in {
            return;
        }
        let mut range = entry.aoe_range;
        if range == 0.0 {
            range = entry.range;
        }
        if range == 0.0 {
            range = 10.0;
        }
        let min2 = if raid {
            0.0
        } else {
            entry.min_range * entry.min_range
        };
        let mut targets = vec![];
        targets.push(caster);
        for n in names {
            let Some(t) = self.entity.by_name(n.as_bytes()) else {
                continue;
            };
            if t == caster {
                continue;
            }
            let Some(p) = self.mob_pos(t) else { continue };
            let d2 = (cpos[0] - p[0]).powi(2) + (cpos[1] - p[1]).powi(2) + (cpos[2] - p[2]).powi(2);
            if d2 <= range * range && d2 >= min2 {
                targets.push(t);
            }
        }
        for t in targets {
            self.spell_on_target(caster, t, spell as u16).await;
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn set_leader_changes_the_leader_to_a_member_only() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut ids = vec![];
        for n in [&b"Aaa"[..], b"Bbb", b"Ccc"] {
            let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.name = n.to_vec();
            ids.push(s.entity.add_client(c));
        }
        let mut g = crate::groups::Group::new(9, "Aaa".into());
        g.add_member("Aaa".into(), 1, false);
        g.add_member("Bbb".into(), 2, false);
        s.groups.groups.insert(9, g);
        s.quest_group_set_leader(9, ids[2]);
        assert_eq!(s.groups.get_group(9).unwrap().leader_name, "Aaa");
        s.quest_group_set_leader(9, ids[1]);
        assert_eq!(s.groups.get_group(9).unwrap().leader_name, "Bbb");
    }
}
