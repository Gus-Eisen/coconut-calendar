use chk::{Action, Activity, Context, Display, ListItem, Outcome};
use chk::air::Instance;
use chrono::{NaiveDate, Utc};
use chrono_tz::Tz;

use crate::{Agenda, Event, EventMessage, EventRecord, Settings, TimeProposal, Timing};

use super::{EventScreen, MonthScreen, PeopleScreen};
use super::schedule::ChangeTime;

/// Time proposals: the event page's list, Invites' rows for the ones waiting for this user,
/// and the Proposal Review page where a counterparty agrees or declines.
pub struct ProposalScreen;
impl ProposalScreen {
    /// The event page's "Time proposals" list: the open proposals for the whole event and for
    /// the occurrence on `date`, each opening its review, with a dot on those waiting for this
    /// user's answer. `None` if there are none.
    pub fn list(
        ctx: &Context, record: &Instance<EventRecord>, settings: &Instance<Settings>, series: &Event,
        date: NaiveDate,
    ) -> Option<Display> {
        let (me, zone) = (ctx.air().me(), Timing::device_zone());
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
                let waiting = series.counterparty(proposal, me) && !series.agreed(proposal, me);
                let when = Self::when(proposal.timing(), zone);
                let row = MonthScreen::row(&when, &subtitle, None, Some(Self::open(record, proposal)));
                ListItem { badge: waiting, ..row }
            })
            .collect::<Vec<_>>();
        (!rows.is_empty()).then(|| Display::data_list("Time proposals", "", rows, vec![]))
    }

    /// Invites' rows for the proposals waiting for this user's answer (`Agenda::proposals`),
    /// soonest proposed time first, each with a dot.
    pub fn received(ctx: &Context, settings: &Instance<Settings>, agenda: &Agenda) -> Vec<ListItem> {
        let zone = Timing::device_zone();
        let mut waiting = agenda.proposals(Utc::now());
        waiting.sort_by_key(|(.., proposal)| proposal.timing().starts(zone));
        waiting.into_iter().map(|(record, event, proposal)| {
            let from = PeopleScreen::person(ctx, settings, proposal.proposer()).1;
            let subtitle = format!("From {from} · {}", Self::when(proposal.timing(), zone));
            let open = Self::open(record, proposal);
            ListItem { badge: true, ..MonthScreen::row(event.title(), &subtitle, None, Some(open)) }
        }).collect()
    }

    /// Opens `proposal`'s review, built on the tap.
    fn open(record: &Instance<EventRecord>, proposal: &TimeProposal) -> Action {
        let (record, proposal) = (record.clone(), proposal.clone());
        Action::run("Open", move |ctx: &Context| {
            Ok(Outcome::Open(Self::activity(ctx, record.clone(), &proposal)))
        })
    }

    /// The Proposal Review page for `proposal`, found again on each build by its proposer and
    /// occurrence: who proposed it, the current and proposed times, who has agreed and who
    /// is still waited on. A counterparty who hasn't agreed when it opens gets Agree and
    /// Decline, each of which closes the page. chk fixes them when the page opens, so one
    /// tapped once this user can no longer answer (answered elsewhere, or the proposal closed)
    /// only closes it. Once the proposal is gone, the page says whether the time changed to it.
    fn activity(ctx: &Context, record: Instance<EventRecord>, proposal: &TimeProposal) -> Activity {
        let air = ctx.air();
        let me = air.me();
        let (proposer, occurrence, proposed) =
            (proposal.proposer(), proposal.occurrence(), *proposal.timing());
        let answering = move |record: &Instance<EventRecord>| {
            record.pending().event().is_some_and(|series| {
                series.time_proposals().iter()
                    .find(|open| open.proposer() == proposer && open.occurrence() == occurrence)
                    .is_some_and(|open| series.counterparty(open, me) && !series.agreed(open, me))
            })
        };
        let answer = |label: &str, agree: bool| {
            let record = record.clone();
            Action::run(label, move |_ctx: &Context| {
                if answering(&record) {
                    record.clone().send(EventMessage::AnswerProposal { proposer, occurrence, agree });
                }
                Ok(Outcome::Back(1))
            })
        };
        let answering = answering(&record);
        let agree = answering.then(|| answer("Agree", true));
        let decline = answering.then(|| answer("Decline", false));
        Activity::view(agree, decline, Some(MonthScreen::sources(&air)), move |ctx: &Context| {
            let gone = |message: &str| ("Proposal Review".to_string(), None, vec![Display::text(message)]);
            let series = {
                let state = record.pending();
                state.event().filter(|_| !state.replaced()).cloned()
            };
            let Some(series) = series else { return gone("This event is no longer available.") };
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
            let (me, settings) = (ctx.air().me(), Settings::open(&ctx.air()));
            let name = PeopleScreen::person(ctx, &settings, proposer).1;
            let on = occurrence.map(|date| format!(" for {}", date.format("%a %-d %b")))
                .unwrap_or_default();
            let line = match proposer == me {
                true => format!("You proposed a new time{on}."),
                false => format!("{name} proposed a new time{on}."),
            };
            let table = |label: &str, timing: &Timing| {
                EventScreen::table(label, ChangeTime::rows(timing), vec![])
            };
            let answers = [(proposer, "Proposed")].into_iter()
                .chain(proposal.approvals().iter().map(|name| (*name, "Agreed")))
                .chain(series.waiting(proposal).into_iter().map(|name| (name, "Waiting")))
                .map(|(name, status)| (PeopleScreen::person(ctx, &settings, name).1, status.to_string()))
                .collect();
            let status = if series.counterparty(proposal, me) && !series.agreed(proposal, me) {
                None
            } else if proposer == me {
                Some("Waiting for the others to agree.")
            } else if series.agreed(proposal, me) {
                Some("You agreed. Waiting for the others.")
            } else {
                Some("Only the Owner and people who accepted the event answer this.")
            };
            let displays = [
                Some(Display::text(line)), Some(table("Current", &current)),
                Some(table("Proposed", proposal.timing())),
                Some(Display::table("Answers", answers, vec![])),
                status.map(Display::text),
            ];
            ("Proposal Review".to_string(), None, displays.into_iter().flatten().collect())
        })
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
