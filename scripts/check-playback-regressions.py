"""Run just the Rust scenarios named in scripts/playback-regressions.md."""

from pathlib import Path
import re
import subprocess
import sys


ROOT = Path(__file__).resolve().parents[1]
CATALOG = Path(__file__).with_name("playback-regressions.md")


def scenarios():
    names = set()
    rules = set()
    for line in CATALOG.read_text(encoding="utf-8").splitlines():
        if not re.match(r"^\| (PB-\d{2}|[0-9a-f]{8}) \|", line):
            continue
        key = line.split("|")[1].strip()
        checks = line.split("|")[-2].strip()
        if key.startswith("PB-"):
            if key in rules:
                sys.exit(f"Duplicate playback rule {key}")
            rules.add(key)
        if (key == "PB-12" and checks == "Windows smoke") or (
            not key.startswith("PB-") and checks == "-"
        ):
            continue
        for test in checks.split("<br>"):
            if not re.fullmatch(r"`\w+(?:::\w+)+`", test):
                sys.exit(f"Invalid regression test in {line}")
            names.add(test.strip("`"))
    missing = {f"PB-{i:02}" for i in range(1, 16)} - rules
    if missing:
        sys.exit(f"Missing playback rules {sorted(missing)}")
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
    print("PB-12 requires scripts/windows-daemon-smoke.ps1 on Windows")


if __name__ == "__main__":
    main()
