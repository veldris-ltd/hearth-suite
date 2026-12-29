// AC-DESK-4, AC-DESK-5, AC-DESK-6, AC-CI-3: signing that fails closed (P15.2). The signatures
// themselves are checked on the release runners by ci/desktop/verify-signatures.sh and
// ci/jobs/sign.sh; these tests check those gates.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  chmodSync,
  copyFileSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { basename, delimiter, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../..", import.meta.url));
const windows = process.platform === "win32";
const posixOnly = { skip: windows && "bash stand-ins; covered on Linux and macOS" };

/** Run a repository script with only the given environment. */
function bash(script, args, env = {}, path = process.env.PATH) {
  const base = { PATH: path, HOME: process.env.HOME, TMPDIR: tmpdir() };
  const run = spawnSync("bash", [join(root, script), ...args], {
    cwd: root,
    encoding: "utf8",
    env: { ...base, ...env },
  });
  return { status: run.status, output: run.stdout + run.stderr };
}

/** A directory of commands that record their arguments; `body` decides what each does. */
function standIns(commands) {
  const dir = mkdtempSync(join(tmpdir(), "hearth-bin-"));
  for (const [name, body] of Object.entries(commands)) {
    writeFileSync(
      join(dir, name),
      `#!/usr/bin/env bash\necho "$(basename "$0") $*" >> "${dir}/log"\n${body}\n`,
    );
    chmodSync(join(dir, name), 0o755);
  }
  return {
    path: `${dir}${delimiter}${process.env.PATH}`,
    log: () => readFileSync(join(dir, "log"), "utf8"),
  };
}

function distWith(...names) {
  const dir = mkdtempSync(join(tmpdir(), "hearth-dist-"));
  for (const name of names) writeFileSync(join(dir, name), name);
  return dir;
}

// ---- package.sh: a release build never falls back to unsigned --------------------------------
test("a release build without its signing material stops before building", posixOnly, () => {
  const apple = [
    "CERTIFICATE",
    "CERTIFICATE_PASSWORD",
    "SIGNING_IDENTITY",
    "ID",
    "PASSWORD",
    "TEAM_ID",
  ];
  const all = Object.fromEntries(apple.map((name) => [`APPLE_${name}`, "x"]));
  const required = { HEARTH_SIGNING_REQUIRED: "true" };
  const key = { TAURI_SIGNING_PRIVATE_KEY: "x" };
  const refuses = (platform, env, name) => {
    const { status, output } = bash("ci/desktop/package.sh", [platform, "bundle"], env);
    assert.equal(status, 1, output);
    assert.match(output, new RegExp(`a signed release needs ${name}`));
  };
  refuses("linux", required, "TAURI_SIGNING_PRIVATE_KEY");
  refuses("windows", { ...required, ...key }, "HEARTH_WIN_SIGN_MODE=production");
  refuses(
    "windows",
    { ...required, ...key, HEARTH_WIN_SIGN_MODE: "test" },
    "HEARTH_WIN_SIGN_MODE=production",
  );
  for (const name of Object.keys(all)) {
    refuses("macos", { ...required, ...key, ...all, [name]: "" }, name);
  }
});

test("the app is compiled without a signing secret in reach", posixOnly, () => {
  const seen = mkdtempSync(join(tmpdir(), "hearth-env-"));
  // Stop at the compiler: everything up to it has then run.
  const tools = standIns({
    pnpm: `env > "${seen}/$(date +%s%N)"\ncase "$*" in *"tauri build"*) echo STOP >&2; exit 9 ;; esac`,
  });
  const secrets = {
    TAURI_SIGNING_PRIVATE_KEY: "hush",
    APPLE_PASSWORD: "hush",
    HEARTH_WIN_TEST_PFX_B64: "hush",
  };
  const token = { ACTIONS_ID_TOKEN_REQUEST_TOKEN: "hush" };
  const { status, output } = bash(
    "ci/desktop/package.sh",
    ["linux"],
    { ...secrets, ...token },
    tools.path,
  );
  assert.equal(status, 9, output);
  assert.match(tools.log(), /pnpm .*tauri build --no-bundle/);
  const dump = spawnSync("grep", ["-rl", "hush", seen], { encoding: "utf8" });
  assert.equal(dump.stdout, "");
});

// ---- AC-DESK-5 ---------------------------------------------------------------------------------
const mac = (overrides = {}) =>
  standIns({
    xcrun: "",
    spctl: "",
    codesign:
      'case "$*" in *-d*) echo "flags=0x10000(runtime)"; echo "TeamIdentifier=VELDRIS1" ;; esac',
    hdiutil: 'if [ "$1" = attach ]; then mkdir -p "$5/Hearth Suite.app"; else rm -rf "$2"; fi',
    ...overrides,
  });
const macEnv = { APPLE_CERTIFICATE: "x", APPLE_TEAM_ID: "VELDRIS1" };

test(
  "ac_desk_5: the dmg and the app inside must be notarised, stapled and hardened",
  posixOnly,
  () => {
    const dist = distWith("Hearth.dmg");
    const verify = (tools, env = macEnv) =>
      bash("ci/desktop/verify-signatures.sh", ["macos", dist], env, tools.path);
    const good = mac();
    assert.equal(verify(good).status, 0);
    assert.match(good.log(), /xcrun stapler validate .*Hearth\.dmg/);
    assert.match(
      good.log(),
      /spctl -a -vv -t open --context context:primary-signature .*Hearth\.dmg/,
    );
    assert.match(good.log(), /xcrun stapler validate .*Hearth Suite\.app/);

    const bad = {
      "not stapled": { xcrun: "exit 65" },
      "app not stapled": { xcrun: 'case "$*" in *.app) exit 65 ;; esac' },
      "refused by Gatekeeper": { spctl: "exit 3" },
      "no hardened runtime": { codesign: 'echo "flags=0x0(none)"; echo "TeamIdentifier=VELDRIS1"' },
      "another team": { codesign: 'echo "flags=0x10000(runtime)"; echo "TeamIdentifier=OTHER"' },
    };
    for (const [name, commands] of Object.entries(bad)) {
      assert.notEqual(verify(mac(commands)).status, 0, name);
    }
    assert.notEqual(
      bash("ci/desktop/verify-signatures.sh", ["macos", distWith()], macEnv, mac().path).status,
      0,
      "no dmg",
    );
    const unsigned = mac({ xcrun: "exit 1" });
    assert.equal(verify(unsigned, {}).status, 0, "an unsigned development build is not checked");
  },
);

// ---- AC-DESK-6 and AC-CI-3 -----------------------------------------------------------------------
const INSTALLERS = ["Hearth_amd64.AppImage", "Hearth_amd64.deb", "Hearth.msi"];
const FILES = [...INSTALLERS, "hearth-linux.txt", ...INSTALLERS.map((f) => `${f}.cdx.json`)];
const SIGN = `
file="\${@: -1}"
case "$1" in
  sign-blob)
    while [ $# -gt 0 ]; do case "$1" in
      --output-signature) echo sig > "$2" ;;
      --output-certificate) echo cert > "$2" ;;
    esac; shift; done ;;
  verify-blob) [ -f "$file.cosign.sig" ] && [ -f "$file.cosign.pem" ] ;;
esac`;
const github = {
  GITHUB_ACTIONS: "true",
  GITHUB_WORKFLOW_REF: "o/r/.github/workflows/ci.yml@refs/heads/main",
};

test(
  "ac_desk_6: every file is signed, verified as this pipeline's, and keeps its Tauri .sig",
  posixOnly,
  () => {
    const dist = distWith(...FILES, "Hearth_amd64.AppImage.sig");
    const tools = standIns({ cosign: SIGN });
    const { status, output } = bash("ci/jobs/sign.sh", [dist], github, tools.path);
    assert.equal(status, 0, output);
    for (const file of FILES) {
      const verified = tools
        .log()
        .split("\n")
        .filter((line) => line.startsWith("cosign verify-blob"));
      const line = verified.find((entry) => basename(entry) === file);
      assert.ok(line, `${file} verified`);
      assert.match(
        line,
        /--certificate-identity https:\/\/github\.com\/o\/r\/\.github\/workflows\/ci\.yml@refs\/heads\/main/,
      );
      assert.match(
        line,
        /--certificate-oidc-issuer https:\/\/token\.actions\.githubusercontent\.com/,
      );
    }
    const tauri = readFileSync(join(dist, "Hearth_amd64.AppImage.sig"), "utf8");
    assert.equal(tauri, "Hearth_amd64.AppImage.sig", "the updater signature is untouched");
  },
);

test("ac_ci_3: the sign job fails on a missing or bad signature", posixOnly, () => {
  const sign = (cosign, env = {}, files = FILES) =>
    bash("ci/jobs/sign.sh", [distWith(...files)], { ...github, ...env }, standIns({ cosign }).path);
  const skipsDeb = sign(`case "$*" in sign-blob*.deb) exit 0 ;; esac\n${SIGN}`);
  assert.notEqual(skipsDeb.status, 0);
  assert.match(skipsDeb.output, /unsigned artifact: .*\.deb/);
  const refused = sign(`case "$1" in verify-blob) exit 1 ;; esac\n${SIGN}`);
  assert.notEqual(refused.status, 0);
  assert.match(refused.output, /signature does not verify/);
  // AC-CI-10: no released file without its SBOM.
  const noSbom = sign(
    SIGN,
    {},
    FILES.filter((f) => f !== "Hearth.msi.cdx.json"),
  );
  assert.notEqual(noSbom.status, 0);
  assert.match(noSbom.output, /no SBOM: .*Hearth\.msi/);
  // A signed release needs the updater signatures and a signed file list too.
  const required = { HEARTH_SIGNING_REQUIRED: "true" };
  assert.match(sign(SIGN, required).output, /needs HEARTH_RELEASE_ROLE_SEED/);
  const roots = mkdtempSync(join(tmpdir(), "hearth-roots-"));
  mkdirSync(join(roots, "beta"));
  writeFileSync(join(roots, "beta/1.root.json"), "{}");
  Object.assign(required, {
    HEARTH_RELEASE_ROLE_SEED: "x",
    HEARTH_TUF_SIGN: "true", // the metadata itself: ci/tests/ac_rel_feed.test.mjs
    HEARTH_TUF_ROOT_DIR: roots,
    HEARTH_UPDATE_CHANNEL: "beta",
    HEARTH_UPDATE_URL: "https://updates.test",
    GITHUB_RUN_NUMBER: "57",
  });
  const updater = [...FILES, "Hearth_amd64.AppImage.sig", "Hearth_amd64.deb.sig"];
  assert.match(sign(SIGN, required, updater).output, /no updater signature: .*\.msi/);
  const complete = sign(SIGN, required, [...updater, "Hearth.msi.sig"]);
  assert.equal(complete.status, 0, complete.output);
});

// ---- AC-DESK-4, on a real Windows runner ---------------------------------------------------------
test(
  "ac_desk_4: windows-verify.ps1 accepts only the named publisher",
  { skip: !windows && "needs Windows" },
  () => {
    // node.exe is a real, timestamped Authenticode signature by another publisher.
    const verify = (dist, ...args) =>
      spawnSync(
        "powershell.exe",
        [
          "-NoProfile",
          "-ExecutionPolicy",
          "Bypass",
          "-File",
          join(root, "ci/desktop/windows-verify.ps1"),
          "-Dist",
          dist,
          ...args,
        ],
        { encoding: "utf8" },
      );
    const dist = distWith();
    const exe = join(dist, "app.exe");
    copyFileSync(process.execPath, exe);
    const theirs = verify(dist, "-Organisation", "OpenJS Foundation");
    assert.equal(theirs.status, 0, theirs.stdout + theirs.stderr);
    const ours = verify(dist);
    assert.notEqual(ours.status, 0);
    assert.match(ours.stdout + ours.stderr, /another\s+publisher/);
    const bytes = readFileSync(exe);
    bytes[bytes.length >> 1] ^= 1;
    writeFileSync(exe, bytes);
    assert.notEqual(verify(dist, "-Organisation", "OpenJS Foundation").status, 0, "tampered");
    assert.notEqual(verify(distWith()).status, 0, "nothing to check");
  },
);

test(
  "ac_desk_4: every PowerShell signing script parses",
  { skip: !windows && "needs Windows" },
  () => {
    for (const name of ["windows-sign", "windows-signing-setup", "windows-verify"]) {
      const file = join(root, "ci/desktop", `${name}.ps1`);
      const code = `$e = $null; [void][Management.Automation.Language.Parser]::ParseFile('${file}', [ref]$null, [ref]$e); $e | Out-String; exit $e.Count`;
      const run = spawnSync("powershell.exe", ["-NoProfile", "-Command", code], {
        encoding: "utf8",
      });
      assert.equal(run.status, 0, run.stdout);
    }
  },
);
