#!/usr/bin/env python3
"""hal-watch: detect new Embassy/esp-rs HAL releases and trial them safely.

Used by the per-family HAL skills (fls-stm32, fls-rp2350, fls-esp32s3) and the
fls-hal-check command. Stdlib only (Python 3.11+).

    python3 tools/hal-watch/hal_watch.py check <family|all>
    python3 tools/hal-watch/hal_watch.py trial <family> [--keep] [--check-only] [--force]

Three version numbers per crate:
  pinned   - what the project's Cargo.lock resolves today
  verified - what the skill's references/ were written and checked against
             (tools/hal-watch/baseline.toml)
  latest   - newest stable release on crates.io

check exit codes:
  0   nothing newer than `verified` was released
  10  at least one watched crate has a release newer than `verified`
  3   crates.io unreachable (offline); nothing could be compared
  2   usage / configuration error

trial never touches the real workspace: it copies it to a temp dir, runs the
board build unmodified (control) and again with the family's crates bumped to
`latest`, plus `cargo test -p fls-actors`, and caches the result in
target/hal-watch/ keyed on (latest versions, manifest hash).
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib
import urllib.error
import urllib.request
from datetime import datetime, timezone
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
BASELINE = HERE / "baseline.toml"
CACHE_DIR = ROOT / "target" / "hal-watch"
UA = "fls-starter-hal-watch (https://github.com/embassy-rs/embassy; contact: local developer)"

EXIT_OK, EXIT_USAGE, EXIT_OFFLINE, EXIT_NEW = 0, 2, 3, 10


# ─── helpers ────────────────────────────────────────────────────────────────

def vparse(v: str) -> tuple:
    core = v.split("+")[0].split("-")[0]
    return tuple(int(x) if x.isdigit() else 0 for x in core.split("."))


def load_baseline() -> dict:
    try:
        with open(BASELINE, "rb") as f:
            return tomllib.load(f)
    except FileNotFoundError:
        sys.exit(f"hal-watch: missing {BASELINE}")


def families(cfg: dict) -> list[str]:
    return [k for k, v in cfg.items() if isinstance(v, dict) and "crates" in v]


def lock_versions(root: Path = ROOT) -> dict[str, list[str]]:
    out: dict[str, list[str]] = {}
    lock = root / "Cargo.lock"
    if not lock.exists():
        return out
    with open(lock, "rb") as f:
        data = tomllib.load(f)
    for pkg in data.get("package", []):
        out.setdefault(pkg["name"], []).append(pkg["version"])
    return out


def crates_io_latest(name: str) -> str | None:
    req = urllib.request.Request(
        f"https://crates.io/api/v1/crates/{name}", headers={"User-Agent": UA}
    )
    try:
        with urllib.request.urlopen(req, timeout=10) as r:
            d = json.load(r)["crate"]
        return d.get("max_stable_version") or d.get("newest_version")
    except (urllib.error.URLError, TimeoutError, KeyError, ValueError, OSError):
        return None


def manifest_hash(root: Path, board_file: str | None) -> str:
    h = hashlib.sha256()
    files = sorted(root.glob("*/Cargo.toml")) + [root / "Cargo.toml", root / "Cargo.lock"]
    files += sorted((root / ".cargo").glob("*.toml"))
    if board_file:
        files.append(root / board_file)
    for p in files:
        if p.exists():
            h.update(str(p.relative_to(root)).encode())
            h.update(p.read_bytes())
    return h.hexdigest()[:16]


def cache_path(family: str) -> Path:
    return CACHE_DIR / f"{family}.json"


def read_cache(family: str) -> dict | None:
    try:
        return json.loads(cache_path(family).read_text())
    except (FileNotFoundError, ValueError):
        return None


# ─── check ──────────────────────────────────────────────────────────────────

def check_family(name: str, fam: dict, locked: dict) -> tuple[int, dict]:
    print(f"\n== {name}: {fam.get('title', '')}")
    print(f"   skill references verified {fam.get('verified_on', '?')}")
    print(f"   {'crate':<24}{'pinned':<16}{'verified':<12}{'latest':<12}status")
    newer, reached, latest_map = [], 0, {}
    for crate, verified in fam["crates"].items():
        latest = crates_io_latest(crate)
        pinned = ",".join(locked.get(crate, [])) or "-"
        if latest:
            reached += 1
            latest_map[crate] = latest
        if latest is None:
            status = "unreachable"
        elif not verified:
            status = "UNVERIFIED (no baseline)"
            newer.append(crate)
        elif vparse(latest) > vparse(verified):
            status = "NEW RELEASE"
            newer.append(crate)
        else:
            status = "ok"
        if pinned != "-" and verified and all(vparse(p)[:2] != vparse(verified)[:2] for p in pinned.split(",")):
            status += "  (project pin differs from skill docs)"
        print(f"   {crate:<24}{pinned:<16}{verified or '-':<12}{latest or '?':<12}{status}")

    if reached == 0:
        print("   crates.io unreachable - could not check for releases (offline?).")
        return EXIT_OFFLINE, latest_map

    feat = fam.get("board_feature")
    if feat and not board_enabled(ROOT, feat):
        print(f"   note: board feature `{feat}` is not enabled in boards/Cargo.toml; trial builds are limited.")

    cached = read_cache(name)
    if cached:
        same = cached.get("latest") == latest_map and cached.get("manifest") == manifest_hash(ROOT, fam.get("board_file"))
        print(f"   last trial ({cached.get('when', '?')}): control={cached.get('control')} "
              f"upgraded={cached.get('upgraded')} actors-tests={cached.get('actors_tests')}"
              f"{'' if same else '  [stale: versions or manifests changed]'}")

    if newer:
        print(f"   -> newer than verified: {', '.join(newer)}")
        print("   Changelogs / migration guides:")
        for url in fam.get("changelogs", []):
            print(f"     {url}")
        print(f"   Next: python3 tools/hal-watch/hal_watch.py trial {name}")
        return EXIT_NEW, latest_map
    return EXIT_OK, latest_map


def cmd_check(args) -> int:
    cfg = load_baseline()
    names = families(cfg) if args.family == "all" else [args.family]
    for n in names:
        if n not in cfg:
            print(f"hal-watch: unknown family `{n}` (known: {', '.join(families(cfg))})")
            return EXIT_USAGE
    locked = lock_versions()
    codes = [check_family(n, cfg[n], locked)[0] for n in names]
    if EXIT_NEW in codes:
        return EXIT_NEW
    if all(c == EXIT_OFFLINE for c in codes):
        return EXIT_OFFLINE
    return EXIT_OK


# ─── trial ──────────────────────────────────────────────────────────────────

def board_enabled(root: Path, feature: str) -> bool:
    p = root / "boards" / "Cargo.toml"
    if not p.exists():
        return False
    with open(p, "rb") as f:
        return feature in tomllib.load(f).get("features", {})


def bump_manifests(root: Path, targets: dict[str, str]) -> list[str]:
    """Rewrite version requirements of watched crates in every Cargo.toml.

    Handles `name = "x"`, `name = { version = "x", ... }` and
    `name.version = "x"` on non-comment lines. Returns a change log.
    """
    changes = []
    for mf in [root / "Cargo.toml", *sorted(root.glob("*/Cargo.toml"))]:
        if not mf.exists():
            continue
        lines = mf.read_text().splitlines(keepends=True)
        for i, line in enumerate(lines):
            if line.lstrip().startswith("#"):
                continue
            for crate, ver in targets.items():
                c = re.escape(crate)
                pats = [
                    (rf'^(\s*{c}\s*=\s*")([^"]+)(")', 2),
                    (rf'^(\s*{c}\s*=\s*\{{[^}}#]*?\bversion\s*=\s*")([^"]+)(")', 2),
                    (rf'^(\s*{c}\.version\s*=\s*")([^"]+)(")', 2),
                ]
                for pat, _ in pats:
                    m = re.match(pat, line)
                    if m and m.group(2) != ver:
                        line = line[: m.start(2)] + ver + line[m.end(2):]
                        changes.append(f"{mf.relative_to(root)}: {crate} {m.group(2)} -> {ver}")
                        break
            lines[i] = line
        mf.write_text("".join(lines))
    return changes


def run(cmd: list[str], cwd: Path, env: dict, log: Path) -> tuple[bool, str]:
    with open(log, "a") as f:
        f.write(f"\n$ {' '.join(cmd)}\n")
        f.flush()
        p = subprocess.run(cmd, cwd=cwd, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        f.write(p.stdout)
    errs = [l for l in p.stdout.splitlines() if l.startswith("error") or l.lstrip().startswith("-->")]
    return p.returncode == 0, "\n".join(errs[:30])


def build_cmd(fam: dict, check_only: bool) -> list[str]:
    cmd = ["cargo"]
    if fam.get("toolchain"):
        cmd.append(f"+{fam['toolchain']}")
    cmd += ["check" if check_only else "build", "--release", "-p", "fls-app",
            "--target", fam["target"], "--no-default-features", "--features", fam["board_feature"]]
    cmd += fam.get("extra_build_args", [])
    return cmd


def cmd_trial(args) -> int:
    cfg = load_baseline()
    if args.family not in families(cfg):
        print(f"hal-watch: unknown family `{args.family}` (known: {', '.join(families(cfg))})")
        return EXIT_USAGE
    fam = cfg[args.family]

    latest = {c: crates_io_latest(c) for c in fam["crates"]}
    if not any(latest.values()):
        print("hal-watch: crates.io unreachable - cannot trial new releases.")
        return EXIT_OFFLINE
    latest = {c: v for c, v in latest.items() if v}
    mhash = manifest_hash(ROOT, fam.get("board_file"))

    cached = read_cache(args.family)
    if cached and not args.force and cached.get("latest") == latest and cached.get("manifest") == mhash \
            and cached.get("check_only") == args.check_only:
        print(f"hal-watch: cached trial for these versions ({cached['when']}); use --force to rerun.")
        print(json.dumps(cached, indent=2))
        return 0 if cached.get("upgraded") == "PASS" else 1

    CACHE_DIR.mkdir(parents=True, exist_ok=True)
    log = CACHE_DIR / f"{args.family}-trial.log"
    log.write_text(f"hal-watch trial {args.family} {datetime.now().isoformat()}\n")
    tmp = Path(tempfile.mkdtemp(prefix=f"hal-watch-{args.family}-"))
    ignore = shutil.ignore_patterns("target", ".git", "*.svg")
    control, upgraded = tmp / "control", tmp / "upgraded"
    shutil.copytree(ROOT, control, ignore=ignore)
    shutil.copytree(ROOT, upgraded, ignore=ignore)

    env = dict(os.environ)
    # Separate target dirs (persist between trials for speed; gitignored).
    result = {"family": args.family, "when": datetime.now(timezone.utc).isoformat(timespec="seconds"),
              "latest": latest, "manifest": mhash, "check_only": args.check_only, "log": str(log)}

    feat = fam.get("board_feature")
    if not feat or not board_enabled(ROOT, feat):
        print(f"hal-watch: board feature `{feat}` not enabled in boards/Cargo.toml - skipping board builds.")
        result["control"] = result["upgraded"] = "SKIPPED (board not enabled)"
    else:
        cmd = build_cmd(fam, args.check_only)
        print(f"hal-watch: control build (current pins): {' '.join(cmd)}")
        env["CARGO_TARGET_DIR"] = str(CACHE_DIR / f"{args.family}-control")
        ok, errs = run(cmd, control, env, log)
        result["control"] = "PASS" if ok else "FAIL"
        result["control_errors"] = errs

        changes = bump_manifests(upgraded, latest)
        result["bumps"] = changes
        print("hal-watch: bumped -> " + ("; ".join(changes) if changes else "(no matching dependency lines)"))
        env["CARGO_TARGET_DIR"] = str(CACHE_DIR / f"{args.family}-upgraded")
        ok, errs = run(cmd, upgraded, env, log)
        result["upgraded"] = "PASS" if ok else "FAIL"
        result["upgraded_errors"] = errs

    env["CARGO_TARGET_DIR"] = str(CACHE_DIR / "host")
    ok, errs = run(["cargo", "test", "-p", "fls-actors"], upgraded, env, log)
    result["actors_tests"] = "PASS" if ok else "FAIL"
    if not ok:
        result["actors_errors"] = errs

    if args.keep:
        result["kept_dir"] = str(upgraded)
        print(f"hal-watch: kept upgraded copy at {upgraded} (iterate on migrations there).")
        shutil.rmtree(control, ignore_errors=True)
    else:
        shutil.rmtree(tmp, ignore_errors=True)

    cache_path(args.family).write_text(json.dumps(result, indent=2))
    print("\n== trial result")
    print(f"   control (current pins): {result['control']}")
    print(f"   upgraded (latest):      {result['upgraded']}")
    print(f"   fls-actors host tests:  {result['actors_tests']}")
    if result.get("control") == "FAIL":
        print("   NOTE: the project already fails to build with its current pins; upgrade errors may be pre-existing.")
    if result.get("upgraded_errors"):
        print("   first upgrade errors:\n" + "\n".join("     " + l for l in result["upgraded_errors"].splitlines()))
    print(f"   full log: {log}")
    print("   Changelogs / migration guides:")
    for url in fam.get("changelogs", []):
        print(f"     {url}")
    return 0 if result["upgraded"] == "PASS" and result["actors_tests"] == "PASS" else 1


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    c = sub.add_parser("check", help="compare pinned/verified/latest versions")
    c.add_argument("family")
    t = sub.add_parser("trial", help="trial-build the latest releases in a temp copy")
    t.add_argument("family")
    t.add_argument("--keep", action="store_true", help="keep the upgraded temp copy")
    t.add_argument("--check-only", action="store_true", help="cargo check instead of build (no link step)")
    t.add_argument("--force", action="store_true", help="ignore cached result")
    args = ap.parse_args()
    return cmd_check(args) if args.cmd == "check" else cmd_trial(args)


if __name__ == "__main__":
    sys.exit(main())
