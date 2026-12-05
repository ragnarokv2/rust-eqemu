//! Replays tests/vectors/inventory.txt, recorded by the C++ oracle in harness/items (upstream
//! EQEmu's real item_instance.cpp, inventory_profile.cpp and eq_limits.cpp run on scenarios from
//! harness/items/gen.py), through the Rust InventoryProfile and ItemInstance. Every `= ...` line
//! must match byte for byte.

use std::collections::HashMap;
use std::sync::Arc;

use rust_zone::inventory_profile::InventoryProfile;
use rust_zone::item_data::{ItemData, ItemDataExt};
use rust_zone::item_instance::{ItemInstance, Serials};

struct State {
    inv: InventoryProfile,
    items: HashMap<u32, Arc<ItemData>>,
    serials: Serials,
    aug_invisible: bool,
}

fn num(s: &str) -> i64 {
    s.parse().unwrap_or_else(|_| panic!("bad number {s}"))
}

fn define(a: &[&str]) -> ItemData {
    let mut d: ItemData = eq_rof2::pod::zeroed();
    d.ID = num(a[1]) as u32;
    for (dst, src) in d.Name.iter_mut().zip(format!("item{}", { d.ID }).bytes()) {
        *dst = src as i8;
    }
    for (dst, src) in d.IDFile.iter_mut().zip(b"IT63") {
        *dst = *src as i8;
    }
    for kv in &a[2..] {
        let (k, v) = kv.split_once('=').expect("key=value");
        if k == "augslottype" || k == "augslotvisible" {
            let mut arr = [0u8; 6];
            for (i, p) in v.split(',').take(6).enumerate() {
                arr[i] = num(p) as u8;
            }
            if k == "augslottype" {
                d.AugSlotType = arr;
            } else {
                d.AugSlotVisible = arr;
            }
            continue;
        }
        let n = num(v);
        match k {
            "class" => d.ItemClass = n as u8,
            "bagslots" => d.BagSlots = n as u8,
            "bagsize" => d.BagSize = n as u8,
            "bagtype" => d.BagType = n as u8,
            "size" => d.Size = n as u8,
            "stackable" => d.Stackable = (n != 0) as u8,
            "stacksize" => d.StackSize = n as i16,
            "slots" => d.Slots = n as u32,
            "classes" => d.Classes = n as u32,
            "races" => d.Races = n as u32,
            "deity" => d.Deity = n as u32,
            "reqlevel" => d.ReqLevel = n as u8,
            "loregroup" => {
                d.LoreGroup = n as i32;
                d.LoreFlag = (n != 0) as u8;
            }
            "itemtype" => d.ItemType = n as u8,
            "maxcharges" => d.MaxCharges = n as i16,
            "nodrop" => d.NoDrop = n as u8,
            "norent" => d.NoRent = n as u8,
            "augtype" => d.AugType = n as u32,
            "attuneable" => d.Attuneable = (n != 0) as u8,
            "fvnodrop" => d.FVNoDrop = n as u8,
            "clicktype" => d.Click.Type = n as u8,
            "color" => d.Color = n as u32,
            "herosforgemodel" => d.HerosForgeModel = n as u32,
            "icon" => d.Icon = n as u32,
            "damage" => d.Damage = n as u32,
            "delay" => d.Delay = n as u8,
            "light" => d.Light = n as i8,
            _ => panic!("unknown key {k}"),
        }
    }
    d
}

fn entry(name: &str, i: &ItemInstance, out: &mut String) {
    out.push_str(&format!(
        " {name}:{}:{}:{}:{}",
        i.id(),
        i.charges,
        i.attuned as u8,
        i.serial_number
    ));
    for (k, c) in &i.contents {
        entry(&format!("{name}/{k}"), c, out);
    }
}

fn dump(inv: &InventoryProfile) -> String {
    let mut out = "=".to_string();
    for m in [&inv.worn, &inv.inv, &inv.bank, &inv.shbank, &inv.trade] {
        for (k, i) in m {
            entry(&k.to_string(), i, &mut out);
        }
    }
    for (n, i) in inv.cursor.iter().enumerate() {
        entry(&format!("c{n}"), i, &mut out);
    }
    out
}

fn b(v: bool) -> String {
    (v as u8).to_string()
}

impl State {
    fn item(&self, id: &str) -> Arc<ItemData> {
        self.items[&(num(id) as u32)].clone()
    }
    fn create(&mut self, id: &str, charges: i16) -> ItemInstance {
        let it = self.item(id);
        ItemInstance::create_base(it, charges, &mut self.serials)
    }

    fn run(&mut self, a: &[&str]) -> String {
        let i16_ = |i: usize| num(a[i]) as i16;
        let u8_ = |i: usize| num(a[i]) as u8;
        match a[0] {
            "put" => {
                let inst = self.create(a[2], i16_(3));
                self.inv.put_item(i16_(1), inst).to_string()
            }
            "cursor" => {
                let inst = self.create(a[1], i16_(2));
                self.inv.push_cursor(inst).to_string()
            }
            "putaug" => {
                if self.inv.get(i16_(1)).is_none() {
                    return "none".into();
                }
                let aug = self.create(a[3], 0);
                if let Some(i) = self.inv.get_mut(i16_(1)) {
                    i.put_augment(u8_(2), aug);
                }
                "ok".into()
            }
            "swap" => {
                let (ok, fs) = self.inv.swap_item(
                    i16_(1),
                    i16_(2),
                    num(a[3]) as u16,
                    u8_(4),
                    0,
                    num(a[5]) as u32,
                    u8_(6),
                );
                format!("{} {}", b(ok), fs as i8)
            }
            "delete" => b(self.inv.delete_item(i16_(1), i16_(2))),
            "pop" => self.inv.pop_item(i16_(1)).map_or(0, |i| i.id()).to_string(),
            "findfree" => self
                .inv
                .find_free_slot(num(a[1]) != 0, num(a[2]) != 0, u8_(3), num(a[4]) != 0)
                .to_string(),
            "findtrade" => {
                let inst = self.create(a[1], i16_(2));
                self.inv
                    .find_free_slot_for_trade_item(&inst, i16_(3), u8_(4))
                    .to_string()
            }
            "firstfit" => self
                .inv
                .find_first_free_slot_that_fits_item(&self.item(a[1]))
                .to_string(),
            "firstfitstack" => {
                let inst = self.create(a[1], i16_(2));
                self.inv
                    .find_first_free_slot_that_fits_item_with_stacking(&inst)
                    .to_string()
            }
            "hasitem" => self
                .inv
                .has_item(num(a[1]) as u32, u8_(2), u8_(3))
                .to_string(),
            "hasuse" => self.inv.has_item_by_use(u8_(1), u8_(2), u8_(3)).to_string(),
            "haslore" => self
                .inv
                .has_item_by_lore_group(num(a[1]) as u32, u8_(2))
                .to_string(),
            "hasspace" => b(self.inv.has_space_for_item(&self.item(a[1]), i16_(2))),
            "canfit" => b(InventoryProfile::can_item_fit_in_container(
                &self.item(a[1]),
                &self.item(a[2]),
            )),
            "nodrop" => b(self.inv.check_no_drop(i16_(1), num(a[2]) != 0)),
            "slotallowed" => {
                let inst = self.create(a[1], 0);
                b(inst.is_slot_allowed(i16_(2)))
            }
            "equipable" => b(self
                .item(a[1])
                .is_equipable(num(a[2]) as u16, num(a[3]) as u16)),
            "augslot" => match self.inv.get(i16_(1)) {
                Some(i) => i
                    .available_augment_slot(num(a[2]) as i32, self.aug_invisible)
                    .to_string(),
                None => "none".into(),
            },
            "custom" => match self.inv.get_mut(i16_(1)) {
                Some(i) => {
                    i.set_custom_data_string(a.get(2).copied().unwrap_or(""));
                    i.custom_data_string()
                }
                None => "none".into(),
            },
            "calc" => {
                let s = i16_(1);
                format!(
                    "{} {} {} {}",
                    InventoryProfile::calc_slot_id(s),
                    InventoryProfile::calc_bag_idx(s),
                    b(InventoryProfile::supports_containers(s)),
                    InventoryProfile::calc_material_from_slot(s)
                )
            }
            "calc2" => InventoryProfile::calc_slot_id2(i16_(1), u8_(2)).to_string(),
            "light" => self.inv.find_brightest_light_type().to_string(),
            c => panic!("unknown command {c}"),
        }
    }
}

#[test]
fn inventory_matches_cpp_oracle() {
    let text = include_str!("vectors/inventory.txt");
    let mut st: Option<State> = None;
    let mut expect_from: Option<(usize, String)> = None;
    let (mut checked, mut failed) = (0, 0);
    let mut per_cmd: HashMap<String, usize> = HashMap::new();
    for (n, line) in text.lines().enumerate() {
        if let Some(got) = line.strip_prefix('=') {
            let (ln, want_cmd) = expect_from.take().expect("result without command");
            let got_line = format!("={got}");
            let mine = &want_cmd;
            if &got_line != mine {
                failed += 1;
                if failed <= 20 {
                    eprintln!(
                        "line {}: {}\n  C++:  {got_line}\n  Rust: {mine}\n  Rust profile: {}",
                        ln + 1,
                        text.lines().nth(ln).unwrap_or(""),
                        st.as_ref().map_or(String::new(), |s| dump(&s.inv))
                    );
                }
            }
            checked += 1;
            continue;
        }
        let a: Vec<&str> = line.split_whitespace().collect();
        if a.is_empty() || a[0].starts_with('#') {
            continue;
        }
        match a[0] {
            "reset" => {
                let mut inv =
                    InventoryProfile::new(num(a[1]) as i32, num(a[2]) != 0, num(a[3]) != 0);
                inv.fv_no_drop_rule = num(a[4]) as i32;
                st = Some(State {
                    inv,
                    items: HashMap::new(),
                    serials: Serials::default(),
                    aug_invisible: num(a[5]) != 0,
                });
            }
            "item" => {
                let s = st.as_mut().expect("reset first");
                let d = define(&a);
                s.items.insert(d.ID, Arc::new(d));
            }
            "dump" => {
                let s = st.as_ref().expect("reset first");
                expect_from = Some((n, dump(&s.inv)));
            }
            _ => {
                let s = st.as_mut().expect("reset first");
                *per_cmd.entry(a[0].to_string()).or_default() += 1;
                let r = s.run(&a);
                expect_from = Some((n, format!("= {r}")));
            }
        }
    }
    eprintln!("{checked} oracle results checked, {failed} differ");
    assert!(checked > 9000, "vector file looks truncated");
    assert_eq!(failed, 0);
}
