#!/usr/bin/env node
// Release notes from CHANGELOG.md (P13.3, AC-LAUNCH-6).
//
// CHANGELOG.md follows Keep a Changelog 1.1.0. This module parses and checks it,
// and picks the entry for a build:
//   - a release build X.Y.Z needs an entry [X.Y.Z] of its own;
//   - a beta build X.Y.Z-beta.N uses the newest [X.Y.Z-beta.M] entry with M <= N,
//     because N is the CI run number and not every run gets an entry.
//
// Usage:
//   node scripts/release-notes.mjs [version]          print the notes (default: this build's version)
//   node scripts/release-notes.mjs --check [version]  check the file and that an entry exists
//                                                     (locally, with no version: for any beta of
//                                                     the workspace version)

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

import { ROOT, buildVersion, parseVersion, workspaceVersion } from "./version.mjs";

const SECTIONS = new Set(["Added", "Changed", "Deprecated", "Removed", "Fixed", "Security"]);
const ENTRY = /^## \[([^\]]+)\](?: - (\d{4}-\d{2}-\d{2}))?\s*$/;

/** Order two parsed versions as their TUF versions do (beta before release). */
function compare(a, b) {
  for (const key of ["major", "minor", "patch"]) {
    if (a[key] !== b[key]) return a[key] - b[key];
  }
  return (a.beta ?? Infinity) - (b.beta ?? Infinity);
}

/**
 * Parse and check a changelog.
 * @param {string} text
 * @returns {{ entries: { version: string, date: string, body: string, sections: string[] }[] }}
 */
export function parseChangelog(text) {
  // A Windows checkout may carry CRLF line endings (.gitattributes text=auto).
  const lines = text.split(/\r?\n/);
  if (lines[0] !== "# Changelog") throw new Error('the first line must be "# Changelog"');
  const entries = [];
  let current = null;
  let unreleased = false;
  for (const [index, line] of lines.entries()) {
    const at = `line ${index + 1}`;
    if (line.startsWith("## ")) {
      const match = ENTRY.exec(line);
      if (!match) throw new Error(`${at}: entry headings read "## [X.Y.Z] - YYYY-MM-DD"`);
      if (match[1] === "Unreleased") {
        if (unreleased || entries.length)
          throw new Error(`${at}: [Unreleased] must come first, once`);
        unreleased = true;
        current = null;
        continue;
      }
      parseVersion(match[1]);
      if (!match[2]) throw new Error(`${at}: [${match[1]}] needs a date`);
      if (Number.isNaN(Date.parse(match[2]))) throw new Error(`${at}: bad date ${match[2]}`);
      current = { version: match[1], date: match[2], lines: [], sections: [] };
      entries.push(current);
    } else if (line.startsWith("### ")) {
      const name = line.slice(4).trim();
      if (!SECTIONS.has(name)) throw new Error(`${at}: unknown section "${name}"`);
      if (current) {
        if (current.sections.includes(name)) throw new Error(`${at}: "${name}" repeated`);
        current.sections.push(name);
      }
    } else if (/^\[[^\]]+\]: /.test(line)) {
      current = null; // link definitions end the last entry
      continue;
    }
    if (current && !line.startsWith("## ")) current.lines.push(line);
  }
  if (!unreleased) throw new Error("there is no [Unreleased] entry");
  for (let i = 1; i < entries.length; i += 1) {
    if (compare(parseVersion(entries[i - 1].version), parseVersion(entries[i].version)) <= 0) {
      throw new Error(
        `entries out of order: [${entries[i - 1].version}] before [${entries[i].version}]`,
      );
    }
  }
  for (const entry of entries) {
    if (entry.sections.length === 0) throw new Error(`[${entry.version}] has no sections`);
    if (!text.includes(`\n[${entry.version}]: `)) throw new Error(`[${entry.version}] has no link`);
  }
  return {
    entries: entries.map(({ version, date, lines: body, sections }) => ({
      version,
      date,
      sections,
      body: body.join("\n").trim(),
    })),
  };
}

/**
 * The entry whose notes a build of `version` ships.
 * @param {ReturnType<typeof parseChangelog>} changelog
 * @param {string} version
 */
export function entryFor(changelog, version) {
  const wanted = parseVersion(version);
  if (wanted.beta === null) {
    const entry = changelog.entries.find((e) => e.version === version);
    if (!entry) throw new Error(`CHANGELOG.md has no entry for ${version}`);
    return entry;
  }
  const candidates = changelog.entries
    .map((e) => ({ e, v: parseVersion(e.version) }))
    .filter(({ v }) => v.base === wanted.base && v.beta !== null && v.beta <= wanted.beta)
    .sort((a, b) => b.v.beta - a.v.beta);
  if (candidates.length === 0) {
    throw new Error(`CHANGELOG.md has no ${wanted.base}-beta entry at or before ${version}`);
  }
  return candidates[0].e;
}

/** Markdown release notes for a build. */
export function releaseNotes(text, version) {
  const entry = entryFor(parseChangelog(text), version);
  const heading =
    entry.version === version
      ? `Hearth Suite ${version}`
      : `Hearth Suite ${version} (changes as of ${entry.version})`;
  return `${heading}\n\n${entry.body}\n`;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  const args = process.argv.slice(2);
  const check = args.includes("--check");
  let version = args.find((a) => !a.startsWith("--"));
  if (!version) {
    const base = workspaceVersion();
    version = buildVersion(process.env, base);
    // A local check (no CI run, no tag) covers what any beta of this version would ship.
    if (check && version === base && !process.env.GITHUB_REF_TYPE && !process.env.CI_COMMIT_TAG) {
      version = `${base}-beta.9998`;
    }
  }
  try {
    const text = readFileSync(join(ROOT, "CHANGELOG.md"), "utf8");
    const notes = releaseNotes(text, version);
    process.stdout.write(check ? `release-notes: CHANGELOG.md covers ${version}\n` : notes);
  } catch (error) {
    process.stderr.write(`release-notes: ${error.message}\n`);
    process.exit(1);
  }
}
