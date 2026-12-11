use chk::profiles::Profile;
use chk::{
    Action, AvatarContent, AvatarPurpose, Bumper, Context, Display, Flow, Form, FormAction,
    FormComplete, FormItem, FormSubmit, Icons, ListItem, Offset, Page, PageType, State, Success,
    Theme, Watch,
};
use chrono::NaiveDate;
use ramp::prism::air::{Instance, Name};

use crate::{Event, EventMessage, EventRecord, Response, Role, Settings};

use super::{EventScreen, PeopleScreen};

/// An event's role list, and the flows that invite and remove people. Only a role that allows
/// `Attendee` (an Owner or Editor, such as the user's bot) sees Invite people and can tap someone
/// to remove them.
pub struct AttendeesScreen;
impl AttendeesScreen {
    /// The Owner comes first, marked "Owner"; everyone else follows with their answer as the
    /// subtitle: Accepted, Tentative, Pending ("Shared calendar" for someone from the Owner's
    /// People-tab defaults), then Declined, each by username. chk pops the page a second bumper
    /// button opens, so removing is a tap on the person's row instead of a bumper button. No
    /// one can tap their own row. `date` is the event page's occurrence, which Invite people
    /// can invite someone to alone.
    pub fn flow(record: Instance<EventRecord>, settings: &Instance<Settings>, date: NaiveDate) -> Flow {
        let settings = settings.clone();
        Flow::new(vec![Page::watching(
            (Watch::contract(record), Watch::list::<Profile>()),
            move |ctx: &mut Context, theme: &Theme, (record, _): (Instance<EventRecord>, Vec<Instance<Profile>>)| {
                let (event, replaced) = {
                    let state = record.pending();
                    (state.event().cloned(), state.replaced())
                };
                let gone = |message: &str| {
                    let items = vec![Display::instructions(message)];
                    PageType::display("Attendees", items, None, Bumper::None, Offset::Center)
                };
                if replaced { return gone("This event was cancelled."); }
                let Some(event) = event else { return gone("This event was deleted.") };
                let mut people = event.attendees().iter().map(|attendee| {
                    let (avatar, username) = PeopleScreen::person(ctx, &settings, attendee.name());
                    (*attendee, avatar, username)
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
                let me = ctx.air.me();
                let manage = event.allows(me, &[crate::Action::Attendee]);
                let rows = people.into_iter().map(|(attendee, avatar, username)| {
                    let (subtitle, confirm) = match attendee.role() {
                        Role::Owner => ("Owner", None),
                        _ => {
                            let name = attendee.name();
                            let confirm = (manage && name != me).then(|| {
                                Self::confirm(record.clone(), name, avatar.clone(), &username)
                            });
                            // People-tab defaults get the calendar, not an invite to answer.
                            let subtitle = match (attendee.calendar(), attendee.response()) {
                                (true, Response::Pending) => "Shared calendar",
                                (_, response) => response.label(),
                            };
                            (subtitle, confirm)
                        }
                    };
                    ListItem::avatar(avatar, &username, subtitle, None, confirm)
                }).collect();
                let mut items = vec![Display::list(None, rows, None)];
                // Reads can't be limited, so only an Owner may hold a private event.
                if manage && event.private() {
                    items.push(Display::instructions("Private events can't be shared."));
                }
                if manage { items.push(Display::instructions("Tap someone to remove them.")); }
                // On a repeating event, someone who may detach the occurrence on `date` first
                // picks it or the whole series.
                let detachable = event.recurrence().is_some()
                    && event.allows(me, &[crate::Action::Delete, crate::Action::Attendee])
                    && event.occurrence(date).is_some();
                // Opens the invite form after the scope step has closed, as the event page does.
                let open = |occurrence: Option<NaiveDate>| {
                    let (record, settings) = (record.clone(), settings.clone());
                    let event = event.clone();
                    move |ctx: &mut Context, theme: &Theme| {
                        let invite =
                            Self::invite(ctx, theme, record.clone(), &event, &settings, occurrence);
                        Flow::from_form(invite).build(ctx, theme)(ctx, theme)
                    }
                };
                let bumper = match (manage && !event.private(), detachable) {
                    (true, true) => {
                        let scope = EventScreen::scope(theme, date, open(Some(date)), open(None));
                        Bumper::custom("Invite people", Action::flow(scope))
                    }
                    (true, false) => {
                        let invite =
                            Self::invite(ctx, theme, record.clone(), &event, &settings, None);
                        Bumper::custom("Invite people", Action::flow(Flow::from_form(invite)))
                    }
                    (false, _) => Bumper::None,
                };
                PageType::display("Attendees", items, None, bumper, Offset::Start)
            },
        )])
    }

    /// Invite people: pick people this device knows (or a new contact). Each joins as a Viewer:
    /// the event is shared with them, then added to its role list. People already on it, and
    /// this user, aren't offered, and are skipped on submit. With `occurrence`, they're invited
    /// to that occurrence alone instead (see `EventRecord::detach_occurrence`).
    fn invite(
        ctx: &mut Context, theme: &Theme, mut record: Instance<EventRecord>, event: &Event,
        settings: &Instance<Settings>, occurrence: Option<NaiveDate>,
    ) -> Form {
        let me = ctx.air.me();
        let attending = event.attendees().iter().map(|attendee| attendee.name())
            .chain([me]).collect::<Vec<_>>();
        let mut known = ctx.air.instances::<Profile>().list().into_values().filter_map(|profile| {
            let (name, key) = {
                let profile = profile.pending();
                (profile.name.filter(|name| !attending.contains(name))?, profile.name())
            };
            let (avatar, username) = PeopleScreen::person(ctx, settings, name);
            Some((name, avatar, username, key))
        }).collect::<Vec<_>>();
        known.sort_by_key(|(name, ..)| *name);
        known.dedup_by_key(|(name, ..)| *name);
        let items = known.into_iter().map(|(name, avatar, username, key)| {
            (ListItem::avatar(avatar, &username, &key, None, None), name)
        }).collect();
        let already = "Already on this event.";
        let new_contact = PeopleScreen::new_contact(theme, attending, already);
        let new_contact = Action::flow(Flow::from_form(new_contact));
        let new_contact = FormAction::Custom("New contact".into(), None, Icons::Add, new_contact);
        let actions = Some(vec![new_contact]);
        let search = FormItem::search("Invite People", "people", items, actions);

        let submit = Box::new(move |ctx: &mut Context, states: &Vec<State>| {
            let [State::Search(names)] = states.as_slice() else { return FormComplete::None };
            if let Some(date) = occurrence {
                EventRecord::detach_occurrence(ctx, &mut record, date, names);
                return FormComplete::None;
            }
            let me = ctx.air.me();
            for name in names.iter().copied().filter(|name| *name != me) {
                let shareable = record.pending().event().is_some_and(|event| {
                    event.role(name).is_none() && event.visible_to(Role::Viewer)
                });
                if !shareable { continue; }
                record.share(name);
                record.send(EventMessage::AddAttendee { name, role: Role::Viewer });
            }
            FormComplete::None
        }) as Box<dyn FormSubmit>;
        let success = |states: Vec<State>| {
            let count = match states.as_slice() {
                [State::Search(names)] => names.len(),
                _ => 0,
            };
            let message = match count {
                1 => "1 person invited".to_string(),
                count => format!("{count} people invited"),
            };
            (Icons::Checkmark, message)
        };
        let success = Success::new("People Invited", success);
        Form::flow(theme, vec![search], None, Some(success), submit)
    }

    /// Asks first. Remove takes them off (see `EventRecord::remove_attendee`) and closes this
    /// page, the attendees and the event under them, back to the day screen. The
    /// event may have moved to a new instance, which the day screen shows. Cancel closes only
    /// this page.
    fn confirm(mut record: Instance<EventRecord>, name: Name, avatar: AvatarContent, username: &str) -> Flow {
        let remove = Action::custom(move |ctx: &mut Context, theme: &Theme| {
            EventRecord::remove_attendee(ctx, &mut record, name);
            EventScreen::back_by(3).run(ctx, theme)
        });
        let items = vec![
            Display::avatar(avatar, AvatarPurpose::None),
            Display::confirmation_message(&format!("Remove {username}?")),
            Display::instructions("They'll be taken off this event."),
        ];
        let bumper = Bumper::double("Remove", remove, "Cancel", Action::None);
        let page = PageType::display("Remove Someone", items, None, bumper, Offset::Center);
        Flow::new(vec![Page::Static(Box::new(page))])
    }
}
