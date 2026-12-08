use chk::{Context, State};
use chrono::{Datelike, Days, NaiveDate, NaiveTime, TimeDelta, Timelike};
use chrono_tz::Tz;
use ramp::prism::air::{Contract, Id, Instance, Metadata, Name};
use serde::{Deserialize, Serialize};

use std::collections::BTreeMap;

mod timing;
pub use timing::*;
mod recurrence;
pub use recurrence::*;
mod exception;
pub use exception::*;
mod role;
pub use role::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Category {
    Work,
    Personal,
}

impl Category {
    /// In the order the new-event form lists them; `Personal` first, as new events default to it.
    pub fn options() -> [Category; 2] { [Category::Personal, Category::Work] }

    pub fn label(self) -> &'static str {
        match self {
            Category::Work => "Work",
            Category::Personal => "Personal",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Attendee {
    name: Name,
    response: Response,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Response {
    Pending,
    Accepted,
    Declined,
    Tentative,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Event {
    title: String,
    timing: Timing,
    location: Option<String>,
    info: Option<String>,
    attendees: Vec<Attendee>,
    link: Option<String>,
    recurrence: Option<Recurrence>,
    category: Category,
    time_proposals: Vec<TimeProposal>,
    private: bool,
    deleted: bool,
    created_by: Name,
    last_changed_by: Name,
}

impl Event {
    pub fn window_start() -> NaiveDate {
        Timing::today().with_day(1).unwrap()
    }

    pub fn date(input: &str) -> Option<NaiveDate> {
        Self::date_from(input, Timing::today())
    }

    /// The first `DD-MM` date on or after `earliest`: `earliest`'s year, else the next year.
    pub fn date_from(input: &str, earliest: NaiveDate) -> Option<NaiveDate> {
        [earliest.year(), earliest.year() + 1].into_iter()
            .filter_map(|year| {
                NaiveDate::parse_from_str(&format!("{input}-{year}"), "%d-%m-%Y").ok()
            })
            .find(|date| *date >= earliest)
    }

    /// Reads a typed time: `9:30 PM`, `9:30pm`, `9pm`, `21:30`, or three or four digits whose
    /// last two are the minutes (`930`, `2130`, `930pm`). With AM/PM the hour is 1 to 12;
    /// without, 0 to 23. A bare hour such as `9` is ambiguous, so it's rejected. With `after`
    /// (End Time's start), an hour of 1 to 12 with no AM/PM and no leading zero (`130`, not
    /// `0130`) is AM or PM, whichever comes first on the clock from `after`, or equals it. On a
    /// `later_day` (End Date after the start date) that hour needs AM or PM instead.
    pub fn time(input: &str, after: Option<NaiveTime>, later_day: bool) -> Result<NaiveTime, &'static str> {
        let unreadable = "Type a time like 9:30 AM or 9:30 PM.";
        let uppercase = input.trim().to_ascii_uppercase();
        let before = uppercase.strip_suffix("AM").or_else(|| uppercase.strip_suffix("PM"));
        let clock = before.unwrap_or(&uppercase).trim_end();
        let digits = (3..=4).contains(&clock.len()) && clock.chars().all(|c| c.is_ascii_digit());
        let clock = if digits {
            let (hour, minute) = clock.split_at(clock.len() - 2);
            format!("{hour}:{minute}")
        } else {
            clock.to_string()
        };
        match before {
            Some(before) => {
                let meridiem = &uppercase[before.len()..];
                let clock = if clock.contains(':') { clock } else { format!("{clock}:00") };
                NaiveTime::parse_from_str(&format!("{clock} {meridiem}"), "%I:%M %p")
                    .map_err(|_| unreadable)
            }
            None => {
                let time = NaiveTime::parse_from_str(&clock, "%H:%M").map_err(|_| unreadable)?;
                let ambiguous = !clock.starts_with('0') && (1..=12).contains(&time.hour());
                match after {
                    _ if ambiguous && later_day => Err("Add AM or PM, like 10:00 AM."),
                    Some(start) if ambiguous => {
                        let other = time.with_hour((time.hour() + 12) % 24).ok_or(unreadable)?;
                        let ahead = |time: &NaiveTime| {
                            (*time - start + TimeDelta::days(1)).num_minutes() % (24 * 60)
                        };
                        Ok(std::cmp::min_by_key(time, other, ahead))
                    }
                    _ => Ok(time),
                }
            }
        }
    }

    /// Reads any new-event form. They differ only in their timing steps and, for the repeating
    /// forms, the four repeat steps after them; all end with Location, Info and Link. Timed
    /// events use the device's time zone. With `day` (the Day view's Create Event), the form
    /// skipped Date / First Day and the event starts on `day`. `None` if the timing steps fail
    /// their checks (see `Timing::from_states`).
    pub fn from_states(states: &[State], day: Option<NaiveDate>) -> Option<Event> {
        let [
            State::Text(title), State::Enumerator(category), steps @ .., State::Text(location),
            State::Text(info), State::Text(link),
        ] = states else {
            unreachable!()
        };
        let (timing, repeat) = match steps {
            [timing @ .., State::Enumerator(_), _, _, _] => steps.split_at(timing.len()),
            timing => (timing, &[][..]),
        };
        let timing = match day {
            Some(day) => Timing::from_start(day, timing, Timing::device_zone()),
            None => Timing::from_states(timing, Timing::device_zone()),
        }?;
        let start = timing.start_date();
        Some(Event {
            title: title.trim().to_string(),
            timing,
            location: Self::optional(location),
            info: Self::optional(info),
            attendees: vec![],
            // The Link step checked it, so it's never `Err` here.
            link: Self::web_link(link).ok().flatten(),
            recurrence: (!repeat.is_empty()).then(|| Recurrence::from_states(repeat, start, start))
                .flatten(),
            category: Category::options()[*category],
            time_proposals: vec![],
            private: false,
            deleted: false,
            // Placeholders: `apply` sets both from the sender.
            created_by: Name::orange_me(),
            last_changed_by: Name::orange_me(),
        })
    }

    // DEV 6a: remove in 6b
    /// The share harness's test event: "Share test", all day today, Personal, nothing else set.
    pub fn share_test() -> Event {
        let today = Timing::today();
        Event {
            title: "Share test".to_string(),
            timing: Timing::AllDay { first_day: today, last_day: today },
            location: None,
            info: None,
            attendees: vec![],
            link: None,
            recurrence: None,
            category: Category::Personal,
            time_proposals: vec![],
            private: false,
            deleted: false,
            // Placeholders: `apply` sets both from the sender.
            created_by: Name::orange_me(),
            last_changed_by: Name::orange_me(),
        }
    }

    pub fn title(&self) -> &str { &self.title }
    pub fn timing(&self) -> &Timing { &self.timing }
    pub fn location(&self) -> Option<&str> { self.location.as_deref() }
    pub fn info(&self) -> Option<&str> { self.info.as_deref() }
    pub fn attendees(&self) -> &[Attendee] { &self.attendees }
    pub fn link(&self) -> Option<&str> { self.link.as_deref() }
    pub fn recurrence(&self) -> Option<&Recurrence> { self.recurrence.as_ref() }
    pub fn category(&self) -> Category { self.category }
    pub fn time_proposals(&self) -> &[TimeProposal] { &self.time_proposals }
    pub fn private(&self) -> bool { self.private }
    pub fn created_by(&self) -> Name { self.created_by }
    pub fn last_changed_by(&self) -> Name { self.last_changed_by }

    pub fn optional(input: &str) -> Option<String> {
        let input = input.trim();
        (!input.is_empty()).then(|| input.to_string())
    }

    /// Checks a link typed into a form. Blank is `Ok(None)`. Otherwise it must be one token:
    /// an `http://` or `https://` scheme (`https://` is added if there's none; any other
    /// scheme, like `mailto:`, is refused), then a host of dot-separated labels of letters,
    /// digits and inner hyphens, at least two of them, then an optional `:port` of digits and
    /// anything after `/`, `?` or `#`. `Err` holds the message the form shows.
    pub fn web_link(input: &str) -> Result<Option<String>, &'static str> {
        let input = input.trim();
        if input.is_empty() { return Ok(None); }
        let error = "Enter a full link, like https://meet.google.com/abc";
        if input.contains(char::is_whitespace) { return Err(error); }
        // Letters, then a `:` not followed by a digit, is a scheme; a digit means a port.
        let scheme = input.split_once(':').is_some_and(|(scheme, rest)| {
            !scheme.is_empty() && scheme.chars().all(|c| c.is_ascii_alphabetic())
                && !rest.starts_with(|c: char| c.is_ascii_digit())
        });
        let (rest, link) = match input.split_once("://") {
            Some((scheme, rest)) if scheme.eq_ignore_ascii_case("http")
                || scheme.eq_ignore_ascii_case("https") => (rest, input.to_string()),
            Some(_) => return Err(error),
            None if scheme => return Err(error),
            None => (input, format!("https://{input}")),
        };
        let (host, tail) = rest.split_at(rest.find([':', '/', '?', '#']).unwrap_or(rest.len()));
        let host_ok = host.contains('.') && host.split('.').all(|label| {
            !label.is_empty() && !label.starts_with('-') && !label.ends_with('-')
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        });
        let port_ok = tail.strip_prefix(':').is_none_or(|port| {
            port.split(['/', '?', '#']).next()
                .is_some_and(|digits| !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()))
        });
        if !host_ok || !port_ok { return Err(error); }
        Ok(Some(link))
    }

    /// The series' timing for the occurrence whose original date is `date`, ignoring any
    /// exception, or `None` if the rule doesn't pick `date`. An event that doesn't repeat has
    /// one, on its start date.
    pub fn series_timing(&self, date: NaiveDate) -> Option<Timing> {
        let start = self.timing.start_date();
        let Some(recurrence) = &self.recurrence else {
            return (date == start).then_some(self.timing);
        };
        if !recurrence.occurs_on(date, start, recurrence.last(start)) { return None; }
        self.timing.moved_to(date)
    }

    /// The exception on the occurrence whose original date is `date`, if it has one.
    pub fn exception(&self, date: NaiveDate) -> Option<&Exception> {
        self.recurrence.as_ref()?.exceptions().get(&date)
    }

    /// The occurrence's own changes, if it was changed (not cancelled).
    pub fn changes(&self, date: NaiveDate) -> Option<&Override> {
        match self.exception(date)? {
            Exception::Changed(changes) => Some(changes),
            Exception::Cancelled => None,
        }
    }

    /// The occurrence's effective timing: its own if it was moved, else the series' moved to
    /// `date`. `None` if there's no such occurrence or it was cancelled.
    pub fn occurrence(&self, date: NaiveDate) -> Option<Timing> {
        let series = self.series_timing(date)?;
        match self.exception(date) {
            Some(Exception::Cancelled) => None,
            Some(Exception::Changed(changes)) => Some(changes.timing().copied().unwrap_or(series)),
            None => Some(series),
        }
    }

    /// The occurrence as an event of its own: the series' fields with its `Override` applied
    /// (the views show these). `None` if there's no such occurrence or it was cancelled.
    pub fn effective(&self, date: NaiveDate) -> Option<Event> {
        let timing = self.occurrence(date)?;
        let mut event = Event { timing, ..self.clone() };
        let Some(changes) = self.changes(date) else { return Some(event) };
        if let Some(title) = changes.title() { event.title = title.to_string(); }
        if let Some(location) = changes.location() {
            event.location = location.map(str::to_string);
        }
        if let Some(info) = changes.info() { event.info = info.map(str::to_string); }
        if let Some(link) = changes.link() { event.link = link.map(str::to_string); }
        Some(event)
    }

    /// How many single changes `apply` would drop if the series became `timing` with the
    /// rule `recurrence`: those whose original date the new rule no longer picks. `None` for
    /// `recurrence` means it stops repeating, which drops them all.
    pub fn dropped(&self, timing: &Timing, recurrence: Option<&Recurrence>) -> usize {
        let Some(current) = &self.recurrence else { return 0 };
        let start = timing.start_date();
        let Some(recurrence) = recurrence else { return current.exceptions().len() };
        let last = recurrence.last(start);
        current.exceptions().keys().filter(|date| !recurrence.occurs_on(**date, start, last))
            .count()
    }

    /// `dropped` for a whole-series Change time, whose rule follows the new start.
    pub fn dropped_by_timing(&self, timing: &Timing) -> usize {
        self.dropped(timing, self.retimed(timing).as_ref())
    }

    /// The repeat rule once the series' timing becomes `timing` (see `Recurrence::moved`).
    fn retimed(&self, timing: &Timing) -> Option<Recurrence> {
        let (from, to) = (self.timing.start_date(), timing.start_date());
        self.recurrence.as_ref().map(|recurrence| recurrence.moved(from, to))
    }

    /// The occurrences covering `date` in `zone`, with their original dates. Only start dates
    /// that could reach `date` are checked, not every date since the start: an occurrence ends
    /// `days` calendar days after its start date in its own zone, and zones differ by up to 26
    /// hours, so in `zone` it starts at most 2 days earlier or later. So it covers `date` only
    /// if it starts between `days + 2` days before `date` and 2 days after.
    fn covering(&self, date: NaiveDate, zone: Tz) -> Vec<(NaiveDate, Timing)> {
        let start = self.timing.start_date();
        let Some(recurrence) = &self.recurrence else {
            return match self.timing.covers(date, zone) {
                true => vec![(start, self.timing)],
                false => vec![],
            };
        };
        let last = recurrence.last(start);
        // Original dates whose occurrence isn't at its series time: cancelled, or moved.
        let away = |day: &NaiveDate| match recurrence.exceptions().get(day) {
            Some(Exception::Cancelled) => true,
            Some(Exception::Changed(changes)) => changes.timing().is_some(),
            None => false,
        };
        // Moved occurrences can be anywhere, so each is checked on its own. Exceptions are few.
        let moved = recurrence.exceptions().iter()
            .filter_map(|(day, exception)| match exception {
                Exception::Changed(changes) => changes.timing().map(|timing| (*day, *timing)),
                Exception::Cancelled => None,
            })
            .filter(|(day, timing)| {
                recurrence.occurs_on(*day, start, last) && timing.covers(date, zone)
            });
        let earliest = date.checked_sub_days(Days::new(self.timing.days() + 2));
        let (Some(earliest), Some(latest)) = (earliest, date.checked_add_days(Days::new(2))) else {
            return moved.collect();
        };
        earliest.iter_days().take_while(|day| *day <= latest)
            .filter(|day| recurrence.occurs_on(*day, start, last) && !away(day))
            .filter_map(|day| Some((day, self.timing.moved_to(day)?)))
            .filter(|(_, timing)| timing.covers(date, zone))
            .chain(moved)
            .collect()
    }
}

/// One appearance of an event on a day.
#[derive(Debug, Clone, Copy)]
pub struct Occurrence<'a> {
    id: EventId,
    event: &'a Event,
    date: NaiveDate,
    timing: Timing,
}

impl<'a> Occurrence<'a> {
    pub fn id(&self) -> EventId { self.id }
    /// The series. Use `title` and `timing` for this occurrence's own values.
    pub fn event(&self) -> &'a Event { self.event }
    /// Its own title if it was renamed, else the series'.
    pub fn title(&self) -> &'a str {
        self.event.changes(self.date).and_then(Override::title).unwrap_or(&self.event.title)
    }
    /// The date it would normally start on, in the event's own zone. It identifies the
    /// occurrence within its series.
    pub fn date(&self) -> NaiveDate { self.date }
    /// This occurrence's own timing; the event's `timing` is only the first one's.
    pub fn timing(&self) -> &Timing { &self.timing }
}

/// Postcard encodes variants by position: only append new variants, never insert or reorder.
/// (They were reordered once, for `CoconutCalendarV3`, which started with no data.)
#[derive(Debug, Clone, Hash, Serialize, Deserialize)]
pub enum CalendarMessage {
    CreateEvent { id: EventId, event: Box<Event> },
    DeleteEvent { id: EventId },
    SetTitle { id: EventId, title: String },
    SetTiming { id: EventId, timing: Timing },
    SetLocation { id: EventId, location: Option<String> },
    SetInfo { id: EventId, info: Option<String> },
    SetLink { id: EventId, link: Option<String> },
    SetCategory { id: EventId, category: Category },
    SetPrivate { id: EventId, private: bool },
    SetRecurrence { id: EventId, recurrence: Option<Recurrence> },
    CancelOccurrence { id: EventId, date: NaiveDate },
    ChangeOccurrence { id: EventId, date: NaiveDate, changes: Override },
    RestoreOccurrence { id: EventId, date: NaiveDate },
    /// Adds `name`, or changes their role if they're already on the calendar.
    SetRole { name: Name, role: Role },
    RemoveMember { name: Name },
}

impl CalendarMessage {
    /// The event the message changes, if it's about one.
    fn event(&self) -> Option<EventId> {
        match self {
            CalendarMessage::CreateEvent { id, .. } | CalendarMessage::DeleteEvent { id }
            | CalendarMessage::SetTitle { id, .. } | CalendarMessage::SetTiming { id, .. }
            | CalendarMessage::SetLocation { id, .. } | CalendarMessage::SetInfo { id, .. }
            | CalendarMessage::SetLink { id, .. } | CalendarMessage::SetCategory { id, .. }
            | CalendarMessage::SetPrivate { id, .. } | CalendarMessage::SetRecurrence { id, .. }
            | CalendarMessage::CancelOccurrence { id, .. }
            | CalendarMessage::ChangeOccurrence { id, .. }
            | CalendarMessage::RestoreOccurrence { id, .. } => Some(*id),
            CalendarMessage::SetRole { .. } | CalendarMessage::RemoveMember { .. } => None,
        }
    }
}

/// The one AIR record per identity. Deleting only marks an event; AIR never erases data.
/// `members` always holds `creator` as an Owner.
#[derive(Debug, Clone, Hash, Serialize, Deserialize)]
pub struct Calendar {
    events: BTreeMap<EventId, Event>,
    creator: Name,
    members: BTreeMap<Name, Role>,
}

impl Calendar {
    /// The location is `hash((), signer)`, so this returns the existing calendar if there is one.
    pub fn open(ctx: &mut Context) -> Instance<Calendar> {
        ctx.air.instances::<Calendar>().create(())
    }

    pub fn create_event(calendar: &mut Instance<Calendar>, event: Event) {
        let id = EventId::random();
        calendar.send(CalendarMessage::CreateEvent { id, event: Box::new(event) });
    }

    pub fn delete_event(calendar: &mut Instance<Calendar>, id: EventId) {
        calendar.send(CalendarMessage::DeleteEvent { id });
    }

    pub fn set_title(calendar: &mut Instance<Calendar>, id: EventId, title: String) {
        calendar.send(CalendarMessage::SetTitle { id, title });
    }

    pub fn set_timing(calendar: &mut Instance<Calendar>, id: EventId, timing: Timing) {
        calendar.send(CalendarMessage::SetTiming { id, timing });
    }

    pub fn set_location(calendar: &mut Instance<Calendar>, id: EventId, location: Option<String>) {
        calendar.send(CalendarMessage::SetLocation { id, location });
    }

    pub fn set_info(calendar: &mut Instance<Calendar>, id: EventId, info: Option<String>) {
        calendar.send(CalendarMessage::SetInfo { id, info });
    }

    pub fn set_link(calendar: &mut Instance<Calendar>, id: EventId, link: Option<String>) {
        calendar.send(CalendarMessage::SetLink { id, link });
    }

    pub fn set_category(calendar: &mut Instance<Calendar>, id: EventId, category: Category) {
        calendar.send(CalendarMessage::SetCategory { id, category });
    }

    pub fn set_private(calendar: &mut Instance<Calendar>, id: EventId, private: bool) {
        calendar.send(CalendarMessage::SetPrivate { id, private });
    }

    /// `None` stops the event repeating.
    pub fn set_recurrence(calendar: &mut Instance<Calendar>, id: EventId, recurrence: Option<Recurrence>) {
        calendar.send(CalendarMessage::SetRecurrence { id, recurrence });
    }

    /// Cancels one occurrence for good, identified by its original date `date`.
    pub fn cancel_occurrence(calendar: &mut Instance<Calendar>, id: EventId, date: NaiveDate) {
        calendar.send(CalendarMessage::CancelOccurrence { id, date });
    }

    /// Replaces the occurrence's changes with `changes`.
    pub fn change_occurrence(calendar: &mut Instance<Calendar>, id: EventId, date: NaiveDate, changes: Override) {
        calendar.send(CalendarMessage::ChangeOccurrence { id, date, changes });
    }

    /// Removes the occurrence's changes, so it matches the series again.
    pub fn restore_occurrence(calendar: &mut Instance<Calendar>, id: EventId, date: NaiveDate) {
        calendar.send(CalendarMessage::RestoreOccurrence { id, date });
    }

    /// Adds `name` with `role`, or changes their role. The creator's role can't change.
    pub fn set_role(calendar: &mut Instance<Calendar>, name: Name, role: Role) {
        calendar.send(CalendarMessage::SetRole { name, role });
    }

    /// The creator can't be removed.
    pub fn remove_member(calendar: &mut Instance<Calendar>, name: Name) {
        calendar.send(CalendarMessage::RemoveMember { name });
    }

    pub fn creator(&self) -> Name { self.creator }
    /// Everyone with a role, the creator included.
    pub fn members(&self) -> &BTreeMap<Name, Role> { &self.members }
    pub fn role(&self, name: Name) -> Option<Role> { self.members.get(&name).copied() }

    /// `None` if there's no such event or it was deleted.
    pub fn event(&self, id: EventId) -> Option<&Event> {
        self.events.get(&id).filter(|event| !event.deleted)
    }

    // DEV 6a: remove in 6b
    /// How many events aren't deleted.
    pub fn event_count(&self) -> usize { self.events.values().filter(|event| !event.deleted).count() }

    /// Occurrences on `date` in the viewer's time zone `zone`, including every occurrence of a
    /// repeating event that covers it: all-day ones first, then by start.
    pub fn on(&self, date: NaiveDate, zone: Tz) -> Vec<Occurrence<'_>> {
        let mut occurrences = self.events.iter()
            .filter(|(_, event)| !event.deleted)
            .flat_map(|(id, event)| {
                event.covering(date, zone).into_iter().map(|(original, timing)| {
                    Occurrence { id: *id, event, date: original, timing }
                })
            })
            .collect::<Vec<_>>();
        occurrences.sort_by_key(|occurrence| occurrence.timing.instants().map(|(start, _)| start));
        occurrences
    }

    /// What `message` needs the sender's role to allow. Creating a private event also needs
    /// `Privacy`. Changing or restoring an occurrence needs one action per field it sets or
    /// clears. Empty (so it's ignored) for restoring an occurrence that wasn't changed, or a
    /// change that sets nothing.
    fn actions(&self, message: &CalendarMessage) -> Vec<Action> {
        let action = match message {
            CalendarMessage::CreateEvent { event, .. } if event.private => {
                return vec![Action::Create, Action::Privacy];
            }
            CalendarMessage::CreateEvent { .. } => Action::Create,
            CalendarMessage::DeleteEvent { .. } | CalendarMessage::CancelOccurrence { .. } => {
                Action::Delete
            }
            CalendarMessage::SetTitle { .. } => Action::Title,
            CalendarMessage::SetTiming { .. } => Action::Time,
            CalendarMessage::SetLocation { .. } => Action::Location,
            CalendarMessage::SetInfo { .. } => Action::Info,
            CalendarMessage::SetLink { .. } => Action::Link,
            CalendarMessage::SetCategory { .. } => Action::Category,
            CalendarMessage::SetPrivate { .. } => Action::Privacy,
            CalendarMessage::SetRecurrence { .. } => Action::Recurrence,
            CalendarMessage::ChangeOccurrence { changes, .. } => return changes.actions(),
            CalendarMessage::RestoreOccurrence { id, date } => {
                let event = self.events.get(id);
                return event.and_then(|event| event.changes(*date)).map(Override::actions)
                    .unwrap_or_default();
            }
            CalendarMessage::SetRole { .. } | CalendarMessage::RemoveMember { .. } => {
                Action::Members
            }
        };
        vec![action]
    }

    /// Applies a message `apply` has already checked. `signer` sent it.
    fn change(&mut self, message: CalendarMessage, signer: Name) {
        match message {
            CalendarMessage::CreateEvent { id, event } => {
                if event.title.trim().is_empty() || !event.timing.is_valid() { return; }
                let recurrence = event.recurrence.clone().map(Recurrence::normalised);
                if let Some(recurrence) = &recurrence
                    && (!recurrence.is_valid(&event.timing)
                        || !recurrence.exceptions().is_empty()) {
                    return;
                }
                let event = Event {
                    title: event.title.trim().to_string(),
                    attendees: vec![],
                    location: event.location.as_deref().and_then(Event::optional),
                    info: event.info.as_deref().and_then(Event::optional),
                    link: event.link.as_deref().and_then(Event::optional),
                    recurrence,
                    time_proposals: vec![],
                    deleted: false,
                    created_by: signer,
                    last_changed_by: signer,
                    ..*event
                };
                self.events.entry(id).or_insert(event);
            }
            CalendarMessage::DeleteEvent { id } => {
                if let Some(event) = self.events.get_mut(&id) { event.deleted = true; }
            }
            CalendarMessage::SetTitle { id, title } => {
                if let Some(event) = self.editable(id)
                    && let Some(title) = Event::optional(&title) {
                    event.title = title;
                }
            }
            CalendarMessage::SetTiming { id, timing } => {
                if let Some(event) = self.editable(id) && timing.is_valid() {
                    // Keep the repeat rule meaningful if the start date moves. If it no longer
                    // fits (an `until` before the new start), the whole message is ignored.
                    let recurrence = event.retimed(&timing);
                    if recurrence.as_ref().is_some_and(|recurrence| !recurrence.is_valid(&timing)) {
                        return;
                    }
                    // Single changes the new rule no longer picks are dropped.
                    event.recurrence = recurrence.map(|recurrence| {
                        recurrence.pruned(timing.start_date())
                    });
                    event.timing = timing;
                    event.time_proposals.clear();
                }
            }
            CalendarMessage::SetLocation { id, location } => {
                if let Some(event) = self.editable(id) {
                    event.location = location.as_deref().and_then(Event::optional);
                }
            }
            CalendarMessage::SetInfo { id, info } => {
                if let Some(event) = self.editable(id) {
                    event.info = info.as_deref().and_then(Event::optional);
                }
            }
            CalendarMessage::SetLink { id, link } => {
                if let Some(event) = self.editable(id) {
                    event.link = link.as_deref().and_then(Event::optional);
                }
            }
            CalendarMessage::SetCategory { id, category } => {
                if let Some(event) = self.editable(id) { event.category = category; }
            }
            CalendarMessage::SetPrivate { id, private } => {
                if let Some(event) = self.editable(id) { event.private = private; }
            }
            CalendarMessage::SetRecurrence { id, recurrence } => {
                let Some(event) = self.editable(id) else { return };
                let Some(mut recurrence) = recurrence else {
                    event.recurrence = None;
                    return;
                };
                // Exceptions only change through their own messages, so the event's own are kept
                // and any sent here are ignored.
                let exceptions = event.recurrence.as_ref()
                    .map(|current| current.exceptions().clone()).unwrap_or_default();
                *recurrence.exceptions_mut() = exceptions;
                let recurrence = recurrence.normalised();
                if recurrence.is_valid(&event.timing) {
                    // Single changes the new rule no longer picks are dropped.
                    event.recurrence = Some(recurrence.pruned(event.timing.start_date()));
                }
            }
            CalendarMessage::CancelOccurrence { id, date } => {
                if let Some(exceptions) = self.exceptions(id, date) {
                    exceptions.insert(date, Exception::Cancelled);
                }
            }
            CalendarMessage::ChangeOccurrence { id, date, changes } => {
                // Cancelling is permanent, so a cancelled occurrence can't be changed.
                if let Some(changes) = changes.normalised()
                    && let Some(exceptions) = self.exceptions(id, date)
                    && exceptions.get(&date) != Some(&Exception::Cancelled) {
                    exceptions.insert(date, Exception::Changed(changes));
                }
            }
            CalendarMessage::RestoreOccurrence { id, date } => {
                if let Some(exceptions) = self.exceptions(id, date)
                    && matches!(exceptions.get(&date), Some(Exception::Changed(_))) {
                    exceptions.remove(&date);
                }
            }
            CalendarMessage::SetRole { name, role } => {
                if name != self.creator { self.members.insert(name, role); }
            }
            CalendarMessage::RemoveMember { name } => {
                if name != self.creator { self.members.remove(&name); }
            }
        }
    }

    /// The event an edit message may change: it exists and isn't deleted.
    fn editable(&mut self, id: EventId) -> Option<&mut Event> {
        self.events.get_mut(&id).filter(|event| !event.deleted)
    }

    /// The exceptions of a repeating event, if its rule picks `date`. Exceptions don't change
    /// which dates the rule picks, so a cancelled or moved occurrence still qualifies.
    fn exceptions(&mut self, id: EventId, date: NaiveDate) -> Option<&mut BTreeMap<NaiveDate, Exception>> {
        let event = self.editable(id)?;
        let start = event.timing.start_date();
        let recurrence = event.recurrence.as_mut()?;
        let picked = recurrence.occurs_on(date, start, recurrence.last(start));
        picked.then_some(recurrence.exceptions_mut())
    }
}

impl Contract for Calendar {
    type Init = ();
    type Message = CalendarMessage;
    type Result = ();

    fn id() -> Id { Id::hash("CoconutCalendarV4") }

    fn init(_init: (), metadata: Metadata) -> Self {
        let creator = metadata.signer;
        let members = BTreeMap::from([(creator, Role::Owner)]);
        Calendar { events: BTreeMap::new(), creator, members }
    }

    /// AIR checked the signature, so `metadata.signer` is the sender. Their role must allow
    /// every action the message needs, or it's ignored whole.
    fn apply(&mut self, message: CalendarMessage, metadata: Metadata) {
        let signer = metadata.signer;
        let Some(role) = self.role(signer) else { return };
        let actions = self.actions(&message);
        if actions.is_empty() || !actions.into_iter().all(|action| role.allows(action)) { return; }
        // The event as it was, so `last_changed_by` only moves if the message changed it.
        let id = message.event();
        let before = id.and_then(|id| self.events.get(&id).cloned());
        self.change(message, signer);
        if let (Some(id), Some(before)) = (id, before)
            && let Some(event) = self.events.get_mut(&id)
            && *event != before {
            event.last_changed_by = signer;
        }
    }
}
