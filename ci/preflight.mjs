#!/usr/bin/env node
// Release preflight (P15.1, AC-CI-8): fail with the name of every secret or variable a publish
// target still needs, before anything is built.
//
//   RELEASE_TARGETS="oss website" HAVE_<NAME>=true|false ... node ci/preflight.mjs <target>
//
// The caller passes only whether each value exists (HAVE_<NAME>), never the value. What a target
// needs is in ci/release-targets.json. A target that RELEASE_TARGETS does not list is off: it
// passes with a note, and its publish job is skipped.

import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

const manifest = JSON.parse(readFileSync(new URL("release-targets.json", import.meta.url), "utf8"));

/** Whether `target` is published from this ref: main, a version tag, or both. */
export const publishesFrom = (target, tag) =>
  ["both", tag ? "tag" : "main"].includes(manifest.targets[target]?.ref);

/**
 * @param {string} target a key of release-targets.json
 * @param {Record<string, string | undefined>} env
 * @returns {{ on: boolean, problems: string[] }}
 */
export function preflight(target, env) {
  const { targets } = manifest;
  if (!(target in targets)) throw new Error(`unknown target "${target}"`);
  const listed = (env.RELEASE_TARGETS || "oss").split(/[\s,]+/).filter(Boolean);
  // "stable-signing" is implied, never listed; a misspelt name must not silently switch a target off.
  const known = Object.keys(targets).filter((t) => !targets[t].for);
  const problems = listed
    .filter((t) => !known.includes(t))
    .map((t) => `RELEASE_TARGETS names "${t}", which is not one of ${known.join(", ")}`);
  // Stable installers reach users who never chose a beta, so beta goes first.
  if (listed.includes("stable") && !listed.includes("beta")) {
    problems.push("RELEASE_TARGETS lists stable without beta, which comes first");
  }
  const { needs, environment, for: dependants } = targets[target];
  const on = (dependants ?? [target]).some((t) => listed.includes(t));
  if (on) {
    for (const [name, kind] of Object.entries(needs)) {
      if (env[`HAVE_${name}`] !== "true") {
        problems.push(
          `${target} needs the ${kind} ${name} (environment ${environment}), which is not set`,
        );
      }
    }
  }
  return { on, problems };
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  const target = process.argv[2];
  const tag = process.env.GITHUB_REF_TYPE === "tag" || Boolean(process.env.CI_COMMIT_TAG);
  if (!publishesFrom(target, tag)) {
    console.log(`preflight: ${target} is not published from ${tag ? "a tag" : "main"}`);
    process.exit(0);
  }
  const { on, problems } = preflight(target, process.env);
  const error = process.env.GITHUB_ACTIONS === "true" ? "::error::" : "ERROR: ";
  for (const problem of problems) console.log(`${error}preflight: ${problem}`);
  if (problems.length > 0) process.exitCode = 1;
  else if (on) console.log(`preflight: ${target} has everything it needs`);
  else console.log(`preflight: ${target} is off (not in RELEASE_TARGETS)`);
}
