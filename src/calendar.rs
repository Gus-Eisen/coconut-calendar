use chk::State;
use chrono::{DateTime, Datelike, Days, NaiveDate, NaiveTime, TimeDelta, Timelike, Utc};
use chrono_tz::Tz;
use ramp::prism::air::Name;
use serde::{Deserialize, Serialize};

use std::collections::{BTreeMap, BTreeSet};

mod timing;
pub use timing::*;
mod recurrence;
pub use recurrence::*;
mod exception;
pub use exception::*;
mod role;
pub use role::*;
mod record;
pub use record::*;
mod settings;
pub use settings::*;
mod busy;
pub use busy::*;
mod request;
pub use request::*;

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

/// One entry in an event's role list. The Owner is an entry too, and this list is the only
/// thing `EventRecord::apply` checks permissions against.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Attendee {
    name: Name,
    role: Role,
    response: Response,
    /// Added from the Owner's People-tab defaults (their calendar is shared with them), not
    /// invited to this one event.
    calendar: bool,
}

impl Attendee {
    /// Someone invited to this one event with `role`, who hasn't answered yet.
    pub fn invited(name: Name, role: Role) -> Attendee {
        Attendee { name, role, response: Response::Pending, calendar: false }
    }

    pub fn name(&self) -> Name { self.name }
    pub fn role(&self) -> Role { self.role }
    pub fn response(&self) -> Response { self.response }
    pub fn calendar(&self) -> bool { self.calendar }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Response {
    Pending,
    Accepted,
    Declined,
    Tentative,
}

impl Response {
    pub fn label(self) -> &'static str {
        match self {
            Response::Pending => "Pending",
            Response::Accepted => "Accepted",
            Response::Declined => "Declined",
            Response::Tentative => "Tentative",
        }
    }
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
    /// forms, the two repeat steps after them; all end with Location, Info and Link. Timed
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
            [timing @ .., State::Enumerator(_), _] => steps.split_at(timing.len()),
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
            recurrence: (!repeat.is_empty()).then(|| Recurrence::from_states(repeat, start))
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

    /// `name`'s role on this event: their entry in the role list, the most powerful one if
    /// the list repeats them. `None` if they're not on it.
    pub fn role(&self, name: Name) -> Option<Role> {
        self.attendees.iter().filter(|attendee| attendee.name == name)
            .map(|attendee| attendee.role).max()
    }

    /// Whether `name`'s role allows every one of `actions`, as `EventRecord::apply` checks.
    pub fn allows(&self, name: Name, actions: &[Action]) -> bool {
        self.role(name).is_some_and(|role| actions.iter().all(|action| role.allows(*action)))
    }

    /// Whose shared calendar `name` holds this event through: the first Owner's, when every
    /// entry for `name` came from that Owner's defaults and none is an Owner. `None` for events
    /// they own, events they were invited to, and events they're not on: those are in their
    /// own calendar.
    pub fn layer(&self, name: Name) -> Option<Name> {
        let mut entries =
            self.attendees.iter().filter(|attendee| attendee.name == name).peekable();
        entries.peek()?;
        if !entries.all(|attendee| attendee.calendar && attendee.role != Role::Owner) {
            return None;
        }
        self.owner()
    }

    /// The first entry with the Owner role, normally the creator.
    pub fn owner(&self) -> Option<Name> {
        self.attendees.iter().find(|attendee| attendee.role == Role::Owner)
            .map(|attendee| attendee.name)
    }

    /// `name`'s answer, if they're invited to this one event: on the role list, but not as an
    /// Owner and not through a shared calendar. `Respond` sets every entry, so the first is it.
    pub fn invitation(&self, name: Name) -> Option<Response> {
        let mut entries =
            self.attendees.iter().filter(|attendee| attendee.name == name).peekable();
        let response = entries.peek()?.response;
        entries.all(|attendee| attendee.role != Role::Owner && !attendee.calendar)
            .then_some(response)
    }

    /// Everyone with the Owner role.
    pub fn owners(&self) -> BTreeSet<Name> {
        self.attendees.iter().filter(|attendee| attendee.role == Role::Owner)
            .map(|attendee| attendee.name).collect()
    }

    /// Whether `attendee`'s entry may be on this event. Whoever holds an instance can read all
    /// of it, so an entry that mustn't see the event in full can't hold it. Availability sees
    /// only busy times, through `Busy`. A private event is hidden only from people who get the
    /// Owner's calendar (`calendar: true`), so an Owner, or someone invited to it one by one,
    /// may hold it.
    pub fn may_hold(&self, attendee: &Attendee) -> bool {
        match attendee.role.visibility() {
            Visibility::Private => true,
            Visibility::Details => !self.private || !attendee.calendar,
            Visibility::FreeBusy | Visibility::None => false,
        }
    }

    /// Whether the event may be private: only while everyone who gets it through the Owner's
    /// calendar (`calendar: true`) is an Owner.
    pub fn may_be_private(&self) -> bool {
        self.attendees.iter().all(|attendee| {
            !attendee.calendar || attendee.role.visibility() == Visibility::Private
        })
    }

    /// Whether every occurrence has ended at `now`. A repeating event with no end never is. An
    /// all-day event ends with its last day in the device's time zone.
    pub fn is_over(&self, now: DateTime<Utc>) -> bool {
        let ended = |timing: &Timing| Self::ended(timing, now);
        let start = self.timing.start_date();
        let Some(recurrence) = &self.recurrence else { return ended(&self.timing) };
        let Some(last) = recurrence.last(start) else { return false };
        // A moved occurrence can end after the last one, so each is checked too.
        let mut moved = recurrence.exceptions().values().filter_map(|exception| match exception {
            Exception::Changed(changes) => changes.timing(),
            Exception::Cancelled | Exception::Detached { .. } => None,
        });
        self.timing.moved_to(last).is_some_and(|timing| ended(&timing)) && moved.all(ended)
    }

    /// The occurrence that starts first among those not ended at `now`, with its original
    /// date, or `None` if none is left.
    pub fn upcoming(&self, now: DateTime<Utc>) -> Option<(NaiveDate, Timing)> {
        let zone = Timing::device_zone();
        let unended = |date: &NaiveDate| {
            self.occurrence(*date).is_some_and(|timing| !Self::ended(&timing, now))
        };
        let start = self.timing.start_date();
        let Some(recurrence) = &self.recurrence else {
            return Some((start, self.timing)).filter(|(date, _)| unended(date));
        };
        let last = recurrence.last(start);
        // An occurrence at its series time that starts before `from` has ended: it lasts `days`
        // days, and zones differ by up to 26 hours. Dates only grow and exceptions are few, so
        // the search stops at the first future occurrence the rule picks.
        let from = now.with_timezone(&zone).date_naive()
            .checked_sub_days(Days::new(self.timing.days() + 2))?.max(start);
        let first = recurrence.next(from.pred_opt()?, start);
        let series = std::iter::successors(first, |date| recurrence.next(*date, start))
            .take_while(|date| last.is_none_or(|last| *date <= last))
            .find(unended);
        // Moved occurrences can be anywhere, so each is checked on its own.
        let moved = recurrence.exceptions().iter()
            .filter(|(_, exception)| {
                matches!(exception, Exception::Changed(changes) if changes.timing().is_some())
            })
            .map(|(date, _)| *date)
            .filter(unended);
        series.into_iter().chain(moved)
            .filter_map(|date| Some((date, self.occurrence(date)?)))
            .min_by_key(|(_, timing)| timing.starts(zone))
    }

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

    /// The occurrence's own changes, if it was changed (not cancelled or detached).
    pub fn changes(&self, date: NaiveDate) -> Option<&Override> {
        match self.exception(date)? {
            Exception::Changed(changes) => Some(changes),
            Exception::Cancelled | Exception::Detached { .. } => None,
        }
    }

    /// The occurrence's effective timing: its own if it was moved, else the series' moved to
    /// `date`. `None` if there's no such occurrence or it was cancelled or detached.
    pub fn occurrence(&self, date: NaiveDate) -> Option<Timing> {
        let series = self.series_timing(date)?;
        match self.exception(date) {
            Some(Exception::Cancelled | Exception::Detached { .. }) => None,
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

    /// Whether `timing` has ended at `now`. An all-day one ends with its last day in the
    /// device's time zone.
    fn ended(timing: &Timing, now: DateTime<Utc>) -> bool {
        match *timing {
            Timing::AllDay { last_day, .. } => {
                last_day < now.with_timezone(&Timing::device_zone()).date_naive()
            }
            Timing::Timed { .. } => timing.instants().is_some_and(|(_, end)| end < now),
        }
    }

    /// The repeat rule once the series' timing becomes `timing` (see `Recurrence::moved`).
    fn retimed(&self, timing: &Timing) -> Option<Recurrence> {
        let (from, to) = (self.timing.start_date(), timing.start_date());
        self.recurrence.as_ref().map(|recurrence| recurrence.moved(from, to))
    }

    /// The exceptions of a repeating event, if its rule picks `date`. Exceptions don't change
    /// which dates the rule picks, so a cancelled or moved occurrence still qualifies.
    fn exceptions_on(&mut self, date: NaiveDate) -> Option<&mut BTreeMap<NaiveDate, Exception>> {
        let start = self.timing.start_date();
        let recurrence = self.recurrence.as_mut()?;
        let picked = recurrence.occurs_on(date, start, recurrence.last(start));
        picked.then_some(recurrence.exceptions_mut())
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
        // Original dates whose occurrence isn't at its series time: cancelled, detached, or moved.
        let away = |day: &NaiveDate| match recurrence.exceptions().get(day) {
            Some(Exception::Cancelled | Exception::Detached { .. }) => true,
            Some(Exception::Changed(changes)) => changes.timing().is_some(),
            None => false,
        };
        // Moved occurrences can be anywhere, so each is checked on its own. Exceptions are few.
        let moved = recurrence.exceptions().iter()
            .filter_map(|(day, exception)| match exception {
                Exception::Changed(changes) => changes.timing().map(|timing| (*day, *timing)),
                Exception::Cancelled | Exception::Detached { .. } => None,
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
