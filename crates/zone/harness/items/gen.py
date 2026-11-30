# SPDX-License-Identifier: GPL-3.0-or-later
"""Deterministic scenario generator for the item/inventory oracle (python3, stdlib only).

    python3 gen.py > build/scenarios.txt
    build/oracle.exe build/scenarios.txt > ../../tests/vectors/inventory.txt

Scenario language (one command per line, ASCII, single spaces; `#` comments and blank lines are copied):
  reset <expansion_settings> <client_based 0|1> <gm 0|1> <fvnodrop_rule> <aug_invisible 0|1>
  item <id> key=value ...      (class bagslots bagsize bagtype size stackable stacksize slots classes races deity
                                reqlevel loregroup itemtype maxcharges nodrop norent augtype augslottype=a,b,c,d,e,f
                                augslotvisible=a,b,c,d,e,f attuneable fvnodrop clicktype color herosforgemodel icon
                                damage delay light)
  put <slot> <id> <charges> | cursor <id> <charges> | putaug <slot> <socket> <id>
  swap <src> <dst> <race> <class> <deity> <level> | delete <slot> <qty> | pop <slot>
  findfree <for_bag> <try_cursor> <min_size> <is_arrow> | findtrade <id> <charges> <general_start> <bag_start>
  firstfit <id> | firstfitstack <id> <charges> | hasitem <id> <qty> <where> | hasuse <itemtype> <qty> <where>
  haslore <loregroup> <where> | hasspace <id> <qty> | canfit <id> <container_id> | nodrop <slot> <recurse>
  slotallowed <id> <slot> | equipable <id> <race> <class> | augslot <slot> <augtype> | custom <slot> [<string>]
  calc <slot> | calc2 <bagslot> <idx> | light | dump

Every instance is created with SharedDatabase::CreateBaseItem's charge rules and takes the next item serial number
(the counter restarts at its program-start value on every reset): put/cursor/putaug/findtrade/firstfitstack/
slotallowed each create exactly one instance; PutItem/PushCursor/PutAugment store a Clone, which keeps the serial.

Cases the generator avoids because the C++ crashes or silently destroys data (real upstream bugs):
  * swap where one slot is inside the other (src is a container slot and dst one of its own bag slots, or the
    reverse; this includes 33 <-> 6010..6209, the cursor bag): _PutItem puts the bag's content into the bag's slot,
    then fails to put the bag into its own (now non-bag) parent, MarkDirty()s it, and CleanDirty() later deletes
    the bag together with the content that is still referenced from the inventory map -> use-after-free / item loss.
  * `delete 33 <qty>0>` and `put 33 ...` while the cursor queue may hold 2+ items: DeleteItem/PutItem pop the
    front item and then _PutItem(slotCursor) pops (and drops without freeing) the NEXT queue entry before
    push_front -> the second cursor item is silently lost (and leaked).
  * augslottype values > 31 and AvailableAugmentSlot types with such slots: `1 << (AugSlotType - 1)` is UB.
Behaviour that is kept in the vectors although it is undefined in C++: ItemInstance::IsSlotAllowed(slot) for a
negative slot evaluates `Slots & (1 << slot)`; MSVC x64 emits a plain shl, so it tests bit (slot & 31).
"""
import random
import sys

SEED = 0x1D9CB5C
N_SCENARIOS = 300

GENERAL = list(range(23, 33))
EQUIP = list(range(0, 23))
BANK = list(range(2000, 2024))
SHBANK = [2500, 2501]
TRADE = list(range(3000, 3008))
TRIBUTE = list(range(400, 405))
GUILD_TRIBUTE = [450, 451]
WORLD = list(range(4000, 4010))
INVALID = [-1, -2, 34, 35, 399, 405, 449, 452, 1999, 2024, 2030, 2499, 2502, 2999, 3008, 3999, 9999, 13010,
           20000, 32767, -32768]

SLOT_COUNT = 200
BAG_RANGES = [  # (first bag slot, first parent slot, number of parents)
    (4010, 23, 10),     # general bags
    (6210, 2000, 24),   # bank bags
    (11010, 2500, 2),   # shared bank bags
    (11410, 3000, 8),   # trade bags
]
CURSOR_BAG = 6010


def parent(slot):
    """InventoryProfile::CalcSlotId(slot)."""
    if CURSOR_BAG <= slot < CURSOR_BAG + SLOT_COUNT:
        return 33
    for first, p0, n in BAG_RANGES:
        if first <= slot < first + n * SLOT_COUNT:
            return p0 + (slot - first) // SLOT_COUNT
    return -1


def bag_slot(par, idx):
    if par == 33:
        return CURSOR_BAG + idx
    for first, p0, n in BAG_RANGES:
        if p0 <= par < p0 + n:
            return first + (par - p0) * SLOT_COUNT + idx
    return -1


RACES = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 128, 130, 330, 522, 13, 9999]
CLASSES = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 20, 255]
DEITIES = [0, 140, 201, 202, 203, 204, 205, 206, 207, 208, 209, 210, 211, 212, 213, 214, 215, 216, 396, 999]
WHERE = [255] * 12 + [0, 1, 2, 4, 8, 16, 32, 3, 6, 34, 63, 64, 128]


class Gen:
    def __init__(self, rng):
        self.r = rng
        self.out = []

    def emit(self, line):
        self.out.append(line)

    # ---------- items ----------
    def mask(self, bits):
        m = 0
        for b in bits:
            m |= 1 << b
        return m

    def new_items(self):
        r = self.r
        self.items = {}
        next_id = r.choice([1, 1000, 13000, 100000])
        kinds = ['bag', 'bag', 'quiver', 'bandolier', 'stack', 'stack', 'arrow', 'throwing', 'equip', 'equip',
                 'equip', 'aug', 'aug', 'charged', 'potion', 'lore', 'nodrop', 'book', 'light', 'plain']
        n = r.randint(6, 14)
        chosen = ['bag', 'stack', 'equip'] + [r.choice(kinds) for _ in range(n - 3)]
        for kind in chosen:
            iid = next_id
            next_id += r.choice([1, 1, 1, 7])
            self.items[iid] = (kind, self.make_item(kind))
            self.emit(('item %d %s' % (iid, ' '.join('%s=%s' % kv for kv in self.items[iid][1].items()))).rstrip())

    def make_item(self, kind):
        r = self.r
        d = {}
        if kind in ('bag', 'quiver', 'bandolier'):
            d['class'] = 1
            d['bagslots'] = r.choice([2, 4, 6, 8, 10, 10, 10, 1, 0, 12, 20])
            d['bagsize'] = r.choice([0, 1, 2, 3, 4, 4])
            d['bagtype'] = {'bag': r.choice([0, 1, 5, 6, 7, 9, 10]), 'quiver': 2, 'bandolier': 8}[kind]
            d['size'] = r.choice([1, 2, 3, 4])
        elif kind in ('stack', 'arrow', 'throwing'):
            d['stackable'] = 1
            d['stacksize'] = r.choice([20, 100, 1000, 20, 1, 0])
            d['itemtype'] = {'stack': r.choice([17, 11, 14, 15, 21]), 'arrow': 27, 'throwing': 19}[kind]
            d['size'] = r.choice([0, 1, 2, 4])
            if r.random() < 0.3:
                d['maxcharges'] = r.choice([-1, 0, 1, 5])
            if kind == 'arrow' and r.random() < 0.5:
                d['slots'] = 1 << 22
        elif kind == 'equip':
            bits = r.sample(EQUIP, r.choice([1, 1, 2, 3]))
            if r.random() < 0.2:
                bits.append(21)
            d['slots'] = self.mask(bits) if r.random() < 0.9 else r.choice([0, 0x3FFFFF, 0x7FFFFF, 0xFFFFFFFF])
            d['classes'] = r.choice([65535] * 9 + [1, 2, 4, 32768, 0, 1 | 4 | 8])
            d['races'] = r.choice([65535] * 9 + [1, 2, 4, 32768, 0, 2047, 65535 & ~1])
            if r.random() < 0.4:
                d['deity'] = r.choice([0, 1, 2, 4, 65536, 0x1FFFF, 1 << 13])
            if r.random() < 0.4:
                d['reqlevel'] = r.choice([0, 1, 10, 50, 65, 255])
            d['itemtype'] = r.choice([0, 1, 3, 8, 10, 29, 23])
            d['size'] = r.choice([0, 1, 2, 3, 4])
            if r.random() < 0.6:
                d['augslottype'] = ','.join(str(r.choice([0, 0, 1, 2, 3, 4, 7, 20, 21, 31])) for _ in range(6))
                d['augslotvisible'] = ','.join(str(r.choice([0, 1, 1])) for _ in range(6))
            if r.random() < 0.3:
                d['attuneable'] = 1
        elif kind == 'aug':
            d['itemtype'] = 54
            d['augtype'] = r.choice([1, 2, 4, 8, 3, 0xFFFFFFFF, 1 << 19, 1 << 20, 0])
            if r.random() < 0.5:
                d['loregroup'] = r.choice([-1, 1, 2, 3])
            d['slots'] = r.choice([0, 1 << 13, 0x3FFFFF])
        elif kind == 'charged':
            d['maxcharges'] = r.choice([-1, 1, 5, 10])
            d['clicktype'] = r.choice([0, 1, 3, 3])
            d['itemtype'] = r.choice([11, 21, 17])
        elif kind == 'potion':
            d['itemtype'] = 21
            d['maxcharges'] = r.choice([1, 5])
            if r.random() < 0.5:
                d['stackable'] = 1
                d['stacksize'] = 20
        elif kind == 'lore':
            d['loregroup'] = r.choice([-1, -1, 1, 2, 3, 500, 999])
            d['itemtype'] = r.choice([11, 17])
            if r.random() < 0.5:
                d['slots'] = 1 << r.choice([1, 13, 22])
        elif kind == 'nodrop':
            d['nodrop'] = 0
            d['fvnodrop'] = r.choice([0, 1])
            d['norent'] = r.choice([0, 255])
        elif kind == 'book':
            d['class'] = 2
            d['itemtype'] = 31
        elif kind == 'light':
            d['light'] = r.choice([1, 2, 5, 9, 10, 11, 12, 13, 15, 0])
            d['slots'] = r.choice([1 << 13, 1 << 14, 0])
        else:
            d['itemtype'] = r.choice([11, 0, 17])
        if kind not in ('nodrop',) and r.random() < 0.85:
            d['nodrop'] = 255
        if kind not in ('nodrop', 'bag', 'quiver', 'bandolier') and r.random() < 0.08:
            d['fvnodrop'] = 1
        if r.random() < 0.15:
            d['color'] = r.choice([0, 0xFF0000, 0xFFFFFFFF])
        if r.random() < 0.08:
            d['icon'] = r.randint(500, 9000)
        if kind == 'equip' and r.random() < 0.2:
            d['damage'] = r.randint(1, 50)
            d['delay'] = r.randint(10, 60)
        if kind == 'equip' and r.random() < 0.1:
            d['herosforgemodel'] = r.randint(1, 13)
        return d

    def ids(self, *kinds):
        pool = [i for i, (k, _) in self.items.items() if not kinds or k in kinds]
        return pool or list(self.items)

    def item(self, *kinds):
        return self.r.choice(self.ids(*kinds))

    def charges(self, iid):
        r = self.r
        d = self.items[iid][1]
        if d.get('stackable'):
            ss = d.get('stacksize', 0)
            return r.choice([1, 1, ss, max(ss - 1, 0), ss + 1, 0, -1, -3, r.randint(1, max(ss, 1)), 32767, 2])
        return r.choice([0, 0, 1, -1, 5, d.get('maxcharges', 0), 2])

    # ---------- slots ----------
    def placed_id(self):
        ids = sorted(set(i for i in self.placed.values() if i in self.items))
        return self.r.choice(ids) if ids else self.item()

    def bag_slots(self):
        return [s for s, iid in self.placed.items() if iid in self.items and self.items[iid][0] in ('bag', 'quiver', 'bandolier')]

    def slot(self, prefer_placed=0.4):
        r = self.r
        if self.placed and r.random() < prefer_placed:
            return r.choice(sorted(self.placed))
        roll = r.random()
        bags = self.bag_slots()
        if bags and roll < 0.25:
            par = r.choice(bags)
            nslots = self.items[self.placed[par]][1].get('bagslots', 0)
            idx = r.randint(0, max(nslots - 1, 0)) if r.random() < 0.85 else r.choice([nslots, nslots + 1, 199])
            return bag_slot(par, min(idx, 199))
        return r.choice([
            lambda: r.choice(GENERAL),
            lambda: r.choice(GENERAL),
            lambda: r.choice([31, 32]),
            lambda: r.choice(EQUIP),
            lambda: r.choice([21, 22, 0, 13, 14]),
            lambda: 33,
            lambda: r.choice(BANK),
            lambda: r.choice([2016, 2020, 2023]),
            lambda: r.choice(SHBANK),
            lambda: r.choice(TRADE),
            lambda: r.choice(TRIBUTE + GUILD_TRIBUTE),
            lambda: r.choice(WORLD),
            lambda: r.choice(INVALID),
            lambda: r.randint(-32768, 32767),
            lambda: bag_slot(r.choice(GENERAL + [33] + BANK + SHBANK + TRADE), r.choice([0, 1, 5, 9, 10, 199])),
        ])()

    # ---------- commands ----------
    def c_put(self, slot=None, iid=None):
        if slot is None:
            slot = self.slot(0.25)
        if slot == 33 and self.cursor_max >= 2:
            slot = self.r.choice(GENERAL)
        iid = iid or self.item()
        self.emit('put %d %d %d' % (slot, iid, self.charges(iid)))
        self.placed[slot] = iid
        if slot == 33:
            self.cursor_max = 1

    def c_cursor(self, iid=None):
        iid = iid or self.item()
        self.emit('cursor %d %d' % (iid, self.charges(iid)))
        self.cursor_max += 1
        self.placed.setdefault(33, iid)

    def c_swap(self):
        r = self.r
        equip = self.theme == 'equip' and r.random() < 0.6
        for _ in range(20):
            a, b = self.slot(0.6), self.slot(0.5)
            if equip:
                held = [sl for sl, i in sorted(self.placed.items()) if self.items.get(i, ('',))[0] == 'equip']
                if held:
                    a = r.choice(held)
                    bits = [x for x in EQUIP if self.items[self.placed[a]][1]['slots'] >> x & 1]
                    b = r.choice(bits) if bits and r.random() < 0.8 else r.choice(EQUIP)
                else:
                    b = r.choice(EQUIP)
                if r.random() < 0.3:
                    a, b = b, a
            if -1 in (a, b) or (parent(a) != b and parent(b) != a):
                break
        else:
            a, b = 23, 24
        if equip:
            race, cls = r.choice(RACES[1:13] + [0, 128, 9999]), r.choice(CLASSES[1:17] + [0, 20])
            deity, lvl = r.choice(DEITIES[:4] + [0, 0]), r.choice([0, 1, 10, 50, 65, 255])
        elif r.random() < 0.6:
            race, cls, deity, lvl = 0, 0, 0, 0
        else:
            race, cls, deity, lvl = r.choice(RACES), r.choice(CLASSES), r.choice(DEITIES), r.choice([0, 1, 10, 50, 65, 255])
        self.emit('swap %d %d %d %d %d %d' % (a, b, race, cls, deity, lvl))
        ia, ib = self.placed.pop(a, None), self.placed.pop(b, None)
        if ia:
            self.placed[b] = ia
        if ib:
            self.placed[a] = ib
        if 33 in (a, b):
            self.cursor_max = max(self.cursor_max, 1)

    def c_delete(self):
        r = self.r
        slot = self.slot(0.7)
        qty = r.choice([0, 0, 1, 1, 2, 5, 20, 100, -1, 1000])
        if slot == 33 and qty > 0 and self.cursor_max >= 2:
            qty = 0
        self.emit('delete %d %d' % (slot, qty))
        if qty <= 0:
            self.placed.pop(slot, None)
        if slot == 33 and qty <= 0:
            self.cursor_max = max(0, self.cursor_max - 1)

    def c_pop(self):
        slot = self.slot(0.7)
        self.emit('pop %d' % slot)
        self.placed.pop(slot, None)
        if slot == 33:
            self.cursor_max = max(0, self.cursor_max - 1)

    def c_putaug(self):
        r = self.r
        slot = self.slot(0.8)
        self.emit('putaug %d %d %d' % (slot, r.choice([0, 0, 1, 2, 3, 4, 5, 6, 10, 255]), self.item('aug', 'aug', 'plain')))

    def c_query(self):
        r = self.r
        c = r.choice(['findfree', 'findfree', 'findtrade', 'findtrade', 'firstfit', 'firstfitstack', 'hasitem', 'hasitem',
                      'hasuse', 'haslore', 'hasspace', 'hasspace', 'canfit', 'nodrop', 'slotallowed', 'equipable',
                      'augslot', 'custom', 'calc', 'calc2', 'light'])
        if c == 'findfree':
            self.emit('findfree %d %d %d %d' % (r.randint(0, 1), r.randint(0, 1), r.choice([0, 0, 1, 2, 3, 4, 5, 255]), r.randint(0, 1)))
        elif c == 'findtrade':
            iid = self.item()
            gs = r.choice([23, 23, 23, 24, 27, 32, 22, 33, 0])
            bs = r.choice([0, 0, 0, 1, 3, 9, 199, 200, 255])
            self.emit('findtrade %d %d %d %d' % (iid, self.charges(iid), gs, bs))
        elif c == 'firstfit':
            self.emit('firstfit %d' % self.item())
        elif c == 'firstfitstack':
            iid = self.item()
            self.emit('firstfitstack %d %d' % (iid, self.charges(iid)))
        elif c == 'hasitem':
            iid = self.placed_id() if r.random() < 0.9 else r.choice([0, 999999])
            self.emit('hasitem %d %d %d' % (iid, r.choice([0, 1, 1, 1, 1, 2, 3, 5, 20, 100, 255]), r.choice(WHERE)))
        elif c == 'hasuse':
            use = self.items[self.placed_id()][1].get('itemtype', 0) if r.random() < 0.7 else r.choice([0, 11, 17, 19, 21, 27, 54, 31, 1])
            self.emit('hasuse %d %d %d' % (use, r.choice([0, 1, 2, 5, 20, 255]), r.choice(WHERE)))
        elif c == 'haslore':
            lg = self.items[self.placed_id()][1].get('loregroup', 0) % (1 << 32) if r.random() < 0.6 else r.choice([0, 1, 2, 3, 500, 999, 4294967295, 7])
            self.emit('haslore %d %d' % (lg, r.choice(WHERE)))
        elif c == 'hasspace':
            self.emit('hasspace %d %d' % (self.item(), r.choice([1, 1, 2, 5, 20, 21, 100, 1000, 0, -1, 32767])))
        elif c == 'canfit':
            self.emit('canfit %d %d' % (self.item(), self.item('bag', 'quiver', 'bandolier')))
        elif c == 'nodrop':
            self.emit('nodrop %d %d' % (self.slot(0.8), r.randint(0, 1)))
        elif c == 'slotallowed':
            self.emit('slotallowed %d %d' % (self.item(), self.slot(0.2)))
        elif c == 'equipable':
            self.emit('equipable %d %d %d' % (self.item('equip', 'equip', 'arrow', 'light'), r.choice(RACES[:13] * 2 + RACES), r.choice(CLASSES[:17] * 2 + CLASSES)))
        elif c == 'augslot':
            self.emit('augslot %d %d' % (self.slot(0.95), r.choice([-1, -1, 0, 1, 2, 3, 4, 8, 64, 1 << 19, 1 << 20, 1 << 30, 2147483647])))
        elif c == 'custom':
            s = r.choice(['', 'a^b', 'k^v^x^y', 'x', 'k^', '^v', 'name^val^name^two', 'a^b^c', '^^'])
            self.emit(('custom %d %s' % (self.slot(0.8), s)).rstrip())
        elif c == 'calc':
            self.emit('calc %d' % self.slot(0.1))
        elif c == 'calc2':
            self.emit('calc2 %d %d' % (self.slot(0.1), r.choice([0, 1, 9, 10, 199, 200, 255])))
        else:
            self.emit('light')

    # ---------- scenarios ----------
    def reset(self, theme):
        r = self.r
        if theme == 'expansion':
            exp = r.choice([16383, 16383 | 0x10000, 0, -1, 16383 & ~0x400, 16383 & ~0x1000, 0x10000, 0x1FFFF & ~0x400,
                            0x1FFFF & ~0x1000, 0x7FFFFFFF, r.randint(0, 0x1FFFF)])
            cb = r.choice([0, 0, 0, 1])
        else:
            exp = r.choice([16383, 16383, -1, 0x1FFFF, 0, 16383 & ~0x400, r.randint(0, 0x1FFFF)])
            cb = r.choice([0, 1])
        self.emit('reset %d %d %d %d %d' % (exp, cb, r.choice([0, 0, 1]), r.choice([0, 0, 0, 1, 2]), r.choice([0, 0, 1])))
        self.placed = {}
        self.cursor_max = 0

    def scenario(self, n):
        r = self.r
        theme = r.choice(['full', 'full', 'bags', 'bags', 'bags', 'cursor', 'cursor', 'stack', 'stack', 'equip', 'equip', 'aug',
                          'lore', 'expansion', 'expansion', 'banks', 'mixed', 'mixed', 'mixed'])
        self.emit('')
        self.emit('# scenario %d: %s' % (n, theme))
        self.theme = theme
        self.reset(theme)
        self.new_items()
        getattr(self, 'setup_' + theme, lambda: None)()
        weights = {
            'full': dict(put=2, cursor=1, swap=2, delete=1, pop=1, putaug=0.2, query=8),
            'bags': dict(put=4, cursor=1, swap=6, delete=2, pop=1, putaug=0.3, query=4),
            'cursor': dict(put=2, cursor=5, swap=5, delete=2, pop=2, putaug=0.3, query=3),
            'stack': dict(put=5, cursor=1, swap=2, delete=5, pop=1, putaug=0.2, query=5),
            'equip': dict(put=3, cursor=1, swap=7, delete=1, pop=1, putaug=1, query=4),
            'aug': dict(put=3, cursor=1, swap=2, delete=1, pop=1, putaug=5, query=5),
            'lore': dict(put=4, cursor=1, swap=2, delete=1, pop=1, putaug=2, query=6),
            'expansion': dict(put=5, cursor=1, swap=4, delete=1, pop=1, putaug=0.3, query=5),
            'banks': dict(put=5, cursor=1, swap=6, delete=2, pop=1, putaug=0.3, query=4),
            'mixed': dict(put=4, cursor=2, swap=4, delete=2, pop=1, putaug=1, query=5),
        }[theme]
        names, w = zip(*weights.items())
        steps = r.randint(10, 32)
        for i in range(steps):
            getattr(self, 'c_' + r.choices(names, w)[0])()
            if r.random() < 0.08:
                self.emit('dump')
        self.emit('dump')

    def fill_bag(self, par, k):
        for _ in range(k):
            self.c_put(bag_slot(par, self.r.randint(0, 9)), self.item('stack', 'arrow', 'throwing', 'plain', 'charged', 'lore', 'equip'))

    def setup_bags(self):
        r = self.r
        for par in r.sample(GENERAL, r.randint(1, 4)):
            self.c_put(par, self.item('bag', 'quiver', 'bandolier'))
            self.fill_bag(par, r.randint(0, 4))
        if r.random() < 0.5:
            self.c_cursor(self.item('bag', 'quiver', 'bandolier'))

    def setup_full(self):
        r = self.r
        for par in GENERAL:
            if r.random() < 0.08:
                continue
            kind = r.choice(['bag', 'any', 'any'])
            self.c_put(par, self.item('bag', 'quiver', 'bandolier') if kind == 'bag' else self.item())
            if kind == 'bag':
                self.fill_bag(par, r.randint(0, 10))

    def setup_banks(self):
        r = self.r
        for par in r.sample(BANK, 2) + r.sample(SHBANK, 1) + r.sample(TRADE, 1):
            self.c_put(par, self.item('bag', 'quiver', 'bandolier') if r.random() < 0.6 else self.item())
            if self.items[self.placed[par]][0] in ('bag', 'quiver', 'bandolier'):
                self.fill_bag(par, r.randint(0, 3))

    def setup_cursor(self):
        for _ in range(self.r.randint(2, 5)):
            self.c_cursor()

    def setup_stack(self):
        for _ in range(self.r.randint(2, 6)):
            self.c_put(self.r.choice(GENERAL), self.item('stack', 'arrow', 'throwing', 'potion'))

    def setup_equip(self):
        for _ in range(self.r.randint(2, 5)):
            self.c_put(self.r.choice(GENERAL + EQUIP), self.item('equip', 'arrow', 'light'))

    def setup_aug(self):
        for _ in range(self.r.randint(1, 3)):
            s = self.r.choice(GENERAL + EQUIP)
            self.c_put(s, self.item('equip'))
            for _ in range(self.r.randint(0, 3)):
                self.emit('putaug %d %d %d' % (s, self.r.randint(0, 6), self.item('aug')))

    def setup_lore(self):
        for _ in range(self.r.randint(2, 5)):
            self.c_put(self.slot(0), self.item('lore', 'aug', 'nodrop', 'bag'))
        if self.r.random() < 0.7:
            par = self.r.choice(GENERAL)
            self.c_put(par, self.item('bag'))
            self.fill_bag(par, 2)
            self.c_put(bag_slot(par, self.r.randint(0, 3)), self.item('nodrop', 'lore'))

    def setup_expansion(self):
        for s in self.r.sample([21, 31, 32, 2016, 2020, 2023, 23, 30], 4):
            self.c_put(s, self.item())


def main():
    g = Gen(random.Random(SEED))
    g.emit('# item/inventory oracle scenarios, generated by crates/zone/harness/items/gen.py (seed %#x)' % SEED)
    for n in range(N_SCENARIOS):
        g.scenario(n)
    sys.stdout.buffer.write(('\n'.join(g.out) + '\n').encode('ascii'))  # LF on every platform


if __name__ == '__main__':
    main()
