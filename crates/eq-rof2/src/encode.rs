//! ENCODE(...) handlers of rof2.cpp: emu struct -> RoF2 wire packets.
//! Fixed-size encoders live here; variable-length ones in `enc_var`, trading/bazaar/barter in
//! `enc_trade`, and the big login/zone-in packets in `enc_big`.
#![allow(non_upper_case_globals)] // opcode names mirror the C++

use crate::buf::{self, W};
use crate::consts::{eq as ec, rof2 as rc};
use crate::ops::*;
use crate::pod::{self, Pod, chars_mut, zeroed};
use crate::slots::*;
use crate::structs::{emu, rof2};
use crate::{Context, EmuOp, Error, Result};
use core::mem::offset_of;

#[path = "enc_big.rs"]
mod enc_big;
#[path = "enc_trade.rs"]
mod enc_trade;
#[path = "enc_var.rs"]
mod enc_var;

pub(crate) type Out = Vec<(EmuOp, Vec<u8>)>;

/// ENCODE_LENGTH_EXACT + SETUP_DIRECT_ENCODE's emu view.
pub(crate) fn exact<T: Pod>(op: EmuOp, d: &[u8]) -> Result<T> {
    if d.len() != pod::size::<T>() {
        return Err(Error::BadSize {
            op,
            got: d.len(),
            want: pod::size::<T>(),
        });
    }
    pod::read(d)
}

/// ENCODE_LENGTH_ATLEAST
pub(crate) fn atleast<T: Pod>(op: EmuOp, d: &[u8]) -> Result<T> {
    if d.len() < pod::size::<T>() {
        return Err(Error::BadSize {
            op,
            got: d.len(),
            want: pod::size::<T>(),
        });
    }
    pod::read(d)
}

pub(crate) fn push<T: Pod>(o: &mut Out, op: EmuOp, t: &T) {
    o.push((op, pod::to_vec(t)));
}

/// OUT(x): `eq->x = emu->x;` with C++ implicit numeric conversion.
macro_rules! cp {
    ($d:ident, $s:ident, $( $f:ident $(. $g:ident)* $([$i:expr])? ),+ $(,)?) => {
        $( $d.$f$(.$g)*$([$i])? = $s.$f$(.$g)*$([$i])? as _; )+
    };
}
pub(crate) use cp;

/// OUT_str(x): strncpy(eq->x, emu->x, sizeof(eq->x)); eq->x[last] = 0. Reads from the emu
/// buffer `d` at the field offset, exactly as far as strncpy would.
macro_rules! out_str {
    ($eq:ident, $d:ident, $T:ty, $($f:ident).+) => {{
        let dst = chars_mut(&mut $eq.$($f).+);
        buf::strncpy(dst, $d, offset_of!($T, $($f).+))?;
        let n = dst.len();
        dst[n - 1] = 0;
    }};
}
pub(crate) use out_str;

/// strn0cpy(eq->x, emu->x, sizeof(eq->x))
macro_rules! out_strn0 {
    ($eq:ident, $d:ident, $T:ty, $($f:ident).+) => {{
        buf::strn0cpy(chars_mut(&mut $eq.$($f).+), $d, offset_of!($T, $($f).+))?;
    }};
}
pub(crate) use out_strn0;

/// memcpy(dst, d + off, dst.len())
pub(crate) fn memcpy(dst: &mut [u8], d: &[u8], off: usize) -> Result<()> {
    let src = d.get(off..off + dst.len()).ok_or(Error::Short {
        need: off + dst.len(),
        got: d.len(),
    })?;
    dst.copy_from_slice(src);
    Ok(())
}

macro_rules! table {
    ($( $op:ident => $f:path ),* $(,)?) => {
        pub(crate) const ENCODERS: &[EmuOp] = &[$($op),*];
        pub(crate) fn encode(ctx: &Context, op: EmuOp, d: &[u8]) -> Result<Out> {
            let mut o = Out::new();
            match op {
                $( $op => $f(ctx, op, d, &mut o)?, )*
                _ => o.push((op, d.to_vec())), // PassEncoder
            }
            Ok(o)
        }
    };
}

// Order and membership follow rof2_ops.h.
table! {
    OP_SendMembershipDetails => membership_details,
    OP_TraderShop => enc_trade::trader_shop,
    OP_TraderDelItem => enc_trade::trader_del_item,
    OP_Action => action,
    OP_AdventureMerchantSell => adventure_merchant_sell,
    OP_AltCurrency => alt_currency,
    OP_AltCurrencySell => alt_currency_sell,
    OP_Animation => animation,
    OP_ApplyPoison => apply_poison,
    OP_AugmentInfo => augment_info,
    OP_Barter => enc_trade::barter,
    OP_BazaarSearch => enc_trade::bazaar_search,
    OP_BecomeTrader => enc_trade::become_trader,
    OP_BeginCast => begin_cast,
    OP_BlockedBuffs => blocked_buffs,
    OP_Buff => buff,
    OP_BuffCreate => enc_var::buff_create,
    OP_BuyerItems => enc_trade::buyer_items,
    OP_CancelTrade => cancel_trade,
    OP_CastSpell => cast_spell,
    OP_ChannelMessage => enc_var::channel_message,
    OP_CharInventory => enc_big::char_inventory,
    OP_ClickObjectAction => click_object_action,
    OP_Consider => consider,
    OP_Damage => damage,
    OP_DeleteCharge => move_item,
    OP_DeleteItem => delete_item,
    OP_DeleteSpawn => delete_spawn,
    OP_DisciplineUpdate => discipline_update,
    OP_DzChooseZone => enc_var::dz_choose_zone,
    OP_DzExpeditionEndsWarning => dz_expedition_ends_warning,
    OP_DzExpeditionInfo => dz_expedition_info,
    OP_DzExpeditionInvite => dz_expedition_invite,
    OP_DzExpeditionLockoutTimers => enc_var::dz_lockout_timers,
    OP_DzMemberList => enc_var::dz_member_list,
    OP_DzMemberListName => dz_member_list_name,
    OP_DzMemberListStatus => enc_var::dz_member_list_status,
    OP_DzSetLeaderName => dz_set_leader_name,
    OP_Emote => enc_var::emote,
    OP_EvolveItem => enc_big::evolve_item,
    OP_ExpansionInfo => expansion_info,
    OP_FormattedMessage => enc_var::formatted_message,
    OP_GMLastName => gm_last_name,
    OP_GMTrainSkillConfirm => gm_train_skill_confirm,
    OP_GroundSpawn => enc_var::ground_spawn,
    OP_GroupCancelInvite => group_cancel_invite,
    OP_GroupFollow => group_follow,
    OP_GroupFollow2 => group_follow,
    OP_GroupInvite => group_invite,
    OP_GroupUpdate => enc_var::group_update,
    OP_GuildBank => enc_var::guild_bank,
    OP_GuildMemberList => enc_var::guild_member_list,
    OP_GuildMemberUpdate => guild_member_update,
    OP_GuildsList => enc_var::guilds_list,
    OP_GuildTributeDonateItem => guild_tribute_donate_item,
    OP_HPUpdate => hp_update,
    OP_Illusion => illusion,
    OP_InspectBuffs => inspect_buffs,
    OP_InspectRequest => inspect_request,
    OP_ItemLinkResponse => enc_big::item_packet,
    OP_ItemPacket => enc_big::item_packet,
    OP_ItemPreviewRequest => enc_big::item_preview_request,
    OP_ItemVerifyReply => item_verify_reply,
    OP_LeadershipExpUpdate => leadership_exp_update,
    OP_LogServer => log_server,
    OP_LootItem => loot_item,
    OP_MercenaryDataResponse => enc_var::mercenary_data_response,
    OP_MercenaryDataUpdate => enc_var::mercenary_data_update,
    OP_MoveItem => move_item,
    OP_NewSpawn => enc_big::zone_spawns,
    OP_NewZone => new_zone,
    OP_OnLevelMessage => on_level_message,
    OP_PetBuffWindow => enc_var::pet_buff_window,
    OP_PlayerProfile => enc_big::player_profile,
    OP_RaidJoin => enc_var::raid_join,
    OP_RaidUpdate => enc_var::raid_update,
    OP_ReadBook => read_book,
    OP_RecipeAutoCombine => recipe_auto_combine,
    OP_RemoveBlockedBuffs => blocked_buffs,
    OP_RequestClientZoneChange => request_client_zone_change,
    OP_RespondAA => respond_aa,
    OP_RezzRequest => rezz_request,
    OP_SendAATable => enc_var::send_aa_table,
    OP_SendCharInfo => enc_big::send_char_info,
    OP_SendMembership => membership,
    OP_SendZonepoints => enc_var::send_zonepoints,
    OP_SetGuildRank => set_guild_rank,
    OP_ShopPlayerBuy => shop_player_buy,
    OP_ShopPlayerSell => shop_player_sell,
    OP_SkillUpdate => skill_update,
    OP_SomeItemPacketMaybe => some_item_packet_maybe,
    OP_SpawnAppearance => spawn_appearance,
    OP_SpawnDoor => enc_var::spawn_door,
    OP_SpecialMesg => enc_var::special_mesg,
    OP_Stun => stun,
    OP_TargetBuffs => enc_var::buff_create,
    OP_TaskDescription => enc_var::task_description,
    OP_TaskHistoryReply => enc_var::task_history_reply,
    OP_Track => enc_var::track,
    OP_Trader => enc_trade::trader,
    OP_TraderBuy => enc_trade::trader_buy,
    OP_TributeInfo => enc_var::tribute_info,
    OP_TributeItem => tribute_item,
    OP_VetClaimReply => vet_claim_reply,
    OP_VetRewardsAvaliable => enc_var::vet_rewards_available,
    OP_WearChange => wear_change,
    OP_WhoAllResponse => enc_var::who_all_response,
    OP_ZoneChange => zone_change,
    OP_ZoneEntry => enc_big::zone_spawns,
    OP_ZonePlayerToBind => enc_var::zone_player_to_bind,
    OP_ZoneServerInfo => zone_server_info,
    OP_ZoneSpawns => enc_big::zone_spawns,
    OP_CrystalCountUpdate => crystal_count_update,
}

type E = emu::Membership_Details_Struct;
fn membership_details(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: E = exact(op, d)?;
    let mut eq: rof2::Membership_Details_Struct = zeroed();
    eq.membership_setting_count = 72;
    // The C++ indexes the emu arrays with the emu counts; stay inside both structs.
    let sz = pod::size::<emu::Membership_Setting_Struct>();
    for i in 0..emu.membership_setting_count as usize {
        let s: emu::Membership_Setting_Struct = pod::read_at(d, offset_of!(E, settings) + i * sz)?;
        let mut t = *eq
            .settings
            .get(i)
            .ok_or(Error::Malformed("membership settings overflow"))?;
        cp!(t, s, setting_index, setting_id, setting_value);
        eq.settings[i] = t;
    }
    let esz = pod::size::<emu::Membership_Entry_Struct>();
    eq.race_entry_count = emu.race_entry_count;
    for i in 0..emu.race_entry_count as usize {
        let s: emu::Membership_Entry_Struct =
            pod::read_at(d, offset_of!(E, membership_races) + i * esz)?;
        let t = eq
            .membership_races
            .get_mut(i)
            .ok_or(Error::Malformed("membership races overflow"))?;
        cp!(t, s, purchase_id, bitwise_entry);
    }
    eq.class_entry_count = emu.class_entry_count;
    for i in 0..emu.class_entry_count as usize {
        let s: emu::Membership_Entry_Struct =
            pod::read_at(d, offset_of!(E, membership_classes) + i * esz)?;
        let t = eq
            .membership_classes
            .get_mut(i)
            .ok_or(Error::Malformed("membership classes overflow"))?;
        cp!(t, s, purchase_id, bitwise_entry);
    }
    eq.exit_url_length = emu.exit_url_length;
    eq.exit_url_length2 = emu.exit_url_length2;
    push(o, op, &eq);
    Ok(())
}

fn membership(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::Membership_Struct = exact(op, d)?;
    let mut eq: rof2::Membership_Struct = zeroed();
    cp!(eq, emu, membership, races, classes);
    eq.entrysize = 25;
    let mut entries = eq.entries;
    for i in 0..emu.entrysize as usize {
        let v: i32 = pod::read_at(d, offset_of!(emu::Membership_Struct, entries) + i * 4)?;
        *entries
            .get_mut(i)
            .ok_or(Error::Malformed("membership entries overflow"))? = v;
    }
    entries[21..25].fill(1);
    eq.entries = entries;
    push(o, op, &eq);
    Ok(())
}

fn action(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::Action_Struct = exact(op, d)?;
    let mut eq: rof2::ActionAlt_Struct = zeroed();
    cp!(eq, emu, target, source, level);
    eq.instrument_mod = 1.0f32 + (emu.instrument_mod.wrapping_sub(10)) as f32 / 10.0f32;
    cp!(
        eq,
        emu,
        force,
        hit_heading,
        hit_pitch,
        r#type,
        spell,
        spell_level,
        effect_flag
    );
    eq.slot.Type = ec::INVALID_INDEX as _;
    eq.slot.Slot = ec::INVALID_INDEX as _;
    eq.slot.SubIndex = ec::INVALID_INDEX as _;
    eq.slot.AugIndex = ec::INVALID_INDEX as _;
    push(o, op, &eq);
    Ok(())
}

fn adventure_merchant_sell(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::Adventure_Sell_Struct = exact(op, d)?;
    let mut eq: rof2::Adventure_Sell_Struct = zeroed();
    eq.unknown000 = 1;
    eq.npcid = emu.npcid;
    eq.inventory_slot = server_to_rof2_typeless_slot(emu.slot, ec::invtype::typePossessions);
    cp!(eq, emu, charges, sell_price);
    push(o, op, &eq);
    Ok(())
}

fn alt_currency(_: &Context, _op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let opcode: u32 = pod::read(d)?;
    if opcode == ec::AlternateCurrencyMode::Populate {
        let p: emu::AltCurrencyPopulate_Struct = pod::read(d)?;
        let esz = pod::size::<rof2::AltCurrencyPopulateEntry_Struct>();
        let hdr = pod::size::<rof2::AltCurrencyPopulate_Struct>();
        // the entries the count names must be in the input: nothing is allocated for a count alone
        let need = 8usize.saturating_add(
            pod::size::<emu::AltCurrencyPopulateEntry_Struct>().saturating_mul(p.count as usize),
        );
        if d.len() < need {
            return Err(Error::Short { need, got: d.len() });
        }
        let mut out = vec![0u8; hdr + esz * p.count as usize];
        out[0..4].copy_from_slice(&p.opcode.to_le_bytes());
        out[4..8].copy_from_slice(&p.count.to_le_bytes());
        for i in 0..p.count as usize {
            let s: emu::AltCurrencyPopulateEntry_Struct = pod::read_at(
                d,
                8 + i * pod::size::<emu::AltCurrencyPopulateEntry_Struct>(),
            )?;
            let mut e: rof2::AltCurrencyPopulateEntry_Struct = zeroed();
            cp!(
                e,
                s,
                currency_number,
                unknown00,
                currency_number2,
                item_id,
                item_icon,
                stack_size
            );
            e.display = (s.stack_size > 0) as u8;
            pod::write_at(&mut out, hdr + i * esz, &e)?;
        }
        o.push((OP_AltCurrency, out));
    } else {
        let n = pod::size::<emu::AltCurrencyUpdate_Struct>();
        o.push((
            OP_AltCurrency,
            d.get(..n)
                .ok_or(Error::Short {
                    need: n,
                    got: d.len(),
                })?
                .to_vec(),
        ));
    }
    Ok(())
}

fn alt_currency_sell(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::AltCurrencySellItem_Struct = exact(op, d)?;
    let mut eq: rof2::AltCurrencySellItem_Struct = zeroed();
    eq.merchant_entity_id = emu.merchant_entity_id;
    eq.inventory_slot = server_to_rof2_typeless_slot(emu.slot_id, ec::invtype::typePossessions);
    cp!(eq, emu, charges, cost);
    push(o, op, &eq);
    Ok(())
}

fn animation(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::Animation_Struct = exact(op, d)?;
    let mut eq: rof2::Animation_Struct = zeroed();
    cp!(eq, emu, spawnid, action, speed);
    push(o, op, &eq);
    Ok(())
}

fn apply_poison(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::ApplyPoison_Struct = exact(op, d)?;
    let mut eq: rof2::ApplyPoison_Struct = zeroed();
    eq.inventorySlot =
        server_to_rof2_typeless_slot(emu.inventorySlot, ec::invtype::typePossessions);
    eq.success = emu.success;
    push(o, op, &eq);
    Ok(())
}

fn augment_info(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::AugmentInfo_Struct = exact(op, d)?;
    let mut eq: rof2::AugmentInfo_Struct = zeroed();
    cp!(eq, emu, itemid, window);
    out_strn0!(eq, d, emu::AugmentInfo_Struct, augment_info);
    push(o, op, &eq);
    Ok(())
}

fn begin_cast(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::BeginCast_Struct = pod::read(d)?;
    let mut eq: rof2::BeginCast_Struct = zeroed();
    cp!(eq, emu, spell_id, caster_id, cast_time);
    push(o, op, &eq);
    Ok(())
}

fn blocked_buffs(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::BlockedBuffs_Struct = exact(op, d)?;
    let mut eq: rof2::BlockedBuffs_Struct = zeroed();
    let mut ids = [-1i32; rc::BLOCKED_BUFF_COUNT as usize];
    ids[..ec::BLOCKED_BUFF_COUNT as usize].copy_from_slice(&{ emu.SpellID });
    eq.SpellID = ids;
    cp!(eq, emu, Count, Pet, Initialise, Flags);
    push(o, op, &eq);
    Ok(())
}

fn buff(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::SpellBuffPacket_Struct = exact(op, d)?;
    let mut eq: rof2::SpellBuffPacket_Struct = zeroed();
    eq.entityid = emu.entityid;
    cp!(eq, emu, buff.effect_type, buff.level);
    let bm = emu.buff.bard_modifier;
    eq.buff.bard_modifier = if bm == 10 { 1.0 } else { bm as f32 / 10.0 };
    cp!(
        eq,
        emu,
        buff.spellid,
        buff.duration,
        buff.player_id,
        buff.num_hits,
        buff.y,
        buff.x,
        buff.z
    );
    eq.slotid = server_to_rof2_buff_slot(emu.slotid as i32) as u32;
    eq.bufffade = if emu.bufffade == 1 { 1 } else { 2 };
    let fade = eq.bufffade == 1;
    push(o, op, &eq);
    if fade {
        // OP_BuffCreate removing the icon (29 bytes, the last 4 left zero)
        let mut w = W::fixed(29);
        w.u32(emu.entityid)?;
        w.u32(0)?;
        w.u8(0)?;
        w.u16(1)?;
        w.u32(eq.slotid)?;
        w.u32(0xffff_ffff)?;
        w.u32(0)?;
        w.u32(0)?;
        w.u8(0)?;
        w.u8(0)?;
        o.push((OP_BuffCreate, w.into_vec()));
    }
    Ok(())
}

fn cancel_trade(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::CancelTrade_Struct = exact(op, d)?;
    let mut eq: rof2::CancelTrade_Struct = zeroed();
    cp!(eq, emu, fromid, action);
    push(o, op, &eq);
    Ok(())
}

fn cast_spell(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::CastSpell_Struct = exact(op, d)?;
    let mut eq: rof2::CastSpell_Struct = zeroed();
    eq.slot = server_to_rof2_casting_slot(emu.slot);
    eq.spell_id = emu.spell_id;
    eq.inventory_slot = server_to_rof2_slot(emu.inventoryslot);
    eq.target_id = emu.target_id;
    push(o, op, &eq);
    Ok(())
}

fn click_object_action(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::ClickObjectAction_Struct = exact(op, d)?;
    let mut eq: rof2::ClickObjectAction_Struct = zeroed();
    eq.drop_id = emu.drop_id;
    eq.unknown04 = -1;
    eq.unknown08 = -1;
    cp!(eq, emu, r#type, icon);
    out_str!(eq, d, emu::ClickObjectAction_Struct, object_name);
    push(o, op, &eq);
    Ok(())
}

fn consider(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::Consider_Struct = exact(op, d)?;
    let mut eq: rof2::Consider_Struct = zeroed();
    cp!(eq, emu, playerid, targetid, faction, level, pvpcon);
    push(o, op, &eq);
    Ok(())
}

fn damage(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::CombatDamage_Struct = exact(op, d)?;
    let mut eq: rof2::CombatDamage_Struct = zeroed();
    cp!(
        eq,
        emu,
        target,
        source,
        r#type,
        spellid,
        damage,
        force,
        hit_heading,
        hit_pitch,
        special
    );
    push(o, op, &eq);
    Ok(())
}

/// Also OP_DeleteCharge (ENCODE_FORWARD keeps the original opcode).
fn move_item(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::MoveItem_Struct = exact(op, d)?;
    let mut eq: rof2::MoveItem_Struct = zeroed();
    eq.from_slot = server_to_rof2_slot(emu.from_slot);
    eq.to_slot = server_to_rof2_slot(emu.to_slot);
    eq.number_in_stack = emu.number_in_stack;
    push(o, op, &eq);
    Ok(())
}

fn delete_item(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::DeleteItem_Struct = exact(op, d)?;
    let mut eq: rof2::DeleteItem_Struct = zeroed();
    eq.from_slot = server_to_rof2_slot(emu.from_slot);
    eq.to_slot = server_to_rof2_slot(emu.to_slot);
    eq.number_in_stack = emu.number_in_stack;
    push(o, op, &eq);
    Ok(())
}

fn delete_spawn(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::DeleteSpawn_Struct = exact(op, d)?;
    let mut eq: rof2::DeleteSpawn_Struct = zeroed();
    eq.spawn_id = emu.spawn_id;
    eq.unknown04 = 1;
    push(o, op, &eq);
    Ok(())
}

fn discipline_update(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let _: emu::Disciplines_Struct = exact(op, d)?;
    let mut eq: rof2::Disciplines_Struct = zeroed();
    // memcpy(&eq->values, &emu->values, sizeof(emu struct))
    let mut v = [0u8; 1200];
    v[..d.len()].copy_from_slice(d);
    eq.values = pod::read(&v)?;
    push(o, op, &eq);
    Ok(())
}

fn dz_expedition_ends_warning(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::ExpeditionExpireWarning = exact(op, d)?;
    let mut eq: rof2::ExpeditionExpireWarning = zeroed();
    eq.minutes_remaining = emu.minutes_remaining;
    push(o, op, &eq);
    Ok(())
}

fn dz_expedition_info(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type T = emu::DynamicZoneInfo_Struct;
    let emu: T = exact(op, d)?;
    let mut eq: rof2::DynamicZoneInfo_Struct = zeroed();
    cp!(eq, emu, client_id, assigned, max_players);
    out_strn0!(eq, d, T, dz_name);
    out_strn0!(eq, d, T, leader_name);
    push(o, op, &eq);
    Ok(())
}

fn dz_expedition_invite(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type T = emu::ExpeditionInvite_Struct;
    let emu: T = exact(op, d)?;
    let mut eq: rof2::ExpeditionInvite_Struct = zeroed();
    eq.client_id = emu.client_id;
    out_strn0!(eq, d, T, inviter_name);
    out_strn0!(eq, d, T, expedition_name);
    eq.swapping = emu.swapping;
    out_strn0!(eq, d, T, swap_name);
    cp!(eq, emu, dz_zone_id, dz_instance_id);
    push(o, op, &eq);
    Ok(())
}

fn dz_set_leader_name(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type T = emu::DynamicZoneLeaderName_Struct;
    let emu: T = exact(op, d)?;
    let mut eq: rof2::DynamicZoneLeaderName_Struct = zeroed();
    eq.client_id = emu.client_id;
    out_strn0!(eq, d, T, leader_name);
    push(o, op, &eq);
    Ok(())
}

fn dz_member_list_name(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type T = emu::DynamicZoneMemberListName_Struct;
    let emu: T = exact(op, d)?;
    let mut eq: rof2::DynamicZoneMemberListName_Struct = zeroed();
    cp!(eq, emu, client_id, add_name);
    out_strn0!(eq, d, T, name);
    push(o, op, &eq);
    Ok(())
}

fn expansion_info(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::ExpansionInfo_Struct = exact(op, d)?;
    let mut eq: rof2::ExpansionInfo_Struct = zeroed();
    eq.Expansions = emu.Expansions;
    push(o, op, &eq);
    Ok(())
}

fn gm_last_name(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type T = emu::GMLastName_Struct;
    let emu: T = exact(op, d)?;
    let mut eq: rof2::GMLastName_Struct = zeroed();
    out_str!(eq, d, T, name);
    out_str!(eq, d, T, gmname);
    out_str!(eq, d, T, lastname);
    eq.unknown = emu.unknown;
    push(o, op, &eq);
    Ok(())
}

fn gm_train_skill_confirm(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type T = emu::GMTrainSkillConfirm_Struct;
    let emu: T = exact(op, d)?;
    let mut eq: rof2::GMTrainSkillConfirm_Struct = zeroed();
    cp!(eq, emu, SkillID, Cost, NewSkill);
    out_str!(eq, d, T, TrainerName);
    push(o, op, &eq);
    Ok(())
}

fn group_cancel_invite(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::GroupCancel_Struct = exact(op, d)?;
    let mut eq: rof2::GroupCancel_Struct = zeroed();
    eq.name1 = emu.name1;
    eq.name2 = emu.name2;
    eq.toggle = emu.toggle as _;
    push(o, op, &eq);
    Ok(())
}

/// OP_GroupFollow and OP_GroupFollow2
fn group_follow(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::GroupGeneric_Struct = exact(op, d)?;
    let mut eq: rof2::GroupFollow_Struct = zeroed();
    eq.name1 = emu.name1;
    eq.name2 = emu.name2;
    push(o, op, &eq);
    Ok(())
}

fn group_invite(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::GroupGeneric_Struct = exact(op, d)?;
    let mut eq: rof2::GroupInvite_Struct = zeroed();
    eq.invitee_name = emu.name1;
    eq.inviter_name = emu.name2;
    push(o, op, &eq);
    Ok(())
}

fn guild_member_update(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::GuildMemberUpdate_Struct = pod::read(d)?;
    let mut eq: rof2::GuildMemberUpdate_Struct = zeroed();
    eq.GuildID = emu.GuildID;
    memcpy(
        chars_mut(&mut eq.MemberName),
        d,
        offset_of!(emu::GuildMemberUpdate_Struct, MemberName),
    )?;
    cp!(eq, emu, InstanceID, ZoneID, LastSeen);
    eq.Unknown76 = 0;
    push(o, op, &eq);
    Ok(())
}

fn guild_tribute_donate_item(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::GuildTributeDonateItemReply_Struct = pod::read(d)?;
    let mut eq: rof2::GuildTributeDonateItemReply_Struct = zeroed();
    cp!(
        eq, emu, r#type, sub_index, aug_index, quantity, unknown10, unknown20, favor
    );
    let iss = server_to_rof2_slot(emu.slot as u32);
    eq.slot = iss.Slot as _;
    eq.sub_index = iss.SubIndex as _;
    push(o, op, &eq);
    Ok(())
}

fn hp_update(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::SpawnHPUpdate_Struct = pod::read(d)?;
    let mut eq: rof2::SpawnHPUpdate_Struct = zeroed();
    cp!(eq, emu, spawn_id, cur_hp, max_hp);
    push(o, op, &eq);
    Ok(())
}

fn illusion(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type T = emu::Illusion_Struct;
    let emu: T = exact(op, d)?;
    let mut eq: rof2::Illusion_Struct = zeroed();
    eq.spawnid = emu.spawnid;
    out_str!(eq, d, T, charname);
    cp!(
        eq,
        emu,
        race,
        unknown006[0],
        unknown006[1],
        gender,
        texture,
        helmtexture,
        face,
        hairstyle,
        haircolor,
        beard,
        beardcolor,
        size,
        drakkin_heritage,
        drakkin_tattoo,
        drakkin_details
    );
    eq.unknown316 = -1;
    push(o, op, &eq);
    Ok(())
}

fn inspect_buffs(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::InspectBuffs_Struct = exact(op, d)?;
    let mut eq: rof2::InspectBuffs_Struct = zeroed();
    let (mut s, mut t) = (eq.spell_id, eq.tics_remaining);
    let (es, et) = (emu.spell_id, emu.tics_remaining);
    s[..ec::BUFF_COUNT as usize].copy_from_slice(&es[..ec::BUFF_COUNT as usize]);
    t[..ec::BUFF_COUNT as usize].copy_from_slice(&et[..ec::BUFF_COUNT as usize]);
    (eq.spell_id, eq.tics_remaining) = (s, t);
    push(o, op, &eq);
    Ok(())
}

fn inspect_request(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::Inspect_Struct = exact(op, d)?;
    let mut eq: rof2::Inspect_Struct = zeroed();
    cp!(eq, emu, TargetID, PlayerID);
    push(o, op, &eq);
    Ok(())
}

fn item_verify_reply(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::ItemVerifyReply_Struct = exact(op, d)?;
    let mut eq: rof2::ItemVerifyReply_Struct = zeroed();
    eq.inventory_slot = server_to_rof2_slot(emu.slot as u32);
    cp!(eq, emu, spell, target);
    push(o, op, &eq);
    Ok(())
}

fn leadership_exp_update(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::LeadershipExpUpdate_Struct = pod::read(d)?;
    let mut eq: rof2::LeadershipExpUpdate_Struct = zeroed();
    cp!(
        eq,
        emu,
        group_leadership_exp,
        group_leadership_points,
        raid_leadership_exp,
        raid_leadership_points
    );
    push(o, op, &eq);
    Ok(())
}

fn log_server(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type T = emu::LogServer_Struct;
    let emu: T = exact(op, d)?;
    let mut eq: rof2::LogServer_Struct = zeroed();
    // plain strncpy, no forced terminator
    buf::strncpy(
        chars_mut(&mut eq.worldshortname),
        d,
        offset_of!(T, worldshortname),
    )?;
    cp!(eq, emu, enable_pvp, enable_FV);
    eq.unknown016 = 1;
    eq.unknown020[0] = 1;
    for i in [0, 1, 8, 9, 12, 14, 15, 16] {
        eq.unknown249[i] = 1;
    }
    let mut f = eq.unknown276;
    f[0] = 1.0;
    f[1] = 1.0;
    f[6] = 1.0;
    eq.unknown276 = f;
    push(o, op, &eq);
    Ok(())
}

fn loot_item(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::LootingItem_Struct = exact(op, d)?;
    let mut eq: rof2::LootingItem_Struct = zeroed();
    cp!(eq, emu, lootee, looter);
    eq.slot_id = server_to_rof2_corpse_main_slot(emu.slot_id as u32) as _;
    eq.auto_loot = emu.auto_loot;
    push(o, op, &eq);
    Ok(())
}

fn new_zone(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type T = emu::NewZone_Struct;
    let emu: T = pod::read(d)?;
    let mut eq: rof2::NewZone_Struct = zeroed();
    out_str!(eq, d, T, char_name);
    out_str!(eq, d, T, zone_short_name);
    out_str!(eq, d, T, zone_long_name);
    eq.ztype = emu.ztype;
    eq.fog_red = emu.fog_red;
    eq.fog_green = emu.fog_green;
    eq.fog_blue = emu.fog_blue;
    eq.fog_minclip = emu.fog_minclip;
    eq.fog_maxclip = emu.fog_maxclip;
    cp!(eq, emu, gravity, time_type);
    eq.rain_chance = emu.rain_chance;
    eq.rain_duration = emu.rain_duration;
    eq.snow_chance = emu.snow_chance;
    eq.snow_duration = emu.snow_duration;
    eq.unknown537 = [0xFF; 32];
    cp!(
        eq,
        emu,
        sky,
        zone_exp_multiplier,
        safe_y,
        safe_x,
        safe_z,
        max_z,
        underworld,
        minclip,
        maxclip
    );
    out_str!(eq, d, T, zone_short_name2);
    cp!(
        eq,
        emu,
        zone_id,
        zone_instance,
        suspend_buffs,
        fast_regen_hp,
        fast_regen_mana,
        fast_regen_endurance,
        underworld_teleport_index
    );
    eq.fog_density = emu.fog_density;
    eq.ZoneTimeZone = 0;
    eq.unknown571 = 0;
    eq.WaterMidi = 4;
    eq.DayMidi = 2;
    eq.NightMidi = 0;
    eq.SkyRelated2 = -1;
    eq.NPCAggroMaxDist = 600;
    eq.FilterID = 2008;
    cp!(eq, emu, lava_damage, min_lava_damage);
    eq.bDisallowManaStone = 1;
    eq.can_place_campsite = 2;
    eq.can_place_guild_banner = 2;
    eq.fishing_related = -1;
    eq.forage_related = -1;
    eq.blooming = 1.0;
    push(o, op, &eq);
    Ok(())
}

fn on_level_message(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type T = emu::OnLevelMessage_Struct;
    let emu: T = exact(op, d)?;
    let mut eq: rof2::OnLevelMessage_Struct = zeroed();
    eq.Title_Count = 128;
    eq.Title = emu.Title;
    eq.Text_Count = 4096;
    eq.Text = emu.Text;
    cp!(
        eq,
        emu,
        Buttons,
        SoundControls,
        Duration,
        PopupID,
        NegativeID
    );
    eq.ButtonName0_Count = 25;
    out_str!(eq, d, T, ButtonName0);
    eq.ButtonName1_Count = 25;
    out_str!(eq, d, T, ButtonName1);
    push(o, op, &eq);
    Ok(())
}

fn read_book(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type T = emu::BookText_Struct;
    let emu: T = atleast(op, d)?;
    let mut eq: rof2::BookRequest_Struct = zeroed();
    eq.window = if emu.window == 0xFF {
        0xFFFF_FFFF
    } else {
        emu.window as u32
    };
    eq.r#type = emu.r#type as _;
    eq.invslot =
        server_to_rof2_typeless_slot(emu.invslot as i32 as u32, rc::invtype::typePossessions);
    eq.target_id = emu.target_id as _;
    eq.can_cast = emu.can_cast as _;
    eq.can_scribe = emu.can_scribe as _;
    buf::strn0cpy(chars_mut(&mut eq.txtfile), d, offset_of!(T, booktext))?;
    push(o, op, &eq);
    Ok(())
}

fn recipe_auto_combine(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::RecipeAutoCombine_Struct = exact(op, d)?;
    let mut eq: rof2::RecipeAutoCombine_Struct = zeroed();
    cp!(eq, emu, object_type, some_id);
    eq.container_slot = server_to_rof2_slot(emu.unknown1);
    eq.unknown_slot = rof2::InventorySlot_Struct {
        Type: 8,
        Unknown02: 0,
        Slot: -1,
        SubIndex: -1,
        AugIndex: -1,
        Unknown01: 0,
    };
    cp!(eq, emu, recipe_id, reply_code);
    push(o, op, &eq);
    Ok(())
}

fn request_client_zone_change(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::RequestClientZoneChange_Struct = exact(op, d)?;
    let mut eq: rof2::RequestClientZoneChange_Struct = zeroed();
    cp!(eq, emu, zone_id, instance_id, y, x, z, heading);
    eq.r#type = 0x0b;
    eq.unknown004 = 0xffff_ffff;
    eq.unknown172 = 0x0168_b500;
    push(o, op, &eq);
    Ok(())
}

fn respond_aa(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::AATable_Struct = pod::read(d)?;
    let mut eq: rof2::AATable_Struct = zeroed();
    eq.aa_spent = emu.aa_spent as _;
    eq.aapoints_assigned = emu.aa_spent as _;
    for i in 0..ec::MAX_PP_AA_ARRAY as usize {
        let s = emu.aa_list[i];
        let mut t = eq.aa_list[i];
        cp!(t, s, AA, value, charges);
        eq.aa_list[i] = t;
    }
    push(o, op, &eq);
    Ok(())
}

fn rezz_request(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type T = emu::Resurrect_Struct;
    let emu: T = pod::read(d)?;
    let mut eq: rof2::Resurrect_Struct = zeroed();
    cp!(eq, emu, zone_id, instance_id, y, x, z);
    out_str!(eq, d, T, your_name);
    out_str!(eq, d, T, rezzer_name);
    eq.spellid = emu.spellid;
    out_str!(eq, d, T, corpse_name);
    eq.action = emu.action;
    push(o, op, &eq);
    Ok(())
}

fn set_guild_rank(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::GuildSetRank_Struct = exact(op, d)?;
    let mut eq: rof2::GuildSetRank_Struct = zeroed();
    eq.guild_id = emu.Unknown00;
    eq.rank = emu.rank;
    eq.member_name = emu.member_name;
    eq.banker = emu.banker;
    eq.unknown76 = 1;
    push(o, op, &eq);
    Ok(())
}

fn shop_player_buy(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::Merchant_Sell_Struct = exact(op, d)?;
    let mut eq: rof2::Merchant_Sell_Struct = zeroed();
    cp!(eq, emu, npcid, playerid, itemslot, quantity, price);
    push(o, op, &eq);
    Ok(())
}

fn shop_player_sell(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::Merchant_Purchase_Struct = exact(op, d)?;
    let mut eq: rof2::Merchant_Purchase_Struct = zeroed();
    eq.npcid = emu.npcid;
    eq.inventory_slot = server_to_rof2_typeless_slot(emu.itemslot, ec::invtype::typePossessions);
    cp!(eq, emu, quantity, price);
    push(o, op, &eq);
    Ok(())
}

fn skill_update(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::SkillUpdate_Struct = exact(op, d)?;
    let mut eq: rof2::SkillUpdate_Struct = zeroed();
    cp!(eq, emu, skillId, value);
    (eq.unknown08, eq.unknown09, eq.unknown10, eq.unknown11) = (1, 80, 136, 54);
    push(o, op, &eq);
    Ok(())
}

fn some_item_packet_maybe(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type T = emu::Arrow_Struct;
    let emu: T = exact(op, d)?;
    let mut eq: rof2::Arrow_Struct = zeroed();
    cp!(
        eq,
        emu,
        src_y,
        src_x,
        src_z,
        velocity,
        launch_angle,
        tilt,
        arc,
        source_id,
        target_id,
        item_id
    );
    eq.unknown070 = 175;
    cp!(eq, emu, item_type, skill);
    buf::strncpy(chars_mut(&mut eq.model_name), d, offset_of!(T, model_name))?;
    push(o, op, &eq);
    Ok(())
}

fn spawn_appearance(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let sas: emu::SpawnAppearance_Struct = pod::read(d)?;
    if sas.r#type as u32 != ec::AppearanceType::Size {
        o.push((op, d.to_vec()));
        return Ok(());
    }
    let mut css: emu::ChangeSize_Struct = zeroed();
    css.EntityID = sas.spawn_id as _;
    css.Size = sas.parameter as f32;
    css.Unknown08 = 0;
    css.Unknown12 = 1.0;
    push(o, OP_ChangeSize, &css);
    Ok(())
}

fn stun(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::Stun_Struct = exact(op, d)?;
    let mut eq: rof2::Stun_Struct = zeroed();
    eq.duration = emu.duration;
    eq.unknown005 = 163;
    eq.unknown006 = 67;
    push(o, op, &eq);
    Ok(())
}

fn tribute_item(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::TributeItem_Struct = exact(op, d)?;
    let mut eq: rof2::TributeItem_Struct = zeroed();
    eq.inventory_slot = server_to_rof2_slot(emu.slot);
    cp!(eq, emu, quantity, tribute_master_id, tribute_points);
    push(o, op, &eq);
    Ok(())
}

fn vet_claim_reply(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::VeteranClaim = exact(op, d)?;
    let mut eq: rof2::VeteranClaim = zeroed();
    chars_mut(&mut eq.name)[..64].copy_from_slice(pod::chars(&emu.name));
    cp!(eq, emu, claim_id, action);
    push(o, op, &eq);
    Ok(())
}

fn wear_change(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::WearChange_Struct = exact(op, d)?;
    let mut eq: rof2::WearChange_Struct = zeroed();
    cp!(
        eq,
        emu,
        spawn_id,
        material,
        unknown06,
        elite_material,
        hero_forge_model,
        unknown18,
        color.Color,
        wear_slot_id
    );
    push(o, op, &eq);
    Ok(())
}

fn zone_change(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::ZoneChange_Struct = exact(op, d)?;
    let mut eq: rof2::ZoneChange_Struct = zeroed();
    eq.char_name = emu.char_name;
    cp!(eq, emu, zoneID, instanceID, y, x, z, zone_reason, success);
    if eq.success < 0 {
        eq.success = eq.success.wrapping_sub(1);
    }
    push(o, op, &eq);
    Ok(())
}

fn zone_server_info(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type T = emu::ZoneServerInfo_Struct;
    let emu: T = pod::read(d)?;
    let mut eq: T = zeroed();
    out_str!(eq, d, T, ip);
    eq.port = emu.port;
    push(o, op, &eq);
    Ok(())
}

fn crystal_count_update(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::CrystalCountUpdate_Struct = exact(op, d)?;
    let mut eq: rof2::CrystalCountUpdate_Struct = zeroed();
    cp!(
        eq,
        emu,
        CurrentRadiantCrystals,
        CareerRadiantCrystals,
        CurrentEbonCrystals,
        CareerEbonCrystals
    );
    push(o, op, &eq);
    Ok(())
}
