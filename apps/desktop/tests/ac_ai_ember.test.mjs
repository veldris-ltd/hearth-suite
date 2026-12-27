// P13.2 wiring checks (AC-AI-7, AC-AI-12, output contract). The Rust tests
// prove the backend and checks; these keep the TypeScript side and the shared
// catalogues in step with them.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

import { FUNCTION_NAMES } from "../../sheets/src/core.mjs";
import { FILTER_OPS } from "../../records/src/core.mjs";

const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");
const lock = read("../src-tauri/resources/models/models.lock");
const lockValue = (key) => lock.match(new RegExp(`^${key} = "?([^"\\r\\n]+)"?$`, "m"))?.[1];

test("the Rust formula check uses exactly the Sheets function catalogue", () => {
  const rust = read("../../../crates/ember-bridge/src/sheets_functions.txt")
    .split(/\r?\n/) // CRLF in a Windows checkout
    .filter(Boolean);
  assert.deepEqual(rust, FUNCTION_NAMES);
});

test("the Rust filter parser uses exactly the 14 Records operators", () => {
  const src = read("../../../crates/ember-bridge/src/contract.rs");
  const block = src.slice(src.indexOf("FILTER_OPERATORS: [(&str, &str); 14]"));
  const rust = [...block.matchAll(/\("([a-z_]+)", "([a-z ]+)"\)/g)]
    .slice(0, 14)
    .map((m) => ({ id: m[1], label: m[2] }));
  assert.equal(FILTER_OPS.length, 14);
  assert.deepEqual(
    rust,
    FILTER_OPS.map(({ id, label }) => ({ id, label })),
  );
});

test("ac_ai_12: the panel labels itself with the core's tier, not by effort", () => {
  const panel = read("../../../packages/design-system/src/ember-panel.ts");
  assert.doesNotMatch(panel, /EFFORT_MODEL|Nemotron/);
  assert.match(panel, /tier\?: Promise<string \| undefined>/);
  assert.match(panel, /status\.state !== "ready" && status\.message/);
  for (const app of [
    "writer/src/editor.ts",
    "sheets/src/sheet.ts",
    "records/src/records.ts",
    "calendar/src/calendar.ts",
  ]) {
    const src = read(`../../${app}`);
    assert.match(src, /tier: this\.client\.activeTierName\(\)/, app);
    assert.match(src, /status: this\.client\.emberStatus\(\)/, app);
    assert.match(src, /onText\)/, `${app} streams`);
  }
});

test("the preview mock reports the pinned model name and hash", () => {
  const mock = read("../src/mock-transport.ts");
  assert.ok(mock.includes(`name: "${lockValue("name")}"`));
  assert.ok(mock.includes(`sha256: "${lockValue("sha256")}"`));
  assert.ok(mock.includes(`file: "${lockValue("file")}"`));
});

test("ac_ai_7: the model file is never committed, only its lock", () => {
  const ignore = read("../src-tauri/resources/models/.gitignore");
  assert.match(ignore, /^\*\.gguf$/m);
  assert.equal(lockValue("licence"), "MIT");
  assert.match(
    lockValue("source"),
    /^https:\/\/huggingface\.co\/microsoft\/.*\/resolve\/[0-9a-f]{40}\//,
  );
});
