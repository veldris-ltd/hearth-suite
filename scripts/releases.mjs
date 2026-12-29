#!/usr/bin/env node
// Honest downloads for hearth-suite.app (P14.2, AC-SITE-3).
//
// The download page is generated from site/_data/releases.json. A platform is listed only when
// releases.json holds a signed artefact for it: a file with a SHA-256 and a Sigstore signature and
// certificate (ci/jobs/sign.sh writes <file>.cosign.sig and <file>.cosign.pem). Until then the page
// shows the Windows test programme and "coming soon", with no dates.
//
//   node scripts/releases.mjs check [releases.json]
//       every artefact, signature and certificate URL answers 200, and each artefact's SHA-256
//       and size match (run by ci/jobs/site-build.sh before the site is built)
//   node scripts/releases.mjs manifest --dir <release dir> --version <x.y.z> --base-url <url>
//       [--channel stable] [--out releases.json]
//       write releases.json from a signed release directory; refuses a file without its
//       .cosign.sig and .cosign.pem (run for every GitHub Release by ci/jobs/github-release.sh)

import { createHash } from "node:crypto";
import {
  createReadStream,
  existsSync,
  readdirSync,
  readFileSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { request as httpRequest } from "node:http";
import { request as httpsRequest } from "node:https";
import { basename, join } from "node:path";
import { pathToFileURL } from "node:url";

/** Platforms the download page lists, in page order, with what a visitor needs to run them. */
export const PLATFORMS = [
  { id: "windows", name: "Windows", needs: "Windows 11, 64-bit" },
  { id: "macos", name: "macOS", needs: "macOS 10.15 or later" },
  { id: "linux", name: "Linux", needs: "64-bit, with WebKitGTK 4.1" },
];

/** Installer kinds by file suffix. Updater bundles, checksums and signatures are not downloads. */
const KINDS = [
  { suffix: "_x64-offline_en-US.msi", platform: "windows", kind: "MSI, includes WebView2" },
  { suffix: ".msi", platform: "windows", kind: "MSI installer" },
  { suffix: "-setup.exe", platform: "windows", kind: "Setup program" },
  { suffix: ".dmg", platform: "macos", kind: "Disk image" },
  { suffix: ".AppImage", platform: "linux", kind: "AppImage" },
  { suffix: ".deb", platform: "linux", kind: "Debian package" },
];

const SEMVER = /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/;
const SHA256 = /^[0-9a-f]{64}$/;

const escapeHtml = (s) =>
  String(s)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");

function httpsUrl(value) {
  try {
    const url = new URL(value);
    return url.protocol === "https:" ? url : null;
  } catch {
    return null;
  }
}

/** The file name a URL serves, decoded. */
const urlFile = (url) => decodeURIComponent(url.pathname.split("/").pop() ?? "");

/**
 * Validate a parsed releases.json. Returns a list of problems; empty means valid.
 * @param {any} data
 */
export function validateReleases(data) {
  const problems = [];
  if (!data || typeof data !== "object") return ["releases.json is not an object"];
  if (data.schema !== 1) problems.push("schema must be 1");
  if (!Array.isArray(data.artefacts)) return [...problems, "artefacts must be an array"];
  if (data.artefacts.length > 0 && !SEMVER.test(data.version ?? "")) {
    problems.push(`version "${data.version}" is not a release version`);
  }
  const seen = new Set();
  data.artefacts.forEach((a, i) => {
    const at = `artefacts[${i}]${a?.file ? ` (${a.file})` : ""}`;
    if (!PLATFORMS.some((p) => p.id === a?.platform))
      problems.push(`${at}: unknown platform "${a?.platform}"`);
    const kind = KINDS.find((k) => a?.file?.endsWith(k.suffix));
    if (!kind) problems.push(`${at}: not an installer file name`);
    else if (kind.platform !== a.platform)
      problems.push(`${at}: ${kind.suffix} is not a ${a.platform} installer`);
    if (!Number.isInteger(a?.size) || a.size <= 0)
      problems.push(`${at}: size must be a positive integer`);
    if (!SHA256.test(a?.sha256 ?? ""))
      problems.push(`${at}: sha256 must be 64 lower-case hex digits`);
    const url = httpsUrl(a?.url);
    if (!url) problems.push(`${at}: url must be https`);
    else if (urlFile(url) !== a.file) problems.push(`${at}: url does not serve ${a.file}`);
    for (const [field, suffix] of [
      ["signature", ".cosign.sig"],
      ["certificate", ".cosign.pem"],
    ]) {
      const signed = httpsUrl(a?.[field]);
      if (!signed)
        problems.push(`${at}: ${field} must be an https URL (unsigned artefacts are not listed)`);
      else if (urlFile(signed) !== `${a.file}${suffix}`)
        problems.push(`${at}: ${field} must be ${a.file}${suffix}`);
    }
    if (seen.has(a?.file)) problems.push(`${at}: listed twice`);
    seen.add(a?.file);
  });
  return problems;
}

/** Read and validate releases.json; throws with every problem listed. */
export function loadReleases(file) {
  const data = JSON.parse(readFileSync(file, "utf8"));
  const problems = validateReleases(data);
  if (problems.length > 0) throw new Error(`${file}:\n  ${problems.join("\n  ")}`);
  return data;
}

const megabytes = (bytes) => `${(bytes / 1_000_000).toFixed(1)} MB`;

/**
 * The download table for the page: one row per listed artefact, and for a platform with none,
 * the test programme (Windows) or "coming soon". No dates anywhere.
 */
export function renderDownloads(data) {
  const rows = [];
  for (const platform of PLATFORMS) {
    const files = data.artefacts.filter((a) => a.platform === platform.id);
    if (files.length === 0) {
      const status =
        platform.id === "windows"
          ? 'Test programme: <a href="#test-programme">join the Windows test</a>'
          : "Coming soon";
      rows.push(
        `<tr data-platform="${platform.id}" data-status="${platform.id === "windows" ? "test-programme" : "coming-soon"}">`,
        `  <th scope="row">${platform.name}</th>`,
        `  <td colspan="3">${status}</td>`,
        `  <td>${escapeHtml(platform.needs)}</td>`,
        `</tr>`,
      );
      continue;
    }
    for (const a of files) {
      const kind = KINDS.find((k) => a.file.endsWith(k.suffix)).kind;
      rows.push(
        `<tr data-platform="${platform.id}" data-status="available">`,
        `  <th scope="row">${platform.name}</th>`,
        `  <td><a href="${escapeHtml(a.url)}">${escapeHtml(kind)}</a><br /><span class="muted">${escapeHtml(a.file)}, ${megabytes(a.size)}</span></td>`,
        `  <td><code class="hash">${a.sha256}</code></td>`,
        `  <td><a href="${escapeHtml(a.signature)}">Signature</a>, <a href="${escapeHtml(a.certificate)}">certificate</a></td>`,
        `  <td>${escapeHtml(platform.needs)}</td>`,
        `</tr>`,
      );
    }
  }
  const caption =
    data.artefacts.length > 0
      ? `Hearth Suite ${escapeHtml(data.version)}`
      : "Hearth Suite desktop downloads";
  return [
    `<div class="table-scroll" role="region" aria-label="Desktop downloads" tabindex="0">`,
    `  <table class="downloads">`,
    `    <caption>${caption}</caption>`,
    `    <thead>`,
    `      <tr>`,
    `        <th scope="col">Platform</th>`,
    `        <th scope="col">Download</th>`,
    `        <th scope="col">SHA-256</th>`,
    `        <th scope="col">Sigstore</th>`,
    `        <th scope="col">Requirements</th>`,
    `      </tr>`,
    `    </thead>`,
    `    <tbody>`,
    ...rows.map((r) => `      ${r}`),
    `    </tbody>`,
    `  </table>`,
    `</div>`,
  ].join("\n");
}

async function sha256File(file) {
  const hash = createHash("sha256");
  for await (const chunk of createReadStream(file)) hash.update(chunk);
  return hash.digest("hex");
}

/**
 * Build releases.json from a signed release directory. Throws if an installer lacks its Sigstore
 * signature or certificate, so an unsigned file can never be listed.
 */
export async function buildManifest({ dir, version, baseUrl, channel = "stable" }) {
  if (!SEMVER.test(version ?? ""))
    throw new Error(`--version "${version}" is not a release version`);
  const base = baseUrl.endsWith("/") ? baseUrl : `${baseUrl}/`;
  const artefacts = [];
  for (const file of readdirSync(dir).sort()) {
    const kind = KINDS.find((k) => file.endsWith(k.suffix));
    if (!kind) continue;
    for (const suffix of [".cosign.sig", ".cosign.pem"]) {
      if (!existsSync(join(dir, file + suffix)))
        throw new Error(`${file}: no ${file}${suffix}; it is not signed`);
    }
    const url = (name) => new URL(encodeURIComponent(name), base).href;
    artefacts.push({
      platform: kind.platform,
      file,
      size: statSync(join(dir, file)).size,
      sha256: await sha256File(join(dir, file)),
      url: url(file),
      signature: url(`${file}.cosign.sig`),
      certificate: url(`${file}.cosign.pem`),
    });
  }
  const data = { schema: 1, channel, version, artefacts };
  const problems = validateReleases(data);
  if (problems.length > 0) throw new Error(problems.join("\n"));
  return data;
}

/** GET a URL (following up to five redirects), hashing the body. */
function fetchHash(url, { ca, redirects = 5 } = {}) {
  return new Promise((resolve, reject) => {
    const target = new URL(url);
    const send = target.protocol === "https:" ? httpsRequest : httpRequest;
    const req = send(
      target,
      { ca, timeout: 60_000, headers: { "user-agent": "hearth-releases-check" } },
      (res) => {
        if (
          [301, 302, 303, 307, 308].includes(res.statusCode) &&
          res.headers.location &&
          redirects > 0
        ) {
          res.resume();
          resolve(
            fetchHash(new URL(res.headers.location, target).href, { ca, redirects: redirects - 1 }),
          );
          return;
        }
        const hash = createHash("sha256");
        let size = 0;
        res.on("data", (chunk) => {
          hash.update(chunk);
          size += chunk.length;
        });
        res.once("end", () =>
          resolve({ status: res.statusCode, sha256: hash.digest("hex"), size }),
        );
        res.once("error", reject);
      },
    );
    req.once("timeout", () => req.destroy(new Error(`${url}: timeout`)));
    req.once("error", reject);
    req.end();
  });
}

/**
 * Fetch every artefact, signature and certificate URL: each must answer 200 (after redirects),
 * and each artefact's SHA-256 and size must match. Returns a list of problems.
 */
export async function fetchLinks(artefacts, { ca } = {}) {
  const problems = [];
  for (const a of artefacts) {
    for (const [what, url] of [
      ["artefact", a.url],
      ["signature", a.signature],
      ["certificate", a.certificate],
    ]) {
      try {
        const got = await fetchHash(url, { ca });
        if (got.status !== 200) problems.push(`${a.file}: ${what} answered ${got.status}`);
        else if (what === "artefact" && got.sha256 !== a.sha256) {
          problems.push(`${a.file}: SHA-256 is ${got.sha256}, expected ${a.sha256}`);
        } else if (what === "artefact" && got.size !== a.size) {
          problems.push(`${a.file}: size is ${got.size}, expected ${a.size}`);
        }
      } catch (err) {
        problems.push(`${a.file}: ${what}: ${err.message}`);
      }
    }
  }
  return problems;
}

/** Validate releases.json, then check every link (AC-SITE-3). Empty means good. */
export async function checkReleases(data, options = {}) {
  const problems = validateReleases(data);
  return problems.length > 0 ? problems : fetchLinks(data.artefacts, options);
}

async function main(argv) {
  const value = (flag) => {
    const i = argv.indexOf(flag);
    return i === -1 ? undefined : argv[i + 1];
  };
  if (argv[0] === "check") {
    const file = argv[1] ?? new URL("../site/_data/releases.json", import.meta.url).pathname;
    const data = JSON.parse(readFileSync(file, "utf8"));
    const problems = await checkReleases(data);
    for (const p of problems) console.error(`releases: ${p}`);
    console.log(
      problems.length === 0
        ? `releases: ${data.artefacts.length} artefact(s) checked, every link 200 and every hash matches`
        : `releases: ${problems.length} problem(s)`,
    );
    return problems.length === 0 ? 0 : 1;
  }
  if (argv[0] === "manifest") {
    const data = await buildManifest({
      dir: value("--dir"),
      version: value("--version"),
      baseUrl: value("--base-url"),
      channel: value("--channel") ?? "stable",
    });
    const json = `${JSON.stringify(data, null, 2)}\n`;
    if (value("--out")) writeFileSync(value("--out"), json);
    else process.stdout.write(json);
    console.error(
      `releases: ${data.artefacts.length} signed artefact(s) from ${basename(value("--dir"))}`,
    );
    return 0;
  }
  console.error(
    "usage: releases.mjs check [releases.json] | manifest --dir D --version V --base-url U [--out F]",
  );
  return 2;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  process.exitCode = await main(process.argv.slice(2));
}
