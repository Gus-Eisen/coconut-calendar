use chk::{Activity, Context, Display, Get, Item, Outcome, Value};
use chk::air::Instance;
use chrono::{Days, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta};
use chrono_tz::Tz;

use std::cell::RefCell;
use std::rc::Rc;

use crate::{DateScope, Event, EventMessage, EventRecord, Override, Recurrence, Repeat};
use crate::Timing;

use super::EventScreen;
use super::detail::Scope;

/// Change time: a Timed / All-day picker, then that kind's steps and a Current / New review.
/// Timed steps use the event's own time zone, so an event set in Tokyo stays in Tokyo time.
pub struct ChangeTime;
impl ChangeTime {
    /// For the whole series, the times are the first occurrence's, and its start can't move
    /// past the repeat's Until. One occurrence starts from its own times and can move to any
    /// date the form allows, even past Until. This and following events starts from the
    /// series' times on that date, also up to Until. Picking a kind replaces the picker with
    /// its steps, so Back from them returns to the detail page.
    pub fn picker(record: Instance<EventRecord>, series: &Event, scope: Scope) -> Activity {
        let until = series.recurrence().and_then(Recurrence::until);
        let (current, latest) = match scope {
            Scope::Series => (*series.timing(), until),
            Scope::Occurrence(date) => (series.occurrence(date).unwrap_or(*series.timing()), None),
            Scope::Following(date) => {
                (series.series_timing(date).unwrap_or(*series.timing()), until)
            }
        };
        let now = format!("Now: {}", EventScreen::when(&current, Timing::device_zone()));
        let kinds = vec![("Timed", now.as_str()), ("All-day", "Whole days, no times")];
        let (series, gets) = (series.clone(), vec![Get::choice("Timing", kinds)]);
        Activity::collect("Change Time", gets, None, move |_ctx: &Context, values: &[Value]| {
            let edit = Edit { record: record.clone(), series: series.clone(), scope, current };
            // Timed steps use the event's own zone; an all-day event has none, so it becomes
            // timed in the device's. The review names the zone.
            let zone = match current {
                Timing::Timed { time_zone, .. } => time_zone,
                Timing::AllDay { .. } => Timing::device_zone(),
            };
            Ok(Outcome::Open(Self::flow(edit, zone, values[0].choice() == 0, latest)))
        })
    }

    /// Propose new time, for anyone who may propose (`Action::ProposeTime`): choice lists for
    /// the event's kind, with no Timed / All-day picker (`ProposalForm`), then a Current /
    /// Proposed review and a confirmation. Timed choices use the event's own zone. For the
    /// whole series the start can't move past the repeat's Until. A choice that fails its
    /// checks, or the current time, stays on the last step with the reason. Continue sends
    /// `ProposeTime`; the event changes only once everyone with a say agrees.
    pub fn proposal(record: Instance<EventRecord>, series: &Event, scope: Scope) -> Activity {
        let (current, latest, occurrence) = match scope {
            // Propose new time never offers This and following events.
            Scope::Series | Scope::Following(_) => {
                (*series.timing(), series.recurrence().and_then(Recurrence::until), None)
            }
            Scope::Occurrence(date) => {
                (series.occurrence(date).unwrap_or(*series.timing()), None, Some(date))
            }
        };
        let zone = match current {
            Timing::Timed { time_zone, .. } => time_zone,
            Timing::AllDay { .. } => Timing::device_zone(),
        };
        ProposalForm { record, occurrence, current, zone }.activity(latest)
    }

    /// Steps that fail their checks stay on the last step with the reason. Continue sends
    /// `set_timing` (whole series) or `change_occurrence` (one occurrence), or splits the
    /// series (`EventRecord::split_series`) for this and following events, unless nothing
    /// changed, then goes back to the detail page. A whole-series or following review warns
    /// about single changes the new time drops.
    fn flow(edit: Edit, zone: Tz, timed: bool, latest: Option<NaiveDate>) -> Activity {
        let times = Rc::new(RefCell::new(FormTimes { latest, ..FormTimes::default() }));
        let steps = Self::steps(timed, times, zone);
        Activity::collect("Change Time", steps, None, move |_ctx: &Context, values: &[Value]| {
            let Edit { record, series, scope, current } = edit.clone();
            let timing = Timing::from_values(values, zone)
                .ok_or_else(|| "Go back and check the dates and times.".to_string())?;
            let dropped = match scope {
                Scope::Series => series.dropped_by_timing(&timing),
                Scope::Occurrence(_) => 0,
                Scope::Following(date) => {
                    series.split(date).map_or(0, |(_, rest)| rest.dropped_by_timing(&timing))
                }
            };
            let displays = [Self::table("Current", &current), Self::table("New", &timing)]
                .into_iter().chain(ChangeRepeat::warning(dropped)).collect();
            let change = move |ctx: &Context| {
                let mut record = record.clone();
                match scope {
                    _ if timing == current => {}
                    Scope::Series => { record.send(EventMessage::SetTiming { timing }); }
                    Scope::Occurrence(date) => {
                        EventScreen::change(&mut record, date, |changes, series| {
                            changes.set_timing(timing, series.series_timing(date))
                        })
                    }
                    Scope::Following(date) => {
                        // `current` is the series' time on `date`.
                        let mut changes = Override::default();
                        changes.set_timing(timing, Some(current));
                        let tail = EventRecord::split_series(&ctx.air(), &mut record, date, Some(changes));
                        return Ok(EventScreen::split_outcome(ctx, tail));
                    }
                }
                Ok(Outcome::Back(1))
            };
            Ok(Outcome::Next(EventScreen::review("Change Time Review", displays, change)))
        })
    }

    /// How a timing reads in a review. Timed rows name the zone their times are in; all-day
    /// dates are the same everywhere.
    pub fn rows(timing: &Timing) -> Vec<(&'static str, String)> {
        match *timing {
            Timing::AllDay { first_day, last_day } => vec![
                ("First day", first_day.format("%-d %b %Y").to_string()),
                ("Last day", last_day.format("%-d %b %Y").to_string()),
            ],
            Timing::Timed { time_zone, .. } => {
                // Stored timings and `Timing::from_values`' are valid, so `in_zone` can't panic.
                let (start, end) = timing.in_zone(time_zone).unwrap();
                let date_time = |value: chrono::NaiveDateTime| {
                    format!("{}, {}", value.format("%-d %b %Y"), Timing::format_time(value.time()))
                };
                vec![
                    ("Start", date_time(start)),
                    ("End", date_time(end)),
                    ("Time zone", time_zone.name().to_string()),
                ]
            }
        }
    }

    /// The timing steps for one kind: Date, Start Time, End Date and End Time in `zone` when
    /// `timed`, else First Day and Last Day.
    fn steps(timed: bool, times: Rc<RefCell<FormTimes>>, zone: Tz) -> Vec<Get> {
        match timed {
            true => vec![
                FormTimes::date_step("Date (DD-MM)", times.clone()),
                FormTimes::start_step("Start Time", times.clone()),
                FormTimes::end_date_step("End Date (DD-MM)", times.clone()),
                FormTimes::end_time_step(times, zone),
            ],
            false => vec![
                FormTimes::date_step("First Day (DD-MM)", times.clone()),
                FormTimes::end_date_step("Last Day (DD-MM)", times),
            ],
        }
    }

    fn table(label: &str, timing: &Timing) -> Display {
        EventScreen::table(label, Self::rows(timing), vec![])
    }
}

/// Change repeat: Repeats (with "Doesn't repeat" last) and How Many Times?, then a Current / New
/// review. A new rule always repeats every time with no until date, so it replaces an interval
/// above 1 or an old until date.
pub struct ChangeRepeat;
impl ChangeRepeat {
    pub fn activity(record: Instance<EventRecord>, event: &Event) -> Activity {
        // Compared without exceptions, as the form's rule never has any.
        let current = event.recurrence().map(Recurrence::rule);
        let (start, series) = (event.timing().start_date(), event.clone());
        let steps = FormTimes::repeat_steps();
        Activity::collect("Change Repeat", steps, None, move |_ctx: &Context, values: &[Value]| {
            let new = Recurrence::from_values(values, start);
            let dropped = match new == current {
                true => 0,
                false => series.dropped(series.timing(), new.as_ref()),
            };
            let displays = [
                Self::table("Current", current.as_ref(), start), Self::table("New", new.as_ref(), start),
            ].into_iter().chain(Self::warning(dropped)).collect();
            let (record, current) = (record.clone(), current.clone());
            let change = move |_ctx: &Context| {
                if new != current {
                    record.clone().send(EventMessage::SetRecurrence { recurrence: new.clone() });
                }
                Ok(Outcome::Back(1))
            };
            Ok(Outcome::Next(EventScreen::review("Change Repeat Review", displays, change)))
        })
    }

    /// The line a whole-series review shows when the change drops single changes; Change time
    /// uses it too.
    fn warning(dropped: usize) -> Option<Display> {
        let plural = if dropped == 1 { "" } else { "s" };
        (dropped > 0).then(|| Display::text(format!("{dropped} single change{plural} will be removed.")))
    }

    /// A review's repeat table: "Doesn't repeat" when there's no rule.
    fn table(label: &str, recurrence: Option<&Recurrence>, start: NaiveDate) -> Display {
        let rows = match recurrence {
            Some(recurrence) => Self::rows(recurrence, start),
            None => vec![("Repeats", "Doesn't repeat".into())],
        };
        EventScreen::table(label, rows, vec![])
    }

    /// Repeats, On, First (only when it isn't the start date) and Ends, as the reviews and
    /// the detail page show them. Short rows, so long table values aren't cut.
    pub fn rows(recurrence: &Recurrence, start: NaiveDate) -> Vec<(&'static str, String)> {
        let (often, days) = recurrence.describe(start);
        let first = match recurrence.first(start) {
            Some(first) if first == start => None,
            Some(first) => Some(first.format("%a %-d %b %Y").to_string()),
            None => Some("No date matches".to_string()),
        };
        [
            Some(("Repeats", often)), days.map(|days| ("On", days)),
            first.map(|first| ("First", first)), Some(("Ends", recurrence.ends())),
        ].into_iter().flatten().collect()
    }
}

/// The form's answers so far. chk only shows each validator its own step, so later steps read
/// the earlier answers from here. Change time and the meeting request share these steps.
#[derive(Default)]
pub struct FormTimes {
    date: Option<NaiveDate>,
    start: Option<NaiveTime>,
    end_date: Option<NaiveDate>,
    /// The latest Date allowed: a repeating event's Until, in Change time.
    latest: Option<NaiveDate>,
}

impl FormTimes {
    /// Date or First Day, typed as DD-MM: on or after today, and not after `latest`.
    pub fn date_step(label: &str, times: Rc<RefCell<FormTimes>>) -> Get {
        Self::step(label, move |input: &str| {
            let mut times = times.borrow_mut();
            let date = Event::date(input);
            times.date = date;
            match date {
                None => Err("Not a valid date. Type it as DD-MM."),
                Some(date) if times.latest.is_some_and(|latest| date > latest) => {
                    Err("Must be on or before the repeat ends.")
                }
                Some(_) => Ok(()),
            }
        })
    }

    /// Repeats and How Many Times?. The count is typed and may be left blank, or 0, for no end.
    pub fn repeat_steps() -> Vec<Get> {
        let options = Repeat::options().into_iter().map(Repeat::label).collect();
        let count = |value: &Value| match value {
            Value::Text(input) if input.trim().parse::<u16>().is_ok_and(|count| count <= 999) => {
                Ok(())
            }
            _ => Err("Must be 1 to 999, or blank for no end.".to_string()),
        };
        vec![
            Get::choice("Repeats", options),
            Get::string("Number of times (blank for no end)", false, vec![], Some(Rc::new(count))),
        ]
    }

    pub fn start_step(label: &str, times: Rc<RefCell<FormTimes>>) -> Get {
        Self::step(label, move |input: &str| {
            let start = Event::time(input, None, false);
            times.borrow_mut().start = start.ok();
            start.map(|_| ())
        })
    }

    /// End Date or Last Day: the first such date on or after the start, at most 28 days later.
    /// The limit is a form rule only; `Timing::is_valid` and `apply` accept longer events.
    pub fn end_date_step(label: &str, times: Rc<RefCell<FormTimes>>) -> Get {
        Self::step(label, move |input: &str| {
            let mut times = times.borrow_mut();
            let end = times.date.and_then(|start| Event::date_from(input, start));
            let checked = match times.date.zip(end) {
                None => Err("Not a valid date. Type it as DD-MM."),
                Some((start, end)) if (end - start).num_days() > 28 => {
                    Err("Must be on or after the start.")
                }
                Some((_, end)) => Ok(end),
            };
            times.end_date = checked.ok();
            checked.map(|_| ())
        })
    }

    /// End Time: after the start in `zone`. With an End Date step it ends on that date;
    /// without one (the meeting request) an earlier end means the next day. An hour of 1 to
    /// 12 with no AM/PM and no leading zero is AM or PM, whichever comes first after the
    /// start; on an End Date after the start date it's an error asking for AM or PM.
    pub fn end_time_step(times: Rc<RefCell<FormTimes>>, zone: Tz) -> Get {
        Self::step("End Time", move |input: &str| {
            let times = times.borrow();
            let later_day = times.date.zip(times.end_date).is_some_and(|(date, end)| end > date);
            Event::time(input, times.start, later_day).and_then(|end| {
                let timing = match (times.date, times.start, times.end_date) {
                    (Some(date), Some(start), Some(end_date)) => Some(Timing::Timed {
                        start: date.and_time(start), end: end_date.and_time(end), time_zone: zone,
                    }),
                    (Some(date), Some(start), None) => Timing::from_times(date, start, end, zone),
                    _ => return Ok(()),
                };
                match timing {
                    None => Err("Must be different from the start."),
                    Some(timing) if timing.is_valid() => Ok(()),
                    Some(_) => Err("Must be after the start."),
                }
            })
        })
    }

    /// A required typed step. chk skips the check while it's blank, which keeps Continue off
    /// without an error; otherwise `check`'s error shows inline.
    fn step(label: &str, check: impl Fn(&str) -> Result<(), &'static str> + 'static) -> Get {
        let validate = move |value: &Value| match value {
            Value::Text(input) => check(input).map_err(str::to_string),
            _ => Ok(()),
        };
        Get::string(label, true, vec![], Some(Rc::new(validate)))
    }
}

/// What a Change time flow edits, and the timing it starts from.
#[derive(Clone)]
struct Edit {
    record: Instance<EventRecord>,
    series: Event,
    scope: Scope,
    current: Timing,
}

/// Propose new time's choice lists for `current`'s kind in `zone`. Each page's list is captured
/// when it is built and decodes its own answer, and the next page is built from the answers so
/// far: Start Date, End Date, Start Time, then End Time (timed), or First Day, then Last Day
/// (all-day). Every list stays chronological and is built once per page, so Back never reuses a
/// stale index. Each page's initial choice is the current time where it is allowed, revealed
/// by the renderer on first display. Times are the 96 quarter hours from midnight to 11:45 PM
/// plus the current exact time when it isn't one, sorted.
#[derive(Clone)]
struct ProposalForm {
    record: Instance<EventRecord>,
    occurrence: Option<NaiveDate>,
    current: Timing,
    zone: Tz,
}

impl ProposalForm {
    /// First Day, or Start Date: today (read once) through the month view's 13 months,
    /// and no later than `latest`, the repeat's Until. With no date to offer, a page says so.
    fn activity(&self, latest: Option<NaiveDate>) -> Activity {
        let today = Timing::today();
        let window = DateScope::end(today);
        let dates: Vec<NaiveDate> = today.iter_days()
            .take_while(|date| *date < window && !latest.is_some_and(|latest| *date > latest))
            .collect();
        if dates.is_empty() {
            let text = Display::text("The repeat has ended, so there's no date to propose.");
            return Activity::view(None, None, None, move |_ctx: &Context| {
                ("Propose Time".to_string(), None, vec![text.clone()])
            });
        }
        let first = Self::initial(&dates, &self.current.start_date());
        let timed = matches!(self.current, Timing::Timed { .. });
        let label = if timed { "Start Date" } else { "First Day" };
        let items = vec![Self::date_step(label, &dates, first)];
        let form = self.clone();
        Activity::form(vec![("Propose Time".into(), items)], "Continue", move |_, values| {
            let day = Self::pick(&dates, &values[0])?;
            Ok(Outcome::Next(if timed { form.end_date(day) } else { form.last_day(day) }))
        })
    }

    /// Last Day of an all-day proposal: `first` through 28 days later, opening on the current
    /// length in days. Not capped by the start window or the repeat's Until.
    fn last_day(&self, first: NaiveDate) -> Activity {
        let (dates, initial) = self.last_dates(first);
        let (form, items) = (self.clone(), vec![Self::date_step("Last Day", &dates, initial)]);
        Activity::form(vec![("Propose Time".into(), items)], "Continue", move |_, values| {
            let last_day = Self::pick(&dates, &values[0])?;
            form.finish(Timing::AllDay { first_day: first, last_day })
        })
    }

    /// End Date of a timed proposal: the start day through 28 days later.
    fn end_date(&self, start_day: NaiveDate) -> Activity {
        let (dates, initial) = self.last_dates(start_day);
        let (form, items) = (self.clone(), vec![Self::date_step("End Date", &dates, initial)]);
        Activity::form(vec![("Propose Time".into(), items)], "Continue", move |_, values| {
            let end_day = Self::pick(&dates, &values[0])?;
            Ok(Outcome::Next(form.start_time(start_day, end_day)?))
        })
    }

    /// Start Time on `start_day`: the times with at least one valid end on `end_day`, in order.
    /// It starts on the current start time if that's offered, else the nearest offered time.
    fn start_time(&self, start_day: NaiveDate, end_day: NaiveDate) -> Result<Activity, String> {
        let Timing::Timed { start: original, .. } = self.current else { unreachable!() };
        let ends = Self::times(self.current_end());
        let mut starts = Self::times(Some(original.time()));
        starts.retain(|time| {
            ends.iter().any(|end| {
                let (start, end) = (start_day.and_time(*time), end_day.and_time(*end));
                Timing::Timed { start, end, time_zone: self.zone }.is_valid()
            })
        });
        let nearest = starts.iter().min_by_key(|time| (**time - original.time()).num_seconds().abs());
        let default = nearest.ok_or("No valid start time on these dates. Choose other dates.")?;
        let initial = Self::initial(&starts, default);
        let (form, items) = (self.clone(), vec![Self::time_step("Start Time", &starts, initial)]);
        Ok(Activity::form(vec![("Propose Time".into(), items)], "Continue", move |_, values| {
            let time = Self::pick(&starts, &values[0])?;
            Ok(Outcome::Next(form.end_time(start_day.and_time(time), end_day)?))
        }))
    }

    /// End Time on `end_day`: only times that make a valid timing with `start`, in order. It
    /// starts on the current end time if that's offered, else 30 minutes after the start, or the
    /// nearest time to that.
    fn end_time(&self, start: NaiveDateTime, end_day: NaiveDate) -> Result<Activity, String> {
        let times = self.end_times(start, end_day);
        let soon = start.time() + TimeDelta::minutes(30);
        let default = self.current_end().filter(|end| times.contains(end)).or_else(|| {
            times.iter().copied().min_by_key(|time| (*time - soon).num_seconds().rem_euclid(86_400))
        });
        let default = default.ok_or("No valid end time on this date. Choose another date.")?;
        let (form, zone) = (self.clone(), self.zone);
        let items = vec![Self::time_step("End Time", &times, Self::initial(&times, &default))];
        Ok(Activity::form(vec![("Propose Time".into(), items)], "Continue", move |_, values| {
            let end = end_day.and_time(Self::pick(&times, &values[0])?);
            form.finish(Timing::Timed { start, end, time_zone: zone })
        }))
    }

    /// The Current / Proposed review of a timing built from the answers, checked again here.
    fn finish(&self, timing: Timing) -> Result<Outcome, String> {
        if !timing.is_valid() { return Err("Go back and check the dates and times.".into()); }
        if timing == self.current { return Err("That's the current time. Pick a new one.".into()); }
        let tables = vec![
            ChangeTime::table("Current", &self.current), ChangeTime::table("Proposed", &timing),
        ];
        let (record, occurrence) = (self.record.clone(), self.occurrence);
        let propose = move |_ctx: &Context| {
            record.clone().send(EventMessage::ProposeTime { occurrence, timing });
            Ok(EventScreen::done("Time Proposed", "New time proposed"))
        };
        Ok(Outcome::Next(EventScreen::review("Propose Time Review", tables, propose)))
    }

    /// The days from `first` through 28 days later. Unlike a start, an end isn't capped by
    /// the window or the repeat's Until. The current length in days (at most 28) is selected.
    fn last_dates(&self, first: NaiveDate) -> (Vec<NaiveDate>, usize) {
        let dates: Vec<NaiveDate> = (0..=28)
            .filter_map(|days| first.checked_add_days(Days::new(days))).collect();
        let current = first.checked_add_days(Days::new(self.current.days().min(28)));
        let initial = current.map_or(0, |current| Self::initial(&dates, &current));
        (dates, initial)
    }

    /// The end times on `date` that make a valid timing (`Timing::is_valid`, so the zone's
    /// daylight saving applies) with `start`. The current exact end time is one of them if it
    /// isn't a quarter hour.
    fn end_times(&self, start: NaiveDateTime, date: NaiveDate) -> Vec<NaiveTime> {
        let exact = self.current_end();
        let mut times = Self::times(exact);
        times.retain(|time| {
            Timing::Timed { start, end: date.and_time(*time), time_zone: self.zone }.is_valid()
        });
        times
    }

    fn current_end(&self) -> Option<NaiveTime> {
        match self.current {
            Timing::Timed { end, .. } => Some(end.time()),
            Timing::AllDay { .. } => None,
        }
    }

    /// Every quarter hour from midnight to 11:45 PM, plus `exact` in its place if it isn't one.
    fn times(exact: Option<NaiveTime>) -> Vec<NaiveTime> {
        let mut times: Vec<NaiveTime> = (0..96)
            .map(|index| NaiveTime::MIN + TimeDelta::minutes(index * 15)).collect();
        let extra = exact.filter(|exact| !times.contains(exact));
        times.extend(extra);
        times.sort();
        times
    }

    /// The index of `default` in `items`, or the first if it isn't there.
    fn initial<T: PartialEq>(items: &[T], default: &T) -> usize {
        items.iter().position(|item| item == default).unwrap_or(0)
    }

    /// The chosen item, if the choice is in the captured list.
    fn pick<T: Copy>(items: &[T], value: &Value) -> Result<T, String> {
        let stale = || "Go back and check the dates and times.".to_string();
        let Value::Choice(index) = value else { return Err(stale()) };
        items.get(*index).copied().ok_or_else(stale)
    }

    /// A single-choice page of full dates. The renderer doesn't show a choice step's label, so
    /// the first row and the initial row (which the page scrolls to) name the step.
    fn date_step(label: &str, dates: &[NaiveDate], initial: usize) -> Item {
        Self::step(label, dates.iter().map(|date| date.format("%a %-d %b %Y").to_string()), initial)
    }

    fn time_step(label: &str, times: &[NaiveTime], initial: usize) -> Item {
        Self::step(label, times.iter().map(|time| Timing::format_time(*time)), initial)
    }

    fn step(label: &str, texts: impl Iterator<Item = String>, initial: usize) -> Item {
        let options = texts.enumerate()
            .map(|(index, text)| (text, if index == 0 || index == initial { label } else { "" }.into()))
            .collect();
        Item::Edit(Get::Choice { label: label.into(), options }, Value::Choice(initial))
    }
}
