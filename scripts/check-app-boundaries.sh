#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

fail() {
  echo "error: $*" >&2
  exit 1
}

# Prints seed_* calls that sit outside a #[cfg(test)] item. Brace counting is approximate
# (it ignores braces inside string literals), which only matters for code on the same line.
seed_outside_tests() {
  awk '
    FNR == 1 { depth = 0; parens = 0; pending = 0; in_test = 0 }
    /^[[:space:]]*#\[cfg\(test\)\]/ { pending = 1 }
    {
      line = $0
      opens = gsub(/\{/, "{", line)
      closes = gsub(/\}/, "}", line)
      parens += gsub(/\(/, "(", line) - gsub(/\)/, ")", line)
      # A cfg(test) field, variant, or `use` ends at a top-level `,` or `;`; a multi-line fn
      # signature keeps its commas inside parentheses.
      if (pending && opens > 0 && !in_test) { in_test = 1; test_depth = depth; pending = 0 }
      else if (pending && opens == 0 && parens == 0 && $0 ~ /[;,][[:space:]]*$/ && $0 !~ /#\[/) { pending = 0 }
      if (!in_test && $0 ~ /seed_(time_pos|time_pos_at|position_epoch)\(/ && $0 !~ /fn seed_/) {
        print FILENAME ":" FNR ":" $0
      }
      depth += opens - closes
      if (in_test && depth <= test_depth) { in_test = 0 }
    }' "$@"
}
if [ "${1:-}" = "--self-test" ]; then
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT
  mkdir -p "$tmp/src/app"
  cat > "$tmp/src/app/bad.rs" <<'BAD'
fn bad(app: &mut App) {
    app.playback.position_epoch = app.playback.position_epoch.wrapping_add(1);
}
BAD
  grep -nE 'position_epoch[[:space:]]*=|position_epoch\.wrapping_add\(1\)' "$tmp/src/app/bad.rs" >/dev/null \
    || fail "self-test failed to detect planted position_epoch write"
  cat > "$tmp/src/app/seed.rs" <<'BAD'
struct Engine {
    #[cfg(test)]
    fixture_only: bool,
}
impl App {
    fn prod(&mut self) {
        self.playback.seed_time_pos(Some(1.0));
    }
}
#[cfg(test)]
mod tests {
    fn fixture(app: &mut App) {
        app.playback.seed_time_pos(Some(2.0));
    }
}
BAD
  seed_hits=$(seed_outside_tests "$tmp/src/app/seed.rs")
  [ "$(printf '%s\n' "$seed_hits" | grep -c 'seed_time_pos(Some(1.0))')" -eq 1 ] \
    || fail "self-test failed to detect a production seed_* call after a #[cfg(test)] field"
  if printf '%s\n' "$seed_hits" | grep -q 'Some(2.0)'; then
    fail "self-test flagged a seed_* call inside a #[cfg(test)] module"
  fi
  echo "app boundary self-test ok"
  exit 0
fi

# INVARIANT(PLAY-EPOCH-001): position discontinuities must go through PositionClock.
# The exact media helper below only copies a core-authored epoch into retained
# backend state; it never creates a discontinuity or increments the token.
grep -qE 'fn copy_delivery_clock_from_core\(&mut self, core_position_epoch: u64\)' \
  src/media/mod.rs \
  || fail "media delivery epoch-copy helper is missing"
[ "$(grep -cE '^[[:space:]]*self\.position_epoch = core_position_epoch;$' src/media/mod.rs)" -eq 1 ] \
  || fail "media delivery epoch copy must have exactly one reviewed assignment"
position_hits=$(grep -RInE 'position_epoch[[:space:]]*=|position_epoch\.wrapping_add\(1\)' src/app src/daemon src/media \
  | grep -Ev 'src/daemon/parity_tests/harness.rs:[0-9]+:.*position_epoch = 0' \
  | grep -Ev 'src/media/mod.rs:[0-9]+:[[:space:]]*self\.position_epoch = core_position_epoch;$' \
  | grep -Ev 'src/media/mod.rs:[0-9]+:.*position_epoch \+=' \
  || true)
if [ -n "$position_hits" ]; then
  printf '%s\n' "$position_hits" >&2
  fail "direct position_epoch writes are not allowed; move the playhead through PositionClock methods (test fixtures: seed_*)"
fi

# The owners' epoch lives in yututui_core::clock::PositionClock, whose only increment is its
# private bump(). Raw clock writes (`set_raw`) are reachable only through the owners' `seed_*`
# fixture wrappers, and those may be called only from test-scoped code or the perf examples.
[ "$(grep -cE 'self\.epoch = self\.epoch\.wrapping_add\(1\);' crates/yututui-core/src/clock.rs)" -eq 1 ] \
  || fail "PositionClock must keep exactly one epoch increment"
raw_hits=$(grep -RInE 'set_raw\(' src crates/yututui-core/src \
  | grep -Ev '^crates/yututui-core/src/clock.rs:' \
  | grep -Ev '^src/app/state.rs:' \
  | grep -Ev '^src/daemon/engine.rs:' \
  || true)
if [ -n "$raw_hits" ]; then
  printf '%s\n' "$raw_hits" >&2
  fail "PositionClock::set_raw is only for the owners' seed_* fixture wrappers"
fi
# Exactly one set_raw per seed_* wrapper: App seeds time_pos and time_pos_at, daemon the same.
[ "$(grep -cE 'set_raw\(' src/app/state.rs)" -eq 2 ] \
  || fail "src/app/state.rs may call set_raw only from its two seed_* wrappers"
[ "$(grep -cE 'set_raw\(' src/daemon/engine.rs)" -eq 2 ] \
  || fail "src/daemon/engine.rs may call set_raw only from its two seed_* wrappers"
seed_files=$(grep -RlE 'seed_(time_pos|time_pos_at|position_epoch)\(' src \
  | grep -Ev '(/tests/|/tests\.rs$|_tests\.rs$|/parity_tests)' || true)
if [ -n "$seed_files" ]; then
  # shellcheck disable=SC2086
  seed_hits=$(seed_outside_tests $seed_files)
  if [ -n "$seed_hits" ]; then
    printf '%s\n' "$seed_hits" >&2
    fail "seed_* position fixtures are test-only; production code moves the playhead through PositionClock methods"
  fi
fi

# INVARIANT(ART-MASK-001): overlay mask bit definitions stay centralized. The mask is u32 and
# currently reaches bit 16; match every literal bit claim so a type suffix or future higher bit
# cannot bypass the ratchet.
mask_hits=$(grep -RInE '1(u16|u32|usize)?[[:space:]]*<<[[:space:]]*[0-9]+' src/app \
  | grep -E 'overlay|popup|art_mask|art_overlay_mask' \
  | grep -Ev 'src/app/artwork.rs' \
  | grep -Ev 'src/app/tests.rs' \
  || true)
if [ -n "$mask_hits" ]; then
  printf '%s\n' "$mask_hits" >&2
  fail "art overlay mask bit constants must stay centralized in src/app/artwork.rs"
fi

echo "app boundaries ok"
