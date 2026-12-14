"""Run just the Rust scenarios named in scripts/playback-regressions.md."""

from pathlib import Path
import re
import subprocess
import sys


ROOT = Path(__file__).resolve().parents[1]
CATALOG = Path(__file__).with_name("playback-regressions.md")


AUDITED_FIXES = set("""
e1e52658 f1581a6a 48775d4f 8a591465 f0148258 bc881309
aadfe4c4 49a63165 823cab94 dc747c78 e1cdd9ee 7b867d82
205f27cd 58b30eb6 f5445d77 fc96ef23 3719222e 37f2d637
4401acf1 4980a0a5 244b8607 131c1788 12a1ed78 1d165d19
c948b6f1 60a0b42f e2b84632 61aa7613 f3f92cff 58aa34f9
d883756d cbfd8710 09db2e29 bb720664
""".split())


def scenarios():
    names = set()
    rules = set()
    fixes = set()
    for line in CATALOG.read_text(encoding="utf-8").splitlines():
        cells = [cell.strip() for cell in line.strip().strip("|").split("|")]
        key = cells[0]
        if re.fullmatch(r"PB-\d{2}", key):
            seen, width = rules, 3
        elif re.fullmatch(r"[0-9a-f]{8}", key):
            seen, width = fixes, 4
        else:
            continue
        if key in seen or len(cells) != width:
            sys.exit(f"Duplicate or malformed playback row {key}")
        seen.add(key)
        checks = cells[-1]
        if (key == "PB-12" and checks == "Native daemon smoke") or (
            key in fixes and checks == "-"
        ):
            continue
        for name in checks.split("<br>"):
            test = name.strip()
            if not re.fullmatch(r"`\w+(?:::\w+)+`", test):
                sys.exit(f"Invalid regression test in {line}")
            names.add(test.strip("`"))
    for seen, expected in [(rules, {f"PB-{i:02}" for i in range(1, 16)}), (fixes, AUDITED_FIXES)]:
        if seen != expected:
            sys.exit(f"Missing {sorted(expected - seen)}, unexpected {sorted(seen - expected)}")
    return names


def main():
    names = scenarios()
    subprocess.run(["bash", "scripts/check-app-boundaries.sh"], cwd=ROOT, check=True)
    result = subprocess.run(
        [
            "cargo", "test", "--locked", "--workspace", "--lib", "--",
            "--exact", "--format=pretty", *sorted(names),
        ],
        cwd=ROOT,
        text=True,
        stdout=subprocess.PIPE,
    )
    print(result.stdout, end="")
    if result.returncode:
        sys.exit(result.returncode)
    passed = set(re.findall(r"^test (\S+) \.\.\. ok$", result.stdout, re.MULTILINE))
    missing = sorted(names - passed)
    if missing:
        sys.exit("Missing or skipped regression tests\n" + "\n".join(missing))
    print(f"{len(names)} playback regression tests passed")
    print("PB-12 runs separately via scripts/unix-daemon-smoke.sh or scripts/windows-daemon-smoke.ps1")


if __name__ == "__main__":
    main()
