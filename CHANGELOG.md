# Changelog

All notable changes to Hearth Suite are recorded here. The format follows
[Keep a Changelog 1.1.0](https://keepachangelog.com/en/1.1.0/), and Hearth Suite uses
[Semantic Versioning 2.0.0](https://semver.org/spec/v2.0.0.html).

Versions come from one place, the `[workspace.package]` version in `Cargo.toml`
(`scripts/set-version.mjs`). Test and beta builds carry `X.Y.Z-beta.N`, where N is the CI
run number. A beta build takes its release notes from the newest beta entry below at or
before its number. A release build needs an entry of its own (`scripts/release-notes.mjs`).

## [Unreleased]

## [1.0.0-beta.1] - 2026-12-26

The first beta of Hearth Suite 1.0 for the Windows test programme.

### Added

- Windows test client: MSI and setup installers built by the same script locally and in
  CI, with the WebView2 bootstrapper embedded so installation needs no network.
- Beta update channel: test-signed builds, a signed update feed, and updates that are
  checked against signed release metadata before they install.
- Help > Export diagnostics: a ZIP of build details, file names and sizes, and a local
  event log, redacted, saved where you choose. Nothing is sent anywhere.
- Settings > About shows the version, update channel and build.
- Ember, the on-device assistant, runs a bundled language model (Phi-3-mini-4k-instruct,
  MIT licence) with no network access. It drafts, rewrites, summarises and changes tone in
  Writer, writes formulas in Sheets, builds filters in Records, and streams its replies.
- Ember checks its model file every time Hearth Suite starts and stays off, with a
  message, if the file is damaged or the device has less than 6 GB of free memory.
- Formulas and filters from Ember are checked against the functions Sheets knows and the
  operators Records offers before you can apply them.
- A tester guide for the Windows test programme.

### Changed

- Your identity is kept wrapped on disk under a key held by the operating system's secret
  store (Windows Credential Manager, macOS Keychain, Linux Secret Service). An identity
  saved by an earlier build is moved there on first start.
- Your 24 recovery words are released from memory after setup. Settings > Recovery can
  still show them, after a warning.
- The Ember panel names the model it is running, as reported by the core.
- Hearth Suite carries one version everywhere: the app, the installers, the update
  metadata and the mobile projects.

### Fixed

- Onboarding no longer appears again on every launch.
- Records form fields have accessible names.
- Settings > About can be scrolled with the keyboard.
- Updates on Windows check the installer that is actually downloaded.
- If the operating system loses Hearth Suite's key, Hearth Suite asks you to restore from
  your recovery words instead of stopping.

### Security

- The identity seed is never written to disk in the clear, and there is no plaintext
  fallback. Key derivation uses Argon2id with 64 MiB of memory, 3 passes and 4 lanes.
- Seed, key and recovery phrase types are cleared from memory when dropped.
- Ember's dependencies may contain no network client, and its zero-egress check runs with
  the network removed.
- Dependency advisories fixed, among them a ZIP parser issue that affected the reading of
  untrusted documents.

[Unreleased]: https://github.com/veldris-ltd/hearth-suite/compare/v1.0.0-beta.1...HEAD
[1.0.0-beta.1]: https://github.com/veldris-ltd/hearth-suite/releases/tag/v1.0.0-beta.1
