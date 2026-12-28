#!/usr/bin/env node
// Dependency review for pull requests (P13.5).
//
//   node scripts/dependency-review.mjs --base <git ref> [--summary FILE]
//
// GitHub's dependency-review action needs GitHub Advanced Security on a
// private repository (its API answers 403 here), and ADR-HS-006 keeps CI
// portable, so this does the same job from the lockfiles alone, on GitHub and
// GitLab. It compares every tracked lockfile (each Cargo.lock and
// pnpm-lock.yaml) at <base> with the working tree and:
//
// - lists the packages a change adds, upgrades or removes, as Markdown on
//   stdout and in --summary (GITHUB_STEP_SUMMARY on GitHub);
// - fails when an added or changed package comes from anywhere but its
//   registry (a git repository or a tarball URL), which the registry's
//   advisories, provenance and pnpm's release-age rule do not cover.
//
// Licences and advisories over the whole graph stay in the audit job
// (cargo deny, cargo audit, osv-scanner, pnpm audit, scripts/licences.mjs).

import { execFileSync } from "node:child_process";
import { appendFileSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

import { parse as parseYaml } from "yaml";

import { ROOT } from "./version.mjs";

const CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index";

/**
 * Packages in a Cargo.lock: `name@version` -> source ("" for workspace and path crates).
 * @param {string} text
 */
export function cargoPackages(text) {
  const out = new Map();
  for (const block of text.split(/^\[\[package\]\]\s*$/m).slice(1)) {
    const name = block.match(/^name = "([^"]*)"/m)?.[1];
    const version = block.match(/^version = "([^"]*)"/m)?.[1];
    const source = block.match(/^source = "([^"]*)"/m)?.[1] ?? "";
    if (name && version) out.set(`${name}@${version}`, source);
  }
  return out;
}

/**
 * Packages in a pnpm-lock.yaml (v9): `name@version` -> source ("registry",
 * "git:<url>" or "tarball:<url>"). Peer suffixes such as "(react@18)" are dropped.
 * @param {string} text
 */
export function pnpmPackages(text) {
  const lock = parseYaml(text) ?? {};
  const out = new Map();
  for (const [key, entry] of Object.entries(lock.packages ?? {})) {
    const id = key.replace(/\(.*$/, "");
    const resolution = entry?.resolution ?? {};
    let source = "registry";
    if (resolution.repo || resolution.type === "git") source = `git:${resolution.repo ?? ""}`;
    else if (resolution.tarball) source = `tarball:${resolution.tarball}`;
    else if (resolution.directory) source = `directory:${resolution.directory}`;
    out.set(id, source);
  }
  return out;
}

/** Split "name@version" (npm scopes keep their leading "@"). */
function split(id) {
  const at = id.lastIndexOf("@");
  return at > 0 ? [id.slice(0, at), id.slice(at + 1)] : [id, ""];
}

/**
 * Compare two package maps from one lockfile.
 * @param {Map<string, string>} before
 * @param {Map<string, string>} after
 * @param {(source: string) => boolean} trusted
 */
export function compare(before, after, trusted) {
  const byName = (map) => {
    const names = new Map();
    for (const [id, source] of map) {
      const [name, version] = split(id);
      if (!names.has(name)) names.set(name, new Map());
      names.get(name).set(version, source);
    }
    return names;
  };
  const old = byName(before);
  const now = byName(after);
  const added = [];
  const upgraded = [];
  const removed = [];
  const untrusted = [];
  for (const [name, versions] of now) {
    const previous = old.get(name);
    for (const [version, source] of versions) {
      if (previous?.has(version) && previous.get(version) === source) continue;
      if (!trusted(source)) untrusted.push({ name, version, source });
      if (!previous) added.push({ name, version });
    }
    if (previous) {
      const gone = [...previous.keys()].filter((v) => !versions.has(v));
      const fresh = [...versions.keys()].filter((v) => !previous.has(v));
      if (gone.length > 0 && fresh.length > 0) {
        upgraded.push({ name, from: gone.join(", "), to: fresh.join(", ") });
      } else if (fresh.length > 0) {
        added.push(...fresh.map((version) => ({ name, version })));
      } else if (gone.length > 0) {
        removed.push(...gone.map((version) => ({ name, version })));
      }
    }
  }
  for (const [name, versions] of old) {
    if (!now.has(name)) removed.push(...[...versions.keys()].map((version) => ({ name, version })));
  }
  return { added, upgraded, removed, untrusted };
}

const LOCKFILES = {
  "Cargo.lock": { parse: cargoPackages, trusted: (s) => s === "" || s === CRATES_IO },
  "pnpm-lock.yaml": {
    parse: pnpmPackages,
    trusted: (s) => s === "registry" || s.startsWith("directory:"),
  },
};

function git(args) {
  return execFileSync("git", args, { cwd: ROOT, encoding: "utf8", maxBuffer: 256 * 1024 * 1024 });
}

function atBase(base, path) {
  try {
    return git(["show", `${base}:${path}`]);
  } catch {
    return ""; // a lockfile the change adds
  }
}

/** Review every tracked lockfile against `base`. */
export function review(base) {
  const files = git(["ls-files"])
    .split("\n")
    .filter((f) => Object.keys(LOCKFILES).some((name) => f === name || f.endsWith(`/${name}`)));
  const results = [];
  for (const file of files) {
    const kind = LOCKFILES[file.split("/").pop()];
    const before = kind.parse(atBase(base, file));
    const after = kind.parse(readFileSync(join(ROOT, file), "utf8"));
    results.push({ file, ...compare(before, after, kind.trusted) });
  }
  return results;
}

/** Markdown for the job summary. */
export function markdown(results, base) {
  const changed = results.filter((r) => r.added.length + r.upgraded.length + r.removed.length > 0);
  const lines = [`## Dependency review against \`${base}\``, ""];
  if (changed.length === 0) {
    lines.push("No lockfile changes.");
    return lines.join("\n") + "\n";
  }
  for (const r of changed) {
    lines.push(`### ${r.file}`, "", "| Change | Package | Version |", "|---|---|---|");
    for (const p of r.added) lines.push(`| added | ${p.name} | ${p.version} |`);
    for (const p of r.upgraded) lines.push(`| upgraded | ${p.name} | ${p.from} → ${p.to} |`);
    for (const p of r.removed) lines.push(`| removed | ${p.name} | ${p.version} |`);
    lines.push("");
  }
  const untrusted = results.flatMap((r) => r.untrusted.map((p) => ({ ...p, file: r.file })));
  if (untrusted.length > 0) {
    lines.push("### Not from a registry (fails the review)", "");
    for (const p of untrusted)
      lines.push(`- \`${p.file}\`: ${p.name} ${p.version} from ${p.source}`);
    lines.push("");
  }
  return lines.join("\n") + "\n";
}

function main(argv) {
  const value = (flag) => {
    const at = argv.indexOf(flag);
    return at === -1 ? undefined : argv[at + 1];
  };
  const base = value("--base");
  if (!base) {
    console.error("usage: dependency-review.mjs --base <git ref> [--summary FILE]");
    return 2;
  }
  const results = review(base);
  const text = markdown(results, base);
  process.stdout.write(text);
  const summary = value("--summary");
  if (summary) appendFileSync(summary, text);
  const untrusted = results.reduce((n, r) => n + r.untrusted.length, 0);
  if (untrusted > 0) {
    console.error(`dependency-review: ${untrusted} package(s) come from outside a registry`);
    return 1;
  }
  return 0;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  process.exitCode = main(process.argv.slice(2));
}
