//! The subset of cereal's `BinaryInputArchive`/`BinaryOutputArchive` used by rof2.cpp payloads:
//! arithmetic values raw little-endian, `std::string` / `std::vector` as a u64 count then the
//! data, fixed C arrays as raw bytes, enums as their underlying type.

use crate::{Error, Result};

pub struct In<'a> {
    b: &'a [u8],
    pos: usize,
}

impl<'a> In<'a> {
    pub fn new(b: &'a [u8]) -> In<'a> {
        In { b, pos: 0 }
    }
    pub fn raw(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(n)
            .filter(|e| *e <= self.b.len())
            .ok_or(Error::Malformed("cereal: read past end"))?;
        let s = &self.b[self.pos..end];
        self.pos = end;
        Ok(s)
    }
    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.raw(1)?[0])
    }
    pub fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.raw(4)?.try_into().unwrap()))
    }
    pub fn i32(&mut self) -> Result<i32> {
        Ok(self.u32()? as i32)
    }
    pub fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.raw(8)?.try_into().unwrap()))
    }
    pub fn string(&mut self) -> Result<Vec<u8>> {
        let n = self.u64()?;
        let n = usize::try_from(n).map_err(|_| Error::Malformed("cereal: string size"))?;
        Ok(self.raw(n)?.to_vec())
    }
    /// A container size; bounded by the bytes left (each element takes at least `min` bytes).
    pub fn len(&mut self, min: usize) -> Result<usize> {
        let n = self.u64()?;
        let left = (self.b.len() - self.pos) as u64;
        if n.saturating_mul(min.max(1) as u64) > left {
            return Err(Error::Malformed("cereal: container size"));
        }
        Ok(n as usize)
    }
    pub fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        Ok(self.raw(N)?.try_into().unwrap())
    }
}

#[derive(Default)]
pub struct Out(pub Vec<u8>);

impl Out {
    pub fn raw(&mut self, d: &[u8]) {
        self.0.extend_from_slice(d)
    }
    pub fn u8(&mut self, v: u8) {
        self.0.push(v)
    }
    pub fn u32(&mut self, v: u32) {
        self.raw(&v.to_le_bytes())
    }
    pub fn u64(&mut self, v: u64) {
        self.raw(&v.to_le_bytes())
    }
    pub fn string(&mut self, s: &[u8]) {
        self.u64(s.len() as u64);
        self.raw(s);
    }
}

/// BuyerLineTradeItems_Struct
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TradeItem {
    pub item_id: u32,
    pub item_quantity: u32,
    pub item_icon: u32,
    pub item_name: Vec<u8>,
}

impl TradeItem {
    pub fn read(a: &mut In) -> Result<Self> {
        Ok(TradeItem {
            item_id: a.u32()?,
            item_quantity: a.u32()?,
            item_icon: a.u32()?,
            item_name: a.string()?,
        })
    }
    pub fn write(&self, o: &mut Out) {
        o.u32(self.item_id);
        o.u32(self.item_quantity);
        o.u32(self.item_icon);
        o.string(&self.item_name);
    }
}

fn trade_items(a: &mut In) -> Result<Vec<TradeItem>> {
    let n = a.len(20)?;
    (0..n).map(|_| TradeItem::read(a)).collect()
}

/// BuyerLineItems_Struct
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BuyLine {
    pub slot: u32,
    pub enabled: u8,
    pub item_id: u32,
    pub item_name: Vec<u8>,
    pub item_icon: u32,
    pub item_quantity: u32,
    pub item_toggle: u8,
    pub item_cost: u32,
    pub trade_items: Vec<TradeItem>,
}

impl BuyLine {
    pub fn read(a: &mut In) -> Result<Self> {
        Ok(BuyLine {
            slot: a.u32()?,
            enabled: a.u8()?,
            item_id: a.u32()?,
            item_name: a.string()?,
            item_icon: a.u32()?,
            item_quantity: a.u32()?,
            item_toggle: a.u8()?,
            item_cost: a.u32()?,
            trade_items: trade_items(a)?,
        })
    }
    pub fn write(&self, o: &mut Out) {
        o.u32(self.slot);
        o.u8(self.enabled);
        o.u32(self.item_id);
        o.string(&self.item_name);
        o.u32(self.item_icon);
        o.u32(self.item_quantity);
        o.u8(self.item_toggle);
        o.u32(self.item_cost);
        o.u64(self.trade_items.len() as u64);
        for t in &self.trade_items {
            t.write(o);
        }
    }
}

/// BuyerItemSearchResults_Struct: (action, result_count, results[(name[64], id, icon, unk)])
/// (item_name, item_id, item_icon, unknown_072)
pub type SearchResult = ([u8; 64], u32, u32, u32);

pub fn buyer_item_search_results(a: &mut In) -> Result<(u32, u32, Vec<SearchResult>)> {
    let (action, count) = (a.u32()?, a.u32()?);
    let n = a.len(76)?;
    let mut v = Vec::with_capacity(n);
    for _ in 0..n {
        v.push((a.array::<64>()?, a.u32()?, a.u32()?, a.u32()?));
    }
    Ok((action, count, v))
}

/// BuyerLineItemsSearch_Struct
pub struct SearchLine {
    pub slot: u32,
    pub enabled: u8,
    pub item_id: u32,
    pub item_name: [u8; 64],
    pub item_icon: u32,
    pub item_quantity: u32,
    pub item_toggle: u8,
    pub item_cost: u32,
    pub buyer_id: u32,
    pub buyer_entity_id: u32,
    pub buyer_zone_id: u32,
    pub buyer_zone_instance_id: u32,
    pub buyer_name: Vec<u8>,
    pub trade_items: Vec<TradeItem>,
}

/// BuyerLineSearch_Struct
pub struct LineSearch {
    pub action: u32,
    pub no_items: u32,
    pub search_string: Vec<u8>,
    pub transaction_id: u32,
    pub buy_line: Vec<SearchLine>,
}

impl LineSearch {
    pub fn read(a: &mut In) -> Result<Self> {
        let (action, no_items, search_string, transaction_id) =
            (a.u32()?, a.u32()?, a.string()?, a.u32()?);
        let n = a.len(122)?;
        let mut buy_line = Vec::with_capacity(n);
        for _ in 0..n {
            buy_line.push(SearchLine {
                slot: a.u32()?,
                enabled: a.u8()?,
                item_id: a.u32()?,
                item_name: a.array::<64>()?,
                item_icon: a.u32()?,
                item_quantity: a.u32()?,
                item_toggle: a.u8()?,
                item_cost: a.u32()?,
                buyer_id: a.u32()?,
                buyer_entity_id: a.u32()?,
                buyer_zone_id: a.u32()?,
                buyer_zone_instance_id: a.u32()?,
                buyer_name: a.string()?,
                trade_items: trade_items(a)?,
            });
        }
        Ok(LineSearch {
            action,
            no_items,
            search_string,
            transaction_id,
            buy_line,
        })
    }
}

/// BuyerLineSellItem_Struct
#[derive(Clone, Debug, PartialEq)]
pub struct SellItem {
    pub action: u32,
    pub sub_action: u32,
    pub error_code: u32,
    pub purchase_method: u32,
    pub buyer_entity_id: u32,
    pub buyer_id: u32,
    pub buyer_name: Vec<u8>,
    pub seller_entity_id: u32,
    pub seller_name: Vec<u8>,
    pub slot: u32,
    pub enabled: u8,
    pub item_id: u32,
    pub item_name: [u8; 64],
    pub item_icon: u32,
    pub item_quantity: u32,
    pub item_toggle: u8,
    pub item_cost: u32,
    pub no_trade_items: u32,
    pub trade_items: Vec<TradeItem>,
    pub seller_quantity: u32,
    pub zone_id: u32,
}

impl SellItem {
    pub fn read(a: &mut In) -> Result<Self> {
        Ok(SellItem {
            action: a.u32()?,
            sub_action: a.u32()?,
            error_code: a.u32()?,
            purchase_method: a.u32()?,
            buyer_entity_id: a.u32()?,
            buyer_id: a.u32()?,
            buyer_name: a.string()?,
            seller_entity_id: a.u32()?,
            seller_name: a.string()?,
            slot: a.u32()?,
            enabled: a.u8()?,
            item_id: a.u32()?,
            item_name: a.array::<64>()?,
            item_icon: a.u32()?,
            item_quantity: a.u32()?,
            item_toggle: a.u8()?,
            item_cost: a.u32()?,
            no_trade_items: a.u32()?,
            trade_items: trade_items(a)?,
            seller_quantity: a.u32()?,
            zone_id: a.u32()?,
        })
    }
    pub fn write(&self, o: &mut Out) {
        for v in [
            self.action,
            self.sub_action,
            self.error_code,
            self.purchase_method,
            self.buyer_entity_id,
            self.buyer_id,
        ] {
            o.u32(v);
        }
        o.string(&self.buyer_name);
        o.u32(self.seller_entity_id);
        o.string(&self.seller_name);
        o.u32(self.slot);
        o.u8(self.enabled);
        o.u32(self.item_id);
        o.raw(&self.item_name);
        o.u32(self.item_icon);
        o.u32(self.item_quantity);
        o.u8(self.item_toggle);
        o.u32(self.item_cost);
        o.u32(self.no_trade_items);
        o.u64(self.trade_items.len() as u64);
        for t in &self.trade_items {
            t.write(o);
        }
        o.u32(self.seller_quantity);
        o.u32(self.zone_id);
    }
}

/// BazaarSearchResultsFromDB_Struct
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BazaarResult {
    pub count: u32,
    pub trader_id: u32,
    pub item_id: u32,
    pub serial_number: u32,
    pub charges: u32,
    pub cost: u32,
    pub slot_id: u32,
    pub icon_id: u32,
    pub sum_charges: u32,
    pub trader_zone_id: u32,
    pub trader_zone_instance_id: i32,
    pub trader_entity_id: u32,
    pub item_stat: u32,
    pub stackable: bool,
    pub item_name: Vec<u8>,
    pub serial_number_rof: Vec<u8>,
    pub trader_name: Vec<u8>,
}

impl BazaarResult {
    /// `serialize`: the fields in order (the archive of the vector is a u64 length first)
    pub fn write(&self, o: &mut Out) {
        o.u32(self.count);
        o.u32(self.trader_id);
        o.u32(self.item_id);
        o.u32(self.serial_number);
        o.u32(self.charges);
        o.u32(self.cost);
        o.u32(self.slot_id);
        o.u32(self.icon_id);
        o.u32(self.sum_charges);
        o.u32(self.trader_zone_id);
        o.u32(self.trader_zone_instance_id as u32);
        o.u32(self.trader_entity_id);
        o.u32(self.item_stat);
        o.u8(self.stackable as u8);
        o.string(&self.item_name);
        o.string(&self.serial_number_rof);
        o.string(&self.trader_name);
    }
}

/// `ar(results)` for a `std::vector<BazaarSearchResultsFromDB_Struct>`
pub fn bazaar_results_write(results: &[BazaarResult]) -> Vec<u8> {
    let mut o = Out::default();
    o.u64(results.len() as u64);
    for r in results {
        r.write(&mut o);
    }
    o.0
}

pub fn bazaar_results(a: &mut In) -> Result<Vec<BazaarResult>> {
    let n = a.len(77)?;
    let mut v = Vec::with_capacity(n);
    for _ in 0..n {
        v.push(BazaarResult {
            count: a.u32()?,
            trader_id: a.u32()?,
            item_id: a.u32()?,
            serial_number: a.u32()?,
            charges: a.u32()?,
            cost: a.u32()?,
            slot_id: a.u32()?,
            icon_id: a.u32()?,
            sum_charges: a.u32()?,
            trader_zone_id: a.u32()?,
            trader_zone_instance_id: a.i32()?,
            trader_entity_id: a.u32()?,
            item_stat: a.u32()?,
            stackable: a.u8()? != 0,
            item_name: a.string()?,
            serial_number_rof: a.string()?,
            trader_name: a.string()?,
        });
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bazaar_results_round_trip() {
        let r = BazaarResult {
            count: 1,
            trader_id: 7,
            serial_number: 99,
            cost: 1000,
            charges: 3,
            stackable: true,
            trader_zone_instance_id: -1,
            item_name: b"Rusty Sword".to_vec(),
            serial_number_rof: b"0000000000000099".to_vec(),
            trader_name: b"Merchant".to_vec(),
            item_stat: 5,
            ..Default::default()
        };
        let bytes = bazaar_results_write(&[r.clone(), r.clone()]);
        let back = bazaar_results(&mut In::new(&bytes)).unwrap();
        assert_eq!(back, vec![r.clone(), r]);
    }
}
