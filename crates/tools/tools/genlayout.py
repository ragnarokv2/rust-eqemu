import re, sys
# genlayout.py <pdbdump output> <out.rs>, or genlayout.py --json <layoutdump dump.json> <out.rs>
JSON = sys.argv[1] == '--json'
if JSON: del sys.argv[1]
def pdb_ty(t):
    # a layoutdump JSON type in the pdbdump spelling
    k = t['k']
    if k == 'p':
        c, s, sg = t['c'], t['s'], t['sg']
        if c == 'f': return {4: 'F32', 8: 'F64'}[s]
        named = {'char': 'RChar', 'schar': 'Char', 'uchar': 'UChar', 'bool': 'Bool8'}
        return named.get(c) or {(2, True): 'Short', (2, False): 'UShort', (4, True): 'I32', (4, False): 'U32'}[(s, sg)]
    if k == 'a': return f"[{pdb_ty(t['e'])} ; [{t['n']}]]"
    if k == 'enum': return f"enum {t['n']} : {pdb_ty(t['u'])}"
    if k == 's': return f"struct {t['n']}"
    raise ValueError(t)
lines = []
if JSON:
    import json
    for s in json.load(open(sys.argv[1]))['structs']:
        if s['n'] not in ('EQ::item::ItemEffect_Struct', 'EQ::ItemData', 'SPDat_Spell_Struct'): continue
        lines.append(f"== {s['n']} size {s['size']}")
        lines += [f"{f['o']}\t{f['name']}\t{pdb_ty(f['t'])}" for f in s['f']]
else:
    lines = open(sys.argv[1]).read().splitlines()
structs = {}; cur = None
for l in lines:
    m = re.match(r'== (\S+) size (\d+)', l)
    if m:
        cur = m.group(1)
        if cur in structs: cur = None; continue
        structs[cur] = (int(m.group(2)), []); continue
    if cur and '\t' in l:
        off, name, ty = l.split('\t')
        structs[cur][1].append((int(off), name, ty))
prim = {'UChar':('u8',1),'RChar':('u8',1),'Char':('i8',1),'Bool8':('bool',1),'Short':('i16',2),'UShort':('u16',2),'I32':('i32',4),'U32':('u32',4),'F32':('f32',4)}
def rty(ty):
    m = re.match(r'\[(\w+) ; \[(\d+)\]\]', ty)
    if m:
        t, sz = prim[m.group(1)]; return f'[{t}; {int(m.group(2))//sz}]'
    if ty.startswith('enum'): return 'i32'
    if ty.startswith('struct EQ::item::ItemEffect_Struct'): return 'ItemEffect'
    return prim[ty][0]
out = ['// Generated from C:/eqdev/server/zone.pdb (MSVC x64) by tools/genlayout.py from the tools/pdbdump output.' if not JSON else
       '// Generated from the headers (MSVC x64 sizeof/offsetof) by tools/genlayout.py --json from a layoutdump dump.json.',
       '// Field order and names follow common/item_data.h and common/spdat.h of the NMS build tree.',
       '// Every offset and size below is asserted at compile time against the PDB values.',
       '#![allow(non_snake_case)]', 'use std::mem::{offset_of, size_of};', '']
names = {'EQ::item::ItemEffect_Struct':'ItemEffect','EQ::ItemData':'ItemData','SPDat_Spell_Struct':'SpellData'}
for cname in ['EQ::item::ItemEffect_Struct','EQ::ItemData','SPDat_Spell_Struct']:
    size, fields = structs[cname]; rn = names[cname]
    out.append(f'/// `{cname}`, {size} bytes.')
    out.append('#[repr(C)]'); out.append(f'pub struct {rn} {{')
    seen = set(); asserts = []
    for off, name, ty in fields:
        if off in seen: continue  # union alias (Fulfilment/CastTime): keep the first
        seen.add(off)
        if name == 'Fulfilment': name = 'CastTime'
        out.append(f'    pub {name}: {rty(ty)},')
        asserts.append(f'const _: () = assert!(offset_of!({rn}, {name}) == {off});')
    out.append('}')
    out.append(f'const _: () = assert!(size_of::<{rn}>() == {size});')
    out += asserts; out.append('')
open(sys.argv[2],'w',newline='\n').write('\n'.join(out))
