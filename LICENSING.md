# Licensing of Mintfixed

## Prospective licensing policy

Effective when this policy is merged into the Mintfixed beta branch, the project adopts the [Mintfixed Lobby Transparency License 1.0](LICENSE-MINTFIXED) (MLTL-1.0) for eligible new original contributions whose copyright holders expressly authorize that license before publication.

This is a prospective, opt-in licensing policy, not a blanket relicensing. The reference baseline is commit ddeb7a2139cf4baaa3e39f244b4bee5d6c057064; all material already published under permissive or other terms before adoption, including intervening commits and this policy PR, retains those terms. Previously granted permissions remain unaffected regardless of branch, tag or release date.

| Material | Applicable terms |
|---|---|
| Existing and previously published code | Existing licenses and grants, unchanged |
| New original contributions expressly authorized and designated under MLTL-1.0 | MLTL-1.0 for the designated material only |
| Unmarked contributions or material without a valid MLTL designation | Existing applicable terms; no implied MLTL grant |
| Upstream MINT and third-party material | Their respective licenses |
| Future releases | The actual combination of applicable licenses for included material |

## License documents and coverage

- [LICENSE](LICENSE): original MINT MIT license and copyright notice, retained without modification. Previously granted MIT permissions continue to apply.
- The inherited Cargo workspace declaration is `MIT OR Apache-2.0`. It remains unchanged pending verification of its scope; any independently granted Apache-2.0 rights are preserved. This policy does not newly grant or revoke Apache-2.0 rights.
- [LICENSE-MINTFIXED](LICENSE-MINTFIXED): MLTL-1.0 for explicitly designated material only, not an alternative license for the whole repository.
- [Coverage inventory](docs/licensing/coverage-inventory.md): the authoritative list of approved designations. At adoption, it is empty; no existing source code is newly restricted.
- Bundled and third-party material retains its applicable licenses, including [Bitfix](assets/bitfix/LICENSE) and [BP-Crash-Reporter](assets/bpcrash/LICENSE.txt).

## New contributions

The prospective MLTL contribution route is open upon adoption of this policy. Before any public upload or submission, the contributor and maintainers must establish a separate written agreement identifying the exact new material, license version, copyright/patent authority, prior grants and any required consent. No consent is inferred from silence, a Git username, prior contributions or the creation date of a file.

Prefer genuinely new, separately authored modules. For fully covered files use an explicit copyright notice and `SPDX-License-Identifier: LicenseRef-Mintfixed-Lobby-Transparency-1.0`; for mixed files identify the precise covered portions and retain all inherited notices. Record the designation and agreement reference in the coverage inventory. Do not designate material already independently available under a permissive grant as exclusively MLTL-licensed.

Follow [CONTRIBUTING.md](CONTRIBUTING.md) and the [implementation checklist](docs/licensing/adoption-plan.md). Verify authority and compatibility for each contribution. Qualified legal review is recommended; the project does not represent that these terms have been legally reviewed or are enforceable in every jurisdiction. Where authority or required consent is uncertain, defer the designation.

Before distributing the first affected release, update the relevant package metadata, notices, and coverage inventory to reflect the actual verified coverage. Do not label unaffected packages as MLTL.

## Forks and lobby transparency

MLTL permits private modifications and redistribution subject to its lobby-transparency conditions for validly covered material. Existing permissive forks remain permitted under their licenses and GitHub's applicable service terms. Public forks of earlier MIT code are not prohibited. See the [branding guidelines](docs/licensing/branding-policy.md) for expectations about non-misleading representation.
