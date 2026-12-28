// AC-CI-6: the audit job holds every dependency to zero HIGH/CRITICAL
// advisories and an OSI-only licence list (P13.5). The audit job itself is the
// end-to-end proof; these tests pin its configuration and the licence gate.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

import { allowList, satisfies, violations } from "../../scripts/licences.mjs";

const root = new URL("../../", import.meta.url);
// CRLF in a Windows checkout (.gitattributes text=auto).
const read = (path) => readFileSync(new URL(path, root), "utf8").replace(/\r\n/g, "\n");

// OSI-approved per the SPDX licence list (isOsiApproved), checked 27 December 2026.
const OSI_APPROVED = new Set([
  "0BSD",
  "Apache-2.0",
  "Apache-2.0 WITH LLVM-exception",
  "BSD-1-Clause",
  "BSD-2-Clause",
  "BSD-3-Clause",
  "BlueOak-1.0.0",
  "BSL-1.0",
  "ISC",
  "MIT",
  "MIT-0",
  "MPL-2.0",
  "Python-2.0",
  "Unicode-3.0",
  "Unicode-DFS-2016",
  "Unlicense",
  "Zlib",
]);

test("ac_ci_6: deny.toml allows only OSI-approved licences", () => {
  const allow = allowList();
  for (const licence of allow) assert.ok(OSI_APPROVED.has(licence), `${licence} is OSI-approved`);
  for (const licence of ["CC0-1.0", "MITNFA", "CDLA-Permissive-2.0"]) {
    assert.equal(allow.has(licence), false, `${licence} is not on the global list`);
  }
});

test("ac_ci_6: non-OSI licences are named per crate, with a reason", () => {
  const toml = read("deny.toml");
  const exceptions = [...toml.matchAll(/\{ crate = "([^"]+)", allow = \["([^"]+)"\] \}/g)].map(
    (m) => `${m[1]}:${m[2]}`,
  );
  assert.deepEqual(exceptions.sort(), [
    "bip39:CC0-1.0",
    "bitcoin_hashes:CC0-1.0",
    "hex-conservative:CC0-1.0",
    "webpki-root-certs:CDLA-Permissive-2.0",
    "webpki-roots:CDLA-Permissive-2.0",
  ]);
  const block = toml.slice(toml.indexOf("exceptions = ["), toml.indexOf("[bans]"));
  assert.match(block, /CC0-1\.0 is a public-domain dedication/);
  assert.match(block, /CDLA-Permissive-2\.0 covers the Mozilla CA certificate data/);
});

test("ac_ci_6: the audit job runs every gate", () => {
  const audit = read("ci/jobs/audit.sh");
  assert.match(audit, /cargo audit --deny warnings/);
  assert.match(audit, /cargo deny check/);
  assert.match(
    audit,
    /for manifest in apps\/desktop\/src-tauri\/Cargo\.toml services\/\*\/api\/Cargo\.toml/,
  );
  assert.match(audit, /check licenses sources bans/);
  assert.match(audit, /pnpm audit --audit-level=high/);
  assert.match(audit, /node scripts\/licences\.mjs/);
  assert.match(audit, /osv-scanner scan --recursive/);
});

test("ac_ci_6: every osv-scanner exception says why and expires", () => {
  for (const path of [
    "apps/desktop/src-tauri/osv-scanner.toml",
    "services/key-directory/api/osv-scanner.toml",
    "services/sync-relay/api/osv-scanner.toml",
  ]) {
    const entries = read(path).split("[[IgnoredVulns]]").slice(1);
    assert.ok(entries.length > 0, path);
    for (const entry of entries) {
      const id = entry.match(/^id = "([^"]+)"/m)?.[1];
      assert.ok(id, `${path}: an entry has an id`);
      assert.match(entry, /^ignoreUntil = \d{4}-\d{2}-\d{2}$/m, `${path} ${id}: expiry`);
      assert.match(entry, /^reason = "(.|\n)*\S/m, `${path} ${id}: reason`);
    }
  }
  const desktop = read("apps/desktop/src-tauri/osv-scanner.toml");
  assert.match(desktop, /id = "RUSTSEC-2026-0724"\nignoreUntil = 2027-01-31/);
});

test("licence expressions: OR, AND, WITH and parentheses", () => {
  const allow = new Set(["MIT", "Apache-2.0", "Apache-2.0 WITH LLVM-exception"]);
  assert.equal(satisfies("MIT", allow), true);
  assert.equal(satisfies("(MIT OR GPL-3.0-only)", allow), true);
  assert.equal(satisfies("GPL-3.0-only OR LGPL-2.1-or-later", allow), false);
  assert.equal(satisfies("MIT AND Apache-2.0", allow), true);
  assert.equal(satisfies("MIT AND GPL-3.0-only", allow), false);
  assert.equal(satisfies("Apache-2.0 WITH LLVM-exception", allow), true);
  assert.equal(satisfies("MIT WITH Classpath-exception-2.0", allow), false);
  assert.equal(satisfies("(MIT AND (GPL-2.0-only OR Apache-2.0))", allow), true);
  assert.equal(satisfies("", allow), false);
  assert.throws(() => satisfies("(MIT", allow), /unbalanced/);
  assert.throws(() => satisfies("MIT OR", allow), /malformed/);
});

test("the npm gate reports packages outside the list, and unknown licences", () => {
  const allow = new Set(["MIT"]);
  const report = {
    MIT: [{ name: "fine", versions: ["1.0.0"] }],
    "GPL-3.0-only": [{ name: "copyleft", versions: ["2.0.0"] }],
    Unknown: [{ name: "mystery", versions: ["0.1.0"] }],
    "(MIT": [{ name: "broken", versions: ["0.0.1"] }],
  };
  assert.deepEqual(
    violations(report, allow).map((v) => v.name),
    ["broken", "copyleft", "mystery"],
  );
});
