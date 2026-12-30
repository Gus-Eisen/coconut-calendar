use chk::{Action, Activity, Context, Display, Get, ListItem, Outcome, Value};
use chk::air::{Instance, Name, WatchInstances};
use chrono::Utc;
use chrono_tz::Tz;

use std::cell::RefCell;
use std::rc::Rc;

use crate::{Agenda, Event, MeetingRequest, RequestAnswer, Settings, Timing};

use super::{EventScreen, MonthScreen, PeopleScreen};
use super::schedule::{ChangeTime, FormTimes};

/// Meeting requests: an Availability member asks a calendar's owner for a new meeting in a
/// free slot, and the owner accepts or declines it from Invites.
pub struct RequestScreen;
impl RequestScreen {
    /// Propose a Meeting, from the page of `owner`'s calendar shared with this user as
    /// Availability: Meeting Title, Date, Start Time and End Time (an earlier end means the next
    /// day), then Review and a confirmation. Their busy times are read when the steps finish,
    /// for the review, and again on Continue, which sends nothing if the time overlaps them or
    /// there are none. Only the requester's side checks this.
    pub fn activity(ctx: &Context, owner: Name) -> Activity {
        let air = ctx.air();
        let name = PeopleScreen::person(ctx, &Settings::open(&air), owner).1;
        let zone = Timing::device_zone();
        let times = Rc::new(RefCell::new(FormTimes::default()));
        let title = |value: &Value| match value {
            Value::Text(title) if title.trim().chars().count() > 100 => {
                Err("Must be 100 characters or fewer.".to_string())
            }
            _ => Ok(()),
        };
        let gets = vec![
            Get::string("Meeting Title", true, vec![], Some(Rc::new(title))),
            FormTimes::date_step("Date (DD-MM)", times.clone()),
            FormTimes::start_step("Start Time", times.clone()),
            FormTimes::end_time_step(times, zone),
        ];
        Activity::collect("Propose a Meeting", gets, None, move |ctx: &Context, values: &[Value]| {
            let [Value::Text(title), timing @ ..] = values else { unreachable!() };
            let (title, timing) = Event::optional(title).zip(Timing::from_values(timing, zone))
                .ok_or_else(|| "Go back and check the title, date and times.".to_string())?;
            let free = move |ctx: &Context| {
                Agenda::live_busy(&ctx.air(), owner).is_some_and(|busy| !busy.overlaps(&timing))
            };
            if !free(ctx) { return Err("They're busy then. Pick a time when they're free.".into()); }
            let rows = [("To", name.clone()), ("Title", title.clone())].into_iter()
                .chain(ChangeTime::rows(&timing)).collect();
            let displays = vec![EventScreen::table("Meeting request", rows, vec![])];
            let sent = format!("Request sent to {name}");
            Ok(Outcome::Next(EventScreen::review("Request Review", displays, move |ctx: &Context| {
                let created = free(ctx)
                    && MeetingRequest::create(&ctx.air(), owner, title.clone(), timing).is_some();
                match created {
                    true => Ok(EventScreen::done("Meeting Request", &sent)),
                    false => Err("Request not sent. They're busy then.".into()),
                }
            })))
        })
    }

    /// "Your requests" on `owner`'s shared page: this user's requests to them that aren't
    /// over, soonest first, each with its status and no page of its own. `None` if there are
    /// none.
    pub fn sent(ctx: &Context, owner: Name) -> Option<Display> {
        let air = ctx.air();
        let (me, now, zone) = (air.me(), Utc::now(), Timing::device_zone());
        let mut sent = air.instances::<MeetingRequest>().list().into_values()
            .map(|request| request.pending().clone())
            .filter(|request| request.shows_to_requester(me, owner, now))
            .collect::<Vec<_>>();
        sent.sort_by_key(|request| request.timing().starts(zone));
        let rows = sent.iter().map(|request| {
            let status = match request.answer() {
                None => "Waiting",
                Some(RequestAnswer::Accepted) => "Accepted",
                Some(RequestAnswer::Declined) => "Declined",
            };
            let subtitle = format!("{} · {status}", Self::when(request.timing(), zone));
            MonthScreen::row(request.title(), &subtitle, None, None)
        }).collect::<Vec<_>>();
        (!rows.is_empty()).then(|| Display::data_list("Your requests", "", rows, vec![]))
    }

    /// Invites' rows for the requests waiting for this user's answer that they see
    /// (`MeetingRequest::shows_to_owner`), soonest first, each with a dot.
    pub fn received(ctx: &Context, settings: &Instance<Settings>) -> Vec<ListItem> {
        let air = ctx.air();
        let (me, now, zone) = (air.me(), Utc::now(), Timing::device_zone());
        let mut waiting = air.instances::<MeetingRequest>().list().into_values().filter_map(|request| {
            let state = request.pending().clone();
            let shown = state.shows_to_owner(me, &settings.pending(), request.id(), now);
            (shown && state.answer().is_none()).then_some((request, state))
        }).collect::<Vec<_>>();
        waiting.sort_by_key(|(_, state)| state.timing().starts(zone));
        waiting.into_iter().map(|(request, state)| {
            let from = PeopleScreen::person(ctx, settings, state.requester()).1;
            let subtitle = format!("From {from} · {}", Self::when(state.timing(), zone));
            let open = Action::run("Open", move |ctx: &Context| {
                Ok(Outcome::Open(Self::activity_for(ctx, request.clone())))
            });
            ListItem { badge: true, ..MonthScreen::row(state.title(), &subtitle, None, Some(open)) }
        }).collect()
    }

    /// The owner's page for one request: who proposed it, its title and time, and Accept or
    /// Decline, each of which closes the page. It warns when the time overlaps an event in
    /// this user's own calendar, but doesn't stop Accept: the requester's copy of the busy
    /// times can lag. Once answered it says how, with no buttons. chk fixes the buttons when
    /// the page opens; one tapped after the request was answered elsewhere sends nothing
    /// (`MeetingRequest::accept` and `decline` check) and closes it. If the request stops
    /// showing in Invites for another reason (the requester is no longer Availability, say),
    /// it says so.
    fn activity_for(ctx: &Context, request: Instance<MeetingRequest>) -> Activity {
        let air = ctx.air();
        let waiting = request.pending().answer().is_none();
        let accepting = request.clone();
        let accept = Action::run("Accept", move |ctx: &Context| {
            let air = ctx.air();
            MeetingRequest::accept(&air, &mut accepting.clone(), &Settings::open(&air));
            Ok(Outcome::Back(1))
        });
        let declining = request.clone();
        let decline = Action::run("Decline", move |_ctx: &Context| {
            MeetingRequest::decline(&mut declining.clone());
            Ok(Outcome::Back(1))
        });
        let mut sources = MonthScreen::sources(&air);
        sources.push(air.instances::<MeetingRequest>().watch_all());
        let (accept, decline) = (waiting.then_some(accept), waiting.then_some(decline));
        Activity::view(accept, decline, Some(sources), move |ctx: &Context| {
            let air = ctx.air();
            let (me, now, settings) = (air.me(), Utc::now(), Settings::open(&air));
            let state = request.pending().clone();
            let shown = state.shows_to_owner(me, &settings.pending(), request.id(), now);
            let answered = match state.answer() {
                None => None,
                Some(RequestAnswer::Accepted) => Some("You accepted this request."),
                Some(RequestAnswer::Declined) => Some("You declined this request."),
            };
            // An invalid request has a timing `ChangeTime::rows` can't show.
            if !state.is_valid() || (answered.is_none() && !shown) {
                let gone = Display::text("This request is no longer available.");
                return ("Meeting Request".to_string(), None, vec![gone]);
            }
            let name = PeopleScreen::person(ctx, &settings, state.requester()).1;
            let rows = [("Title", state.title().to_string())].into_iter()
                .chain(ChangeTime::rows(state.timing())).collect();
            // Once accepted, the new event would clash with itself.
            let clash = answered.is_none()
                && Self::clashes(&Agenda::new(&air, &settings), me, state.timing());
            let displays = [
                Some(Display::text(format!("{name} proposed a new meeting."))),
                Some(EventScreen::table("Meeting request", rows, vec![])),
                clash.then(|| Display::text("You already have something at this time.")),
                answered.map(Display::text),
            ];
            ("Meeting Request".to_string(), None, displays.into_iter().flatten().collect())
        })
    }

    /// Whether the valid set time `timing` overlaps a timed event in this user's own calendar
    /// (`Event::layer` is `None`), checking each day it touches in its own zone and one day
    /// either side, as `Busy::overlaps` does.
    fn clashes(agenda: &Agenda, me: Name, timing: &Timing) -> bool {
        let Timing::Timed { start, end, time_zone } = *timing else { return false };
        let Some((from, to)) = timing.instants() else { return false };
        let Some((first, last)) = start.date().pred_opt().zip(end.date().succ_opt()) else {
            return false;
        };
        first.iter_days().take_while(|day| *day <= last).any(|day| {
            agenda.on(day, time_zone).into_iter()
                .filter(|occurrence| occurrence.event().layer(me).is_none())
                .any(|occurrence| {
                    occurrence.timing().instants()
                        .is_some_and(|(start, end)| start < to && end > from)
                })
        })
    }

    /// A list row's day and start in `zone`, as Invites shows them: "Thu 19 Nov, 6 PM".
    fn when(timing: &Timing, zone: Tz) -> String {
        let starts = timing.starts(zone);
        format!("{}, {}", starts.format("%a %-d %b"), Timing::format_short_time(starts.time()))
    }
}
