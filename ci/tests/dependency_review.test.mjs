// Dependency review (P13.5): lockfile parsing and the registry-only rule.
import assert from "node:assert/strict";
import { test } from "node:test";

import { cargoPackages, compare, pnpmPackages } from "../../scripts/dependency-review.mjs";

const CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index";
const cargoTrusted = (s) => s === "" || s === CRATES_IO;
const pnpmTrusted = (s) => s === "registry" || s.startsWith("directory:");

const cargo = (packages) =>
  packages
    .map(
      ([name, version, source]) =>
        `[[package]]\nname = "${name}"\nversion = "${version}"\n` +
        (source ? `source = "${source}"\n` : "") +
        `checksum = "00"\n`,
    )
    .join("\n");

test("Cargo.lock: added, upgraded and removed packages", () => {
  const before = cargoPackages(
    cargo([
      ["serde", "1.0.200", CRATES_IO],
      ["old-crate", "0.1.0", CRATES_IO],
      ["hearth-seal", "1.0.0"],
    ]),
  );
  const after = cargoPackages(
    cargo([
      ["serde", "1.0.228", CRATES_IO],
      ["new-crate", "2.0.0", CRATES_IO],
      ["hearth-seal", "1.0.0"],
    ]),
  );
  const result = compare(before, after, cargoTrusted);
  assert.deepEqual(result.added, [{ name: "new-crate", version: "2.0.0" }]);
  assert.deepEqual(result.upgraded, [{ name: "serde", from: "1.0.200", to: "1.0.228" }]);
  assert.deepEqual(result.removed, [{ name: "old-crate", version: "0.1.0" }]);
  assert.deepEqual(result.untrusted, []);
});

test("Cargo.lock: a git dependency fails the review", () => {
  const after = cargoPackages(
    cargo([["sneaky", "0.1.0", "git+https://example.invalid/sneaky?rev=abc#abc"]]),
  );
  const result = compare(new Map(), after, cargoTrusted);
  assert.equal(result.untrusted.length, 1);
  assert.equal(result.untrusted[0].name, "sneaky");
});

test("pnpm-lock.yaml: scoped names, peer suffixes, and non-registry sources", () => {
  const lock = `lockfileVersion: '9.0'
packages:
  '@scope/pkg@1.2.3':
    resolution: {integrity: sha512-x}
  vite@6.4.6:
    resolution: {integrity: sha512-y}
  from-git@1.0.0:
    resolution: {commit: abc, repo: https://example.invalid/x.git, type: git}
  from-tarball@2.0.0:
    resolution: {tarball: https://example.invalid/t.tgz}
snapshots:
  vite@6.4.6(yaml@2.9.1): {}
`;
  const packages = pnpmPackages(lock);
  assert.equal(packages.get("@scope/pkg@1.2.3"), "registry");
  assert.equal(packages.get("vite@6.4.6"), "registry");
  assert.match(packages.get("from-git@1.0.0"), /^git:/);
  assert.match(packages.get("from-tarball@2.0.0"), /^tarball:/);
  const result = compare(new Map([["@scope/pkg@1.2.0", "registry"]]), packages, pnpmTrusted);
  assert.deepEqual(result.upgraded, [{ name: "@scope/pkg", from: "1.2.0", to: "1.2.3" }]);
  assert.deepEqual(result.untrusted.map((p) => p.name).sort(), ["from-git", "from-tarball"]);
});

test("an unchanged lockfile reports nothing", () => {
  const map = new Map([["serde@1.0.228", CRATES_IO]]);
  assert.deepEqual(compare(map, map, cargoTrusted), {
    added: [],
    upgraded: [],
    removed: [],
    untrusted: [],
  });
});
