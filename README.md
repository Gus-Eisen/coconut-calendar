<p align="center">
  <img src="icon.png" width="128" alt="Coconut Calendar app icon">
</p>

<h1 align="center">Coconut Calendar</h1>

<p align="center"><strong>Your calendar. Your data. Your rules.</strong></p>

Coconut is built around privacy and individual ownership. You decide who can access your calendar,
what they can see, and what they can change. No central platform should be able to ban you from
your own calendar.

<p align="center"><strong>Share your calendar with others on your terms. Your AI agent is a first-class citizen.</strong></p>

Not everyone you coordinate with needs to know everything on your calendar. Coconut makes it
simple to create an event and decide what others can see and do. Let a colleague see when you
are busy without revealing the event details. Give a trusted person (or bot) permission to manage your calendar, or invite someone to just one event.

<p align="center">
  <img src="docs/screenshots/month-view.png" width="340" alt="Coconut Month view showing a week of flights, meetings, tennis practice, and a three-event day">
</p>
<p align="center"><em>Month view on iOS, populated with example events.</em></p>

## Your AI agent is a first-class citizen

An [AIR](https://github.com/ramp-stack/air)-enabled AI agent can have its own identity and be granted calendar permissions just like
a human. Let it see when you are available, view your events, or manage your schedule on your behalf.
You decide how much authority it has, without handing over your account or granting unrestricted
access to your calendar.

Coconut is designed around this shared permission model; an agent needs a compatible AIR/Coconut
integration to act on those permissions.

## Why Coconut?

- **Less time entering events.** Start with a title, date and time. Add a location, notes or a
  link only if you need them. Make events all-day or recurring when appropriate.
- **Sharing that fits your relationships.** Give someone availability-only, viewer, editor or
  owner access. See shared calendars alongside yours, or view them separately.
- **Make changes together.** Invite people, respond to invitations and propose an alternative
  time. A time proposal goes through when everyone who has a say agrees.
- **See what is coming up.** Scroll through days, see how many events are scheduled, and jump
  back to today. Events retain their own time zones, including recurring events.

## Built around individual events

Coconut is built in Rust on the [RAMP stack](https://github.com/orgs/ramp-stack/repositories). Each event is its own record, stored and synced
through AIR, RAMP's storage and sync layer. Your calendar is a view of the events your device
holds, including those shared with you. Rather than treating a calendar as one shared object,
Coconut builds collaboration around individual events and the access you grant.

## Development status

- **iOS:** [v0.1.6](https://github.com/Gus-Eisen/coconut-calendar/releases/tag/v0.1.6),
  TestFlight build 8, is the current beta release for internal testing.
- **Linux:** a clean Ubuntu 24.04 build has passed locked Cargo check and unit-test validation
  using the pinned dependency stack. Desktop runtime and platform-specific features still need
  validation; Linux is not a released desktop app.

## Build and contribute

Coconut uses pinned sibling checkouts of the RAMP crates rather than depending on moving branches.
See [CONTRIBUTING.md](CONTRIBUTING.md) for the reproducible build, checks, contribution workflow
and release process. Bug reports and feature requests are welcome through
[GitHub Issues](https://github.com/Gus-Eisen/coconut-calendar/issues).

## Design and implementation

- [Coconut application specification](COCONUT-SPEC.md)
- [Coconut Architecture Record (AR)](COCONUT-AR.md): design alternatives, experiments and decision history.
- [Design mockups](design/v1/all-screens.png) and [design changelog](design/CHANGELOG.md)

## License

Coconut is licensed under the [MIT License](LICENSE). Third-party dependencies retain their respective licenses.
