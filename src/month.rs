use chk::{
    Action, Bumper, Context, Display, Flow, ListItem, Offset, Page, PageType, Root, Theme, Watch,
};
use chrono::{DateTime, Datelike, Months, NaiveDate, NaiveDateTime, TimeDelta, Utc};
use chrono_tz::Tz;
use chk::profiles::Profile;
use ramp::prism::{air::Instance, drawable::{Color, text::{Align, Text}}};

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
mod today;
pub use today::MonthPage;

pub struct MonthScreen;
impl MonthScreen {
    /// Every visible event this user holds, their own and those shared with them, and the busy
    /// times of shown Availability layers. It rebuilds when any event or busy time changes or
    /// arrives, when the settings change, and when a profile is added (a new contact can make
    /// hidden events appear). Each build also brings this user's own `Busy` up to date.
    pub fn root(settings: Instance<Settings>) -> Root {
        let watch = (
            Watch::list::<EventRecord>(), Watch::list::<Busy>(), Watch::contract(settings),
            Watch::list::<Profile>(),
        );
        Root::custom(Page::watching(
            watch,
            |ctx: &mut Context, theme: &Theme, (records, busy, settings, _)| {
                let agenda = Agenda::new(ctx, records, busy, &settings);
                // It compares with what's pending, so it sends nothing once it's up to date.
                Busy::reconcile(ctx, &agenda, &settings);
                let (now, first, zone) = (Utc::now(), Event::window_start(), Timing::device_zone());
                let months = (0..13u32)
                    .map(|month| first + Months::new(month))
                    .map(|start| {
                        Self::month_display(ctx, theme, &agenda, &settings, start, now, zone)
                    })
                    .collect();
                // `MonthPage` adds the Create Event and Today bumper.
                PageType::root("Calendar", vec![], months, None, None, None)
            },
        ))
    }

    /// One month's list, from its first day `start`: a row per day, each opening that day.
    fn month_display(
        ctx: &Context, theme: &Theme, agenda: &Agenda, settings: &Instance<Settings>,
        start: NaiveDate, now: DateTime<Utc>, zone: Tz,
    ) -> Display {
        let width = ctx.window.area().size.0;
        // `Timing::today()`, at the same instant as the summaries' "has it ended?".
        let today = now.with_timezone(&zone).date_naive();
        let end = start + Months::new(1);
        let days = start.iter_days().take_while(|day| *day < end).map(|day| {
            // A busy block counts as an event titled "Busy".
            let entries = agenda.on(day, zone).into_iter()
                .map(|occurrence| (*occurrence.timing(), occurrence.title()))
                .chain(agenda.busy_on(day, zone).into_iter().map(|(_, timing)| (timing, "Busy")))
                .collect();
            let summary = Self::summary(entries, day, now, zone)
                .map(|summary| DayScreen::fit_label(theme, width, &summary, false));
            let weekday = match day == today {
                true => format!("{} · Today", day.format("%A")),
                false => day.format("%A").to_string(),
            };
            let flow = DayScreen::flow(settings.clone(), day);
            ListItem::plain(&day.day().to_string(), &weekday, summary.as_deref(), Some(flow))
                .with_badge(day == today)
        }).collect();
        Display::list(Some(&start.format("%B %Y").to_string()), days, None)
    }

    /// The day's row summary in `zone` from its `entries` (each occurrence's timing and title):
    /// its one event, even after it has ended. With several, the first timed event that hasn't
    /// ended at `now`, else (today or later) the first all-day one, else "N events" once
    /// they've all ended. `None` for a day with no events. The tail of an overnight event
    /// (timed, under 24 hours, started on an earlier day) isn't shown or counted, so it only
    /// appears on the day it starts.
    fn summary(mut entries: Vec<(Timing, &str)>, day: NaiveDate, now: DateTime<Utc>, zone: Tz) -> Option<String> {
        let today = now.with_timezone(&zone).date_naive();
        entries.retain(|(timing, _)| !timing.instants().is_some_and(|(start, end)| {
            end - start < TimeDelta::hours(24) && start.with_timezone(&zone).date_naive() < day
        }));
        // All-day events first, then timed ones by start, so `find` takes the first.
        entries.sort_by_key(|(timing, _)| timing.instants().map(|(start, _)| start));
        let shown = match entries.as_slice() {
            [] => return None,
            [entry] => Some(entry),
            entries => {
                let unended = |(timing, _): &&(Timing, &str)| {
                    timing.instants().is_some_and(|(_, end)| end > now)
                };
                let all_day = |(timing, _): &&(Timing, &str)| timing.instants().is_none();
                entries.iter().find(unended)
                    .or_else(|| entries.iter().find(all_day).filter(|_| day >= today))
            }
        };
        let Some((timing, title)) = shown else { return Some(format!("{} events", entries.len())) };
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
    pub fn flow(settings: Instance<Settings>, day: NaiveDate) -> Flow {
        let watch = (
            Watch::list::<EventRecord>(), Watch::list::<Busy>(), Watch::contract(settings),
            Watch::list::<Profile>(),
        );
        Flow::new(vec![Page::watching(
            watch,
            move |ctx: &mut Context, theme: &Theme, (records, busy, settings, _)| {
                let (zone, width) = (Timing::device_zone(), ctx.window.area().size.0);
                let agenda = Agenda::new(ctx, records, busy, &settings);
                // chk captions a row's right side "Details", so the time goes in the subtitle.
                let busy = agenda.busy_on(day, zone).into_iter().map(|(owner, timing)| {
                    let owner = PeopleScreen::person(ctx, &settings, owner).1;
                    let subtitle = format!("{owner} · {}", Self::time_label(&timing, day, zone));
                    let subtitle = Self::fit_label(theme, width, &subtitle, false);
                    (timing, ListItem::plain("Busy", &subtitle, None, None))
                }).collect::<Vec<_>>();
                let mut rows = agenda
                    .on(day, zone)
                    .into_iter()
                    .map(|occurrence| {
                        let event = occurrence.event();
                        let category = event.category().label();
                        // A repeating event says so instead of showing its location.
                        let subtitle = match (event.recurrence(), event.location()) {
                            (Some(_), _) => format!("{category} · Repeats"),
                            (None, Some(location)) => format!("{category} · {location}"),
                            (None, None) => category.to_string(),
                        };
                        let me = ctx.air.me();
                        // An event from a calendar shared with this user starts with its owner;
                        // an invite not yet answered, or answered Tentative, says so (the answer
                        // for this occurrence, else for the whole event).
                        let answer = event.invitation(me)
                            .and_then(|_| event.response_for(me, Some(occurrence.date())));
                        let prefix = match (event.layer(me), answer) {
                            (Some(owner), _) => Some(PeopleScreen::person(ctx, &settings, owner).1),
                            (None, Some(Response::Pending)) => Some("Invited".to_string()),
                            (None, Some(Response::Tentative)) => Some("Tentative".to_string()),
                            _ => None,
                        };
                        let subtitle = match prefix {
                            Some(prefix) => {
                                let subtitle = format!("{prefix} · {subtitle}");
                                Self::fit_label(theme, width, &subtitle, false)
                            }
                            None => subtitle,
                        };
                        let title = Self::fit_label(theme, width, occurrence.title(), false);
                        let time = Self::time_label(occurrence.timing(), day, zone);
                        let time = Self::fit_label(theme, width, &time, false);
                        let record = occurrence.record().clone();
                        let detail = EventScreen::flow(record, &settings, occurrence.date());
                        let row = ListItem::plain(&title, &subtitle, Some(&time), Some(detail));
                        (*occurrence.timing(), row)
                    })
                    .chain(busy)
                    .collect::<Vec<_>>();
                // A stable sort keeps `on`'s order among the events.
                rows.sort_by_key(|(timing, _)| timing.instants().map(|(start, _)| start));
                let rows = rows.into_iter().map(|(_, row)| row).collect::<Vec<_>>();
                // Deleting or cancelling the day's last event leaves the page open with nothing.
                let (items, offset) = match rows.is_empty() {
                    true => (Display::instructions("No events on this day."), Offset::Center),
                    false => (Display::list(None, rows, None), Offset::Start),
                };
                let title = day.format("%a %-d %b").to_string();
                // A past day can't get a new event: the forms only make today or later.
                let bumper = match day >= Timing::today() {
                    true => {
                        let settings = settings.clone();
                        // Built on each tap, so every open gets a fresh form.
                        let create = Action::custom(move |ctx: &mut Context, theme: &Theme| {
                            let width = ctx.window.area().size.0;
                            let form = NewEvent::form(theme, settings.clone(), Some(day), width);
                            Flow::from_form(form).build(ctx, theme)(ctx, theme)
                        });
                        Bumper::custom("Create Event", create)
                    }
                    false => Bumper::None,
                };
                PageType::display(&title, vec![items], None, bumper, offset)
            },
        )])
    }

    /// `text` shortened to fit one side of a list row, or a table value with `table`, in a
    /// window `width` wide, ending in "…" when it was cut. pelican would clip it mid-letter
    /// instead. Measured with the renderer's own layout. Temporary: it goes once chk's renderer
    /// draws its own ellipsis.
    pub fn fit_label(theme: &Theme, width: f32, text: &str, table: bool) -> String {
        // pelican's content is at most 423 pt wide with 24 pt padding each side. A row's
        // forward icon takes 32 pt and its two columns share the rest, 8 pt apart; a table row
        // has no icon, and a long value gets half after the 8 pt gap. 2 pt spare covers the
        // renderer rounding widths up.
        let content = width.min(423.0) - 48.0;
        let (font, size, half) = match table {
            false => ("FontStyle::Heading", "TextSize::H5", (content - 32.0 - 8.0) / 2.0),
            true => ("FontStyle::Text", "TextSize::Sm", (content - 8.0) / 2.0),
        };
        let max_width = (half - 2.0).max(0.0);
        let Some(font) = theme.fonts().get_font(font) else { return text.to_string() };
        let size = theme.fonts().get_size(size);
        let fits = |text: &str| {
            let text = Text::new(text, font.clone(), size, Color::transparent(), Align::Left);
            text.size().0.ceil() <= max_width
        };
        if max_width <= 0.0 || fits(text) { return text.to_string(); }
        // The longest start of `text` that still fits with "…" after it.
        let cut = |end: usize| format!("{}…", text[..end].trim_end());
        let ends = text.char_indices().map(|(end, _)| end).collect::<Vec<_>>();
        match ends.partition_point(|end| fits(&cut(*end))) {
            0 => "…".to_string(),
            fitting => cut(ends[fitting - 1]),
        }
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
