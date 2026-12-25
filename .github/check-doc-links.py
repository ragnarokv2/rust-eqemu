#!/usr/bin/env python3
"""Fails on a relative link or a backticked file path in README.md or docs/**/*.md that does not exist."""
import fnmatch, os, re, subprocess, sys

os.chdir(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
files = subprocess.check_output(["git", "ls-files", "--cached", "--others", "--exclude-standard"], text=True).split("\n")
files = [f for f in files if f and os.path.exists(f)]
dirs = {d for f in files for d in (f.rsplit("/", i)[0] for i in range(1, f.count("/") + 1))}
# extensions that name a file of this repository; C++ (.cpp, .h) is upstream and .lua / .pl are quest files
EXT = r"[\w*]\.(rs|md|py|sh|toml|yml|yaml|tsv|sql|ps1)"
TOP = sorted({f.split("/")[0] + "/" for f in files if "/" in f})
# written at run time, on the server, or in the upstream tree
EXCEPTIONS = [
    "tool_game_objects.sql",  # downloaded from GitHub at run time
    # upstream files named by the porting plan
    "build/linux-build.sh", "build/source-db-build.sh", "source-db-build.sh", "vcxproj_dependencies.py",
    "opcode_handlers.py", "build/windows-build.ps1", "generate_salvage.py", "struct_fields.sh",
    "utils/scripts/struct_fields.sh", "linux_installer/install.sh",
]
# made by docs/book/generate_status.py and mdbook
GENERATED = ("docs/book/src/status/", "docs/book/book/")
# dated design notes: they name files that were still to be written
PLANS = ("docs/plans/", "docs/superpowers/")


def slugs(path):
    seen, out, fence = {}, set(), False
    for line in open(path, encoding="utf-8"):
        fence ^= line.startswith("```")
        m = None if fence else re.match(r"#+\s+(.*)", line)
        if m:
            s = re.sub(r"[^\w\- ]", "", re.sub(r"\[([^\]]*)\]\([^)]*\)", r"\1", m[1].strip()).lower()).replace(" ", "-")
            n = seen.get(s, 0)
            seen[s] = n + 1
            out.add(s if n == 0 else f"{s}-{n}")
    return out


def exists(token, base):
    near = os.path.normpath(os.path.join(base, token))
    pool = files + list(dirs)
    crate, _, rest = token.partition("/")
    patterns = [token, "*/" + token] + ([f"*{crate}/src/{rest}"] if rest else [])  # `world/dz.rs`
    return near in pool or token.startswith(GENERATED) or any(fnmatch.fnmatch(f, p) for f in pool for p in patterns)


bad = []
docs = [f for f in files if f.endswith(".md") and (f == "README.md" or f.startswith("docs/"))]
for doc in docs:
    base, fence = os.path.dirname(doc), False
    # an included page's links are resolved from the included file, which is checked itself
    for n, line in enumerate(open(doc, encoding="utf-8"), 1):
        if line.lstrip().startswith("```"):
            fence = not fence
        if fence:
            continue
        for link in re.findall(r"\]\(\s*<?([^)\s>]+)", re.sub(r"`[^`]*`", "``", line)):
            if re.match(r"[a-z]+:", link):
                continue
            path, _, anchor = link.partition("#")
            target = os.path.normpath(os.path.join(base, path)) if path else doc
            if target.startswith(GENERATED):
                continue
            if target not in files and target not in dirs:
                bad.append(f"{doc}:{n}: link {link}")
            elif anchor and target.endswith(".md") and not target.startswith("docs/book/") and anchor not in slugs(target):
                bad.append(f"{doc}:{n}: anchor {link}")
        if doc.startswith(("docs/ledger/",) + PLANS):  # the ledger is generated and names upstream files
            continue
        for code in re.findall(r"`([^`]+)`", line):
            token = re.sub(r"(:\d+(-\d+)?|#\S*)$", "", code.strip()).rstrip("/").removeprefix("./")
            if not re.fullmatch(r"[\w.\-*/]+", token) or token in EXCEPTIONS:
                continue
            if re.search(EXT + "$", token) or (token.startswith(tuple(TOP)) and not re.search(r"\.(cpp|h|cc|lua|pl)$", token)):
                if not exists(token, base):
                    bad.append(f"{doc}:{n}: path `{code}`")

print("\n".join(bad) or f"{len(docs)} pages: every link and path exists")
sys.exit(bool(bad))
