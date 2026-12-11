use chk::{
    Action, Bumper, Context, Display, Flow, Form, FormComplete, FormItem, FormSubmit,
    FormValidState, Icons, ListItem, Offset, Page, PageType, Review, State, Success, TableItem,
    Theme, Watch,
};
use chrono::Utc;
use chrono_tz::Tz;
use ramp::prism::air::{Instance, Name};

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::{Agenda, Event, EventRecord, MeetingRequest, RequestAnswer, Settings, Timing};

use super::{DayScreen, PeopleScreen};
use super::schedule::{ChangeTime, FormTimes};

/// Meeting requests: an Availability member asks a calendar's owner for a new meeting in a
/// free slot, and the owner accepts or declines it from Invites.
pub struct RequestScreen;
impl RequestScreen {
    /// Propose a Meeting, from the page of `owner`'s calendar shared with this user as
    /// Availability: Meeting Title, Date, Start Time and End Time (an earlier end means the next
    /// day), then Review and Success. Their busy times are read when the form opens, for the
    /// review, and again on submit, which sends nothing if the time overlaps them or there are
    /// none. Only the requester's side checks this.
    pub fn form(ctx: &mut Context, theme: &Theme, settings: &Instance<Settings>, owner: Name) -> Form {
        let busy = Agenda::live_busy(ctx, owner);
        let name = PeopleScreen::person(ctx, settings, owner).1;
        let (zone, width) = (Timing::device_zone(), ctx.window.area().size.0);
        // The title and time, if the steps still pass their checks.
        let read = move |states: &[State]| {
            let [State::Text(title), timing @ ..] = states else { return None };
            Some((Event::optional(title)?, Timing::from_states(timing, zone)?))
        };

        let review_theme = theme.clone();
        let review_name = name.clone();
        let review = move |states: &Vec<State>| {
            let request = read(states)
                .filter(|(_, timing)| busy.as_ref().is_some_and(|busy| !busy.overlaps(timing)));
            let Some((title, timing)) = request else {
                return vec![Display::instructions("Go back and pick a time when they're free.")];
            };
            let rows = [("To", review_name.clone()), ("Title", title)].into_iter()
                .chain(ChangeTime::rows(&timing))
                .map(|(label, value)| {
                    TableItem::new(label, &DayScreen::fit_label(&review_theme, width, &value, true))
                })
                .collect();
            vec![Display::table("Meeting request", rows, None)]
        };

        // The success page gets no `Context`, so submit tells it whether it sent. Its title is
        // fixed before submit runs, so it can't say which.
        let sent = Rc::new(Cell::new(false));
        let sending = sent.clone();
        let submit = Box::new(move |ctx: &mut Context, states: &Vec<State>| {
            sending.set(false);
            let busy = Agenda::live_busy(ctx, owner);
            if let Some((title, timing)) = read(states)
                && busy.is_some_and(|busy| !busy.overlaps(&timing)) {
                sending.set(MeetingRequest::create(ctx, owner, title, timing).is_some());
            }
            FormComplete::None
        }) as Box<dyn FormSubmit>;
        let success = move |_states: Vec<State>| match sent.get() {
            true => (Icons::Checkmark, format!("Request sent to {name}")),
            false => (Icons::Error, "Request not sent.".to_string()),
        };

        let times = Rc::new(RefCell::new(FormTimes::starting(None)));
        let inputs = vec![
            FormItem::text(
                "Meeting Title", "Meeting title", None,
                |_ctx: &mut Context, title: String| match title.trim().chars().count() {
                    0 => FormValidState::Invalid,
                    1..=100 => FormValidState::Valid,
                    _ => FormValidState::InvalidWithData("Must be 100 characters or fewer.".into()),
                },
            ),
            FormTimes::date_step("Date", times.clone()),
            FormTimes::start_step("Start Time", times.clone()),
            FormTimes::end_time_step(times, zone),
        ];
        let review = Review::new("Request Review", review);
        let success = Success::new("Meeting Request", success);
        Form::flow(theme, inputs, Some(review), Some(success), submit)
    }

    /// "Your requests" on `owner`'s shared page: this user's requests to them that aren't
    /// over, soonest first, each with its status and no page of its own. `None` if there are
    /// none.
    pub fn sent(ctx: &Context, theme: &Theme, requests: &[Instance<MeetingRequest>], owner: Name) -> Option<Display> {
        let (me, now, zone, width) =
            (ctx.air.me(), Utc::now(), Timing::device_zone(), ctx.window.area().size.0);
        let mut sent = requests.iter().map(|request| request.pending().clone())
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
            let title = DayScreen::fit_label(theme, width, request.title(), false);
            ListItem::plain(&title, &subtitle, None, None)
        }).collect::<Vec<_>>();
        (!rows.is_empty()).then(|| Display::list(Some("Your requests"), rows, None))
    }

    /// Invites' rows for the requests waiting for this user's answer that they see
    /// (`MeetingRequest::shows_to_owner`), soonest first, each with a dot.
    pub fn received(ctx: &mut Context, theme: &Theme, settings: &Instance<Settings>, requests: Vec<Instance<MeetingRequest>>) -> Vec<ListItem> {
        let (me, now, zone, width) =
            (ctx.air.me(), Utc::now(), Timing::device_zone(), ctx.window.area().size.0);
        let mut waiting = requests.into_iter().filter_map(|request| {
            let state = request.pending().clone();
            let shown = state.shows_to_owner(me, &settings.pending(), request.id(), now);
            (shown && state.answer().is_none()).then_some((request, state))
        }).collect::<Vec<_>>();
        waiting.sort_by_key(|(_, state)| state.timing().starts(zone));
        waiting.into_iter().map(|(request, state)| {
            let from = PeopleScreen::person(ctx, settings, state.requester()).1;
            let subtitle = format!("From {from} · {}", Self::when(state.timing(), zone));
            let title = DayScreen::fit_label(theme, width, state.title(), false);
            ListItem::plain(&title, &subtitle, None, Some(Self::flow(request, settings)))
                .with_badge(true)
        }).collect()
    }

    /// The owner's page for one request: who proposed it, its title and time, and Accept or
    /// Decline. Decline also closes the page. It warns when the time overlaps an event in this
    /// user's own calendar, but doesn't stop Accept: the requester's copy of the busy times can
    /// lag. Once answered it says how, with no buttons, and if the request stops showing in
    /// Invites for another reason (the requester is no longer Availability, say), it says so.
    fn flow(request: Instance<MeetingRequest>, settings: &Instance<Settings>) -> Flow {
        let watch = (
            Watch::contract(request), Watch::contract(settings.clone()), Watch::list::<EventRecord>(),
        );
        Flow::new(vec![Page::watching(
            watch,
            move |ctx: &mut Context, theme: &Theme, (request, settings, records)| {
                let (me, now, width) = (ctx.air.me(), Utc::now(), ctx.window.area().size.0);
                let state = request.pending().clone();
                let shown = state.shows_to_owner(me, &settings.pending(), request.id(), now);
                let answered = match state.answer() {
                    None => None,
                    Some(RequestAnswer::Accepted) => Some("You accepted this request."),
                    Some(RequestAnswer::Declined) => Some("You declined this request."),
                };
                // An invalid request has a timing `ChangeTime::rows` can't show.
                if !state.is_valid() || (answered.is_none() && !shown) {
                    let gone = vec![Display::instructions("This request is no longer available.")];
                    return PageType::display(
                        "Meeting Request", gone, None, Bumper::None, Offset::Center,
                    );
                }
                let name = PeopleScreen::person(ctx, &settings, state.requester()).1;
                let rows = [("Title", state.title().to_string())].into_iter()
                    .chain(ChangeTime::rows(state.timing()))
                    .map(|(label, value)| {
                        TableItem::new(label, &DayScreen::fit_label(theme, width, &value, true))
                    })
                    .collect();
                // Once accepted, the new event would clash with itself.
                let clash = answered.is_none() && {
                    let agenda = Agenda::new(ctx, records, vec![], &settings);
                    Self::clashes(&agenda, me, state.timing())
                };
                let clash = clash.then(|| {
                    Display::instructions("You already have something at this time.")
                });
                let accept = {
                    let (mut request, settings) = (request.clone(), settings.clone());
                    Action::custom(move |ctx: &mut Context, _theme: &Theme| {
                        MeetingRequest::accept(ctx, &mut request, &settings);
                    })
                };
                let mut declining = request.clone();
                let decline = Action::custom(move |_ctx: &mut Context, _theme: &Theme| {
                    MeetingRequest::decline(&mut declining);
                });
                let bumper = match answered {
                    Some(_) => Bumper::None,
                    None => Bumper::double("Accept", accept, "Decline", decline),
                };
                let proposed = format!("{name} proposed a new meeting.");
                let items = [
                    Some(Display::instructions(&proposed)),
                    Some(Display::table("Meeting request", rows, None)), clash,
                    answered.map(Display::instructions),
                ];
                let items = items.into_iter().flatten().collect();
                PageType::display("Meeting Request", items, None, bumper, Offset::Start)
            },
        )])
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
