// AC-SEC-13, AC-SEC-16, AC-SEC-17 (desktop shell side, P13.1, ADR-HS-008).
//
// The byte-level checks (no seed on disk after first run, migration of a
// legacy identity.seed, restore through custody) run in
// crates/custody/tests/ac_sec_custody.rs on every CI operating system. The
// desktop crate itself is not compiled in CI, so this file pins how the shell
// uses that crate: the seed reaches the store only through custody, never a
// file write, and the recovery phrase is fetched only on request. `node --test`.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const desktop = new URL("../", import.meta.url);
const read = (path) => readFileSync(new URL(path, desktop), "utf8");

test("ac_sec_13: the shell never writes the identity seed to a file", () => {
  for (const file of [
    "src-tauri/src/state.rs",
    "src-tauri/src/keystore.rs",
    "src-tauri/src/commands.rs",
  ]) {
    const source = read(file);
    assert.equal(
      /fs::write\([^)]*seed/.test(source),
      false,
      `${file} writes a seed with fs::write`,
    );
    assert.equal(source.includes('join("identity.seed")'), false, `${file} names identity.seed`);
    assert.equal(source.includes("getrandom"), false, `${file} generates its own seed`);
  }
  const state = read("src-tauri/src/state.rs");
  assert.match(state, /keystore::os_custody\(\)/);
  assert.match(state, /keystore::open_identity\(/);
  const keystore = read("src-tauri/src/keystore.rs");
  assert.match(keystore, /OsCustody::open\(\)/);
});

test("ac_sec_13: custody is the OS store, with no plaintext fallback", () => {
  const manifest = read("src-tauri/Cargo.toml");
  assert.match(manifest, /hearth-custody = \{ path = "[^"]+" \}/);
  for (const store of [
    "keyring-core",
    "windows-native-keyring-store",
    "apple-native-keyring-store",
    "zbus-secret-service-keyring-store",
  ]) {
    assert.match(manifest, new RegExp(`^${store} = `, "m"), `missing ${store}`);
  }
  const keystore = read("src-tauri/src/keystore.rs");
  assert.match(keystore, /impl SeedCustody for OsCustody/);
  // Anything but a missing entry from the store means "no usable store".
  assert.match(keystore, /Err\(e\) => Err\(Error::StoreUnavailable\(e\.to_string\(\)\)\)/);
  const lib = read("src-tauri/src/lib.rs");
  // A missing secret store stops start-up with a message.
  assert.match(lib, /AppState::initialise\(\)[\s\S]*std::process::exit\(1\)/);
});

test("ac_sec_17: restore seals the recovered seed through custody", () => {
  const state = read("src-tauri/src/state.rs");
  const restore = state.slice(state.indexOf("pub fn restore_from_phrase"));
  assert.match(restore, /keystore::store_restored\(/);
  assert.equal(restore.includes("fs::write"), false);
});

test("ac_sec_16: the phrase is released after onboarding and revealed only on request", () => {
  const lib = read("src-tauri/src/lib.rs");
  assert.match(lib, /commands::reveal_recovery_phrase/);
  const main = read("src/main.ts");
  assert.match(main, /invoke<string>\("reveal_recovery_phrase"\)/);
  assert.match(main, /revealRecoveryPhrase: hasTauri\(\) \? revealRecoveryPhrase : undefined/);

  const shell = new URL("../../../packages/client-shell/src/", import.meta.url);
  const settings = readFileSync(new URL("settings-view.ts", shell), "utf8");
  const mount = settings.slice(
    settings.indexOf("async mount("),
    settings.indexOf("private paint("),
  );
  assert.equal(
    mount.includes("recoveryPhrase()"),
    false,
    "Settings must not fetch the phrase on open",
  );
  const onboarding = readFileSync(new URL("onboarding.ts", shell), "utf8");
  assert.match(onboarding, /releaseRecoveryPhrase\(\)/);
  const workspace = readFileSync(new URL("index.ts", shell), "utf8");
  assert.match(workspace, /client\.releaseRecoveryPhrase\(\)/);
});
