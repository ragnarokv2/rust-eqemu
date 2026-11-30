#!/usr/bin/env python3
"""Append the in-process server log findings to a soak report.

The zone and world run inside the soak test and print to its stdout, which the test cannot
capture itself. Run the test with `--nocapture > soak.log`, then:

    python soak_scan.py soak.log C:/eqdev/uat/results/soak_<ts>.md

Adds counts of [Error] lines (digits folded), panics, and the debug entity-removal assertions
(`still targets` / `still trades` / `still hates`, from `assert_scrubbed`).
"""
import collections
import re
import sys

log, report = sys.argv[1], sys.argv[2]
errors = collections.Counter()
panics = []
scrub = []
for line in open(log, encoding="utf8", errors="replace"):
    line = line.rstrip()
    if line.startswith("[Error]"):
        # fold digits (pids, ids) so repeats of one message count together
        errors[re.sub(r"\d+", "N", line)[:300]] += 1
    if "PANIC:" in line or "panicked at" in line:
        panics.append(line[:500])
    if re.search(r"still (targets|trades with|hates)", line):
        scrub.append(line[:500])

out = ["", "## Server log scan (zone and world stdout)", ""]
out.append(f"- [Error] lines: {sum(errors.values())} ({len(errors)} distinct)")
out.append(f"- Panics: {len(panics)}")
out.append(f"- Entity-removal assertion failures (assert_scrubbed): {len(scrub)}")
out.append("")
if errors:
    out += ["### [Error] lines", "", "| count | message |", "|---|---|"]
    out += [f"| {n} | `{m}` |" for m, n in errors.most_common(40)]
    out.append("")
if panics:
    out += ["### Panics", "", "```"] + panics[:20] + ["```", ""]
if scrub:
    out += ["### assert_scrubbed", "", "```"] + scrub[:20] + ["```", ""]
open(report, "a", encoding="utf8").write("\n".join(out) + "\n")
print("\n".join(out[:8]))
