use chk::profiles::Profile;
use chk::{Context, Display, ListItem, Page, PageType, Root, Theme, Watch};
use chrono::Utc;
use ramp::prism::air::Instance;

use crate::{Agenda, EventRecord, Response, Settings, Timing};

use super::{DayScreen, EventScreen, PeopleScreen};

/// The Invites tab: events this user was invited to one by one, never those from a shared
/// calendar. Each row opens the event's page, where the invite is answered.
pub struct InvitesScreen;
impl InvitesScreen {
    /// "Waiting for you" lists the invites not yet answered, each with a dot, and "Answered"
    /// the rest, both soonest first by their next occurrence. Events that are over are left
    /// out. It rebuilds like the month, so adding the sender as a contact shows their invites.
    pub fn root(settings: Instance<Settings>) -> Root {
        Root::custom(Page::watching(
            (Watch::list::<EventRecord>(), Watch::contract(settings), Watch::list::<Profile>()),
            |ctx: &mut Context, theme: &Theme,
             (records, settings, _): (Vec<Instance<EventRecord>>, Instance<Settings>, Vec<Instance<Profile>>)| {
                // Invites never show busy times.
                let agenda = Agenda::new(ctx, records, vec![], &settings);
                let (now, zone) = (Utc::now(), Timing::device_zone());
                let width = ctx.window.area().size.0;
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
                    let title = DayScreen::fit_label(theme, width, event.title(), false);
                    let detail = EventScreen::flow(record.clone(), &settings, date);
                    let pending = response == Response::Pending;
                    let row = ListItem::plain(&title, &subtitle, None, Some(detail));
                    match pending {
                        true => waiting.push(row.with_badge(true)),
                        false => answered.push(row),
                    }
                }
                let mut lists = vec![];
                if !waiting.is_empty() {
                    let label = format!("Waiting for you ({})", waiting.len());
                    lists.push(Display::list(Some(&label), waiting, None));
                }
                if !answered.is_empty() {
                    lists.push(Display::list(Some("Answered"), answered, None));
                }
                if lists.is_empty() {
                    let empty = "No invites. Events people invite you to show up here.";
                    lists.push(Display::instructions(empty));
                }
                PageType::root("Invites", vec![], lists, None, None, None)
            },
        ))
    }
}
