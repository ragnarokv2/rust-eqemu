"""Byte-compare two shared memory files and name the first differing record/field.
usage: python -I compare_shared.py <reference> <candidate> <items|spells> <layout.rs>"""
import re, sys

ref, cand, kind, layout = sys.argv[1:5]
src = open(layout).read()
struct = 'ItemData' if kind == 'items' else 'SpellData'
size = int(re.search(r'size_of::<%s>\(\) == (\d+)' % struct, src).group(1))
fields = sorted((int(o), n) for n, o in re.findall(r'offset_of!\(%s, (\w+)\) == (\d+)' % struct, src))

def field_at(off):
    name = '(padding)'
    for o, n in fields:
        if o <= off: name = n
    return name

CH = 1 << 24
diffs, first = 0, None
with open(ref, 'rb') as a, open(cand, 'rb') as b:
    pos = 0
    while True:
        x, y = a.read(CH), b.read(CH)
        if not x and not y: break
        if x != y:
            n = min(len(x), len(y))
            for i in range(n):
                if x[i] != y[i]:
                    diffs += 1
                    if first is None: first = (pos + i, x[i], y[i])
            diffs += abs(len(x) - len(y))
            if first is None: first = (pos + n, None, None)
        pos += max(len(x), len(y))
print(f'{kind}: {pos} bytes compared, {diffs} differing bytes')
if first:
    off, rx, ry = first
    if kind == 'items':
        elem = 4 + 12 + 4 * 0x10000000
    else:
        elem = 8
    if off >= elem:
        rec, inner = divmod(off - elem, size)
        print(f'first diff at file offset {off}: record {rec}, struct offset {inner} ({field_at(inner)}), ref={rx} cand={ry}')
    else:
        print(f'first diff at file offset {off} (header/offset table), ref={rx} cand={ry}')
