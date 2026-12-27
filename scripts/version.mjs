#!/usr/bin/env node
// Hearth Suite version rules (P13.3, AC-REL-4, LIST-15).
//
// One source of truth: [workspace.package] version in the root Cargo.toml.
// Everything else is derived from it here:
//
//   build version  the version a build carries. A tag build (GITHUB_REF_TYPE=tag)
//                  carries the workspace version and the tag must be v<version>.
//                  Any other CI build carries <version>-beta.<run number>.
//                  A local build carries the workspace version.
//   TUF version    the integer `targets` metadata version and rollback floor
//                  (HEARTH_BUILD_VERSION, HEARTH_RELEASE_VERSION). It orders the
//                  same way as the app versions it encodes:
//                    major * 10^8 + minor * 10^6 + patch * 10^4 + (N or 9999)
//                  where N is the beta number and 9999 marks the final release,
//                  so 1.0.0-beta.N < 1.0.0 < 1.0.1-beta.1.
//   MSI version    WiX accepts only numbers: X.Y.Z for a release, X.Y.Z.N for
//                  beta N (Windows Installer compares X.Y.Z; Tauri's MSI allows
//                  same-version upgrades, so beta N+1 replaces beta N).
//   Android code   the same integer as the TUF version.
//
// Usage:
//   node scripts/version.mjs workspace          the workspace version
//   node scripts/version.mjs build              this build's version (from the CI env)
//   node scripts/version.mjs tuf [version]      TUF version (default: this build's)
//   node scripts/version.mjs msi [version]      MSI version (default: this build's)

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

export const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");

/** Hearth Suite versions: X.Y.Z or X.Y.Z-beta.N, nothing else. */
const VERSION = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-beta\.([1-9]\d*))?$/;

/** Ceilings that keep the TUF version inside a u32 and the MSI fields valid. */
const LIMITS = { major: 41, minor: 99, patch: 99, beta: 9998 };

/**
 * Parse a Hearth Suite version.
 * @param {string} version
 * @returns {{ major: number, minor: number, patch: number, beta: number | null, base: string }}
 */
export function parseVersion(version) {
  const match = VERSION.exec(String(version).trim());
  if (!match) {
    throw new Error(`"${version}" is not a Hearth Suite version (X.Y.Z or X.Y.Z-beta.N)`);
  }
  const [major, minor, patch] = match.slice(1, 4).map(Number);
  const beta = match[4] === undefined ? null : Number(match[4]);
  for (const [name, value] of Object.entries({ major, minor, patch, beta })) {
    if (value !== null && value > LIMITS[name]) {
      throw new Error(`"${version}": ${name} ${value} is above the limit of ${LIMITS[name]}`);
    }
  }
  return { major, minor, patch, beta, base: `${major}.${minor}.${patch}` };
}

/**
 * The [workspace.package] version from a root Cargo.toml.
 * @param {string} [cargoToml] file contents (default: read from the repository)
 */
export function workspaceVersion(cargoToml = readFileSync(join(ROOT, "Cargo.toml"), "utf8")) {
  const section = cargoToml.split(/^\[workspace\.package\]\s*$/m)[1];
  const match = section && /^version\s*=\s*"([^"]+)"/m.exec(section.split(/^\[/m)[0]);
  if (!match) {
    throw new Error("Cargo.toml has no [workspace.package] version");
  }
  const version = match[1];
  if (parseVersion(version).beta !== null) {
    throw new Error(`the workspace version must be a release version, got "${version}"`);
  }
  return version;
}

/**
 * The version a build carries.
 * @param {Record<string, string | undefined>} env build environment
 * @param {string} base the workspace version
 */
export function buildVersion(env, base) {
  const value = (name) => (env[name] ?? "").trim();
  if (value("GITHUB_REF_TYPE") === "tag" || value("CI_COMMIT_TAG")) {
    const tag = value("CI_COMMIT_TAG") || value("GITHUB_REF_NAME");
    if (tag !== `v${base}`) {
      throw new Error(`tag "${tag}" does not match the workspace version v${base}`);
    }
    return base;
  }
  const run = value("GITHUB_RUN_NUMBER") || value("CI_PIPELINE_IID");
  if (run) {
    const version = `${base}-beta.${Number(run)}`;
    parseVersion(version);
    return version;
  }
  return base;
}

/**
 * The integer TUF metadata version for an app version.
 * @param {string} version
 */
export function tufVersion(version) {
  const v = parseVersion(version);
  return v.major * 1e8 + v.minor * 1e6 + v.patch * 1e4 + (v.beta ?? 9999);
}

/**
 * The numeric version WiX needs for an app version.
 * @param {string} version
 */
export function msiVersion(version) {
  const v = parseVersion(version);
  return v.beta === null ? v.base : `${v.base}.${v.beta}`;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  const [command, explicit] = process.argv.slice(2);
  const current = () => explicit ?? buildVersion(process.env, workspaceVersion());
  const commands = {
    workspace: () => workspaceVersion(),
    build: () => buildVersion(process.env, workspaceVersion()),
    tuf: () => String(tufVersion(current())),
    msi: () => msiVersion(current()),
  };
  const run = commands[command];
  if (!run) {
    process.stderr.write("usage: version.mjs <workspace|build|tuf|msi> [version]\n");
    process.exit(2);
  }
  try {
    process.stdout.write(`${run()}\n`);
  } catch (error) {
    process.stderr.write(`version.mjs: ${error.message}\n`);
    process.exit(1);
  }
}
