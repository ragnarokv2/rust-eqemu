#!/usr/bin/env python3
"""Counts, per crate, the hits of lints that old code still has and the `allow` attributes, and fails when a count rose.
`write` rewrites lint-ratchet.tsv and refuses a rise: raise a number there by hand only when it is intended."""
import collections, json, pathlib, re, subprocess, sys

LINTS = ["clippy::let_underscore_must_use", "clippy::undocumented_unsafe_blocks"]
ALLOW = re.compile(r"#!?\[\s*(?:cfg_attr\([^\]]*?)?(?:allow|expect)\(")
ROOT = pathlib.Path(__file__).resolve().parent.parent
TSV = ROOT / ".github/lint-ratchet.tsv"
assert len(ALLOW.findall("#![allow(a)] #[cfg_attr(test, expect(b))] #[\nallow(c)] x.expect(\"d\")")) == 3


def crate(path):
    parts = pathlib.PurePath(path).parts
    return parts[1] if parts[0] == "crates" else parts[0]


def counts():
    flags = [a for lint in LINTS for a in ("-W", lint)]
    run = subprocess.run(["cargo", "clippy", "--workspace", "--all-targets", "--message-format=json", "--", *flags],
                         cwd=ROOT, stdout=subprocess.PIPE, encoding="utf-8")
    if run.returncode:
        sys.exit("cargo clippy failed")
    found = collections.Counter()
    hits = set()  # a file compiled for two targets reports twice
    for line in run.stdout.splitlines():
        message = json.loads(line).get("message") or {}
        code = (message.get("code") or {}).get("code")
        if code in LINTS:
            span = next(s for s in message["spans"] if s["is_primary"])
            hits.add((code, span["file_name"], span["line_start"], span["column_start"]))
    for code, file, _, _ in hits:
        found[code, crate(file)] += 1
    for file in ROOT.glob("crates/**/*.rs"):
        rel = file.relative_to(ROOT)
        if "target" not in rel.parts and (n := len(ALLOW.findall(file.read_text(encoding="utf-8")))):
            found["allow", crate(rel)] += n
    return found


def main(mode):
    now = counts()
    old = {}
    if TSV.exists():
        for line in TSV.read_text().splitlines()[1:]:
            lint, name, n = line.split("\t")
            old[lint, name] = int(n)
    rose = [k for k in sorted(now) if TSV.exists() and now[k] > old.get(k, 0)]
    for lint, name in rose:
        print(f"{lint} in {name}: {old.get((lint, name), 0)} -> {now[lint, name]}")
    if rose:
        sys.exit(f"the count rose: fix the new code (or raise the number in {TSV.name} by hand if it is intended)")
    if mode == "write":
        TSV.write_text("lint\tcrate\tcount\n" + "".join(f"{l}\t{c}\t{n}\n" for (l, c), n in sorted(now.items())))
    elif sum(now.values()) < sum(old.values()):
        print(f"counts fell: run `{sys.argv[0]} write` and commit {TSV.name}")


if __name__ == "__main__":
    main(sys.argv[1] if len(sys.argv) > 1 else "check")
