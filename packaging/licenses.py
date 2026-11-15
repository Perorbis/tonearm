#!/usr/bin/env python3
"""Collects the licenses Tonearm's macOS and Windows builds must reproduce.

Walks the crates compiled into the app for each shipped target (normal dependencies only:
build scripts, proc macros and dev dependencies never reach the binary), picks for each crate
the least demanding of the licenses it offers, and keeps those whose terms ask for the notice to
travel with binaries. Licenses that don't (Unlicense, CC0, 0BSD, MIT-0, Zlib, BSL-1.0, Apache
with the LLVM exception) are left out, as is a crate that offers one of them.

Writes src/licenses.json (shown in Settings → Open-source licenses) and
packaging/THIRD-PARTY-LICENSES.txt (shipped next to the app). `--check` fails when either is out
of date, for CI.

Run from the repository root: python3 packaging/licenses.py
"""

import hashlib
import json
import os
import re
import subprocess
import sys

TARGETS = ["aarch64-apple-darwin", "x86_64-apple-darwin", "x86_64-pc-windows-msvc"]

# No notice needed in a binary distribution.
FREE = {"Unlicense", "CC0-1.0", "0BSD", "MIT-0", "Zlib", "BSL-1.0", "Apache-2.0 WITH LLVM-exception"}
# Among licenses that need one, the order to prefer: the shortest obligations first.
PREFER = ["MIT", "ISC", "BSD-2-Clause", "BSD-3-Clause", "Apache-2.0", "Unicode-3.0", "MPL-2.0", "CDLA-Permissive-2.0"]

NAMES = {
    "MIT": "MIT License",
    "ISC": "ISC License",
    "BSD-2-Clause": "BSD 2-Clause License",
    "BSD-3-Clause": "BSD 3-Clause License",
    "Apache-2.0": "Apache License 2.0",
    "Unicode-3.0": "Unicode License v3",
    "MPL-2.0": "Mozilla Public License 2.0",
    "CDLA-Permissive-2.0": "Community Data License Agreement – Permissive 2.0",
    "OFL-1.1": "SIL Open Font License 1.1",
}

# How to tell a license file's license from its text.
SIGNS = [
    ("Apache-2.0", "apache license"),
    ("MPL-2.0", "mozilla public license"),
    ("Unicode-3.0", "unicode license v3"),
    ("CDLA-Permissive-2.0", "community data license agreement"),
    ("ISC", "permission to use, copy, modify, and/or distribute"),
    ("BSD-3-Clause", "neither the name"),
    ("BSD-2-Clause", "redistribution and use in source and binary forms"),
    ("MIT", "permission is hereby granted, free of charge"),
]

NOTICE_LINE = re.compile(r"^\s*(copyright\b|\(c\)|©)", re.I)


def run(*args):
    return subprocess.run(args, check=True, capture_output=True, text=True).stdout


def shipped_crates():
    """(name, version) of every crate in a shipped build, with its license expression."""
    crates = {}
    for target in TARGETS:
        out = run("cargo", "tree", "-e", "normal,no-proc-macro", "--target", target, "--prefix", "none", "-f", "{p}|{l}")
        for line in out.splitlines():
            line = line.replace(" (*)", "").strip()
            if not line or "|" not in line:
                continue
            p, lic = line.split("|", 1)
            parts = p.split()
            name, version = parts[0], parts[1].lstrip("v")
            crates[(name, version)] = lic.strip()
    return crates


def choose(expr):
    """The licenses to honour for an SPDX expression, or [] when one needs no notice."""
    expr = expr.replace("/", " OR ")
    needed = []
    for term in re.split(r"\s+AND\s+", expr):
        options = [o.strip(" ()") for o in re.split(r"\s+OR\s+", term.strip())]
        # "Apache-2.0 WITH LLVM-exception" stays one option.
        if any(o in FREE for o in options):
            continue
        known = [o for o in options if o in PREFER]
        if not known:
            raise SystemExit(f"unknown license in {expr!r}: add it to PREFER or FREE")
        needed.append(min(known, key=PREFER.index))
    return needed


def license_files(directory):
    out = []
    try:
        names = sorted(os.listdir(directory))
    except OSError:
        return out
    for n in names:
        low = n.lower()
        if low.startswith(("license", "licence", "copying", "unlicense")) and os.path.isfile(os.path.join(directory, n)):
            out.append(os.path.join(directory, n))
    return out


def classify(text):
    low = " ".join(text.lower().split())
    for lic, sign in SIGNS:
        if sign in low:
            return lic
    return None


def split_notice(text):
    """The copyright lines, and the license text without them."""
    notices, body = [], []
    for line in text.splitlines():
        if NOTICE_LINE.match(line) and not re.search(r"[\[{<](yyyy|year)", line, re.I):
            notices.append(line.strip())
        else:
            body.append(line.rstrip())
    return notices, "\n".join(body).strip("\n")


def norm(body):
    low = " ".join(body.lower().split())
    return re.sub(r"^(the )?mit license( \(mit\))?\s*", "", low)


def main():
    check = "--check" in sys.argv
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    os.chdir(root)
    meta = json.loads(run("cargo", "metadata", "--format-version", "1", "--locked"))
    packages = {(p["name"], p["version"]): p for p in meta["packages"]}
    own = {p["name"] for p in meta["packages"] if p["id"] in meta["workspace_members"]}

    canonical = {}  # license id -> a body to fall back on
    groups = {}  # (license, body hash) -> group
    for (name, version), expr in sorted(shipped_crates().items()):
        if name in own:
            continue
        pkg = packages[(name, version)]
        directory = os.path.dirname(pkg["manifest_path"])
        files = [(f, open(f, encoding="utf-8", errors="replace").read()) for f in license_files(directory)]
        for lic in choose(expr):
            text = next((t for f, t in files if classify(t) == lic), None)
            notices, body = split_notice(text) if text else ([], "")
            if body:
                canonical.setdefault(lic, body)
            notice_file = os.path.join(directory, "NOTICE")
            extra = open(notice_file, encoding="utf-8", errors="replace").read().strip() if lic == "Apache-2.0" and os.path.isfile(notice_file) else ""
            if not notices:
                authors = ", ".join(a.split("<")[0].strip() for a in pkg.get("authors") or []) or f"the {name} authors"
                notices = [f"Copyright (c) {authors}"]
            entry = {"name": name, "version": version, "notice": "\n".join(notices + ([extra] if extra else [])), "url": pkg.get("repository") or ""}
            key = (lic, hashlib.sha1(norm(body).encode()).hexdigest() if body else None)
            groups.setdefault(key, {"license": lic, "body": body, "crates": []})["crates"].append(entry)

    # Crates without a file of their own share the license's standard text.
    merged = {}
    for (lic, h), g in groups.items():
        if not g["body"]:
            g["body"] = canonical.get(lic) or sys.exit(f"no text for {lic}: {[c['name'] for c in g['crates']]}")
            h = hashlib.sha1(norm(g["body"]).encode()).hexdigest()
        m = merged.setdefault((lic, h), {"license": lic, "body": g["body"], "crates": []})
        m["crates"].extend(g["crates"])

    # The Inter typeface Rune embeds for text.
    rune = next(p for p in meta["packages"] if p["name"] == "rune")
    inter = open(os.path.join(os.path.dirname(rune["manifest_path"]), "assets", "Inter-LICENSE.txt"), encoding="utf-8").read()
    inter_notice, inter_body = split_notice(inter)
    merged[("OFL-1.1", "inter")] = {
        "license": "OFL-1.1",
        "body": inter_body,
        "crates": [{"name": "Inter (typeface)", "version": "", "notice": "\n".join(inter_notice), "url": "https://github.com/rsms/inter"}],
    }

    out = []
    for g in sorted(merged.values(), key=lambda g: (PREFER.index(g["license"]) if g["license"] in PREFER else 99, -len(g["crates"]))):
        g["crates"].sort(key=lambda c: (c["name"].lower(), c["version"]))
        out.append({"license": g["license"], "title": NAMES[g["license"]], "body": g["body"], "crates": g["crates"]})

    as_json = json.dumps(out, indent=1, ensure_ascii=False) + "\n"
    lines = [
        "Tonearm includes the following open-source software, under the licenses that follow.",
        "Each section lists the components under one license text, with their copyright notices.",
        "",
    ]
    for g in out:
        lines += ["=" * 78, g["title"], "=" * 78, ""]
        for c in g["crates"]:
            lines.append(f"{c['name']} {c['version']}".strip() + (f" ({c['url']})" if c["url"] else ""))
            lines += ["    " + n for n in c["notice"].splitlines()]
        lines += ["", g["body"], ""]
    as_text = "\n".join(lines).rstrip() + "\n"

    targets = {"src/licenses.json": as_json, "packaging/THIRD-PARTY-LICENSES.txt": as_text}
    stale = [p for p, content in targets.items() if not os.path.exists(p) or open(p, encoding="utf-8").read() != content]
    if check:
        if stale:
            sys.exit(f"out of date: {', '.join(stale)}; run python3 packaging/licenses.py")
        return
    for p in stale:
        with open(p, "w", encoding="utf-8") as f:
            f.write(targets[p])
    n = sum(len(g["crates"]) for g in out)
    print(f"{n} components under {len(out)} license texts" + (f"; wrote {', '.join(stale)}" if stale else "; up to date"))


if __name__ == "__main__":
    main()
