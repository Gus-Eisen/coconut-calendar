# Coconut Calendar Spec

Mockups: design v1 (2026-11-16), in `design/v1/`. See `design/CHANGELOG.md`.
Figma (live, may be newer): https://www.figma.com/design/ep0UXdTZLDWLQJgeVrg8Hb
Status: matches design v1, except where it is ahead of it (listed in `design/CHANGELOG.md`). Where they differ, the spec wins.

Bob owns his Coconut Calendar. Ownership means the power to create, modify, and delete events. Bob can extend ownership permissions to others (bots and humans). This means that a bot has varying levels of access to the calendar, as Bob sees fit.

The primary object in Coconut is the Event, it is technically described below, although this technical definition is a work in progress. Each event is its own AIR instance (an `EventRecord`), and each user also has one private `Settings` instance (who they share with, nicknames, which shared calendars are shown). Coconut's codebase reads the events a device holds and populates them into the appropriate dates in the UI. There is no single "calendar" object: the calendar is that view over many instances (see "Contracts and messages" in section 2).

Every event is stored and synced through AIR, the ramp stack's storage and sync
layer, so an event created on one device shows up on the user's other devices.
The code lives in `src/calendar.rs` and `src/calendar/`.

This spec leads the code: changes are made here first, then the code is updated
to match.

The spec has six sections:

1. [Air Objects and Fields](#1-air-objects-and-fields)
2. [Event methods](#2-event-methods)
3. [Groups](#3-groups)
4. [What each group can do](#4-what-each-group-can-do)
5. [1.0 scope](#5-10-scope)
6. [Open questions from design v1](#6-open-questions-from-design-v1)

Screen numbers such as "see 21b" refer to `design/v1/screens/21b-*.png`.

------

## 1. Air Objects and Fields

`Event` is a public struct with fifteen private fields:

| Field              | Type             | Meaning                                                  | Example                       |
|--------------------|------------------|----------------------------------------------------------|-------------------------------|
| `title`            | `String`         | The name of the event, trimmed of surrounding spaces.    | `"Team standup"`              |
| `timing`           | `Timing`         | When the event happens: all day, or at set times in a time zone. Can span several days. | `Timing::Timed { start: 2026-11-10 09:30:00, end: 2026-11-10 10:00:00, time_zone: America/New_York }` |
| `location`         | `Option<String>` | Where the event happens, trimmed. `None` if left blank.  | `Some("Room 4B")`             |
| `info`             | `Option<String>` | Extra notes about the event, trimmed. `None` if left blank. | `Some("Bring the slides")` |
| `attendees`        | `Vec<Attendee>`  | The event's role list: the Owner(s), people it was shared with through the Owner's People defaults, and people invited to it, each with a role and a response (see `Attendee`). Never empty: it has at least the creator. | `vec![Attendee { name: bob, role: Role::Owner, response: Response::Accepted, calendar: false }]` |
| `link`             | `Option<String>` | One optional web link (http or https), for a video call or a doc. The forms check it with `Event::web_link` and store it trimmed, with `https://` added if it has no scheme. `None` if left blank. Values already in AIR aren't re-checked. | `Some("https://meet.example.com/abc-123")` |
| `recurrence`       | `Option<Recurrence>` | How the event repeats, until when, and which occurrences were cancelled or changed. `None` if it happens once. | `Some(Recurrence { frequency: Frequency::Weekly { days: vec![Weekday::Mon] }, interval: 1, until: Some(2027-06-30), count: None, exceptions: {} })` |
| `category`         | `Category`       | Whether it's a work or personal event. Shown as a text label (see `Category`). New events are always `Personal`; Change category on the event detail page reclassifies them. | `Category::Work` |
| `time_proposals`   | `Vec<TimeProposal>` | New times that users have proposed and that are still waiting for everyone to agree. Empty if there are none. | `vec![TimeProposal { proposer: charlie, timing: Timing::Timed { .. }, approvals: {bob} }]` |
| `occurrence_responses` | `BTreeMap<NaiveDate, BTreeMap<Name, Response>>` | Answers to single occurrences of a repeating event, by original date, then attendee (step 6e). Someone with no answer for an occurrence has their whole-event `response`. Empty on a new event. | `{ 2026-12-02: { charlie: Response::Declined } }` |
| `private`          | `bool`           | `true` if the event is private: hidden from people who only get it through the Owner's calendar (see section 3, Visibility). Starts `false`. | `false` |
| `deleted`          | `bool`           | `true` once the whole event has been deleted, including every occurrence if it repeats. Starts `false`. | `false` |
| `created_by`       | `Name`           | Who created the event. `apply` sets this from `metadata.signer` on `CreateEvent`. | the creator's `Name` |
| `last_changed_by`  | `Name`           | Who last actually changed the event. Set to the creator on `CreateEvent`; later messages update it only when the event changes. | the last editor's `Name` |
| `created`          | `i64`            | When the event was made, in UTC Unix seconds by the creating device's clock (step 6e). `create` and `create_with` set it; a re-key keeps it. A detached occurrence and a series made by "This and following events" get the time they were made. Sorts each owner's Shared with me events, so the role shown is the one on their newest created event. | `1797004800` |

One optional link replaces the video link and the attachments (Gus, 2026-11-20).
Attribution fields were added in step 5 (Gus, 2026-11-24). `occurrence_responses`
and `created` were added in step 6e (committed `776f32e`, 2026-12-11), which
bumped the event contract to `CoconutEventV7`.

### Supporting types

#### `Timing`

`Timing` is when an event happens. An event is either all-day or at set times,
never both, so it's an enum:

```rust
pub enum Timing {
    AllDay {
        first_day: NaiveDate,
        last_day: NaiveDate,       // same as first_day for a one-day event
    },
    Timed {
        start: NaiveDateTime,      // local time in `time_zone`
        end: NaiveDateTime,        // local time in `time_zone`
        time_zone: Tz,             // e.g. America/New_York
    },
}
```

- **Multi-day events:** an event can last any number of days. For `AllDay`,
  `last_day` must be on or after `first_day`. For `Timed`, `end` must be after
  `start`, and they can be on different days (a 3-day trip, or a flight that
  lands the next morning).
- **Time zones:** a `Timed` event is stored as the clock time where it happens,
  plus that place's time zone. Users see it converted to their own time zone. A
  9:00 AM meeting in New York shows as 3:00 PM for someone in Paris.
- **Repeating events keep their clock time:** a weekly 9:00 AM meeting in New York
  stays at 9:00 AM New York time when daylight saving time starts or ends. Storing
  the time zone, not just a fixed offset, is what makes this possible.
- **All-day events have no time zone.** A birthday on 10 November is on
  10 November everywhere.
- **Times that don't exist** because clocks spring forward are shifted forward
  one hour: a 2:30 AM start on that day becomes 3:30 AM. This applies when an
  occurrence is worked out, and to what the form shows.
- **Times that happen twice** because clocks fall back (e.g. 1:30 AM) use the
  first one.
- **Times that can't be worked out** at all, because they're past the ends of
  the range of dates chrono supports, make the `Timing` invalid, so `apply`
  ignores the event.
- **Days are half-open:** a day runs from its midnight up to, but not including,
  the next midnight. An event ending exactly at midnight doesn't show on the
  next day.
- `Tz` is the time zone type from the `chrono-tz` crate, with its `serde`
  feature turned on so it can be stored in AIR.

#### `Attendee`

`Attendee` is one entry on an event's role list. The list is both the guest list
and the permission list: `apply` checks every message against the sender's entry
(see section 4). The Owner is an entry too.

```rust
pub struct Attendee {
    name: Name,         // AIR's user id: the user's public key
    role: Role,         // what they may do on this event, and how much they see
    response: Response,
    calendar: bool,     // true: came from the Owner's People defaults (the Owner's
                        // calendar is shared with them); false: the Owner, or invited
                        // to this one event
}

pub enum Response {
    Pending,            // hasn't answered yet; defaults and invitees start here
    Accepted,           // the creator's Owner entry starts here
    Declined,
    Tentative,
}
```

Entries with `calendar: true` were never asked to answer, so the owner's
Attendees page shows "Shared calendar" for them instead of Pending (built in
6c). A name can appear more than once; its role is the most powerful of its
entries.

#### `TimeProposal`

`TimeProposal` is a new time that a user has suggested for the event:

```rust
pub struct TimeProposal {
    proposer: Name,                  // the user who proposed it
    occurrence: Option<NaiveDate>,   // original date of one occurrence; None for the whole event or series
    timing: Timing,                  // the proposed new time
    approvals: BTreeSet<Name>,       // the counterparties who have agreed so far
}
```

A proposal can be for the whole event, or for one occurrence of a repeating
event. A user can have only one open proposal per event and occurrence.
Proposing again replaces their earlier one. That way a proposal can be
identified by its proposer and occurrence. When a proposal for one occurrence
goes through, it becomes an exception that changes that occurrence's `timing`.
For a proposal about one occurrence, an attendee's response for that occurrence
(from the per-occurrence answers on `Event`, see Exceptions; their whole-event
response if they gave none for it) decides whether they're a counterparty.

The time only changes if every counterparty agrees:

- **Counterparties** are the event's owner and every attendee whose `response`
  is `Accepted`, except the proposer. Proposing a time counts as agreeing to it.
  - Attendees who declined the event have no say.
  - Attendees who haven't accepted the event's current time (`Pending` or
    `Tentative`) have no say either. This includes attendees added after the proposal was made: they
    only have to agree if they've already accepted the current time.
  - The counterparties are worked out each time someone answers, not fixed when
    the proposal is made. So if an attendee accepts the event while a proposal
    is open, they become a counterparty and have to agree too.
- Each counterparty answers for themselves: agree or decline. Anyone with the
  `Owner` role can answer for the owner, and one answer is enough.
- When the last counterparty agrees, the event's `timing` is set to the proposed
  one and the proposal is removed.
- If any counterparty declines, the proposal is removed and the time stays the
  same.
- When an attendee declines the event, check every open proposal: if all
  remaining counterparties have agreed, the time changes. As built in 6e,
  that check (`settle`) runs after `ProposeTime`, after agreeing to a
  proposal, after every `Respond` and `RespondOccurrence` (a `Pending` or
  `Tentative` answer also takes away a counterparty), and at `init`. It
  doesn't run after `RemoveAttendee` or `SetAttendeeRole`, which can also
  leave a proposal fully agreed; it then waits for the next answer.
- If someone with the `Time` action changes the time directly, every open
  proposal on the event is cancelled.
- The Owners answer as one. If the proposer is an Owner, the Owner side has
  already agreed, because proposing counts as agreeing. Otherwise the first
  Owner to agree settles it for all Owners, and a second Owner's Agree or
  Decline is ignored.
- If no one else has a say, the proposal goes through at once. Only an Owner's
  proposal can have no counterparties, and an Owner can change the time
  directly anyway; otherwise it would stay open with no one able to answer it.
- `ProposeTime` is ignored if the proposed time equals the current time (the
  occurrence's own time, or the series' time), or if a whole-series proposal
  would move the start past `until`. A whole-series proposal that no longer
  fits when it goes through is dropped.
- A whole-event proposal goes through as `SetTiming` does: the rule moves with
  the start, exceptions are pruned, and every other proposal is cancelled. An
  occurrence proposal becomes a `Changed` exception with that occurrence's
  `timing`, keeping its other changes; a time equal to the series' is stored
  as "same as the series". Every other proposal for that date is removed. The
  occurrence's answers are kept: everyone who had a say agreed.
- A detached occurrence carries its open proposals to the standalone event as
  whole-event proposals, with their approvals. `init` keeps proposals on a new
  event (with valid timing, from a proposer who may still propose), so a re-key
  keeps them too; a removed person's proposals go.

**Who may propose (decided 2026-12-10, step 6e).** Anyone with the
`ProposeTime` action: Owner, Editor and Viewer, so every one-off invitee (always
a Viewer) can. A Viewer still can't change anything; a proposal changes nothing
until the counterparties agree. The counterparty rule above doesn't depend on
the proposer's role: Owners plus attendees who have `Accepted`. Entries with
`calendar: true` are never `Accepted`, so layer entries are never
counterparties. Availability members don't propose on events, because they
can't hold one; they send a `MeetingRequest` to the Owner (see "Requests"
under Visibility, step 7b). `TimeProposal` and its review serve invitees only.

UI: see 28 (proposing a new time) and 29 (a counterparty agreeing or
declining).

#### `Recurrence`

`Recurrence` is how an event repeats, when it stops, and which occurrences were
cancelled or changed. A repeating event never ends, ends on a set date
(`until`), or ends after a number of times (`count`). `Weekday` is
`chrono::Weekday`.

```rust
pub struct Recurrence {
    frequency: Frequency,
    interval: u16,                // every N days, weeks, months or years; 1 to 99
    until: Option<NaiveDate>,     // last date it can start on; None means no end date
    count: Option<u16>,           // how many times in total, 1 to 999; never set with `until`
    exceptions: BTreeMap<NaiveDate, Exception>,  // keyed by the date the occurrence would normally start on
}

pub enum Frequency {
    Daily,
    Weekly { days: Vec<Weekday> },
    Monthly { day_of_month: u8 },
    Yearly,
    MonthlyWeekday { week: WeekOfMonth, weekday: Weekday },  // appended in step 3a
}

pub enum WeekOfMonth { First, Second, Third, Fourth, Last }
```

Postcard stores enum variants by position, so new variants are only appended.
Adding `interval`, `count` and `MonthlyWeekday` in step 3a kept the contract id
`CoconutCalendarV2`: before 3a, `CreateEvent` always stored `recurrence: None`,
which is one byte with no `Recurrence` inside, so no stored data had the old
layout (checked by encoding with the old types and decoding with the new).

A repeating event is stored once; the app works out each occurrence from
`timing` and `recurrence` when it shows the calendar.

**Which dates it picks.** The *start date* is `first_day` (all-day) or the
date of `start` in the event's own zone (timed). The rule picks dates on or
after the start date, and on or before `until`:

- `Daily`: every day. `Weekly`: the date's weekday is in `days`. `Monthly`:
  the date's day is `day_of_month`. `Yearly`: the same month and day as the
  start date. `MonthlyWeekday`: the given weekday in the given week of the
  month.
- The week of the month comes from the day: 1–7 is `First`, 8–14 `Second`,
  15–21 `Third`, 22–28 `Fourth` and 29–31 `Last`. So a start on Mon 30 Nov
  means "last Monday", and one on Mon 23 Nov means "4th Monday" (choosing 4th
  or last is a later option).
- With `interval` N, only every Nth period counts, from the start: days since
  the start date, weeks since the start date's week (weeks start on Monday),
  months since the start month, years since the start year.
- With `count` N, only the first N picked dates count.
- The first occurrence is the first picked date on or after the start date.
  It can be later than the start date (for example weekdays from a Saturday),
  and the stored `timing` keeps the typed date.

Dates a month or year doesn't have are skipped:

- A monthly event on the 31st doesn't happen in months with fewer days (April,
  June, September, November, February). The same goes for the 29th and 30th in
  February.
- A yearly event on 29 February happens only in leap years.

Each occurrence has the same clock times as the first (timed) or the same
number of days (all-day), moved to its date. Times are resolved in the event's
zone with `Timing`'s usual rules, so a 9:00 AM event stays at 9:00 AM across
daylight saving. An occurrence whose times can't be worked out is skipped.

**Repeating events (step 3a, decided 2026-11-17).** Originally the event-type
picker had four options (Regular, All-Day, **Repeating** and **Repeating
All-Day**), each with its own creation form (UI: see 13). Since 2026-12-22
there is no picker: a repeating event is made by saving a Regular event and
using Change repeat (below), after Change time if it should be all-day. The
repeat steps and rules below are unchanged; the old creation forms were:

| Form (historical) | Steps |
|------|-------|
| Repeating | Event Title, Date, Start Time, End Time, Repeats, How Many Times?, Location, Info, Link |
| Repeating All-Day | Event Title, First Day, Last Day, Repeats, How Many Times?, Location, Info, Link |

- **Repeats** is one single-select radio list (UI: see 14, 14b), replacing the
  old Frequency and Repeat Days steps:

  | Option | Subtitle | Stored as |
  |--------|----------|-----------|
  | Every day | | `Daily` |
  | Every weekday | Mon–Fri | `Weekly { days: Mon..Fri }` |
  | Every weekend | Sat–Sun | `Weekly { days: [Sat, Sun] }` |
  | Every week | On the same day | `Weekly { days: [start weekday] }` |
  | Every month | On the same date | `Monthly { day_of_month: start day }` |
  | Every month | On the same weekday, e.g. 2nd Tue | `MonthlyWeekday` from the start date |
  | Every year | On the same date | `Yearly` |

  The form is built before Date is typed, so the labels can't name the day;
  the review does. *Every day* is stored as `Daily`, never as a 7-day weekly
  set. chk's radio list is single-select, so custom day sets (Monday and
  Wednesday only) wait for chk multi-select.
- **How Many Times?** (2026-12-10) is a number, 0 to 999: how many times in
  total. Blank or 0 means no end; anything else shows "Must be 1 to 999."
  Cancelled, detached and moved occurrences (3b, 6d) still count, at their
  original dates. Its hint under the keypad is "How many times should this
  repeat? Leave at 0 for no end." It replaces chk's fixed "Enter number"
  because the validator returns `FormValidState::ValidWithData(hint)` (found
  in pelican's `_NumericalInput::error`; not documented). The number keypad
  shows "0" until something is typed.
- **No How Often? or Repeat Until step (2026-12-10).** The form had Every
  (interval) and Until steps, briefly retitled "How Often?" and "Repeat
  Until". Both were dropped, because Repeats already says how often and an end
  date is hard to pick on the spot. The form always stores `interval: 1` and
  `until: None`. `Recurrence::from_states(states, start)` reads the two steps
  as `[Enumerator, Number]` for Change repeat. `Event::from_states` no longer
  reads repeat steps (since 2026-12-22 the Regular form's Date, Start Time and
  End Time are all Enumerators, and `DateScope` fixes the shape instead of it
  being guessed).
- Older events keep an `interval` above 1 or an `until` date: they still pass
  `is_valid`, still show it (for example "Every 2 weeks", "Ends: On 30 Jun
  2027"), and still stop on the until date. Saving Change repeat on such an
  event replaces the rule with interval 1 and no until date.
- End Time uses the overnight rule; there's no End Date step. Last Day uses
  the 28-day rule, and every occurrence lasts the same number of days.
- The review adds **Repeats** (how often: "Daily", "Weekly", "Every 2 weeks",
  "Monthly", "Yearly"), **On** (which days: "Tuesday", "Mon–Fri", "The 31st",
  "3rd Tuesday", "Last Monday", "24 Dec"; none for daily), **First** (only when
  it isn't the start date: "Mon 23 Nov 2026", or "No date matches") and
  **Ends** ("Never", "On 30 Jun 2027", "After 10 times"). How often and which
  days are separate rows (`Recurrence::describe`). Long table values are
  shortened with "…" to fit (`DayScreen::fit_label`).
- The old creation success message was "Repeating event saved, from 23 Nov
  2026 at 9:00 AM" or "Repeating all-day event saved, from 24 Dec 2026",
  naming the first occurrence. Obsolete: Change repeat returns to the detail
  page with no success page.

**Changing how it repeats** (`set_recurrence`, UI: see 15) is a flow of
Repeats (with an eighth option, **Doesn't repeat**, last) and How Many
Times? (the steps the old repeating creation forms had), then a "Change Repeat Review"
with Current and New tables of the rows above. Continue sends `set_recurrence` unless the rule is unchanged (compared without
exceptions, since the form's rule never has any), and returns to the detail
page. As with changing the time, the current value can only appear on the
review page. Change repeat always changes the whole series, with no Which
Events? step. If the new rule drops single changes (see "Changing the
series' time or repeat" under Exceptions), the review adds the line "N single changes will be
removed." ("1 single change will be removed." for one).

**Which occurrences an edit changes:** see Exceptions below (step 3b).

#### Exceptions

Like Google Calendar, one occurrence of a repeating event can be cancelled or
changed without affecting the rest. An exception is stored on the series, keyed
by the date the occurrence would normally start on (its *original date*), so
it stays part of the same event: same attendees, same AIR instance.

```rust
pub enum Exception {
    Cancelled,
    Changed(Override),
    Detached { by: EventId },  // appended in step 6d: the occurrence moved to its own event, `by`
}

/// What's different about one occurrence. `None` means "same as the series".
pub struct Override {
    title: Option<String>,
    timing: Option<Timing>,                  // e.g. moved from Monday to Tuesday
    location: Option<Option<String>>,        // Some(None) clears it for this occurrence
    info: Option<Option<String>>,
    link: Option<Option<String>>,
    responses: BTreeMap<Name, Response>,     // unused, always empty: per-occurrence answers live on `Event` (see below)
}
```

- **Fields that can't differ per occurrence:** `attendees`, `category`,
  `private` and `recurrence`. Attendees can answer differently for one
  occurrence (step 6e, see "Per-occurrence answers" below).
  Category and privacy stay series-only because privacy decides who can see
  an event (step 7), and a per-occurrence privacy would make one event half
  visible. So Change category and Change privacy have no Which Events? step.
- **Inviting someone to one occurrence (step 6d, built 2026-12-10, committed
  `766d84f`; hand tests deferred):** the occurrence is *detached*.
  `EventRecord::detach_occurrence(ctx, series, date, invitees)` first creates
  and shares a standalone event (no `recurrence`) with the same details: the
  occurrence's effective values (`event.effective(date)`: the series' fields
  with its `Override` applied) and the series' role list as it is. Each new
  invitee is added as a pending Viewer (`calendar: false`). The new event is
  opened as its own instance, not as a re-key (`replaces: None`, so it can't
  hide the series). Only then does the sender send the appended message
  `EventMessage::DetachOccurrence { date, by }` to the series, where `by` is
  the new event's `EventId`. The two instances can't be changed in one
  message, so if the second message never arrives the occurrence is shown
  twice, never zero times, unless the contacts filter hides the new event
  (see the contacts filter under "Inviting people").
  - The series stores `Exception::Detached { by }`, a variant appended to
    `Exception` (no version bump). `Detached` is handled like `Cancelled`
    everywhere the day is worked out: the occurrence doesn't show, and it
    can't be changed or restored. The first detach wins, and `CancelOccurrence`
    leaves a `Detached` alone. A re-key keeps `Detached` exceptions.
    `DetachOccurrence` is ignored unless the rule picks `date` and the day
    isn't already `Cancelled` or `Detached`; it replaces a `Changed`.
  - The old occurrence's page says "This occurrence moved to its own event."
    with no actions, in the same layout as "This occurrence was cancelled."
  - **Which Events?** On a repeating, non-private event, Attendees > Invite
    people first opens the Which Events? step (This occurrence / Whole
    series) if the user has `Delete` and `Attendee` on the event and the
    occurrence on that date still exists. This occurrence opens the same
    invite picker, which calls `detach_occurrence` on submit; Whole series
    opens the existing form. Otherwise Invite people works as before.
  - If no picked person is new to the event (an empty pick, or only people
    already on it), `detach_occurrence` returns `None` and sends nothing, so an
    empty submit can't split off the day for no reason.
  - The new event's "Created by" is whoever detached it (`init` stores the
    signer). Its Owners are the series' Owners.
  - Because the new event has its own AIR instance, the new person only ever
    holds the key to that one event. A detached event no longer follows later
    changes to the series (for example a rename). Google behaves the same way.
    Detaching needs `Delete` and `Attendee` on the series, so only an Owner or
    Editor can do it.
  - Built in 6e: the attendees' answers for that occurrence
    (`occurrence_responses[date]`) become their answers to the new event, and
    its open time proposals become whole-event proposals (`occurrence: None`)
    with their approvals kept. The series drops both when `DetachOccurrence`
    is applied (it prunes answers and proposals for dates that are no longer
    live occurrences). The new event's `created` is the time it was detached.
- **Cancelling is permanent.** A cancelled occurrence can't be restored or
  changed. `restore_occurrence` and `change_occurrence` do nothing on it.
- **`Option<Option<String>>`** is needed for the optional fields because there
  are three cases: same as the series (`None`), cleared for this occurrence
  (`Some(None)`), or a different value (`Some(Some(..))`).
- **Changing the series later:** an occurrence keeps its overridden fields;
  every other field follows the series. For example, if one Monday was moved to
  Tuesday and the series is then renamed, that occurrence stays on Tuesday and
  takes the new name.
- **Changing the series' time or repeat:** after `SetTiming` or
  `SetRecurrence`, `apply` keeps the exceptions whose original date the new
  rule still picks and **drops** the rest. Kept ones are unchanged (a kept
  `Changed` keeps its own timing). `SetRecurrence` with `None` drops them all
  with the rule. Dropping, rather than keeping them stored but ignored, means
  an old exception can't quietly come back into force if the rule is later
  changed back; a date the rule picks again is then a plain occurrence. The
  whole-series Change time and Change repeat reviews warn first: "N single
  changes will be removed." Cancellations count as single changes.
- **Same as the series:** each occurrence flow builds the new `Override` from
  the occurrence's current one plus the edited field. A field set to the
  series' value is stored as `None`, so it keeps following the series. If that
  leaves every field `None`, the flow sends `restore_occurrence` instead (and
  nothing if the occurrence wasn't changed). `apply` doesn't compare with the
  series; it stores what it's sent.
- **Moving one occurrence:** Change time > This occurrence can move it to any
  date the form allows (today to about a year ahead, End Date as usual), even
  past Until or onto a day that already has an occurrence, which then shows
  both. It shows on its new date only, and is still keyed by its original date.
  Each original date has at most one exception, so a move can't duplicate an
  occurrence.
- **Original date, not new date:** a Monday occurrence moved to Tuesday is
  still keyed by the Monday. That's how the app knows the Monday occurrence
  shouldn't also appear.

Exceptions are stored on the series, not as separate events. A change to one
occurrence is then one message to one instance, and can never get out of step
with the series.

**Per-occurrence answers (step 6e, decided 2026-12-10; built 2026-12-11,
committed `776f32e`).** An
attendee can answer one occurrence of a repeating event differently, for
example declining just next Tuesday. Those answers live in a separate map on
`Event`, `BTreeMap<NaiveDate, BTreeMap<Name, Response>>` (original date, then
attendee), not in `Override`, so editing or restoring an occurrence can't wipe
them. A new message, `RespondOccurrence { date, response }`, is appended to
`EventMessage`. Like `Respond` it needs only a place on the role list, and it
is ignored unless the event still has that occurrence (the rule picks the date
and it isn't cancelled or detached). An attendee with no answer for an
occurrence uses their whole-event response (`Event::response_for`). Adding the
map changed `Event`, so it went into the one `CoconutEventV7` bump at the start
of 6e, together with `created` (see "Versioning plan" in section 2). A new
event's `init` starts with an empty map; a re-key keeps it, pruned. An
occurrence's answers, and any open time proposal for that occurrence, are
dropped when the occurrence is cancelled or detached, moved by
`ChangeOccurrence`, or pruned because `SetTiming` or `SetRecurrence` no longer
picks its date. As built:

- `ChangeOccurrence` drops them only if the occurrence's time actually changed.
  Edit details on an already-moved occurrence re-sends its time, and would
  wrongly wipe the answers otherwise. `RestoreOccurrence` moves a moved
  occurrence back but drops nothing.
- `Respond` doesn't clear the sender's per-occurrence answers, so "Accept >
  Whole series" leaves a declined Tuesday declined. Google resets per-instance
  answers when you answer "All events"; whether Coconut should is open.
- An invitee (`Event::invitation` is `Some`) doesn't see an occurrence in the
  month and Day views if their answer for it, or else for the whole event, is
  Declined. So an invitee who declined the whole series but accepted one
  occurrence still sees that occurrence.
- Busy: the Owner's occurrences they declined for that day count as
  `Cancelled` in their `BusyBlock`. Known gap: an event declined as a whole
  with one accepted occurrence still gets no block.

**Which Events? (step 3b, decided 2026-11-17).** On a repeating event, Edit
details (and the header edit icon), Change time and Delete first open a
one-step radio titled **Which Events?**:

| Choice | Subtitle | What happens |
| -------- | -------- | -------------- |
| **This occurrence** | "Only Tue 1 Dec" (the tapped occurrence's date) | Adds or updates the exception for that occurrence (`change_occurrence`), or for Delete cancels it (`cancel_occurrence`). |
| **This and following events** | "Tue 1 Dec and later" (the tapped occurrence's date) | Splits the series at that occurrence (the client flow `EventRecord::split_series`, cleanup pass, committed `a6e042c`): earlier occurrences stay as they are, and this one and every later one are changed or deleted. |
| **Whole series** | "Every occurrence" | Changes the series itself, as for an event that doesn't repeat. For Delete, the whole event is deleted (`deleted` becomes `true`). |

- This occurrence is first, so it's the default (chk always selects the first
  option).
- The step comes *before* the edit flow, because each edit is its own flow and
  a bumper holds only two buttons. Its submit opens the chosen flow, or acts
  right away (Delete > Whole series) (UI: see 16).
- Events that don't repeat skip the step. Change category, Change privacy and
  Change repeat always change the series, with no step.
- "This and following events" sits between the two (built in the cleanup
  pass, committed `a6e042c`). It's offered on a repeating event for Edit
  details (the button and the header icon), Change time and Delete, only when
  this user may change the repeat (`Recurrence`) and the series can be split
  at the tapped occurrence (`Event::split(date)` is `Some`). So it never shows
  on the first occurrence, where it would do the same as Whole series, and
  not on a monthly "Last <weekday>" occurrence dated the 22nd–28th, where the
  new series' rule would be invalid. Propose new time, answering an invite and
  Attendees' Invite people keep the two-option step.
  - Edit details > This and following is filled with the series' values, not
    the tapped occurrence's own changes; those stay as exceptions on the new
    series.
  - Change time > This and following starts from the series' time on that
    date, can move the start anywhere from today up to Until, and its review
    warns about the single changes the new series drops.
  - Delete > This and following has no confirmation step, like Whole series.
  - After a split that makes a new series (Edit details or Change time), the
    flow closes its pages and the old detail page under it
    (`Outcome::BackAndOpen`) and opens the new series' detail page on its
    first remaining occurrence (skipping cancelled or detached dates), so a
    retimed rest opens on its new date. If none remain, it returns to the parent
    list. `split_series`
    returns the new series' record for this, and `None` when nothing was split
    off (first occurrence, delete, no change), which goes back one page as
    before. Delete > This and following goes back to the day screen as before.
    See the `split_series` flow in section 2.

A changed occurrence's detail page shows the line "This occurrence was
changed." above the table, a **Series time** row when its time differs from
the series' time for that date, and a **Restore** action after the edit
actions. Restore sends `restore_occurrence` at once; it isn't permanent, so the
occurrence can be changed again (UI: see 17). If the occurrence is cancelled
while its page is open (from another device), the page says "This occurrence
was cancelled." with no actions. A detached occurrence's page says "This
occurrence moved to its own event." with no actions (step 6d).

#### `Category`

`Category` separates work events from personal ones. The views show it as a
text label, "Work" or "Personal". There are no category colors, because chk
can't color list rows or tables (UI: see 07, 11, 18, 19).

```rust
pub enum Category {
    Work,
    Personal,
}
```

New events default to `Personal`; they can be reclassified with Change category.

------

## 2. Event methods

### Methods on `Event`

Getters for every field except `deleted`:

| Method | Signature | What it does |
| -------- | ----------- | -------------- |
| `title` | `fn title(&self) -> &str` | Returns the title. |
| `timing` | `fn timing(&self) -> &Timing` | Returns when the event happens. |
| `location` | `fn location(&self) -> Option<&str>` | Returns the location, if there is one. |
| `info` | `fn info(&self) -> Option<&str>` | Returns the notes, if there are any. |
| `attendees` | `fn attendees(&self) -> &[Attendee]` | Returns the attendees. |
| `link` | `fn link(&self) -> Option<&str>` | Returns the link, if there is one. |
| `recurrence` | `fn recurrence(&self) -> Option<&Recurrence>` | Returns how the event repeats, if it does. |
| `category` | `fn category(&self) -> Category` | Returns work or personal. |
| `time_proposals` | `fn time_proposals(&self) -> &[TimeProposal]` | Returns the open time proposals. |
| `occurrence_responses` | `fn occurrence_responses(&self) -> &BTreeMap<NaiveDate, BTreeMap<Name, Response>>` | Returns the answers to single occurrences (6e). |
| `private` | `fn private(&self) -> bool` | Returns whether the event is private. |
| `created_by` | `fn created_by(&self) -> Name` | Who created the event. |
| `last_changed_by` | `fn last_changed_by(&self) -> Name` | Who last actually changed the event. |

There's no public getter for `deleted`; only `EventRecord` (in the same
module) checks it. `created` has no getter either; only `Agenda` reads it.

Answer and proposal helpers (6e), and splitting a series (cleanup pass):

| Method | Signature | What it does |
| -------- | ----------- | -------------- |
| `response_for` | `fn response_for(&self, name: Name, date: Option<NaiveDate>) -> Option<Response>` | `name`'s answer for the occurrence whose original date is `date`, if they gave one, else their whole-event answer. `None` if they're not on the role list. |
| `counterparty` | `fn counterparty(&self, proposal: &TimeProposal, name: Name) -> bool` | Whether `name` has a say on `proposal`: an Owner, or someone invited to the event (`calendar: false`) who accepted the time it would change (for one occurrence, their answer for it). Never the proposer, never a layer entry. |
| `agreed` | `fn agreed(&self, proposal: &TimeProposal, name: Name) -> bool` | Whether `name` has agreed. The Owners answer as one: once the proposer or any Owner has agreed, they all have. |
| `waiting` | `fn waiting(&self, proposal: &TimeProposal) -> BTreeSet<Name>` | The counterparties who still have to agree, worked out now. The first Owner stands for all Owners. Empty once it can go through. |
| `split` | `fn split(&self, from: NaiveDate) -> Option<(Recurrence, Event)>` | "This and following events" from `from`: the rule that ends this series the day before, and the rest as a series of its own starting on `from` at the series' time. The rest keeps the role list and everyone's whole-event answers, and takes the exceptions, single answers and occurrence proposals on or after `from`; whole-series proposals aren't carried. `None` if `from` isn't an occurrence after the first, or the rule can't start on it. `Recurrence::split(start, from)` does the same for the rule; a `count` goes down by the rule dates before `from`. |

Helpers for the new-event forms:

| Method | Signature | What it does |
| -------- | ----------- | -------------- |
| `window_start` | `fn window_start() -> NaiveDate` | The first day of `Timing::today()`'s month, where the month list starts. |
| `date` | `fn date(input: &str) -> Option<NaiveDate>` | Reads a `DD-MM` date as the first such date on or after today (`Timing::today()`): `date_from(input, today)`. Used for every first date (Date, First Day). `None` if the input isn't a valid date. |
| `date_from` | `fn date_from(input: &str, earliest: NaiveDate) -> Option<NaiveDate>` | Reads a `DD-MM` date as the first such date on or after `earliest`: it tries `earliest`'s year, then the next year. `None` if neither gives a valid date on or after `earliest` (e.g. `29-02` when the next 29 February is more than a year away). |
| `time` | `fn time(input: &str, after: Option<NaiveTime>, later_day: bool) -> Result<NaiveTime, &'static str>` | Reads a clock time after trim, case-insensitive. Accepts 12-hour forms such as `9:30 AM`, `9:30am`, `9:30 pm` and `9am` (missing minutes mean `:00`; hour 1–12; `12 AM` is 00:00, `12 PM` is 12:00) 24-hour `21:30` or `09:30` (hour 0–23, no meridiem), and 3 or 4 digits with no colon whose last two are the minutes, with or without a meridiem (`930` and `0930` are 09:30, `2130` is 21:30, `930pm` is 21:30, `1230am` is 00:30; hour 0–23 without a meridiem, 1–12 with one). A bare 1–2 digit number such as `9` is ambiguous and invalid. `Err("Type a time like 9:30 AM or 9:30 PM.")` if unreadable (e.g. `13:00 pm`, `9:75`, `960`, `2400`, `1330pm`); the form shows the error as-is. With `after` (End Time passes the start; Start Time passes `None`), a time with no meridiem, hour 1–12 and no leading zero (`130`, `1:30`, `1000`; not `0130` or `01:30`) is AM or PM, whichever comes first on the clock after `after`, wrapping past midnight; if either equals `after`, that one is used, so the equal-time error still shows. With `later_day` (Change time's End Date is after the start date), such a time is `Err("Add AM or PM, like 10:00 AM.")` instead. A typed AM/PM, an hour of 0 or 13–23, or a leading zero means exactly what was typed. |
| `from_states` | `fn from_states(states: &[State], dates: DateScope, details: &EventDetails) -> Option<Event>` | Builds an `Event` from the Regular new-event form's inputs (the only creation form), in the device's time zone: `Text(title)` then the timing steps only. Location, Info and Link are not in `states`: they are copied from `details`, the validated draft saved on Additional options (all `None` by default). The timing steps' shape is fixed by `dates`, not detected: `[Enumerator(date), Enumerator(start), Enumerator(end)]` for `DateScope::Window` (the month's Create Event) and `[Enumerator(start), Enumerator(end)]` for `DateScope::Day` (a Day view's). `DateScope::read` takes the start date off them, then `Timing::from_start` reads the two time lists. It never reads repeat steps: the event has no `recurrence` (Change repeat adds one). Sets `deleted: false`. `None` if the Date index is past the list or the timing reader returns `None` (a stale or invalid timing answer); it never panics on form input. It only ever reads form inputs, never AIR data. |
| `EventDetails::from_states` | `fn from_states(states: &[State]) -> Option<EventDetails>` | Reads the Additional options page's `[Text(location), Text(info), Text(link)]`: Location and Info through `optional`, Link through `Event::web_link`. `None` if the Link is invalid, so no invalid link is kept. |
| `optional` | `fn optional(input: &str) -> Option<String>` | Trims a text. Returns `None` if it's empty. The forms and `apply` both use it, so they share one rule. |

Helpers for occurrences (`date` is always an occurrence's original date). They
return `Option` where an occurrence can be missing, so a view never unwraps
one:

| Method | Signature | What it does |
| -------- | ----------- | -------------- |
| `series_timing` | `fn series_timing(&self, date: NaiveDate) -> Option<Timing>` | The series' timing moved to `date`, ignoring exceptions. `None` if the rule doesn't pick `date`. An event that doesn't repeat has one, on its start date. |
| `occurrence` | `fn occurrence(&self, date: NaiveDate) -> Option<Timing>` | The occurrence's effective timing: its own if it was moved, else `series_timing`. `None` if there's none or it was cancelled. |
| `exception` | `fn exception(&self, date: NaiveDate) -> Option<&Exception>` | The occurrence's exception, if it has one. |
| `changes` | `fn changes(&self, date: NaiveDate) -> Option<&Override>` | The occurrence's `Override`, if it was changed (not cancelled). |
| `effective` | `fn effective(&self, date: NaiveDate) -> Option<Event>` | The occurrence as an `Event` of its own: a copy of the series with its `Override` applied, for the detail page and Edit details. `None` if there's none or it was cancelled. |
| `dropped` | `fn dropped(&self, timing: &Timing, recurrence: Option<&Recurrence>) -> usize` | How many exceptions `apply` would drop if the series became `timing` with `recurrence` (`None`: all of them). For the reviews' warning line. |
| `dropped_by_timing` | `fn dropped_by_timing(&self, timing: &Timing) -> usize` | `dropped` for a whole-series Change time, whose rule follows the new start as in `SetTiming`. |

`Override` has getters `title`, `timing`, `location`, `info` and `link`,
`is_empty` (nothing differs), and one setter per field that also takes the
series' value and stores `None` when they're equal (e.g. `set_title`,
`set_timing`, `set_link`). `location`, `info` and `link` return
`Option<Option<&str>>`: `None` means "same as the series", and `Some(None)`
means "cleared". `normalised` trims those optional text fields with
`Event::optional`.
`Recurrence` has `exceptions()` and `rule()` (a copy without exceptions, to
compare with a rule a form built).

### Methods on `Timing`

| Method | Signature | What it does |
| -------- | ----------- | -------------- |
| `device_zone` | `fn device_zone() -> Tz` | The device's time zone, or UTC if the device reports one that `chrono-tz` doesn't recognise. |
| `today` | `fn today() -> NaiveDate` | Today's date in the device's time zone (`device_zone`). `Event::window_start` (still in the API) is the first day of this month; `Event::date` reads a `DD-MM` on or after today; Change repeat's Until earliest is `max(start, today)`; the month's Today marker and the Day view's Create Event button (today or later) also use it. |
| `format_time` | `fn format_time(time: NaiveTime) -> String` | A clock time as 12-hour `h:mm AM/PM` (`"%-I:%M %p"`): "9:30 AM", midnight "12:00 AM", noon "12:00 PM". Used in review tables, save confirmations, and `EventScreen::when`, where full minutes avoid ambiguity. |
| `format_short_time` | `fn format_short_time(time: NaiveTime) -> String` | A list row's time: drops ":00" on the hour (`"%-I %p"`, e.g. "11 PM", "12 AM"), otherwise the same as `format_time` (`"%-I:%M %p"`, e.g. "9:30 PM"). |
| `is_valid` | `fn is_valid(&self) -> bool` | `AllDay`: `last_day` is on or after `first_day`. `Timed`: both times can be worked out in `time_zone`, and `end` is after `start`. `apply` and both forms use this one rule. |
| `from_times` | `fn from_times(date: NaiveDate, start: NaiveTime, end: NaiveTime, time_zone: Tz) -> Option<Timing>` | The regular form's timing: ends on `date`, or the next day if `end` is earlier than `start`. `None` if they're equal. Callers still check `is_valid`. |
| `from_states` | `fn from_states(states: &[State], time_zone: Tz) -> Option<Timing>` | Reads a typed Date or First Day with `Event::date`, then the rest with `from_start`. Used by Change time and the request form; the new-event form no longer uses it (`DateScope::read`). `None` if Date doesn't parse or `from_start` returns `None`. |
| `from_start` | `fn from_start(day: NaiveDate, states: &[State], time_zone: Tz) -> Option<Timing>` | Reads the timing steps after Date or First Day, starting on `day` as-is (year included): Last Day (`AllDay`, `State::Number`, by `Event::date_from` from `day`); Start Time and End Time as two `State::Enumerator` indexes (the new-event form: decoded by `TimeList::time(start)` and `TimeList::time(end)`, then the overnight rule of `from_times`; equal times give `None`); Start Time and End Time as `State::Text` (the request form: the end read with `Event::time(end, Some(start))`, then the same overnight rule); or Start Time, End Date and End Time (Change time; times are `State::Text`, End Date is `State::Number` by `Event::date_from` from `day`; End Time is read with `later_day` = End Date after `day`, as its validator did). The Day view's Create Event already has the date, so its forms skip Date / First Day and call this. It re-runs every check the steps make, because a step isn't guaranteed to be re-checked when an earlier answer changes (pelican_ui does re-validate on navigation today, but that's undocumented): End Date / Last Day must resolve at most 28 days after `day`, both times must parse with the same `after` / `later_day` as their steps, the overnight rule's times must differ, and the result must pass `is_valid`. `None` if any check fails; never panics (step 4m). |
| `TimeList::time` | `fn time(index: usize) -> NaiveTime` | Both creation time lists use the same chronological mapping: index 0 is midnight and the 95th index is 11:45 PM. Each index advances 15 minutes. Labels and decoding use the same mapping. |
| `TimeList::step` | `fn step(self) -> Get` | A scrollable single-choice page using chronological quarter hours, with Start preselected at 9:00 AM and End preselected 30 minutes after Start (the default wraps at midnight). CHK's initial choice reveal scrolls the selected row to the top of the list, as near as the content allows, so earlier times are reached by scrolling up. Choices are checked together at review and save (`Timing::from_start`). |
| `DateScope::new` | `fn new(day: Option<NaiveDate>) -> DateScope` | Captures the new-event form's date scope when `NewEvent::form` builds it: `Day(day)` for a Day view, else `Window(Timing::today())`. It is `Copy`, and the form's review, success and submit closures all use this one value, so today is never read again while the form is open (midnight or a time-zone change can't shift the list under a chosen index). |
| `DateScope::step` | `fn step(self) -> Option<FormItem>` | The Date list's `FormItem::enumerator` ("Date"), opening on index 0 (today): one row per day from the captured today through the last day of the month view's 13th month (`today.with_day(1)` plus 13 months, exclusive; about 396 rows, leap days and year changes by `NaiveDate` arithmetic). Row 0 is "Today" and row 1 "Tomorrow", each with the full date as the subtitle ("Tuesday, 22 December 2026"); the rest are titled "Wed 23 Dec 2026". `None` for `Day`. |
| `DateScope::read` | `fn read(self, steps: &[State]) -> Option<(NaiveDate, &[State])>` | Splits the timing steps into the start date and the steps after it. `Day(day)` returns `day` and all of `steps`; `Window` resolves the leading `Enumerator(index)` as `today + index` days, `None` if that is past the window's last day. |
| `in_zone` | `fn in_zone(&self, zone: Tz) -> Option<(NaiveDateTime, NaiveDateTime)>` | The start and end as clock times in `zone`. `None` for an all-day event. |
| `covers` | `fn covers(&self, date: NaiveDate, zone: Tz) -> bool` | Whether any part of the event falls on `date` in `zone` (days are half-open). All-day events ignore `zone`. |

`in_zone` and `covers` expect a `Timing` that `is_valid`, which is true of
every stored event because `apply` checks it. On a `Timed` value whose times
can't be worked out, they panic.

### Methods on `Category`

| Method | Signature | What it does |
| -------- | ----------- | -------------- |
| `options` | `fn options() -> [Category; 2]` | The categories in the order the Change category picker lists them, `Personal` first. |
| `label` | `fn label(self) -> &'static str` | `"Work"` or `"Personal"`. |

### RAMP stack migration (2026-12-22)

The views moved to EllaCouch20's RAMP refactor: chk is now presentation-free
(`Activity::view`, `collect`, `view_and_edit`, `Outcome`, `Get`, `Value`,
`Action`) and pelican-chk renders it. No Coconut contract, message, init,
field or contract id changed, so stored events, settings, busy times and
requests read as before. This section supersedes the historic UI text below
wherever they disagree (the Today button, keypads, `Form`/`Review`/`Success`
pages, `fit_label`, `Page::watching`); that text is kept as history and the
rest of it describes behaviour that carried over.

Status: the latest isolated refactor passes `cargo check --all-targets --locked`,
`cargo clippy --all-targets --locked`, and `cargo build --locked` on macOS.
On iPhone, Month scrolling, regular event creation and editing, Today from
off-screen dates, Review Back, saving Additional options (Location), and
returning to the event after Edit Save passed. Today initially scrolled to
the wrong day because `ActivityView::reveal` laid out the newly loaded rows
using stale requested sizes. It now requests sizes before each layout.
Sharing, contacts and broader recurring-event and invite flows still need
device regression tests before TestFlight. A fresh chk `Accounts` defaults
to a **public** profile (`chk/src/air/account.rs:27`), so use a separate
development installation when testing the breaking profile schema.

Dependencies: the stack's crates on crates.io predate the refactor, so
`Cargo.toml` declares version requirements and temporary `[patch]`
overrides to pinned sibling checkouts; it is not yet publishable.
`bash scripts/bootstrap-siblings.sh` clones each missing sibling next to this
repo at its pinned commit, or checks that an existing one is at that commit
with only its patch applied, and stops otherwise. It then checks `../winit` is
ramp-winit 0.30.15 (crate SHA-256
`c6b3b191f1e8adc40ecef2ff2325afb06c4a71388e8c719daf311de86c5bd11e`) plus the
iOS workaround patch, and runs `cargo metadata --locked`. `scripts/patches`
holds `chk.diff` (base `5b3eaca45ec5f5056fc0e306d36e57981f703100`) and
`pelican-chk.diff` (base `286d166b13e320624ad9f6b52c860976acde5523`) and
`ramp-winit-0.30.15.diff`, the iOS winit workaround. The winit patch rebuilds
`../winit` exactly from the crate. The script passed both against the existing
checkouts and from a fresh parent folder (11 shallow, exact-commit GitHub
fetches; three patches; `cargo metadata --locked`; unchanged lockfile).

Changed:

- **Entry point.** `CoconutCalendar` implements `chk::App`: Home, Invites and
  People are `Root::general` roots, run by `pelican_chk::run!`.
- **Data model API.** The data model takes `&Air` (`ctx.air()`, the current
  account) instead of `&mut Context`. `Agenda::new(air, settings)` lists the
  `EventRecord`, `Busy` and `Profile` instances itself. Forms read
  `chk::Value` (`from_values`) instead of `State` (`from_states`).
- **Live views.** A view rebuilds from its instance sources
  (`MonthScreen::sources`: `EventRecord`, `Busy`, `Settings`, `Profile`,
  `PublicProfile`, plus `MeetingRequest` where requests show) instead of
  `Page::watching`. The 4-watch limit is gone.
- **Steps.** A multi-step form is one `Activity::collect`: one page per
  step under the form's title. A list step's label isn't drawn, so the
  Start Time and End Time lists name themselves in their first row and in
  their initial row. A
  step that fails its check, or steps that fail together (equal start and
  end, the current time on Propose new time, a time the owner is busy for a
  meeting request), keep you on the last step with the reason, instead of
  showing it on the review.
- **Typed dates and counts.** chk has no number keypad. Date, End Date,
  First Day and Last Day are typed `DD-MM` text steps ("Date (DD-MM)") in
  Change Time and the meeting request; Propose Time uses choice lists
  instead. How Many Times? is an optional text step ("Number of times (blank for no
  end)") taking 0 to 999. 0 or blank means no end.
- **Reviews.** A review is a View with **Continue**, opened by the steps'
  finish as `Outcome::Next`, the next page of the same form. Back from a
  review returns to the last step with every answer kept; finishing the steps
  again replaces the review. This applies to the New Event, Propose Time,
  Change Time, Change Repeat, Request, Add Person and Change Role reviews.
- **Success pages.** Success is chk's confirmation (`EventScreen::done`). It
  replaces the steps and the review, so its Done returns to the page the form
  was started from.
- **Edit pages.** Edit details (whole series, one occurrence, or this and
  following events), Rename and Rename (you) are `view_and_edit_then` pages.
  Save is on only when a value changed, and a successful save normally returns
  (`Outcome::Back(1)`) to the event's detail page or the person's page. On a
  repeating event the scope step ("Which Events?") is replaced by the edit
  page. When This and following makes a new series, Save replaces the old
  detail with the new series' detail (`Outcome::BackAndOpen(2, activity)`).
  Back leaves without saving. Other `view_and_edit` pages are unchanged.
- **Additional options.** The New Event Review is static and core-only
  (Title, Category, timing), built once from the validated event, so it never
  shows Location, Info or Link and can't go stale. Its Additional options
  button opens a page filled from the latest saved draft. The draft is made
  with the form (`NewEvent::activity`), not with each review, so saved values
  survive Back to the steps, changed core answers and a new review; a new form
  starts with an empty draft, and Back from the page without Save discards its
  edits. It is a
  `view_and_edit_then` page (opt-in; other edit pages are unchanged): Save
  replaces the draft only and returns to the review (`Outcome::Back(1)`); Back
  discards unsaved changes. Continue reads the latest draft, validates the
  values again and creates the event once.
- **Header and bottom buttons are fixed when a page opens**, so each one
  checks again when tapped. The event page's edit icon says "You can no longer
  edit this event." once this user can't. Invite people checks on opening and
  on finishing that the event still exists and this user can still invite
  (`AttendeesScreen::managed`). Agree / Decline on a proposal send only while
  the proposal is still open and this user's to answer; Accept / Decline on a
  meeting request rely on `MeetingRequest::accept` / `decline`, which ignore
  an answered request. Each closes the page after the tap, since the buttons
  can't disappear.
- **Today.** The month's Today button scrolls today's row to the top, or as
  near as the list allows, and the month stays there until scrolled
  (`Outcome::Reveal` with the row's id, `Id::hash(&day)`). Without that row,
  such as on a list built before midnight, nothing moves.
- **Cancel.** Confirm pages (Hide, Block, Remove, Remove Someone) use chk's
  Cancel.
- **Person Removed.** It shows the person removed and the event count in one
  message. Remove opens its confirm page as the next page of the person's
  page, so Person Removed replaces both and its Done returns to People, as
  before.
- **Contacts and profiles.** chk's `Profile` is now `Profile.v2` (init = the
  person's name). The old chk profile was `Profile.v1`
  (`Id::hash("Profile")`). Ella confirmed the change is intentionally breaking:
  there is no migration, and profiles and contacts are expected to be rebuilt.
  `Profile::get` and chk's avatar drawing make a private
  profile for anyone without one, and any profile makes its person a contact
  (`Agenda::new`). So Coconut looks profiles up without making them
  (`PeopleScreen::profile`), and draws chk's avatar only for people with a
  profile here. Add Person and Invite people pick from
  `Profile::selectable_contacts`. New contact (paste, or scan with
  `Get::scan_qr`) checks `Profile::validate_contact`, then makes the profile
  with `Profile::open`.
- **Public profile exchange.** `Profile::for_air` shows a random local alias for
  anyone whose `PublicProfile` hasn't been shared with this user, so usernames
  differed between devices. When this account's profile is public,
  `PeopleScreen::share_profile` shares only this user's own `PublicProfile`
  (`PublicProfile::own`, made only if someone is left to share with) with
  people this user explicitly gave access: Add Person on its committed
  Review, Invite people (including a detached occurrence, only invitees who
  joined it), and a new event's actual attendees, including People defaults,
  which repairs grants made before this. It skips this user, anyone in the
  hide list (`Settings::hidden_senders`) and anyone this user blocked in chk
  (`Block`). Nothing is shared on opening the app, reading, scanning a QR
  code or New contact alone, or for a private profile. Nicknames and the
  alias shown until a real profile arrives are unchanged, and no role,
  permission or contract changes. Accepting a meeting request, changing a
  role and declining do not share, since the requester is already an
  Availability member who got it at Add Person.
- **Removed.** `DayScreen::fit_label` is gone (chk has no window or theme);
  long values are cut by the renderer. `src/month/today.rs` (`MonthPage`) is
  gone.

Local patches to chk and pelican-chk (`scripts/patches`), each to go
upstream:

- `chk::Outcome::Next(Activity)`: opens an activity as the next page of the
  current flow. pelican-chk inserts its pages after the current one, so Back
  returns to that page as it was left, and a later `Back(n)` or
  `Confirmation` treats the two as one page.
- `chk::Outcome::Reveal(Id)`: scrolls the current view to the list item with
  that id. pelican-chk loads the lazy rows around it, lays the page out and
  scrolls by the row's measured top (`ActivityView::reveal`).
- `chk::Activity::view_and_edit_then`: a `view_and_edit` whose save returns
  an `Outcome`. `view_and_edit` is unchanged (its saves return
  `Outcome::None`).
- pelican-chk's collect reads values only from the steps sharing the
  submitted step's finish (`Rc::ptr_eq`), so a review or a second collect in
  the same flow doesn't add or duplicate answers.

Upstream issues still open:

- chk has no scroll-to-item (ramp-stack/chk#3); `Outcome::Reveal` is the
  local answer.
- A collect's `Outcome::Open` replaces the steps, so a review can't go back to
  them; `Outcome::Next` is the local answer.
- `view_and_edit`'s save can't navigate; `view_and_edit_then` is the local
  answer.
- A View's primary, secondary and header actions are fixed when it is built,
  so they can't disappear after an answer (see the bullet above).
- pelican-chk mixed the values of every page in a flow into a collect's
  finish.
- `Profile::get` and `Visual::Identity` create a profile for anyone without
  one, which makes them a contact.
- The refactored crates aren't on crates.io, so Coconut needs path
  dependencies and pinned sibling checkouts.
- The iOS build needs the local ramp-winit 0.30.15 workaround (the winit
  patch).

------

### The new-event forms

The month screen has two buttons, **Create Event** and **Today** (UI: see 01);
only Create Event opens a form. Today and later Day views have only a Create
Event button at the bottom (today from `Timing::today()`). On an empty such
day it sits under the centred "No events on this day." A past day has no
button (UI: see 18).

Create Event, on the month or a Day view, opens the **Regular form** directly: a timed event with no
repeat, which is what most events are. There's no event-type picker (removed
2026-12-22, Gus; see the history below). `NewEvent::form(theme, settings, day,
width)` builds it as a `Form::flow` and the button opens it, so Back from its
first step (Event Title), and Done after Create, return to where Create Event
was tapped: the month, or the Day view, which then shows the new event. The
width is the window's, for the review's table. A chk form can't have optional
or conditional steps, so it is one field per page (UI: see 03):

| Form | Steps |
|------|-------|
| Regular (timed, no repeat) | Event Title, Date, Start Time, End Time (Date, Start Time and End Time are scrollable lists, not typed; see below), then the review and success pages |

This is the only creation flow. From a Day view, Date is skipped and the start
is that day (the full `NaiveDate`, year included, never re-parsed from
`DD-MM`, so a day in the 13th month keeps its year; past days work). Start Time and End Time
stay. Not counting the review and success pages, that's 4 required input steps
from the month and 3 from a Day view. Location, Info and Link are no longer
steps (changed 2026-12-22, Gus, from Jack's feedback); they are optional and
live behind **Additional options** on the review (below).

- **Additional options (2026-12-22).** The New Event Review has a visible
  **Additional options** action button (labelled `QuickAction`, Edit icon)
  under the table, built by `NewEvent::options`. It is static: the review shows
  only the core answers (Title, Category, timing) and never the optional
  values, because chk's `ReviewPage::on_change` caches the review and does not
  rebuild it when the core answers are unchanged on return, so showing them
  would go stale. The button is always there, on a normal review too; opening
  it is optional and saves, creates and sends nothing. It opens one page,
  **Additional options**, with Location, Info and Link together (an
  `EditPage` from `Form::page`, built fresh on every tap and filled with the
  draft's values at that moment). Link keeps the **Paste** action and is
  validated by `Event::web_link` as below; Save is off until something changes
  and while Link is invalid. Save (`EventDetails::from_states`) trims each
  field, stores a blank as `None`, replaces the draft and returns to the
  review (`EventScreen::back()` run inside the submit, because chk's edit pages
  discard the `FormComplete` a submit returns). Back from the page uses
  ordinary navigation and leaves the draft as it was. Reopening shows the saved
  values, and Save with a field blanked clears it. Going back through the
  required steps and forward to the review keeps the saved details.
- **Creation draft.** The saved details live in one
  `Rc<RefCell<EventDetails>>` made inside `NewEvent::form`, so each Create
  Event tap starts with none and cancelling the whole form discards them. It is
  shared only by the review's button and the form's submit and success
  callbacks (chk calls them separately), and those read it when they run, never
  a captured copy. `EventDetails` (`calendar.rs`, `Default` = all `None`) holds
  `location`, `info` and `link` with getters; it is not serialized and adds no
  AIR message or protocol change. Continue creates exactly one event
  (`EventRecord::create`) carrying the draft's details, or `None` for all three
  by default, with no extra messages.

An all-day, repeating or repeating all-day event is made by saving the Regular
event, then using **Change time** (Timed / All-day, UI: see 09, 10) and
**Change repeat** (UI: see 15) on its detail page. All four combinations stay
possible. The Last Day, End Date and 28-day rules below now apply through
Change time.

*History (obsolete as creation flows).* Until 2026-12-22 the Regular form also
had Location, Info and Link as three required-to-pass steps after End Time (7
steps from the month, 6 from a Day view), and `Event::from_states` read them
from the last three answers. The month's Create Event used to open
an **event-type picker**, a one-step `Form::flow` with a radio list
(`FormItem::enumerator`) of Regular, All-Day, Repeating and Repeating All-Day,
whose submit returned `FormComplete::Return`, popping the picker and pushing
the chosen form (UI: see 02, 04, 13). The other three forms were All-day
(Event Title, First Day, Last Day, Location, Info, Link: 6 steps from the
month, 5 from a Day view), Repeating (Regular plus Repeats and How Many
Times?: 9 and 8) and Repeating All-Day (All-day plus the same two: 8 and 7).
The code is now `NewEvent::form` only. `Event::from_states(states, dates,
details)` reads only the Regular shape: Title and the timing steps from
`states`, plus the saved `EventDetails`; `Timing::from_states` / `from_start` and `Recurrence::from_states`
stay generic for Change time, Change repeat and the request form.

- **Creation form Date list (2026-12-22).** From the month, Date is a
  scrollable single-select list (`FormItem::enumerator`, via
  `DateScope::step`), not the `DD-MM` number keypad. This is a local workaround
  for the keypad problem in Pelican UI issue #18
  (https://github.com/ramp-stack/pelican_ui/issues/18); it adds no library API
  or dependency and can go when that is fixed. It lists every day from today
  through the last day of the Month view's 13 months (this month plus 12), so
  the years are explicit and leap days and year changes follow `NaiveDate`.
  Row 0, today, is the default: "Today" with the full weekday, day, month and
  year; row 1 is "Tomorrow" the same way; the rest read "Wed 23 Dec 2026".
  `DateScope::new` reads today once when the form is built, and the review,
  success and submit all decode the chosen index with that same value, so the
  list never shifts after midnight or a time-zone change. An index past the
  list (impossible from the form) gives "Go back and check the dates and
  times." / "Event not saved.". chk's radio list creates every row up front, so
  the roughly 396 rows may be slow to open: watch it when hand-testing. Only
  the month's creation form changed; Change time, the proposal and request
  forms keep the typed Date and their rules.
- **Creation form time lists (2026-12-22).** The Regular form's Start Time and
  End Time are not typed. Each is a scrollable single-select list
  (`FormItem::enumerator`, via `TimeList::step`) of 96 quarter-hour choices
  with 12-hour AM/PM labels ("9:00 AM", "12:15 AM", "12:00 PM"). Both lists
  run from midnight to 11:45 PM; Start preselects 9:00 AM, shown at the top of
  the list, with earlier times above it, reached by scrolling up. End is `TimeList::End(start)`, carrying the chosen Start's index:
  it preselects 30 minutes after that Start, wrapping the default at midnight
  (Start 9:00 AM preselects 9:30 AM; Start 11:45 PM preselects 12:15 AM).
  Gus approved the chronological order and retained the duration on 2026-12-23. The form is two
  collects: Title, Date and Start Time, whose Continue opens End Time as the
  next page, built from the chosen Start. Its Continue keeps the first
  answers, appends the End choice and checks the whole (`Event::from_values`),
  then opens the review. Back from the review returns to End Time with its choice kept;
  Back from End Time to Start Time and Continue again builds a new End Time that
  opens on the new default (an earlier End choice is not kept). The optional
  details draft and the success page's origin are unchanged. One mapping
  (`TimeList::time`) makes the labels and decodes the chosen index. The overnight rule below is unchanged: an End
  Time earlier than Start Time means the next day. End Time equal to Start
  Time (reachable: for example Start 10:00 AM and End 10:00 AM)
  can't be refused at the step, because chk gives an enumerator no validator.
  It and any timing that `Timing::is_valid` rejects (a resolved end that isn't
  after the resolved start; the existing DST rules are unchanged: a clock time
  that doesn't exist moves forward one hour, and a repeated one uses the
  first) are caught at End Time's Continue ("Go back and check the dates and times.",
  shown on End Time) and again at the review's Continue ("Event not saved."). **Only creation changed.** Change time
  (Start Time and End Time) and the request form keep the typed steps and
  rules below, so exact-minute times such as 9:07 AM can still be set there;
  an existing event's times are never rounded to a quarter hour.
- In Change time and the request form (not the new-event form), dates are
  `DD-MM` (`Event::date`) on the number keypad, and Start Time and
  End Time are text steps (`FormItem::text`, placeholder "9:30 AM"): chk's
  time keypad is a four-digit `HH:MM` pad with no letters. `Event::time`
  accepts 12-hour forms (`9:30 AM`, `9:30pm`, `9am`), 24-hour `21:30`, and
  times without a colon (`930`, `2130`, `930pm`). Invalid input shows "Type
  a time like 9:30 AM or 9:30 PM." and turns Continue off.
- End Time with no AM/PM and an hour of 1–12 (no leading zero) takes
  whichever of AM or PM comes first after Start Time (step 4k): start 9:30 AM,
  end `130` is 1:30 PM and `1000` is 10:00 AM; start 10 PM, end `200` is
  2:00 AM the next day; start 1:30 PM, end `1130` is 11:30 PM. A typed AM/PM
  (`130 AM`), an hour of 0 or 13–23 (`1330`), or a leading zero (`0130`) means
  exactly what was typed. Start Time never infers: `930` is 9:30 AM. The
  overnight rule below then applies to the chosen time.
  Date / Last Day / End Date / Until stay on the number keypad.
- The new-event forms have no End Date step (Gus, 2026-11-16). The end date
  is worked out from End Time: if End Time is later than Start Time, the event
  ends on Date; if it's earlier, the event ends the next day (11:00 PM to 1:00 AM
  is an overnight event). An End Time equal to Start Time is an error: the
  request form's typed step says "Must be different from the start."; the
  new-event form's lists can't say it, so the review and save refuse it. So a timed event made with this form lasts
  under 24 hours. Longer timed events are made by changing the end with
  Change time (UI: see 09), which keeps its End Date step; events with set
  hours on several days are a daily repeating event (step 3a); and whole days
  are an All-day event.
- A typed Date or First Day (Change time, the request form) is the first such
  date on or after today (`Event::date`), so it runs from today to about a year
  ahead. The new-event form's Date list covers today to the end of the Month
  window instead.
- Last Day (and Change time's End Date) is the first such date on or after
  the start date (`Event::date_from`). If that's more than 28 days after the
  start, the error is "Must be on or after the start.": a date typed before the
  start comes out about a year later, so it hits this error. For example, First
  Day `30-12` and Last Day `02-01` is 2 Jan of the next year; First Day `17-11`
  and Last Day `16-11` is an error. The 28-day limit is a form rule only: it
  isn't in `Timing::is_valid` or `apply`, so longer events from elsewhere are
  still accepted. End Time is checked with `Timing::is_valid`.
- A chk validator only sees its own step. So the later steps read the earlier
  answers from state the form's validators share. An invalid answer shows an
  inline error and turns Continue off (UI: see 03).
- The review and save re-read every timing answer (`Event::from_states`), so a
  stale answer (one accepted before an earlier step changed) can't crash or be
  saved (step 4m). The review then shows only "Go back and check the dates and
  times."; Continue saves nothing and opens the Success page with an error icon
  and "Event not saved." (chk can't keep you on a review that has a Success
  page after it).
- Date and time inputs can't be pre-filled, so End Time is typed every time in
  Change time and the request form. The new-event form's Start list opens on
  9:00 AM and End opens 30 minutes after the chosen Start, and nothing is typed.
- The review shows the full end date and time, so a wrong overnight guess is
  caught before saving.
- The new-event forms have no Category step: every new event is `Personal`, and
  Change category on the event detail page is the only way to reclassify it.
- The new-event review shows Title, Category (the default, `Personal`) and the
  timing (Start, End and Time zone), plus the Additional options button; it
  never shows Location, Info or Link (see Additional options above). The event
  detail page shows them if filled in.
  (All-day events, made with Change time, have no time-zone row, because their
  dates are the same everywhere; UI: see 05.) Long values are shortened with "…" to fit
  (`DayScreen::fit_label`). On the Additional options page and Edit details,
  a blank Link is valid and stored as `None`. Otherwise it must be a web
  address (`Event::web_link`): one token, an http or https scheme (`https://`
  is added if there is none; other schemes such as `mailto:` are refused), a
  host with a dot whose parts are letters, digits and hyphens and don't start
  or end with a hyphen, then an optional `:port` and path. Anything else shows
  "Enter a full link, like https://meet.google.com/abc" and turns Continue
  off. On the Additional options page it has a **Paste**
  action ("Paste clipboard") that puts the clipboard text into the field.
  Edit details has no Paste. No invalid link is kept: Save is off while it is
  invalid, and `EventDetails::from_states` also returns `None` for one.
- The success message names the start date and time ("Event saved for 23 Nov
  2026 at 9:00 AM"). Done returns to where Create Event was
  tapped: the month, or the Day view (UI: see 06).

`DayScreen::time_label(timing, day, zone) -> String` is the Day view's time in
`zone`, using `format_short_time`: "All day"; a same-day range such as
"9:30 PM–10 PM"; "from 11 PM" on the first day of an overnight event;
"until 1 AM" on the last; or "until 6 Dec" on a middle day. It is private
to `month.rs`. The month row (`MonthScreen::summary`) uses the same short
times: "{start} {title}" on the start day (e.g. "11 PM Night"), "until {end}
{title}" on the day it ends (e.g. "until 1 AM Night"), or "until {d Mon}
{title}" on a middle day (e.g. "until 6 Dec Trip").

`DayScreen::fit_label(theme, width, text, table) -> String` is `pub`. It
shortens a month or Day row label, or a table value when `table` is true, to
fit a window `width` wide, ending in "…" (U+2026) when it was cut. It
measures with the renderer's own layout. Rows use the row font
(`FontStyle::Heading`, `TextSize::H5`) and the column width `((window width
min 423) − 48 padding − 32 forward icon − 8 gap) / 2`, then minus 2 pt so
the renderer rounding widths up still fits. Table values use the table font
(`FontStyle::Text`, `TextSize::Sm`) and `((window width min 423) − 48
padding − 8 gap) / 2`, then minus 2 pt: a table row has no forward icon, and
a long value gets half the width. If that width is 0 or the theme has no
font, the text is left unchanged. Month summaries, Day-view titles and
Day-view times go through it with `table` false. Review and detail table
values are fitted at `TableItem::new` in New Event Review, Change Time,
Change Repeat, the event detail table and Cancel Occurrence. The string
helpers themselves (`EventScreen::when`, `ChangeTime::rows`,
`ChangeRepeat::rows`) still return the full text. Temporary: the helper
goes once chk's renderer draws its own ellipsis.

`EventScreen::when` is the detail page's Time row: the full `format_time`
range, with " (d Mon)" on an end that falls on another day, then the start
date, e.g. "11:00 PM–1:00 AM (26 Nov), Tue 25 Nov". It does not use
`time_label`. The table cell may then be shortened with `fit_label`. Review
tables and save messages also keep `format_time`.

### Contracts and messages

Coconut stores its data in four AIR contracts since step 7: `EventRecord`,
`Settings`, `Busy` (7a) and `MeetingRequest` (7b). There is no single calendar
instance: each event is its own instance (see "Inviting people"), and each
user has one private settings instance. Changes to an event are messages to
that event's instance. AIR checks each message's signature before it's
applied, so the sender (`metadata.signer`) can be trusted, and every device
makes the same decision. When a message needs several actions, the sender's
role must allow *every* one of them, or the whole message is ignored, so a
message is never half-applied.

AIR stores data with postcard, which can't read old data once a stored type
changes, and an app that opens an instance of an old layout fails at launch.
So changing the fields of `Event`, `Attendee`, `Override`, `Recurrence`,
`EventInit`, `EventRecord` or `Settings` needs a new contract id
(`CoconutEventV7`, `CoconutSettingsV6` today). The same goes for `Busy`,
`BusyBlock` and `MeetingRequest`. Postcard stores enum variants
by position, so new variants of `EventMessage`, `SettingsMessage`,
`BusyMessage`, `RequestMessage`, `Exception`, `Frequency` and the like are only appended and need no new id.
That's fine before release, because nobody uses Coconut yet.

**`EventRecord`** (`Id::hash("CoconutEventV7")` since 6e): one event in its own
instance, shared with everyone on its role list who may see it.

- `EventInit { id: EventId, event: Box<Event>, replaces: Option<EventId> }`.
  `id` is random, and AIR hashes the init into the location, so every init
  makes a new instance.
- State: `id`, `event`, `created_on` (the signer of the init, used for
  "where it came from" and the contacts filter, never for permissions),
  `replaces` and `replaced_by`.
- `init` cleans the sent event like the edit messages do and sets
  `created_by` to the signer; if the role list names no Owner, the signer
  becomes one. An event that can't be stored (blank title, invalid timing or
  repeat rule, or starting exceptions on a new event) is kept `deleted`,
  since `init` can't refuse it. A new event also starts with an empty
  `occurrence_responses`; a re-key keeps it, pruned. Since 6e, `init` keeps
  proposals with valid timing from a proposer who may still propose (a detach
  or re-key carries them), then prunes and settles the event. A deleted event
  skips pruning and settling, and since the cleanup pass `init` prunes a rule
  only if it's valid, so an init with `interval: 0` and a `count` can't panic.
  Since 7a, `private` is cleared only if a
  `calendar: true` entry isn't an Owner (`may_be_private`; see "Private
  events" under Visibility).
- `EventMessage`, in this order (append only): `Delete`, `SetTitle`,
  `SetTiming`, `SetLocation`, `SetInfo`, `SetLink`, `SetCategory`,
  `SetPrivate`, `SetRecurrence`, `CancelOccurrence { date }`,
  `ChangeOccurrence { date, changes }`, `RestoreOccurrence { date }`,
  `AddAttendee { name, role }`, `SetAttendeeRole { name, role }`,
  `RemoveAttendee { name }`, `Respond { response }`, `MarkReplaced { by }`,
  `DetachOccurrence { date, by }` (appended in 6d),
  `RespondOccurrence { date, response }`,
  `ProposeTime { occurrence: Option<NaiveDate>, timing: Timing }` and
  `AnswerProposal { proposer: Name, occurrence: Option<NaiveDate>, agree: bool }`
  (appended in 6e).
- `apply` looks up the sender's role on the list and ignores the message
  unless that role allows **every** action it needs (section 4). `Respond`,
  `RespondOccurrence` and `AnswerProposal` need only that the sender is on the
  list. A replaced event ignores every
  message. A deleted event takes only `MarkReplaced`. No message can add,
  remove or demote an Owner. `last_changed_by` moves only if the event
  changed; `Respond` never moves it, and answering or proposing moves it only
  when a proposal goes through and changes the time or repeat.

**`Settings`** (`Id::hash("CoconutSettingsV6")`): one user's private
settings, never shared. `init` is `()`, so every device signed in as the
same user opens the same instance. Only the creator's messages apply.
Fields: `defaults` (who gets every new event, and with which role; never the
creator), `hidden_events`, `hidden_senders`, `nicknames` (private names for
people, keyed by `Name`), `shown_calendars` (see "Calendar layers"). `SettingsMessage`, in
this order: `SetDefault`, `RemoveDefault`, `HideEvent`, `UnhideEvent`,
`HideSender`, `UnhideSender`, `SetNickname`, `ClearNickname`,
`ShowCalendar`, `HideCalendar`.

**`Busy`** (step 7a, built 2026-12-10, `4a1062c`): one Owner's busy times
for their Availability members, in `src/calendar/busy.rs`. Contract id
`Id::hash("CoconutBusyV7")`; the event contract isn't involved.

- `type Init = u32`, the *epoch*, starting at 0. The location is
  `hash(epoch, owner)`, so every device signed in as the Owner opens the same
  instance for an epoch with `ctx.air.instances::<Busy>().create(epoch)`, the
  same trick as `Settings`. A `()` init would give one fixed location, which
  can't be re-keyed. A re-key is epoch + 1.
- State: `owner` (the init's signer), `epoch`, `blocks:
  BTreeMap<EventId, BusyBlock>` and `retired`.
- `BusyBlock { timing: Timing, recurrence: Option<Recurrence> }`. The
  recurrence keeps its rule and exceptions with all details stripped:
  `Cancelled` stays, `Detached { .. }` becomes `Cancelled`, and
  `Changed(override)` keeps only the override's timing (or is dropped if it
  has none). Blocks hold no title, location, info, link, category, attendees
  or other events' ids, and never an `Event`, because `Event`'s layout changes
  in the 6e bump. `BusyBlock::is_valid` checks the timings, and `apply` drops
  invalid blocks (`Timing::instants` panics on them).
- `BusyMessage` (append only): `Sync { set: BTreeMap<EventId, BusyBlock>,
  remove: BTreeSet<EventId> }` and `Retire`. `apply` takes messages only
  from `owner`, and a retired epoch ignores everything.
- `Busy::current(ctx)` finds the live epoch by walking: open epoch 0, then
  the next while the opened one is retired. The first non-retired one is
  current. Walking doesn't rely on listing instances made on the Owner's
  other devices.
- `Busy::reconcile` runs on an Owner's device from the Home page build. It
  builds the wanted blocks from `Agenda::own(me)` (My calendar, not
  declined), diffs them against `pending()` and sends one `Sync` or nothing,
  so it settles after one send. It does nothing while no default is
  Availability. Blocks are keyed by the event's **current** `EventId`: the
  wanted set is rebuilt from scratch each pass, so a re-key is "remove old
  id, add new id" in one `Sync`. An epoch's first `Sync` also shares it with
  every Availability default.
- `Busy::rekey` creates epoch e+1, copies e's blocks into it with `Sync`,
  shares it with the remaining Availability defaults, and only then sends
  `Retire` to e. If a device stops halfway, the next pass finds e+1 by
  walking. See "Busy times" under Visibility.

**`MeetingRequest`** (step 7b, built 2026-12-10, `3533865`): one new meeting
that an Availability person asks an Owner for, one instance per request, in
`src/calendar/request.rs`. Contract id `Id::hash("CoconutRequestV7")`. It is
its own contract rather than a message on `Busy`, because only `Busy`'s owner
may send Busy messages, and a Busy re-key would strand open requests.
`Busy` and `BusyMessage` are unchanged.

- `RequestInit { id: EventId, owner: Name, title: String, timing: Timing }`.
  `id` is random, so every init makes a new instance.
- State: `id`, `requester` (the init's signer), `owner`, `title`, `timing`
  and `answer: Option<RequestAnswer>` (`Accepted` or `Declined`).
- `init` trims the title. An invalid request (title not 1 to 100 characters,
  not `Timing::Timed`, or invalid timing) can't be refused, so it is kept but
  never shown (`is_valid`).
- `RequestMessage` (append only): `Answer { accepted: bool }`. `apply` takes
  it only from `owner`, and only while `answer` is `None`: the first answer
  wins, and a requester can't answer their own request.
- `MeetingRequest::create(ctx, owner, title, timing)` makes the instance and
  shares it with `owner`; it makes nothing if `owner` is this user.
  `accept` creates the event first, then sends `Answer { accepted: true }`;
  `decline` sends `Answer { accepted: false }`.
- It stores a `Timing`: if the 6e bump changes `Timing`'s layout, this
  contract needs `CoconutRequestV8` at the same time. The 6e bump left
  `Timing` unchanged, so `CoconutRequestV7` stayed.

**Versioning plan (decided 2026-12-10).** `CoconutEventV6` and
`CoconutSettingsV6` don't change through step 7 (step 7 adds only the new
`CoconutBusyV7` and `CoconutRequestV7`). There is one
`CoconutEventV7` bump, at the start of 6e, for the per-occurrence answers map
(see Exceptions); any other event layout change is batched into that same
bump, so there is only ever one reset. Step 7 adds the new Busy contract id
instead of changing an existing one. Appended enum variants (`RespondOccurrence`,
`Exception::Detached` and the like) need no bump. Done in 6e (committed
`776f32e`): the event contract is `CoconutEventV7`, with `occurrence_responses`
and `created` added to `Event`. `Timing` didn't change, so `CoconutBusyV7`
and `CoconutRequestV7` stayed. The People simplification (`010043d`) and the
cleanup pass (`a6e042c`) bumped nothing and added no message, field or
variant.

**Creating:** `EventRecord::create(ctx, settings, event)` makes the creator
an Owner (response `Accepted`) and adds everyone in the creator's People
defaults whose role may see the event, as `Pending` entries with
`calendar: true`. It then shares the instance with each of them. Defaults
apply to new events only.

**Viewing:** `Agenda::new` reads every held `EventRecord` once per page
build and keeps those that are not deleted, not replaced, from this user or
a contact, not hidden in `Settings`, and not in a hidden layer.
`Agenda::on(date, zone)` lists the occurrences on a day, all-day first, then
by start (the window logic of the old `Calendar::on` below now lives in
`Event::covering`). A page that needs one event reads that event's instance.


`Occurrence` is one appearance of an event on a day: the event's instance (its
`EventRecord`), a reference to the series `Event`, the occurrence's original
date (needed to change or cancel just that occurrence), and its own timing.
For an event that doesn't repeat, there's only one. `Occurrence` has
`record()` (the event's instance, for its detail page), `date()` (the original
date, in the event's zone), `timing()` (this occurrence's effective `Timing`:
its own if it was moved; the event's `timing` is only the first one's) and,
since step 3b, `title()` (its own title if it was renamed). Views use
`timing()` and `title()`, and `Agenda::on` sorts by `timing()`. `event()` is
the series; for every other effective value, use `Event::effective`.

`Event::covering`, which `Agenda::on` uses, doesn't walk a series from its start. For each event it checks only the
start dates that could reach `date`: from `date` minus the event's length in
days, minus 2, to `date` plus 2. Zones are up to 26 hours apart, so moving an
occurrence into the viewer's zone shifts it by at most 2 days. With `count`,
the last occurrence is found once per check by stepping through at most
`count` occurrences, a period at a time, and then treated like `until`.

In that window, original dates that are cancelled or moved (a `Changed` with a
`timing`) are skipped. A moved occurrence can be any distance from its original
date, so the window can't find it: each `Changed` with a `timing` is checked on
its own, and included if its original date is still picked by the rule and its
own timing covers `date`. That's one check per exception per event per day,
which is fine because exceptions are few.

**Creating and deleting:** there are no wrapper methods; callers send an
`EventMessage` to the event's instance (`record.send(...)`). Creating is
`EventRecord::create` above.

| Message | Action | What it does |
| -------- | -------- | -------------- |
| `EventInit { id, event, replaces }` | none (the init makes the instance) | Creates the event. `init` stores an event that can't be stored (blank title, invalid timing or repeat rule, starting exceptions) as `deleted`. |
| `Delete` | `Delete` | Marks the whole event deleted. For a repeating event, this cancels every occurrence. |
| `CancelOccurrence { date }` | `Delete` | Cancels one occurrence of a repeating event, identified by its original date, for good. The others are unaffected. It replaces a `Changed` exception; sending it twice does no harm. |

**Changing one occurrence:**

| Message | Action | What it does |
| -------- | -------- | -------------- |
| `ChangeOccurrence { date, changes }` | The action for each field it changes (e.g. `Time` for `timing`) | Sets the exception for the occurrence on its original date `date`. Replaces any earlier changes to that occurrence. Does nothing if the occurrence is cancelled. |
| `RestoreOccurrence { date }` | The actions for the fields it had changed | Removes a `Changed` exception, so the occurrence goes back to matching the series. Does nothing if the occurrence is cancelled. |
| `EventMessage::DetachOccurrence { date, by }` (sent by the client flow `EventRecord::detach_occurrence`) | `Delete` and `Attendee` on the series | Built in step 6d. Turns one occurrence into a standalone event (see "Inviting someone to one occurrence" in section 1): `detach_occurrence` creates and shares the new event first, then sends `DetachOccurrence { date, by }` to the series, which stores `Exception::Detached { by }` on `date`. With per-event instances the two can't be one message, so a lost second message shows the occurrence twice, never zero times (unless the contacts filter hides the new event; see "Inviting people"). |
| `EventRecord::split_series(ctx, series, from, changes)` (a client flow, not a message) | `Recurrence`, and the action for each field `changes` sets (`Delete` when deleting) | Built in the cleanup pass (committed `a6e042c`), with no contract change. "This and following events": `changes` is an `Override` of the new values for Edit details or Change time, or `None` to delete. |

With per-event instances, "This and following events" touches two instances,
so it can't be one message. The worry about two messages was the order:
changing `until` first and then creating the new series would make the series
silently stop early if the second never arrived. So `split_series` works like
`detach_occurrence`: it creates and shares the new series first, and shortens
the old one last. If a message is lost, the rest shows twice, never zero
times. As built:

- It sends nothing unless this user's role allows `Recurrence` plus every
  action `changes` needs, `changes` sets something, and the series isn't
  deleted or replaced.
- If `from` is the first occurrence, it changes or deletes the whole series
  directly: `Delete`, or one `SetTitle` / `SetLocation` / `SetInfo` /
  `SetLink` / `SetTiming` per field in `changes`.
- **Delete "This and following"** only sends `SetRecurrence` with `until` set
  to the day before `from`. `SetRecurrence` already prunes later exceptions,
  single answers and occurrence proposals.
- **Edit details / Change time "This and following":**
  1. The rest of the series is built with `Event::split(from)` and `changes`
     applied. A new time goes through the same code as `SetTiming`, so the
     rule moves with it and its exceptions are pruned, and every proposal on
     the new series is dropped. If the new time doesn't fit the rule, nothing
     is sent.
  2. The exceptions and single answers are taken out, and the new series is
     created and shared with the same role list (not the People defaults).
  3. Its exceptions are sent to it as messages: `CancelOccurrence`,
     `ChangeOccurrence` or `DetachOccurrence { by }`. The splitter's own
     single-occurrence answers are sent too (`RespondOccurrence`).
  4. Only then is `SetRecurrence` (ending the day before `from`) sent to the
     old series, which prunes its exceptions, single answers and occurrence
     proposals on or after `from`.
  5. The new series' record is returned, so the client can open its detail page.
- The old series ends by `until`, even if it ended by `count`. The new series
  keeps `until` or `count`; a `count` goes down by the rule dates before
  `from` (cancelled and detached dates included).
- A new instance can't start with exceptions or single answers: `init` stores
  a non-rekey init with exceptions as `deleted` and clears
  `occurrence_responses`. So they are replayed after the create. Two
  consequences:
  - If a replay message is lost, that exception is missing on the new series;
    for example, a cancelled occurrence comes back.
  - **Other attendees' single-occurrence answers can't be carried over.**
    `RespondOccurrence` answers only for the sender, so everyone else falls
    back to their whole-event answer on the new series. Carrying them would
    need an init allowed to carry them, which means a `CoconutEventV8` bump.
- Open time proposals for occurrences on or after `from` go in the new
  series' init. `init` then settles them using whole-event answers only, so a
  proposal whose last waiting counterparty had a single "Accepted" answer
  could go through as soon as the new series is made. That's rare.
- Open time proposals for the whole series (`occurrence: None`) are not
  carried to the new series, and `SetRecurrence` drops them on the old one.
  Nobody agreed to a time for the new series, and keeping them on only the old
  half would quietly change what people agreed to.
- Attendees and their whole-event responses carry over to the new series.
- The new series' creator (`created_by`, `created_on`) is the user who split
  it, as with a detached occurrence, so it passes the contacts filter through
  the old series' members.

**Editing and attendees:** each message replaces one field, or adds or removes
one person. Callers send it with `record.send(...)`.

| Message | Action |
| -------- | -------- |
| `SetTitle { title }` | `Title` |
| `SetTiming { timing }` | `Time` |
| `SetInfo { info }` | `Info` |
| `SetLocation { location }` | `Location` |
| `SetLink { link }` | `Link` |
| `SetRecurrence { recurrence }` | `Recurrence` |
| `AddAttendee { name, role }` | `Attendee` |
| `SetAttendeeRole { name, role }` | `Members` |
| `RemoveAttendee { name }` | `Attendee` |
| `MarkReplaced { by }` | `Attendee` |
| `SetCategory { category }` | `Category` |
| `SetPrivate { private }` | `Privacy` |
| `Respond { response }` | none: the sender only has to be on the role list |
| `RespondOccurrence { date, response }` | none: the sender only has to be on the role list (6e) |
| `ProposeTime { occurrence, timing }` | `ProposeTime` (6e) |
| `AnswerProposal { proposer, occurrence, agree }` | none: the sender only has to be on the role list, and must be a counterparty (6e) |

`SetRecurrence` with `None` stops the event repeating. `SetTiming` also
cancels every open time proposal on the event. There is no message that adds
an Owner or changes an Owner's role: no message can add, remove or demote an
Owner.

History: the contract started as `CoconutCalendarV2` (one `Calendar`
instance). Step 3a appended `SetRecurrence`, and step 3b appended the three
occurrence messages. Step 4b (2026-11-20) replaced `SetVideoLink`,
`AddAttachment` and `RemoveAttachment` with `SetLink` and bumped the id to V3.
Step 5 (2026-11-24) added `created_by` and `last_changed_by` on `Event`, and
`creator` and `members` on `Calendar`, and bumped the id to V4. Step 6b
(2026-12-09) replaced the `Calendar` with per-event `EventRecord` (V5, then
V6 when `Attendee` gained `calendar`) and a private `Settings` (V5, then V6
when it gained nicknames). Step 6e (2026-12-11) added `occurrence_responses`
and `created` to `Event`, appended `RespondOccurrence`, `ProposeTime` and
`AnswerProposal`, and bumped the event id to V7. Each bump started with no
data.

**Checking a recurrence.** `Recurrence::is_valid(&self, timing: &Timing) ->
bool` is the one rule the forms and `apply` share. A recurrence is valid when:

- `Weekly { days }` isn't empty. `apply` first sorts `days` Mon..Sun and drops
  duplicates (it normalises, it doesn't reject).
- `Monthly { day_of_month }` equals the start date's day (so it's 1 to 31).
- `MonthlyWeekday { week, weekday }` matches the start date's week of the
  month and weekday.
- `interval` is 1 to 99, `count` (if set) is 1 to 999, `until` (if set) is on
  or after the start date, and `until` and `count` aren't both set.

In `apply`:

- A new event's `EventInit` keeps a valid recurrence. An invalid one, or one
  with exceptions, makes `init` store the event as `deleted` (a re-key may
  carry exceptions; it keeps the ones that still fit). `init` stores `title`,
  `location` and `info` trimmed, the same way as `link` (a blank location or
  info becomes `None`). `SetTitle`, `SetLocation`, `SetInfo` and `SetLink` trim
  too; `SetTitle` also ignores a blank title.
- `SetRecurrence` ignores the incoming exceptions and keeps the event's own,
  since only their own messages change them. It ignores the message if the
  result isn't valid. Otherwise it drops the exceptions whose original date
  the new rule no longer picks (see "Changing the series' time or repeat").
  `None` drops the rule and its exceptions.
- `SetTiming` on a repeating event keeps the rule meaningful when the start
  date moves: `Monthly` takes the new start's day, `MonthlyWeekday` the new
  start's week and weekday, and a one-day `Weekly` set on the old start's
  weekday (the "same day" option) moves to the new start's weekday. Other
  weekly sets stay. If the result isn't valid (for example `until` is now
  before the start), it ignores the whole message, so Change time's Date step
  checks this too ("Must be on or before the repeat ends."). Otherwise it
  drops the exceptions whose original date the moved rule no longer picks.
- `CancelOccurrence`, `ChangeOccurrence`, `RestoreOccurrence` and
  `DetachOccurrence` (6d) are ignored unless the event exists, isn't deleted,
  repeats, and its rule picks `date` (with `until` or `count`, ignoring
  exceptions). So an exception can never be stored for a date that isn't in
  the series. `DetachOccurrence` is also ignored on a day that is already
  `Cancelled` or `Detached`.
- `ChangeOccurrence` is also ignored if the occurrence is cancelled, `title`
  is set but blank, `timing` is set but not valid, `responses` isn't empty
  (answers go through `RespondOccurrence`, 6e), or nothing is left to change after cleaning. Cleaning trims
  the text fields (`location`, `info` and `link`) with `Event::optional` (a
  blank one becomes `Some(None)`, "cleared").
- `RestoreOccurrence` removes a `Changed` exception and does nothing on
  `Cancelled`. A new event's `EventInit` with a recurrence with exceptions is
  stored `deleted`.

**Editing screens (step 2).** Tapping an event in the day view opens its
**event detail** page (UI: see 07): a table of Time, Category, Location, Info,
Link (when set) and Private, and the actions Edit details, Change time, Change
category, Change privacy and Delete. Long values in the detail table, and in
the Change time, Change repeat and Cancel Occurrence reviews, are shortened
with "…" to fit (`DayScreen::fit_label`). Since step 3a, a
repeating event adds Repeats, On, First and Ends rows after Time, and there's a
Change repeat action. Since step 3b, the page shows the tapped occurrence's own
values (its title, time, location and so on), and on a repeating event the
edits and Delete first ask Which Events? (see Exceptions in section 1). If an
edit to the series means the tapped date is no longer an occurrence, the page
shows the first occurrence. On the day screen, a repeating event's subtitle is
its category plus "Repeats". chk can only pre-fill text inputs, so editing is
split:

| Screen | What it changes | How |
|--------|-----------------|-----|
| Edit details (UI: see 08) | Title, Location, Info, Link | One page (`Form::page` / `PageType::edit_and_display`) with a `FormItem::text_with_preset` for each field, filled with the current values. Save stays off until something changes and every field is valid. Link is checked with `Event::web_link`, the same as Additional options: an invalid link shows the same error and keeps Save off. A blank Link is stored as `None`, and a link without a scheme is saved with `https://`. Calls the setter for each changed field. On a repeating event, the existing Which Events? step covers the link like the other text fields. |
| Change time (UI: see 09) | `timing` | A flow: Date, Start Time, End Date, End Time, then a review showing the current and new times. Step titles are plain ("Start Time", "End Time"): chk clips longer ones. Date is on or after today; End Date uses the same rule as Last Day (on or after the start, at most 28 days later). Start Time and End Time are text steps, same as the new-event forms, including End Time's AM/PM choice from the start when End Date is the start date. When End Date is later, an End Time with no AM/PM, an hour of 1–12 and no leading zero is an error, "Add AM or PM, like 10:00 AM." (start 9:30 PM, End Date the next day: `1000` is that error, `10am` is 10:00 AM, `1700` is 5:00 PM). Times are typed (12-hour, 24-hour, or without a colon, as in the new-event forms) and shown in 12-hour form in the event's own time zone (the `time_zone` in its `Timing`), and the review names it, e.g. "25 Nov 2026, 10:00 AM". An all-day event changed to timed uses the device's zone. Calls `set_timing`, unless the timing is unchanged. The review re-reads the answers with `Timing::from_states`; if a stale answer fails (step 4m), the review shows only "Go back and check the dates and times." and Continue sends nothing and stays on the review. For one occurrence (3b), Current is the occurrence's own time, there's no Until limit, and it calls `change_occurrence`. |
| Change to all-day or timed (UI: see 10) | `timing` | A Timed / All-day picker (the current timing is in the first option's subtitle), then the matching timing flow. |
| Change category or privacy (UI: see 11) | `category`, `private` | A one-step radio page: Personal / Work, or Not private / Private. The radio always starts on its first option, so the current value is shown as that option's subtitle. Calls `set_category` or `set_private`. |
| Change repeat (UI: see 15) | `recurrence` | See `Recurrence`. |

Delete on an event that doesn't repeat, and Delete > Whole series, have no
confirmation step and no undo (UI: see 07). Delete > This occurrence first
shows a "Cancel Occurrence" review (an Occurrence table with Title and Time,
and "This can't be undone."), because cancelling is permanent; Continue
cancels it. Both return to the day screen (UI: see 16).

**Answering and proposing:** `Respond` depends on who the sender is, not their
role: any attendee on the role list, for their own response only. `Respond`
answers for the whole event; `RespondOccurrence` (step 6e) answers for one
occurrence.

| Message | Who can use it |
| -------- | ---------------- |
| `Respond { response }` | An attendee on the role list, for their own response only (whole event). |
| `RespondOccurrence { date, response }` (6e) | An attendee on the role list, for their own answer to one occurrence. |
| `ProposeTime { occurrence, timing }` (6e) | Anyone with the `ProposeTime` action: Owner, Editor and Viewer, so invitees can (decided 2026-12-10). With `occurrence`, proposes moving just that one. Availability members can't; they send a `MeetingRequest` (step 7b). |
| `AnswerProposal { proposer, occurrence, agree }` (6e) | A counterparty (see `TimeProposal`) who hasn't agreed yet. |

Deleting doesn't remove anything, because data sent to AIR is permanent. A
deleted event or cancelled occurrence is only marked, and the app stops showing
it. Deletion and cancellation are:

- **Permanent:** there's no undo or restore.
- **Synced:** they go through AIR like every other change, so they show on
  every device.
- **Immediate on this device:** the app shows changes this device has sent
  before AIR confirms them.

### Inviting people

In 1.0, only other Coconut users can be invited. Each user is identified by
their AIR `Name`.

1. **Each event is its own AIR instance** (`EventRecord`), shared only with
   the people on its role list who may see it. There is no owner calendar
   instance that references them.
2. **A one-off invite is delivered through AIR's inbox.** Invite people calls
   `Instance::share(name)` on the event's instance, which sends its `Location`
   to the invitee through AIR's `Inbox`, then sends `AddAttendee { name, role:
   Viewer }`. Invitees are always Viewers; the inviter chooses no role. Only
   roles that may see the event can be on it (so not Availability), and a
   private event can't be shared. Between the share and the `AddAttendee` the
   invitee holds the instance but isn't on the list, so their `Respond` is
   ignored; the UI offers answers only once they are on it.
3. **Contacts only.** AIR has no accept step and no filter: every shared
   instance arrives. Coconut shows an event only if the sender of its init is
   this user or a contact: someone with a `Profile` on this device, or in the
   user's People defaults. Others are dropped silently, and appear once the
   user adds the sender as a contact. The hide list (`HideEvent`,
   `HideSender`) in `Settings` has screens since the cleanup pass: Hide event,
   Block sender and People > Hidden & blocked (see "Inviting people" screens).
4. **Attendees answer inside the event's instance.** `Respond` is a message
   to that instance, signed by the attendee, so the owner sees each answer and
   who gave it. In 6c an answer covered the whole event; since 6e an invitee
   can answer one occurrence (`RespondOccurrence`, stored in
   `occurrence_responses` on `Event`), and `ProposeTime` and `AnswerProposal`
   are built.
5. **Removing an attendee** takes them off the list, but they still hold the
   instance's key. If the event is over, they're simply dropped. Otherwise the
   event moves to a **new instance** that they don't hold: a copy without them
   (same role list, answers, exceptions and creator), shared with everyone
   left; then the old instance is marked replaced (`MarkReplaced { by }`) and
   takes no more messages. The new instance has a new `EventId`. A client
   accepts a replacement only if its Owners are the same as the old event's and
   the signer of its init held the `Attendee` action on the old event;
   otherwise it is ignored and the old event stays. If the old instance isn't
   held (someone invited after the re-key), the new one shows as an event of
   its own. Only an Owner or Editor may remove people, and an Owner can't be
   removed. An Editor can't remove their own row (decided 2026-12-10, built in
   6d): `remove_attendee` returns for the user's own name, `apply` ignores
   `RemoveAttendee` when the name is the signer, and your own row in Attendees
   gets no remove confirmation. Leaving an event means hiding the layer or
   declining it, because a
   self-removal by re-key would leave the Editor holding the new instance's key
   with no role.

Known issue: two concurrent re-keys (two people removing someone at the same
time) can leave the event shown twice, because each makes its own replacement.
The fix, for later, is to prefer the replacement that matches the old event's
`replaced_by`. (A related re-key issue, for `Settings.hidden_events`, is in
section 6.)

Contacts filter (built 2026-12-10, `ba4fa09`): `Agenda::new` shows a
received event if the signer of its init (`created_on`) is this user or a
contact, or if the signer is on the role list of a held event that is itself
trusted that way and has exactly the same Owners. Deleted and replaced held
events still vouch. Trust does not chain: an event shown only by the second
rule vouches for no one. This covers a detach or re-key by an Editor the
viewer has no contact for. Known gaps: a member removed by a re-key is still
listed on the old replaced event and keeps vouching under those Owners; a
brand-new invitee to a detached occurrence who lacks the Editor as a contact
won't see it; an Editor added only after a re-key who then re-keys or detaches
can still make that day show zero times for a viewer without them as a
contact. Hand testing waits until after step 7.

Screens (step 6):

- **Invite people** (UI: see 24): `FormItem::search` over the profiles this
  device knows, with a "New contact" action, the same pattern as Orange's "Add
  members". Each person picked is shared with, then added as a Viewer
  (`record.share(name)`, then `AddAttendee { name, role: Viewer }`). People
  already on the event are left out. There's no "optional guest" flag. Each person is shown by the user's
  nickname for them where one is set (6c).
- **Attendees** (UI: see 25): one row per person, by nickname where set, with their answer
  ("Owner" for the Owner), sorted Owner, Accepted, Tentative, Pending,
  Declined, plus the Invite people bumper. A manager (a role that allows
  `Attendee`) taps a non-Owner row to remove them, with a Remove / Cancel
  confirmation; there is no "Remove someone" button (chk's second bumper button
  pops the page). Attendees can always read this list, because they hold the
  event's instance. Entries from People defaults show "Shared
  calendar" instead of Pending (6c).
- **Invites** is a root tab (UI: see 26), built in 6c. It lists **Waiting for
  you (N)**, the one-off invites not yet answered, each row with a red dot, and
  **Answered**, with the answer given. A row reads "From {name} · {date,
  time}". Invites holds one-off invites only: layer events never appear. A
  pending invite also shows in the month and day list, with the day row's
  subtitle starting "Invited · ". Past, deleted and replaced events are
  dropped. Decline is stored as `Response::Declined`: the event leaves the
  month and day lists, stays under Answered, and the answer can be changed
  later. A red dot on the Invites navigation item itself is wanted but not
  built: see section 6.
- **Meeting requests** (7b): Invites' first section, **Meeting requests
  (N)**, lists the `MeetingRequest`s waiting for the Owner's answer, soonest
  first, each row with a dot and "From {name} · Thu 19 Nov, 6 PM". With
  nothing to show, Invites says "No invites or requests. Events people invite
  you to, and meeting requests, show up here." A row opens the **Meeting
  Request** page: "{name} proposed a new meeting.", a "Meeting request" table
  with Title and the time rows, "You already have something at this time." if
  it overlaps the Owner's own calendar (only while waiting), and a
  `Bumper::double` with **Accept** and **Decline**. Accept creates the event
  and stays on the page, which then says "You accepted this request." Decline
  sends the answer and closes the page (chk pops after the secondary button),
  so "You declined this request." shows only if the page is open when another
  device declines. Either way the row leaves Invites. If the requester is no
  longer an Availability default (or the request is invalid or over) while
  it's waiting, the page says "This request is no longer available."
- **Propose a Meeting** (7b, requester): People > Shared with me > an
  Availability owner's page gets a **Propose a Meeting** bumper. It opens a
  form: "Meeting Title" (hint "Meeting title"; blank is invalid, over 100
  characters shows "Must be 100 characters or fewer."), "Date", "Start Time"
  and "End Time", as in the new-event form. The "Request Review" shows a
  "Meeting request" table with To, Title and the time rows, or only "Go back
  and pick a time when they're free." if the slot overlaps the Owner's Busy.
  Submit checks again against the live Busy. Success "Request Sent" says
  "Request sent to {name}", or "Request not sent." Under the page's table,
  **Your requests** lists this user's requests to that owner that haven't
  ended: the title, and "{Thu 19 Nov, 6 PM} · Waiting" (or Accepted or
  Declined), with no flow. An accepted request's event reaches the requester
  as an invite already Accepted, in their My calendar and Invites > Answered.
- **Invitation** (UI: see 27): the invitee's view is the existing event page,
  not a separate Invitation page (built in 6c). While the answer is Pending it
  shows "You're invited."; the table gets **From** (the event's Owner, by
  nickname where set) and **Your answer** rows, and the actions are Accept,
  Tentative and Decline (`respond`). Since 6e, on a repeating event Accept,
  Tentative and Decline first ask Which Events? (This occurrence sends
  `RespondOccurrence`, Whole series sends `Respond`), and picking the answer
  already given there sends nothing. Under the table, the answer-scope line
  says "This answer is for this occurrence only." or "This answer is for every
  occurrence.". "Your answer" and "You're invited." use the answer for this
  occurrence. Propose new time (Viewers included) is built.
- **Propose new time** (UI: see 28, step 6e): for a repeating event, a choice of this
  occurrence or the whole event first (Which Events?, which never offers This
  and following events here), then Start Date, End Date, Start Time, End
  Time, a review of the current and proposed times, and Success. There's no
  message field. It keeps the event's kind, with no Timed / All-day choice: a
  timed event gets Start Date, End Date, Start Time and End Time in the event's
  zone, and an all-day event gets First Day and Last Day. Unlike Change time
  and the meeting request, every step is a choice list, never typed text, and
  each later page is built from the earlier answers (Start Date, then End
  Date, then Start Time, then End Time; First Day, then Last Day). Dates are
  full calendar dates (with the year). Start Date and First Day run from today,
  read once when the form opens, through the month view's 13 months, and for
  the whole series no later than the repeat's Until (inclusive); with no such
  date a page explains that the repeat has ended. Every list is
  chronological and is never reordered: the page's initial choice (chk
  `Get::Choice::initial`) is picked by index instead. Start Date and First Day start
  on the current start date when it is offered, otherwise the first (today).
  Start Time comes after End Date: it lists the 96 quarter hours from 12:00 AM
  to 11:45 PM (plus the current exact start time, in its sorted place, if it
  isn't a quarter hour), leaving out starts with no valid end time on the chosen
  End Date (`Timing::is_valid`; the current exact end time counts as a possible
  end), so 11:45 PM is normally left out when End Date is the start's own date
  but kept when it is the next day. It starts on the current start time when offered,
  else the nearest offered time. When the initial choice isn't
  the first row, pelican-chk scrolls it to the top of the list (as near as
  the end of the list allows) once, as the page first appears (not on Back or
  after a choice); the list itself stays chronological, so the proposed
  dates and times before it are reached by scrolling up. End
  Date and Last Day run from the start date through 28 days later (inclusive),
  uncapped by the window or Until, and start on the current length in days,
  at most 28. A timed End Date offers every date in that range; the Start Time
  list is filtered by it afterwards. End Time lists the quarter hours (plus the current exact end time) that make
  a valid timing (`Timing::is_valid`, with the event zone's daylight saving)
  with the chosen start, in time order: on the start's date only times after the
  start, on a later date all of them. It starts on the current end time when
  valid, else 30 minutes after the start (or the nearest valid time after it).
  No date moves automatically, and there's no overnight rule. Each answer is decoded from that page's own list, and the finished
  timing is checked again (`Timing::is_valid`), with the current time
  rejected, before the review. The review is
  "Propose Time Review" (Current and Proposed), and Success is "Time
  Proposed": "New time proposed". It shows for Owners, Editors and Viewers, but since the cleanup
  pass it's hidden on a solo event: one with no attendee other than this user
  who is an Owner or an invited attendee (`calendar: false`). People who get
  the event only through the Owner's calendar don't count, so an Owner's
  event with only People-default entries shows no Propose new time.
- **Time proposals** (6e): the event page lists the open proposals for the
  whole event and for the viewed occurrence under "Time proposals". A row's
  title is the proposed time, and its subtitle "From {name} · This occurrence
  / Every occurrence · N agreed" (N counts the proposer); rows waiting for
  this user have a dot. Invites has a **Time proposals (N)** section after
  Meeting requests, with the proposals waiting for this user on events that
  aren't over, soonest first, each with a dot and "From {name} · Thu 19 Nov,
  6 PM". It's read from the `EventRecord` list the page already watches, so
  Invites stays within chk's 4 watches.
- **Proposal review** (UI: see 29, step 6e): what a counterparty sees. The page
  "Proposal Review" shows "{name} proposed a new time[ for Tue 1 Dec].", the
  Current and Proposed tables, and an "Answers" table: the proposer
  "Proposed", each approval "Agreed", each counterparty still waited on
  "Waiting". A counterparty who hasn't agreed yet gets Agree and Decline
  (`AnswerProposal`); Decline closes the page, as on the Meeting Request
  page. Everyone else sees a status line instead. Once the proposal is gone,
  it says "Everyone agreed, so the time changed." or "This proposal is no
  longer open."
- **Hide event and Block sender** (cleanup pass, committed `a6e042c`): an
  event this user doesn't own (holds no Owner entry on) gets a **Hide event**
  action, and **Block sender** too when someone else made its instance
  (`created_on`). Both ask first:
  - Hide Event: "Hide {title}?" / "It won't show in your calendar or Invites.
    You can unhide it in People, under Hidden & blocked." (Hide / Cancel).
    Hide sends `HideEvent` for the instance and closes both pages.
  - Block: "Block {name}?" / "All events and meeting requests from them will
    be hidden, and so will their busy times. You can unblock them in People,
    under Hidden & blocked." (Block / Cancel). Block sends `HideSender` and
    closes both pages. The same page opens from **Block** on a Shared with me
    person's page.
  - Block goes by `created_on`, who signed the init, because that's what
    `Settings::hidden` and `Agenda::new` check. Blocking from a Shared with me
    page blocks the calendar's owner, which hides the events they made, their
    busy times and their meeting requests, but not events their Editors made
    in their calendar.

Open questions:

- **For AIR's developer:** where does a display name come from? A
  `Name` is only a public key, and nothing in AIR or ramp2 provides a name. If
  AIR won't, Coconut could store display names itself.

------

## 3. Groups

Bob has friends and colleagues who need to interact with his calendar (more specifically, his events). Bob has the option to assign roles to any person (or bot) that he wants. The assignment of roles is best understood as ownership permissions. Bob might favor his personal assistant, Alice, to have full control over his calendar. This means the ability to create, modify, and delete events as Alice sees fit, without Bob's explicit approval prior to each action. Bob has a colleague, Charlie, who needs to ability to propose new event times. Bob can thus assign the role "Availability" to Charlie. This role is more limited in scope than "personal assistant" in that it does not have the power to create or delete events, it only can see when Bob is busy and propose a new meeting in a free slot, which Bob accepts.

An Coconut event is digital and thus differs from the material world. The creator of an event is the owner by default. Ownership is defined by control, ie, the power to modify the event's title, info box, time, and attendee list.

I'm also (currently) imagining roles as an enum. Four roles (Gus, 2026-11-24),
least powerful first. The fourth role was first called Colleague and was renamed
Availability (Gus, 2026-11-24), so its name says what it gets: free/busy times.

```rust
pub enum Role {
    Availability,
    Viewer,
    Editor,
    Owner,
}
```

| Role | Who | Visibility | Example |
|------|-----|------------|---------|
| `Availability` | Someone who needs to see when the calendar is busy and propose a new meeting in a free slot for an Owner to accept (for example a colleague finding an open slot). | `FreeBusy` | Charlie |
| `Viewer` | Someone who can look at event details and propose a new time, but can't change anything. Every one-off invitee is a Viewer. | `Details` | — |
| `Editor` | Someone who can create, change and delete events, but can't manage people and can't see or set private events. | `Details` | — |
| `Owner` | The calendar's owner, and anyone the owner trusts with full control, such as a personal assistant or the owner's own agent. | `Private` | Bob, Alice |

The creator of an event can never lose the `Owner` role on it. Other Owners
can't remove it, and neither can anyone else, including the creator
themselves: no message can add, remove or demote an Owner. The creator is the
user who created the event's AIR instance; AIR passes their `Name` to the
contract's `init` as `metadata.signer`. (On a re-key the new instance is made by
whoever removed someone, which may be an Editor, so the new instance's signer
gets no role from that; the role list is copied as sent.)

Screens (step 5, updated in 6a and 6b):

- **People** is a root tab (UI: see 20), beside Home. It is this user's own
  sharing defaults: everyone listed gets **every new event this user
  creates**, with the listed role, as a `calendar: true` entry. Changing it
  never touches events already made, so until the People simplification,
  "Change role" and "Remove" affected new events only; since then (committed
  `010043d`), Remove and a change to Availability also take the person off
  upcoming events this user manages (see "Person detail"). The user is listed
  first, marked "created this calendar", and
  "(you)". The user has no detail page (nothing to change or remove). Add
  Person, Rename, Change role and Remove always show: they are this user's own
  settings, not gated by role. Rename sets a private nickname
  (`Settings.nicknames`), shown instead of the profile name everywhere this
  user sees that person: People, Invite people, Attendees, "From", Invites and
  the Day list (built in 6c). Nicknames are keyed by `Name`, so they are kept if
  the person is removed from People, and they also name people who are only
  attendees (decided 2026-12-10). Each row's subtitle says in direction words
  what that person gets from this user: "Sees your availability", "Sees your
  calendar" or "Can edit your calendar" (6c).
- **Add Person** (UI: see 21, 21b): `FormItem::search` over the profiles this
  device already knows (people already in People are left out), with "New
  contact" to paste or scan an AIR `Name`, then a **Role** radio list, then
  Review and Success. The role list puts **Availability first**, then Viewer,
  Editor, Owner, so the least powerful role is the default and giving someone
  more power always takes a deliberate tap. Each option's subtitle says what
  the role can do: Availability "Can propose new times. Sees when you're
  busy."; Viewer "Sees event details. Can't make changes."; Editor "Can create
  and change events. Doesn't see private events."; Owner "Full control; sees
  private events." Events that already exist aren't shared with the new person.
- **Person detail** (UI: see 22): their default role (the table row is "Their
  role"; on a Shared with me calendar's page it is "Role on their events",
  renamed 2026-12-10 because the role is worked out from the events they've
  shared), what it sees and what they can do. That page's help text under
  the AirName reads "Turn it on to see their events in your calendar. Your role
  comes from the events they've shared with you." (2026-12-10). The page also
  has Rename, Change role and Remove. Under the table an
  **AirName** block shows the person's full `Name` string, wrapped, with a Copy
  button, for people in People and under Shared with me (6c). The separate
  **Stop sharing** action (7a) was removed in the People simplification
  (committed `010043d`):
  - **Remove** asks "Remove {name}?" / "They'll be removed from People and
    taken off every upcoming event you manage. Past events stay as they are."
    (Remove / Cancel). It first runs `EventRecord::stop_sharing`, which calls
    `remove_attendee` for each held event that isn't deleted, replaced or
    over, where the person is on the list but not as an Owner and this user
    may manage attendees. Then it sends `RemoveDefault`, and re-keys Busy if
    they were Availability. The confirm page and the person page close, and a
    **Person Removed** page opens over the People list: the avatar, "{name}
    removed from People." and the count, "Taken off N upcoming events. Past
    events stay as they are." ("1 upcoming event" for one), or "They weren't
    on any of your upcoming events." for none. Done closes it.
  - **Change role** ends with a **Change Role Review** page: a Current → New
    table and a note. Changing to Availability: "They'll be taken off every
    upcoming event you manage and will see only when you're busy. Past events
    stay as they are." Any other change: "Events they already have stay as
    they are. They'll get every new event you create, with this role." Same
    role: "Their role stays the same." On submit, a change to Availability
    runs `EventRecord::stop_sharing` first, then `SetDefault`, and shares the
    current Busy with them. Changes between Viewer, Editor and Owner, and
    upgrades from Availability, leave existing events alone; leaving
    Availability still re-keys Busy. There's no result page; the flow returns
    to the person page.
  - `EventRecord::stop_sharing` skips events where the person is an Owner, and
    events this user can't manage attendees on, so such events stay shared;
    the copy says "every upcoming event you manage" for that reason. Past
    events are unchanged. Someone already removed from People has no person
    page, so nothing reaches them. chk's role list always starts on the
  first option, so Change role puts the current role first and marks it, rather
  than leaving Availability selected by default. The person page's "Can" row
  (`Role::abilities`) was shortened on 2026-12-10 so it fits on the iPhone
  without "…": Availability "Propose meetings" and Editor "Add and edit
  events" (Viewer "Nothing; view only" and Owner "Everything" unchanged). The
  longer role-list descriptions in Add Person and Change role are unchanged.
- **Share my AirName:** the People header has a QR icon that shows the user's
  own `Name` as a QR code ("My AirName", "Scan to add me on Coconut."), so
  another person can scan it from Add Person's New contact. (Built in step
  6a.)
- **Shared with me** (see "Calendar layers") lists the calendars others share
  with this user. A row's subtitle says what the user can do there and whether
  it is shown, for example "You can edit their calendar · Hidden" (6c).
  Since 7a, an owner with a live `Busy` shared with this user shows as
  Availability (for example "You see their availability · Hidden"), which
  wins over the event-derived role. That settles the subtitles
  (`Role::on_theirs`) deferred from the role-wording change: they came from
  the same event-derived role and could mislead, for example "You can see
  their calendar" when the owner had set the user to Availability. The role shown is the user's role on that owner's
  newest event (decided 2026-12-10), built in 6d as the role on the event that
  **starts** latest, because events stored no creation time and `EventId` is random: `Agenda::new` sorted each
  owner's layer events by (owner, start, id), where start is
  `Timing::starts(Tz::UTC)`, and a tie goes to the larger `EventId`. Since 6e,
  `Event` stores `created`, so `Agenda::new` sorts each owner's layer events
  by (owner, `created`, start, id), and "newest" means newest created.
- **Hidden & blocked** (cleanup pass, committed `a6e042c`): a row at the
  bottom of People, shown only while something is hidden or blocked, with a
  subtitle of the counts, e.g. "2 events hidden · 1 person blocked". It opens
  the **Hidden & blocked** page: each hidden event as a "Hidden event" table
  with Title and Time (or a short form of its id if it isn't held here) and
  **Unhide** (`UnhideEvent`), and each blocked person as a "Blocked" table
  with **Unblock** (`UnhideSender`). With nothing left it says "Nothing is
  hidden or blocked."
- A Shared with me person's page has a **Block** action (cleanup pass) that
  opens the Block confirmation (see "Inviting people" screens).
- Availability members (since 7a and 7b): they get the Owner's Busy
  instance, not events (see Visibility). The person page and the Add Person
  review say "They see when you're busy, but no titles or details. Their
  meeting requests show in Invites." On an Availability shared calendar's
  page, the instructions read "Turn it on to see when they're busy in your
  calendar." and the role row reads Availability.
- The History log (UI: see 23) is not in the order of work; the event detail
  page shows Created by and Last changed by instead.

### Visibility

Each role has a visibility: how much of the calendar its users can see.

```rust
pub enum Visibility {
    None,       // sees nothing
    FreeBusy,   // only when the owner is busy: start and end times, no details
    Details,    // full details of events that aren't private
    Private,    // everything, including private events
}
```

**Built (6b, with the 7a private rules):** visibility is enforced per event
by **who the event's instance is shared with**, not by separate instances per
visibility. Whether an entry may hold an event's instance is decided per
entry by `Event::may_hold(&Attendee)` (7a, which replaced the role-only
`visible_to`): an Owner always may; a `Details` role (Viewer, Editor) may
unless the event is private and the entry is `calendar: true`; `FreeBusy`
and `None` never may. Availability members get busy times from `Busy`
instead. A private event may have non-Owner attendees only as explicit
invites (`calendar: false`): `may_be_private` is true while every
`calendar: true` entry is an Owner. The decisions of 2026-12-10 for step 7
follow below; 7a and 7b built them.

Roles control *changes* by checking the sender's role when a message is applied.
That can't control *reading*: anyone who has an AIR instance's `Location` has
its key and can read everything in it. So visibility is enforced by who is
given which instance:

| Instance | Contains | Given to |
| ---------- | ---------- | ---------- |
| Event (one per event) | Full details of that event | Roles whose visibility fits (`Details`, `Private`), and anyone explicitly invited |
| Busy (one per Owner, in epochs since 7a) | The times of the events in the Owner's My calendar, no other details | Every Availability member in the Owner's People |
| Meeting request (one per request, 7b) | A proposed new meeting: title and timed timing | The requester and the Owner |

**Busy times (step 7, decided 2026-12-10; built in 7a, `4a1062c`).** An
Availability member gets busy times from one `Busy` instance per Owner, not
from the events themselves. The contract is described in "Contracts and
messages".

- It is its own contract, `CoconutBusyV7`, with no change to the event
  contract. `Init` is a `u32` epoch from 0, so its location is
  `hash(epoch, owner)`: every device signed in as the Owner opens the same
  instance for an epoch. The current epoch is found by walking from 0 past
  retired ones. Only that Owner's clients write to it, and a retired epoch
  ignores everything.
- It holds one `BusyBlock` per event: the timing and the recurrence with its
  exceptions cut down to times (`Cancelled` and `Detached` as `Cancelled`, a
  `Changed` with only its timing). Deleted, replaced and cancelled-whole
  events simply have no block. Times only: no title, location, info or
  attendees.
- It includes every event in the Owner's My calendar (`layer(me)` is `None`)
  that they haven't declined, private events (a private event still blocks
  time) and pending, tentative or accepted one-off invites included. Layer
  events from other people's calendars don't block the Owner's time.
- It is shared with every Availability default in the Owner's People: when a
  new epoch is made, on Add Person or Change role to Availability, and on an
  epoch's first `Sync`. Removing an Availability person, or changing them to
  another role, is one re-key of one instance (epoch + 1), shared only with
  the remaining Availability defaults.
- An Owner's device reconciles it from the Home page build, so it also
  mirrors edits an Editor made. It is only as fresh as the Owner's last
  Home build, and an Editor's edit is mirrored only once an Owner's device
  builds Home. It covers events that already exist, not just new ones.
- A shown Availability layer appears in Home as "Busy" blocks (see "Calendar
  layers" and Screens below). On the Availability side, `instances::<Busy>()
  .list()` keeps instances whose owner isn't this user, aren't retired, whose
  owner passes the contacts filter and isn't a hidden sender; with two live
  ones from the same owner, the higher epoch wins.
- Settled in 7a: a block is keyed by the event's **current** `EventId`. The
  reconciler rebuilds the wanted blocks each pass, so a re-key is "remove
  old id, add new id" in the same `Sync`, and no lineage is tracked.
- **Requests (built in 7b, `3533865`).** An Availability person proposes a
  **new meeting in a free slot** (title and timing) as its own
  `MeetingRequest` instance (see "Contracts and messages"), not a message on
  Busy. Only a timed meeting can be requested. The free-slot check runs on
  the requester's side only, at the review and again at submit, against the
  Owner's live Busy (`Busy::overlaps`); all-day blocks and all-day events
  don't count as busy. If it overlaps, or there's no live Busy, the review
  says "Go back and pick a time when they're free." and nothing is sent.
  The Owner sees a request only while the requester is an Availability
  default, isn't a hidden sender, the request is valid and its time hasn't
  ended; otherwise it is hidden, not deleted. The Owner accepts it, and the
  Owner's device first creates a real event (`EventRecord::create_with`):
  the request's title and timing, Personal, not private, the Owner's People
  defaults as usual, and the requester as Viewer with response `Accepted`
  and `calendar: false`. Only then does it send `Answer { accepted: true }`.
  Declining sends only `Answer { accepted: false }`. The Owner isn't stopped
  from accepting an overlapping request; the request page only warns. The
  Owner's side is the "Meeting requests" section of Invites and the
  "Meeting Request" page (see "Inviting people", screens). Proposing a move
  of an existing event is not built.

**Private events (decided 2026-12-10, built in 7a).** Private hides an
event only from `calendar: true` entries, that is, from people who get the
Owner's calendar as a layer. It does not limit who may be invited: explicitly
invited attendees are allowed on a private event, so making an event private
no longer means removing everyone first. This replaced `visible_to` with the
per-entry `Event::may_hold` and changed `may_be_private`, with no schema
change. `create`, `open`, `AddAttendee`, `SetAttendeeRole`,
`detach_occurrence` and Invite people use `may_hold`; `SetAttendeeRole`
re-checks every one of the person's entries. Attendees no longer says
"Private events can't be shared.", and an occurrence of a private series can
be detached (the copy stays private). The Private picker refuses with "Only
Owners see private events in a shared calendar. Remove people who get your
calendar from this event first." Making an existing event private while it
has non-Owner `calendar: true` entries still isn't offered; that would need a
re-key. The role table's "can't see private
events" for Editors is about calendar sharing: someone invited to a private
event sees it.

**Removing someone from People (decided 2026-12-10; changed by the People
simplification, committed `010043d`).** As decided, in 1.0 it affected new
events only: they stopped getting new events, and events they already held
stayed shared. Since the People simplification, Remove and a change to
Availability also take them off every upcoming event this user manages (see
"Person detail" in section 3). Past events stay as they are.

> **Pre-release security requirement.** Before ANY public release, Coconut
> needs a bulk **Stop sharing past events**: re-key every event that isn't
> over and that the person is on, so removal really removes access. It was
> built in 7a as the person page's **Stop sharing** action. The People
> simplification (committed `010043d`) removed that action and made **Remove**
> and **Change role → Availability** run the same `EventRecord::stop_sharing`
> on upcoming events (see the People screens in section 3), which meets it.

Costs of this design:

- **An edit can touch two instances.** An event and the Owner's Busy instance.
  Busy is reconciled by an Owner's device from the events it holds, so it can lag; it is
  never the source of truth.
- **Access can't simply be taken away.** Once a user has an instance's
  `Location`, they have its key for good. Removing their role means creating a
  new instance with a new key, copying the data over, and re-sharing it with
  everyone else who should still have it.
- **Changes still need role checks.** Visibility only covers reading.

### Calendar layers (step 6b)

A *layer* is one person's shared calendar as it appears to another user: all
the events whose role list holds the user only through `calendar: true`
entries. `Event::layer(me)` returns the event's first Owner in that case, and
`None` otherwise (my own events, events I'm invited to one by one, events I'm
not on). `None` means **My calendar**.

- My calendar holds this user's own events and one-off invites.
- Since 7a, an owner who shared a live `Busy` with this user is also a layer,
  with role Availability (which wins over any event-derived role). Its blocks
  show only when the layer is shown; Show/Hide uses the same
  `Settings.shown_calendars` entry and covers the blocks and any older layer
  events from that owner.
- A layer starts **hidden**. People > Shared with me lists each layer with the
  user's role on that owner's event that starts latest (decided 2026-12-10
  as "newest"; built in 6d, because events stored no creation time (since 6e
  it's the newest created, by `created`); it replaced
  the most powerful role on any of that owner's events, which went stale
  because roles are per event) and a Show/Hide action
  (`ShowCalendar`/`HideCalendar`, stored in `Settings.shown_calendars`). Shown
  layers are merged into the Home month and Day lists; a layer event's Day row
  starts with the owner's name. What the user may do to a layer event depends
  on their role on that event.
- Hiding is local: the events keep arriving and syncing. There is no way to
  leave a shared instance in AIR.
- Layers are keyed by the Owner, not by role or by event.
- Layer events are not invitations: they never appear in Invites and can't be
  answered (6c, D9).
- **An Owner always sees an event in My calendar** (decided 2026-12-10, built
  in 6d): `layer()` returns `None` if the user holds an Owner entry on the
  event. So to create an event for someone, for example an agent creating one
  for its user, add them as an Owner default: the event lands in their My
  calendar, not in the creator's hidden layer.
- Layers have no colour or month-row marker (chk can't colour rows). An Editor
  can't remove their own row (see "Inviting people"), so they never end up in
  My calendar by leaving.

Screens (step 7):

- **No Shared tab in 1.0** (decided 2026-12-10). The root tabs are Home,
  Invites and People. People > Shared with me is the list of calendars shared
  with the user, and each is a layer in Home with Show/Hide. A shown
  Availability layer shows "Busy" blocks in Home (built in 7a): times only,
  no titles. The month row reads e.g. "9:30 AM Busy"; a Day row is titled
  "Busy", with the owner's name as its subtitle, and has no flow, so no
  chevron. Blocks are sorted with events: all-day first, then by start. Screens 30 and 31 (a Shared
  tab with a read-only month per person) are superseded and not built; an
  Editor on a layer can edit from Home anyway, so "read-only" no longer holds.
- **View Calendar** (decided 2026-12-23, Gus): a Shared with me person's page has
  a **View Calendar** row that opens a Month titled "{display name}'s Calendar"
  (`MonthScreen::calendar`, the nickname-or-username from `PeopleScreen::person`).
  Home's Month is titled "My Calendar". The owner's Month lists only that
  owner's events and, for Availability, busy blocks (`Agenda::for_calendar`),
  with the usual trust, hidden/blocked and recurrence rules, whether or not the
  layer is shown in Home; it never changes Show/Hide. Its Day views keep the
  same owner, have no Create Event button, and event detail role checks are
  unchanged. Today works as in Home. If access is gone it is empty; it never
  falls back to anyone else's events.

------

## 4. What each group can do

Bob's powers over events are described as actions, ie, the list of options Bob has at his disposal. I'm currently imagining actions as an enum, defined below.

```rust
pub enum Action {
    Create,
    Delete,
    Title,
    Time,
    Info,
    Location,
    Recurrence,
    Attendee,
    Link,
    ProposeTime,
    Privacy,
    Category,
    Members,
}
```

Four-role permissions (Gus, 2026-11-24; `ProposeTime` for Viewer added 2026-12-10):

| Action | `Owner` | `Editor` | `Viewer` | `Availability` |
| -------- | :--------: | :--------: | :--------: | :-----------: |
| `Create` | ✅ | ✅ | ❌ | ❌ |
| `Delete` | ✅ | ✅ | ❌ | ❌ |
| `Title` | ✅ | ✅ | ❌ | ❌ |
| `Time` | ✅ | ✅ | ❌ | ❌ |
| `Info` | ✅ | ✅ | ❌ | ❌ |
| `Location` | ✅ | ✅ | ❌ | ❌ |
| `Recurrence` | ✅ | ✅ | ❌ | ❌ |
| `Attendee` | ✅ | ✅ | ❌ | ❌ |
| `Link` | ✅ | ✅ | ❌ | ❌ |
| `ProposeTime` | ✅ | ✅ | ✅ | ✅ |
| `Privacy` | ✅ | ❌ | ❌ | ❌ |
| `Category` | ✅ | ✅ | ❌ | ❌ |
| `Members` | ✅ | ❌ | ❌ | ❌ |

| Action | Changes the field |
| -------- | ------------------- |
| `Create` | Adds a new event. Checked by nobody: everyone creates in their own calendar. To create for someone, add them as an Owner default (see "Calendar layers"). |
| `Delete` | `deleted` (the whole event), a `Cancelled` exception (one occurrence), or with `Attendee` a `Detached` one (6d) |
| `Title` | `title` |
| `Time` | `timing`, directly, without a proposal. Includes switching between all-day and set times. |
| `Info` | `info` |
| `Location` | `location` |
| `Recurrence` | `recurrence`'s `frequency` and `until` |
| `Attendee` | `attendees` (adding and removing attendees) |
| `Link` | `link` |
| `ProposeTime` | `time_proposals` (adding a proposal with `ProposeTime`). Held by every role. Wired in step 6e, where it serves invitees (Viewers included); since the cleanup pass, Propose new time is hidden on solo events. For Availability it means a new-meeting request, its own `MeetingRequest` instance (built in 7b), since they can't hold an event. Editor and Owner can already set the time. |
| `Privacy` | `private` (hides the event from `calendar: true` entries; see Visibility) |
| `Category` | `category` |
| `Members` | Someone's role on an event (`SetAttendeeRole`). Owner only since 6c. People defaults are the user's own `Settings` and aren't gated by it. |

`CreateEvent` also needs `Privacy` if the sent event is already private, so an
Editor can't create a private event that way. `CancelOccurrence` needs
`Delete`. `ChangeOccurrence` needs one action per field set on the
`Override`; `RestoreOccurrence` needs the same for the override being
cleared, and is ignored if there isn't one.

Roles are per event. `apply` checks the sender's entry on the event's role
list; there is no calendar-wide role. `Create` is checked by nobody: every user
creates events in their own calendar. `Members` is the action for
`SetAttendeeRole`: since 6c only an Owner may change someone's role on an
event (before, it needed `Attendee`, which Editors hold). `AddAttendee`,
`RemoveAttendee` and `MarkReplaced` need `Attendee`; no message can add,
remove or demote an Owner. An Editor can't remove their own row (decided
2026-12-10, built in 6d). `Respond` needs only a place on the list. Whether
events need a role-change screen is open: no screen sends `SetAttendeeRole`
yet (see section 6).

Built in 7a (decided 2026-12-10): private hides an event only from
`calendar: true` entries, and explicitly invited attendees may be on a
private event. `SetPrivate(true)` is ignored while a non-Owner
`calendar: true` entry is on the event (`may_be_private`), and whether an
entry may hold the instance is `Event::may_hold` (see Visibility). Before 7a,
an event was private only while everyone on it was an Owner.

### Who made each change

Every change is recorded with the user who made it (`metadata.signer`). The
event stores that as `created_by` when it's created, and as `last_changed_by`
when a later message actually changes it. Changes an agent makes are
attributed to the agent, not the owner.

Agents and other users join the owner's calendar with their own identity, never
with the owner's credentials. AIR signs every message with the sender's key, so a
user can't make a change look like someone else made it.

`init` stores `metadata.signer` of a new event as its creator (`created_by`)
and `last_changed_by`, and as an Owner if the role list names no Owner. On a
re-key the new instance keeps the old `created_by`, and `last_changed_by` is
the signer of the new init. `apply` looks up the sender's role on the event's
role list and ignores the message unless that role allows every action it
needs. `Respond` never moves `last_changed_by`.

### Open questions

- **For AIR's developer:** will AIR get a way to revoke someone's
  access to an instance or rotate its key? Nothing exists in air 4.0.1 or
  ramp2 3.0.4. Until then, access is cut off by rebuilding instances. Decided
  2026-12-10: in 1.0, removing someone from People stops new events only, and a
  bulk "Stop sharing past events" is required before any public release (see
  section 3, Visibility). Since the People simplification (`010043d`), Remove
  and a change to Availability take them off upcoming events.

------

## 5. 1.0 scope

The goal for 1.0 is the functionality of Google Calendar, with Coconut's
ownership and permissions model.

### In 1.0

- **My calendar, plus other people's calendars as layers** (see "Calendar
  layers"). Work and personal events are told apart by `Category` and its text
  label.
- **Time zones and multi-day events** (see `Timing`).
- **Repeating events**, with exceptions: any occurrence can be changed or
  cancelled on its own, as in Google Calendar ("this occurrence", "this and
  following" or "whole series"; "this and following" built in the cleanup
  pass).
- **Editing events** (the editing methods in section 2).
- **Inviting other Coconut users** (see "Inviting people" in section 2).
- **Roles, visibility and time proposals** (sections 3 and 4).
- **Root tabs:** Home (the month view), Invites and People are separate roots
  (all built, the last in 6c), which pelican shows as a tab bar on iPhone (UI:
  see 19, 20, 26). There is no Shared tab in 1.0 (decided 2026-12-10). pelican
  has no calendar or envelope icon, so the tabs use Home, Messages and Group. A
  red dot on Invites for a new invite is wanted but blocked: see section 6.
- **Two views,** plus the event detail page (see "Editing screens" in
  section 2):

| View | Shows |
|------|-------|
| Month | chk has no grid component, so it's a list, not a grid: one section per month, for 13 months from `Event::window_start()` (so a date nearly a year ahead is on screen), and one row per day with the day number, the weekday and a summary on the right. A day with one event shows its start time (or "All day") and title, e.g. "9:30 AM Standup" or "11 PM Night", even after it has ended; a day with two or more shows only "N events" (Busy blocks count). An overnight event (timed, under 24 hours, started on an earlier day in the viewer's zone) shows only on the day it starts; its tail isn't shown on the month row for the next day, as in Google Calendar, though that day's Day view still lists it ("until 2:30 AM"). A day whose only occurrence is such a tail has no summary but still opens its Day view. A timed event of 24 hours or more shows on every day it covers: on a later day the summary shows when it ends, e.g. "until 10 AM Weekend", or "until 13 Dec Weekend" on a middle day. Long summaries are shortened with "…" to fit the row (`DayScreen::fit_label`). The category isn't shown: the right-hand text is one line; the Day view shows the category. Today is marked with a dot and "Today" in the subtitle, and is `Timing::today()` (the current date in the viewer's time zone). A multi-day event (all-day, or timed for 24 hours or more) appears on every day it covers. Tapping a day opens its Day view, including empty and past days. Every row shows a chevron, because chk shows one on any row with a flow. The root's one header icon is free (UI: see 01, 19). |
| Day | Every occurrence on one day, from `Agenda::on`: all-day events first, then the rest by start time. It's a list, not an hour grid. The page title is the short date, e.g. "Wed 25 Nov" (chk cuts longer titles). Each row shows the title, the category label (with the location, or that it repeats), and the time in the viewer's time zone (`DayScreen::time_label`: "9:30 PM–10 PM" on one day, "from 11 PM" on the first day of an overnight event, "until 1 AM" on the last, or "until 6 Dec" on a middle day). The title and the time are shortened with "…" to fit (`DayScreen::fit_label`). Tapping a row opens the event detail page, which has edit and delete. Editing or deleting an occurrence of a repeating event asks Which Events?: This occurrence, This and following events or Whole series (UI: see 16). A day with no events (including one opened empty from the month, or after deleting or cancelling the last event while its page is open) shows "No events on this day." On today and later days (`Timing::today()`), a **Create Event** bumper opens the new-event flow starting on that day; on an empty such day the button sits under that message. A past day has no button. A display page can't swipe, so going to another day means going back to the month (UI: see 18). |

**Month summary for a day with several events.** Decided 2026-12-23 (Gus),
replacing the 2026-11-20 rule below. A day with two or more counted
occurrences shows only "N events", whatever their times, whether they have
ended, and whether they are all-day. Busy blocks of shown Availability layers
count as events. Hidden overnight tails are dropped first, so they're never
counted: a tail plus one event is a one-event day. A day with no events has no
summary, and a day with one event shows that event's time and title, even
after it has ended: its start time or "All day", or "until …" on a later day
of a timed event of 24 hours or more, then the title (no "+N"). Long
summaries are shortened with "…". Because the summary no longer depends on the
time, it changes only when the page rebuilds for a calendar change, never
when an event ends. Today keeps its badge and "· Today" subtitle, and the Day
view still lists every occurrence (UI: see 01, 19).

Month and Day list rows no longer clip mid-letter: `DayScreen::fit_label`
measures the text with the renderer's layout (Heading, H5) and shortens it
to the column width with a trailing "…" (U+2026). The width is
`((window width, at most 423 pt) − 48 pt padding − 32 pt forward icon − 8 pt
gap) / 2`, minus 2 pt so the renderer rounding widths up still fits (155 pt
on a 402 pt iPhone 17). Overnight row labels are also shorter now, so
"11 PM Night", "until 1 AM Night", "from 11 PM" and "until 1 AM" fit in
full; a long title such as "Quarterly Architecture Review Sync" has been
drawn as "10 AM Quarterly A…" on the month and "Quarterly Architec…" on the
Day view.

Review and detail tables use the same helper for values, in the table font
(Text, Sm) at `((window width, at most 423 pt) − 48 pt padding − 8 pt gap)
/ 2`, minus 2 pt (171 pt on a 402 pt iPhone 17). A long title has been
drawn as "Quarterly Architecture R…" on New Event Review, and an overnight
Time row of "11:00 PM–1:00 AM (5 Dec), Fri 4 Dec" as
"11:00 PM–1:00 AM (5 Dec…)". Labels are not fitted. The width is measured
when the page or form is built, so a resized macOS window is not re-fitted
until the user goes back. Temporary: the helper goes once chk's renderer
draws its own ellipsis; page header titles still clip mid-letter (e.g.
"Quarterly Architectu") and should be fixed by that too.

Link values in tables still get cut at `/`: `https://paste.example/room`
shows as `https://paste.example/`. Keeping the month list's scroll position
across a rebuild needs an upstream chk change: `Listener::on_change` should
carry over the `Scrollable` offset, as it already does for a `MessagesPage`
input. There is no known way to open a link from chk yet. The `/` cut,
scroll position and links are with chk's developer. wgpu_prism's one-line
ellipsis is also still wrong (it draws "…" outside the row); list rows and
table values no longer rely on it.

### Order of work

Agreed with Will. Each step is done only when Gus has hand-tested it. Steps
1 to 5 kept every event in the one `Calendar` instance (`CoconutCalendarV4`).
Step 6b (2026-12-09) replaced it with one `EventRecord` instance per event
(`CoconutEventV6`) and a private `Settings` instance (`CoconutSettingsV6`);
that changed both *where* events are sent and what an `Event` is (its role
list).

Done:

1. Data model: `Timing` (with `chrono-tz`), `Category`, the new fields and
   their getters, the event-type picker and the new-event forms (UI: see
   01–06). Also done: all-day events (1b), the event-type picker (1c), no end
   date (1d). (The picker was removed 2026-12-22; history.)
2. Editing methods and their messages, and the event detail and editing screens
   (UI: see 07–11).
3. a. Repeating events: `Recurrence`, working out occurrences, the skipped-date
   and daylight-saving rules, and the Repeating option and form (UI: see
   13–15).

   b. Exceptions: `Exception`, `CancelOccurrence`, `ChangeOccurrence`,
   `RestoreOccurrence`, the Which Events? step and Restore (UI: see 16, 17).
4. Views (done, 2026-11-20, and polished through 4m): day and month, including
   the month summary for days with several events (UI: see 18, 19); one
   optional link; Create Event from the Day view; 12-hour times; ellipsis.
5. Attribution and roles, and the People tab (done, 2026-11-24): four roles
   (`Availability`, `Viewer`, `Editor`, `Owner`), role checks in `apply`,
   `created_by` / `last_changed_by`, and the People tab (UI: see 20–22).
6a. Share my AirName QR, and a proof that `Instance::share` works between two
   identities.
6b. Per-event instances and private settings (committed `32b69e0`,
   2026-12-09): the role list on each event, People defaults, Invite people,
   re-key on remove, the contacts-only filter, private nicknames, and
   Owner-keyed calendar layers.

6c. Invites tab and answering one-off invites (committed `0336d79`,
   2026-12-10; no contract change): Invites with Waiting for you (N) and
   Answered; the event page's From and Your answer with Accept, Tentative and
   Decline; Declined hides the event; nicknames wherever a person is named;
   the full AirName with Copy on the person page; People subtitles in
   direction words; "Their role" and "Your role" on the person page;
   `SetAttendeeRole` needs `Members` (Owner only). (UI: see 26, 27)

6d. `DetachOccurrence`: invite someone to one occurrence (committed `766d84f`,
   2026-12-10; Gus chose to skip the remaining hand tests): the standalone
   event is created first, then `DetachOccurrence { date, by }` marks the date
   on the series as `Exception::Detached { by }`. It also carried three small
   behavior fixes: an Owner always sees an event in My calendar (Q-I), the
   Shared with me label is the role on that owner's event that starts latest
   (Q-J), and an Editor can't remove their own row (Q-L). Also in the commit:
   the new-event and Change repeat flows drop How Often? and Repeat Until and
   keep Repeats and How Many Times?, and the role wording changes. No version
   bump.

7a. Busy times, private-event rules and Stop sharing (committed `4a1062c`,
   2026-12-10): the `Busy` contract (`CoconutBusyV7`, epochs), the Owner
   device's reconciler, sharing and re-keying Busy for Availability defaults,
   Availability layers in Shared with me and shown as "Busy" blocks in Home;
   private hides only from layer entries (`may_hold`); the person page's
   Stop sharing (later removed by the People simplification, which folded it
   into Remove and Change role).
7b. Meeting requests from Availability people (committed `3533865`,
   2026-12-10): the `MeetingRequest` contract (`CoconutRequestV7`), the
   Propose a Meeting form and Your requests on the shared page, and Invites'
   Meeting requests with the Owner's Accept / Decline page.

   7a and 7b are not yet hand-tested; Gus tests all of step 7 together.

6e. The one `CoconutEventV7` bump, at the start: the per-occurrence answers map
   on `Event`, with `created` (committed `776f32e`, 2026-12-11). Then
   `RespondOccurrence`, invitee time proposals (Viewers included) and Proposal
   review (UI: see 27, 28, 29), with the drop rules for answers and proposals
   when an occurrence is cancelled, moved or pruned. The Availability flow is
   not here: it was built in 7b.

People simplification (committed `010043d`, 2026-12-11): the separate Stop
sharing action is gone; Remove and Change role → Availability take the person
off upcoming events this user manages, and Change role has a review page.

Final cleanup pass (committed `a6e042c`, 2026-12-11): "This and following
events" (`EventRecord::split_series`, a client flow with no contract change),
Hide event and Block sender with People > Hidden & blocked, the `interval: 0`
safety guard in `init`, and Propose new time hidden on solo events.

Left:

The History log (UI: see 23) stays as Created by / Last changed by on the
event detail page, and notifications are out of 1.0.

### After 1.0

- Reminders and notifications
- Search
- Week view
- Inviting people who don't use Coconut (for example by email)
- A contacts app in the ramp stack (today "contacts" are chk `Profile`s on the
  device plus People defaults; events from anyone else are dropped silently).

### Product roadmap (priority order)

Decided 2026-12-24 (Gus), following a comparison with Google Calendar.
The order below ranks product priorities, not release commitments or an
implementation sequence. The existing 1.0 scope remains unchanged until we
agree on a plan for these items.

1. **External calendar invitations.** Exchange invitations with people outside
   Coconut (including Google Calendar and Outlook), with replies, updates and
   cancellations in both directions. Prefer open calendaring standards.
2. **Cross-platform availability.** Make Coconut reliably available on iOS,
   Android and desktop, with consistent behavior and synchronization.
3. **Reminders and notifications.** Support event reminders and timely notices
   of new invitations, changes and cancellations.
4. **AI agent integration.** Demonstrate an AIR-enabled agent using its own
   identity to manage a calendar within the permissions granted by its owner.
5. **Recovery and reliability.** Verify identity and data recovery, backups,
   offline behavior and dependable synchronization across devices.
6. **Calendar import and export.** Provide a practical migration path and
   portable event data, including iCalendar (.ics) support.
7. **Daily usability improvements.** Consider search, week view, jumping to a
   date, faster event creation and clearer summaries of days with many events.

For each item, agree on the requirements, dependencies, acceptance criteria and
implementation plan before changing the spec's feature scope or the code.

------

## 6. Open questions from design v1

Things the mockups show, or the Google Calendar study raised, that the spec
doesn't decide yet (the audit's design questions, decided 2026-12-10, are at the
end of this section). The open questions in sections 2 and 4 still stand.

**New events**

- **Ending a regular event.** Decided 2026-11-16: no End Date step; the
  end date comes from the overnight rule (see the new-event forms). Decided 2026-12-23
  (Gus): the new-event End Time list opens 30 minutes after the chosen
  Start Time (UI: see 03)
- **Time zone in the forms.** Change time: decided 2026-11-17, it uses the
  event's own time zone and names it on the review (an all-day event becoming
  timed takes the device's zone). Still open: the new-event forms use the
  device's time zone (UI: see 05). Is there a time-zone step in 1.0, and if so,
  a typed zone name or a short list?
- **Date window.** Decided 2026-11-17: `DD-MM` has no year, so typed dates run
  from today to about a year ahead (`Event::date`). Since 2026-12-22 the
  month's new-event form uses a Date list from today to the end of the Month
  window instead (see the Date list above); a past day can't be picked there
  (UI: see 04). From a Day view (2026-11-20), Date / First Day is
  skipped and the start is that day's full `NaiveDate`, so a day in the 13th
  month keeps its year.
- **12-hour AM/PM display.** Decided 2026-11-20: every time shown to the
  user is 12-hour. Review tables, save messages and the detail Time row
  use `Timing::format_time` (`"%-I:%M %p"`, e.g. "9:30 AM", "11:00 PM").
  List rows use `Timing::format_short_time`, which drops ":00" on the hour
  ("11 PM", "9:30 PM"). In the new-event form, Start Time and End Time are
  quarter-hour lists labelled with `format_time` (2026-12-22). In Change time
  and the request form they are text steps
  (placeholder "9:30 AM") that accept 12-hour forms (`9:30 AM`, `9:30pm`,
  `9am`) and 24-hour `21:30` (`Event::time`); see Time input below.
  Storage stays chrono (`NaiveTime` / `NaiveDateTime`) and the contract
  stays `CoconutCalendarV3`.
- **Time input.** Decided 2026-11-23 (Gus): keep accepting both 12-hour and
  24-hour input and keep showing 12-hour everywhere. Times can also be typed
  without a colon: 3 or 4 digits, the last two being minutes, 24-hour without
  am/pm (`930` is 9:30 AM, `2130` is 9:30 PM) and 1–12 with it (`930pm`). A
  bare `9` stays invalid. The error leads with 12-hour: "Type a time like
  9:30 AM or 9:30 PM." (the old "Use 9:30 AM or 21:30." read as if the two
  were the same time). Storage and display are unchanged. End Time
  (2026-11-23, step 4k): with no AM/PM and an hour of 1–12, it takes
  whichever of AM or PM comes first after the start, so Start `930`, End
  `130` is 9:30 AM to 1:30 PM. Typed AM/PM, hours 0 and 13–23 mean exactly
  what was typed. A leading zero (`0130`) counts as typed 24-hour: 1:30 AM
  (confirmed by Gus 2026-11-24). Change time with an End Date later than the
  start date (2026-11-24, step 4l, Gus): a bare 1–12 hour is ambiguous there,
  so it's an error, "Add AM or PM, like 10:00 AM."; on the start date the
  4k rule still applies.
- **Quick create, search, schedule view.** Are any of these wanted early? The
  month root's one header icon is free and could open Search or "Go to date"
  (UI: see 19).

**Editing**

- **Saving several fields at once.** Decided 2026-11-17: one Save on Edit
  details (UI: see 08) sends one message per changed field, comparing after
  trimming, so an unchanged field sends nothing.
- **Changing privacy.** Decided: 07 gets a Change privacy action that opens screen 11's privacy radio. The Figma mockup of 07 still needs the button added.
- **One link.** Decided 2026-11-20 (Gus): one optional `link` replaces the
  video link and the attachments. The new-event form's Link is on the
  Additional options page (it was a step after Info until 2026-12-22), with a
  Paste action; Edit details edits it (no Paste); clearing it means saving it
  blank.

**Repeating events and exceptions**

- **Repeat Days when Frequency isn't Weekly.** Decided 2026-11-17: Frequency
  and Repeat Days are one Repeats step with seven options (see `Recurrence`).
- **Repeating all-day events.** Decided 2026-11-17: a fourth picker option,
  Repeating All-Day, with its own form. (Obsolete since 2026-12-22: no picker;
  use Change time and Change repeat after saving.)
- **Repeat options.** Decided 2026-11-17: every N, the nth weekday of the
  month, and ending after N times are in 1.0. Still open: choosing 4th or
  last weekday when the start is on the 22nd–28th and also the month's last.
- **A start date that doesn't match the rule.** Decided 2026-11-17: the first
  occurrence is the first matching date on or after it; the review shows First.
- **Editing a repeating event in 3a.** Decided 2026-11-17: every edit applied
  to the whole series until 3b. Superseded by 3b (see Exceptions).
- **Ask the scope before or after editing?** Decided 2026-11-17: before (Which
  Events?, then the flow), as design v1 shows (UI: see 16).
- **"This and following."** Not in 3b; built in the cleanup pass (committed
  `a6e042c`) as the client flow `EventRecord::split_series` (see the
  `split_series` flow in section 2).
- **"This and following" on the first occurrence.** The mockup note suggests
  hiding it there, as Google does (UI: see 16). `split_series` from the first
  date would leave an old series that ends before it starts. Built that way:
  the option is hidden on the first occurrence, and if called there anyway,
  `split_series` changes or deletes the whole series.
- **"Google behaves the same way"** (detaching an occurrence when inviting
  someone to it, in `Exception`). Google's API guide suggests it keeps such an
  occurrence as an exception of the series. Check or reword.

**Views**

- **Month summary after the day's events have ended.** Superseded 2026-12-23:
  a day with two or more counted occurrences now shows "N events" at any time
  (see "Month summary for a day with several events"). Decided 2026-11-20:
  once every event on a day with several events has ended, the row shows
  "N events"; a day with one event keeps its summary. An all-day event counts
  as not ended for its whole day, but shows only when no unended timed event
  is left. Future multi-event days follow the same rule (the first event, not
  the mockup's "2 events"), with no "+N". Refreshing when an event ends while
  the app is open is deferred until chk keeps the scroll position. The Day
  subtitle stays "Repeats".
- **Create Event from the Day view.** Decided 2026-11-20 (Gus): today and
  later Day views have a Create Event bumper (under "No events on this day."
  when the day is empty). It opens the same Regular form as the month (the
  picker it opened then is gone, 2026-12-22); Date is skipped and the start is
  that day. Every month row is tappable and
  shows a chevron, including empty and past days, because chk shows a chevron
  on any row with a flow. A past Day view has no button.
- **Ellipsis.** Decided 2026-11-20: month and Day list rows, and review and
  detail table values, measure text with the renderer's layout and shorten
  it with "…" (`DayScreen::fit_label`; see the views in section 5). The
  helper is temporary until chk's renderer draws its own ellipsis. Still
  open: page header titles still clip mid-letter. chk's own one-line
  ellipsis is still drawn outside the row (see the notes for chk's
  developer).
- **Overnight events in the month.** Decided 2026-11-23 (Gus): a timed
  event under 24 hours shows on the month only on its start day, like Google
  Calendar; the Day view still lists its tail. Timed events of 24 hours or
  more and all-day spans still show on every day they cover.
- **Link validation.** Decided 2026-11-23 (Gus): the Link field (then a
  step, now on Additional options) and Edit
  details accept only a blank value or an http/https web address, checked by
  `Event::web_link`. A link typed without a scheme gets `https://`
  (`meet.google.com/abc` is stored as `https://meet.google.com/abc`). Hosts
  are ASCII letters, digits and hyphens with at least one dot. Links already
  in AIR aren't re-checked, so an old invalid link has to be fixed or cleared
  before Edit details can save. Known gaps: a scheme-less link with `://`
  later on (such as `example.com/go?to=https://x`) is refused, and iOS
  capitalises the first letter typed.

**Invites and proposals**

- **Proposals for all-day events.** Google doesn't allow them; the spec does.
  Keep? (UI: see 28)
- **Removing an unwanted invite.** Invites from non-contacts are dropped
  silently (built in 6b, see "Inviting people" point 3). The hide list
  (`HideEvent`, `HideSender`) in `Settings` got its screens in the cleanup
  pass (committed `a6e042c`): Hide event, Block sender, Block on a Shared with
  me page, and People > Hidden & blocked (see "Inviting people" screens).
  `HideEvent` is keyed by the instance id,
  which changes on every re-key, so a hidden event comes back after a re-key.
- **Declined events.** Decided and built in 6c (D3): Decline is stored as
  `Response::Declined`, the event leaves the month and Day lists, stays under
  Answered in Invites, and the answer can be changed later.

**Roles and history**

- **Display names.** chk's `Profile` contract stores a `username` and `avatar`
  for each `Name`, and the people pickers use it (UI: see 21, 24). Step 5's
  People tab and the event detail attribution rows read those profiles when
  they exist, and otherwise show a short form of the public key.
- **Change history.** Screen 23 sketches a list of who changed what, from each
  message's `metadata.signer`, but it isn't in the order of work (UI: see 23).
  Step 5 stores `created_by` and `last_changed_by` and shows them on the
  event detail page instead of building this log.

**Decided 2026-12-10 (Gus, from the 2026-12-09 spec audit)**

- **Q-A.** Busy times: one `Busy` instance per Owner (step 7).
- **Q-B.** Availability proposes a new meeting in a free slot, as a request on
  the Busy instance.
- **Q-C.** No Shared tab in 1.0: layers in Home plus People > Shared with me.
- **Q-D.** Viewers may propose a time.
- **Q-E.** Per-occurrence answers in a separate map on `Event` (one
  `CoconutEventV7` bump at 6e).
- **Q-F.** `DetachOccurrence` creates the standalone event first, then marks
  the date on the series with the appended `DetachOccurrence { date, by }`
  (`Exception::Detached { by }`). Built in 6d.
- **Q-G.** Busy includes private events (times only).
- **Q-H.** Private hides an event only from layer entries; invited attendees
  are allowed.
- **Q-I.** An Owner always sees an event in My calendar; to create for someone,
  add them as an Owner default. Built in 6d.
- **Q-J.** The Shared with me role is the user's role on that owner's newest
  event. Built in 6d as the event that starts latest, since events stored no
  creation time; since 6e (`created`) it's the newest created.
- **Q-K.** 1.0 removes from People for new events only; a bulk "Stop sharing
  past events" is required before any public release. Built in 7a as Stop
  sharing; since the People simplification (`010043d`), Remove and Change role
  → Availability do it for upcoming events.
- **Q-L.** An Editor can't remove their own row. Built in 6d.
- **Q-M.** Nicknames are keyed by `Name` and kept after removal from People.
- **Q-N.** No bump through 6d; one `CoconutEventV7` bump at the start of 6e;
  step 7 adds a new Busy contract id.

**Still open**

- **Step 7 risks and gaps (7a, 7b):**
  - **`Timing` layout exposure.** `MeetingRequest` stores a `Timing`. If the
    6e `CoconutEventV7` bump changes `Timing`'s layout, `MeetingRequest` needs
    `CoconutRequestV8` at the same time, or old request instances fail to
    decode at launch. Settled: the 6e bump left `Timing` unchanged.
  - **Reconciler in a page build.** It runs only when the Home root builds.
    If chk rebuilds a hidden root tab only when it's shown again, Busy updates
    wait until Home is visible. **Cross-device ping-pong:** two devices of
    the same Owner that briefly hold different events (one hasn't synced an
    event or a profile yet) undo each other's `Sync` on every rebuild until
    they converge. It ends, but it's chatty.
  - **Busy only grows.** Over events keep their blocks.
  - **Double accept.** If `Answer` is lost after the event was made, the
    request still shows as waiting, and a second Accept makes a second event.
    Two Owner devices accepting at once can also make two events. Duplicates
    are possible; lost events aren't.
  - **Removed people can't withdraw requests.** Requests already sent stay
    shared with the Owner and readable by both. They're hidden from the
    Owner's views, but a removed person can't withdraw them, and a modified
    client could keep creating new ones (hidden, but stored; no rate limit).
  - **Stop sharing and removed people.** The separate Stop sharing action is
    gone (People simplification, `010043d`), but Remove and Change role →
    Availability are on the person page too, so someone already removed from
    People still can't be reached, and stays on upcoming events they were on.
  - **chk's 4-watch limit.** chk's tuple `Watcher` goes up to 4, and Home,
    Day, People and Invites now use all 4, so a new list on those pages needs
    another way to read it.
- **Contacts filter gaps.** The fix is built (`ba4fa09`); three known gaps
  remain, listed under "Inviting people" in section 2. Testing waits until
  after step 7.
- **prism2 version in the 6d brief.** The 6d brief named prism2 3.0.4, but
  CLAUDE.md pins prism2 3.1.0, and the committed `Cargo.lock` at `766d84f`
  (and now) has prism2 3.1.0. Only the brief was wrong; nothing was affected.

- **A role-change screen.** Whether events need one. No screen sends
  `SetAttendeeRole`, and since 6c only Owners may change roles.
- **A red dot on the Invites navigation item** for a new invite is wanted but
  blocked. pelican's `RootInfo` (rev 4522d29) has no badge field, and chk (rev
  2da2ba1) builds the navigator once at startup. It needs a pelican/chk change:
  a badge flag on `RootInfo` plus a live update path.

------

## Notes

Roles might become confusing to Bob. I need to explain to Bob exactly which actions each role is capable of performing. (Design v1: each option on the role step says what the role can do. See 21b.)

I should implement a color system (red for work events, blue for personal, etc). This would allow for various roles to have access to different types of events in Bob's calendar. Work colleagues should not have the ability to see Bob's doctor appointments. (Design v1: chk can't color rows, so the category is a text label instead. See 11, 18, 19.)

If Bob has a trusted agent, he in theory has the ability to only go "hands on" one initial time with Coconut (assigning Owner to his agent). Bob could then only interact with his agent in his it's own UI, who would then interact with Coconut as need be.

I need to implement a changelog so Bob can trace blame for mistaken actions. (Design v1 sketches it as screen 23; see section 6.)

There are two visions of the future as humans interact with software, both of which will be realized with Coconut.

1. Most interactions a human has with software will be with his own agent in it's own UI (Grok Bot).

2. The current limitations of software mean that agents currently have to use Bob's personal credentials to interact with said software. This should change. Bots should, for all intents and purposes, be treated as humans. This means that agents should have their own creds. Software moving forward will thus need to reflect various ownership properties. It will be multiuser.
