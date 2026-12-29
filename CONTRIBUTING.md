# Contributing to Coconut Calendar

Thanks for helping improve Coconut. Please use GitHub Issues for bug reports and feature
requests, and keep pull requests small and focused.

## Set up a reproducible checkout

Use a fresh parent directory so the pinned RAMP sibling repositories cannot conflict with
other development checkouts. Install Git, Bash, curl, patch, a native build toolchain and
Rust 1.101.0 (the toolchain pinned in CI; release path trimming requires Cargo 1.101 or newer). macOS/iOS builds need Xcode's SDK and tools.
On Ubuntu 24.04, install the tested Linux development dependencies:

```sh
sudo apt-get update
sudo apt-get install -y --no-install-recommends \
  build-essential pkg-config cmake clang git curl ca-certificates patch xz-utils \
  libasound2-dev libglib2.0-dev libgstreamer1.0-dev \
  libgstreamer-plugins-base1.0-dev libwayland-dev libxkbcommon-dev
```

From a fresh parent directory (substitute your fork's clone URL if contributing from a fork):

```sh
git clone https://github.com/Gus-Eisen/coconut-calendar.git
cd coconut-calendar
rustup toolchain install 1.101.0 --profile minimal
export RUSTUP_TOOLCHAIN=1.101.0
bash scripts/bootstrap-siblings.sh
cargo check --locked --all-targets
cargo test --locked --all-targets
```

The [bootstrap script](scripts/bootstrap-siblings.sh) fetches exact dependency revisions,
applies the checked-in patches, and verifies the locked Cargo graph. It refuses unexpected
changes in the sibling repositories. Do not substitute newer crate or Git revisions to get a
build working. Report any blocker and include the revision and error.

## Make and verify a change

- Start from current `main` on a descriptive branch such as `fix/month-summary`. Check that the
  worktree is clean first. If using a fork, sync it with the upstream repository before branching.
- Read the [Coconut specification](COCONUT-SPEC.md) and the
  [RAMP Style Guide](https://github.com/ramp-stack/ramp/blob/01c194a64b3c025e40888dca0dd96b6247528439/STYLE_GUIDE.md)
  (the matching `../ramp/STYLE_GUIDE.md` is available after bootstrap). Follow the style guide's
  formatting conventions; do not run rustfmt over unrelated code.
- Record architectural alternatives, experiment results and decisions in the
  [Architecture Record](COCONUT-AR.md). Update the spec with the chosen design only after it
  is proven and accepted; keep unsuccessful and superseded approaches in the AR.
- Coconut makes a project-specific exception to the style guide for small, deterministic
  regression tests of application logic. Keep useful tests in the project; do not change the
  upstream style guide or apply the exception to other RAMP repositories.
- For Rust changes, run the locked check and tests above; also run
  `cargo clippy --locked --all-targets` with the Clippy component installed. Address new warnings
  and describe any existing upstream warnings or checks you could not run.
- Prefer deterministic Rust tests in GitHub CI. Use targeted simulator or physical-device checks
  for UI-affecting changes and releases, not routine simulator runs on every change. Report the
  device, OS and results; include redacted before/after screenshots or recordings when helpful.
- Check `git diff` before committing. Leave signing settings, local credentials, unrelated changes,
  and generated build artifacts out of the PR. Update dependency pins, `Cargo.lock`, and the spec
  only when the change warrants them, and explain why.
- Open a focused PR with a description of the change, linked issue if applicable, and actual checks
  performed. If a check was not run, say so. A passing Linux check does not prove iOS or desktop
  runtime behavior.

## Releases

Releasing is a separate maintainer step, not part of an ordinary contribution:

1. Commit the intended version and build metadata, matching `Cargo.lock`, and dependency pins.
   Verify CI and targeted device behavior, then create an annotated version tag on that commit.
2. Build and sign from a clean checkout of the tag with the pinned dependencies. Verify the
   intended TestFlight version and build before sharing it with internal testers.
3. Publish a matching GitHub prerelease from the tag and TestFlight What to Test notes. Keep
   the exact release archive and its matching dSYM privately for crash symbolication.

Release builds use `trim-paths = "object"` to sanitize Rust build paths and
`debug = "line-tables-only"` to retain source locations for crash analysis. For iOS releases,
set `CARGO_PROFILE_RELEASE_SPLIT_DEBUGINFO=packed` during Piston deployment and retain the
resulting dSYM (or generate it with `dsymutil` before cleaning build artifacts). This does not
guarantee identical signed iOS artifacts or remove paths embedded by native tools. Keep any
matching dSYMs and `*.trim-paths.json` path maps privately with the release archive; do not
include path maps in distributed artifacts. Verify symbolication on each signed release.

Never publish a crate or upload a signed build as part of a routine PR. Do not share signing
credentials, private keys or provisioning material.
