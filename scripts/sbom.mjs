#!/usr/bin/env node
// One CycloneDX 1.6 SBOM per released file (P15.4, AC-CI-10): <file>.cdx.json beside each installer
// and core library in a directory.
//
//   node scripts/sbom.mjs <dir> --platform <linux|windows|macos|ios|android>
//                         [--appdir <AppDir>] [--model]
//
// Each lists what is inside that file, not what is in the repository:
//   Rust crates    the graph Cargo resolves for the platform's target, without build and test tools
//   npm packages   the production dependencies of the app's web layer
//   system files   --appdir: the shared libraries an AppImage carries, by Ubuntu package
//   the model      --model: Ember's GGUF, from models.lock, when it is bundled
//   WebView2       in the offline MSI
//
// The output depends only on the commit and the file: the time is SOURCE_DATE_EPOCH and the serial
// number is derived from the file's hash, so a rebuild gives the same SBOM.

import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import { basename, dirname, join } from "node:path";
import { pathToFileURL } from "node:url";

import { ROOT, workspaceVersion } from "./version.mjs";

const APP = { manifest: "apps/desktop/src-tauri/Cargo.toml", crate: "hearth-desktop" };
const CORE = { manifest: "Cargo.toml", crate: "hearth-ffi" };
const TARGETS = {
  linux: { ...APP, triple: "x86_64-unknown-linux-gnu", web: "@hearth/desktop" },
  windows: { ...APP, triple: "x86_64-pc-windows-msvc", web: "@hearth/desktop" },
  macos: { ...APP, triple: "aarch64-apple-darwin", web: "@hearth/desktop" },
  ios: { ...CORE, triple: "aarch64-apple-ios" },
  android: { ...CORE, triple: "aarch64-linux-android" },
};
/** The files that get an SBOM: whatever a user or integrator installs. */
const RELEASED = /\.(msi|exe|dmg|AppImage|deb|app\.tar\.gz)$|^libhearth_ffi\./;
const OWN = { supplier: { name: "Veldris Ltd." } };

const run = (command, args, options = {}) =>
  execFileSync(command, args, {
    cwd: ROOT,
    encoding: "utf8",
    maxBuffer: 256 * 1024 * 1024,
    stdio: ["ignore", "pipe", "inherit"],
    ...options,
  });

const licences = (expression) =>
  expression ? { licenses: [{ expression: expression.replaceAll("/", " OR ") }] } : {};
const sha256 = (hex) => ({ hashes: [{ alg: "SHA-256", content: hex }] });

/** The value of a top-level `name = "value"` line. */
function tomlString(text, name) {
  const start = `${name} = "`;
  const line = text.split("\n").find((l) => l.startsWith(start));
  return line?.slice(start.length).split('"')[0];
}

/** Checksums by "name@version" from a Cargo.lock. */
export function lockChecksums(lock) {
  const sums = new Map();
  for (const block of lock.split("[[package]]").slice(1)) {
    const field = (name) => tomlString(block, name);
    if (field("checksum")) sums.set(`${field("name")}@${field("version")}`, field("checksum"));
  }
  return sums;
}

/** Components for every crate that `root` links, from `cargo metadata` output. */
export function crateComponents(metadata, root, checksums) {
  const nodes = new Map(metadata.resolve.nodes.map((n) => [n.id, n]));
  const packages = new Map(metadata.packages.map((p) => [p.id, p]));
  const start = metadata.packages.find((p) => p.name === root && p.source === null);
  if (!start) throw new Error(`no crate ${root}`);
  const seen = new Set([start.id]);
  for (const id of seen) {
    for (const dep of nodes.get(id).deps) {
      if (dep.dep_kinds.some((k) => k.kind === null)) seen.add(dep.pkg);
    }
  }
  seen.delete(start.id);
  return [...seen].map((id) => {
    const { name, version, license, source } = packages.get(id);
    const purl = `pkg:cargo/${name}@${version}`;
    const sum = checksums.get(`${name}@${version}`);
    return {
      type: "library",
      "bom-ref": purl,
      ...(source === null ? OWN : {}),
      name,
      version,
      ...(sum ? sha256(sum) : {}),
      ...licences(license),
      purl,
    };
  });
}

/** Components for the npm packages `root` ships, from `pnpm list -r --prod --json`. */
export function npmComponents(projects, root, licenceOf) {
  const byPath = new Map(projects.map((p) => [p.path, p]));
  const found = new Map();
  const visited = new Set();
  const add = (name, version, path, own) => {
    const purl = `pkg:npm/${name.replace("@", "%40")}@${version}`;
    found.set(purl, {
      type: "library",
      "bom-ref": purl,
      ...(own ? OWN : {}),
      name,
      version,
      ...licences(licenceOf(path)),
      purl,
    });
  };
  const walk = (dependencies = {}) => {
    for (const [name, dep] of Object.entries(dependencies)) {
      if (dep.version.startsWith("link:")) {
        const project = byPath.get(dep.path);
        if (!project) throw new Error(`pnpm list has no project at ${dep.path}`);
        if (visited.has(dep.path)) continue;
        visited.add(dep.path);
        add(project.name, project.version, dep.path, true);
        walk(project.dependencies);
      } else {
        add(name, dep.version, dep.path, false);
        walk(dep.dependencies);
      }
    }
  };
  const start = projects.find((p) => p.name === root);
  if (!start) throw new Error(`no npm project ${root}`);
  walk(start.dependencies);
  return [...found.values()];
}

/** Ubuntu packages behind the shared libraries in an AppDir. */
export function systemComponents(appdir, query = dpkgOwner) {
  const found = new Map();
  for (const entry of readdirSync(join(appdir, "usr/lib"), { recursive: true })) {
    const file = basename(entry);
    if (!/\.so(\.|$)/.test(file)) continue;
    const owner = query(file);
    const key = owner ? `${owner.name}@${owner.version}` : file;
    if (found.has(key)) continue;
    const purl =
      owner && `pkg:deb/ubuntu/${owner.name}@${encodeURIComponent(owner.version)}?arch=amd64`;
    found.set(key, {
      type: owner ? "library" : "file",
      "bom-ref": purl ?? `file:${file}`,
      name: owner?.name ?? file,
      ...(owner ? { version: owner.version, purl } : {}),
    });
  }
  return [...found.values()];
}

function dpkgOwner(file) {
  let lines;
  try {
    lines = run("dpkg-query", ["-S", `*/${file}`], { stdio: ["ignore", "pipe", "ignore"] });
  } catch {
    return null; // not from a package
  }
  const name = lines.split("\n")[0].split(": ")[0].split(",")[0];
  const [pkg, version] = run("dpkg-query", ["-W", "-f=${Package} ${Version}", name]).split(" ");
  return { name: pkg, version };
}

function modelComponent(lock) {
  const field = (name) => tomlString(lock, name);
  return {
    type: "machine-learning-model",
    "bom-ref": `model:${field("file")}`,
    name: field("name"),
    ...sha256(field("sha256")),
    ...licences(field("licence")),
    externalReferences: [{ type: "distribution", url: field("source") }],
  };
}

/** The SBOM of one file. */
export function sbom({ file, digest, version, epoch, components }) {
  const id = createHash("sha256").update(`${file}\n${digest}`).digest("hex");
  // A version 8 (custom) UUID: stable for the same file, different for any other.
  const uuid = [
    id.slice(0, 8),
    id.slice(8, 12),
    `8${id.slice(13, 16)}`,
    `8${id.slice(17, 20)}`,
    id.slice(20, 32),
  ];
  const ref = `file:${file}`;
  const sorted = [...new Map(components.map((c) => [c["bom-ref"], c])).values()].sort((a, b) =>
    a["bom-ref"] < b["bom-ref"] ? -1 : 1,
  );
  return {
    $schema: "http://cyclonedx.org/schema/bom-1.6.schema.json",
    bomFormat: "CycloneDX",
    specVersion: "1.6",
    serialNumber: `urn:uuid:${uuid.join("-")}`,
    version: 1,
    metadata: {
      timestamp: new Date(epoch * 1000).toISOString(),
      component: {
        type: "application",
        "bom-ref": ref,
        ...OWN,
        name: file,
        version,
        ...sha256(digest),
      },
    },
    components: sorted,
    dependencies: [{ ref, dependsOn: sorted.map((c) => c["bom-ref"]) }],
  };
}

function main(argv) {
  const [dir] = argv;
  const option = (name) => (argv.includes(name) ? argv[argv.indexOf(name) + 1] : undefined);
  const target = TARGETS[option("--platform")];
  if (!dir || !target) {
    console.error(
      "usage: sbom.mjs <dir> --platform <linux|windows|macos|ios|android> [--appdir <dir>] [--model]",
    );
    return 2;
  }
  const files = readdirSync(dir).filter((f) => RELEASED.test(f) && !f.endsWith(".cdx.json"));
  if (files.length === 0) throw new Error(`nothing to describe in ${dir}`);

  const metadata = JSON.parse(
    run("cargo", [
      "metadata",
      "--manifest-path",
      target.manifest,
      "--locked",
      "--format-version",
      "1",
      "--filter-platform",
      target.triple,
    ]),
  );
  const lock = readFileSync(join(ROOT, dirname(target.manifest), "Cargo.lock"), "utf8");
  const shared = crateComponents(metadata, target.crate, lockChecksums(lock));
  if (target.web) {
    const pnpm = process.platform === "win32" ? "pnpm.cmd" : "pnpm";
    const list = run(pnpm, ["list", "-r", "--prod", "--json", "--depth", "Infinity"], {
      shell: process.platform === "win32",
    });
    const licenceOf = (path) =>
      JSON.parse(readFileSync(join(path, "package.json"), "utf8")).license;
    shared.push(...npmComponents(JSON.parse(list), target.web, licenceOf));
  }
  if (argv.includes("--model")) {
    shared.push(
      modelComponent(
        readFileSync(join(ROOT, "apps/desktop/src-tauri/resources/models/models.lock"), "utf8"),
      ),
    );
  }
  const appdir = option("--appdir");
  const system = appdir ? systemComponents(appdir) : [];
  const epoch = Number(process.env.SOURCE_DATE_EPOCH || run("git", ["log", "-1", "--format=%ct"]));
  const version = process.env.HEARTH_APP_VERSION || workspaceVersion();
  for (const file of files) {
    const extra = [];
    if (file.endsWith(".AppImage")) {
      if (!appdir) throw new Error(`${file}: --appdir is needed to list its system libraries`);
      extra.push(...system);
    }
    if (file.includes("-offline_")) {
      extra.push({
        type: "application",
        "bom-ref": "webview2",
        supplier: { name: "Microsoft Corporation" },
        name: "Microsoft Edge WebView2 Runtime (offline installer)",
      });
    }
    const digest = createHash("sha256")
      .update(readFileSync(join(dir, file)))
      .digest("hex");
    const bom = sbom({ file, digest, version, epoch, components: [...shared, ...extra] });
    writeFileSync(join(dir, `${file}.cdx.json`), `${JSON.stringify(bom, null, 1)}\n`);
    console.log(`sbom: ${file}: ${bom.components.length} components`);
  }
  return 0;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  process.exitCode = main(process.argv.slice(2));
}
