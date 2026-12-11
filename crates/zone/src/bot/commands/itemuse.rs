//! `^itemuse` (zone/bot_commands/bot_item_use.cpp): which of the owner's bots could use the item on the cursor.

use super::actionable::{AbType, abm};
use super::chat;
use super::is_help_or_usage;
use crate::Server;
use crate::gmcmd::{Sep, to_int};
use crate::inventory::possessions_slot_name;

/// `Chat::Say`
const SAY: u32 = 256;

/// `IsCasterClass`, `IsSpellFighterClass`, `IsNonSpellFighterClass`, `IsWISCasterClass`, `IsINTCasterClass`,
/// `IsPlateClass`, `IsChainClass`, `IsLeatherClass`, `IsClothClass` (common/classes.cpp)
fn class_filter(kind: &str, c: u8) -> bool {
    match kind {
        "caster" => matches!(c, 2 | 6 | 10 | 11 | 12 | 13 | 14),
        "hybrid" => matches!(c, 3 | 4 | 5 | 15),
        "melee" => matches!(c, 1 | 7 | 8 | 9 | 16),
        "wiscaster" => matches!(c, 2 | 6 | 10),
        "intcaster" => matches!(c, 11..=14),
        "plate" => matches!(c, 1 | 2 | 3 | 5 | 8),
        "chain" => matches!(c, 4 | 9 | 10 | 16),
        "leather" => matches!(c, 6 | 7 | 15),
        "cloth" => matches!(c, 11..=14),
        _ => true,
    }
}

impl Server {
    /// `bot_command_item_use` (bot_item_use.cpp:20)
    pub(crate) async fn bot_command_item_use(&mut self, id: u16, sep: &Sep) {
        let arg0 = sep.a(0);
        if is_help_or_usage(&sep.a(1)) {
            let line = |s: &mut Self, t: String| s.bot_msg(id, chat::WHITE, &t);
            for (kind, text) in [
                (
                    "empty",
                    "will display only bots that can use the item in an empty slot.",
                ),
                (
                    "caster",
                    "will display only caster bots that can use the item.",
                ),
                (
                    "hybrid",
                    "will display only hybrid bots that can use the item.",
                ),
                (
                    "melee",
                    "will display only melee bots that can use the item.",
                ),
                (
                    "wiscaster",
                    "will display only Wisdom-based Caster bots that can use the item.",
                ),
                (
                    "intcaster",
                    "will display only Intelligence-based Caster bots that can use the item.",
                ),
                (
                    "plate",
                    "will display only Plate-wearing bots that can use the item.",
                ),
                (
                    "chain",
                    "will display only Chain-wearing bots that can use the item.",
                ),
                (
                    "leather",
                    "will display only Leather-wearing bots that can use the item.",
                ),
                (
                    "cloth",
                    "will display only Cloth-wearing bots that can use the item.",
                ),
                (
                    "haste",
                    "will display bots that have no or lesser haste than the item.",
                ),
            ] {
                line(self, format!("usage: [{arg0} {kind}] {text}"));
            }
            line(
                self,
                format!(
                    "usage: You can also use empty or haste as an argument to narrow down further, for example [{arg0} caster empty], [{arg0} plate haste] or even [{arg0} empty haste]"
                ),
            );
            return;
        }
        let (arg1, arg2) = (sep.a(1), sep.a(2));
        let mut ab_arg = 2;
        let mut empty_only = false;
        let mut haste_only = false;
        if arg1 == "empty" || arg2 == "empty" {
            empty_only = true;
            if arg2 == "empty" {
                ab_arg += 1;
            }
        }
        if arg1 == "haste" || arg2 == "haste" {
            haste_only = true;
            if arg2 == "haste" {
                ab_arg += 1;
            }
        }
        let mut kind = String::new();
        match arg1.as_str() {
            "caster" | "hybrid" | "melee" | "wiscaster" | "intcaster" | "plate" | "chain"
            | "leather" | "cloth" => kind = arg1.clone(),
            "" => ab_arg -= 1,
            "empty" | "haste" => {}
            _ => {
                self.bot_msg(
                    id,
                    chat::WHITE,
                    &format!("Please choose the correct subtype. For help use {arg0} help."),
                );
                return;
            }
        }
        let item = self.entity.clients[&id]
            .items
            .inv
            .get(crate::inventory_profile::invslot::slotCursor)
            .map(|i| i.item.clone());
        let Some(item) = item else {
            self.bot_msg(
                id,
                chat::YELLOW,
                &format!("No item found on cursor! For help use {arg0} help."),
            );
            return;
        };
        use crate::item_data::ItemDataExt;
        if !item.is_class_common() || item.Slots == 0 {
            self.bot_msg(
                id,
                chat::YELLOW,
                &format!("'{}' is not an equipable item!", item.name()),
            );
            return;
        }
        let slots: Vec<i16> = (0..=22).filter(|s| item.Slots & (1 << s) != 0).collect();
        let mut a = sep.a(ab_arg);
        if a.is_empty() {
            a = "spawned".into();
        }
        let class_race = a == "byclass" || a == "byrace";
        let next = sep.a(ab_arg + 1);
        let (t, sbl) = self.bot_populate_sbl(
            id,
            &a,
            abm::TYPE1,
            (!class_race).then_some(next.as_str()),
            if class_race { to_int(&next) as u16 } else { 0 },
        );
        if t == AbType::None {
            return;
        }
        let any_race = self.rules.b("Bots:AllowBotEquipAnyRaceGear");
        let any_class = self.rules.b("Bots:AllowBotEquipAnyClassGear");
        for &b in &sbl {
            let (class, level, base_race) = {
                let n = &self.entity.npcs[&b];
                (
                    n.class_,
                    n.level,
                    n.bot.as_deref().map_or(0, |s| s.base_race),
                )
            };
            if !class_filter(&kind, class) {
                continue;
            }
            if (!any_race
                && item.Races & u32::from(crate::item_data::player_race_bit(base_race)) == 0)
                || (!any_class
                    && item.Classes
                        & u32::from(crate::item_data::player_class_bit(u16::from(class)))
                        == 0)
            {
                continue;
            }
            // Mob::CanThisClassDualWield for a bot: its dual wield skill
            let dual = self.bot_skill(b, 42) > 0;
            let worn = self.bot_items(b);
            let at = |slot: i16| worn.iter().find(|w| w.slot == slot);
            let mut refined: Vec<i16> = vec![];
            let mut skip_bot = false;
            for &slot in &slots {
                // needs more failure criteria - this should cover the bulk for now
                if slot == 14 && item.Damage != 0 && !dual {
                    continue;
                }
                if i32::from(item.ReqLevel) > i32::from(level) {
                    continue;
                }
                let mut haste_value = 0;
                for w in worn.iter().filter(|w| (0..=22).contains(&w.slot)) {
                    // ItemData::CheckLoreConflict(item, equipped)
                    if item.LoreGroup != 0
                        && w.item.LoreGroup != 0
                        && item.LoreGroup == w.item.LoreGroup
                        && !(item.LoreGroup == -1 && item.ID != w.item.ID)
                    {
                        skip_bot = true;
                        break;
                    }
                    if haste_only && w.item.Haste > haste_value {
                        haste_value = w.item.Haste;
                    }
                }
                if skip_bot {
                    break;
                }
                if haste_only && item.Haste < haste_value {
                    continue;
                }
                if at(slot).is_some() && empty_only {
                    continue;
                }
                refined.push(slot);
            }
            if skip_bot || refined.is_empty() {
                continue;
            }
            let name = self.bot_name_of(b);
            for slot in refined {
                let equipped = at(slot).map(|w| w.item.clone());
                let give = crate::data_bucket::saylink_text(
                    &self.db,
                    &format!("^inventorygive byname {name}"),
                    true,
                    &name,
                )
                .await;
                let text = if let Some(eq) = equipped {
                    let remove = crate::data_bucket::saylink_text(
                        &self.db,
                        &format!("^inventoryremove {slot} byname {name}"),
                        true,
                        "remove my item",
                    )
                    .await;
                    format!(
                        "{give} says, 'I can use that for my {} instead of my {}! Would you like to {remove}?'",
                        possessions_slot_name(slot),
                        crate::inventory::item_link(Some(&eq))
                    )
                } else {
                    let it = crate::data_bucket::saylink_text(
                        &self.db,
                        &format!("^inventorygive byname {name}"),
                        true,
                        "give it to me",
                    )
                    .await;
                    format!(
                        "{give} says, 'I can use that for my {}! Would you like to {it}?'",
                        possessions_slot_name(slot)
                    )
                };
                self.bot_msg(id, SAY, &text);
                if self.rules.b("Bots:DoResponseAnimations") {
                    self.do_anim(b, 29);
                }
            }
        }
    }
}
