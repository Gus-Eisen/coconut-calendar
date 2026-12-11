use chk::{
    Context, Display, Flow, Form, FormComplete, FormItem, FormSubmit, FormValidState, Icons,
    NumberVariant, Review, State, Success, TableItem, Theme,
};
use chrono::{NaiveDate, NaiveTime};
use chrono_tz::Tz;
use ramp::prism::air::Instance;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::{Event, EventMessage, EventRecord, Override, Recurrence, Repeat, Timing};

use super::{DayScreen, EventScreen};
use super::detail::Scope;

/// Change time: a Timed / All-day picker, then that kind's steps and a Current / New review.
/// Timed steps use the event's own time zone, so an event set in Tokyo stays in Tokyo time.
pub struct ChangeTime;
impl ChangeTime {
    /// For the whole series, the times are the first occurrence's, and its start can't move
    /// past the repeat's Until. One occurrence starts from its own times and can move to any
    /// date the form allows, even past Until. This and following events starts from the
    /// series' times on that date, also up to Until.
    pub fn picker(theme: &Theme, record: Instance<EventRecord>, series: &Event, scope: Scope) -> Form {
        let until = series.recurrence().and_then(Recurrence::until);
        let (current, latest) = match scope {
            Scope::Series => (*series.timing(), until),
            Scope::Occurrence(date) => (series.occurrence(date).unwrap_or(*series.timing()), None),
            Scope::Following(date) => {
                (series.series_timing(date).unwrap_or(*series.timing()), until)
            }
        };
        let series_now = series.clone();
        let submit = Box::new(move |_ctx: &mut Context, states: &Vec<State>| {
            let [State::Enumerator(index)] = states.as_slice() else { unreachable!() };
            let (index, record, series) = (*index, record.clone(), series_now.clone());
            FormComplete::Return(Box::new(move |ctx: &mut Context, theme: &Theme| {
                let times = FormTimes { latest, ..FormTimes::default() };
                let times = Rc::new(RefCell::new(times));
                let edit = Edit { record: record.clone(), series: series.clone(), scope, current };
                // Timed steps use the event's own zone; an all-day event has none, so it becomes
                // timed in the device's. The step titles don't name the zone (chk cuts long
                // titles short); the review does.
                let zone = match current {
                    Timing::Timed { time_zone, .. } => time_zone,
                    Timing::AllDay { .. } => Timing::device_zone(),
                };
                let steps = Self::steps(index == 0, times, zone);
                let form = Self::flow(theme, edit, zone, steps, ctx.window.area().size.0);
                Flow::from_form(form).build(ctx, theme)(ctx, theme)
            }))
        }) as Box<dyn FormSubmit>;

        let now = format!("Now: {}", EventScreen::when(&current, Timing::device_zone()));
        let kinds = vec![("Timed", now.as_str()), ("All-day", "Whole days, no times")];
        Form::flow(theme, vec![FormItem::enumerator("Timing", kinds)], None, None, submit)
    }

    /// Propose new time, for anyone who may propose (`Action::ProposeTime`): the same steps as
    /// Change time for the event's kind, with no Timed / All-day picker, then a Current /
    /// Proposed review and Success. Timed steps use the event's own zone. For the whole series
    /// the start can't move past the repeat's Until. Submit sends `ProposeTime` unless the
    /// steps fail their checks or the time is unchanged; the event changes only once everyone
    /// with a say agrees.
    pub fn proposal(theme: &Theme, mut record: Instance<EventRecord>, series: &Event, scope: Scope, width: f32) -> Form {
        let (current, latest, occurrence) = match scope {
            // Propose new time never offers This and following events.
            Scope::Series | Scope::Following(_) => {
                (*series.timing(), series.recurrence().and_then(Recurrence::until), None)
            }
            Scope::Occurrence(date) => {
                (series.occurrence(date).unwrap_or(*series.timing()), None, Some(date))
            }
        };
        let times = Rc::new(RefCell::new(FormTimes { latest, ..FormTimes::default() }));
        let (timed, zone) = match current {
            Timing::Timed { time_zone, .. } => (true, time_zone),
            Timing::AllDay { .. } => (false, Timing::device_zone()),
        };
        let review_theme = theme.clone();
        let review = move |states: &Vec<State>| {
            let proposed = match Timing::from_states(states, zone) {
                None => return vec![Display::instructions("Go back and check the dates and times.")],
                Some(timing) if timing == current => {
                    let message = "That's the current time. Go back and pick a new one.";
                    return vec![Display::instructions(message)];
                }
                Some(timing) => timing,
            };
            let table = |label: &str, timing: &Timing| {
                Self::table(label, timing, &review_theme, width)
            };
            vec![table("Current", &current), table("Proposed", &proposed)]
        };
        // The success page gets no `Context`, so submit tells it whether it sent.
        let sent = Rc::new(Cell::new(false));
        let sending = sent.clone();
        let submit = Box::new(move |_ctx: &mut Context, states: &Vec<State>| {
            let timing = Timing::from_states(states, zone).filter(|timing| *timing != current);
            if let Some(timing) = timing {
                record.send(EventMessage::ProposeTime { occurrence, timing });
            }
            sending.set(timing.is_some());
            FormComplete::None
        }) as Box<dyn FormSubmit>;
        let success = move |_states: Vec<State>| match sent.get() {
            true => (Icons::Checkmark, "New time proposed".to_string()),
            false => (Icons::Error, "Time not proposed.".to_string()),
        };
        let review = Review::new("Propose Time Review", review);
        let success = Success::new("Time Proposed", success);
        Form::flow(theme, Self::steps(timed, times, zone), Some(review), Some(success), submit)
    }

    /// Continue sends `set_timing` (whole series) or `change_occurrence` (one occurrence), or
    /// splits the series (`EventRecord::split_series`) for this and following events, unless
    /// nothing changed, then goes back to the detail page. A whole-series or following review
    /// warns about single changes the new time drops. If the steps fail their checks, the review
    /// says to go back and Continue does nothing: the review is the last page, so chk stays.
    fn flow(theme: &Theme, edit: Edit, zone: Tz, steps: Vec<FormItem>, width: f32) -> Form {
        let Edit { mut record, series, scope, current } = edit;
        let review_theme = theme.clone();
        let review = move |states: &Vec<State>| {
            let Some(new) = Timing::from_states(states, zone) else {
                return vec![Display::instructions("Go back and check the dates and times.")];
            };
            let dropped = match scope {
                Scope::Series => series.dropped_by_timing(&new),
                Scope::Occurrence(_) => 0,
                Scope::Following(date) => {
                    series.split(date).map_or(0, |(_, rest)| rest.dropped_by_timing(&new))
                }
            };
            let table = |label: &str, timing: &Timing| {
                Self::table(label, timing, &review_theme, width)
            };
            [table("Current", &current), table("New", &new)].into_iter()
                .chain(ChangeRepeat::warning(dropped))
                .collect()
        };
        let submit = Box::new(move |ctx: &mut Context, states: &Vec<State>| {
            let Some(timing) = Timing::from_states(states, zone) else { return FormComplete::None };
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
                    EventRecord::split_series(ctx, &mut record, date, Some(changes));
                }
            }
            EventScreen::back()
        }) as Box<dyn FormSubmit>;
        Form::flow(theme, steps, Some(Review::new("Change Time Review", review)), None, submit)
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
                // Stored timings and `Timing::from_states`' are valid, so `in_zone` can't panic.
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
    fn steps(timed: bool, times: Rc<RefCell<FormTimes>>, zone: Tz) -> Vec<FormItem> {
        match timed {
            true => vec![
                FormTimes::date_step("Date", times.clone()),
                FormTimes::start_step("Start Time", times.clone()),
                FormTimes::end_date_step("End Date", times.clone()),
                FormTimes::end_time_step(times, zone),
            ],
            false => vec![
                FormTimes::date_step("First Day", times.clone()),
                FormTimes::end_date_step("Last Day", times),
            ],
        }
    }

    /// Values are cut to fit a window `width` wide.
    fn table(label: &str, timing: &Timing, theme: &Theme, width: f32) -> Display {
        let rows = Self::rows(timing).into_iter().map(|(label, value)| {
            TableItem::new(label, &DayScreen::fit_label(theme, width, &value, true))
        }).collect();
        Display::table(label, rows, None)
    }
}

/// Change repeat: Repeats (with "Doesn't repeat" last) and How Many Times?, then a Current / New
/// review. A new rule always repeats every time with no until date, so it replaces an interval
/// above 1 or an old until date.
pub struct ChangeRepeat;
impl ChangeRepeat {
    pub fn form(theme: &Theme, mut record: Instance<EventRecord>, event: &Event, width: f32) -> Form {
        // Compared without exceptions, as the form's rule never has any.
        let current = event.recurrence().map(Recurrence::rule);
        let start = event.timing().start_date();

        let (review_current, series) = (current.clone(), event.clone());
        let review_theme = theme.clone();
        let review = move |states: &Vec<State>| {
            let new = Recurrence::from_states(states, start);
            let dropped = match new == review_current {
                true => 0,
                false => series.dropped(series.timing(), new.as_ref()),
            };
            [
                Self::table("Current", review_current.as_ref(), start, &review_theme, width),
                Self::table("New", new.as_ref(), start, &review_theme, width),
            ].into_iter().chain(Self::warning(dropped)).collect()
        };
        let submit = Box::new(move |_ctx: &mut Context, states: &Vec<State>| {
            let new = Recurrence::from_states(states, start);
            if new != current { record.send(EventMessage::SetRecurrence { recurrence: new }); }
            EventScreen::back()
        }) as Box<dyn FormSubmit>;
        let steps = FormTimes::repeat_steps(true);
        Form::flow(theme, steps, Some(Review::new("Change Repeat Review", review)), None, submit)
    }

    /// The line a whole-series review shows when the change drops single changes; Change time
    /// uses it too.
    fn warning(dropped: usize) -> Option<Display> {
        let plural = if dropped == 1 { "" } else { "s" };
        let message = format!("{dropped} single change{plural} will be removed.");
        (dropped > 0).then(|| Display::instructions(&message))
    }

    /// A review's repeat table: "Doesn't repeat" when there's no rule.
    fn table(label: &str, recurrence: Option<&Recurrence>, start: NaiveDate, theme: &Theme, width: f32) -> Display {
        let rows = match recurrence {
            Some(recurrence) => Self::rows(recurrence, start),
            None => vec![("Repeats", "Doesn't repeat".into())],
        };
        let rows = rows.into_iter().map(|(label, value)| {
            TableItem::new(label, &DayScreen::fit_label(theme, width, &value, true))
        }).collect();
        Display::table(label, rows, None)
    }

    /// Repeats, On, First (only when it isn't the start date) and Ends, as the reviews and
    /// the detail page show them. Short rows, because chk clips long table values.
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
/// the earlier answers from here. The new-event forms, Change time and Change repeat share these
/// steps.
#[derive(Default)]
pub struct FormTimes {
    date: Option<NaiveDate>,
    start: Option<NaiveTime>,
    end_date: Option<NaiveDate>,
    /// The latest Date allowed: a repeating event's Until, in Change time.
    latest: Option<NaiveDate>,
}

impl FormTimes {
    /// No answers yet, except the start date when it's already known: the Day view's Create
    /// Event skips Date / First Day, and Last Day and End Time read the start from here.
    pub fn starting(date: Option<NaiveDate>) -> FormTimes {
        FormTimes { date, ..FormTimes::default() }
    }

    /// Date or First Day: on or after today, and not after `latest`.
    pub fn date_step(title: &str, times: Rc<RefCell<FormTimes>>) -> FormItem {
        FormItem::number(title, NumberVariant::Date, move |_ctx: &mut Context, input: String| {
            let mut times = times.borrow_mut();
            let date = Event::date(&input);
            times.date = date;
            let checked = match date {
                None => Err("Not a valid date."),
                Some(date) if times.latest.is_some_and(|latest| date > latest) => {
                    Err("Must be on or before the repeat ends.")
                }
                Some(date) => Ok(date),
            };
            Self::validity(&input, checked)
        })
    }

    /// Repeats and How Many Times?. Blank is allowed on the count. Its validator's valid result
    /// carries the hint chk shows under the keypad in place of its fixed "Enter number".
    pub fn repeat_steps(never: bool) -> Vec<FormItem> {
        let options = Repeat::options().into_iter()
            .filter(|repeat| never || *repeat != Repeat::Never)
            .map(Repeat::label)
            .collect();
        vec![
            FormItem::enumerator("Repeats", options),
            FormItem::number(
                "How Many Times?",
                NumberVariant::Number,
                // Blank or 0 (chk's number keypad shows "0" until something is typed), or 1 to 999.
                |_ctx: &mut Context, input: String| {
                    let count = input.parse::<u16>().ok();
                    match input.is_empty() || count.is_some_and(|count| count <= 999) {
                        true => FormValidState::ValidWithData(
                            "How many times should this repeat? Leave at 0 for no end.".into(),
                        ),
                        false => FormValidState::InvalidWithData("Must be 1 to 999.".into()),
                    }
                },
            ),
        ]
    }

    pub fn start_step(title: &str, times: Rc<RefCell<FormTimes>>) -> FormItem {
        FormItem::text(title, "9:30 AM", None, move |_ctx: &mut Context, input: String| {
            let start = Event::time(&input, None, false);
            times.borrow_mut().start = start.ok();
            Self::validity(&input, start)
        })
    }

    /// End Date or Last Day: the first such date on or after the start, at most 28 days later.
    /// The limit is a form rule only; `Timing::is_valid` and `apply` accept longer events.
    pub fn end_date_step(title: &str, times: Rc<RefCell<FormTimes>>) -> FormItem {
        FormItem::number(title, NumberVariant::Date, move |_ctx: &mut Context, input: String| {
            let mut times = times.borrow_mut();
            let end = times.date.and_then(|start| Event::date_from(&input, start));
            let checked = match times.date.zip(end) {
                None => Err("Not a valid date."),
                Some((start, end)) if (end - start).num_days() > 28 => {
                    Err("Must be on or after the start.")
                }
                Some((_, end)) => Ok(end),
            };
            times.end_date = checked.ok();
            Self::validity(&input, checked)
        })
    }

    /// End Time: after the start in `zone`. With an End Date step it ends on that date;
    /// without one (the new-event forms) an earlier end means the next day. An hour of 1 to 12
    /// with no AM/PM and no leading zero is AM or PM, whichever comes first after the start;
    /// on an End Date after the start date it's an error asking for AM or PM.
    pub fn end_time_step(times: Rc<RefCell<FormTimes>>, zone: Tz) -> FormItem {
        FormItem::text("End Time", "9:30 AM", None, move |_ctx: &mut Context, input: String| {
            let times = times.borrow();
            let later_day = times.date.zip(times.end_date).is_some_and(|(date, end)| end > date);
            let checked = Event::time(&input, times.start, later_day).and_then(|end| {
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
            });
            Self::validity(&input, checked)
        })
    }

    /// Blank turns Continue off without an error; otherwise `checked`'s error shows inline.
    fn validity<T>(input: &str, checked: Result<T, &str>) -> FormValidState {
        match checked {
            _ if input.is_empty() => FormValidState::Invalid,
            Ok(_) => FormValidState::Valid,
            Err(error) => FormValidState::InvalidWithData(error.into()),
        }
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
