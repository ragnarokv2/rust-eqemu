#!/usr/bin/env python3
"""Git merge driver for the clock conversion: base and main get the file's own call rewrites
before the three-way merge, so only real overlaps with hand-made changes conflict.

    echo '*.rs merge=clock' >> .git/info/attributes
    git -c merge.clock.driver='python3 tools/clock-merge.py %O %A %B %P' merge origin/main
    then: remove that line, `cargo clippy` (direct calls in files only main changed), review the log.

Calls main added to a file that was converted are rewritten too: the log names the file.
"""
import difflib, re, subprocess, sys

TOKEN = re.compile(r'\w+(?:::\w+)*|\s+|.')


def mapping(base, ours):
    """old path -> new path, only where the branch rewrote it one way."""
    a, b = ([t for t in TOKEN.findall(s) if not t.isspace()] for s in (base, ours))
    seen = {}
    for op, i1, i2, j1, j2 in difflib.SequenceMatcher(None, a, b, autojunk=False).get_opcodes():
        if op == 'replace' and i2 - i1 == j2 - j1:
            for old, new in zip(a[i1:i2], b[j1:j2]):
                if new.startswith('eq_clock::') and '::' in old:
                    seen.setdefault(old, set()).add(new)
    return {old: new.pop() for old, new in seen.items() if len(new) == 1}


def rewrite(src, m):
    return ''.join(m.get(t, t) for t in TOKEN.findall(src))


if __name__ == '__main__':
    base, ours, theirs, path = sys.argv[1:5]
    read = lambda p: open(p, encoding='utf-8', newline='').read()
    m = mapping(read(base), read(ours))
    for p in (base, theirs):
        s = rewrite(read(p), m)
        open(p, 'w', encoding='utf-8', newline='').write(s)
    if m:
        print(f'clock: {path}: {m}', file=sys.stderr)
    sys.exit(subprocess.call(['git', 'merge-file', '-L', 'branch', '-L', 'base', '-L', 'main', ours, base, theirs]))
