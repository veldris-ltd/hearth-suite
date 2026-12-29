# Building the Windows test client

This guide builds the Hearth Suite installers (`.msi` and NSIS `-setup.exe`) on a clean Windows 11
machine. Local builds and CI take the same path, `ci/desktop/package.sh`. Without signing material
the installers are unsigned and the in-app updater is switched off, which is expected for a test
build.

CI produces the same installers without a local set-up: run the **windows-test** workflow
(Actions, `windows-test`, Run workflow) and download the artefact.

## 1. Prerequisites

Windows 11 23H2 or later, x64, with an administrator account for the installs below. Run each block
in **PowerShell**.

Visual Studio 2022 Build Tools with the C++ workload (the MSVC linker and Windows SDK):

```powershell
winget install --id Microsoft.VisualStudio.2022.BuildTools --exact --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```

Rust through rustup. The repository pins the toolchain in `rust-toolchain.toml`, so the first cargo
command installs the right version:

```powershell
winget install --id Rustlang.Rustup --exact
rustup default stable-x86_64-pc-windows-msvc
```

Git for Windows, which also provides the `bash` that the build script needs:

```powershell
winget install --id Git.Git --exact
```

Node.js 22 or later, then pnpm at the version pinned in `package.json` through Corepack:

```powershell
winget install --id OpenJS.NodeJS.LTS --exact
corepack enable
```

Check that `node --version` reports v22 or later. If the LTS release is older, install Node.js 22
from nodejs.org instead.

WebView2 ships with Windows 11. The installers also embed the WebView2 bootstrapper, so a machine
without it is handled at install time.

Close and reopen PowerShell so the new `PATH` entries apply.

## 2. Build

Clone and build from **Git Bash** (Start menu, "Git Bash"), not PowerShell:

```bash
git clone https://github.com/veldris-ltd/hearth-suite.git
cd hearth-suite
bash ci/desktop/package.sh windows
```

`just desktop` runs the same script. On Windows, `just` runs recipes through PowerShell, so Git for
Windows' `bash` must come before `C:\Windows\System32\bash.exe` (WSL) on `PATH`. If in doubt, use
the `bash ci/desktop/package.sh windows` form above.

The first build compiles the Rust core and downloads WiX and NSIS, so it is anticipated to take
several minutes. The installers and their `.sha256` files land in `dist/`.

If the repository sits on a network drive, a link-time `os error 121` can occur. Point the build at
a local target directory first:

```bash
export CARGO_TARGET_DIR="$LOCALAPPDATA/hearth-target"
```

If the MSI step fails while WiX runs, enable the VBSCRIPT optional feature (Settings, System,
Optional features, View features, VBSCRIPT) and build again.

## 3. Check the build

Check the installers against acceptance criterion AC-WIN-1:

```bash
HEARTH_DIST_DIR="$PWD/dist" node --test apps/desktop/tests/ac_win_1.test.mjs
```

## 4. First-run check (AC-WIN-2)

Do this on a clean Windows 11 virtual machine, not the build machine, so leftover data cannot hide a
problem.

1. Copy the `.msi` to the VM and disconnect the VM's network adapter.
2. Install silently from an administrator PowerShell:
   ```powershell
   msiexec /i "Hearth-Suite_<version>_x64_en-US.msi" /qn /l*v install.log
   ```
3. Start Hearth Suite from the Start menu.
4. Complete onboarding. Confirm the 24 recovery words are shown.
5. Create a Writer document, type a sentence, close the app, reopen it and confirm the text is
   still there. Until the Writer and Sheets persistence fix lands this step is a known failure
   (programme status, P12.3 findings): record it, do not hold the run.
6. Open Help (the **?** button), choose About Hearth Suite, and confirm it shows the version, build
   commit, update channel and on-device AI model lines.
7. Take a screenshot of steps 4, 5 and 6 and file them with the build number.

The identity seed is wrapped at rest (P13.1, ADR-HS-008): `%APPDATA%\Hearth` holds only
`identity.sealed`, and the key that opens it is in Windows Credential Manager under
`app.hearth-suite.identity`. A build from before P13.1 leaves a plaintext `identity.seed`, which the
first launch of a newer build migrates and deletes. Test builds are still for test data only: they
can lose work.

## 5. Trust the test certificate (tester machines)

Test builds are signed with the Veldris test certificate, which Windows does not trust by default.
On a **test machine only**, import the public certificate `hearth-test-signing.cer` (supplied by
the programme lead) from an administrator PowerShell:

```powershell
Import-Certificate -FilePath .\hearth-test-signing.cer -CertStoreLocation Cert:\LocalMachine\Root
Import-Certificate -FilePath .\hearth-test-signing.cer -CertStoreLocation Cert:\LocalMachine\TrustedPublisher
```

The installer's UAC prompt then names "Veldris Ltd Hearth Suite Test Signing" as the publisher.
Remove the certificate when the test programme ends:

```powershell
Get-ChildItem Cert:\LocalMachine\Root, Cert:\LocalMachine\TrustedPublisher |
  Where-Object Subject -like "CN=Veldris Ltd Hearth Suite Test Signing*" | Remove-Item
```

Never import this certificate on a machine used for anything else.

## 6. Check an in-app update (AC-WIN-4)

1. Install beta build N by hand (section 4, step 2).
2. Publish build N+1 to the beta feed (section 7).
3. Start Hearth Suite. The update panel offers N+1 and shows the three checks.
4. Install it. After the restart, Help, About Hearth Suite shows version `1.0.0-beta.<N+1>` (the workspace version and the run number, `scripts/version.mjs`).

## 7. Set up the beta channel (maintainers)

This is done once, by the person who will hold the keys, on a trusted machine. The commands read
every secret from a file or a prompt, so no secret reaches the shell history. Keep
`~/.hearth-keys` in an encrypted location (KeePass attachment or OpenBao) and delete the working
copies afterwards. These keys are for the beta channel only and are never used for stable.

Create the key directory, a seed for each metadata role and the channel's root file (Git Bash or
Linux). Beta has one root key; move `beta-root.seed` offline when you are done, because CI never
needs it:

```bash
umask 077; mkdir -p "$HOME/.hearth-keys"; K="$HOME/.hearth-keys"
cargo build -q --release --locked -p hearth-release --bin hearth-tuf-sign
tuf() { ./target/release/hearth-tuf-sign "$@"; }
for role in root targets snapshot timestamp; do
  head -c 32 /dev/urandom | base64 > "$K/beta-$role.seed"
  HEARTH_RELEASE_ROLE_SEED="$(cat "$K/beta-$role.seed")" tuf pubkey > "$K/beta-$role.pub"
done
mkdir -p ci/tuf/root/beta
tuf root-new --out ci/tuf/root/beta/1.root.json --version 1 --root "root-1=$K/beta-root.pub" \
  --targets "hearth-beta=$K/beta-targets.pub" --snapshot "snapshot=$K/beta-snapshot.pub" \
  --timestamp "timestamp=$K/beta-timestamp.pub"
HEARTH_RELEASE_ROLE_SEED="$(cat "$K/beta-root.seed")" \
  tuf root-sign --file ci/tuf/root/beta/1.root.json --keyid root-1
tuf pins --file ci/tuf/root/beta/1.root.json | tee "$K/beta-pins.txt"
```

If you made a beta seed before this step existed, copy it to `beta-targets.seed` first and make only
its `.pub` again, so that builds which pin it can still update. Commit `1.root.json`; it is public.

Create the beta updater key pair. Tauri prompts for a password:

```bash
pnpm --filter @hearth/desktop exec tauri signer generate -w "$HOME/.hearth-keys/beta-updater.key"
```

Create the test code-signing certificate (Windows PowerShell). The script prompts for the export
password:

```powershell
powershell -ExecutionPolicy Bypass -File ci\desktop\windows-test-cert.ps1 -OutDir "$HOME\.hearth-keys"
```

Create the feed upload key:

```bash
ssh-keygen -t ed25519 -N "" -C "hearth beta feed CI" -f "$HOME/.hearth-keys/beta-feed"
```

Feed host: create a subdomain for the feed in Plesk, issue its Let's Encrypt certificate, and
create an SSH user for it whose `authorized_keys` holds `beta-feed.pub`. Configure everything
through Plesk; do not edit the web server configuration by hand. Record the host's SSH key once
and check its fingerprint against the server before trusting it:

```bash
ssh-keyscan -t ed25519 <feed-ssh-host> > "$HOME/.hearth-keys/beta-feed.known_hosts"
ssh-keygen -lf "$HOME/.hearth-keys/beta-feed.known_hosts"
```

Load everything into the `beta` environment with the GitHub CLI, signed in as a repository admin.
Replace every placeholder in angle brackets first. `FEED_PATH` is the channel's
directory (`beta` in the subdomain's document root) relative to the SSH user's home directory, or `.`
when the key is held to that directory with `rrsync`. `HEARTH_UPDATE_URL` leaves the channel out:

```bash
R=<owner>/<repository>
K="$HOME/.hearth-keys"
gh secret set HEARTH_RELEASE_ROLE_SEED --env beta --repo "$R" < "$K/beta-targets.seed"
gh secret set HEARTH_SNAPSHOT_SEED --env beta --repo "$R" < "$K/beta-snapshot.seed"
gh secret set HEARTH_TIMESTAMP_SEED --env beta --repo "$R" < "$K/beta-timestamp.seed"
gh secret set TAURI_SIGNING_PRIVATE_KEY --env beta --repo "$R" < "$K/beta-updater.key"
gh secret set TAURI_SIGNING_PRIVATE_KEY_PASSWORD --env beta --repo "$R"
base64 -w0 "$K/hearth-test-signing.pfx" | gh secret set HEARTH_WIN_TEST_PFX_B64 --env beta --repo "$R"
gh secret set HEARTH_WIN_TEST_PFX_PASSWORD --env beta --repo "$R"
gh secret set FEED_SSH_KEY --env beta --repo "$R" < "$K/beta-feed"
gh variable set HEARTH_ROOT_KEY_ID --env beta --repo "$R" \
  --body "$(sed -n 's/^HEARTH_ROOT_KEY_ID=//p' "$K/beta-pins.txt")"
gh variable set HEARTH_ROOT_PUBKEY_B64 --env beta --repo "$R" \
  --body "$(sed -n 's/^HEARTH_ROOT_PUBKEY_B64=//p' "$K/beta-pins.txt")"
gh variable set HEARTH_UPDATER_PUBKEY --env beta --repo "$R" < "$K/beta-updater.key.pub"
gh variable set FEED_KNOWN_HOSTS --env beta --repo "$R" < "$K/beta-feed.known_hosts"
gh variable set HEARTH_UPDATE_URL --env beta --repo "$R" --body "https://<feed-domain>"
gh variable set FEED_HOST --env beta --repo "$R" --body "<feed-ssh-host>"
gh variable set FEED_USER --env beta --repo "$R" --body "<feed-ssh-user>"
gh variable set FEED_PATH --env beta --repo "$R" --body "<channel-directory>"
```

The two `PASSWORD` commands prompt for the value. Then run the `windows-test` workflow with channel
`beta`, and with `publish` ticked to upload to the feed.

The feed's timestamp lasts one day. After the first upload, add `beta` to the repository variable
`UPDATE_FEEDS`, and the `update-feed` workflow signs it again every eight hours and checks the live
feed. If no build is published for 90 days, run that workflow with `renew` set to the channel, then
once more without it.

## 8. Automated journeys (AC-WIN-5)

`apps/e2e/windows/journeys.test.mjs` drives the real app through `tauri-driver`:
- **First run:** onboarding and the 24 recovery words.
- **Relaunch:** onboarding is not shown again.
- **Modules:** Writer text, a Sheets formula, a Records row and a Calendar event, with the Records row and the event checked again after a relaunch.
- **Seal:** seal, unseal, verify, and rejection of a tampered Seal through the installed core.
- **Restore:** restoring from the recovery phrase rebuilds the same identity.

Writer and Sheets persistence is reported as a known failure (`todo`) until those editors save the open document.

**On Windows (CI).** Run the `windows-test` workflow with `e2e` ticked (the default). The `windows-e2e` job installs the MSI on a fresh runner and runs `apps/e2e/windows/run-windows.ps1`. The script adds three checks the journeys cannot make themselves:
- **Silent install and uninstall:** `msiexec /qn` and `msiexec /x`.
- **Zero egress:** internet access for the app and WebView2 is blocked and audited, and any connection attempt fails the run.
- **No key material left in the clear** after uninstall (AC-WIN-6): a plaintext `identity.seed` or any raw 32-byte file in `%APPDATA%\Hearth` fails the run. Only `identity.sealed` (ciphertext) may remain.

Screenshots, logs and `summary.md` are in the `windows-e2e-…` artefact.

**On a Windows test VM**, from an elevated PowerShell 7 at the repository root, with Node.js 22 and `cargo install --locked tauri-driver` done:

```powershell
./apps/e2e/windows/run-windows.ps1 -Msi .\dist\<installer>.msi -Out .\e2e-out
```

The script changes firewall and audit policy and deletes this user's Hearth Suite data, so use a throwaway VM only.

**On Linux, while developing journeys.** The same journeys run against a local build through WebKitWebDriver. Install `webkit2gtk-driver` and `xvfb`, run `cargo install --locked tauri-driver`, then:

```bash
pnpm --filter "@hearth/desktop..." build
pnpm --filter @hearth/desktop exec tauri build --debug --no-bundle
export XDG_DATA_HOME="$(mktemp -d)"   # keeps your real data out of reach
Xvfb :99 & DISPLAY=:99 tauri-driver --port 4444 &
HEARTH_E2E_FRESH=1 HEARTH_APP="$PWD/apps/desktop/src-tauri/target/debug/hearth-desktop" \
  pnpm --filter @hearth/e2e e2e:desktop
```

Without `HEARTH_E2E_FRESH=1` the journeys refuse to start where Hearth Suite data already exists, so they never delete real work.

## 9. Tester pack (AC-WIN-7)

Testers follow `docs/testing/windows-test-programme.md`: certificate, install, update, and filing a bug
with the **Windows test build** issue template and a diagnostics file from Help > Export diagnostics.
The diagnostics archive is built by `crates/diagnostics` (tested in
`crates/diagnostics/tests/ac_win_7.rs`); the shell side is `apps/desktop/src-tauri/src/diagnostics.rs`.
