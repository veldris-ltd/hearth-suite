#!/usr/bin/env node
// What a GitHub Release must hold (P15.5, AC-LAUNCH-8).
//
//   node scripts/release-assets.mjs list --dir <signed release> --version <x.y.z>
//       print the files to upload, one per line. Fails if an installer is missing, or a file lacks
//       its checksum, Sigstore signature, SBOM or updater signature, or a checksum is wrong.
//   node scripts/release-assets.mjs compare --dir <signed release> --version <x.y.z> --assets <json>
//       compare that list with GitHub's (GET /repos/{repo}/releases/{id}/assets): same names, same
//       SHA-256, nothing missing and nothing extra.

import { createHash } from "node:crypto";
import { createReadStream, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

/** Every file people install or build on. `updater`: Tauri's own signature is needed too. */
export const expected = (version) => [
  { file: `Hearth-Suite_${version}_x64-offline_en-US.msi`, updater: true },
  { file: `Hearth-Suite_${version}_x64_en-US.msi`, updater: true },
  { file: `Hearth-Suite_${version}_x64-setup.exe`, updater: true },
  { file: `Hearth-Suite_${version}_aarch64.dmg` },
  { file: "Hearth-Suite.app.tar.gz", updater: true },
  { file: `Hearth-Suite_${version}_amd64.AppImage`, updater: true },
  { file: `Hearth-Suite_${version}_amd64.deb`, updater: true },
  { file: "libhearth_ffi.a" }, // iOS core
  { file: "libhearth_ffi.so" }, // Android core
];
/** How each platform was built; ci/desktop/rebuild.sh repeats the desktop ones. */
const INFO = ["linux", "windows", "macos", "ios", "android"].map((p) => `hearth-${p}.txt`);
const SIGNATURES = [".cosign.sig", ".cosign.pem"];

/** @param {string} file */
async function sha256(file) {
  const hash = createHash("sha256");
  for await (const chunk of createReadStream(file)) hash.update(chunk);
  return hash.digest("hex");
}

/**
 * The files of a release, and every reason why the directory is not one.
 * @param {{ dir: string, version: string }} input
 * @returns {Promise<{ files: string[], problems: string[] }>}
 */
export async function releaseFiles({ dir, version }) {
  const present = new Set(readdirSync(dir));
  const files = [];
  const problems = [];
  const need = (file, owner) => {
    if (present.has(file)) files.push(file);
    else problems.push(`${owner}: ${file} is missing`);
  };
  /** @param {string} file */
  const signed = async (file) => {
    need(file, "release");
    if (!present.has(file)) return;
    for (const suffix of [".sha256", ...SIGNATURES]) need(file + suffix, file);
    if (!present.has(`${file}.sha256`)) return;
    const [sum, name] = readFileSync(join(dir, `${file}.sha256`), "utf8")
      .trim()
      .split(/\s+\*?/);
    if (sum !== (await sha256(join(dir, file)))) problems.push(`${file}: its .sha256 is wrong`);
    if (name !== file) problems.push(`${file}: its .sha256 names "${name}"`);
  };
  for (const { file, updater } of expected(version)) {
    await signed(file);
    await signed(`${file}.cdx.json`);
    if (updater) need(`${file}.sig`, file);
  }
  for (const file of INFO) await signed(file);
  // An installer nobody expected is a mistake in this list or in the build, never left out silently.
  for (const file of present) {
    if (/\.(msi|exe|dmg|AppImage|deb|app\.tar\.gz)$/.test(file) && !files.includes(file)) {
      problems.push(`${file} is not a file of release ${version}`);
    }
  }
  return { files: files.sort(), problems };
}

/**
 * Compare local files with the assets GitHub holds.
 * @param {Map<string, string>} local file name to SHA-256
 * @param {{ name: string, state: string, digest: string | null }[]} assets
 */
export function compareAssets(local, assets) {
  const problems = [];
  const byName = new Map(assets.map((a) => [a.name, a]));
  for (const [name, sum] of local) {
    const asset = byName.get(name);
    if (!asset) problems.push(`${name} is not in the release`);
    else if (asset.state !== "uploaded") problems.push(`${name}: upload is ${asset.state}`);
    else if (asset.digest !== `sha256:${sum}`) {
      problems.push(`${name}: GitHub holds ${asset.digest}, expected sha256:${sum}`);
    }
  }
  for (const name of byName.keys()) {
    if (!local.has(name)) problems.push(`${name} is in the release but was not built`);
  }
  return problems;
}

async function main(argv) {
  const value = (flag) => {
    const at = argv.indexOf(flag);
    return at === -1 ? undefined : argv[at + 1];
  };
  const [command, dir, version] = [argv[0], value("--dir"), value("--version")];
  if (!["list", "compare"].includes(command) || !dir || !version) {
    console.error("usage: release-assets.mjs <list|compare> --dir D --version V [--assets JSON]");
    return 2;
  }
  const { files, problems } = await releaseFiles({ dir, version });
  if (command === "compare" && problems.length === 0) {
    const local = new Map();
    for (const file of [...files, "releases.json"]) local.set(file, await sha256(join(dir, file)));
    problems.push(...compareAssets(local, JSON.parse(readFileSync(value("--assets"), "utf8"))));
  }
  for (const problem of problems) console.error(`release-assets: ${problem}`);
  if (problems.length > 0) return 1;
  if (command === "list") console.log(files.join("\n"));
  else console.log(`release-assets: ${files.length + 1} files, all present and identical`);
  return 0;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  process.exitCode = await main(process.argv.slice(2));
}
