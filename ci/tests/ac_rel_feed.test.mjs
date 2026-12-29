// AC-REL-5 and AC-REL-7: the release side of updates (P15.3, ADR-HS-010). A whole channel is
// signed, published, refreshed and checked here with throwaway keys, the real metadata tool and
// the real scripts; only the network (rsync's remote, curl) is a local directory. What a client
// accepts is tested in crates/release/tests/ac_rel_5.rs and ac_rel_6.rs.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  statSync,
  utimesSync,
  chmodSync,
  cpSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import { before, test } from "node:test";
import { fileURLToPath } from "node:url";

import { parse } from "yaml";

const root = fileURLToPath(new URL("../..", import.meta.url));
const read = (path) => readFileSync(join(root, path), "utf8");
const linuxOnly = { skip: process.platform !== "linux" && "the feed scripts run on Linux runners" };
const seed = (n) => Buffer.alloc(32, n).toString("base64");

const work = mkdtempSync(join(tmpdir(), "hearth-feed-"));
const host = join(work, "host");
const bin = join(work, "bin");
const roots = join(work, "roots");
const tool = join(root, "target/debug/hearth-tuf-sign");

function run(command, args, env = {}) {
  const base = { PATH: `${bin}${delimiter}${process.env.PATH}`, HOME: process.env.HOME };
  const { status, stdout, stderr } = spawnSync(command, args, {
    cwd: root,
    encoding: "utf8",
    env: { ...base, TMPDIR: work, HEARTH_TUF_SIGN: tool, HEARTH_TUF_ROOT_DIR: roots, ...env },
  });
  return { status, output: stdout + stderr, stdout };
}
function ok(command, args, env) {
  const result = run(command, args, env);
  assert.equal(result.status, 0, result.output);
  return result.stdout;
}

const online = {
  HEARTH_SNAPSHOT_SEED: seed(5),
  HEARTH_TIMESTAMP_SEED: seed(6),
  FEED_HOST: "feed.test",
  FEED_USER: "feed",
  FEED_PATH: ".",
  FEED_SSH_KEY: "key",
  FEED_KNOWN_HOSTS: "feed.test ssh-ed25519 AAAA",
};
const url = "https://updates.test";
const check = () => run("ci/jobs/feed-check.sh", ["beta"], { HEARTH_UPDATE_URL: url });

function release(build, env = {}) {
  const dist = mkdtempSync(join(work, "dist-"));
  const name = `Hearth Suite_1.0.0-beta.${build}_x64_en-US.msi`;
  writeFileSync(join(dist, name), `installer ${build}`);
  writeFileSync(join(dist, `${name}.sig`), "minisign");
  const signing = {
    HEARTH_RELEASE_ROLE_SEED: seed(4),
    HEARTH_UPDATE_CHANNEL: "beta",
    HEARTH_RELEASE_VERSION: String(100_000_000 + build),
    ...env,
  };
  const signed = run("ci/tuf/generate-metadata.sh", [dist], signing);
  if (signed.status === 0) {
    const manifest = ["--dir", dist, "--version", `1.0.0-beta.${build}`, "--channel", "beta"];
    ok("node", ["ci/tuf/tauri-manifest.mjs", ...manifest, "--base-url", url]);
  }
  return { dist, name, signed };
}

before(() => {
  if (linuxOnly.skip) return;
  const built = spawnSync("cargo", ["build", "-q", "--locked", "-p", "hearth-release", "--bins"], {
    cwd: root,
    encoding: "utf8",
  });
  assert.equal(built.status, 0, built.stderr);
  for (const dir of [bin, join(host, "beta"), join(roots, "beta")])
    mkdirSync(dir, { recursive: true });
  // The server: an SSH key held to the channel's directory by rrsync, as the runbook sets it up.
  const rrsync = existsSync("/usr/bin/rrsync") ? `/usr/bin/rrsync -wo ${host}/beta` : "";
  const stubs = {
    ssh: `while [ "$1" != feed.test ]; do shift; done; shift
      cd "${host}/beta" || exit 1
      SSH_ORIGINAL_COMMAND="$*" exec ${rrsync || '"$@"'}`,
    curl: `out=; head=; for a in "$@"; do case "$a" in -fsSI) head=1 ;; https://*) url="$a" ;; esac; done
      while [ $# -gt 0 ]; do [ "$1" = -o ] && out="$2"; shift; done
      file="${host}/$(printf '%b' "$(sed 's/%/\\\\x/g' <<<"\${url#${url}/}")")"
      [ -f "$file" ] || exit 22
      if [ -n "$head" ]; then printf 'HTTP/2 200\\r\\nContent-Length: %s\\r\\n' "$(wc -c < "$file")"
      else cp "$file" "$out"; fi`,
  };
  for (const [name, body] of Object.entries(stubs)) {
    writeFileSync(join(bin, name), `#!/usr/bin/env bash\n${body}\n`);
    chmodSync(join(bin, name), 0o755);
  }
  // The key ceremony, with three root keys of which two sign.
  const file = join(roots, "beta/1.root.json");
  const args = ["root-new", "--out", file, "--version", "1"];
  for (const [n, role] of [
    [1, "root"],
    [2, "root"],
    [3, "root"],
    [4, "targets"],
    [5, "snapshot"],
    [6, "timestamp"],
  ]) {
    const pub = join(work, `${n}.pub`);
    writeFileSync(pub, ok(tool, ["pubkey"], { HEARTH_RELEASE_ROLE_SEED: seed(n) }));
    args.push(`--${role}`, `${role}-${n}=${pub}`);
  }
  ok(tool, args);
  for (const n of [1, 3]) {
    const sign = ["root-sign", "--file", file, "--keyid", `root-${n}`];
    ok(tool, sign, { HEARTH_RELEASE_ROLE_SEED: seed(n) });
  }
});

test("ac_rel_5: a published feed passes the client's check, and N+1 replaces N", linuxOnly, () => {
  const first = release(42);
  assert.equal(first.signed.status, 0, first.signed.output);
  ok("ci/jobs/feed-publish.sh", ["publish", first.dist, "beta"], online);
  assert.match(check().output, /offers version 100000042, and it verifies/);

  const second = release(43);
  ok("ci/jobs/feed-publish.sh", ["publish", second.dist, "beta"], online);
  const { status, output } = check();
  assert.equal(status, 0, output);
  assert.match(output, /offers version 100000043/);
  assert.equal(output.match(/^refused: /gm).length, 5, output);
  // The old installers are gone; the metadata is not.
  const files = readdirSync(join(host, "beta"));
  assert.ok(files.includes(second.name) && files.includes("1.root.json"), files.join());
  assert.ok(!files.includes(first.name));
});

test("ac_rel_5: the live check notices a changed feed", linuxOnly, () => {
  const { dist, name } = release(44);
  ok("ci/jobs/feed-publish.sh", ["publish", dist, "beta"], online);
  assert.equal(check().status, 0);
  writeFileSync(join(host, "beta", name), "something else entirely");
  assert.match(check().output, /bytes, not/);
  const targets = join(host, "beta/targets.json");
  writeFileSync(targets, readFileSync(targets, "utf8").replace("100000044", "100000045"));
  assert.notEqual(check().status, 0);
});

test("ac_rel_5: a refresh signs CI's copy again and touches no installer", linuxOnly, () => {
  const { dist, name } = release(46);
  ok("ci/jobs/feed-publish.sh", ["publish", dist, "beta"], online);
  const kept = mkdtempSync(join(work, "kept-"));
  cpSync(join(dist, "targets.json"), join(kept, "targets.json"), { preserveTimestamps: true });
  // Whoever holds the host puts the wrong list there, with the size and date of the right one; the
  // refresh restores it.
  const hosted = join(host, "beta/targets.json");
  const { size, atime, mtime } = statSync(hosted);
  writeFileSync(hosted, "x".repeat(size));
  utimesSync(hosted, atime, mtime);
  ok("ci/jobs/feed-publish.sh", ["refresh", kept, "beta"], online);
  assert.equal(check().status, 0);
  assert.ok(existsSync(join(host, "beta", name)));
});

test("ac_rel_5: nothing reaches the feed unless a client would accept it", linuxOnly, () => {
  const { dist } = release(47);
  const publish = (env, channel = "beta") =>
    run("ci/jobs/feed-publish.sh", ["publish", dist, channel], { ...online, ...env });
  const before = readFileSync(join(host, "beta/timestamp.json"), "utf8");
  assert.match(publish({ HEARTH_TIMESTAMP_SEED: seed(9) }).output, /does not name this key/);
  assert.match(publish({}, "stable").output, /hold the root key ceremony first/);
  writeFileSync(join(dist, "targets.json"), '{"signed":{"_type":"targets"},"signatures":[]}');
  assert.match(publish({}).output, /no trusted signature/);
  assert.equal(readFileSync(join(host, "beta/timestamp.json"), "utf8"), before);
});

test("ac_rel_7: metadata is not signed for pins other than the ones in the app", linuxOnly, () => {
  const pins = ok(tool, ["pins", "--file", join(roots, "beta/1.root.json")]);
  const env = Object.fromEntries(
    pins
      .trim()
      .split("\n")
      .map((line) => [line.split("=", 1)[0], line.slice(line.indexOf("=") + 1)]),
  );
  assert.equal(release(48, env).signed.status, 0);
  const other = release(48, { ...env, HEARTH_ROOT_KEY_ID: "root-1,root-2,root-9" }).signed;
  assert.notEqual(other.status, 0);
  assert.match(other.output, /are not the pins of/);
});

const SETTINGS = {
  HEARTH_UPDATE_URL: url,
  HEARTH_UPDATE_CHANNEL: "stable",
  HEARTH_ROOT_KEY_ID: "a",
  HEARTH_ROOT_PUBKEY_B64: "b",
  HEARTH_UPDATER_PUBKEY: "c",
};

test("ac_rel_7: a release build with an empty update setting stops", linuxOnly, () => {
  const required = { ...SETTINGS, HEARTH_SIGNING_REQUIRED: "true" };
  for (const name of Object.keys(SETTINGS)) {
    const { status, output } = run("ci/desktop/package.sh", ["linux", "compile"], {
      ...required,
      [name]: "",
    });
    assert.equal(status, 1, name);
    assert.ok(output.includes(`a release build needs ${name}`), output);
  }
  // With all of them, a beta build is still refused the stable channel.
  writeFileSync(join(bin, "pnpm"), "#!/usr/bin/env bash\nexit 0\n");
  chmodSync(join(bin, "pnpm"), 0o755);
  const beta = { ...required, GITHUB_RUN_NUMBER: "57" };
  const wrong = run("ci/desktop/package.sh", ["linux", "compile"], beta);
  assert.equal(wrong.status, 1);
  assert.match(wrong.output, /1\.0\.0-beta\.57 belongs on beta, not stable/);
});

test("ac_rel_7: ci.yml bakes every setting, and requires them when the channel is published", () => {
  const ci = parse(read(".github/workflows/ci.yml"));
  const { env, environment } = ci.jobs.build;
  for (const name of Object.keys(SETTINGS)) {
    if (name !== "HEARTH_UPDATE_CHANNEL") assert.equal(env[name], `\${{ vars.${name} }}`);
  }
  assert.match(env.HEARTH_UPDATE_CHANNEL, /refs\/tags\/v'\) && 'stable' \|\| 'beta'/);
  assert.match(
    env.HEARTH_SIGNING_REQUIRED,
    /refs\/heads\/main' && contains\(vars\.RELEASE_TARGETS, 'beta'\)/,
  );
  assert.match(
    env.HEARTH_SIGNING_REQUIRED,
    /refs\/tags\/v'\) && contains\(vars\.RELEASE_TARGETS, 'stable'\)/,
  );
  if (environment) assert.match(environment.name, /refs\/tags\/v'\) && 'release-signing'/);
  // The updater reads each of them at compile time.
  const updater = read("apps/desktop/src-tauri/src/updater.rs");
  for (const name of [...Object.keys(SETTINGS), "HEARTH_BUILD_VERSION"]) {
    if (name !== "HEARTH_UPDATER_PUBKEY")
      assert.ok(updater.includes(`option_env!("${name}")`), name);
  }
});

test("ac_rel_5: publishing and refreshing a channel never run at once", () => {
  const ci = parse(read(".github/workflows/ci.yml"));
  const feed = parse(read(".github/workflows/update-feed.yml"));
  for (const channel of ["beta", "stable"]) {
    const [publish, refresh] = [ci.jobs[`publish-${channel}`], feed.jobs[`refresh-${channel}`]];
    assert.deepEqual(publish.concurrency, refresh.concurrency);
    assert.equal(publish.concurrency.group, `feed-${channel}`);
    const kept = publish.steps.find((s) => s.with?.name === `feed-targets-${channel}`);
    assert.equal(kept.with.path, "release/targets.json");
  }
});
