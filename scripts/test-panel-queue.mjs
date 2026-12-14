// Run with node --test scripts/test-panel-queue.mjs. The Rust panel embeds this
// script into a WebView. Exercise its row renderer without starting a native host.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";

const source = readFileSync(new URL("../src/desktop/panel_assets/ipc-state.js", import.meta.url), "utf8");

function section(first, next) {
  const start = source.indexOf("function " + first + "(");
  const end = source.indexOf("function " + next + "(", start);
  assert.ok(start >= 0 && end > start, "missing panel functions " + first + " through " + next);
  return source.slice(start, end);
}

function fixture() {
  const writes = [];
  const current = new Set();
  const context = {
    els: {
      queueSummary: {},
      queueList: {
        set innerHTML(value) {
          writes.push(value);
          current.clear();
          const highlighted = /class="queue-item current"[^>]*>\s*<button [^>]*id="(queue-play-\d+)"/g;
          for (const row of value.matchAll(highlighted)) {
            current.add(row[1]);
          }
        },
      },
    },
    document: {
      getElementById(id) {
        return {
          closest() {
            const classList = {
              toggle(name, on) {
                assert.equal(name, "current");
                if (on) current.add(id);
                else current.delete(id);
              },
            };
            return { classList };
          },
          querySelector() { return {}; },
          setAttribute() {},
          removeAttribute() {},
        };
      },
    },
    copy: { play: "Play", remove: "Remove" },
    locale: "en",
    lastQueueState: null,
    iconMarkup: () => "",
    clearRemoveConfirmation() {},
    rebindQueuePendingControls() {},
  };
  const render = runInNewContext(
    section("escapeHtml", "fmtTime") + section("setQueueRowCurrent", "renderRecovery") + "\nrenderQueue",
    context,
  );
  const rows = [
    { index: 0, title: "One", artist: "Artist", duration: "3:10", current: true },
    { index: 1, title: "Two", artist: "Artist", duration: "4:20", current: false },
  ];
  function update(queue) {
    render({ queue, queueRev: 12, queueLabel: "Queue", canManageQueue: true });
  }
  update(rows);
  return { update, rows, writes, current };
}

for (const [field, value] of [["title", "노래"], ["artist", "歌手"], ["duration", "5:01"]]) {
  test("same revision refreshes a changed " + field, () => {
    const { update, rows, writes } = fixture();
    update([rows[0], { ...rows[1], [field]: value }]);
    assert.equal(writes.length, 2);
    assert.ok(writes[1].includes(value));
  });
}

test("unchanged rows and cursor movement preserve the list", () => {
  const { update, rows, writes, current } = fixture();
  assert.deepEqual([...current], ["queue-play-0"]);
  update(rows.map(item => ({ ...item })));
  assert.deepEqual([...current], ["queue-play-0"]);
  update(rows.map(item => ({ ...item, current: !item.current })));
  assert.equal(writes.length, 1);
  assert.deepEqual([...current], ["queue-play-1"]);
});
