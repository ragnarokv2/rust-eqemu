//! Inventory slot / casting slot / buff slot converters (rof2.cpp file-scope helpers).
//! Integer behaviour follows the C++: server slots are `uint32` with wrapping arithmetic,
//! RoF2 slot fields are `int16` (truncating stores).

use crate::consts::{eq, rof2};
use crate::structs::rof2::{InventorySlot_Struct, TypelessInventorySlot_Struct};

const EQ_SLOT_INVALID: u32 = eq::invslot::SLOT_INVALID as u32;

fn inv(t: i16) -> InventorySlot_Struct {
    InventorySlot_Struct {
        Type: t,
        Unknown02: rof2::INULL,
        Slot: rof2::invslot::SLOT_INVALID,
        SubIndex: rof2::invbag::SLOT_INVALID,
        AugIndex: rof2::invaug::SOCKET_INVALID,
        Unknown01: rof2::INULL,
    }
}

/// `(server_slot - begin)` split into bag slot and sub index (the C++ `TempSlot` math).
fn bag(server_slot: u32, begin: i16) -> (i16, i16) {
    let temp = server_slot.wrapping_sub(begin as u32);
    let count = eq::invbag::SLOT_COUNT as u32;
    let slot = (temp / count) as i16;
    let sub = temp.wrapping_sub((slot as i32 as u32).wrapping_mul(count)) as i16;
    (slot, sub)
}

fn in_range(v: u32, lo: i16, hi: i16) -> bool {
    v <= hi as u32 && v >= lo as u32
}

pub fn server_to_rof2_slot(server_slot: u32) -> InventorySlot_Struct {
    use eq::{invbag as b, invslot as s};
    let mut r = inv(rof2::invtype::TYPE_INVALID);
    if server_slot < eq::invtype::POSSESSIONS_SIZE as u32 {
        r.Type = rof2::invtype::typePossessions;
        r.Slot = server_slot as i16;
    } else if in_range(server_slot, b::GENERAL_BAGS_BEGIN, b::CURSOR_BAG_END) {
        let temp = server_slot.wrapping_sub(b::GENERAL_BAGS_BEGIN as u32);
        let count = b::SLOT_COUNT as u32;
        r.Type = rof2::invtype::typePossessions;
        r.Slot = (rof2::invslot::GENERAL_BEGIN as u32).wrapping_add(temp / count) as i16;
        let base = (r.Slot as i32 - rof2::invslot::GENERAL_BEGIN as i32) as u32;
        r.SubIndex = temp.wrapping_sub(base.wrapping_mul(count)) as i16;
    } else if in_range(server_slot, s::TRIBUTE_BEGIN, s::TRIBUTE_END) {
        r.Type = rof2::invtype::typeTribute;
        r.Slot = server_slot.wrapping_sub(s::TRIBUTE_BEGIN as u32) as i16;
    } else if in_range(server_slot, s::GUILD_TRIBUTE_BEGIN, s::GUILD_TRIBUTE_END) {
        r.Type = rof2::invtype::typeGuildTribute;
        r.Slot = server_slot.wrapping_sub(s::GUILD_TRIBUTE_BEGIN as u32) as i16;
    } else if server_slot == s::SLOT_TRADESKILL_EXPERIMENT_COMBINE as u32 {
        r.Type = rof2::invtype::typeWorld;
    } else if in_range(server_slot, s::BANK_BEGIN, s::BANK_END) {
        r.Type = rof2::invtype::typeBank;
        r.Slot = server_slot.wrapping_sub(s::BANK_BEGIN as u32) as i16;
    } else if in_range(server_slot, b::BANK_BAGS_BEGIN, b::BANK_BAGS_END) {
        r.Type = rof2::invtype::typeBank;
        (r.Slot, r.SubIndex) = bag(server_slot, b::BANK_BAGS_BEGIN);
    } else if in_range(server_slot, s::SHARED_BANK_BEGIN, s::SHARED_BANK_END) {
        r.Type = rof2::invtype::typeSharedBank;
        r.Slot = server_slot.wrapping_sub(s::SHARED_BANK_BEGIN as u32) as i16;
    } else if in_range(
        server_slot,
        b::SHARED_BANK_BAGS_BEGIN,
        b::SHARED_BANK_BAGS_END,
    ) {
        r.Type = rof2::invtype::typeSharedBank;
        (r.Slot, r.SubIndex) = bag(server_slot, b::SHARED_BANK_BAGS_BEGIN);
    } else if in_range(server_slot, s::TRADE_BEGIN, s::TRADE_END) {
        r.Type = rof2::invtype::typeTrade;
        r.Slot = server_slot.wrapping_sub(s::TRADE_BEGIN as u32) as i16;
    } else if in_range(server_slot, b::TRADE_BAGS_BEGIN, b::TRADE_BAGS_END) {
        r.Type = rof2::invtype::typeTrade;
        (r.Slot, r.SubIndex) = bag(server_slot, b::TRADE_BAGS_BEGIN);
    } else if in_range(server_slot, s::WORLD_BEGIN, s::WORLD_END) {
        r.Type = rof2::invtype::typeWorld;
        r.Slot = server_slot.wrapping_sub(s::WORLD_BEGIN as u32) as i16;
    }
    r
}

pub fn server_to_rof2_corpse_main_slot(server_corpse_slot: u32) -> u32 {
    if in_range(
        server_corpse_slot,
        eq::invslot::CORPSE_BEGIN,
        eq::invslot::CORPSE_END,
    ) {
        server_corpse_slot
    } else {
        rof2::invslot::SLOT_INVALID as u32
    }
}

pub fn server_to_rof2_corpse_slot(server_corpse_slot: u32) -> InventorySlot_Struct {
    let mut r = inv(rof2::invtype::TYPE_INVALID);
    r.Slot = server_to_rof2_corpse_main_slot(server_corpse_slot) as i16;
    if r.Slot != rof2::invslot::SLOT_INVALID {
        r.Type = rof2::invtype::typeCorpse;
    }
    r
}

/// Only `typePossessions` is ever passed by rof2.cpp.
pub fn server_to_rof2_typeless_slot(
    server_slot: u32,
    server_type: i16,
) -> TypelessInventorySlot_Struct {
    let mut r = TypelessInventorySlot_Struct {
        Slot: rof2::invslot::SLOT_INVALID,
        SubIndex: rof2::invbag::SLOT_INVALID,
        AugIndex: rof2::invaug::SOCKET_INVALID,
        Unknown01: rof2::INULL,
    };
    if server_type == eq::invtype::typePossessions {
        if server_slot < eq::invtype::POSSESSIONS_SIZE as u32 {
            r.Slot = server_slot as i16;
        } else if in_range(
            server_slot,
            eq::invbag::GENERAL_BAGS_BEGIN,
            eq::invbag::CURSOR_BAG_END,
        ) {
            let temp = server_slot.wrapping_sub(eq::invbag::GENERAL_BAGS_BEGIN as u32);
            let count = eq::invbag::SLOT_COUNT as u32;
            r.Slot = (rof2::invslot::GENERAL_BEGIN as u32).wrapping_add(temp / count) as i16;
            let base = (r.Slot as i32 - rof2::invslot::GENERAL_BEGIN as i32) as u32;
            r.SubIndex = temp.wrapping_sub(base.wrapping_mul(count)) as i16;
        }
    }
    r
}

/// Shared body of `RoF2ToServerSlot` / `RoF2ToServerTypelessSlot` (identical switch).
fn rof2_to_server(ty: i16, slot: i16, sub: i16, aug: i16) -> u32 {
    use eq::{invbag as eb, invslot as es};
    use rof2::{invbag as rb, invslot as rs, invtype as rt};
    if !(rof2::invaug::SOCKET_INVALID..rof2::invaug::SOCKET_COUNT).contains(&aug) {
        return EQ_SLOT_INVALID;
    }
    let (slot32, sub32) = (slot as i32 as u32, sub as i32 as u32);
    let bagged = |begin: i16| {
        (begin as u32)
            .wrapping_add(slot32.wrapping_mul(rb::SLOT_COUNT as u32))
            .wrapping_add(sub32)
    };
    let in_bag = (rb::SLOT_BEGIN..=rb::SLOT_END).contains(&sub);
    let mut server = EQ_SLOT_INVALID;
    match ty {
        rt::typePossessions => {
            if (rs::POSSESSIONS_BEGIN..=rs::POSSESSIONS_END).contains(&slot) {
                if sub == rb::SLOT_INVALID {
                    server = slot32;
                } else if in_bag {
                    if slot < rs::GENERAL_BEGIN {
                        return EQ_SLOT_INVALID;
                    }
                    let temp =
                        ((slot as i32 - rs::GENERAL_BEGIN as i32) * rb::SLOT_COUNT as i32) as u32;
                    server = (eb::GENERAL_BAGS_BEGIN as u32)
                        .wrapping_add(temp)
                        .wrapping_add(sub32);
                }
            }
        }
        rt::typeBank | rt::typeSharedBank | rt::typeTrade => {
            let (size, begin, bags) = match ty {
                rt::typeBank => (rt::BANK_SIZE, es::BANK_BEGIN, eb::BANK_BAGS_BEGIN),
                rt::typeSharedBank => (
                    rt::SHARED_BANK_SIZE,
                    es::SHARED_BANK_BEGIN,
                    eb::SHARED_BANK_BAGS_BEGIN,
                ),
                _ => (rt::TRADE_SIZE, es::TRADE_BEGIN, eb::TRADE_BAGS_BEGIN),
            };
            if slot >= rs::SLOT_BEGIN && slot < size {
                if sub == rb::SLOT_INVALID {
                    server = (begin as u32).wrapping_add(slot32);
                } else if in_bag {
                    server = bagged(bags);
                }
            }
        }
        rt::typeWorld => {
            if (rs::SLOT_BEGIN..rt::WORLD_SIZE).contains(&slot) {
                server = (es::WORLD_BEGIN as u32).wrapping_add(slot32);
            } else if slot == rs::SLOT_INVALID {
                server = es::SLOT_TRADESKILL_EXPERIMENT_COMBINE as u32;
            }
        }
        rt::typeLimbo => {
            if (rs::SLOT_BEGIN..rt::LIMBO_SIZE).contains(&slot) {
                server = es::slotCursor as u32;
            }
        }
        rt::typeTribute => {
            if (rs::SLOT_BEGIN..rt::TRIBUTE_SIZE).contains(&slot) {
                server = (es::TRIBUTE_BEGIN as u32).wrapping_add(slot32);
            }
        }
        rt::typeGuildTribute => {
            if (rs::SLOT_BEGIN..rt::GUILD_TRIBUTE_SIZE).contains(&slot) {
                server = (es::GUILD_TRIBUTE_BEGIN as u32).wrapping_add(slot32);
            }
        }
        rt::typeCorpse if (rs::CORPSE_BEGIN..=rs::CORPSE_END).contains(&slot) => {
            server = slot32;
        }
        _ => {}
    }
    server
}

pub fn rof2_to_server_slot(s: InventorySlot_Struct) -> u32 {
    rof2_to_server(s.Type, s.Slot, s.SubIndex, s.AugIndex)
}

pub fn rof2_to_server_typeless_slot(s: TypelessInventorySlot_Struct, rof2_type: i16) -> u32 {
    rof2_to_server(rof2_type, s.Slot, s.SubIndex, s.AugIndex)
}

pub fn rof2_to_server_corpse_main_slot(rof2_corpse_slot: u32) -> u32 {
    if rof2_corpse_slot <= rof2::invslot::CORPSE_END as u32
        && rof2_corpse_slot >= rof2::invslot::CORPSE_BEGIN as u32
    {
        rof2_corpse_slot
    } else {
        EQ_SLOT_INVALID
    }
}

/// EQ::spells::CastingSlot -> RoF2 spells::CastingSlot.
pub fn server_to_rof2_casting_slot(slot: u32) -> u32 {
    match slot {
        0..=11 => slot,
        21 | 22 => 12, // PotionBelt, Item -> Item
        23 => 13,      // Discipline
        0xFF => 0xFF,  // AltAbility
        _ => 13,
    }
}

pub fn rof2_to_server_casting_slot(slot: u32) -> u32 {
    match slot {
        0..=11 => slot,
        13 => 23,     // Discipline
        12 => 22,     // Item
        0xFF => 0xFF, // AltAbility
        _ => 23,
    }
}

// LONG_BUFFS/SHORT_BUFFS are equal for emu and RoF2, so these reduce to identity, as the C++ notes.
pub fn server_to_rof2_buff_slot(index: i32) -> i32 {
    let (el, es, rl, rs) = (
        eq::spells::LONG_BUFFS,
        eq::spells::SHORT_BUFFS,
        rof2::spells::LONG_BUFFS,
        rof2::spells::SHORT_BUFFS,
    );
    if index >= el + es {
        return index - el - es + rl + rs;
    }
    if index >= el {
        return index - el + rl;
    }
    index
}

pub fn rof2_to_server_buff_slot(index: i32) -> i32 {
    let (el, es, rl, rs) = (
        eq::spells::LONG_BUFFS,
        eq::spells::SHORT_BUFFS,
        rof2::spells::LONG_BUFFS,
        rof2::spells::SHORT_BUFFS,
    );
    if index >= rl + rs {
        return index - rl - rs + el + es;
    }
    if index >= rl {
        return index - rl + el;
    }
    index
}
