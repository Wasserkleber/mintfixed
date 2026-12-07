# Licensing of Mintfixed

## Current coverage

**No existing source file, component or release is designated under MLTL-1.0.** The current code and its previously granted licenses are unchanged. This policy establishes a prospective licensing process, not a blanket relicensing or a claim that the new license is legally cleared.

- [LICENSE](LICENSE): original MINT MIT license and copyright notice, retained without modification. Previously granted MIT permissions continue to apply.
- The inherited Cargo workspace declaration is `MIT OR Apache-2.0`. It remains unchanged pending verification of its scope; any independently granted Apache-2.0 rights are preserved. This policy does not newly grant or revoke Apache-2.0 rights.
- [LICENSE-MINTFIXED](LICENSE-MINTFIXED): Mintfixed Lobby Transparency License 1.0 (MLTL-1.0), available for prospective, explicitly authorized designations only. It is not a second license offered as an alternative for all repository code.
- [Coverage inventory](docs/licensing/coverage-inventory.md): the authoritative list of approved designations (currently empty). [Adoption gates](docs/licensing/adoption-plan.md) describe the prerequisites.
- Bundled and third-party material retains its applicable licenses, including [Bitfix](assets/bitfix/LICENSE) and [BP-Crash-Reporter](assets/bpcrash/LICENSE.txt).

## New contributions

Unmarked material and ordinary contributions retain their applicable existing licensing terms. A proposed MLTL contribution must be separately authorized **before any public upload or submission**, not merely labeled after merge. Agree with the maintainers on the exact new material, license version and rights before publication. Until legal review, authority verification and an explicit adoption decision are recorded, do not publish or accept contributions intended to be exclusively MLTL-licensed.

When approved, the exact new material must carry an explicit scope notice and an inventory entry, with `SPDX-License-Identifier: LicenseRef-Mintfixed-Lobby-Transparency-1.0` only for fully covered files. Mixed files require precise scope notices; prefer separately authored new modules. The original LICENSE applies to existing permissively licensed material, not as an alternative grant for new material expressly and validly licensed only under MLTL. No consent or license is inferred from silence, a Git username or previous contributions.

Before an affected release, update the relevant Cargo package metadata, license files and all distribution notices to reflect the actual verified coverage. Do not label unaffected packages as MLTL. See [CONTRIBUTING.md](CONTRIBUTING.md).

## Forks and lobby transparency

The project encourages accurate modded-lobby identification. Existing permissive forks remain permitted under their licenses and GitHub's applicable service terms. A valid future MLTL grant would permit personal modifications but restrict distribution of covered versions that conceal required modded status. Public forks of earlier MIT code are not prohibited. See the [branding guidelines](docs/licensing/branding-policy.md) for expectations about non-misleading representation.
