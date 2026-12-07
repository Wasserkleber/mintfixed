# Prospective licensing implementation checklist

The prospective policy takes effect when merged into beta. See [LICENSING.md](../../LICENSING.md) and [LICENSE-MINTFIXED](../../LICENSE-MINTFIXED). The baseline is ddeb7a2139cf4baaa3e39f244b4bee5d6c057064; all previously published material retains its existing terms, including intervening commits. At adoption the coverage inventory is empty. The policy does not await a repository-wide copyright audit; verify rights, consent and provenance for each new designation and relevant dependencies before publication. Legal review is recommended and remains outstanding.

## Verified baseline and open questions

- Original MINT and Mintfixed root LICENSE: MIT, Copyright (c) 2023 Truman Kilen. Both projects declare `MIT OR Apache-2.0` in the workspace manifest; the root package, mint_lib, hook and hook_resolvers inherit it. Preserve all independent grants; investigate the scope of the Apache declaration with upstream before changing metadata.
- Mintfixed 2.0 baseline: b8cc6046f835ef241f1a9c9de8fdd05dc7165ab7. All previously permissively licensed material remains available under its original grants, including beta history and prior tags. Do not treat 2.0 as the only grandfathered release.
- The most recent 100 beta commits checked during initial preparation included Wasserkleber, Elytras and EisigesEis; this is not a complete authorship or rights audit.
- assets/bitfix/LICENSE: MIT, Truman Kilen; assets/bpcrash/LICENSE.txt: MIT, Elytras. Verify actual binary versions, notices and transitive dependencies separately.
- The 2.0 release lists a Windows ZIP and Linux tar.gz. Their internal contents have not been independently inspected. Current release workflow originally omitted explicit license files from its packaging commands; review all other release paths and preexisting assets separately.
- See [coverage-inventory.md](coverage-inventory.md) for the initial inventory. No path is approved for exclusive new terms.

## Per-contribution and release checklist

- [ ] Verify the legal capacity and authority of each prospective licensor, including any required representative consent. Seek qualified legal review of MLTL, GitHub service rights, applicable mandatory law, patent authority, liability, termination and branding; this is recommended, not a repository-wide activation gate. Obtain trademark advice before asserting trademark rights.
- [ ] For each candidate designation, verify relevant history, contributor identities and co-authorship, prior publication, upstream imports, generated code and dependencies. Authorship in Git does not itself establish copyright ownership. Obtain explicit documented permission where necessary; if rights are uncertain keep material under its existing grant or exclude it. A full historical audit of unrelated material is not a prerequisite.
- [ ] Resolve the inherited MIT/Apache metadata discrepancy without purporting to revoke either existing grant. Preserve upstream and dependency notices. Inventory each affected path, exact copyrightable addition or distinct module, provenance, rights holder, applicable license, written consent, first covered commit and release.
- [ ] Choose a clean licensing boundary for genuinely new original contributions, preferably new separate modules. For mixed files use precise notices identifying new portions; never apply an exclusive license to an entire inherited file without documented authority. Review dependencies for license compatibility.
- [ ] Before publishing covered code, expressly approve the exact designation under LICENSE-MINTFIXED and LICENSING.md, confirm the scope of each grant, and record it. Keep original notices and license texts intact. Add file-level SPDX identifiers where appropriate (e.g. LicenseRef-Mintfixed-Lobby-Transparency-1.0), with corresponding license text; mixed files must identify the scope, not imply exclusivity over inherited portions.
- [ ] Before distributing a release containing covered material, update README as appropriate, package metadata for each affected package (Cargo license-file pointing to an accurate package-specific license document for nonstandard/mixed terms, rather than a blanket workspace SPDX expression), installer metadata and distribution documentation. Test cargo metadata and package inclusion. Unaffected packages retain their verified licenses.
- [ ] Require a separate written agreement with the contributor before any public upload of proposed covered contributions, with exact license version and scope, and verify it again before merging. Store consent records and a decision log; use a reviewed agreement if needed. Do not treat old PRs as consent.
- [ ] Verify server-list classification and formatting tests, including no mods, Verified-only, Approved, Sandbox, local/non-mod.io, unknown approval and Bitfix. Validate actual lobby visibility in the supported game versions on Steam, WinGDK and Proton; test resolution failures. A test or license cannot prevent intentional modification.
- [ ] Generate full third-party notices and verify exact Windows/Linux archives and any standalone binaries, update downloads and manual release scripts. Include all applicable notices in each artifact or an accompanying distribution as legally required; do not overwrite past releases as a substitute for compliance. Check dependency licenses against Cargo.lock and bundled native assets.
- [ ] Announce the first affected release and clearly state what is allowed, including independent forks of earlier code. Maintain the coverage inventory with each later release. Only designate material after its authorization and scope are verified.

## Contribution process

Before any public upload, require a separate written agreement for each newly covered contribution. The following affirmation is a starting point for the agreement, not a substitute for verified authority or advice where needed:

> I confirm that I have the authority to license the identified original portions of this contribution under the adopted Mintfixed Lobby Transparency License 1.0, and grant the rights stated in that license, including its applicable patent grant to the extent I have authority. I have identified any third-party or separately licensed material, its source and applicable notices. I understand this does not change rights previously granted under other licenses.

Record the PR URL, commit(s), exact paths/portions, author/rights holder, license version, affirmation and any exceptions. For mixed or ambiguous rights, request clarification and do not merge as exclusively covered until resolved. A checklist is not copyright assignment or a substitute for a reviewed contributor agreement. Apply the same process to maintainer contributions. Future license changes require separate authority; no automatic relicensing is implied.

## Operational guidance

Handle reports by verifying the affected version, actual covered material and evidence of noncompliant distribution. Contact the distributor with specific facts and the correction process. Do not assert copyright infringement solely because a fork exists or removes the tag from MIT code. Do not use platform takedown procedures without verified rights and a sound legal basis.

Separate private personal modifications (allowed) from supplying copies to friends, Discord groups or public repositories (distribution, subject to independently granted rights). The branding proposal is separate from the copyright license and does not prohibit truthful references.

## References for review

- GitHub Terms of Service, section D.5: https://docs.github.com/en/site-policy/github-terms/github-terms-of-service
- Cargo manifest licensing metadata: https://doc.rust-lang.org/cargo/reference/manifest.html#the-license-and-license-file-fields
- German Copyright Act §§ 69d–69g: https://www.gesetze-im-internet.de/englisch_urhg/englisch_urhg.html
- German Civil Code §§ 276, 306–309: https://www.gesetze-im-internet.de/englisch_bgb/englisch_bgb.html
- Open Source Definition: https://opensource.org/osd

The policy cannot prevent all no-tag forks. It can only impose valid conditions on future material actually licensed under it and not available through an independent grant.
