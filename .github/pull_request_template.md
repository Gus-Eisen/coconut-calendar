## Summary

<!-- What changed and why? Link any related issue (for example, Fixes #123). -->

## Verification

<!-- List the checks you actually ran and their results. Explain any not run or not applicable. -->

- [ ] `cargo check --locked --all-targets`
- [ ] `cargo test --locked --all-targets`
- [ ] `cargo clippy --locked --all-targets` (Rust changes)
- [ ] Targeted simulator/device check (if UI-affecting or a release; include model and OS)

## Visual evidence (if applicable)

<!-- Attach redacted screenshots or recordings. Remove private calendar/contact data, AIR codes and credentials. -->

## Review checklist

- [ ] The PR is focused, and unrelated changes and generated artifacts are excluded.
- [ ] The spec and dependency pins/lockfile are updated only if needed, with changes explained.
- [ ] No signing credentials, keys or other private data are included.
