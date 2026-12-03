//! #show inventory (zone/gm_commands/show/show_inventory.cpp, upstream 1d9cb5c) with every scope: equip, gen,
//! cursor, limbo (the cursor queue behind the first item, slots 14000 and up), trib, bank, shbank, trade and
//! world (the tradeskill container the target has open). Kept from C++: the limbo lines print the item id
//! before the link (`Slot 14001 | 1234 (<link>)`); the `limbo` scope has no slot range, so on its own it
//! lists only the queue; the usage text says `curlim` while the command takes `curlimbo`.

use std::sync::Arc;

use crate::Server;
use crate::gmcmd::Sep;
use crate::gmcmd_cmds::Tgt;
use crate::inventory::item_link;
use crate::inventory_profile::{InventoryProfile, invbag, invslot};
use crate::item_instance::ItemInstance;
use crate::npc::Npc;
use crate::npc_types::NpcType;

const EQUIP: u32 = 0x1;
const GEN: u32 = 0x2;
const CURSOR: u32 = 0x4;
const LIMBO: u32 = 0x8;
const TRIB: u32 = 0x10;
const BANK: u32 = 0x20;
const SHBANK: u32 = 0x40;
const TRADE: u32 = 0x80;
const WORLD: u32 = 0x100;

/// Strings::NumberToWords (ConvertToDigit with the English tables; the Indian "Lakh" and "Crore" steps are kept)
pub(crate) fn number_to_words(n: u64) -> String {
    const X: [&str; 20] = [
        "",
        "One ",
        "Two ",
        "Three ",
        "Four ",
        "Five ",
        "Six ",
        "Seven ",
        "Eight ",
        "Nine ",
        "Ten ",
        "Eleven ",
        "Twelve ",
        "Thirteen ",
        "Fourteen ",
        "Fifteen ",
        "Sixteen ",
        "Seventeen ",
        "Eighteen ",
        "Nineteen ",
    ];
    const Y: [&str; 10] = [
        "", "", "Twenty ", "Thirty ", "Forty ", "Fifty ", "Sixty ", "Seventy ", "Eighty ",
        "Ninety ",
    ];
    let digit = |n: u64, suffix: &str| -> String {
        match n {
            0 => String::new(),
            1..=19 => format!("{}{suffix}", X[n as usize]),
            _ => format!("{}{}{suffix}", Y[(n / 10) as usize], X[(n % 10) as usize]),
        }
    };
    let mut res = digit(n % 100, "");
    if n > 100 && n % 100 != 0 {
        res = format!("and {res}");
    }
    res = digit((n / 100) % 10, "Hundred ") + &res;
    res = digit((n / 1000) % 100, "Thousand ") + &res;
    res = digit((n / 100_000) % 100, "Lakh, ") + &res;
    res = digit((n / 10_000_000) % 100, "Crore, ") + &res;
    digit((n / 1_000_000_000) % 100, "Billion, ") + &res
}

fn stack(i: &ItemInstance) -> String {
    if i.is_stackable() && i.charges > 0 {
        format!(" (Stack of {})", i.charges)
    } else {
        String::new()
    }
}

/// the augment lines of an item; `label` is what comes before ` (Augment Slot n)`
fn augment_lines(inst: &ItemInstance, label: &str, sub: bool, out: &mut Vec<String>) {
    if !inst.is_class_common() {
        return;
    }
    for a in 0..6u8 {
        if let Some(aug) = inst.augment(a) {
            out.push(format!(
                "{label} (Augment Slot {a}) | {} ({}){}",
                item_link(Some(&aug.item)),
                aug.id(),
                // upstream counts the stack of the bag slot item for the augments of a bag slot item
                stack(if sub { inst } else { aug })
            ));
        }
    }
}

impl Server {
    /// `EntityList::DespawnGridNodes`
    async fn despawn_grid_nodes(&mut self, grid: i32) {
        let ids: Vec<u16> = self
            .gm_tools
            .grid_nodes
            .iter()
            .filter(|(_, g)| **g == grid)
            .map(|(&i, _)| i)
            .collect();
        for i in ids {
            self.gm_tools.grid_nodes.remove(&i);
            self.npc_depop(i, false).await;
        }
    }

    /// `NPC::SpawnGridNodeNPC`: a level 200 flying marker (race 2254) named after the waypoint number
    fn spawn_grid_node_npc(&mut self, pos: [f32; 4], grid: i32, number: u64, zoffset: u64) {
        let mut name = number_to_words(number);
        if zoffset != 0 {
            name.push_str("(Stacked)");
        }
        let t = NpcType {
            name,
            current_hp: 4_000_000,
            max_hp: 4_000_000,
            race: 2254,
            gender: 2,
            class_: 9,
            deity: 1,
            level: 200,
            texture: 1,
            light: 1,
            size: 1.0,
            runspeed: 0.0,
            merchanttype: 1,
            bodytype: 1,
            show_name: true,
            findable: true,
            special_abilities: "24,1^35,1".to_string(),
            ..NpcType::default()
        };
        let mut npc = Npc::new(Arc::new(t), 0, pos, None);
        npc.flymode = 1;
        let id = self.add_npc(npc);
        self.gm_tools.grid_nodes.insert(id, grid);
    }

    /// `#grid hide` and `#grid show` (the nodes are NPCs; `Server::gm_tools` remembers their grid, the C++
    /// keeps it in the entity variable `grid_id`)
    pub(crate) async fn grid_nodes_cmd(&mut self, id: u16, show: bool) {
        let Some(n) = self.target_npc(id) else { return };
        let grid = self.entity.npcs.get(&n).map_or(0, |n| n.wp.grid);
        if !show {
            self.despawn_grid_nodes(grid).await;
            self.gm_msg(id, &format!("Depawning nodes for grid {grid}."));
            return;
        }
        let zone = self.zone_id_here();
        let rows = self
            .db
            .raw(&format!(
                "SELECT number, x, y, z, heading FROM {} WHERE `zoneid` = {zone} AND `gridid` = {grid} ORDER BY `number`",
                self.db.t("grid_entries")
            ))
            .await;
        if rows.is_empty() {
            self.gm_msg(id, "No grid found.");
            return;
        }
        self.despawn_grid_nodes(grid).await;
        // a second node on the same spot goes three units higher than the one before
        let mut zoffset: std::collections::HashMap<[u32; 3], u64> = Default::default();
        for r in rows {
            let f = |i: usize| -> f32 {
                r[i].as_ref()
                    .and_then(|v| String::from_utf8_lossy(v).trim().parse().ok())
                    .unwrap_or(0.0)
            };
            let (number, x, y, z, h) = (f(0) as u64, f(1), f(2), f(3), f(4));
            let key = [x.to_bits(), y.to_bits(), z.to_bits()];
            let off = match zoffset.get_mut(&key) {
                Some(o) => {
                    *o += 3;
                    *o
                }
                None => {
                    zoffset.insert(key, 0);
                    0
                }
            };
            self.spawn_grid_node_npc([x, y, z + off as f32, h], grid, number, off);
        }
        self.gm_msg(id, &format!("Spawning nodes for grid {grid}."));
    }

    /// `#show zone_status`: ServerOP_ZoneStatus {name[64], admin} to world, which answers with the zone list
    pub(crate) fn show_zone_status(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let mut p = vec![0u8; 66];
        let n = c.name.len().min(63);
        p[..n].copy_from_slice(&c.name[..n]);
        p[64..66].copy_from_slice(&c.admin.to_le_bytes());
        self.world.send(crate::servertalk::OP_ZONE_STATUS, &p);
    }

    pub(crate) fn show_inventory_cmd(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 {
            self.show_inventory_usage(id);
            return;
        }
        let mask = match sep.a(2).to_lowercase().as_str() {
            "all" => WORLD * 2 - 1,
            "allbank" => BANK | SHBANK,
            "bank" => BANK,
            "cursor" => CURSOR,
            "curlimbo" => CURSOR | LIMBO,
            "equip" => EQUIP,
            "gen" => GEN,
            "limbo" => LIMBO,
            "poss" => EQUIP | GEN | CURSOR,
            "shbank" => SHBANK,
            "trade" => TRADE,
            "trib" => TRIB,
            "world" => WORLD,
            _ => {
                self.show_inventory_usage(id);
                return;
            }
        };
        let t = self.client_target(id);
        let d = self.target_desc(id, Tgt::Client(t), false);
        self.gm_msg(id, &format!("Displaying inventory of {d}."));

        // (bit, first slot, last slot, bags are listed)
        let scopes: [(u32, i16, i16, bool); 9] = [
            (
                EQUIP,
                invslot::EQUIPMENT_BEGIN,
                invslot::EQUIPMENT_END,
                false,
            ),
            (GEN, invslot::GENERAL_BEGIN, invslot::GENERAL_END, true),
            (CURSOR, invslot::slotCursor, invslot::slotCursor, true),
            (LIMBO, -1, -1, true),
            (TRIB, invslot::TRIBUTE_BEGIN, invslot::TRIBUTE_END, false),
            (BANK, invslot::BANK_BEGIN, invslot::BANK_END, true),
            (
                SHBANK,
                invslot::SHARED_BANK_BEGIN,
                invslot::SHARED_BANK_END,
                true,
            ),
            (TRADE, invslot::TRADE_BEGIN, invslot::TRADE_END, true),
            (WORLD, 0, 9, true),
        ];
        let mut lines: Vec<String> = vec![];
        let mut found = false;
        // the world container the target has open
        let world = self.tradeskills.objects.get(&t).cloned();
        for (bit, begin, end, bags) in scopes {
            if mask & bit == 0 {
                continue;
            }
            let is_world = bit == WORLD;
            if is_world {
                match &world {
                    None => {
                        lines.push("No world Tradeskill object selected.".into());
                        continue;
                    }
                    Some(w) => {
                        let entity = self
                            .entity
                            .objects
                            .values()
                            .find(|o| o.db_id == w.id)
                            .map_or(0, |o| o.entity_id);
                        lines.push(format!(
                            "[World Object] Database ID: {} Entity ID: {entity}",
                            w.id
                        ));
                    }
                }
            }
            let Some(c) = self.entity.clients.get(&t) else {
                continue;
            };
            for main in begin..=end {
                if main == -1 {
                    continue;
                }
                let inst = if is_world {
                    world
                        .as_ref()
                        .and_then(|w| w.inst.as_ref())
                        .and_then(|i| i.contents.get(&(main as u8)))
                } else {
                    c.items.inv.get(main)
                };
                let Some(inst) = inst else { continue };
                found = true;
                let label = if is_world {
                    invslot::WORLD_BEGIN + main
                } else {
                    main
                };
                lines.push(format!(
                    "Slot {label} | {} ({}/{}){}",
                    item_link(Some(&inst.item)),
                    inst.id(),
                    inst.serial_number,
                    stack(inst)
                ));
                augment_lines(inst, &format!("Slot {label}"), false, &mut lines);
                if !bags || !inst.is_class_bag() {
                    continue;
                }
                for sub_i in invbag::SLOT_BEGIN..=invbag::SLOT_END {
                    let Some(sub) = inst.contents.get(&(sub_i as u8)) else {
                        continue;
                    };
                    let slot = if is_world {
                        -1
                    } else {
                        InventoryProfile::calc_slot_id2(main, sub_i as u8)
                    };
                    lines.push(format!(
                        "Slot {slot} Bag Slot {label}/{sub_i} | {} ({}/{}){}",
                        item_link(Some(&sub.item)),
                        sub.id(),
                        sub.serial_number,
                        stack(sub)
                    ));
                    augment_lines(
                        sub,
                        &format!("Slot {slot} Bag Slot {sub_i}"),
                        true,
                        &mut lines,
                    );
                }
            }
            if bit == LIMBO {
                // the cursor queue behind the first item
                for (n, inst) in c.items.inv.cursor.iter().enumerate().skip(1) {
                    found = true;
                    let slot = 14000 + n;
                    lines.push(format!(
                        "Slot {slot} | {} ({}){}",
                        inst.id(),
                        item_link(Some(&inst.item)),
                        stack(inst)
                    ));
                    augment_lines(inst, &format!("Slot {slot}"), false, &mut lines);
                    if !inst.is_class_bag() {
                        continue;
                    }
                    for sub_i in invbag::SLOT_BEGIN..=invbag::SLOT_END {
                        let Some(sub) = inst.contents.get(&(sub_i as u8)) else {
                            continue;
                        };
                        lines.push(format!(
                            "Slot {slot} Bag Slot {sub_i} | {} ({}){}",
                            item_link(Some(&sub.item)),
                            sub.id(),
                            stack(sub)
                        ));
                        augment_lines(
                            sub,
                            &format!("Slot {slot} Bag Slot {sub_i}"),
                            true,
                            &mut lines,
                        );
                    }
                }
            }
        }
        if !found {
            lines.push("No items found.".into());
        }
        for l in lines {
            self.gm_msg(id, &l);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::number_to_words;
    use crate::gmcmd_rest::tests::{gm, run};

    #[test]
    fn numbers_read_like_strings_number_to_words() {
        assert_eq!(number_to_words(1), "One ");
        assert_eq!(number_to_words(21), "Twenty One ");
        assert_eq!(number_to_words(105), "One Hundred and Five ");
        assert_eq!(number_to_words(2000), "Two Thousand ");
    }

    #[tokio::test]
    async fn inventory_scopes_limbo_trib_world_and_the_grid_nodes_need_a_target() {
        let (mut s, a, _) = gm();
        for scope in ["limbo", "curlimbo", "trib"] {
            assert_eq!(
                run(&mut s, a, &format!("#show inventory {scope}")).await,
                ["Displaying inventory of yourself.", "No items found."]
            );
        }
        assert_eq!(
            run(&mut s, a, "#grid show").await,
            ["You must target an NPC to use this command."]
        );
        assert_eq!(
            run(&mut s, a, "#grid hide").await,
            ["You must target an NPC to use this command."]
        );
        // no world server in the test: the zone list request is only queued
        assert!(run(&mut s, a, "#show zone_status").await.is_empty());
    }
}
