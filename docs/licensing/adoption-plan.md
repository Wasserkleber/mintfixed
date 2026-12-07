# Prospective licensing adoption plan

**Status: proposal only.** Existing licensing remains in effect. Do not merge this proposal as an operative license or mark source files as covered until the following review is completed.

## Baseline

- The root LICENSE contains the original MIT notice, Copyright (c) 2023 Truman Kilen. Preserve it in full.
- The workspace Cargo.toml currently declares `MIT OR Apache-2.0`. Investigate upstream licensing and whether that alternative applies to each component before changing metadata; preserve independently granted permissions.
- Mintfixed 2.0 and all previously published MIT-licensed material remain available under their existing grants. The proposed terms cannot require deletion of existing forks.
- The last 100 beta commits checked during preparation included Wasserkleber, Elytras and EisigesEis; this is not a complete contributor or copyright audit.

## Adoption checklist

- [ ] Obtain legal review of the proposed custom terms, including applicable German/EU law, enforceability and distribution conditions.
- [ ] Inventory inherited, third-party and Mintfixed-specific material and license grants; document provenance and retain all required notices.
- [ ] Identify copyright holders and who may authorize prospective licensing. Obtain explicit consent where necessary; do not assume past PR submission is consent to exclusive new terms. Preserve any already granted permissive rights.
- [ ] Identify the first eligible new contributions and their precise scope. Record the adoption commit and applicable notices. Do not blanket-relabel mixed or previously released files.
- [ ] Adopt the reviewed license in a dedicated file (for example LICENSE-MINTFIXED) while retaining the upstream license. For genuinely covered files, use an explicit file-level notice and a consistent custom SPDX LicenseRef identifier; document mixed-license files accurately.
- [ ] Update README, package/license metadata, source and binary release packaging, and third-party notices to reflect the verified scope; audit every distributed artifact, including Linux packages and Windows ZIPs.
- [ ] Publish contribution terms and obtain explicit agreement before merging newly covered contributions. Keep a durable consent record. Existing contributions retain their applicable permissions unless independently authorized otherwise.
- [ ] Announce the change, including the first affected release, permitted private modifications, and the limitations of prospective licensing.

## Proposed future contribution process

Once the reviewed license is explicitly adopted, every contributor of new covered material should affirm in the PR that they have the rights necessary to license their original contribution under the adopted Mintfixed Lobby Transparency License, and identify any separately licensed or copied material. A suggested affirmation is:

> I confirm that I have the rights necessary to submit the original portions of this contribution under the Mintfixed Lobby Transparency License 1.0 as adopted by this project. Any separately licensed material is identified with its applicable notices. I understand this does not change rights previously granted under other licenses.

Require this affirmation through a PR checklist or a reviewed contributor agreement before merge. A checklist is not a substitute for legal review of contributor rights or a CLA if one is needed. No copyright assignment is proposed.

## Expected outcome

Future code that is validly licensed only under the adopted terms could be redistributed and modified subject to its lobby-transparency condition. Personal modifications would remain permitted. Previously published permissively licensed code, independently licensed code and independent implementations would remain outside this restriction. Public forks cannot be categorically prohibited by this proposal.

The proposal does not alter runtime code, server-list behavior, existing release assets, repository visibility or Git history.
