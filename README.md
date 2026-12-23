# Coconut Calendar

Coconut Calendar is a Rust calendar app built on the RAMP stack. It supports timed and all-day
calendar events, recurrence, and calendar sharing with different levels of access. People can
invite others to events and propose new times. AIR, RAMP's storage and sync layer, stores and
synchronizes individual events across devices.

## Development status

- **iOS:** [v0.1.5](https://github.com/Gus-Eisen/coconut-calendar/releases/tag/v0.1.5),
  TestFlight build 7, is the current beta release for internal testing.
- **Linux:** a clean Ubuntu 24.04 build has passed locked Cargo check and unit-test validation
  using the pinned dependency stack. Desktop runtime and platform-specific features still need
  validation; Linux is not a released desktop app.

## Build and contribute

Coconut uses pinned sibling checkouts of the RAMP crates rather than depending on moving branches.
See [CONTRIBUTING.md](CONTRIBUTING.md) for the reproducible build, checks, contribution workflow
and release process. Bug reports and feature requests are welcome through
[GitHub Issues](https://github.com/Gus-Eisen/coconut-calendar/issues).

## Design and implementation

- [Coconut AIR contract and application specification](COCONUT-AIR-CONTRACT-SPEC.md)
- [Design mockups](design/v1/all-screens.png) and [design changelog](design/CHANGELOG.md)
