// AC-CI-9 and AC-CI-10: reproducible installers, one SBOM per file, and attestations (P15.4). The
// real comparison is the `rebuild` job; here the scripts are shown to catch what they should.
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

import { parse } from "yaml";

import {
  crateComponents,
  lockChecksums,
  npmComponents,
  sbom,
  systemComponents,
} from "../../scripts/sbom.mjs";

const root = fileURLToPath(new URL("../..", import.meta.url));
const read = (path) => readFileSync(join(root, path), "utf8");
const posixOnly = { skip: process.platform === "win32" && "runs on Linux and macOS" };
const temp = () => mkdtempSync(join(tmpdir(), "hearth-ci9-"));

function script(dir, name, body) {
  const file = join(dir, name);
  writeFileSync(file, `#!/usr/bin/env bash\n${body}\n`);
  chmodSync(file, 0o755);
  return file;
}

// ---- AC-CI-9: rebuild.sh -------------------------------------------------------------------------
const commit = execFileSync("git", ["rev-parse", "HEAD"], { cwd: root, encoding: "utf8" }).trim();
/** Stands in for package.sh: writes its settings into the installer, so a lost one shows. */
const BUILD = `mkdir -p dist
printf '%s\\n' "$(node scripts/version.mjs build)" "$HEARTH_UPDATE_URL" "$SOURCE_DATE_EPOCH" > dist/Hearth_amd64.deb
printf '%s\\n' "app-sha256=abc" > "dist/hearth-$1.txt"`;

function rebuild(platform, { deb, info = {} }) {
  const first = temp();
  const buildDir = join(temp(), "work/hearth-app");
  const lines = {
    commit,
    "build-dir": buildDir,
    "app-sha256": "abc",
    HEARTH_APP_VERSION: "1.0.0-beta.57",
    SOURCE_DATE_EPOCH: "1700000000",
    HEARTH_UPDATE_URL: "https://updates.test",
    ...info,
  };
  const text = Object.entries(lines).map(([key, value]) => `${key}=${value}`);
  writeFileSync(
    join(first, `hearth-${platform}.txt`),
    [`hearth ${platform}`, ...text, ""].join("\n"),
  );
  writeFileSync(join(first, "Hearth_amd64.deb"), deb);
  const { status, stdout, stderr } = spawnSync("ci/desktop/rebuild.sh", [platform, first], {
    cwd: root,
    encoding: "utf8",
    env: {
      PATH: process.env.PATH,
      HOME: process.env.HOME,
      TMPDIR: temp(),
      HEARTH_PACKAGE_SCRIPT: script(temp(), "package.sh", BUILD),
    },
  });
  return { status, output: stdout + stderr };
}
const SAME = "1.0.0-beta.57\nhttps://updates.test\n1700000000\n";

test(
  "ac_ci_9: a rebuild repeats the version and settings, and passes when equal",
  posixOnly,
  () => {
    const { status, output } = rebuild("linux", { deb: SAME });
    assert.equal(status, 0, output);
    assert.match(output, /identical: Hearth_amd64\.deb/);
    const release = rebuild("linux", {
      deb: SAME.replace("-beta.57", ""),
      info: { HEARTH_APP_VERSION: "1.0.0" },
    });
    assert.equal(release.status, 0, release.output);
  },
);

test("ac_ci_9: a differing Linux file fails, and is only reported elsewhere", posixOnly, () => {
  const linux = rebuild("linux", { deb: "other" });
  assert.equal(linux.status, 1);
  assert.match(linux.output, /differs: Hearth_amd64\.deb/);
  const mac = rebuild("macos", { deb: "other" });
  assert.equal(mac.status, 0, mac.output);
  assert.match(mac.output, /differs: Hearth_amd64\.deb/);
  const app = rebuild("linux", { deb: SAME, info: { "app-sha256": "def" } });
  assert.match(app.output, /differs: app before signing/);
  assert.equal(app.status, 1);
});

test("ac_ci_9: a rebuild elsewhere than at the first build's path is refused", posixOnly, () => {
  const { status, output } = rebuild("linux", { deb: SAME, info: { "build-dir": temp() } });
  assert.equal(status, 1);
  assert.match(output, /which cannot be created here/);
});

test("ac_ci_9: files of another commit are refused", posixOnly, () => {
  const { status, output } = rebuild("linux", { deb: SAME, info: { commit: "0".repeat(40) } });
  assert.equal(status, 1);
  assert.match(output, /were built from 0{40}/);
});

test("ac_ci_9: everything shipped is built with the reproducible settings", () => {
  for (const file of [
    "ci/desktop/package.sh",
    "ci/jobs/mobile-core.sh",
    "ci/jobs/reproducible.sh",
  ]) {
    assert.match(read(file), /source ci\/desktop\/reproducible-env\.sh/, file);
  }
});

test("ac_ci_9: nothing is signed before the rebuild has matched", () => {
  const { jobs } = parse(read(".github/workflows/ci.yml"));
  assert.deepEqual(jobs.sign.needs, ["build", "rebuild"]);
  assert.equal(jobs.rebuild.if, jobs.build.if);
  assert.equal(jobs.rebuild.environment, undefined, "the rebuild needs no secret");
});

const debOnly = {
  skip: spawnSync("dpkg-deb", ["--version"]).error && "needs dpkg-deb (Debian and Ubuntu)",
};
test(
  "ac_ci_9: a .deb built at another time comes out the same, contents unchanged",
  debOnly,
  () => {
    const [first, second] = [1600000000, 1700000000].map((time) => {
      const dir = temp();
      mkdirSync(join(dir, "root/DEBIAN"), { recursive: true });
      mkdirSync(join(dir, "root/usr/bin"), { recursive: true });
      const control =
        "Package: hearth\nVersion: 1.0.0\nArchitecture: amd64\nMaintainer: Veldris Ltd.\nDescription: x\n";
      writeFileSync(join(dir, "root/DEBIAN/control"), control);
      script(join(dir, "root/usr/bin"), "hearth", "echo hello");
      const env = { ...process.env, SOURCE_DATE_EPOCH: String(time) };
      execFileSync("find", [join(dir, "root"), "-exec", "touch", "-d", `@${time}`, "{}", "+"]);
      execFileSync("dpkg-deb", ["-b", join(dir, "root"), join(dir, "a.deb")], {
        env,
        stdio: "ignore",
      });
      const before = readFileSync(join(dir, "a.deb"));
      env.SOURCE_DATE_EPOCH = "1798502549";
      execFileSync("ci/desktop/normalise-deb.sh", [join(dir, "a.deb")], { cwd: root, env });
      const out = join(dir, "out");
      execFileSync("dpkg-deb", ["-R", join(dir, "a.deb"), out]);
      execFileSync("diff", ["-r", join(dir, "root"), out]);
      return { before, after: readFileSync(join(dir, "a.deb")) };
    });
    assert.ok(!first.before.equals(second.before), "the inputs differ");
    assert.ok(first.after.equals(second.after));
  },
);

// ---- AC-CI-10: SBOMs -----------------------------------------------------------------------------
test("ac_ci_10: an SBOM lists linked crates with checksums, not build tools", () => {
  const registry = "registry+https://github.com/rust-lang/crates.io-index";
  const pkg = (name, source = registry) => ({
    id: name,
    name,
    version: "1.0.0",
    license: "MIT/Apache-2.0",
    source,
  });
  const dep = (name, kind) => ({ pkg: name, dep_kinds: [{ kind }] });
  const metadata = {
    packages: [pkg("app", null), pkg("core", null), pkg("serde"), pkg("cc"), pkg("proptest")],
    resolve: {
      nodes: [
        { id: "app", deps: [dep("core", null), dep("cc", "build"), dep("proptest", "dev")] },
        { id: "core", deps: [dep("serde", null)] },
        ...["serde", "cc", "proptest"].map((id) => ({ id, deps: [] })),
      ],
    },
  };
  const sums = lockChecksums(`[[package]]\nname = "serde"\nversion = "1.0.0"\nchecksum = "ab12"\n`);
  const found = crateComponents(metadata, "app", sums);
  assert.deepEqual(
    found.map((c) => c.purl),
    ["pkg:cargo/core@1.0.0", "pkg:cargo/serde@1.0.0"],
  );
  assert.deepEqual(found[1].hashes, [{ alg: "SHA-256", content: "ab12" }]);
  assert.deepEqual(found[1].licenses, [{ expression: "MIT OR Apache-2.0" }]);
});

test("ac_ci_10: an SBOM follows workspace packages to what they ship", () => {
  const lib = { version: "2.0.0", path: "/n/lib" };
  const projects = [
    {
      name: "@hearth/desktop",
      path: "/a",
      dependencies: { "@hearth/x": { version: "link:../x", path: "/x" } },
    },
    { name: "@hearth/x", version: "1.0.0", path: "/x", dependencies: { "@s/lib": lib } },
  ];
  const purls = npmComponents(projects, "@hearth/desktop", () => "MIT").map((c) => c.purl);
  assert.deepEqual(purls, ["pkg:npm/%40hearth/x@1.0.0", "pkg:npm/%40s/lib@2.0.0"]);
});

test("ac_ci_10: an AppImage's SBOM names the system packages it carries", () => {
  const appdir = temp();
  mkdirSync(join(appdir, "usr/lib/gtk"), { recursive: true });
  for (const f of ["libwebkit.so.0", "gtk/libother.so", "notes.txt"]) {
    writeFileSync(join(appdir, "usr/lib", f), "");
  }
  const owner = (file) =>
    file === "libwebkit.so.0" ? { name: "libwebkit", version: "2.1-0ubuntu1" } : null;
  const found = systemComponents(appdir, owner).map((c) => c["bom-ref"]);
  assert.deepEqual(found.sort(), [
    "file:libother.so",
    "pkg:deb/ubuntu/libwebkit@2.1-0ubuntu1?arch=amd64",
  ]);
});

test("ac_ci_10: the same file gives the same SBOM, another file another one", () => {
  const input = {
    file: "a.deb",
    digest: "0f",
    version: "1.0.0",
    epoch: 1700000000,
    components: [],
  };
  assert.deepEqual(sbom(input), sbom(input));
  assert.match(
    sbom(input).serialNumber,
    /^urn:uuid:[0-9a-f]{8}-[0-9a-f]{4}-8[0-9a-f]{3}-8[0-9a-f]{3}-[0-9a-f]{12}$/,
  );
  assert.notEqual(sbom(input).serialNumber, sbom({ ...input, digest: "10" }).serialNumber);
});

// ---- AC-CI-10: attestations ----------------------------------------------------------------------
test("ac_ci_10: every released file is attested with its own SBOM", () => {
  const { attest } = parse(read(".github/workflows/ci.yml")).jobs;
  const inputs = attest.steps.map((s) => s.with).filter((w) => w["subject-path"]);
  assert.deepEqual(inputs, [
    { "subject-path": "release/${{ matrix.file }}" },
    {
      "subject-path": "release/${{ matrix.file }}",
      "sbom-path": "release/${{ matrix.file }}.cdx.json",
    },
  ]);
});

test("ac_ci_10: the check needs both attestations for every file", posixOnly, () => {
  const dir = temp();
  for (const f of ["a b.msi", "c.deb"]) writeFileSync(join(dir, f), "x");
  const verify = (gh, target = dir) => {
    const bin = temp();
    script(bin, "gh", gh);
    return spawnSync("scripts/verify-attestations.sh", [target], {
      cwd: root,
      encoding: "utf8",
      env: { PATH: `${bin}${delimiter}${process.env.PATH}` },
    });
  };
  const good = verify("exit 0");
  assert.equal(good.status, 0, good.stderr);
  assert.equal(good.stdout.match(/^ok: /gm).length, 4);
  const noSbom = verify('case "$*" in *c.deb*cyclonedx*) exit 1 ;; esac');
  assert.equal(noSbom.status, 1);
  assert.match(noSbom.stderr, /FAILED: c\.deb https:\/\/cyclonedx\.org\/bom/);
  assert.equal(verify("exit 0", temp()).status, 1, "an empty folder is not a pass");
});
