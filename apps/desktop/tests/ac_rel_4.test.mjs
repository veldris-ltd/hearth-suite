// AC-REL-4: one version everywhere (P13.3, LIST-15). The workspace version is the
// only source; set-version.mjs keeps every other place in step, and the app
// (About), the installer file names, the MSI version and the TUF metadata version
// are all derived from one build version (scripts/version.mjs). `node --test`.

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

import { tauriOverrides } from "../../../ci/desktop/tauri-overrides.mjs";
import { buildManifest } from "../../../ci/tuf/tauri-manifest.mjs";
import { mismatches } from "../../../scripts/set-version.mjs";
import {
  ROOT,
  buildVersion,
  msiVersion,
  parseVersion,
  tufVersion,
  workspaceVersion,
} from "../../../scripts/version.mjs";

const read = (path) => readFileSync(join(ROOT, path), "utf8");

test("ac_rel_4: the version check script passes on the repository", () => {
  const out = execFileSync("node", [join(ROOT, "scripts/set-version.mjs"), "--check"], {
    encoding: "utf8",
  });
  assert.ok(out.includes(`every place carries ${workspaceVersion()}`), out);
});

test("ac_rel_4: the workspace version is 1.0.0 and the desktop config agrees", () => {
  assert.equal(workspaceVersion(), "1.0.0");
  assert.equal(JSON.parse(read("apps/desktop/src-tauri/tauri.conf.json")).version, "1.0.0");
  assert.equal(JSON.parse(read("apps/desktop/package.json")).version, "1.0.0");
});

test("ac_rel_4: the check catches a place that drifts", () => {
  const drifted = (file) =>
    file === "apps/desktop/src-tauri/tauri.conf.json"
      ? read(file).replace('"version": "1.0.0"', '"version": "0.9.0"')
      : read(file);
  assert.deepEqual(mismatches("1.0.0", drifted), [
    ["apps/desktop/src-tauri/tauri.conf.json", "0.9.0", "1.0.0"],
  ]);
});

test("ac_rel_4: builds carry X.Y.Z-beta.<run>, tags carry X.Y.Z, and a wrong tag fails", () => {
  assert.equal(buildVersion({ GITHUB_RUN_NUMBER: "57" }, "1.0.0"), "1.0.0-beta.57");
  assert.equal(buildVersion({ CI_PIPELINE_IID: "9" }, "1.0.0"), "1.0.0-beta.9");
  assert.equal(buildVersion({}, "1.0.0"), "1.0.0");
  assert.equal(
    buildVersion(
      { GITHUB_REF_TYPE: "tag", GITHUB_REF_NAME: "v1.0.0", GITHUB_RUN_NUMBER: "60" },
      "1.0.0",
    ),
    "1.0.0",
  );
  assert.throws(
    () => buildVersion({ GITHUB_REF_TYPE: "tag", GITHUB_REF_NAME: "v1.0.1" }, "1.0.0"),
    /does not match/,
  );
});

test("ac_rel_4: TUF versions order like app versions and fit the updater's u32", () => {
  const ordered = [
    "0.9.9",
    "1.0.0-beta.1",
    "1.0.0-beta.57",
    "1.0.0",
    "1.0.1-beta.1",
    "1.0.1",
    "1.1.0",
  ];
  const tuf = ordered.map(tufVersion);
  assert.deepEqual(
    [...tuf].sort((a, b) => a - b),
    tuf,
  );
  assert.equal(new Set(tuf).size, tuf.length);
  assert.equal(tufVersion("1.0.0-beta.57"), 100000057);
  assert.equal(tufVersion("1.0.0"), 100009999);
  assert.ok(tufVersion("41.99.99") < 2 ** 32);
  assert.throws(() => parseVersion("42.0.0"), /limit/);
  // Every earlier beta used the run number alone (at most a few thousand), so the
  // new floor is above any floor an installed test build recorded.
  assert.ok(tufVersion("1.0.0-beta.1") > 99_999);
});

test("ac_rel_4: About, the installer names, the MSI and the TUF metadata agree", () => {
  const version = buildVersion({ GITHUB_RUN_NUMBER: "57" }, workspaceVersion());
  // About shows the Tauri app version (main.ts getVersion; lib.rs package_info),
  // which the build override sets.
  const overrides = tauriOverrides({ TAURI_SIGNING_PRIVATE_KEY: "k", HEARTH_APP_VERSION: version });
  assert.equal(overrides.version, version);
  assert.match(read("apps/desktop/src/main.ts"), /getVersion\(\)/);
  // The MSI gets the numeric form of the same version.
  assert.equal(overrides.bundle.windows.wix.version, msiVersion(version));
  assert.equal(msiVersion(version), "1.0.0.57");
  // Tauri names installers <product>_<version>_...; the updater manifest serves them.
  const files = [
    `Hearth Suite_${version}_x64_en-US.msi`,
    `Hearth Suite_${version}_x64_en-US.msi.sig`,
  ];
  const manifest = buildManifest({
    files,
    readSig: () => "sig",
    version,
    baseUrl: "https://feed.example",
    channel: "beta",
    pubDate: "2026-12-26T00:00:00Z",
  });
  assert.equal(manifest.version, version);
  const url = manifest.platforms["windows-x86_64"].url;
  assert.ok(url.endsWith(`_${version}_x64_en-US.msi`), url);
  // package.sh bakes the TUF version as the rollback floor; sign.sh and the
  // windows-test metadata step sign the same number.
  const pkg = read("ci/desktop/package.sh");
  assert.match(pkg, /HEARTH_APP_VERSION="\$derived_version"/);
  assert.match(
    pkg,
    /HEARTH_BUILD_VERSION="\$\(node scripts\/version\.mjs tuf "\$HEARTH_APP_VERSION"\)"/,
  );
  assert.match(read("ci/jobs/sign.sh"), /node scripts\/version\.mjs tuf/);
  const workflow = read(".github/workflows/windows-test.yml");
  assert.match(
    workflow,
    /HEARTH_RELEASE_VERSION="\$\(node scripts\/version\.mjs tuf "\$version"\)"/,
  );
  assert.match(workflow, /tauri-manifest\.mjs --dir dist --version "\$version"/);
  assert.doesNotMatch(workflow, /0\.1\.\{0\}|0\.1\.\$HEARTH/);
});

const dist = process.env.HEARTH_DIST_DIR;

test("ac_rel_4: built installers carry this build's version", { skip: !dist }, () => {
  const version = buildVersion(process.env, workspaceVersion());
  const installers = readdirSync(dist).filter((f) => /\.(msi|exe)$/.test(f));
  assert.ok(installers.length > 0, "no installers in HEARTH_DIST_DIR");
  for (const name of installers) {
    assert.ok(name.includes(`_${version}_`), `${name} does not carry ${version}`);
  }
  const targets = join(dist, "targets.json");
  try {
    const metadata = JSON.parse(readFileSync(targets, "utf8"));
    assert.equal(metadata.signed.version, tufVersion(version));
  } catch (error) {
    if (error.code !== "ENOENT") throw error; // metadata is written by a later step
  }
});
