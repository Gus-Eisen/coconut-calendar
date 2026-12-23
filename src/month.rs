use chk::{Action, Activity, Context, Display, ListItem, Outcome};
use chk::air::{Air, Id, Instance, InstanceSource, Name};
use chk::profile::{Profile, PublicProfile};
use chrono::{DateTime, Datelike, Months, NaiveDate, NaiveDateTime, TimeDelta, Utc};
use chrono_tz::Tz;

use crate::{Agenda, Busy, Event, EventRecord, Response, Settings, Timing};

mod attendees;
mod detail;
pub use detail::EventScreen;
mod invites;
pub use invites::InvitesScreen;
mod new_event;
pub use new_event::NewEvent;
mod proposal;
mod request;
mod schedule;
mod people;
pub use people::PeopleScreen;

pub struct MonthScreen;
impl MonthScreen {
    /// Every visible event this user holds, their own and those shared with them, and the busy
    /// times of shown Availability layers. It rebuilds when any event, busy time, setting or
    /// profile changes or arrives (a new contact can make hidden events appear). Each build
    /// also brings this user's own `Busy` up to date. Today scrolls today's row (it has a badge)
    /// to the top, or as near as the list allows, and the month stays there until scrolled.
    /// Without that row, such as on a list built before midnight, it stays where it is.
    pub fn root(ctx: &Context) -> Activity { Self::activity(ctx, None) }

    /// The month of the calendar `owner` shares with this user (People > Shared with me >
    /// View Calendar), titled "{name}'s Calendar": only their events and busy times, whether or
    /// not their layer is turned on in Home, which this view doesn't change. It has no Create
    /// Event button, and no access to them leaves it empty.
    pub fn calendar(ctx: &Context, owner: Name) -> Activity { Self::activity(ctx, Some(owner)) }

    /// Home when `scope` is `None`, titled "My Calendar", else that owner's calendar.
    fn activity(ctx: &Context, scope: Option<Name>) -> Activity {
        // Built on each tap, so every open gets a fresh form.
        let create = scope.is_none().then(|| Action::run("Create Event", |_ctx: &Context| {
            Ok(Outcome::Open(NewEvent::activity(None)))
        }));
        // Day rows' ids are their dates (`month_display`).
        let today = Action::run("Today", |_ctx: &Context| {
            Ok(Outcome::Reveal(Id::hash(&Timing::today())))
        });
        let sources = Some(Self::sources(&ctx.air()));
        Activity::view(create, Some(today), None, sources, move |ctx: &Context| {
            let air = ctx.air();
            let settings = Settings::open(&air);
            let agenda = Self::agenda(&air, &settings, scope);
            // It compares with what's pending, so it sends nothing once it's up to date.
            if scope.is_none() { Busy::reconcile(&air, &agenda, &settings); }
            let (now, first, zone) = (Utc::now(), Event::window_start(), Timing::device_zone());
            let months = (0..13u32).map(|month| first + Months::new(month))
                .map(|start| Self::month_display(&agenda, scope, start, now, zone))
                .collect();
            let title = match scope {
                None => "My Calendar".to_string(),
                Some(owner) => format!("{}'s Calendar", PeopleScreen::person(ctx, &settings, owner).1),
            };
            (title, months)
        })
    }

    /// What Home and the Day view list: everything, or only `scope`'s shared calendar.
    fn agenda(air: &Air, settings: &Instance<Settings>, scope: Option<Name>) -> Agenda {
        match scope {
            None => Agenda::new(air, settings),
            Some(owner) => Agenda::for_calendar(air, settings, owner),
        }
    }

    /// What every Coconut view that shows events or people rebuilds on.
    pub fn sources(air: &Air) -> Vec<InstanceSource> {
        vec![
            (air.instances::<EventRecord>().boxed(), None), (air.instances::<Busy>().boxed(), None),
            (air.instances::<Settings>().boxed(), None), (air.instances::<Profile>().boxed(), None),
            (air.instances::<PublicProfile>().boxed(), None),
        ]
    }

    /// A list row with no avatar or badge. Its id is its title and subtitle.
    pub fn row(title: &str, subtitle: &str, secondary: Option<String>, action: Option<Action>) -> ListItem {
        ListItem {
            id: Id::hash(&(title, subtitle)), title: title.to_string(),
            subtitle: Some(subtitle.to_string()), secondary, visual: None, badge: false, flair: None,
            action,
        }
    }

    /// One month's list, from its first day `start`: a row per day, each opening that day.
    fn month_display(
        agenda: &Agenda, scope: Option<Name>, start: NaiveDate, now: DateTime<Utc>, zone: Tz,
    ) -> Display {
        // Today's badge uses the same captured instant throughout the month.
        let today = now.with_timezone(&zone).date_naive();
        let end = start + Months::new(1);
        let days = start.iter_days().take_while(|day| *day < end).map(|day| {
            // A busy block counts as an event titled "Busy".
            let entries = agenda.on(day, zone).into_iter()
                .map(|occurrence| (*occurrence.timing(), occurrence.title()))
                .chain(agenda.busy_on(day, zone).into_iter().map(|(_, timing)| (timing, "Busy")))
                .collect();
            let weekday = match day == today {
                true => format!("{} · Today", day.format("%A")),
                false => day.format("%A").to_string(),
            };
            // Built on each tap: building every day's view on each rebuild would be wasted.
            let open = Action::run("Open", move |ctx: &Context| {
                Ok(Outcome::Open(DayScreen::activity(ctx, day, scope)))
            });
            let summary = Self::summary(entries, day, zone);
            let row = Self::row(&day.day().to_string(), &weekday, summary, Some(open));
            ListItem { id: Id::hash(&day), badge: day == today, ..row }
        }).collect();
        Display::data_list(start.format("%B %Y").to_string(), "", days, vec![])
    }

    /// The day's row summary in `zone` from its `entries` (each occurrence's timing and title):
    /// its one event, even after it has ended. With two or more, "N events", whatever their
    /// times or whether they are all-day. `None` for a day with no events. The tail of an
    /// overnight event (timed, under 24 hours, started on an earlier day) isn't shown or
    /// counted, so it only appears on the day it starts.
    fn summary(mut entries: Vec<(Timing, &str)>, day: NaiveDate, zone: Tz) -> Option<String> {
        entries.retain(|(timing, _)| !timing.instants().is_some_and(|(start, end)| {
            end - start < TimeDelta::hours(24) && start.with_timezone(&zone).date_naive() < day
        }));
        let [(timing, title)] = entries.as_slice() else {
            return (!entries.is_empty()).then(|| format!("{} events", entries.len()));
        };
        // The start; on a later day of an event that started earlier, when it ends instead.
        let time = match timing.in_zone(zone) {
            None => "All day".to_string(),
            Some((start, _)) if start.date() == day => Timing::format_short_time(start.time()),
            Some((_, end)) if end.date() == day => {
                format!("until {}", Timing::format_short_time(end.time()))
            }
            Some((_, end)) => format!("until {}", end.format("%-d %b")),
        };
        Some(format!("{time} {title}"))
    }
}

pub struct DayScreen;
impl DayScreen {
    /// Every day on the month opens one, even with no events. Today and later days have a
    /// Create Event button that starts the new-event flow on this day. A shown Availability
    /// layer's busy block is a row titled "Busy" with its owner and time and no detail page,
    /// among the events: all-day ones first, then by start.
    pub fn activity(ctx: &Context, day: NaiveDate, scope: Option<Name>) -> Activity {
        // A past day can't get a new event: the forms only make today or later. Nor can
        // another owner's calendar, which has the same `scope` as the month it opened from.
        let create = (scope.is_none() && day >= Timing::today()).then(|| {
            Action::run("Create Event", move |_ctx: &Context| {
                Ok(Outcome::Open(NewEvent::activity(Some(day))))
            })
        });
        Activity::view(create, None, None, Some(MonthScreen::sources(&ctx.air())), move |ctx: &Context| {
            let (air, zone) = (ctx.air(), Timing::device_zone());
            let (me, settings) = (air.me(), Settings::open(&air));
            let agenda = MonthScreen::agenda(&air, &settings, scope);
            // The right side is for the event's time, so a busy block's time goes in the subtitle.
            let busy = agenda.busy_on(day, zone).into_iter().map(|(owner, timing)| {
                let owner = PeopleScreen::person(ctx, &settings, owner).1;
                let subtitle = format!("{owner} · {}", Self::time_label(&timing, day, zone));
                (timing, MonthScreen::row("Busy", &subtitle, None, None))
            }).collect::<Vec<_>>();
            let mut rows = agenda.on(day, zone).into_iter().map(|occurrence| {
                let event = occurrence.event();
                let category = event.category().label();
                // A repeating event says so instead of showing its location.
                let subtitle = match (event.recurrence(), event.location()) {
                    (Some(_), _) => format!("{category} · Repeats"),
                    (None, Some(location)) => format!("{category} · {location}"),
                    (None, None) => category.to_string(),
                };
                // An event from a calendar shared with this user starts with its owner; an
                // invite not yet answered, or answered Tentative, says so (the answer for this
                // occurrence, else for the whole event).
                let answer = event.invitation(me)
                    .and_then(|_| event.response_for(me, Some(occurrence.date())));
                let prefix = match (event.layer(me), answer) {
                    (Some(owner), _) => Some(PeopleScreen::person(ctx, &settings, owner).1),
                    (None, Some(Response::Pending)) => Some("Invited".to_string()),
                    (None, Some(Response::Tentative)) => Some("Tentative".to_string()),
                    _ => None,
                };
                let subtitle = prefix.map_or(subtitle.clone(), |prefix| format!("{prefix} · {subtitle}"));
                let time = Self::time_label(occurrence.timing(), day, zone);
                let (record, date) = (occurrence.record().clone(), occurrence.date());
                let open = Action::run("Open", move |ctx: &Context| {
                    Ok(Outcome::Open(EventScreen::activity(ctx, record.clone(), date)))
                });
                let row = MonthScreen::row(occurrence.title(), &subtitle, Some(time), Some(open));
                (*occurrence.timing(), ListItem { id: Id::hash(&(occurrence.record().id(), date)), ..row })
            }).chain(busy).collect::<Vec<_>>();
            // A stable sort keeps `on`'s order among the events.
            rows.sort_by_key(|(timing, _)| timing.instants().map(|(start, _)| start));
            let rows = rows.into_iter().map(|(_, row)| row).collect();
            // Deleting or cancelling the day's last event leaves the page open with nothing.
            let list = Display::list(rows, Some("No events on this day.".to_string()));
            (day.format("%a %-d %b").to_string(), vec![list])
        })
    }

    /// The Day view's time in `zone`: "9:30 PM–10 PM" on one day; an event running past
    /// midnight shows "from 11 PM" on its first day, then "until 1 AM", or "until 6 Dec" on a
    /// day it neither starts nor ends.
    fn time_label(timing: &Timing, day: NaiveDate, zone: Tz) -> String {
        let Some((start, end)) = timing.in_zone(zone) else { return "All day".into() };
        let short = |time: NaiveDateTime| Timing::format_short_time(time.time());
        match (start.date() == day, end.date() == day) {
            (true, true) => format!("{}–{}", short(start), short(end)),
            (true, false) => format!("from {}", short(start)),
            (false, true) => format!("until {}", short(end)),
            (false, false) => format!("until {}", end.format("%-d %b")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn month_summary_counts_events_but_not_overnight_tails() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 23).unwrap();
        let timed = Timing::Timed {
            start: day.and_hms_opt(9, 0, 0).unwrap(),
            end: day.and_hms_opt(9, 30, 0).unwrap(),
            time_zone: Tz::UTC,
        };
        let all_day = Timing::AllDay { first_day: day, last_day: day };
        let tail = Timing::Timed {
            start: day.pred_opt().unwrap().and_hms_opt(23, 0, 0).unwrap(),
            end: day.and_hms_opt(1, 0, 0).unwrap(),
            time_zone: Tz::UTC,
        };
        let summary = |events| MonthScreen::summary(events, day, Tz::UTC);
        assert_eq!(summary(vec![]), None);
        assert_eq!(summary(vec![(tail, "Night")]), None);
        assert_eq!(summary(vec![(timed, "Test"), (tail, "Night")]), Some("9 AM Test".into()));
        let events = vec![(timed, "Test"), (all_day, "Busy"), (tail, "Night")];
        assert_eq!(summary(events), Some("2 events".into()));
    }
}
