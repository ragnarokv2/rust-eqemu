#!/usr/bin/env python3
"""Casts every player spell, and every activated AA's spell, up to level 65 on upstream C++ and on the Rust server
and keeps a table of which differ. See DIFF_SPELLS.md, "The sweep".

Needs EQEMU_SERVER_DIR, EQBOT_CPP_BIN and EQBOT_CPP_SRC like `diff_cpp`, and the `mysql` client."""
import argparse, concurrent.futures, json, os, pathlib, re, shutil, signal, subprocess, sys, threading, time

ROOT = pathlib.Path(__file__).resolve().parents[2]
TEST = "diff_spells::cpp_and_rust_agree_on_spell_effects_batch_0"
# items a player can get: dropped, sold, made, lying on the ground or given at creation (quest rewards are not in the database)
OBTAINABLE = ("id IN (SELECT item_id FROM lootdrop_entries UNION SELECT item FROM merchantlist "
              "UNION SELECT item_id FROM tradeskill_recipe_entries WHERE successcount > 0 "
              "UNION SELECT item FROM ground_spawns UNION SELECT item_id FROM starting_items)")
# the effects that take the character out of the zone or move it: the windows of one zone cannot compare them
MOVES = {26, 83, 88, 104, 145, 309, 322, 437}
RESULT = re.compile(r'^SPRESULT .*? spell (\d+) (".*?").*? (PASS|FAIL) (C\+\+ .*)$')


def database():
    conf = json.loads(pathlib.Path(os.environ["EQEMU_SERVER_DIR"], "eqemu_config.json").read_text())
    return conf["server"]["database"]


def sql(query):
    d = database()
    out = subprocess.run(["mysql", "-h", d["host"], "-P", str(d["port"]), "-u", d["username"], "--protocol=tcp",
                          "-N", "-B", d["db"], "-e", query], check=True, stdout=subprocess.PIPE, text=True,
                         env={**os.environ, "MYSQL_PWD": d["password"]}).stdout
    return [line.split("\t") for line in out.splitlines()]


def spells():
    """(id, takes the character elsewhere): one spell of every effect and target combination, and then the rest.
    Player spells and activated AAs come before what only items cast."""
    classes = ",".join(f"classes{i}" for i in range(1, 17))
    effects = ",".join(f"effectid{i}" for i in range(1, 13))
    player = f"(LEAST({classes}) <= 65 OR id IN (SELECT spell FROM aa_ranks WHERE spell > 0 AND level_req <= 65))"
    item = " OR ".join(f"id IN (SELECT {c} FROM items WHERE {c} > 0 AND {OBTAINABLE})"
                       for c in ("clickeffect", "proceffect"))
    rows = sql(f"SELECT id, targettype, goodEffect, {effects} FROM spells_new WHERE {player} OR {item} "
               f"ORDER BY NOT {player}, id")
    seen, first, rest = set(), [], []
    for r in rows:
        fx = frozenset(int(x) for x in r[3:]) - {254}
        group = (fx, r[1], r[2])
        (rest if group in seen else first).append((int(r[0]), bool(fx & MOVES)))
        seen.add(group)
    return first, rest


def test_binary():
    out = subprocess.run(["cargo", "test", "-p", "eq-bot", "--test", "diff_cpp", "--no-run", "--message-format=json"],
                         cwd=ROOT, check=True, stdout=subprocess.PIPE, text=True).stdout
    for line in out.splitlines():
        m = json.loads(line)
        if m.get("reason") == "compiler-artifact" and m.get("executable") and m["target"]["name"] == "diff_cpp":
            return m["executable"]
    sys.exit("no diff_cpp binary")


def run_chunk(binary, ids, fast, cast, log):
    """One test process (its own scratch database and servers): {id: (verdict, detail)} of the rows it finished."""
    env = {**os.environ, "EQBOT_SPELL_IDS": ",".join(map(str, ids)), "EQBOT_RNG_ONCE": "1",
           "EQBOT_SPELL_FAST": "1" if fast else "0",
           "EQBOT_SPELL_CAST": "1" if cast else "0", "RUST_BACKTRACE": "1",
           # the report and the C++ logs (cpp-logs-spfx) of this run, apart from the runs beside it
           "EQBOT_DIFF_OUT": str(log.with_suffix("") / "report.json")}
    with open(log, "w") as f:
        p = subprocess.Popen([binary, TEST, "--exact", "--nocapture"], cwd=ROOT / "crates/eq-bot", env=env,
                             stdout=f, stderr=subprocess.STDOUT, start_new_session=True)
        try:
            p.wait(timeout=240 + len(ids) * (15 if fast else 30) * (3 if cast else 1))
        except subprocess.TimeoutExpired:
            pass
        finally:
            # the C++ servers the test started are in its process group
            try:
                os.killpg(p.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            p.wait()
    d = database()
    subprocess.run(["mysql", "-h", d["host"], "-P", str(d["port"]), "-u", d["username"], "--protocol=tcp", "-e",
                    f"DROP DATABASE IF EXISTS test_eqbot_diff_{p.pid}_spfx12"],
                   env={**os.environ, "MYSQL_PWD": d["password"]}, check=False)
    out = {}
    for line in pathlib.Path(log).read_text(errors="replace").splitlines():
        m = RESULT.match(line)
        if m:
            # `#castspell` always answers, so a row without one C++ packet means the C++ zone is gone (a crash, or a
            # zone change it did not finish): that row takes the blame and the rows after it run again
            if m[4].startswith("C++ [] "):
                out[int(m[1])] = ("CRASH", f"{m[2]} C++ stopped answering, see {log.with_suffix('')}")
                return out
            out[int(m[1])] = (m[3], f"{m[2]} {m[4]}")
    shutil.rmtree(log.with_suffix(""), ignore_errors=True)
    return out


def read(results):
    """The last line of every spell wins."""
    out = {}
    if results.exists():
        for line in results.read_text().splitlines():
            i, verdict, mode, detail = line.split("\t", 3)
            out[int(i)] = (verdict, mode, detail)
    return out


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("ids", nargs="*", type=int, help="only these spells (default: all without a result)")
    ap.add_argument("--out", help="results.tsv and the logs (default target/spell-sweep, -cast with --cast)")
    ap.add_argument("--jobs", type=int, default=4, help="server pairs at once")
    ap.add_argument("--chunk", type=int, default=60, help="spells of one server pair")
    ap.add_argument("--first", action="store_true", help="only one spell of every effect and target combination")
    ap.add_argument("--confirm", action="store_true", help="run the FAILs of the short windows again in long ones")
    ap.add_argument("--cast", action="store_true", help="real casts from a gem: cast time, mana, reagents, recast")
    a = ap.parse_args()
    out = pathlib.Path(a.out or ROOT / ("target/spell-sweep-cast" if a.cast else "target/spell-sweep"))
    (out / "logs").mkdir(parents=True, exist_ok=True)
    results = out / "results.tsv"
    done = read(results)
    fast = not a.confirm
    if a.ids:
        todo = a.ids
    else:
        first, rest = spells()
        want = first if a.first else first + rest
        if a.confirm:
            todo = [i for i, _ in want if done.get(i, ("", ""))[:2] == ("FAIL", "fast")]
        else:
            todo = [i for i, moves in want if not moves and i not in done]
    print(f"{len(todo)} spells to run, {len(done)} with a result", flush=True)
    if not todo:
        return
    # a copy, so that a build beside a long run does not change what it compares
    binary = shutil.copy(test_binary(), out / "diff_cpp")
    lock = threading.Lock()
    queue = [todo[i:i + a.chunk] for i in range(0, len(todo), a.chunk)]
    dead, n, count = 0, 0, 0
    started = time.time()
    with concurrent.futures.ThreadPoolExecutor(a.jobs) as pool:
        running = {}
        while queue or running:
            while queue and len(running) < a.jobs:
                ids = queue.pop(0)
                n += 1
                log = out / "logs" / f"{int(started)}-{n}.log"
                running[pool.submit(run_chunk, binary, ids, fast, a.cast, log)] = (ids, log)
            finished, _ = concurrent.futures.wait(running, return_when=concurrent.futures.FIRST_COMPLETED)
            for f in finished:
                ids, log = running.pop(f)
                got = f.result()
                left = [i for i in ids if i not in got]
                if not got:
                    # nothing finished: the first spell of the chunk (rows run by id) takes the blame
                    dead += 1
                    if dead >= 3:
                        sys.exit(f"three runs in a row finished nothing, see {log}")
                    crash = min(left)
                    left.remove(crash)
                    got = {crash: ("CRASH", f"no result, see {log}")}
                else:
                    dead = 0
                if left:
                    queue.insert(0, left)
                with lock, open(results, "a") as r:
                    for i, (verdict, detail) in sorted(got.items()):
                        r.write(f"{i}\t{verdict}\t{'fast' if fast else 'slow'}\t{detail}\n")
                count += len(got)
                bad = sum(1 for v, _ in got.values() if v != "PASS")
                print(f"{count}/{len(todo)} (+{len(got)}, {bad} differ) {time.time() - started:.0f}s {log.name}",
                      flush=True)


if __name__ == "__main__":
    main()
