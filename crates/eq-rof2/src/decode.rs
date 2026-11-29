//! DECODE(...) handlers of rof2.cpp: RoF2 client bytes -> emu structs. Input is untrusted:
//! every read is bounds-checked and malformed packets return `Err` (where the C++ sets
//! OP_Unknown, or would read out of bounds).
#![allow(non_upper_case_globals)] // opcode names mirror the C++

use crate::buf::{self, R, cstr_at, field_str};
use crate::cereal::{self, BuyLine, SellItem, TradeItem};
use crate::consts::{eq as ec, rof2 as rc};
use crate::encode::{cp, out_str};
use crate::ops::*;
use crate::pod::{self, Pod, chars_mut, zeroed};
use crate::slots::*;
use crate::structs::{emu, rof2};
use crate::{EmuOp, Error, Result};
use core::mem::offset_of;
use rc::{RoF2BazaarTraderBuyerActions as BTA, RoF2BuyerActions as RBA};

type Out = (EmuOp, Vec<u8>);

/// DECODE_LENGTH_EXACT(eq) + SETUP_DIRECT_DECODE: the wire struct and a zeroed emu struct.
fn exact<Q: Pod, M: Pod>(op: EmuOp, d: &[u8]) -> Result<(Q, M)> {
    if d.len() != pod::size::<Q>() {
        return Err(Error::Invalid(op));
    }
    Ok((pod::read(d)?, zeroed()))
}

fn done<M: Pod>(op: EmuOp, m: &M) -> Result<Out> {
    Ok((op, pod::to_vec(m)))
}

fn set_action(d: &[u8], a: i32) -> Vec<u8> {
    let mut v = d.to_vec();
    v[..4].copy_from_slice(&(a as u32).to_le_bytes());
    v
}

/// `Strings::ToUnsignedBigInt` / `ToUnsignedInt` (IsNumber check, then stoull/stoul).
pub(crate) fn to_unsigned(s: &[u8], bits32: bool, fallback: u64) -> u64 {
    let first = s.first().copied();
    let is_number = s
        .iter()
        .all(|&c| (c == b'-' && first == Some(b'-')) || c.is_ascii_digit());
    if !is_number || s.is_empty() {
        return fallback;
    }
    let (neg, digits) = match s.strip_prefix(b"-") {
        Some(r) => (true, r),
        None => (false, s),
    };
    let n = digits.iter().take_while(|c| c.is_ascii_digit()).count();
    if n == 0 {
        return fallback; // invalid_argument
    }
    let max = if bits32 { u32::MAX as u64 } else { u64::MAX };
    let mut v: u64 = 0;
    for &c in &digits[..n] {
        match v
            .checked_mul(10)
            .and_then(|x| x.checked_add((c - b'0') as u64))
        {
            Some(x) if x <= max => v = x,
            _ => return fallback, // out_of_range
        }
    }
    if neg {
        v = v.wrapping_neg() & max;
    }
    v
}

macro_rules! table {
    ($( $op:ident => $f:path ),* $(,)?) => {
        pub(crate) const DECODERS: &[EmuOp] = &[$($op),*];
        pub(crate) fn decode(op: EmuOp, d: &[u8]) -> Result<Out> {
            match op {
                $( $op => $f(op, d), )*
                _ => Ok((op, d.to_vec())), // PassDecoder
            }
        }
    };
}

table! {
    OP_TraderShop => trader_shop,
    OP_AdventureMerchantSell => adventure_merchant_sell,
    OP_AltCurrencySell => alt_currency_sell,
    OP_AltCurrencySellSelection => alt_currency_sell_selection,
    OP_Animation => animation,
    OP_ApplyPoison => apply_poison,
    OP_AugmentInfo => augment_info,
    OP_AugmentItem => augment_item,
    OP_Barter => barter,
    OP_BazaarSearch => bazaar_search,
    OP_BlockedBuffs => blocked_buffs,
    OP_BookButton => book_button,
    OP_Buff => buff,
    OP_BuffRemoveRequest => buff_remove_request,
    OP_BuyerItems => buyer_items,
    OP_CastSpell => cast_spell,
    OP_ChannelMessage => channel_message,
    OP_CharacterCreate => character_create,
    OP_Consider => consider,
    OP_ConsiderCorpse => consider,
    OP_Consume => consume,
    OP_Damage => damage,
    OP_DeleteItem => delete_item,
    OP_DzAddPlayer => dz_command,
    OP_DzChooseZoneReply => dz_choose_zone_reply,
    OP_DzExpeditionInviteResponse => dz_invite_response,
    OP_DzMakeLeader => dz_command,
    OP_DzRemovePlayer => dz_command,
    OP_DzSwapPlayer => dz_swap_player,
    OP_Emote => emote,
    OP_EnvDamage => env_damage,
    OP_FaceChange => face_change,
    OP_FindPersonRequest => find_person_request,
    OP_GMLastName => gm_last_name,
    OP_GroupCancelInvite => group_cancel_invite,
    OP_GroupDisband => group_disband,
    OP_GroupFollow => group_follow,
    OP_GroupFollow2 => group_follow,
    OP_GroupInvite => group_invite,
    OP_GroupInvite2 => group_invite,
    OP_GuildBank => guild_bank,
    OP_GuildDemote => guild_demote,
    OP_GuildRemove => guild_remove,
    OP_GuildStatus => guild_status,
    OP_GuildTributeDonateItem => guild_tribute_donate_item,
    OP_InspectRequest => inspect_request,
    OP_ItemLinkClick => item_link_click,
    OP_ItemVerifyRequest => item_verify_request,
    OP_LoadSpellSet => load_spell_set,
    OP_LootItem => loot_item,
    OP_MoveItem => move_item,
    OP_PetCommands => pet_commands,
    OP_RaidInvite => raid_invite,
    OP_ReadBook => read_book,
    OP_RecipeAutoCombine => recipe_auto_combine,
    OP_RemoveBlockedBuffs => blocked_buffs,
    OP_RezzAnswer => rezz_answer,
    OP_Save => save,
    OP_SetServerFilter => set_server_filter,
    OP_ShopPlayerBuy => shop_player_buy,
    OP_ShopPlayerSell => shop_player_sell,
    OP_ShopSendParcel => shop_send_parcel,
    OP_Trader => trader,
    OP_TraderBuy => trader_buy,
    OP_TradeSkillCombine => trade_skill_combine,
    OP_TributeItem => tribute_item,
    OP_VetClaimRequest => vet_claim_request,
    OP_WhoAllRequest => who_all_request,
    OP_ZoneChange => zone_change,
    OP_ZoneEntry => zone_entry,
}

const POSS: i16 = rc::invtype::typePossessions;

fn adventure_merchant_sell(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::Adventure_Sell_Struct, emu::Adventure_Sell_Struct) = exact(op, d)?;
    emu.npcid = eq.npcid;
    emu.slot = rof2_to_server_typeless_slot(eq.inventory_slot, POSS);
    cp!(emu, eq, charges, sell_price);
    done(op, &emu)
}

fn alt_currency_sell(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (
        rof2::AltCurrencySellItem_Struct,
        emu::AltCurrencySellItem_Struct,
    ) = exact(op, d)?;
    emu.merchant_entity_id = eq.merchant_entity_id;
    emu.slot_id = rof2_to_server_typeless_slot(eq.inventory_slot, POSS);
    cp!(emu, eq, charges, cost);
    done(op, &emu)
}

fn alt_currency_sell_selection(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (
        rof2::AltCurrencySelectItem_Struct,
        emu::AltCurrencySelectItem_Struct,
    ) = exact(op, d)?;
    emu.merchant_entity_id = eq.merchant_entity_id;
    emu.slot_id = rof2_to_server_typeless_slot(eq.inventory_slot, POSS);
    done(op, &emu)
}

fn animation(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::Animation_Struct, emu::Animation_Struct) = exact(op, d)?;
    cp!(emu, eq, spawnid, action, speed);
    done(op, &emu)
}

fn apply_poison(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::ApplyPoison_Struct, emu::ApplyPoison_Struct) = exact(op, d)?;
    emu.inventorySlot = rof2_to_server_typeless_slot(eq.inventorySlot, POSS);
    emu.success = eq.success;
    done(op, &emu)
}

fn augment_info(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::AugmentInfo_Struct, emu::AugmentInfo_Struct) = exact(op, d)?;
    cp!(emu, eq, itemid, window);
    done(op, &emu)
}

fn augment_item(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::AugmentItem_Struct, emu::AugmentItem_Struct) = exact(op, d)?;
    emu.container_slot = rof2_to_server_slot(eq.container_slot) as i32;
    emu.augment_slot = rof2_to_server_slot(eq.augment_slot) as i32;
    cp!(
        emu,
        eq,
        container_index,
        augment_index,
        dest_inst_id,
        augment_action
    );
    done(op, &emu)
}

fn barter(op: EmuOp, d: &[u8]) -> Result<Out> {
    let action: u32 = pod::read(d)?;
    match action as i32 {
        RBA::BuyerRemoveItem => Ok((op, set_action(d, ec::Barter_BuyerItemRemove))),
        RBA::BuyerInspectBegin => Ok((op, set_action(d, ec::Barter_BuyerInspectBegin))),
        RBA::BuyerInspectEnd => Ok((op, set_action(d, ec::Barter_BuyerInspectEnd))),
        RBA::BuyerWelcomeMessage => {
            type Q = rof2::BuyerWelcomeMessageUpdate_Struct;
            let _: Q = pod::read(d)?; // no length check in the C++; it reads the whole struct
            let mut emu: emu::BuyerWelcomeMessageUpdate_Struct = zeroed();
            emu.action = ec::Barter_WelcomeMessageUpdate as u32;
            buf::strn0cpy(
                chars_mut(&mut emu.welcome_message),
                d,
                offset_of!(Q, welcome_message),
            )?;
            done(op, &emu)
        }
        RBA::BuyerItemInspect => {
            let eq: rof2::BarterItemSearchLinkRequest_Struct = pod::read(d)?;
            let mut emu: emu::BarterItemSearchLinkRequest_Struct = zeroed();
            emu.action = ec::Barter_BarterItemInspect as u32;
            emu.item_id = eq.item_id;
            emu.searcher_id = eq.seller_id;
            done(op, &emu)
        }
        _ => Ok((op, d.to_vec())),
    }
}

fn bazaar_search(op: EmuOp, d: &[u8]) -> Result<Out> {
    let sub = *d.first().ok_or(Error::Short { need: 1, got: 0 })?;
    if sub as i32 != ec::BazaarInspectItem
        || d.len() != pod::size::<rof2::NewBazaarInspect_Struct>()
    {
        return Ok((op, d.to_vec()));
    }
    let eq: rof2::NewBazaarInspect_Struct = pod::read(d)?;
    let mut emu: emu::NewBazaarInspect_Struct = zeroed();
    emu.Beginning.Action = eq.Beginning.Action;
    emu.Name = eq.Name;
    emu.SerialNumber = eq.SerialNumber;
    done(op, &emu)
}

fn blocked_buffs(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::BlockedBuffs_Struct, emu::BlockedBuffs_Struct) = exact(op, d)?;
    let ids = eq.SpellID;
    emu.SpellID = ids[..ec::BLOCKED_BUFF_COUNT as usize].try_into().unwrap();
    cp!(emu, eq, Count, Pet, Initialise, Flags);
    done(op, &emu)
}

fn book_button(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::BookButton_Struct, emu::BookButton_Struct) = exact(op, d)?;
    emu.invslot = rof2_to_server_typeless_slot(eq.slot, POSS) as i16;
    emu.target_id = eq.target_id;
    done(op, &emu)
}

fn buff(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::SpellBuffPacket_Struct, emu::SpellBuffPacket_Struct) = exact(op, d)?;
    emu.entityid = eq.entityid;
    cp!(
        emu,
        eq,
        buff.effect_type,
        buff.level,
        buff.unknown003,
        buff.spellid,
        buff.duration
    );
    emu.slotid = rof2_to_server_buff_slot(eq.slotid as i32) as u32;
    emu.bufffade = eq.bufffade;
    done(op, &emu)
}

fn buff_remove_request(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (
        rof2::BuffRemoveRequest_Struct,
        emu::BuffRemoveRequest_Struct,
    ) = exact(op, d)?;
    emu.SlotID = rof2_to_server_buff_slot(eq.SlotID as i32) as u32;
    emu.EntityID = eq.EntityID;
    done(op, &emu)
}

fn trade_items(r: &mut R, n: u32) -> Result<Vec<TradeItem>> {
    let mut v = vec![];
    for _ in 0..n {
        v.push(TradeItem {
            item_id: r.u32()?,
            item_quantity: r.u32()?,
            item_icon: r.u32()?,
            item_name: r.cstr()?.to_vec(),
        });
    }
    Ok(v)
}

fn buyer_items(op: EmuOp, d: &[u8]) -> Result<Out> {
    let action: u32 = pod::read(d)?;
    let mut r = R::new(d);
    let mut out = cereal::Out::default();

    let emu_action = match action as i32 {
        a @ (RBA::BuyerModifyBuyLine | RBA::BuyerBuyLine) => {
            let act = r.u32()?;
            let no_items = if a == RBA::BuyerBuyLine {
                r.u16()? as u32
            } else {
                1
            };
            let mut lines = vec![];
            for _ in 0..no_items {
                let mut b = BuyLine {
                    slot: r.u32()?,
                    enabled: r.u8()?,
                    item_id: r.u32()?,
                    ..Default::default()
                };
                b.item_name = r.cstr()?.to_vec();
                b.item_icon = r.u32()?;
                b.item_quantity = r.u32()?;
                b.item_toggle = r.u8()?;
                b.item_cost = r.u32()?;
                let n = r.u32()?;
                b.trade_items = trade_items(&mut r, n)?;
                lines.push(b);
                r.pos += 13; // pointer skip; only the next read is checked
            }
            out.u32(act);
            out.u32(no_items);
            out.u64(lines.len() as u64);
            for b in &lines {
                b.write(&mut out);
            }
            if a == RBA::BuyerBuyLine {
                ec::Barter_BuyerItemStart
            } else {
                ec::Barter_BuyerItemUpdate
            }
        }
        RBA::BuyerSellItem => {
            let mut s = SellItem {
                action: r.u32()?,
                sub_action: 0,
                error_code: 0,
                purchase_method: r.u32()?,
                buyer_entity_id: 0,
                buyer_id: 0,
                buyer_name: vec![],
                seller_entity_id: 0,
                seller_name: vec![],
                slot: 0,
                enabled: 0,
                item_id: 0,
                item_name: [0; 64],
                item_icon: 0,
                item_quantity: 0,
                item_toggle: 0,
                item_cost: 0,
                no_trade_items: 0,
                trade_items: vec![],
                seller_quantity: 0,
                zone_id: 0,
            };
            r.skip(4)?;
            s.buyer_entity_id = r.u32()?;
            s.buyer_id = r.u32()?;
            r.skip(11)?;
            s.slot = r.u32()?;
            s.enabled = r.u8()?;
            s.item_id = r.u32()?;
            let name = r.cstr()?;
            if name.len() >= 64 {
                return Err(Error::Malformed("item name overflows char[64]"));
            }
            s.item_name[..name.len()].copy_from_slice(name);
            s.item_icon = r.u32()?;
            s.item_quantity = r.u32()?;
            s.item_toggle = r.u8()?;
            s.item_cost = r.u32()?;
            s.no_trade_items = r.u32()?;
            s.trade_items = trade_items(&mut r, s.no_trade_items)?;
            if s.purchase_method != 0 {
                s.buyer_entity_id = r.u32()?;
                s.buyer_id = r.u32()?;
                s.zone_id = r.u32()?;
                s.buyer_name = r.cstr()?.to_vec();
            } else {
                r.skip(13)?;
            }
            s.seller_quantity = r.u32()?;
            s.write(&mut out);
            ec::Barter_SellItem
        }
        _ => return Ok((op, d.to_vec())),
    };
    let mut v = (emu_action as u32).to_le_bytes().to_vec();
    v.extend_from_slice(&out.0);
    Ok((OP_Barter, v))
}

fn cast_spell(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::CastSpell_Struct, emu::CastSpell_Struct) = exact(op, d)?;
    emu.slot = rof2_to_server_casting_slot(eq.slot);
    emu.spell_id = eq.spell_id;
    emu.inventoryslot = rof2_to_server_slot(eq.inventory_slot);
    cp!(emu, eq, target_id, y_pos, x_pos, z_pos);
    done(op, &emu)
}

/// VARSTRUCT_DECODE_STRING into `char[64]`
fn str64<'a>(r: &mut R<'a>) -> Result<&'a [u8]> {
    let s = r.cstr()?;
    if s.len() >= 64 {
        return Err(Error::Malformed("string overflows char[64]"));
    }
    Ok(s)
}

fn channel_message(op: EmuOp, d: &[u8]) -> Result<Out> {
    type M = emu::ChannelMessage_Struct;
    let mut r = R::new(d);
    let _sender = str64(&mut r)?;
    let target = str64(&mut r)?;
    r.skip(4)?;
    let language = r.u32()?;
    let channel = r.u32()?;
    r.skip(5)?;
    let skill = r.u32()?;
    let msg = r.cstr()?; // RoF2ToServerSayLink is identity
    let mut emu: M = zeroed();
    buf::strncpy_from(chars_mut(&mut emu.targetname), target);
    buf::strncpy_from(chars_mut(&mut emu.sender), target); // the C++ copies Target into sender
    emu.language = language;
    emu.chan_num = channel;
    emu.skill_in_language = skill;
    let mut v = pod::to_vec(&emu);
    v.extend_from_slice(msg);
    v.push(0);
    Ok((op, v))
}

fn character_create(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::CharCreate_Struct, emu::CharCreate_Struct) = exact(op, d)?;
    cp!(
        emu,
        eq,
        gender,
        race,
        class_,
        deity,
        start_zone,
        haircolor,
        beard,
        beardcolor,
        hairstyle,
        face,
        eyecolor1,
        eyecolor2,
        drakkin_heritage,
        drakkin_tattoo,
        drakkin_details,
        STR,
        STA,
        AGI,
        DEX,
        WIS,
        INT,
        CHA,
        tutorial
    );
    done(op, &emu)
}

/// OP_Consider and OP_ConsiderCorpse
fn consider(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::Consider_Struct, emu::Consider_Struct) = exact(op, d)?;
    cp!(emu, eq, playerid, targetid, faction, level);
    done(op, &emu)
}

fn consume(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::Consume_Struct, emu::Consume_Struct) = exact(op, d)?;
    emu.slot = rof2_to_server_slot(eq.inventory_slot);
    cp!(emu, eq, auto_consumed, r#type);
    done(op, &emu)
}

fn damage(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::CombatDamage_Struct, emu::CombatDamage_Struct) = exact(op, d)?;
    cp!(
        emu,
        eq,
        target,
        source,
        r#type,
        spellid,
        damage,
        hit_heading
    );
    done(op, &emu)
}

fn delete_item(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::DeleteItem_Struct, emu::DeleteItem_Struct) = exact(op, d)?;
    emu.from_slot = rof2_to_server_slot(eq.from_slot);
    emu.to_slot = rof2_to_server_slot(eq.to_slot);
    emu.number_in_stack = eq.number_in_stack;
    done(op, &emu)
}

/// OP_DzAddPlayer, OP_DzMakeLeader, OP_DzRemovePlayer
fn dz_command(op: EmuOp, d: &[u8]) -> Result<Out> {
    type Q = rof2::ExpeditionCommand_Struct;
    let (_, mut emu): (Q, emu::ExpeditionCommand_Struct) = exact(op, d)?;
    buf::strn0cpy(chars_mut(&mut emu.name), d, offset_of!(Q, name))?;
    done(op, &emu)
}

fn dz_choose_zone_reply(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (
        rof2::DynamicZoneChooseZoneReply_Struct,
        emu::DynamicZoneChooseZoneReply_Struct,
    ) = exact(op, d)?;
    cp!(
        emu,
        eq,
        unknown000,
        unknown004,
        unknown008,
        unknown_id1,
        dz_zone_id,
        dz_instance_id,
        dz_type,
        unknown_id2,
        unknown028,
        unknown032,
        unknown036,
        unknown040,
        unknown044,
        unknown048
    );
    done(op, &emu)
}

fn dz_invite_response(op: EmuOp, d: &[u8]) -> Result<Out> {
    type Q = rof2::ExpeditionInviteResponse_Struct;
    let (eq, mut emu): (Q, emu::ExpeditionInviteResponse_Struct) = exact(op, d)?;
    cp!(emu, eq, dz_zone_id, dz_instance_id, accepted, swapping);
    buf::strn0cpy(chars_mut(&mut emu.swap_name), d, offset_of!(Q, swap_name))?;
    done(op, &emu)
}

fn dz_swap_player(op: EmuOp, d: &[u8]) -> Result<Out> {
    type Q = rof2::ExpeditionCommandSwap_Struct;
    let (_, mut emu): (Q, emu::ExpeditionCommandSwap_Struct) = exact(op, d)?;
    buf::strn0cpy(
        chars_mut(&mut emu.add_player_name),
        d,
        offset_of!(Q, add_player_name),
    )?;
    buf::strn0cpy(
        chars_mut(&mut emu.rem_player_name),
        d,
        offset_of!(Q, rem_player_name),
    )?;
    done(op, &emu)
}

fn emote(op: EmuOp, d: &[u8]) -> Result<Out> {
    let head = d.get(..4).ok_or(Error::Short {
        need: 4,
        got: d.len(),
    })?;
    let msg = cstr_at(d, 4)?;
    let mut v = pod::to_vec(&zeroed::<emu::Emote_Struct>());
    v[..4].copy_from_slice(head);
    let n = msg.len().min(1023);
    v[4..4 + n].copy_from_slice(&msg[..n]);
    Ok((op, v))
}

fn env_damage(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::EnvDamage2_Struct, emu::EnvDamage2_Struct) = exact(op, d)?;
    cp!(emu, eq, id, damage, dmgtype);
    emu.constant = 0xFFFF;
    done(op, &emu)
}

fn face_change(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::FaceChange_Struct, emu::FaceChange_Struct) = exact(op, d)?;
    cp!(
        emu,
        eq,
        haircolor,
        beardcolor,
        eyecolor1,
        eyecolor2,
        hairstyle,
        beard,
        face,
        drakkin_heritage,
        drakkin_tattoo,
        drakkin_details
    );
    done(op, &emu)
}

fn find_person_request(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (
        rof2::FindPersonRequest_Struct,
        emu::FindPersonRequest_Struct,
    ) = exact(op, d)?;
    cp!(emu, eq, npc_id, client_pos.x, client_pos.y, client_pos.z);
    done(op, &emu)
}

fn gm_last_name(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::GMLastName_Struct, emu::GMLastName_Struct) = exact(op, d)?;
    emu.name = eq.name;
    emu.gmname = eq.gmname;
    emu.lastname = eq.lastname;
    emu.unknown = eq.unknown;
    done(op, &emu)
}

fn group_cancel_invite(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::GroupCancel_Struct, emu::GroupCancel_Struct) = exact(op, d)?;
    emu.name1 = eq.name1;
    emu.name2 = eq.name2;
    emu.toggle = eq.toggle as u8;
    done(op, &emu)
}

fn group_disband(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::GroupGeneric_Struct, emu::GroupGeneric_Struct) = exact(op, d)?;
    emu.name1 = eq.name1;
    emu.name2 = eq.name2;
    done(op, &emu)
}

fn group_follow(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::GroupFollow_Struct, emu::GroupGeneric_Struct) = exact(op, d)?;
    emu.name1 = eq.name1;
    emu.name2 = eq.name2;
    done(op, &emu)
}

/// OP_GroupInvite and OP_GroupInvite2
fn group_invite(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::GroupInvite_Struct, emu::GroupGeneric_Struct) = exact(op, d)?;
    emu.name1 = eq.invitee_name;
    emu.name2 = eq.inviter_name;
    done(op, &emu)
}

fn guild_bank(op: EmuOp, d: &[u8]) -> Result<Out> {
    let action: u32 = pod::read(d)?;
    match action {
        2 => {
            let (eq, mut emu): (rof2::GuildBankPromote_Struct, emu::GuildBankPromote_Struct) =
                exact(op, d)?;
            emu.Action = 3;
            cp!(emu, eq, Unknown04, Slot, Slot2);
            done(op, &emu)
        }
        3 => {
            let (eq, mut emu): (
                rof2::GuildBankViewItem_Struct,
                emu::GuildBankViewItem_Struct,
            ) = exact(op, d)?;
            emu.Action = 4;
            cp!(emu, eq, Unknown04, SlotID, Area, Unknown12, Unknown16);
            done(op, &emu)
        }
        4 => Ok((op, set_action(d, 5))),
        5 => {
            type Q = rof2::GuildBankPermissions_Struct;
            let (eq, mut emu): (Q, emu::GuildBankPermissions_Struct) = exact(op, d)?;
            emu.Action = 6;
            cp!(emu, eq, Unknown04, SlotID, Unknown10, ItemID, Permissions);
            buf::strn0cpy(chars_mut(&mut emu.MemberName), d, offset_of!(Q, MemberName))?;
            done(op, &emu)
        }
        6..=8 => {
            let (eq, mut emu): (
                rof2::GuildBankWithdrawItem_Struct,
                emu::GuildBankWithdrawItem_Struct,
            ) = exact(op, d)?;
            emu.Action = action + 1;
            cp!(emu, eq, Unknown04, SlotID, Area, Unknown12, Quantity);
            done(op, &emu)
        }
        _ => Err(Error::Invalid(op)),
    }
}

fn guild_demote(op: EmuOp, d: &[u8]) -> Result<Out> {
    type Q = rof2::GuildDemoteStruct;
    let (eq, mut emu): (Q, emu::GuildDemoteStruct) = exact(op, d)?;
    buf::strn0cpy(chars_mut(&mut emu.target), d, offset_of!(Q, target))?;
    buf::strn0cpy(chars_mut(&mut emu.name), d, offset_of!(Q, name))?;
    emu.rank = eq.rank;
    done(op, &emu)
}

fn guild_remove(op: EmuOp, d: &[u8]) -> Result<Out> {
    type Q = rof2::GuildCommand_Struct;
    let (eq, mut emu): (Q, emu::GuildCommand_Struct) = exact(op, d)?;
    buf::strn0cpy(chars_mut(&mut emu.othername), d, offset_of!(Q, othername))?;
    buf::strn0cpy(chars_mut(&mut emu.myname), d, offset_of!(Q, myname))?;
    cp!(emu, eq, guildeqid, officer);
    done(op, &emu)
}

fn guild_status(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::GuildStatus_Struct, emu::GuildStatus_Struct) = exact(op, d)?;
    emu.Name = eq.Name;
    done(op, &emu)
}

fn guild_tribute_donate_item(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (
        rof2::GuildTributeDonateItemRequest_Struct,
        emu::GuildTributeDonateItemRequest_Struct,
    ) = exact(op, d)?;
    cp!(
        emu,
        eq,
        r#type,
        slot,
        sub_index,
        aug_index,
        unknown10,
        quantity,
        tribute_master_id,
        unknown20,
        guild_id,
        unknown28,
        unknown32
    );
    let iss = rof2::InventorySlot_Struct {
        Type: eq.r#type as i16,
        Unknown02: 0,
        Slot: eq.slot as i16,
        SubIndex: eq.sub_index as i16,
        AugIndex: eq.aug_index as i16,
        Unknown01: 0,
    };
    emu.slot = rof2_to_server_slot(iss) as u16;
    done(op, &emu)
}

fn inspect_request(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::Inspect_Struct, emu::Inspect_Struct) = exact(op, d)?;
    cp!(emu, eq, TargetID, PlayerID);
    done(op, &emu)
}

fn item_link_click(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::ItemViewRequest_Struct, emu::ItemViewRequest_Struct) = exact(op, d)?;
    emu.item_id = eq.item_id;
    emu.augments = eq.augments;
    cp!(emu, eq, link_hash, icon);
    done(op, &emu)
}

fn item_verify_request(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (
        rof2::ItemVerifyRequest_Struct,
        emu::ItemVerifyRequest_Struct,
    ) = exact(op, d)?;
    emu.slot = rof2_to_server_slot(eq.inventory_slot) as i32;
    emu.target = eq.target;
    done(op, &emu)
}

fn load_spell_set(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::LoadSpellSet_Struct, emu::LoadSpellSet_Struct) = exact(op, d)?;
    let src = eq.spell;
    let mut dst = emu.spell;
    for i in 0..ec::spells::SPELL_GEM_COUNT as usize {
        dst[i] = if src[i] == 0 {
            0xFFFF_FFFF
        } else {
            src[i] as u32
        };
    }
    emu.spell = dst;
    done(op, &emu)
}

fn loot_item(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::LootingItem_Struct, emu::LootingItem_Struct) = exact(op, d)?;
    cp!(emu, eq, lootee, looter);
    emu.slot_id = rof2_to_server_corpse_main_slot(eq.slot_id as u32) as u16;
    emu.auto_loot = eq.auto_loot;
    done(op, &emu)
}

fn move_item(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::MoveItem_Struct, emu::MoveItem_Struct) = exact(op, d)?;
    emu.from_slot = rof2_to_server_slot(eq.from_slot);
    emu.to_slot = rof2_to_server_slot(eq.to_slot);
    emu.number_in_stack = eq.number_in_stack;
    done(op, &emu)
}

fn pet_commands(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::PetCommand_Struct, emu::PetCommand_Struct) = exact(op, d)?;
    cp!(emu, eq, command, target);
    done(op, &emu)
}

fn raid_invite(op: EmuOp, d: &[u8]) -> Result<Out> {
    if d.len() < pod::size::<rof2::RaidGeneral_Struct>() {
        return Err(Error::Invalid(op));
    }
    let action: u32 = pod::read(d)?;
    match action as i32 {
        ec::raidSetMotd => {
            type Q = rof2::RaidMOTD_Struct;
            let len = cstr_at(d, offset_of!(Q, motd))?.len();
            let eq: rof2::RaidGeneral_Struct = pod::read(d)?;
            let mut emu: emu::RaidMOTD_Struct = zeroed();
            emu.general.action = eq.action;
            emu.general.parameter = eq.parameter;
            out_str!(emu, d, Q, general.leader_name);
            out_str!(emu, d, Q, general.player_name);
            out_str!(emu, d, Q, motd);
            let mut v = pod::to_vec(&emu);
            v.resize(v.len() + len + 1, 0);
            Ok((op, v))
        }
        ec::raidSetNote => {
            type Q = rof2::RaidNote_Struct;
            let len = cstr_at(d, offset_of!(Q, note))?.len();
            let eq: rof2::RaidGeneral_Struct = pod::read(d)?;
            let mut emu: emu::RaidNote_Struct = zeroed();
            emu.general.action = eq.action;
            emu.general.parameter = eq.parameter;
            out_str!(emu, d, Q, general.leader_name);
            out_str!(emu, d, Q, general.player_name);
            out_str!(emu, d, Q, note);
            let mut v = pod::to_vec(&emu);
            v.resize(v.len() + len + 1, 0);
            Ok((op, v))
        }
        _ => {
            type Q = rof2::RaidGeneral_Struct;
            let eq: Q = pod::read(d)?;
            let mut emu: emu::RaidGeneral_Struct = zeroed();
            cp!(emu, eq, action, parameter);
            out_str!(emu, d, Q, leader_name);
            out_str!(emu, d, Q, player_name);
            done(op, &emu)
        }
    }
}

fn read_book(op: EmuOp, d: &[u8]) -> Result<Out> {
    type Q = rof2::BookRequest_Struct;
    let (eq, mut emu): (Q, emu::BookRequest_Struct) = exact(op, d)?;
    emu.r#type = eq.r#type as u8;
    emu.invslot = rof2_to_server_typeless_slot(eq.invslot, POSS) as i16;
    emu.target_id = eq.target_id as i32;
    emu.window = eq.window as u8;
    buf::strn0cpy(chars_mut(&mut emu.txtfile), d, offset_of!(Q, txtfile))?;
    done(op, &emu)
}

fn recipe_auto_combine(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (
        rof2::RecipeAutoCombine_Struct,
        emu::RecipeAutoCombine_Struct,
    ) = exact(op, d)?;
    cp!(emu, eq, object_type, some_id);
    emu.unknown1 = rof2_to_server_slot(eq.container_slot);
    cp!(emu, eq, recipe_id, reply_code);
    done(op, &emu)
}

fn rezz_answer(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::Resurrect_Struct, emu::Resurrect_Struct) = exact(op, d)?;
    cp!(emu, eq, zone_id, instance_id, y, x, z, spellid, action);
    emu.your_name = eq.your_name;
    emu.rezzer_name = eq.rezzer_name;
    emu.corpse_name = eq.corpse_name;
    done(op, &emu)
}

fn save(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::Save_Struct, emu::Save_Struct) = exact(op, d)?;
    emu.unknown00 = eq.unknown00;
    done(op, &emu)
}

fn set_server_filter(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::SetServerFilter_Struct, emu::SetServerFilter_Struct) = exact(op, d)?;
    let f = eq.filters;
    emu.filters = f[..29].try_into().unwrap();
    done(op, &emu)
}

fn shop_player_buy(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::Merchant_Sell_Struct, emu::Merchant_Sell_Struct) = exact(op, d)?;
    cp!(emu, eq, npcid, playerid, itemslot, quantity, price);
    done(op, &emu)
}

fn shop_player_sell(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (
        rof2::Merchant_Purchase_Struct,
        emu::Merchant_Purchase_Struct,
    ) = exact(op, d)?;
    emu.npcid = eq.npcid;
    emu.itemslot = rof2_to_server_typeless_slot(eq.inventory_slot, POSS);
    cp!(emu, eq, quantity, price);
    done(op, &emu)
}

fn shop_send_parcel(op: EmuOp, d: &[u8]) -> Result<Out> {
    type Q = rof2::Parcel_Struct;
    let (eq, mut emu): (Q, emu::Parcel_Struct) = exact(op, d)?;
    cp!(emu, eq, npc_id, quantity, money_flag);
    emu.item_slot = rof2_to_server_typeless_slot(eq.inventory_slot, POSS);
    buf::strn0cpy(chars_mut(&mut emu.send_to), d, offset_of!(Q, send_to))?;
    buf::strn0cpy(chars_mut(&mut emu.note), d, offset_of!(Q, note))?;
    done(op, &emu)
}

fn trader(op: EmuOp, d: &[u8]) -> Result<Out> {
    let action: u32 = pod::read(d)?;
    match action as i32 {
        BTA::BeginTraderMode => {
            let (eq, mut emu): (rof2::BeginTrader_Struct, emu::ClickTrader_Struct) = exact(op, d)?;
            emu.action = ec::TraderOn as u32;
            emu.item_cost = eq.item_cost;
            let items = eq.items;
            let mut sn = emu.serial_number;
            for (i, it) in items.iter().enumerate() {
                // std::string(x.serial_number) over a copy of the 18-byte struct
                let raw: Vec<u8> = pod::chars(&it.serial_number)
                    .iter()
                    .copied()
                    .chain([it.unknown_018])
                    .collect();
                sn[i] = to_unsigned(field_str(&raw), false, 0) as i64;
            }
            emu.serial_number = sn;
            done(op, &emu)
        }
        BTA::EndTraderMode => {
            let (eq, mut emu): (rof2::Trader_ShowItems_Struct, emu::Trader_ShowItems_Struct) =
                exact(op, d)?;
            emu.action = ec::TraderOff as u32;
            emu.entity_id = eq.entity_id;
            done(op, &emu)
        }
        BTA::PriceUpdate => {
            type Q = rof2::TraderPriceUpdate_Struct;
            let (eq, mut emu): (Q, emu::TraderPriceUpdate_Struct) = exact(op, d)?;
            emu.Action = ec::PriceUpdate as u32;
            emu.SerialNumber =
                to_unsigned(cstr_at(d, offset_of!(Q, serial_number))?, false, 0) as i32;
            emu.NewPrice = eq.new_price;
            done(op, &emu)
        }
        _ => Ok((op, d.to_vec())), // ListTraderItems and unknown actions pass through
    }
}

fn trader_buy(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::TraderBuy_Struct, emu::TraderBuy_Struct) = exact(op, d)?;
    cp!(emu, eq, action, price, trader_id, item_id, quantity);
    emu.item_name = eq.item_name;
    done(op, &emu)
}

fn trader_shop(op: EmuOp, d: &[u8]) -> Result<Out> {
    let action: u32 = pod::read(d)?;
    match action as i32 {
        BTA::BazaarSearch => {
            type Q = rof2::BazaarSearch_Struct;
            let (eq, mut emu): (Q, emu::BazaarSearchCriteria_Struct) = exact(op, d)?;
            emu.action = ec::BazaarSearch as u32;
            emu.r#type = if eq.r#type == u32::MAX {
                u8::MAX as u32
            } else {
                eq.r#type
            };
            cp!(
                emu,
                eq,
                item_stat,
                max_cost,
                min_cost,
                max_level,
                min_level,
                race,
                slot,
                trader_id,
                _class,
                prestige,
                search_scope,
                max_results,
                augment
            );
            out_str!(emu, d, Q, item_name);
            Ok((OP_BazaarSearch, pod::to_vec(&emu)))
        }
        BTA::ClickTrader => {
            let (eq, mut emu): (rof2::TraderClick_Struct, emu::TraderClick_Struct) = exact(op, d)?;
            emu.Code = ec::ClickTrader as u32;
            emu.TraderID = eq.trader_id;
            emu.Approval = eq.unknown_008;
            done(op, &emu)
        }
        BTA::BazaarInspect => {
            type Q = rof2::BazaarInspect_Struct;
            let (eq, mut emu): (Q, emu::BazaarInspect_Struct) = exact(op, d)?;
            cp!(emu, eq, item_id, trader_id);
            emu.action = ec::BazaarInspect as u32;
            emu.serial_number =
                to_unsigned(cstr_at(d, offset_of!(Q, serial_number))?, true, 0) as u32;
            Ok((OP_BazaarSearch, pod::to_vec(&emu)))
        }
        BTA::FirstOpenSearch | BTA::WelcomeMessage => Ok((OP_BazaarSearch, d.to_vec())),
        BTA::BuyTraderItem => {
            type Q = rof2::TraderBuy_Struct;
            let (eq, mut emu): (Q, emu::TraderBuy_Struct) = exact(op, d)?;
            cp!(
                emu,
                eq,
                action,
                method,
                trader_id,
                item_id,
                price,
                already_sold,
                quantity
            );
            out_str!(emu, d, Q, buyer_name);
            out_str!(emu, d, Q, seller_name);
            out_str!(emu, d, Q, item_name);
            out_str!(emu, d, Q, serial_number);
            Ok((OP_TraderBuy, pod::to_vec(&emu)))
        }
        _ => Ok((op, d.to_vec())),
    }
}

fn trade_skill_combine(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::NewCombine_Struct, emu::NewCombine_Struct) = exact(op, d)?;
    emu.container_slot = rof2_to_server_slot(eq.container_slot) as i16;
    emu.guildtribute_slot = rof2_to_server_slot(eq.guildtribute_slot) as i16;
    done(op, &emu)
}

fn tribute_item(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::TributeItem_Struct, emu::TributeItem_Struct) = exact(op, d)?;
    emu.slot = rof2_to_server_slot(eq.inventory_slot);
    cp!(emu, eq, quantity, tribute_master_id, tribute_points);
    done(op, &emu)
}

fn who_all_request(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::Who_All_Struct, emu::Who_All_Struct) = exact(op, d)?;
    emu.whom = eq.whom;
    cp!(
        emu, eq, wrace, wclass, lvllow, lvlhigh, gmlookup, guildid, r#type
    );
    done(op, &emu)
}

fn vet_claim_request(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::VeteranClaim, emu::VeteranClaim) = exact(op, d)?;
    emu.claim_id = eq.claim_id;
    done(op, &emu)
}

fn zone_change(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::ZoneChange_Struct, emu::ZoneChange_Struct) = exact(op, d)?;
    emu.char_name = eq.char_name;
    cp!(emu, eq, zoneID, instanceID, y, x, z, zone_reason, success);
    done(op, &emu)
}

fn zone_entry(op: EmuOp, d: &[u8]) -> Result<Out> {
    let (eq, mut emu): (rof2::ClientZoneEntry_Struct, emu::ClientZoneEntry_Struct) = exact(op, d)?;
    emu.char_name = eq.char_name;
    done(op, &emu)
}
