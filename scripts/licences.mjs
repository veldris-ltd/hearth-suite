#!/usr/bin/env node
// Licence gate for the npm workspace (P13.5, AC-CI-6).
//
//   node scripts/licences.mjs [--json FILE]
//
// cargo-deny gates the Rust graphs; this gates every npm package pnpm installs
// (production and development) against the SAME allow-list, read from the
// [licenses] table of deny.toml, so there is one OSI-only list to maintain.
// Each package's SPDX expression must be satisfiable with allowed licences
// (OR picks any side, AND needs both, WITH keeps the base licence's verdict
// only when the exception is in the list as "<licence> WITH <exception>").
// An unknown or missing licence fails. --json reads a saved
// `pnpm licenses list --json` instead of running pnpm (for tests).

import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

import { ROOT } from "./version.mjs";

/** The allow-list from deny.toml's [licenses] table. */
export function allowList(toml = readFileSync(join(ROOT, "deny.toml"), "utf8")) {
  const section = toml.split(/^\[licenses\]\s*$/m)[1]?.split(/^\[/m)[0] ?? "";
  const block = section.match(/^allow\s*=\s*\[([\s\S]*?)^\]/m)?.[1];
  if (!block) throw new Error("deny.toml: no [licenses] allow list");
  const entries = [...block.matchAll(/^\s*"([^"]+)"/gm)].map((m) => m[1]);
  if (entries.length === 0) throw new Error("deny.toml: the [licenses] allow list is empty");
  return new Set(entries);
}

/** Split an SPDX expression into tokens: ( ) AND OR WITH and identifiers. */
function tokens(expression) {
  return expression.replace(/[()]/g, " $& ").trim().split(/\s+/).filter(Boolean);
}

/**
 * Whether an SPDX expression can be met with allowed licences.
 * @param {string} expression e.g. "MIT", "(MIT OR Apache-2.0)", "Apache-2.0 WITH LLVM-exception"
 * @param {Set<string>} allow
 */
export function satisfies(expression, allow) {
  const list = tokens(String(expression ?? ""));
  let at = 0;
  const peek = () => list[at];
  const take = () => list[at++];

  // or := and ("OR" and)* ; and := atom ("AND" atom)* ; atom := "(" or ")" | id ["WITH" id]
  const atom = () => {
    const token = take();
    if (token === "(") {
      const value = or();
      if (take() !== ")") throw new Error(`unbalanced parentheses in "${expression}"`);
      return value;
    }
    if (!token || ["AND", "OR", "WITH", ")"].includes(token)) {
      throw new Error(`malformed licence expression "${expression}"`);
    }
    if (peek() === "WITH") {
      take();
      const exception = take();
      if (!exception) throw new Error(`malformed licence expression "${expression}"`);
      return allow.has(`${token} WITH ${exception}`);
    }
    return allow.has(token);
  };
  const and = () => {
    let value = atom();
    while (peek() === "AND") {
      take();
      value = atom() && value;
    }
    return value;
  };
  const or = () => {
    let value = and();
    while (peek() === "OR") {
      take();
      value = and() || value;
    }
    return value;
  };

  if (list.length === 0) return false;
  const value = or();
  if (at !== list.length) throw new Error(`malformed licence expression "${expression}"`);
  return value;
}

/**
 * Packages whose licence the allow-list does not cover.
 * @param {Record<string, { name: string, versions?: string[] }[]>} report `pnpm licenses list --json`
 * @param {Set<string>} allow
 */
export function violations(report, allow) {
  const bad = [];
  for (const [licence, packages] of Object.entries(report)) {
    let ok;
    try {
      ok = satisfies(licence, allow);
    } catch {
      ok = false;
    }
    if (!ok) {
      for (const pkg of packages)
        bad.push({ licence, name: pkg.name, versions: pkg.versions ?? [] });
    }
  }
  return bad.sort((a, b) => a.name.localeCompare(b.name));
}

function main(argv) {
  const at = argv.indexOf("--json");
  const report =
    at === -1
      ? JSON.parse(
          execFileSync("pnpm", ["licenses", "list", "--json"], {
            cwd: ROOT,
            encoding: "utf8",
            maxBuffer: 64 * 1024 * 1024,
          }),
        )
      : JSON.parse(readFileSync(argv[at + 1], "utf8"));
  const allow = allowList();
  const bad = violations(report, allow);
  const total = Object.values(report).reduce((n, list) => n + list.length, 0);
  if (bad.length > 0) {
    console.error(`licences: ${bad.length} npm package(s) outside the deny.toml allow-list:`);
    for (const { name, versions, licence } of bad) {
      console.error(`  ${name}@${versions.join(",")}: ${licence}`);
    }
    return 1;
  }
  console.log(`licences: all ${total} npm packages use allowed licences (deny.toml)`);
  return 0;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  process.exitCode = main(process.argv.slice(2));
}
