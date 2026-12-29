# Reproducible builds and SBOMs

Anyone can build a released commit and check that the Linux installers we published are what the
source gives. CI does the same before it signs anything.

## What matches

| File | Same bytes from a second build? |
| --- | --- |
| Linux `.deb` and `.AppImage` | Yes. The `rebuild` job checks it on a second machine for every release, and signing waits for it. |
| Core library (`libhearth_ffi`) | Yes, from any directory. The `reproducible-build` job checks it. |
| SBOMs (`.cdx.json`) of files that match | Yes |
| Windows app before signing | Not measured yet. Built with `/Brepro`, which removes the linker's time and random id. |
| Windows `.msi` and `setup.exe` | No. An MSI holds a new package code (a random id) and creation times for each build; the setup program holds file times; Authenticode adds a signature with a timestamp to each and to the app inside. |
| macOS app before signing | Not measured yet |
| macOS `.dmg` and `.app` | No. The disk image holds creation times and ids; Apple's signature and notarisation ticket carry a time and can only be made by Veldris. |

For Windows and macOS the `rebuild` workflow compares the app as it was compiled, before bundling and
signing change it, and lists what differs.

## Check a Linux release yourself

You need Ubuntu 24.04 with the packages listed under "Install Linux desktop dependencies" in
`.github/workflows/ci.yml`, Rust and Node.js as pinned in the repository, and pnpm. Download the
installers, their `.cdx.json` files and `hearth-linux.txt` into one folder, then:

```bash
git clone https://github.com/veldris-ltd/hearth-suite && cd hearth-suite
git checkout "$(sed -n 's/^commit=//p' <folder>/hearth-linux.txt)"
ci/desktop/rebuild.sh linux <folder>
```

`hearth-linux.txt` says how the first build was made: commit, version, settings and directory. The
rebuild uses that same directory, because Cargo writes the absolute path of `crates/` into the
desktop app's symbol names. A container is the easy way to have it. An AppImage also carries system
libraries from Ubuntu, so rebuild soon after the release or with the package versions its SBOM lists.

## What makes it work

- `ci/desktop/reproducible-env.sh`, used by every script that builds something we ship: the commit's
  date instead of the current time, fixed paths in the compiled code, no incremental compilation.
- `ci/desktop/normalise-deb.sh` packs the `.deb` again, because Tauri writes the time of the build
  into it.
- Ember's model is a download pinned by SHA-256 in `models.lock` and checked before it is bundled.

## SBOMs

Each installer has a CycloneDX 1.6 SBOM beside it, `<installer>.cdx.json`, made by `scripts/sbom.mjs`
and signed like the installer. It lists the Rust crates and npm packages that are in that file, the
Ubuntu packages behind an AppImage's libraries, and the model when it is bundled.

## Attestations

Files built by the public repository carry GitHub attestations of where they were built and of their
SBOM. With the GitHub CLI signed in:

```bash
scripts/verify-attestations.sh <folder> veldris-ltd/hearth-suite
```
