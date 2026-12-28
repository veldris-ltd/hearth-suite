# Dependency licence compliance

Hearth Suite ships under **Apache-2.0** and depends only on **OSI-approved**
licences, with a short list of named exceptions below. This is enforced
automatically: a release cannot pass CI with a disallowed or unknown licence
(AC-LAUNCH-4, AC-FND-2, AC-CI-6).

## Policy (enforced)

One allow-list, in the `[licenses]` table of [`deny.toml`](../deny.toml), holds
every licence the SPDX licence list marks as OSI-approved that Hearth Suite
accepts (checked 27 December 2026):

```
0BSD, Apache-2.0, Apache-2.0 WITH LLVM-exception, BSD-1-Clause,
BSD-2-Clause, BSD-3-Clause, BlueOak-1.0.0, BSL-1.0, ISC, MIT, MIT-0,
MPL-2.0, Python-2.0, Unicode-3.0, Unicode-DFS-2016, Unlicense, Zlib
```

The `audit` job (`ci/jobs/audit.sh`) applies it to every dependency graph:

- **Rust:** `cargo deny check` on the workspace, and
  `cargo deny check licenses sources bans` on the desktop app and each service,
  which have their own lockfiles. Unknown registries, git sources and yanked
  crates also fail.
- **npm:** `node scripts/licences.mjs` checks every package pnpm installs,
  production and development, against the same list. An SPDX expression passes
  when it can be met with allowed licences (`MIT OR GPL-3.0-only` passes; an
  unknown licence fails).

Anything outside the list **fails the build**.

### Named exceptions (not OSI-approved)

| Licence | Crates | Why it is accepted |
|---|---|---|
| CC0-1.0 | `bip39`, `bitcoin_hashes`, `hex-conservative` | Public-domain dedication, FSF free, no copyleft. OSI has not approved it because it disclaims patent grants. The BIP-39 recovery phrase (seam #7) uses these rust-bitcoin crates, which publish only under CC0. |
| CDLA-Permissive-2.0 | `webpki-roots`, `webpki-root-certs` | The Mozilla CA certificate data these crates embed for TLS (desktop updater, services). A permissive data licence, outside OSI's scope for software. |

Removed from the list in P13.5: `MITNFA` (not OSI-approved, unused) and
`CC0-1.0` as a global entry (now per crate).

## Licence inventory

Regenerated 27 December 2026 (P13.5). Counts are of licences named in each
package's SPDX expression, so a dual-licensed package counts under both; the
LGPL-2.1-or-later entries are alternatives in `OR` expressions, never the
licence Hearth Suite uses.

| Graph | Packages | Licences named |
|---|---|---|
| Workspace (core) | 204 | MIT 178, Apache-2.0 176, Zlib 5, CC0-1.0 3, BSD-3-Clause 3, Unlicense 3, Apache-2.0 WITH LLVM-exception 3, LGPL-2.1-or-later 2, Unicode-3.0 2, BSD-2-Clause 2, BSD-1-Clause 1 |
| Desktop app | 650 | MIT 588, Apache-2.0 477, Zlib 24, Unicode-3.0 20, BSD-3-Clause 11, Unlicense 7, ISC 7, Apache-2.0 WITH LLVM-exception 6, MPL-2.0 5, CC0-1.0 4, LGPL-2.1-or-later 2, CDLA-Permissive-2.0 2, BSD-2-Clause 2, 0BSD 1, MIT-0 1, BSD-1-Clause 1, BSL-1.0 1 |
| Service: admin-cp | 222 | MIT 188, Apache-2.0 159, Unicode-3.0 19, MPL-2.0 5, BSD-3-Clause 4, Apache-2.0 WITH LLVM-exception 3, LGPL-2.1-or-later 2, BSD-2-Clause 2, BSD-1-Clause 1, Unlicense 1, BSL-1.0 1 |
| Service: key-directory | 253 | MIT 220, Apache-2.0 191, Unicode-3.0 20, BSD-3-Clause 4, ISC 4, BSL-1.0 3, Apache-2.0 WITH LLVM-exception 3, Unlicense 2, Zlib 2, LGPL-2.1-or-later 2, CDLA-Permissive-2.0 2, BSD-2-Clause 2, BSD-1-Clause 1 |
| Service: release-service | 144 | MIT 135, Apache-2.0 113, BSD-3-Clause 4, Apache-2.0 WITH LLVM-exception 3, LGPL-2.1-or-later 2, BSD-2-Clause 2, BSD-1-Clause 1, Unlicense 1, BSL-1.0 1, Unicode-3.0 1 |
| Service: sync-relay | 280 | MIT 247, Apache-2.0 205, Unicode-3.0 20, ISC 8, Unlicense 5, BSD-3-Clause 3, BSL-1.0 3, CDLA-Permissive-2.0 3, MIT-0 2, Zlib 2, CC0-1.0 1, LGPL-2.1-or-later 1, Apache-2.0 WITH LLVM-exception 1, BSD-2-Clause 1 |
| npm workspace | 223 | MIT 162, ISC 24, Apache-2.0 18, BlueOak-1.0.0 8, BSD-2-Clause 6, BSD-3-Clause 5, MPL-2.0 2, Python-2.0 1, Unlicense 1, 0BSD 1 |

## Generate the report

```sh
# Rust: licence + advisory + source check (the authoritative gate).
cargo deny check licenses

# Rust: a full licence inventory (repeat with --manifest-path for the desktop
# app and each service).
cargo deny list -l crate

# npm: the licence gate CI runs.
node scripts/licences.mjs

# JavaScript: licence inventory for the pnpm workspace.
pnpm licenses list
```

CI runs `cargo deny check` in the `audit` stage and produces a CycloneDX **SBOM**
for both ecosystems; the SBOM is attached to release artifacts as an attestation.

## Bundled data

Data shipped inside Hearth Suite is not a code dependency, so `cargo deny` does
not see it. Each data set is pinned, hash-checked and listed here with its
licence; NOTICE carries the attribution each licence requires.

| Data | Licence | Where it ships | Pinned by | Notes |
|---|---|---|---|---|
| WordNet 3.1 (Princeton University), converted to `crates/lexicon/data/wordnet-3.1.json` (P13.4) | WordNet licence: permissive, no share-alike; the copyright notice, statements and disclaimer must appear on all copies | Embedded in the core (desktop and mobile); desktop installers also ship `licenses/LICENSE-WordNet-3.1.txt` | `scripts/lexicon/wordnet.lock` (npm `wordnet-db` 3.1.14, SHA-256 and SHA-512) | The npm package's MIT licence covers only its packaging; each WordNet file carries the WordNet 3.1 licence header. CI regenerates the JSON and fails if it differs (`scripts/lexicon/fetch_wordnet.sh --check`) |
| CC0 lexicon sample, `packages/lexicon/src/data.json` | CC0-1.0 | Web preview; dev and test set | In the repository | Original text written for Hearth Suite |
| Phi-3-mini-4k-instruct Q4 GGUF (P13.2) | MIT | Desktop installers, `models/` | `apps/desktop/src-tauri/resources/models/models.lock` | See ADR-HS-009 |

Share-alike sources (for example Wiktionary, CC BY-SA) are not used. If one is
ever added, it must stay a separate, attributed data file (P13.4).

## Adding a dependency

1. Prefer crates already in the graph.
2. Confirm the licence is on the allow-list; if it is permissive but new, add it
   to `deny.toml` in the same PR with a one-line justification.
3. Never add a dependency with a non-open or unknown licence.
4. Crypto dependencies additionally require maintainer review (see
   `CONTRIBUTING.md`).
