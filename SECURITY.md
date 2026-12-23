# Security policy

Please report suspected security vulnerabilities in Coconut Calendar privately using
[GitHub's vulnerability reporting form](https://github.com/Gus-Eisen/coconut-calendar/security/advisories/new).
Do not open a public issue containing vulnerability details, exploit examples, credentials,
or private calendar/contact information. Include the affected version or commit, platform, a description
of the impact and reproducible steps using test data where possible. Give the maintainers an opportunity
to investigate and coordinate disclosure before making details public.

## Dependency review

The weekly Dependency audit workflow checks the committed `Cargo.lock` against the RustSec Advisory
Database and compares pinned sibling commits with their upstream branch heads. Public workflow logs
indicate whether private review is needed, but do not disclose vulnerability details. Maintainers can
review Dependabot alerts privately or run `cargo audit --file /path/to/Cargo.lock --deny warnings` from
outside the checkout using the official [RustSec cargo-audit tool](https://github.com/RustSec/rustsec/tree/main/cargo-audit).

The lockfile covers dependencies across targets, and an advisory is not proof of runtime exposure.
The audit does not verify the safety of unpublished Git/path dependencies or local patches. Review upstream
changes and advisories before updating RAMP revisions together, preserve the reviewed pins and
`Cargo.lock`, and verify the resulting build. Audits and branch drift reports never update dependencies.
