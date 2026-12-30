use chk::{Action, Activity, Context, Display, Get, Outcome, Value};
use chk::air::{Air, Instance, Name};
use chk::profile::Profile;
use chrono::NaiveDate;

use std::rc::Rc;

use crate::{Attendee, Event, EventMessage, EventRecord, Response, Role, Settings};

use super::detail::ActionFn;
use super::{EventScreen, MonthScreen, PeopleScreen};

/// An event's role list, and the flows that invite and remove people. Only a role that allows
/// `Attendee` (an Owner or Editor, such as the user's bot) sees Invite people and can tap someone
/// to remove them.
pub struct AttendeesScreen;
impl AttendeesScreen {
    /// The Owner comes first, marked "Owner"; everyone else follows with their answer as the
    /// subtitle: Accepted, Tentative, Pending ("Shared calendar" for someone from the Owner's
    /// People-tab defaults), then Declined, each by username. Removing is a tap on the person's
    /// row. No one can tap their own row. `date` is the event page's occurrence, which Invite
    /// people can invite someone to alone. chk fixes Invite people when the page opens, so it
    /// shows by this user's role then; opening and finishing it check the role again.
    pub fn activity(ctx: &Context, record: Instance<EventRecord>, date: NaiveDate) -> Activity {
        let (air, inviting) = (ctx.air(), record.clone());
        let manage = record.pending().event()
            .is_some_and(|event| event.allows(air.me(), &[crate::Action::Attendee]));
        let invite = manage.then(|| {
            Action::run("Invite people", move |ctx: &Context| Self::open(ctx, &inviting, date))
        });
        Activity::view(invite, None, Some(MonthScreen::sources(&air)), move |ctx: &Context| {
            let (event, replaced) = {
                let state = record.pending();
                (state.event().cloned(), state.replaced())
            };
            let gone = |message: &str| ("Attendees".to_string(), None, vec![Display::text(message)]);
            if replaced { return gone("This event was cancelled."); }
            let Some(event) = event else { return gone("This event was deleted.") };
            let (me, settings) = (ctx.air().me(), Settings::open(&ctx.air()));
            let mut people = event.attendees().iter().map(|attendee| {
                let (profile, username) = PeopleScreen::person(ctx, &settings, attendee.name());
                (*attendee, profile, username)
            }).collect::<Vec<_>>();
            people.sort_by_key(|(attendee, _, username)| {
                let rank = match (attendee.role(), attendee.response()) {
                    (Role::Owner, _) => 0,
                    (_, Response::Accepted) => 1,
                    (_, Response::Tentative) => 2,
                    (_, Response::Pending) => 3,
                    (_, Response::Declined) => 4,
                };
                (rank, username.clone())
            });
            let manage = event.allows(me, &[crate::Action::Attendee]);
            let rows = people.into_iter().map(|(attendee, profile, username)| {
                let name = attendee.name();
                let (subtitle, confirm) = match attendee.role() {
                    Role::Owner => ("Owner", None),
                    _ => {
                        let confirm = (manage && name != me).then(|| {
                            let image = profile.as_ref().and_then(Profile::avatar_image);
                            let avatar = Display::avatar(image, "profile", None);
                            let confirm = Self::confirm(record.clone(), name, avatar, &username);
                            Action::open("Remove", "delete", confirm)
                        });
                        // People-tab defaults get the calendar, not an invite to answer.
                        let subtitle = match (attendee.calendar(), attendee.response()) {
                            (true, Response::Pending) => "Shared calendar",
                            (_, response) => response.label(),
                        };
                        (subtitle, confirm)
                    }
                };
                PeopleScreen::row(name, profile.is_some(), &username, subtitle, confirm)
            }).collect();
            let mut displays = vec![Display::list(rows, None)];
            if manage { displays.push(Display::text("Tap someone to remove them.")); }
            ("Attendees".to_string(), None, displays)
        })
    }

    /// Invite people for the event as it is now. On a repeating event, someone who may detach
    /// the occurrence on `date` first picks it or the whole series.
    fn open(ctx: &Context, record: &Instance<EventRecord>, date: NaiveDate) -> Result<Outcome, String> {
        let event = Self::managed(&ctx.air(), record)?;
        let detachable = event.recurrence().is_some()
            && event.allows(ctx.air().me(), &[crate::Action::Delete, crate::Action::Attendee])
            && event.occurrence(date).is_some();
        let invite = |occurrence: Option<NaiveDate>| {
            let record = record.clone();
            Rc::new(move |ctx: &Context| {
                Ok(Outcome::Open(Self::invite(ctx, record.clone(), occurrence)))
            }) as ActionFn
        };
        Ok(Outcome::Open(match detachable {
            true => EventScreen::which(date, invite(Some(date)), None, invite(None)),
            false => Self::invite(ctx, record.clone(), None),
        }))
    }

    /// Invite people: pick contacts (or a new contact). Each joins as a Viewer: the event is
    /// shared with them, then added to its role list. People already on it, and this user,
    /// aren't offered, and are skipped on submit. With `occurrence`, they're invited to that
    /// occurrence alone instead (see `EventRecord::detach_occurrence`). A private event can be
    /// shared this way: it's hidden only from people who get the Owner's calendar.
    fn invite(ctx: &Context, record: Instance<EventRecord>, occurrence: Option<NaiveDate>) -> Activity {
        let me = ctx.air().me();
        let attending = record.pending().event().into_iter()
            .flat_map(|event| event.attendees().iter().map(Attendee::name))
            .chain([me]).collect::<Vec<_>>();
        let new_contact = PeopleScreen::new_contact(attending.clone(), "Already on this event.");
        let new_contact = Action::open("New contact", "add", new_contact);
        let contacts = Profile::selectable_contacts(ctx, &attending);
        let search = Get::select("Invite People", contacts, 1.., vec![new_contact]);
        Activity::collect("Invite People", vec![search], None, move |ctx: &Context, values: &[Value]| {
            let (air, names) = (ctx.air(), Profile::selected(ctx, values[0].select()));
            let series = Self::managed(&air, &record)?;
            let mut record = record.clone();
            let mut invited = vec![];
            match occurrence {
                Some(date) => {
                    let single = EventRecord::detach_occurrence(&air, &mut record, date, &names);
                    let single = single.and_then(|single| single.pending().event().cloned());
                    if let Some(single) = single {
                        invited = names.iter().copied()
                            .filter(|name| series.role(*name).is_none() && single.role(*name).is_some())
                            .collect();
                    }
                }
                None => {
                    for name in names.iter().copied().filter(|name| *name != air.me()) {
                        let shareable = record.pending().event().is_some_and(|event| {
                            event.role(name).is_none()
                                && event.may_hold(&Attendee::invited(name, Role::Viewer))
                        });
                        if !shareable { continue; }
                        record.share(name);
                        record.send(EventMessage::AddAttendee { name, role: Role::Viewer });
                        invited.push(name);
                    }
                }
            }
            PeopleScreen::share_profile(ctx, &invited);
            let message = match names.len() {
                1 => "1 person invited".to_string(),
                count => format!("{count} people invited"),
            };
            Ok(EventScreen::done("People Invited", &message))
        })
    }

    /// The event as it is now, if this user's role on it still allows inviting: chk fixes
    /// Invite people when the attendees page opens, and inviting shares the event.
    fn managed(air: &Air, record: &Instance<EventRecord>) -> Result<Event, String> {
        let event = record.pending().event().cloned()
            .ok_or_else(|| "This event was deleted.".to_string())?;
        match event.allows(air.me(), &[crate::Action::Attendee]) {
            true => Ok(event),
            false => Err("You can no longer invite people to this event.".to_string()),
        }
    }

    /// Asks first. Remove takes them off (see `EventRecord::remove_attendee`) and closes this
    /// page, the attendees and the event under them, back to the day screen. The event may have
    /// moved to a new instance, which the day screen shows.
    fn confirm(record: Instance<EventRecord>, name: Name, avatar: Display, username: &str) -> Activity {
        let remove = Action::run("Remove", move |ctx: &Context| {
            EventRecord::remove_attendee(&ctx.air(), &mut record.clone(), name);
            Ok(Outcome::Back(3))
        });
        let displays = vec![
            avatar, Display::text(format!("Remove {username}?")),
            Display::text("They'll be taken off this event."),
        ];
        EventScreen::confirm("Remove Someone", displays, remove)
    }
}
