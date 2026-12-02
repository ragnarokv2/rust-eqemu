//! Trading / bazaar / barter ENCODE handlers (several take cereal-serialised payloads).

use super::*;
use crate::buf::field_str;
use crate::cereal::{self, BuyLine, LineSearch, SellItem};
use crate::consts::rof2::{RoF2BazaarTraderBuyerActions as BTA, RoF2BuyerActions as RBA};

fn payload(d: &[u8]) -> &[u8] {
    // BuyerGeneric_Struct / BazaarSearchMessaging_Struct: uint32 action then payload
    d.get(4..).unwrap_or(&[])
}

pub(super) fn barter(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let sub: u32 = pod::read(d)?;
    let with_action = |a: i32| {
        let mut v = d.to_vec();
        v[..4].copy_from_slice(&(a as u32).to_le_bytes());
        v
    };
    match sub as i32 {
        ec::Barter_BuyerAppearance => {
            let emu: emu::BuyerInspectRequest_Struct = pod::read(d)?;
            let mut eq: rof2::Buyer_SetAppearance_Struct = zeroed();
            eq.action = RBA::BuyerAppearance as u32;
            eq.entity_id = emu.buyer_id;
            eq.enabled = emu.approval;
            push(o, OP_Barter, &eq);
        }
        ec::Barter_BuyerItemRemove => {
            let emu: emu::BuyerRemoveItem_Struct = pod::read(d)?;
            let mut eq: rof2::BuyerRemoveItem_Struct = zeroed();
            eq.action = RBA::BuyerModifyBuyLine as u32;
            eq.slot_id = emu.buy_slot_id;
            push(o, OP_BuyerItems, &eq);
        }
        ec::Barter_BuyerInspectBegin => o.push((op, with_action(RBA::BuyerInspectBegin))),
        ec::Barter_BuyerInspectEnd => o.push((op, with_action(RBA::BuyerInspectEnd))),
        ec::Barter_SellerBrowsing => o.push((op, with_action(RBA::BuyerBrowsingBuyLine))),
        ec::Barter_BuyerSearchResults => {
            let (_, count, results) =
                cereal::buyer_item_search_results(&mut cereal::In::new(payload(d)))?;
            // the count the packet names must be the entries it holds (it sizes the output)
            if count as usize != results.len() {
                return Err(Error::Malformed("buyer search results: count"));
            }
            let mut w = W::fixed(
                count as usize
                    * crate::consts::rof2::size::BuyerItemSearchResultEntry_Struct as usize
                    + 8,
            );
            w.u32(RBA::BuyerSearchResults as u32)?;
            w.u32(count)?;
            for (name, id, icon, _) in &results {
                let mut n = [0u8; 64];
                buf::strn0cpy(&mut n, name, 0).or_else(|_| {
                    n[..63].copy_from_slice(&name[..63]);
                    Ok::<(), Error>(())
                })?;
                w.bytes(&n)?;
                w.u32(*id)?;
                w.u32(*icon)?;
                w.skip(4)?;
            }
            o.push((OP_Barter, w.into_vec()));
        }
        _ => o.push((op, d.to_vec())),
    }
    Ok(())
}

pub(super) fn bazaar_search(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let action: u32 = pod::read(d)?;
    match action as i32 {
        ec::BazaarSearch => {
            let results = cereal::bazaar_results(&mut cereal::In::new(payload(d)))?;
            let first = results
                .first()
                .ok_or(Error::Malformed("bazaar search with no results"))?;
            let name_size: usize = results.iter().map(|r| r.item_name.len() + 1).sum();
            let mut w = W::fixed(41 * results.len() + name_size + 14);
            w.u32(0)?;
            w.u16(first.trader_zone_id as u16)?;
            w.u32(first.trader_id)?;
            w.u32(results.len() as u32)?;
            for r in &results {
                w.u32(r.trader_id)?;
                w.cstr(field_str(&r.serial_number_rof))?;
                w.u32(r.cost)?;
                w.u32(if r.stackable { r.charges } else { r.count })?;
                w.u32(r.item_id)?;
                w.u32(r.icon_id)?;
                w.cstr(field_str(&r.item_name))?;
                w.u32(r.item_stat)?;
            }
            o.push((op, w.into_vec()));
        }
        ec::WelcomeMessage => {
            let emu: emu::BazaarWelcome_Struct = pod::read(d)?;
            let mut eq: rof2::BazaarWelcome_Struct = zeroed();
            eq.action = BTA::WelcomeMessage as u32;
            eq.num_of_traders = emu.traders;
            eq.num_of_items = emu.items;
            push(o, OP_TraderShop, &eq);
        }
        ec::DeliveryCostUpdate => {
            let mut v = d.to_vec();
            v[..4].fill(0);
            o.push((op, v));
        }
        _ => o.push((op, d.to_vec())), // BazaarInspect and unknown actions pass through
    }
    Ok(())
}

pub(super) fn become_trader(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type T = emu::BecomeTrader_Struct;
    let emu: T = pod::read(d)?;
    match emu.action as i32 {
        a @ (ec::TraderOff | ec::TraderOn) => {
            let mut eq: rof2::BecomeTrader_Struct = zeroed();
            eq.action = a as u32;
            eq.entity_id = emu.entity_id;
            push(o, OP_BecomeTrader, &eq);
        }
        ec::AddTraderToBazaarWindow => {
            let mut eq: T = zeroed();
            cp!(
                eq,
                emu,
                action,
                entity_id,
                trader_id,
                zone_id,
                zone_instance_id
            );
            out_strn0!(eq, d, T, trader_name);
            push(o, OP_TraderShop, &eq);
        }
        ec::RemoveTraderFromBazaarWindow => {
            let mut eq: rof2::BazaarWindowRemoveTrader_Struct = zeroed();
            eq.action = emu.action;
            eq.trader_id = emu.trader_id;
            push(o, OP_TraderShop, &eq);
        }
        _ => o.push((op, d.to_vec())),
    }
    Ok(())
}

fn buy_line(w: &mut W, action: i32, second: u32, bl: &BuyLine) -> Result<()> {
    w.u32(action as u32)?;
    w.u32(second)?;
    w.u32(bl.slot)?;
    w.u8((bl.enabled != 0) as u8)?;
    w.u32(bl.item_id)?;
    w.cstr(field_str(&bl.item_name))?;
    w.u32(bl.item_icon)?;
    w.u32(bl.item_quantity)?;
    w.u8((bl.item_toggle != 0) as u8)?;
    w.u32(bl.item_cost)?;
    w.u32(bl.trade_items.len() as u32)?;
    for t in &bl.trade_items {
        w.u32(t.item_id)?;
        w.u32(t.item_quantity)?;
        w.u32(t.item_icon)?;
        w.cstr(field_str(&t.item_name))?;
    }
    Ok(())
}

fn buy_line_size(bl: &BuyLine) -> usize {
    bl.item_name.len()
        + 1
        + 34
        + bl.trade_items
            .iter()
            .map(|t| t.item_name.len() + 1 + 12)
            .sum::<usize>()
}

pub(super) fn buyer_items(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let action: u32 = pod::read(d)?;
    match action as i32 {
        ec::Barter_BuyerItemUpdate | ec::Barter_BuyerInspectBegin => {
            let bl = BuyLine::read(&mut cereal::In::new(payload(d)))?;
            let mut w = W::fixed(buy_line_size(&bl));
            if action as i32 == ec::Barter_BuyerItemUpdate {
                buy_line(&mut w, RBA::BuyerModifyBuyLine, 0, &bl)?;
            } else {
                buy_line(&mut w, RBA::BuyerSendBuyLine, bl.slot, &bl)?;
            }
            o.push((OP_BuyerItems, w.into_vec()));
        }
        ec::Barter_BuyerSearch => {
            let bls = LineSearch::read(&mut cereal::In::new(payload(d)))?;
            let mut size = 5 * 4 + 1 + bls.search_string.len() + 1;
            for b in &bls.buy_line {
                size += 6 * 4 + 2 + field_str(&b.item_name).len() + 1 + b.buyer_name.len() + 1;
                size += b
                    .trade_items
                    .iter()
                    .filter(|t| t.item_id != 0)
                    .map(|t| t.item_name.len() + 1 + 12)
                    .sum::<usize>();
                size += 12;
            }
            let mut w = W::fixed(size);
            w.u32(1)?;
            w.cstr(field_str(&bls.search_string))?;
            w.u32(bls.transaction_id)?;
            w.u32(0)?;
            w.u32(0)?;
            w.u8(1)?;
            w.u32(bls.no_items)?;
            for b in &bls.buy_line {
                w.u32(b.slot)?;
                w.u8(1)?;
                w.u32(b.item_id)?;
                w.cstr(field_str(&b.item_name))?;
                w.u32(b.item_icon)?;
                w.u32(b.item_quantity)?;
                w.u8(1)?;
                w.u32(b.item_cost)?;
                w.u32(b.trade_items.len() as u32)?;
                for t in &b.trade_items {
                    w.u32(t.item_id)?;
                    w.u32(t.item_quantity)?;
                    w.u32(t.item_icon)?;
                    w.cstr(field_str(&t.item_name))?;
                }
                w.u32(b.buyer_entity_id)?;
                w.u32(b.buyer_id)?;
                w.u16(b.buyer_zone_id as u16)?;
                w.u16(b.buyer_zone_instance_id as u16)?;
                w.cstr(field_str(&b.buyer_name))?;
            }
            o.push((OP_BuyerItems, w.into_vec()));
        }
        ec::Barter_RemoveFromMerchantWindow => {
            let mut v = d.to_vec();
            v[..4].copy_from_slice(&(RBA::BuyerSendBuyLine as u32).to_le_bytes());
            o.push((op, v));
        }
        a @ (ec::Barter_BuyerTransactionComplete | ec::Barter_SellerTransactionComplete) => {
            let s = SellItem::read(&mut cereal::In::new(payload(d)))?;
            let item = field_str(&s.item_name);
            let size = item.len() * 2
                + 2
                + 48
                + 30
                + s.seller_name.len()
                + 1
                + s.buyer_name.len()
                + 1
                + s.trade_items
                    .iter()
                    .map(|t| t.item_name.len() + 1 + 12)
                    .sum::<usize>();
            let mut w = W::fixed(size);
            w.u32(if a == ec::Barter_BuyerTransactionComplete {
                RBA::BuyerBuyItem
            } else {
                RBA::BuyerSellItem
            } as u32)?;
            w.u32(s.sub_action)?;
            w.u32(s.error_code)?;
            w.skip(16)?;
            w.cstr(field_str(&s.buyer_name))?;
            w.cstr(item)?;
            w.cstr(field_str(&s.seller_name))?;
            w.u32(0xFFFF_FFFF)?;
            w.u32(0xFFFF_FFFF)?;
            w.skip(1)?;
            w.cstr(item)?;
            w.skip(9)?;
            w.u32(s.item_cost)?;
            w.u32(s.trade_items.len() as u32)?;
            for t in &s.trade_items {
                w.u32(0)?;
                w.u32(t.item_quantity)?;
                w.u32(0)?;
                w.cstr(field_str(&t.item_name))?;
            }
            for v in [0, 0, 0, 0xFF_FFFF, 0, s.seller_quantity] {
                w.u32(v)?;
            }
            o.push((OP_BuyerItems, w.into_vec()));
        }
        _ => o.push((op, d.to_vec())),
    }
    Ok(())
}

/// `TraderItemSerial_Struct::operator=(uint32)`: 16-digit zero-padded decimal.
pub(crate) fn serial16(v: u32) -> [i8; 17] {
    let s = format!("{v:016}");
    let mut a = [0u8; 17];
    buf::strncpy_from(&mut a, s.as_bytes());
    a[16] = 0;
    a.map(|c| c as i8)
}

pub(super) fn trader(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let action: u32 = pod::read(d)?;
    match action as i32 {
        a @ (ec::TraderOn | ec::TraderOff) => {
            let emu: emu::Trader_ShowItems_Struct = exact(op, d)?;
            let mut eq: rof2::Trader_ShowItems_Struct = zeroed();
            eq.action = if a == ec::TraderOn {
                BTA::BeginTraderMode
            } else {
                BTA::EndTraderMode
            } as u32;
            eq.entity_id = emu.entity_id;
            push(o, op, &eq);
        }
        ec::ListTraderItems => {
            let emu: emu::Trader_Struct = exact(op, d)?;
            let mut eq: rof2::ClickTrader_Struct = zeroed();
            eq.action = BTA::ListTraderItems as u32;
            let items = emu.items;
            for (i, it) in items.iter().enumerate() {
                eq.items[i].serial_number = serial16(*it as u32);
            }
            eq.item_cost = emu.item_cost;
            push(o, op, &eq);
        }
        ec::PriceUpdate => {
            let emu: emu::TraderPriceUpdate_Struct = pod::read(d)?;
            let sub = emu.SubAction as i32;
            if matches!(
                sub,
                ec::BazaarPriceChange_AddItem
                    | ec::BazaarPriceChange_RemoveItem
                    | ec::BazaarPriceChange_UpdatePrice
            ) {
                let mut st: rof2::TraderStatus_Struct = zeroed();
                st.action = emu.Action;
                st.sub_action = sub as u32;
                push(o, OP_Trader, &st);
            }
            // FINISH_ENCODE sends the (never filled) RoF2 price-update struct
            push(o, op, &zeroed::<rof2::TraderPriceUpdate_Struct>());
        }
        _ => o.push((op, d.to_vec())), // TraderAck2, BuyTraderItem, unknown
    }
    Ok(())
}

fn trader_buy_fields(
    eq: &mut rof2::TraderBuy_Struct,
    emu: &emu::TraderBuy_Struct,
    d: &[u8],
    sub: bool,
) -> Result<()> {
    type T = emu::TraderBuy_Struct;
    cp!(
        eq,
        emu,
        action,
        method,
        trader_id,
        item_id,
        price,
        already_sold,
        quantity
    );
    if sub {
        eq.sub_action = emu.sub_action;
    }
    out_str!(eq, d, T, buyer_name);
    out_str!(eq, d, T, seller_name);
    out_str!(eq, d, T, item_name);
    out_str!(eq, d, T, serial_number);
    Ok(())
}

pub(super) fn trader_buy(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::TraderBuy_Struct = exact(op, d)?;
    let mut eq: rof2::TraderBuy_Struct = zeroed();
    trader_buy_fields(&mut eq, &emu, d, true)?;
    push(o, OP_TraderShop, &eq);
    Ok(())
}

pub(super) fn trader_del_item(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::TraderDelItem_Struct = exact(op, d)?;
    let mut eq: rof2::TraderDelItem_Struct = zeroed();
    eq.TraderID = emu.trader_id;
    // fmt "{:016}\n" then strn0cpy(17): the newline is cut by the terminator
    eq.SerialNumber = serial16(emu.item_id);
    push(o, op, &eq);
    Ok(())
}

pub(super) fn trader_shop(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let action: u32 = pod::read(d)?;
    match action as i32 {
        ec::ClickTrader => {
            let emu: emu::TraderClick_Struct = exact(op, d)?;
            let mut eq: rof2::TraderClick_Struct = zeroed();
            eq.action = BTA::ClickTrader as u32;
            eq.trader_id = emu.TraderID;
            eq.unknown_008 = emu.Approval;
            push(o, op, &eq);
        }
        BTA::BuyTraderItem => {
            let n = pod::size::<rof2::TraderBuy_Struct>();
            if d.len() != n {
                return Err(Error::BadSize {
                    op,
                    got: d.len(),
                    want: n,
                });
            }
            let emu: emu::TraderBuy_Struct = pod::read(d)?;
            let mut eq: rof2::TraderBuy_Struct = zeroed();
            trader_buy_fields(&mut eq, &emu, d, false)?;
            push(o, op, &eq);
        }
        _ => o.push((op, d.to_vec())),
    }
    Ok(())
}
