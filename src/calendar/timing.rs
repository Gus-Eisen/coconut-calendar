use chk::{FormItem, State};
use chrono::offset::LocalResult;
use chrono::{
    DateTime, Datelike, Days, Months, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, TimeZone,
    Timelike, Utc,
};
use chrono_tz::Tz;
use ramp::prism::air::Id;
use serde::{Deserialize, Serialize};

use std::cmp::Ordering;

use super::Event;

/// Chosen by the creating device, so it is known before AIR confirms the event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct EventId(Id);

impl EventId {
    pub fn random() -> Self { EventId(Id::random()) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Timing {
    AllDay {
        first_day: NaiveDate,
        last_day: NaiveDate,
    },
    /// `start` and `end` are clock times in `time_zone`.
    Timed {
        start: NaiveDateTime,
        end: NaiveDateTime,
        time_zone: Tz,
    },
}

impl Timing {
    /// The device's time zone, or UTC if the device reports one that isn't recognised.
    pub fn device_zone() -> Tz {
        iana_time_zone::get_timezone().ok().and_then(|zone| zone.parse().ok()).unwrap_or(Tz::UTC)
    }

    /// Today's date in the device's time zone.
    pub fn today() -> NaiveDate {
        Utc::now().with_timezone(&Self::device_zone()).date_naive()
    }

    pub fn format_time(time: NaiveTime) -> String { time.format("%-I:%M %p").to_string() }

    /// A list row's time, without ":00" on the hour: "11 PM", "9:30 PM".
    pub fn format_short_time(time: NaiveTime) -> String {
        time.format(if time.minute() == 0 { "%-I %p" } else { "%-I:%M %p" }).to_string()
    }

    /// The regular form's timing: it ends on `date`, or the next day if `end` is earlier than
    /// `start`. `None` if `end` equals `start`.
    pub fn from_times(date: NaiveDate, start: NaiveTime, end: NaiveTime, time_zone: Tz) -> Option<Timing> {
        let end_date = match end.cmp(&start) {
            Ordering::Greater => date,
            Ordering::Less => date.succ_opt()?,
            Ordering::Equal => return None,
        };
        Some(Timing::Timed { start: date.and_time(start), end: end_date.and_time(end), time_zone })
    }

    /// Reads a form's timing steps: First Day and Last Day, Date, Start Time and End Time (the
    /// overnight rule; typed in the request form), or Change time's typed Date, Start Time, End
    /// Date and End Time. The new-event form doesn't use this: `DateScope` and `TimeList`
    /// choose its date and times (`from_start`). A step's
    /// answer isn't checked again when an earlier one changes, so this makes the steps' checks
    /// again: `None` if any fails.
    pub fn from_states(states: &[State], time_zone: Tz) -> Option<Timing> {
        let [State::Number(day), rest @ ..] = states else { unreachable!() };
        Self::from_start(Event::date(day)?, rest, time_zone)
    }

    /// Reads the timing steps after Date or First Day, starting on `day`, as `from_states` does.
    /// The Day view's Create Event already knows the date (year included), so its forms skip
    /// that step.
    pub fn from_start(day: NaiveDate, states: &[State], time_zone: Tz) -> Option<Timing> {
        let time = |input: &str, after, later_day| Event::time(input, after, later_day).ok();
        let end_date = |input: &str| {
            Event::date_from(input, day).filter(|end| (*end - day).num_days() <= 28)
        };
        let timing = match states {
            [State::Number(last_day)] => {
                Timing::AllDay { first_day: day, last_day: end_date(last_day)? }
            }
            [State::Enumerator(start), State::Enumerator(end)] => {
                let (start, end) = (TimeList::Start.time(*start), TimeList::End.time(*end));
                Timing::from_times(day, start, end, time_zone)?
            }
            [State::Text(start), State::Text(end)] => {
                let start = time(start, None, false)?;
                Timing::from_times(day, start, time(end, Some(start), false)?, time_zone)?
            }
            [State::Text(start), State::Number(end_day), State::Text(end)] => {
                let start = time(start, None, false)?;
                let end_day = end_date(end_day)?;
                let end = end_day.and_time(time(end, Some(start), end_day > day)?);
                Timing::Timed { start: day.and_time(start), end, time_zone }
            }
            _ => unreachable!(),
        };
        timing.is_valid().then_some(timing)
    }

    pub fn is_valid(&self) -> bool {
        match *self {
            Timing::AllDay { first_day, last_day } => last_day >= first_day,
            Timing::Timed { start, end, time_zone } => {
                Self::instant(start, time_zone).zip(Self::instant(end, time_zone))
                    .is_some_and(|(start, end)| end > start)
            }
        }
    }

    /// The first day, or the start's date in the event's own time zone.
    pub fn start_date(&self) -> NaiveDate {
        match *self {
            Timing::AllDay { first_day, .. } => first_day,
            Timing::Timed { start, .. } => start.date(),
        }
    }

    /// How many calendar days after the start date it ends, in its own zone (0 for one day).
    pub fn days(&self) -> u64 {
        let (first, last) = match *self {
            Timing::AllDay { first_day, last_day } => (first_day, last_day),
            Timing::Timed { start, end, .. } => (start.date(), end.date()),
        };
        (last - first).num_days().max(0) as u64
    }

    /// The same timing moved to start on `date`: the same clock times, or the same number of
    /// days. The clock times are resolved again on the new date, so 9:00 stays 9:00 across
    /// daylight saving. `None` if the moved times can't be worked out.
    pub fn moved_to(&self, date: NaiveDate) -> Option<Timing> {
        let timing = match *self {
            Timing::AllDay { first_day, last_day } => {
                let last_day = date.checked_add_signed(last_day - first_day)?;
                Timing::AllDay { first_day: date, last_day }
            }
            Timing::Timed { start, end, time_zone } => {
                let moved = date.and_time(start.time());
                let end = moved.checked_add_signed(end - start)?;
                Timing::Timed { start: moved, end, time_zone }
            }
        };
        timing.is_valid().then_some(timing)
    }

    /// The start and end as clock times in `zone`; `None` for an all-day event.
    pub fn in_zone(&self, zone: Tz) -> Option<(NaiveDateTime, NaiveDateTime)> {
        let (start, end) = self.instants()?;
        Some((start.with_timezone(&zone).naive_local(), end.with_timezone(&zone).naive_local()))
    }

    /// When it starts as a clock time in `zone`, for sorting; an all-day event at midnight on
    /// its first day.
    pub fn starts(&self, zone: Tz) -> NaiveDateTime {
        self.in_zone(zone).map_or(self.start_date().and_time(NaiveTime::MIN), |(start, _)| start)
    }

    /// Whether any part of the event falls on `date` in `zone`. All-day events ignore `zone`.
    pub fn covers(&self, date: NaiveDate, zone: Tz) -> bool {
        match self {
            Timing::AllDay { first_day, last_day } => (*first_day..=*last_day).contains(&date),
            Timing::Timed { .. } => self.instants().is_some_and(|(start, end)| {
                let midnight = |date: NaiveDate| {
                    Self::instant(date.and_time(NaiveTime::MIN), zone).unwrap()
                };
                start < midnight(date.succ_opt().unwrap()) && end > midnight(date)
            }),
        }
    }

    /// Panics on a time that can't be resolved. `is_valid` rejects those, so `apply` never
    /// stores one.
    pub fn instants(&self) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
        match self {
            Timing::AllDay { .. } => None,
            Timing::Timed { start, end, time_zone } => Some((
                Self::instant(*start, *time_zone).unwrap(),
                Self::instant(*end, *time_zone).unwrap(),
            )),
        }
    }

    /// A clock time that doesn't exist (clocks spring forward) moves forward one hour; one that
    /// happens twice (clocks fall back) uses the first. `None` past the ends of chrono's range.
    fn instant(local: NaiveDateTime, zone: Tz) -> Option<DateTime<Utc>> {
        match zone.from_local_datetime(&local) {
            LocalResult::Single(time) | LocalResult::Ambiguous(time, _) => Some(time.to_utc()),
            LocalResult::None => Self::instant(local.checked_add_signed(TimeDelta::hours(1))?, zone),
        }
    }
}

/// Which dates the new-event form can start on, captured when the form is built so its labels and
/// its decoding agree even if midnight or the time zone passes while it is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateScope {
    /// The Day view's Create Event: exactly this day, with no Date step.
    Day(NaiveDate),
    /// The Month view's Create Event: a Date list from this day (today) through the last day of
    /// the month view's 13 months.
    Window(NaiveDate),
}

impl DateScope {
    /// `day` for a Day view; otherwise a window starting today, read once here.
    pub fn new(day: Option<NaiveDate>) -> DateScope {
        day.map_or_else(|| DateScope::Window(Timing::today()), DateScope::Day)
    }

    /// The Date list, a single-choice page that opens on today; `None` for a Day view. chk can't
    /// check it, and every choice is valid.
    pub fn step(self) -> Option<FormItem> {
        let DateScope::Window(first) = self else { return None };
        let full = |date: NaiveDate| date.format("%A, %-d %B %Y").to_string();
        let end = Self::end(first);
        let rows: Vec<(String, String)> = first.iter_days().take_while(|date| *date < end)
            .enumerate().map(|(index, date)| match index {
                0 => ("Today".to_string(), full(date)),
                1 => ("Tomorrow".to_string(), full(date)),
                _ => (date.format("%a %-d %b %Y").to_string(), String::new()),
            }).collect();
        let rows = rows.iter().map(|(title, subtitle)| (title.as_str(), subtitle.as_str()));
        Some(FormItem::enumerator("Date", rows.collect()))
    }

    /// Splits a form's timing steps into the start date and the steps after it: a Day view has
    /// no Date step, a window starts with the chosen index. `None` if the index is past the list.
    pub fn read(self, steps: &[State]) -> Option<(NaiveDate, &[State])> {
        match (self, steps) {
            (DateScope::Day(day), steps) => Some((day, steps)),
            (DateScope::Window(first), [State::Enumerator(index), steps @ ..]) => {
                let date = first.checked_add_days(Days::new(*index as u64))?;
                (date < Self::end(first)).then_some((date, steps))
            }
            _ => unreachable!(),
        }
    }

    /// The day after the window's last day: the month view's 13th month ends the window.
    fn end(first: NaiveDate) -> NaiveDate {
        first.with_day(1).unwrap() + Months::new(13)
    }
}

/// The new-event form's Start Time or End Time list: every quarter hour of the day (96 choices),
/// starting at 9:00 AM for Start and 9:30 AM for End, and wrapping at midnight. The list's labels
/// and a chosen index both come from `time`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeList {
    Start,
    End,
}

impl TimeList {
    pub fn time(self, index: usize) -> NaiveTime {
        let first = match self {
            TimeList::Start => 9 * 60,
            TimeList::End => 9 * 60 + 30,
        };
        NaiveTime::MIN + TimeDelta::minutes(((first + index * 15) % (24 * 60)) as i64)
    }

    /// A single-choice page that opens on the first choice. chk can't check it, so the choices
    /// are checked together when the form is reviewed and saved (`Timing::from_start`).
    pub fn step(self) -> FormItem {
        let labels: Vec<String> = (0..96).map(|index| Timing::format_time(self.time(index))).collect();
        let title = match self {
            TimeList::Start => "Start Time",
            TimeList::End => "End Time",
        };
        FormItem::enumerator(title, labels.iter().map(|label| (label.as_str(), "")).collect())
    }
}
