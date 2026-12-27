// AC-LAUNCH-6: CHANGELOG.md exists, follows Keep a Changelog, and has the entry
// for the version being built (P13.3, scripts/release-notes.mjs). `node --test`.

import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

import { entryFor, parseChangelog, releaseNotes } from "../../../scripts/release-notes.mjs";
import { ROOT, buildVersion, workspaceVersion } from "../../../scripts/version.mjs";

const path = join(ROOT, "CHANGELOG.md");
const text = existsSync(path) ? readFileSync(path, "utf8") : "";

test("ac_launch_6: CHANGELOG.md exists and parses", () => {
  assert.ok(text, "CHANGELOG.md is missing");
  const { entries } = parseChangelog(text);
  assert.ok(entries.length > 0);
  assert.equal(entries.at(-1).version, "1.0.0-beta.1", "the changelog starts at 1.0.0-beta.1");
  const first = entries.find((e) => e.version === "1.0.0-beta.1");
  for (const section of ["Added", "Changed", "Fixed", "Security"]) {
    assert.ok(first.sections.includes(section), `1.0.0-beta.1 has no ${section} section`);
  }
});

test("ac_launch_6: the version being built has release notes", () => {
  const base = workspaceVersion();
  let version = buildVersion(process.env, base);
  if (version === base && !process.env.GITHUB_REF_TYPE && !process.env.CI_COMMIT_TAG) {
    version = `${base}-beta.9998`; // a local run: any beta of this version
  }
  const notes = releaseNotes(text, version);
  assert.ok(notes.startsWith(`Hearth Suite ${version}`), notes);
  assert.match(notes, /### Added/);
});

test("ac_launch_6: a beta uses the newest beta entry at or before its number", () => {
  const changelog = parseChangelog(text);
  assert.equal(entryFor(changelog, "1.0.0-beta.1").version, "1.0.0-beta.1");
  assert.equal(entryFor(changelog, "1.0.0-beta.57").version, "1.0.0-beta.1");
  assert.throws(() => entryFor(changelog, "1.0.1-beta.3"), /no 1\.0\.1-beta entry/);
});

test("ac_launch_6: a release with no entry of its own is refused", () => {
  assert.throws(() => releaseNotes(text, "1.0.0"), /no entry for 1\.0\.0/);
});

test("ac_launch_6: malformed changelogs are refused", () => {
  const ok = (body) =>
    `# Changelog\n\n## [Unreleased]\n\n${body}\n\n[1.0.0-beta.2]: x\n[1.0.0-beta.1]: x\n`;
  const entry = (v, date = "2026-12-26", section = "Added") =>
    `## [${v}] - ${date}\n\n### ${section}\n\n- x\n`;
  assert.doesNotThrow(() => parseChangelog(ok(entry("1.0.0-beta.2") + entry("1.0.0-beta.1"))));
  const cases = [
    [ok(entry("1.0.0-beta.1") + entry("1.0.0-beta.2")), /out of order/],
    [ok(entry("1.0.0-beta.1", "").replace(" - \n", "\n")), /needs a date|headings read/],
    [ok(entry("1.0.0-beta.1", "2026-12-26", "Improvements")), /unknown section/],
    [ok(entry("1.0.0-rc.1")), /not a Hearth Suite version/],
    [`# Changelog\n\n${entry("1.0.0-beta.1")}\n[1.0.0-beta.1]: x\n`, /no \[Unreleased\]/],
    [`# Changelog\n\n## [Unreleased]\n\n${entry("1.0.0-beta.3")}`, /has no link/],
    [`# Notes\n`, /first line/],
  ];
  for (const [body, error] of cases) {
    assert.throws(() => parseChangelog(body), error);
  }
});
