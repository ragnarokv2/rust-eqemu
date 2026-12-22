#!/usr/bin/env python3
"""Every test of `diff_cpp -- --list` must be selected by exactly one step of acceptance.yml and fuzz.yml.

A test that does nothing without an env variable (its gate) counts only in a step that sets the variable:
elsewhere it returns at once and passes. Needs cargo and PyYAML."""
import os, pathlib, re, subprocess, sys
import yaml

# `diff_<area>_*` tests return at once without EQBOT_<AREA>
AREAS = {"casting", "death", "economy", "gm", "pets", "quest", "stats", "trade", "world", "zoning"}
# gates no CI step sets: these run by hand only, so their one selection is a no-op
OPT_IN = {"EQBOT_AA", "EQBOT_CASTING", "EQBOT_COMBAT", "EQBOT_QUEST", "EQBOT_TSRATE"}


def gate(name):
    if name.startswith("diff_fuzz::diff_fuzz_"):
        return {"run": "EQBOT_FUZZ", "merge": "EQBOT_FUZZ_MERGE"}[name.rsplit("_", 1)[1]]
    if name.startswith("combatstats::") and not name.startswith("combatstats::stats::tests::"):
        return "EQBOT_COMBAT"
    if re.fullmatch(r"cpp_and_rust_agree_on_[a-z]+_aas", name):
        return "EQBOT_AA"
    if name == "cpp_and_rust_agree_on_tradeskill_rates":
        return "EQBOT_TSRATE"
    m = re.search(r"(?:^|::)diff_([a-z]+)_", name)
    if not m:
        return None
    if m[1] not in AREAS:
        sys.exit(f"{name}: unknown area 'diff_{m[1]}_', add it and its env gate to .github/check-diff-shards.py")
    return "EQBOT_" + m[1].upper()


def steps():
    """(where, env names, filters, skips) of every workflow step that runs the diff_cpp tests."""
    for wf in ("acceptance.yml", "fuzz.yml"):
        jobs = yaml.safe_load(pathlib.Path(".github/workflows", wf).read_text())["jobs"]
        for (job_id, job), step in ((j, s) for j in jobs.items() for s in j[1]["steps"]):
            cmds = re.findall(r"cargo test [^\n]*--test diff_cpp\b([^\n|]*)", step.get("run", ""))
            if not cmds:
                continue
            for m in job.get("strategy", {}).get("matrix", {}).get("include", [{}]):
                cond = str(step.get("if", ""))
                extra = re.search(r"contains\(matrix\.extra, '(\w+)'\)", cond)
                if extra and extra[1] not in m.get("extra", ""):
                    continue
                if "matrix.args != ''" in cond and not m.get("args"):
                    continue
                if cond and not extra and "matrix.args != ''" not in cond:
                    sys.exit(f"{wf} {job_id}: cannot read the step condition: {cond}")
                for cmd in cmds:
                    args = re.sub(r"\$\{\{ matrix\.(\w+) \}\}", lambda x: m[x[1]], cmd).replace("2>&1", "").split()
                    words, filters, skips = iter(args), [], []
                    for w in words:
                        if w == "--skip":
                            skips.append(next(words))
                        elif w == "--test-threads":
                            next(words)
                        elif w == "--no-run":
                            break
                        elif w not in ("--", "--nocapture"):
                            if w.startswith(("-", "$")):
                                sys.exit(f"{wf} {job_id}: cannot read the test argument {w}")
                            filters.append(w)
                    else:
                        env = {**job.get("env", {}), **step.get("env", {})}
                        where = f"{wf} {job_id} {m.get('name') or m.get('suffix') or ''}".strip()
                        yield where, set(env), filters, skips


def main():
    listed = subprocess.run(["cargo", "test", "-q", "-p", "eq-bot", "--test", "diff_cpp", "--", "--list"],
                            check=True, stdout=subprocess.PIPE, text=True).stdout
    names = [line[: -len(": test")] for line in listed.splitlines() if line.endswith(": test")]
    if not names:
        sys.exit("`diff_cpp -- --list` gave no test names")
    runs = list(steps())
    bad = 0
    for name in names:
        g = gate(name)
        need = None if g in OPT_IN else g
        hits = [where for where, env, filters, skips in runs
                if (need is None or need in env)
                and (not filters or any(f in name for f in filters))
                and not any(s in name for s in skips)]
        if len(hits) != 1:
            with_gate = f" with {need}" if need else ""
            print(f"{name}: selected {len(hits)} times{with_gate} (want 1) {hits}")
            bad += 1
    print(f"{len(names)} diff_cpp tests, {bad} not selected exactly once")
    sys.exit(bool(bad))


if __name__ == "__main__":
    os.chdir(pathlib.Path(__file__).resolve().parent.parent)
    main()
