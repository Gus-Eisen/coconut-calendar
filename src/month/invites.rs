use chk::{Action, Activity, Context, Display, ListItem, Outcome, WatchInstances};
use chrono::Utc;

use crate::{Agenda, MeetingRequest, Response, Settings, Timing};

use super::{EventScreen, MonthScreen, PeopleScreen};
use super::proposal::ProposalScreen;
use super::request::RequestScreen;

/// The Invites tab: events this user was invited to one by one, never those from a shared
/// calendar, meeting requests from Availability members, and time proposals waiting for this
/// user. Each row opens the event's, request's or proposal's page, where it's answered.
pub struct InvitesScreen;
impl InvitesScreen {
    /// "Meeting requests" lists the requests waiting for an answer (`RequestScreen::received`),
    /// and "Time proposals" the proposals (`ProposalScreen::received`). "Waiting for you" lists
    /// the invites not yet answered, each with a dot, and "Answered" the rest, both soonest
    /// first by their next occurrence. Events that are over are left out. It rebuilds like the
    /// month, so adding the sender as a contact shows their invites.
    pub fn root(ctx: &Context) -> Activity {
        let air = ctx.air();
        let mut sources = MonthScreen::sources(&air);
        sources.push(air.instances::<MeetingRequest>().watch_all());
        Activity::view(None, None, Some(sources), |ctx: &Context| {
            let air = ctx.air();
            let settings = Settings::open(&air);
            let agenda = Agenda::new(&air, &settings);
            let (now, zone) = (Utc::now(), Timing::device_zone());
            let mut invites = agenda.invites().into_iter()
                .filter_map(|(record, event, response)| {
                    let (date, timing) = event.upcoming(now)?;
                    Some((record, event, response, date, timing))
                })
                .collect::<Vec<_>>();
            invites.sort_by_key(|(.., timing)| timing.starts(zone));
            let (mut waiting, mut answered) = (vec![], vec![]);
            for (record, event, response, date, timing) in invites {
                let from = event.owner()
                    .map(|owner| PeopleScreen::person(ctx, &settings, owner).1)
                    .unwrap_or_default();
                let starts = timing.starts(zone);
                let when = match timing.instants() {
                    Some(_) => {
                        let time = Timing::format_short_time(starts.time());
                        format!("{}, {time}", starts.format("%a %-d %b"))
                    }
                    None => starts.format("%a %-d %b").to_string(),
                };
                let subtitle = match response {
                    Response::Pending => format!("From {from} · {when}"),
                    response => format!("From {from} · {when} · {}", response.label()),
                };
                let record = record.clone();
                let open = Action::run("Open", move |ctx: &Context| {
                    Ok(Outcome::Open(EventScreen::activity(ctx, record.clone(), date)))
                });
                let row = MonthScreen::row(event.title(), &subtitle, None, Some(open));
                match response == Response::Pending {
                    true => waiting.push(ListItem { badge: true, ..row }),
                    false => answered.push(row),
                }
            }
            let requests = RequestScreen::received(ctx, &settings);
            let proposals = ProposalScreen::received(ctx, &settings, &agenda);
            let lists = [
                (format!("Meeting requests ({})", requests.len()), requests),
                (format!("Time proposals ({})", proposals.len()), proposals),
                (format!("Waiting for you ({})", waiting.len()), waiting),
                ("Answered".to_string(), answered),
            ];
            let mut lists = lists.into_iter().filter(|(_, rows)| !rows.is_empty())
                .map(|(label, rows)| Display::data_list(label, "", rows, vec![]))
                .collect::<Vec<_>>();
            if lists.is_empty() {
                lists.push(Display::text(
                    "No invites or requests. \
                     Events people invite you to, and meeting requests, show up here.",
                ));
            }
            ("Invites".to_string(), None, lists)
        })
    }
}
