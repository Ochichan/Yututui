#!/usr/bin/env python3
"""Fail when a StatusSnapshot literal omits a field.

Adding a field to StatusSnapshot is a compile error (E0063) only in the crate
graphs that typecheck the literal. The default PR gate does not build
`--features desktop`, and the macOS and Windows tray files are cfg-split from
each other, so the same missing field has shipped twice and broken the native
release build:

- 2f8a1aef added `sleep_remaining_secs`; e332633e filled the tray literals
- 31d1bb90 / 9749a202 added `ab_loop`; 3719222e filled the same literals

This check reads every Rust source, cfg guards included. A literal must name
every field. `..Default::default()` / `..StatusSnapshot::default()` is rejected:
Default stays compilable when a field is added and silently fills it. Copying
another fully-spelled snapshot (`..base`) is allowed, because the base literal
is still checked and rustc rejects a new field there.
"""

from __future__ import annotations

import argparse
import sys
from pathlib import Path

TYPE_NAME = "StatusSnapshot"
STRUCT_REL = Path("src/remote/proto/mod.rs")


class Scan:
    def __init__(self, text: str) -> None:
        self.text = text
        self.n = len(text)
        self.i = 0
        self.line = 1

    def peek(self, k: int = 0) -> str:
        j = self.i + k
        return self.text[j] if j < self.n else ""

    def bump(self) -> str:
        ch = self.peek()
        if ch == "\n":
            self.line += 1
        self.i += 1
        return ch

    def skip_trivia(self) -> None:
        while self.i < self.n:
            ch = self.peek()
            nxt = self.peek(1)
            if ch == "/" and nxt == "/":
                while self.i < self.n and self.peek() != "\n":
                    self.bump()
                continue
            if ch == "/" and nxt == "*":
                self.bump()
                self.bump()
                while self.i < self.n and not (self.peek() == "*" and self.peek(1) == "/"):
                    self.bump()
                if self.i < self.n:
                    self.bump()
                    self.bump()
                continue
            if ch in " \t\r\n":
                self.bump()
                continue
            break

    def consume_quoted(self) -> bool:
        """Skip a string, char, raw string, or lifetime. Lifetimes (`'static`) are not strings."""
        if self._at_raw_string():
            self._skip_raw_string()
            return True
        ch = self.peek()
        if ch == '"':
            self._skip_delimited('"')
            return True
        if ch == "'":
            self._skip_char_or_lifetime()
            return True
        return False

    def _at_raw_string(self) -> bool:
        if self.i > 0 and _is_ident_char(self.text[self.i - 1]):
            return False
        j = self.i
        if self.text[j : j + 1] in {"b", "c"}:
            j += 1
        if self.text[j : j + 1] != "r":
            return False
        nxt = self.text[j + 1 : j + 2]
        return nxt in {'"', "#"}

    def _skip_raw_string(self) -> None:
        if self.peek() in {"b", "c"}:
            self.bump()
        self.bump()  # r
        hashes = 0
        while self.peek() == "#":
            hashes += 1
            self.bump()
        if self.peek() != '"':
            return
        self.bump()
        end = '"' + ("#" * hashes)
        while self.i < self.n:
            if self.text.startswith(end, self.i):
                for _ in end:
                    self.bump()
                return
            self.bump()

    def _skip_delimited(self, quote: str) -> None:
        self.bump()
        while self.i < self.n:
            ch = self.bump()
            if ch == "\\":
                if self.peek() == "u" and self.peek(1) == "{":
                    self.bump()
                    self.bump()
                    while self.peek() and self.peek() != "}":
                        self.bump()
                    if self.peek() == "}":
                        self.bump()
                elif self.i < self.n:
                    self.bump()
                continue
            if ch == quote:
                return

    def _skip_char_or_lifetime(self) -> None:
        self.bump()  # opening '
        if self.peek() == "\\":
            self.bump()
            if self.peek() == "u" and self.peek(1) == "{":
                self.bump()
                self.bump()
                while self.peek() and self.peek() != "}":
                    self.bump()
                if self.peek() == "}":
                    self.bump()
            elif self.peek():
                self.bump()
            if self.peek() == "'":
                self.bump()
            return
        if self.peek().isalpha() or self.peek() == "_":
            start = self.i
            while self.i < self.n and _is_ident_char(self.peek()):
                self.bump()
            # 'a' is a char; 'static and 'a are lifetimes.
            if self.i == start + 1 and self.peek() == "'":
                self.bump()
            return
        if self.peek():
            self.bump()
        if self.peek() == "'":
            self.bump()


def _is_ident_char(ch: str) -> bool:
    return ch.isalnum() or ch == "_"


def _prev_token_is(text: str, end: int, words: tuple[str, ...]) -> bool:
    j = end
    while j > 0 and text[j - 1] in " \t\r\n":
        j -= 1
    for word in words:
        start = j - len(word)
        if start < 0 or text[start:j] != word:
            continue
        before = text[start - 1] if start > 0 else ""
        if before == "" or not _is_ident_char(before):
            return True
    if j > 0 and text[j - 1] == ">":
        return True
    return False


def struct_fields(text: str) -> list[str]:
    marker = f"struct {TYPE_NAME}"
    start = 0
    while True:
        at = text.find(marker, start)
        if at < 0:
            raise SystemExit(
                f"error: `{marker}` not found; the snapshot literal check has nothing to enforce"
            )
        if at == 0 or not _is_ident_char(text[at - 1]):
            break
        start = at + len(marker)
    scan = Scan(text)
    scan.i = at + len(marker)
    scan.line = text.count("\n", 0, scan.i) + 1
    scan.skip_trivia()
    if scan.peek() != "{":
        raise SystemExit(f"error: `{marker}` is not followed by a field block")
    scan.bump()
    body_start = scan.i
    depth = 1
    while scan.i < scan.n and depth:
        scan.skip_trivia()
        if scan.i >= scan.n:
            break
        if scan.consume_quoted():
            continue
        ch = scan.peek()
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
        scan.bump()
    body = text[body_start : scan.i - 1]
    fields: list[str] = []
    for raw in body.splitlines():
        line = raw.split("//", 1)[0].strip()
        if not line or line.startswith("#") or line.startswith("//"):
            continue
        if line.startswith("pub"):
            rest = line[3:].lstrip()
            if rest.startswith("("):
                close = rest.find(")")
                rest = rest[close + 1 :].lstrip() if close >= 0 else ""
            line = rest
        name, sep, _after = line.partition(":")
        name = name.strip()
        if sep and name.isidentifier() and not name.startswith("_"):
            fields.append(name)
    if not fields:
        raise SystemExit(f"error: `{marker}` has no fields; the check would pass vacuously")
    return fields


def literal_sites(text: str) -> list[tuple[int, int, set[str], str | None]]:
    """Return (line, abs_index, named fields, `..` expression) for each value literal."""
    scan = Scan(text)
    sites: list[tuple[int, int, set[str], str | None]] = []
    while scan.i < scan.n:
        scan.skip_trivia()
        if scan.i >= scan.n:
            break
        if scan.consume_quoted():
            continue
        ch = scan.peek()
        if not (ch.isalpha() or ch == "_"):
            scan.bump()
            continue
        begin = scan.i
        while scan.i < scan.n and _is_ident_char(scan.peek()):
            scan.bump()
        ident = text[begin : scan.i]
        if ident != TYPE_NAME:
            continue
        if _prev_token_is(text, begin, ("struct", "impl", "trait", "enum")):
            continue
        name_line = scan.line
        scan.skip_trivia()
        if scan.peek() != "{":
            continue
        scan.bump()
        fields, rest = _literal_body(scan)
        sites.append((name_line, begin, fields, rest))
    return sites


def _literal_body(scan: Scan) -> tuple[set[str], str | None]:
    fields: set[str] = set()
    rest: str | None = None
    depth = 1
    prev_significant = "{"
    while scan.i < scan.n and depth:
        scan.skip_trivia()
        if scan.i >= scan.n:
            break
        if scan.consume_quoted():
            prev_significant = "str"
            continue
        ch = scan.peek()
        if ch == "{" or ch == "(" or ch == "[":
            depth += 1
            scan.bump()
            prev_significant = ch
            continue
        if ch == "}" or ch == ")" or ch == "]":
            if depth == 1 and ch == "}":
                return fields, rest
            depth -= 1
            scan.bump()
            prev_significant = ch
            continue
        if ch == "." and scan.peek(1) == "." and depth == 1:
            scan.bump()
            scan.bump()
            if prev_significant in {",", "{"}:
                rest = _rest_expr(scan)
            prev_significant = ".."
            continue
        if depth == 1 and (ch.isalpha() or ch == "_"):
            begin = scan.i
            while scan.i < scan.n and _is_ident_char(scan.peek()):
                scan.bump()
            ident = scan.text[begin : scan.i]
            scan.skip_trivia()
            if scan.peek() == ":" and scan.peek(1) != ":":
                fields.add(ident)
                prev_significant = ":"
                continue
            if scan.peek() in {",", "}"}:
                fields.add(ident)
                prev_significant = ident
                continue
            prev_significant = ident
            continue
        scan.bump()
        if ch not in " \t\r\n":
            prev_significant = ch
    return fields, rest


def _rest_expr(scan: Scan) -> str:
    """Text of a functional-update base, stopping before the literal's comma or `}`."""
    start = scan.i
    paren = 0
    while scan.i < scan.n:
        scan.skip_trivia()
        if scan.i >= scan.n:
            break
        if scan.consume_quoted():
            continue
        ch = scan.peek()
        if ch == "(":
            paren += 1
            scan.bump()
            continue
        if ch == ")" and paren:
            paren -= 1
            scan.bump()
            continue
        if paren == 0 and ch in {",", "}"}:
            break
        scan.bump()
    return "".join(scan.text[start : scan.i].split())


def _rest_hides_new_fields(rest: str) -> bool:
    return rest.endswith("::default()")


def check_root(root: Path) -> list[str]:
    struct_file = root / STRUCT_REL
    if not struct_file.is_file():
        return [f"error: {struct_file} is missing; cannot read {TYPE_NAME} fields"]
    fields = struct_fields(struct_file.read_text(encoding="utf-8"))
    required = set(fields)
    errors: list[str] = []
    sources = sorted((root / "src").rglob("*.rs"))
    tests = root / "tests"
    if tests.is_dir():
        sources.extend(sorted(tests.rglob("*.rs")))
    examples = root / "examples"
    if examples.is_dir():
        sources.extend(sorted(examples.rglob("*.rs")))
    seen_literal = False
    for path in sources:
        text = path.read_text(encoding="utf-8")
        rel = path.relative_to(root).as_posix()
        for line, _index, named, rest in literal_sites(text):
            seen_literal = True
            where = f"{rel}:{line}"
            if rest is not None and _rest_hides_new_fields(rest):
                errors.append(
                    f"error: {where}: {TYPE_NAME} literal uses `..{rest}`. "
                    "Name every field instead. `Default` stays compilable when a "
                    "field is added and fills the new one with the default, and "
                    "several of these literals live behind `--features desktop` or "
                    "a macOS/Windows cfg, so the default PR gate never typechecks "
                    "them. Copying another fully-spelled snapshot (`..base`) is fine."
                )
                continue
            if rest is not None:
                continue
            missing = [name for name in fields if name not in named]
            if missing:
                joined = ", ".join(f"`{name}`" for name in missing)
                errors.append(
                    f"error: {where}: {TYPE_NAME} literal is missing {joined}. "
                    "Add the field. The desktop feature is not typechecked on the "
                    "default PR gate, and the macOS and Windows tray files are not "
                    "typechecked together, so rustc's E0063 shows up in the native "
                    "release build instead of review. Do not paper over it with "
                    "`..Default::default()`."
                )
    if not seen_literal:
        errors.append(
            f"error: no {TYPE_NAME} literals found under {root}; the check would pass vacuously"
        )
    if not errors:
        return []
    return errors


SELF_TEST_BAD = """
pub struct StatusSnapshot {
    pub title: Option<String>,
    pub ab_loop: Option<AbLoopModel>,
}

fn projection() -> StatusSnapshot {
    // Reduced from 9749a202 src/desktop/app.rs status_projection, which
    // gained `ab_loop` on the struct and left this literal unchanged.
    StatusSnapshot { title: None }
}
"""

SELF_TEST_REST = """
pub struct StatusSnapshot {
    pub title: Option<String>,
    pub ab_loop: Option<AbLoopModel>,
}

fn projection() -> StatusSnapshot {
    StatusSnapshot { title: None, ..StatusSnapshot::default() }
}
"""

SELF_TEST_OK = """
pub struct StatusSnapshot {
    pub title: Option<String>,
    pub ab_loop: Option<AbLoopModel>,
}

fn projection(title: Option<String>, ab_loop: Option<AbLoopModel>) -> StatusSnapshot {
    StatusSnapshot { title, ab_loop }
}
"""


def self_test() -> int:
    bad_fields = struct_fields(SELF_TEST_BAD)
    if bad_fields != ["title", "ab_loop"]:
        print(f"error: self-test parsed fields {bad_fields}", file=sys.stderr)
        return 1
    bad_sites = literal_sites(SELF_TEST_BAD)
    if len(bad_sites) != 1 or "ab_loop" in bad_sites[0][2] or bad_sites[0][3] is not None:
        print(f"error: self-test missed the omitted field: {bad_sites}", file=sys.stderr)
        return 1
    rest_sites = literal_sites(SELF_TEST_REST)
    if len(rest_sites) != 1 or not _rest_hides_new_fields(rest_sites[0][3] or ""):
        print(f"error: self-test missed `..default()`: {rest_sites}", file=sys.stderr)
        return 1
    copied = literal_sites(
        "pub struct StatusSnapshot { pub title: Option<String>, }\n"
        "fn f(base: StatusSnapshot) -> StatusSnapshot {\n"
        "    StatusSnapshot { title: None, ..base }\n"
        "}\n"
    )
    if len(copied) != 1 or copied[0][3] != "base":
        print(f"error: self-test rejected copying a full snapshot: {copied}", file=sys.stderr)
        return 1
    ok_sites = literal_sites(SELF_TEST_OK)
    if len(ok_sites) != 1 or ok_sites[0][2] != {"title", "ab_loop"} or ok_sites[0][3] is not None:
        print(f"error: self-test rejected a complete shorthand literal: {ok_sites}", file=sys.stderr)
        return 1
    # The function-return brace and the impl/struct braces are not literals.
    lifetime = literal_sites(
        "fn label() -> &'static str { \"play\" }\n"
        "fn projection() -> StatusSnapshot {\n"
        "    StatusSnapshot { title: None }\n"
        "}\n"
        "pub struct StatusSnapshot { pub title: Option<String>, pub ab_loop: Option<()> }\n"
    )
    # Struct is after the literal in this snippet; literal_sites does not need fields.
    found = [site for site in lifetime if "title" in site[2] and "ab_loop" not in site[2]]
    if len(found) != 1:
        print(f"error: a lifetime quote swallowed the literal: {lifetime}", file=sys.stderr)
        return 1
    decoys = literal_sites(
        "impl StatusSnapshot {\n    fn f() -> StatusSnapshot {\n        let _ = 1;\n    }\n}\n"
    )
    if decoys:
        print(f"error: self-test treated a function body as a literal: {decoys}", file=sys.stderr)
        return 1
    print("snapshot literal self-test ok")
    return 0


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--root",
        type=Path,
        default=Path(__file__).resolve().parent.parent,
        help="crate root whose src/ holds StatusSnapshot (default: this repo)",
    )
    parser.add_argument(
        "--self-test",
        action="store_true",
        help="check the parser against a reduction of the 9749a202 omission",
    )
    args = parser.parse_args(argv)
    if args.self_test:
        return self_test()
    errors = check_root(args.root)
    if errors:
        print("\n".join(errors), file=sys.stderr)
        return 1
    print("snapshot literals ok")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
