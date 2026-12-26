// AC-WIN-7 (desktop shell side): Help > Export diagnostics stays local.
//
// The archive's content (no Bundle content, recovery words or seed bytes, from
// a fixture profile with known secrets) is tested in
// crates/diagnostics/tests/ac_win_7.rs, which also pins that crate's
// dependencies. This file checks the shell around it: the export path has no
// network call, the webview gains no file or dialog permission (the save
// dialog is opened from Rust), and both commands are registered. `node --test`.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const tauri = new URL("../src-tauri/", import.meta.url);
const read = (path) => readFileSync(new URL(path, tauri), "utf8");

test("ac_win_7: the shell's diagnostics export has no network path", () => {
  const source = read("src/diagnostics.rs");
  for (const net of ["reqwest", "tauri_plugin_http", "std::net", "TcpStream", "fetch_"]) {
    assert.equal(source.includes(net), false, `diagnostics.rs mentions ${net}`);
  }
  // The archive is written only to the path the user picked in the dialog.
  assert.match(source, /blocking_save_file\(\)/);
  assert.match(source, /std::fs::write\(&path, bytes\)/);
});

test("ac_win_7: the webview gets no file-system or dialog permission", () => {
  const capability = JSON.parse(read("capabilities/default.json"));
  const ids = capability.permissions.map((p) => (typeof p === "string" ? p : p.identifier));
  for (const id of ids) {
    assert.equal(id.startsWith("dialog:"), false, `capability grants ${id}`);
    assert.equal(id.startsWith("fs:"), false, `capability grants ${id}`);
  }
});

test("ac_win_7: About and Export diagnostics are registered commands", () => {
  const lib = read("src/lib.rs");
  assert.match(lib, /diagnostics::about_info/);
  assert.match(lib, /diagnostics::export_diagnostics/);
  assert.match(lib, /tauri_plugin_dialog::init\(\)/);
});
