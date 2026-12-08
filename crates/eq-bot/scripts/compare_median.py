"""Medians and spread of the interleaved runs of compare_rounds.sh: reads <dir>/run*_{cpp,rust}/compare_*.json and
loads.tsv, prints a markdown table (median, min-max per stack, the ratio of the medians). A difference smaller than
the spread of either stack is marked "within noise"."""
import glob, json, os, statistics, sys

d = sys.argv[1]


def runs(stack):
    return [json.load(open(f)) for f in sorted(glob.glob(f"{d}/run*_{stack}/compare_*.json"))]


def side(c):
    return c["sides"][0]


def rows(s):
    soak, procs = s["soak"], s["procs"]
    loops = soak["total_loops"]
    cpu = sum(p["cpu_secs"] for p in procs)
    r = {
        "Stack ready (ms)": s["ready_ms"],
        "Loops completed": loops,
        "Step failures": sum(v["failures"] for v in soak["step_latencies"].values()),
        "Disconnects": soak["disconnects"],
        "Server processes that ended": sum(1 for p in procs if p["exited"]),
        "Memory, peak, all processes (MB)": sum(p["peak_rss_mb"] for p in procs),
        "Memory, mean, all processes (MB)": sum(p["mean_rss_mb"] for p in procs),
        "CPU time (s)": cpu,
        "CPU time per loop (ms)": cpu * 1000 / loops if loops else float("nan"),
    }
    for step, v in soak["step_latencies"].items():
        r[f"{step}: median (ms)"] = v["median_ms"]
        r[f"{step}: p95 (ms)"] = v["p95_ms"]
        if step == "zone_in":
            r[f"{step}: first, zone booting (ms)"] = v["first_ms"]
        r[f"{step}: failures"] = v["failures"]
    return r


def fmt(v):
    return "-" if v != v else (f"{v:.0f}" if abs(v) >= 100 or v == int(v) else f"{v:.1f}")


cpp, rust = [[rows(side(c)) for c in runs(s)] for s in ("cpp", "rust")]
if not cpp or not rust:
    sys.exit("compare_median: need runs of both stacks")
first = side(runs("cpp")[0])
print(f"# C++ vs Rust, {len(cpp)} interleaved runs each\n")
print("| Metric | C++ median (min-max) | Rust median (min-max) | Rust / C++ | Reading |\n|---|---:|---:|---:|---|")
for k in cpp[0]:
    a = [r[k] for r in cpp if k in r]
    b = [r[k] for r in rust if k in r]
    if not a or not b or not any(a + b):
        continue  # a step the load never ran
    ma, mb = statistics.median(a), statistics.median(b)
    ratio = f"{mb / ma:.2f}x" if ma else ("same" if mb == 0 else "-")
    if k.endswith("(ms)") and ma < 1:
        ratio = "-"  # a ratio of sub-millisecond figures says nothing
    # noise: the gap of the medians is smaller than the wider run-to-run spread
    noise = abs(ma - mb) <= max(max(a) - min(a), max(b) - min(b))
    rd = "within noise" if noise else ("Rust lower" if mb < ma else "Rust higher")
    print(f"| {k} | {fmt(ma)} ({fmt(min(a))}-{fmt(max(a))}) | {fmt(mb)} ({fmt(min(b))}-{fmt(max(b))}) | {ratio} | {rd} |")
print("\nLoad average (1 minute) before and after each run:\n\n| Run | Stack | Before | After |\n|---|---|---:|---:|")
for line in open(f"{d}/loads.tsv").read().splitlines()[1:]:
    print("| " + " | ".join(line.split("\t")) + " |")
