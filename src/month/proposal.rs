use chk::{
    Action, Bumper, Context, Display, Flow, ListItem, Offset, Page, PageType, TableItem, Theme,
    Watch,
};
use chrono::{NaiveDate, Utc};
use chrono_tz::Tz;
use ramp::prism::air::Instance;

use crate::{Agenda, Event, EventMessage, EventRecord, Settings, TimeProposal, Timing};

use super::{DayScreen, PeopleScreen};
use super::schedule::ChangeTime;

/// Time proposals: the event page's list, Invites' rows for the ones waiting for this user,
/// and the Proposal Review page where a counterparty agrees or declines.
pub struct ProposalScreen;
impl ProposalScreen {
    /// The event page's "Time proposals" list: the open proposals for the whole event and for
    /// the occurrence on `date`, each opening its review, with a dot on those waiting for this
    /// user's answer. `None` if there are none.
    pub fn list(
        ctx: &mut Context, theme: &Theme, record: &Instance<EventRecord>,
        settings: &Instance<Settings>, series: &Event, date: NaiveDate,
    ) -> Option<Display> {
        let (me, zone, width) = (ctx.air.me(), Timing::device_zone(), ctx.window.area().size.0);
        let rows = series.time_proposals().iter()
            .filter(|proposal| proposal.occurrence().is_none_or(|day| day == date))
            .map(|proposal| {
                let from = PeopleScreen::person(ctx, settings, proposal.proposer()).1;
                let scope = match (proposal.occurrence(), series.recurrence()) {
                    (Some(_), _) => "This occurrence · ",
                    (None, Some(_)) => "Every occurrence · ",
                    (None, None) => "",
                };
                let agreed = proposal.approvals().len() + 1;
                let subtitle = format!("From {from} · {scope}{agreed} agreed");
                let subtitle = DayScreen::fit_label(theme, width, &subtitle, false);
                let when = Self::when(proposal.timing(), zone);
                let title = DayScreen::fit_label(theme, width, &when, false);
                let waiting = series.counterparty(proposal, me) && !series.agreed(proposal, me);
                let review = Self::flow(record.clone(), settings, proposal);
                ListItem::plain(&title, &subtitle, None, Some(review)).with_badge(waiting)
            })
            .collect::<Vec<_>>();
        (!rows.is_empty()).then(|| Display::list(Some("Time proposals"), rows, None))
    }

    /// Invites' rows for the proposals waiting for this user's answer (`Agenda::proposals`),
    /// soonest proposed time first, each with a dot.
    pub fn received(ctx: &mut Context, theme: &Theme, settings: &Instance<Settings>, agenda: &Agenda) -> Vec<ListItem> {
        let (zone, width) = (Timing::device_zone(), ctx.window.area().size.0);
        let mut waiting = agenda.proposals(Utc::now());
        waiting.sort_by_key(|(.., proposal)| proposal.timing().starts(zone));
        waiting.into_iter().map(|(record, event, proposal)| {
            let from = PeopleScreen::person(ctx, settings, proposal.proposer()).1;
            let subtitle = format!("From {from} · {}", Self::when(proposal.timing(), zone));
            let subtitle = DayScreen::fit_label(theme, width, &subtitle, false);
            let title = DayScreen::fit_label(theme, width, event.title(), false);
            let review = Self::flow(record.clone(), settings, proposal);
            ListItem::plain(&title, &subtitle, None, Some(review)).with_badge(true)
        }).collect()
    }

    /// The Proposal Review page for `proposal`, found again on each build by its proposer and
    /// occurrence: who proposed it, the current and proposed times, who has agreed and who
    /// is still waited on, and Agree / Decline for a counterparty who hasn't agreed yet.
    /// Decline also closes the page (chk pops after the second button). Once the proposal is
    /// gone, the page says whether the time changed to it.
    fn flow(record: Instance<EventRecord>, settings: &Instance<Settings>, proposal: &TimeProposal) -> Flow {
        let settings = settings.clone();
        let (proposer, occurrence, proposed) =
            (proposal.proposer(), proposal.occurrence(), *proposal.timing());
        Flow::new(vec![Page::watching(
            Watch::contract(record),
            move |ctx: &mut Context, theme: &Theme, record: Instance<EventRecord>| {
                let (me, width) = (ctx.air.me(), ctx.window.area().size.0);
                let gone = |message: &str| {
                    let items = vec![Display::instructions(message)];
                    PageType::display("Proposal Review", items, None, Bumper::None, Offset::Center)
                };
                let series = {
                    let state = record.pending();
                    state.event().filter(|_| !state.replaced()).cloned()
                };
                let Some(series) = series else {
                    return gone("This event is no longer available.");
                };
                let current = match occurrence {
                    None => Some(*series.timing()),
                    Some(date) => series.occurrence(date),
                };
                let open = series.time_proposals().iter().find(|proposal| {
                    proposal.proposer() == proposer && proposal.occurrence() == occurrence
                });
                let (Some(proposal), Some(current)) = (open, current) else {
                    return match current == Some(proposed) {
                        true => gone("Everyone agreed, so the time changed."),
                        false => gone("This proposal is no longer open."),
                    };
                };
                let name = PeopleScreen::person(ctx, &settings, proposer).1;
                let on = occurrence
                    .map(|date| format!(" for {}", date.format("%a %-d %b"))).unwrap_or_default();
                let line = match proposer == me {
                    true => format!("You proposed a new time{on}."),
                    false => format!("{name} proposed a new time{on}."),
                };
                let table = |label: &str, timing: &Timing| {
                    let rows = ChangeTime::rows(timing).into_iter().map(|(label, value)| {
                        TableItem::new(label, &DayScreen::fit_label(theme, width, &value, true))
                    }).collect();
                    Display::table(label, rows, None)
                };
                let answers = [(proposer, "Proposed")].into_iter()
                    .chain(proposal.approvals().iter().map(|name| (*name, "Agreed")))
                    .chain(series.waiting(proposal).into_iter().map(|name| (name, "Waiting")))
                    .map(|(name, status)| {
                        let name = PeopleScreen::person(ctx, &settings, name).1;
                        TableItem::new(&DayScreen::fit_label(theme, width, &name, true), status)
                    })
                    .collect();
                let answering = series.counterparty(proposal, me) && !series.agreed(proposal, me);
                let status = if answering {
                    None
                } else if proposer == me {
                    Some("Waiting for the others to agree.")
                } else if series.agreed(proposal, me) {
                    Some("You agreed. Waiting for the others.")
                } else {
                    Some("Only the Owner and people who accepted the event answer this.")
                };
                let answer = |agree: bool| {
                    let mut record = record.clone();
                    Action::custom(move |_ctx: &mut Context, _theme: &Theme| {
                        record.send(EventMessage::AnswerProposal { proposer, occurrence, agree });
                    })
                };
                let bumper = match answering {
                    true => Bumper::double("Agree", answer(true), "Decline", answer(false)),
                    false => Bumper::None,
                };
                let items = [
                    Some(Display::instructions(&line)), Some(table("Current", &current)),
                    Some(table("Proposed", proposal.timing())),
                    Some(Display::table("Answers", answers, None)),
                    status.map(Display::instructions),
                ];
                let items = items.into_iter().flatten().collect();
                PageType::display("Proposal Review", items, None, bumper, Offset::Start)
            },
        )])
    }

    /// A list row's day and start in `zone`: "Thu 19 Nov, 6 PM", or "Thu 19 Nov" all day.
    fn when(timing: &Timing, zone: Tz) -> String {
        let starts = timing.starts(zone);
        let day = starts.format("%a %-d %b");
        match timing.instants() {
            Some(_) => format!("{day}, {}", Timing::format_short_time(starts.time())),
            None => day.to_string(),
        }
    }
}
