// AC-LAUNCH-8: the GitHub Release of a tag lists every expected file and every checksum matches
// (P15.5). The release job runs here against a stand-in for GitHub's API and download host.
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { createHash } from "node:crypto";
import {
  cpSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";
import { after, test } from "node:test";
import { fileURLToPath } from "node:url";

import { compareAssets, expected, releaseFiles } from "../../scripts/release-assets.mjs";
import { workspaceVersion } from "../../scripts/version.mjs";

const root = fileURLToPath(new URL("../..", import.meta.url));
const posixOnly = { skip: process.platform === "win32" && "the release job runs on Linux" };
const version = workspaceVersion();
const work = mkdtempSync(join(tmpdir(), "hearth-release-"));
after(() => rmSync(work, { recursive: true, force: true }));
const hash = (data) => createHash("sha256").update(data).digest("hex");

let count = 0;
/** A signed release as the sign job leaves it, with the feed's metadata among the files. */
function signedRelease() {
  const dir = join(work, `r${count++}`);
  mkdirSync(dir);
  const signed = (file, text = `contents of ${file}`) => {
    writeFileSync(join(dir, file), text);
    writeFileSync(join(dir, `${file}.sha256`), `${hash(text)}  ${file}\n`);
    for (const suffix of [".cosign.sig", ".cosign.pem"])
      writeFileSync(join(dir, file + suffix), "s");
  };
  for (const { file, updater } of expected(version)) {
    signed(file);
    signed(`${file}.cdx.json`, "{}");
    if (updater) writeFileSync(join(dir, `${file}.sig`), "sig");
  }
  for (const p of ["linux", "windows", "macos", "ios", "android"]) signed(`hearth-${p}.txt`);
  for (const file of ["targets.json", "latest.json"]) writeFileSync(join(dir, file), "{}");
  return dir;
}

test("ac_launch_8: a complete signed release passes, without the feed's metadata", async () => {
  const { files, problems } = await releaseFiles({ dir: signedRelease(), version });
  assert.deepEqual(problems, []);
  assert.ok(files.includes(`Hearth-Suite_${version}_amd64.deb.cdx.json.cosign.sig`));
  assert.ok(!files.includes("targets.json") && !files.includes("latest.json"));
  // GitHub renames an asset whose name holds anything else, and links and checksums would break.
  for (const file of files) assert.match(file, /^[A-Za-z0-9._-]+$/);
});

test("ac_launch_8: each missing, wrong or unexpected file is named", async () => {
  const msi = `Hearth-Suite_${version}_x64_en-US.msi`;
  for (const [change, message] of [
    [(d) => rmSync(join(d, msi)), /en-US\.msi is missing/],
    [(d) => rmSync(join(d, `${msi}.sha256`)), /msi\.sha256 is missing/],
    [(d) => rmSync(join(d, `${msi}.cosign.pem`)), /cosign\.pem is missing/],
    [(d) => rmSync(join(d, `${msi}.sig`)), /msi\.sig is missing/],
    [(d) => rmSync(join(d, `${msi}.cdx.json`)), /cdx\.json is missing/],
    [(d) => rmSync(join(d, "hearth-macos.txt")), /hearth-macos\.txt is missing/],
    [(d) => writeFileSync(join(d, msi), "changed"), /its \.sha256 is wrong/],
    [(d) => writeFileSync(join(d, "Hearth-Suite_9.9.9_amd64.deb"), "x"), /not a file of release/],
  ]) {
    const dir = signedRelease();
    change(dir);
    const { problems } = await releaseFiles({ dir, version });
    assert.match(problems.join("\n"), message);
  }
});

test("ac_launch_8: a difference from what GitHub holds is named", () => {
  const local = new Map([["a", "1"]]);
  const asset = { name: "a", state: "uploaded", digest: "sha256:1" };
  assert.deepEqual(compareAssets(local, [asset]), []);
  assert.match(compareAssets(local, [])[0], /a is not in the release/);
  assert.match(compareAssets(local, [{ ...asset, digest: "sha256:2" }])[0], /GitHub holds/);
  assert.match(compareAssets(local, [{ ...asset, state: "starter" }])[0], /upload is starter/);
  assert.match(compareAssets(local, [asset, { ...asset, name: "b" }])[0], /was not built/);
});

/** What the job needs of the repository, with a changelog that has this version's entry. */
function checkout({ notes = true } = {}) {
  const dir = mkdtempSync(join(work, "repo-"));
  for (const file of [
    "Cargo.toml",
    "ci/lib.sh",
    "ci/jobs/github-release.sh",
    ...["version", "releases", "release-assets", "release-notes"].map((n) => `scripts/${n}.mjs`),
  ]) {
    cpSync(join(root, file), join(dir, file));
  }
  const entry = notes
    ? `## [${version}] - 2027-01-01\n\n### Added\n\n- The first release.\n\n[${version}]: https://example.org/\n`
    : "";
  writeFileSync(join(dir, "CHANGELOG.md"), `# Changelog\n\n## [Unreleased]\n\n${entry}`);
  return dir;
}

/** Run ci/jobs/github-release.sh against stand-ins; `state` is what GitHub holds. */
async function release({ dir, state, corrupt, notes }) {
  const box = mkdtempSync(join(work, "box-"));
  const store = join(box, "store");
  mkdirSync(store);
  const file = join(box, "state.json");
  writeFileSync(file, JSON.stringify(state ?? { releases: [], assets: [] }));
  // `gh`, as far as the job uses it. jq runs the job's own filters.
  writeFileSync(
    join(box, "gh"),
    `#!/usr/bin/env node
const fs = require("fs"), path = require("path"), cp = require("child_process"), crypto = require("crypto");
const file = ${JSON.stringify(file)}, store = ${JSON.stringify(store)};
const s = JSON.parse(fs.readFileSync(file, "utf8"));
const args = process.argv.slice(2);
const save = () => fs.writeFileSync(file, JSON.stringify(s));
const field = (name) => { const f = args.find((a) => a.startsWith(name + "=")); return f && f.slice(name.length + 1); };
if (args[0] === "release" && args[1] === "upload") {
  const release = s.releases.find((r) => r.tag_name === args[2]);
  if (!release || !release.draft || !args.includes("--clobber")) process.exit(1);
  for (const f of args.slice(3).filter((a) => a.startsWith("/"))) {
    const name = path.basename(f), data = fs.readFileSync(f);
    fs.writeFileSync(path.join(store, name), data);
    s.assets = s.assets.filter((a) => a.name !== name);
    const digest = "sha256:" + crypto.createHash("sha256").update(name === ${JSON.stringify(corrupt ?? "")} ? "bad" : data).digest("hex");
    s.assets.push({ name, state: "uploaded", digest });
  }
  save();
} else if (args.includes("POST")) {
  s.releases.push({ id: 7, tag_name: field("tag_name"), draft: field("draft") === "true", body: fs.readFileSync(field("body").slice(1), "utf8") });
  save();
} else if (args.includes("PATCH")) {
  s.releases[0].draft = field("draft") === "true";
  save();
} else if (args.some((a) => a.includes("/assets?"))) {
  console.log(JSON.stringify([s.assets.slice(0, 100), s.assets.slice(100)]));
} else {
  process.stdout.write(cp.execFileSync("jq", ["-r", args[args.indexOf("--jq") + 1]], { input: JSON.stringify(s.releases) }));
}
`,
    { mode: 0o755 },
  );
  const server = createServer((req, res) => {
    const path = join(store, basename(decodeURIComponent(req.url)));
    if (existsSync(path)) res.end(readFileSync(path));
    else res.writeHead(404).end();
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  // Downloads go to the stand-in instead of github.com.
  const preload = join(box, "preload.mjs");
  writeFileSync(
    preload,
    `import http from "node:http"; import https from "node:https"; import { syncBuiltinESMExports } from "node:module";
https.request = (url, options, cb) => http.request(new URL("http://127.0.0.1:${server.address().port}" + url.pathname), { timeout: 5000 }, cb);
syncBuiltinESMExports();
`,
  );
  const result = await new Promise((done) => {
    execFile(
      "bash",
      ["ci/jobs/github-release.sh", dir],
      {
        cwd: checkout({ notes }),
        env: {
          PATH: `${box}:${process.env.PATH}`,
          TMPDIR: box,
          RUNNER_TEMP: box,
          NODE_OPTIONS: `--import=${preload}`,
          GITHUB_REPOSITORY: "veldris-ltd/hearth-suite",
          GITHUB_REF_TYPE: "tag",
          GITHUB_REF_NAME: `v${version}`,
        },
      },
      (error, stdout, stderr) => done({ status: error ? error.code : 0, output: stdout + stderr }),
    );
  });
  server.close();
  return { ...result, state: JSON.parse(readFileSync(file, "utf8")), box };
}

test(
  "ac_launch_8: the job publishes every file, then checks it as a visitor",
  posixOnly,
  async () => {
    const dir = signedRelease();
    const { status, output, state } = await release({ dir });
    assert.equal(status, 0, output);
    assert.equal(state.releases.length, 1);
    assert.equal(state.releases[0].draft, false);
    assert.match(state.releases[0].body, /The first release\./);
    assert.match(
      state.releases[0].body,
      /gh attestation verify <file> --repo veldris-ltd\/hearth-suite/,
    );
    const { files } = await releaseFiles({ dir, version });
    assert.deepEqual(state.assets.map((a) => a.name).sort(), [...files, "releases.json"].sort());
    const page = JSON.parse(readFileSync(join(dir, "releases.json"), "utf8"));
    assert.equal(page.artefacts.length, 6);
    assert.ok(
      page.artefacts.every((a) =>
        a.url.startsWith(
          `https://github.com/veldris-ltd/hearth-suite/releases/download/v${version}/Hearth-Suite_`,
        ),
      ),
    );
  },
);

test(
  "ac_launch_8: a bad upload stays a draft, and running again completes it",
  posixOnly,
  async () => {
    const dir = signedRelease();
    const bad = await release({ dir, corrupt: `Hearth-Suite_${version}_amd64.deb` });
    assert.equal(bad.status, 1, bad.output);
    assert.match(bad.output, /amd64\.deb: GitHub holds/);
    assert.equal(bad.state.releases[0].draft, true, "nobody sees it");
    const again = await release({ dir, state: bad.state });
    assert.equal(again.status, 0, again.output);
    assert.equal(again.state.releases.length, 1);
    assert.equal(again.state.releases[0].draft, false);
  },
);

test("ac_launch_8: an incomplete release never reaches GitHub", posixOnly, async () => {
  const dir = signedRelease();
  rmSync(join(dir, `Hearth-Suite_${version}_aarch64.dmg`));
  const { status, state } = await release({ dir });
  assert.equal(status, 1);
  assert.deepEqual(state.releases, []);
});

test("ac_launch_8: a version without release notes is not released", posixOnly, async () => {
  const { status, output, state } = await release({ dir: signedRelease(), notes: false });
  assert.equal(status, 1);
  assert.match(output, /no entry for/);
  assert.deepEqual(state.releases, []);
});
