"""Transcribes Mob::PassCastRestriction and Mob::SendCastRestrictionMessage of zone/spell_effects.cpp
and the tables they read into Rust. usage: gen_cast_restrictions.py <EQEmu dir> <out.rs>"""
import re, sys
U, OUT = sys.argv[1], sys.argv[2]
rd = lambda p: open(f'{U}/{p}', encoding='latin-1').read()

def consts(text, ns):
    m = re.search(r'namespace %s\s*\{(.*?)\n\}' % ns, text, re.S)
    return dict((a, int(b)) for a, b in re.findall(r'constexpr\s+\w+\s+(\w+)\s*=\s*(\d+)\s*;', m.group(1)))
body_types = consts(rd('common/bodytypes.h'), 'BodyType')
races = consts(rd('common/races.h'), 'Race')
classes = consts(rd('common/classes.h'), 'Class')
spdat = rd('common/spdat.h')
enum = re.search(r'enum SpellRestriction\s*\{(.*?)\n\};', spdat, re.S).group(1)
restr = [(a, int(b)) for a, b in re.findall(r'^\s*(\w+)\s*=\s*(\d+)\s*,', enum, re.M)]
defines = dict((a, int(b)) for a, b in re.findall(r'#define\s+(SPELL(?:GROUP)?_\w+)\s+(\d+)', spdat))

src = rd('zone/spell_effects.cpp').split('\n')
def func(start):
    i = next(k for k, l in enumerate(src) if l.startswith(start))
    j = next(k for k in range(i, len(src)) if src[k] == '}')
    return src[i:j + 1]

def snake(n):
    return re.sub(r'(?<=[a-z0-9])(?=[A-Z])', '_', n).upper()

used = {'body': set(), 'race': set(), 'class': set(), 'def': set()}
def cond_to_rust(c):
    c = ' '.join(c.split())
    def ns(kind, table):
        def f(m):
            used[kind].add(m.group(1))
            assert m.group(1) in table, m.group(1)
            return f'{kind}::{snake(m.group(1))}'
        return f
    c = re.sub(r'BodyType::(\w+)', ns('body', body_types), c)
    c = re.sub(r'Race::(\w+)', ns('race', races), c)
    c = re.sub(r'Class::(\w+)', ns('class', classes), c)
    c = c.replace('Gender::Male', '0').replace('Gender::Female', '1')
    c = c.replace('!CastToClient()->GetHorseId()', '!m.on_horse')
    c = c.replace('CastToClient()->GetEndurancePercent()', 'm.endurance_pct')
    for a, b in [('GetBodyType()', 'm.body'), ('GetRace()', 'm.race'), ('GetClass()', 'm.class'),
                 ('GetGender()', 'm.gender'), ('GetHPRatio()', 'm.hp_ratio'), ('GetManaRatio()', 'm.mana_ratio'),
                 ('GetLevel()', 'm.level'), ('IsClient()', 'm.is_client'), ('IsBot()', 'false'),
                 ('IsMerc()', 'false'), ('IsRaidTarget()', 'm.raid_target'), ('IsEngaged()', 'm.engaged'),
                 ('HasShieldEquipped()', 'm.shield'), ('CanThisClassDualWield()', 'm.can_dual_wield')]:
        c = c.replace(a, b)
    names = {'Fighter': 'fighter', 'NonSpellFighter': 'non_spell_fighter', 'Hybrid': 'hybrid', 'Caster': 'caster',
             'INTCaster': 'int_caster', 'WISCaster': 'wis_caster', 'Plate': 'plate'}
    c = re.sub(r'\bIs(\w+?)Class\(m\.class\)', lambda m: 'is_%s_class(m.class)' % names[m.group(1)], c)
    c = c.replace(' || false', '')
    def grp(m):
        used['def'].add(m.group(1)); return f'm.spell_groups.contains(&{m.group(1)})'
    c = re.sub(r'HasBuffWithSpellGroup\((\w+)\)', grp, c)
    def fb(m):
        used['def'].add(m.group(1)); return f'm.buff_spells.contains(&{m.group(1)})'
    c = re.sub(r'FindBuff\((\w+)\)', fb, c)
    c = re.sub(r'(m\.(?:hp|mana)_ratio\s*(?:<=|>=|<|>|==)\s*)(\d+)\b', r'\1\2.0', c)
    assert not re.search(r'\b(Get|Is|Has|Cast|Find)[A-Z]\w*\(', c.replace('is_', '')), c
    return c

# ---- PassCastRestriction
f = func('bool Mob::PassCastRestriction')
text = '\n'.join(f)
sw = text[text.index('switch(value)'):]
sw_end = sw.index('\n\t}\n')
tail = sw[sw_end:]
groups = re.split(r'\n\t\tcase ', sw[:sw_end])[1:]
arms, special, labels = [], [], []
for g in groups:
    first, _, rest = g.partition('\n')
    name = first.split(':')[0].strip()
    labels.append(name)
    code = [l.strip() for l in rest.split('\n') if l.strip() and not l.strip().startswith('//')]
    if not code:
        continue
    names, labels = labels, []
    if names == ['1']:
        continue
    joined = ' '.join(code)
    joined = re.sub(r'\s*break;\s*$', '', joined)
    joined = re.sub(r'\s*//.*$', '', joined)
    if joined in ('return true;', 'return false;'):
        arms.append((names, joined[7:-1])); continue
    m = re.fullmatch(r'if\s*\((.*)\)\s*\{?\s*return\s+true;\s*\}?', joined)
    if m and 'count' not in joined and 'else' not in joined and ' if ' not in joined:
        arms.append((names, cond_to_rust(m.group(1)))); continue
    special.append((names, joined))
assert not labels
out = []
w = out.append
w('//! Transcribed by tools/gen_cast_restrictions.py from upstream 57a09d4: `enum SpellRestriction`')
w('//! (common/spdat.h),')
w('//! `Mob::PassCastRestriction` and `Mob::SendCastRestrictionMessage` (zone/spell_effects.cpp) and the')
w('//! body type, race, class and spell constants they read. The cases the script does not')
w('//! transcribe are written by hand in cast_restriction.rs (`special`).')
w('#![allow(dead_code, unused_parens, clippy::nonminimal_bool, clippy::manual_range_contains, clippy::manual_range_patterns)]')
w('')
w('use super::{RestrictionMob, special};')
w('')
w('/// `enum SpellRestriction`')
w('pub(crate) mod r {')
for a, b in restr:
    w(f'    pub const {a}: i32 = {b};')
w('}')
w('')
bodies = {}
def emit(kind, table, ty):
    w(f'mod {kind} {{')
    for n in sorted(used[kind], key=lambda n: table[n]):
        w(f'    pub const {snake(n)}: {ty} = {table[n]};')
    w('}')
    w('')
# render arms first to fill `used`
rendered = []
for names, cond in arms:
    pat = ' | '.join('r::' + n for n in names)
    rendered.append(f'        {pat} => {cond},')
emit('body', body_types, 'i32'); emit('race', races, 'i32'); emit('class', classes, 'i32')
for n in sorted(used['def']):
    w(f'const {n}: i32 = {defines[n]};')
w('')
for nm, members in [('fighter', 'Warrior Paladin Ranger ShadowKnight Monk Bard Rogue Beastlord Berserker'),
                    ('non_spell_fighter', 'Warrior Monk Bard Rogue Berserker'),
                    ('hybrid', 'Paladin Ranger ShadowKnight Bard Beastlord'),
                    ('caster', 'Cleric Druid Shaman Necromancer Wizard Magician Enchanter'),
                    ('int_caster', 'Necromancer Wizard Magician Enchanter'),
                    ('wis_caster', 'Cleric Druid Shaman'),
                    ('plate', 'Warrior Cleric Paladin ShadowKnight Bard')]:
    vals = ' | '.join(str(classes[m]) for m in members.split())
    w(f'/// common/classes.cpp ({members})')
    w(f'pub(super) fn is_{nm}_class(class: i32) -> bool {{')
    w(f'    matches!(class, {vals})')
    w('}')
    w('')
w('/// The switch of `Mob::PassCastRestriction`: Some(passes) for an id it names, None for the others')
w('/// (the ranges that follow it).')
w('pub(super) fn switch(value: i32, m: &RestrictionMob) -> Option<bool> {')
w('    Some(match value {')
w('        1 => true,')
for l in rendered:
    w(l)
for names, _ in special:
    pat = ' | '.join('r::' + n for n in names)
    w(f'        {pat} => special(value, m),')
w('        _ => return None,')
w('    })')
w('}')
w('')
sys.stderr.write('SPECIAL:\n' + '\n'.join(f'{n}: {c}' for n, c in special) + '\nTAIL:' + tail + '\n')

# ---- SendCastRestrictionMessage
f = func('void Mob::SendCastRestrictionMessage')
text = '\n'.join(f)
sw = text[text.index('switch (requirement_id)'):]
dflt = sw.index('\tdefault:')
groups = re.split(r'\n\tcase ', sw[:dflt])[1:]
msgs, labels = [], []
MSG = r'Message\(Chat::Red, fmt::format\("\{\} (.*?)", msg\)\.c_str\(\)\);'
for g in groups:
    first, _, rest = g.partition('\n')
    labels.append(first.split(':')[0].strip())
    found = re.findall(MSG, rest)
    if not found:
        assert not rest.strip() or rest.strip() == 'break;', rest
        continue
    names, labels = labels, []
    if 'target_requirement' in rest:
        assert len(found) == 2, rest
        msgs.append((names, found[0], found[1]))
    else:
        assert len(found) == 1, rest
        msgs.append((names, found[0], found[0]))
assert not labels
w('/// The text `Mob::SendCastRestrictionMessage` adds for a restriction id: for a target that fails')
w('/// it, and for a caster that does.')
w('pub(super) fn text(id: i32) -> Option<(&\'static str, &\'static str)> {')
w('    Some(match id {')
for names, a, b in msgs:
    pat = ' | '.join('r::' + n for n in names)
    a2 = a.replace('\\"', '"'); b2 = b.replace('\\"', '"')
    w(f'        {pat} => ({a2!r}, {b2!r}),'.replace("('", '("').replace("', '", '", "').replace("')", '")') if "'" not in a2 + b2 and '"' not in a2 + b2 else
      f'        {pat} => (r#"{a2}"#, r#"{b2}"#),')
w('        _ => return None,')
w('    })')
w('}')
open(OUT, 'w').write('\n'.join(out) + '\n')
sys.stderr.write(f'{len(arms)} arms, {len(special)} special, {len(msgs)} messages\n')
