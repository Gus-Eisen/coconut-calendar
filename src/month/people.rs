use chk::profiles::{Profile, ProfileAction};
use chk::{
    Action, ActionItem, AvatarContent, AvatarPurpose, Bumper, Context, Display, Flow, FlowBuilder,
    Form, FormAction, FormComplete, FormItem, FormSubmit, FormValidState, Icons, ListItem, Offset,
    Page, PageType, Review, Root, State, Success, TableItem, Theme, Watch,
};
use ramp::prism::air::{Instance, Name};

use std::collections::BTreeMap;

use crate::{Agenda, Busy, EventRecord, MeetingRequest, Role, Settings, SettingsMessage, Timing};

use super::{DayScreen, EventScreen};
use super::request::RequestScreen;

/// The People tab: this user's sharing defaults. Everyone on it gets every new event this user
/// creates, with their role. Removing someone, or changing them to Availability, takes them off
/// this user's upcoming events; other changes leave events already made alone. They're this
/// user's own settings, so Add Person, Rename, Change role and Remove always show. Below them,
/// "Shared with me" lists the calendars others share with this user, each shown or hidden, and
/// last, while anything is hidden or blocked, a Hidden & blocked row opens that list.
pub struct PeopleScreen;
impl PeopleScreen {
    /// This user comes first, marked "created this calendar"; their page (`me`) renames them and
    /// shares their AIR name. Everyone else follows by username. The header shows this user's
    /// AIR name as a QR code, for Add Person's New contact on another device.
    pub fn root(settings: Instance<Settings>) -> Root {
        let watch = (
            Watch::list::<EventRecord>(), Watch::list::<Busy>(), Watch::contract(settings),
            Watch::list::<Profile>(),
        );
        Root::custom(Page::watching(
            watch,
            |ctx: &mut Context, _theme: &Theme, (records, busy, settings, _)| {
                let me = ctx.air.me();
                let defaults = settings.pending().defaults().clone();
                let mut people = [(me, Role::Owner)].into_iter().chain(defaults)
                    .map(|(name, role)| {
                        let (avatar, username) = Self::person(ctx, &settings, name);
                        (name, role, avatar, username)
                    })
                    .collect::<Vec<_>>();
                people.sort_by_key(|(name, _, _, username)| (*name != me, username.clone()));
                let rows = people.into_iter().map(|(name, role, avatar, username)| {
                    let (subtitle, flow) = match name == me {
                        true => {
                            let subtitle = format!("{} · created this calendar", role.label());
                            (subtitle, Some(Self::me(settings.clone())))
                        }
                        false => {
                            (role.on_yours().to_string(), Some(Self::detail(settings.clone(), name)))
                        }
                    };
                    ListItem::avatar(avatar, &username, &subtitle, None, flow)
                }).collect();
                let layers = Agenda::new(ctx, records, busy, &settings).layers().clone();
                let mut shared = layers.into_iter().map(|(owner, role)| {
                    let (avatar, username) = Self::person(ctx, &settings, owner);
                    (owner, role, avatar, username)
                }).collect::<Vec<_>>();
                shared.sort_by_key(|(_, _, _, username)| username.clone());
                let shared = shared.into_iter().map(|(owner, role, avatar, username)| {
                    let subtitle = match settings.pending().calendar_shown(owner) {
                        true => role.on_theirs().to_string(),
                        false => format!("{} · Hidden", role.on_theirs()),
                    };
                    let flow = Self::shared(settings.clone(), owner, role);
                    ListItem::avatar(avatar, &username, &subtitle, None, Some(flow))
                }).collect::<Vec<_>>();
                // One row, only while something is hidden or blocked.
                let counts = {
                    let state = settings.pending();
                    [
                        (state.hidden_events().len(), "event", "events", "hidden"),
                        (state.hidden_senders().len(), "person", "people", "blocked"),
                    ]
                };
                let counts = counts.into_iter().filter(|(count, ..)| *count > 0)
                    .map(|(count, one, many, what)| match count {
                        1 => format!("1 {one} {what}"),
                        count => format!("{count} {many} {what}"),
                    })
                    .collect::<Vec<_>>();
                let hidden = (!counts.is_empty()).then(|| {
                    let flow = Self::hidden(settings.clone());
                    let subtitle = counts.join(" · ");
                    let row = ListItem::plain("Hidden & blocked", &subtitle, None, Some(flow));
                    Display::list(None, vec![row], None)
                });
                let add = move |ctx: &mut Context, theme: &Theme| {
                    Flow::from_form(Self::add(ctx, theme, settings.clone()))
                };
                let add = Some(("Add Person".to_string(), Box::new(add) as Box<dyn FlowBuilder>));
                let qr_code = |ctx: &mut Context, _theme: &Theme| Self::qr_code(ctx);
                let header = Some((Icons::QrCode, Box::new(qr_code) as Box<dyn FlowBuilder>));
                let mut lists = vec![Display::list(None, rows, None)];
                if !shared.is_empty() {
                    lists.push(Display::list(Some("Shared with me"), shared, None));
                }
                lists.extend(hidden);
                PageType::root("People", vec![], lists, header, add, None)
            },
        ))
    }

    /// `name`'s avatar and the name to show: this user's nickname for them, or else their
    /// username. This device's user has no nickname and shows as "{username} (you)".
    pub fn person(ctx: &mut Context, settings: &Instance<Settings>, name: Name) -> (AvatarContent, String) {
        let (avatar, username) = Self::profile(ctx, name);
        match name == ctx.air.me() {
            true => (avatar, format!("{username} (you)")),
            false => (avatar, settings.pending().nickname(name).map_or(username, str::to_string)),
        }
    }

    /// `name`'s avatar and username from their profile. Someone with no profile here shows a
    /// short form of their key instead.
    fn profile(ctx: &mut Context, name: Name) -> (AvatarContent, String) {
        let profile = match name == ctx.air.me() {
            true => Some(Profile::me(ctx)),
            false => Profile::try_from_name(ctx, name),
        };
        match profile {
            Some(profile) => {
                let profile = profile.pending();
                (profile.avatar.clone(), profile.username.clone())
            }
            None => (AvatarContent::default(), Self::key(name)),
        }
    }

    /// The start and end of `name`'s key, as chk's `Profile::name` shows it. A key is 66 hex
    /// digits, so the slices are always in range.
    fn key(name: Name) -> String {
        let key = name.to_string();
        format!("{}...{}", &key[..17], &key[key.len() - 4..])
    }

    /// One person's page: their default role, what it sees, what it can do and their AIR name.
    /// If they're removed while it's open, it says so.
    fn detail(settings: Instance<Settings>, name: Name) -> Flow {
        Flow::new(vec![Page::watching(
            (Watch::contract(settings), Watch::list::<Profile>()),
            move |ctx: &mut Context, theme: &Theme, (settings, _): (Instance<Settings>, Vec<Instance<Profile>>)| {
                let Some(role) = settings.pending().defaults().get(&name).copied() else {
                    let gone = vec![Display::instructions("They're no longer in People.")];
                    return PageType::display("Person", gone, None, Bumper::None, Offset::Center);
                };
                let (avatar, username) = Self::person(ctx, &settings, name);
                let width = ctx.window.area().size.0;
                let rows = [
                    ("Their role", role.label()), ("Sees", role.visibility().label()),
                    ("Can", role.abilities()),
                ]
                    .map(|(label, value)| {
                        TableItem::new(label, &DayScreen::fit_label(theme, width, value, true))
                    })
                    .to_vec();
                let change = Self::change_role(theme, settings.clone(), name, role);
                let change = Flow::from_form(change);
                let (_, original) = Self::profile(ctx, name);
                let rename = Self::rename(theme, settings.clone(), name, &username, original);
                let rename = Flow::from_form(rename);
                let remove = Self::remove(settings.clone(), name, avatar.clone(), &username);
                let actions = vec![
                    ActionItem::new(Action::flow(rename), "Rename", Icons::Edit),
                    ActionItem::new(Action::flow(change), "Change role", Icons::Edit),
                    ActionItem::new(Action::flow(remove), "Remove", Icons::Delete),
                ];
                let items = vec![
                    Display::avatar(avatar, AvatarPurpose::None),
                    Display::table("Access", rows, Some(actions)),
                    Self::air_name(name, None),
                    Display::instructions(Self::sharing(role)),
                ];
                PageType::display(&username, items, None, Bumper::None, Offset::Start)
            },
        )])
    }

    /// This user's own page. Their name here is their chk profile's username, never a nickname,
    /// so Rename changes the profile (`rename_me`). Their AIR name gets Display QR Code too, for
    /// others to add them.
    fn me(settings: Instance<Settings>) -> Flow {
        Flow::new(vec![Page::watching(
            (Watch::contract(settings), Watch::list::<Profile>()),
            move |ctx: &mut Context, theme: &Theme, _: (Instance<Settings>, Vec<Instance<Profile>>)| {
                let me = ctx.air.me();
                let (avatar, username) = Self::profile(ctx, me);
                let rows = vec![
                    TableItem::new("Your role", Role::Owner.label()),
                    TableItem::new("Calendar", "Created by you"),
                ];
                let rename = Flow::from_form(Self::rename_me(theme, &username));
                let rename = vec![ActionItem::new(Action::flow(rename), "Rename", Icons::Edit)];
                let items = vec![
                    Display::avatar(avatar, AvatarPurpose::None),
                    Display::table("You", rows, Some(rename)),
                    Self::air_name(me, Some(Self::qr_code(ctx))),
                    Display::instructions(
                        "Give your AirName to someone so they can add you on Coconut.",
                    ),
                ];
                PageType::display(&username, items, None, Bumper::None, Offset::Start)
            },
        )])
    }

    /// One calendar shared with this user: their `role` on it, whether its events show in the
    /// month and day lists, and the owner's AIR name. It starts hidden. With Availability, what
    /// shows is the owner's busy times, and this user can propose a meeting to them
    /// (`RequestScreen::form`) and sees their requests to them. Block asks first (`block`).
    fn shared(settings: Instance<Settings>, owner: Name, role: Role) -> Flow {
        let watch =
            (Watch::contract(settings), Watch::list::<Profile>(), Watch::list::<MeetingRequest>());
        Flow::new(vec![Page::watching(
            watch,
            move |ctx: &mut Context, theme: &Theme, (settings, _, requests)| {
                let (avatar, username) = Self::person(ctx, &settings, owner);
                let shown = settings.pending().calendar_shown(owner);
                let width = ctx.window.area().size.0;
                let rows = [("Role on their events", role.label()), ("Events", Self::shown(shown))]
                    .map(|(label, value)| {
                        TableItem::new(label, &DayScreen::fit_label(theme, width, value, true))
                    })
                    .to_vec();
                let (label, icon, message) = match shown {
                    true => ("Hide", Icons::Close, SettingsMessage::HideCalendar { owner }),
                    false => ("Show", Icons::Check, SettingsMessage::ShowCalendar { owner }),
                };
                let mut toggling = settings.clone();
                let toggle = Action::custom(move |_ctx: &mut Context, _theme: &Theme| {
                    toggling.send(message.clone());
                });
                let blocking = settings.clone();
                let block = Action::custom(move |ctx: &mut Context, theme: &Theme| {
                    Self::block(ctx, blocking.clone(), owner).build(ctx, theme)(ctx, theme)
                });
                let actions = vec![
                    ActionItem::new(toggle, label, icon),
                    ActionItem::new(block, "Block", Icons::Block),
                ];
                let instructions = match (role, shown) {
                    (Role::Availability, true) => {
                        "Turn it off to hide when they're busy from your calendar."
                    }
                    (Role::Availability, false) => {
                        "Turn it on to see when they're busy in your calendar."
                    }
                    _ => {
                        "Turn it on to see their events in your calendar. \
                         Your role comes from the events they've shared with you."
                    }
                };
                let availability = role == Role::Availability;
                let sent =
                    availability.then(|| RequestScreen::sent(ctx, theme, &requests, owner)).flatten();
                let items = [
                    Some(Display::avatar(avatar, AvatarPurpose::None)),
                    Some(Display::table("Calendar", rows, Some(actions))), sent,
                    Some(Self::air_name(owner, None)),
                    Some(Display::instructions(instructions)),
                ];
                let items = items.into_iter().flatten().collect();
                let propose = {
                    let settings = settings.clone();
                    Action::custom(move |ctx: &mut Context, theme: &Theme| {
                        let form = RequestScreen::form(ctx, theme, &settings, owner);
                        Flow::from_form(form).build(ctx, theme)(ctx, theme)
                    })
                };
                let bumper = match availability {
                    true => Bumper::custom("Propose a Meeting", propose),
                    false => Bumper::None,
                };
                PageType::display(&username, items, None, bumper, Offset::Start)
            },
        )])
    }

    /// Asks first. Block adds `name` to this user's hide list (`Settings::hidden`): the events
    /// they made, their meeting requests and their busy times are hidden. Then it closes this
    /// page and the one under it (their Shared with me page, or an event's detail page). Cancel
    /// closes only this page. Hidden & blocked lists them, to unblock them.
    pub fn block(ctx: &mut Context, mut settings: Instance<Settings>, name: Name) -> Flow {
        let (avatar, username) = Self::person(ctx, &settings, name);
        let block = Action::custom(move |ctx: &mut Context, theme: &Theme| {
            settings.send(SettingsMessage::HideSender { name });
            EventScreen::back_by(2).run(ctx, theme);
        });
        let items = vec![
            Display::avatar(avatar, AvatarPurpose::None),
            Display::confirmation_message(&format!("Block {username}?")),
            Display::instructions(
                "All events and meeting requests from them will be hidden, and so will their \
                 busy times. You can unblock them in People, under Hidden & blocked.",
            ),
        ];
        let bumper = Bumper::double("Block", block, "Cancel", Action::None);
        let page = PageType::display("Block", items, None, bumper, Offset::Center);
        Flow::new(vec![Page::Static(Box::new(page))])
    }

    /// Hidden & blocked, opened from People: the events this user hid, each with its title and
    /// time if it's still held here (else a short form of its id), and the people they blocked,
    /// each with Unhide or Unblock. It lists only what's still hidden.
    fn hidden(settings: Instance<Settings>) -> Flow {
        let watch =
            (Watch::contract(settings), Watch::list::<EventRecord>(), Watch::list::<Profile>());
        Flow::new(vec![Page::watching(
            watch,
            move |ctx: &mut Context, theme: &Theme, (settings, records, _)| {
                let (events, senders) = {
                    let state = settings.pending();
                    (state.hidden_events().clone(), state.hidden_senders().clone())
                };
                let (width, zone) = (ctx.window.area().size.0, Timing::device_zone());
                let fit = |value: &str| DayScreen::fit_label(theme, width, value, true);
                let events = events.into_iter().map(|instance| {
                    let event = records.iter().find(|record| record.id() == instance)
                        .and_then(|record| record.pending().event().cloned());
                    let rows = match event {
                        Some(event) => vec![
                            TableItem::new("Title", &fit(event.title())),
                            TableItem::new("Time", &fit(&EventScreen::when(event.timing(), zone))),
                        ],
                        None => {
                            let id = instance.to_string().chars().take(8).collect::<String>();
                            vec![TableItem::new("Event", &format!("{id}…"))]
                        }
                    };
                    let mut unhiding = settings.clone();
                    let unhide = Action::custom(move |_ctx: &mut Context, _theme: &Theme| {
                        unhiding.send(SettingsMessage::UnhideEvent { instance });
                    });
                    let unhide = vec![ActionItem::new(unhide, "Unhide", Icons::Check)];
                    Display::table("Hidden event", rows, Some(unhide))
                }).collect::<Vec<_>>();
                let senders = senders.into_iter().map(|name| {
                    let username = Self::person(ctx, &settings, name).1;
                    let rows = vec![TableItem::new("Person", &fit(&username))];
                    let mut unblocking = settings.clone();
                    let unblock = Action::custom(move |_ctx: &mut Context, _theme: &Theme| {
                        unblocking.send(SettingsMessage::UnhideSender { name });
                    });
                    let unblock = vec![ActionItem::new(unblock, "Unblock", Icons::Unblock)];
                    Display::table("Blocked", rows, Some(unblock))
                }).collect::<Vec<_>>();
                let mut items = [events, senders].into_iter().flatten().collect::<Vec<_>>();
                let offset = match items.is_empty() {
                    true => {
                        items.push(Display::instructions("Nothing is hidden or blocked."));
                        Offset::Center
                    }
                    false => Offset::Start,
                };
                PageType::display("Hidden & blocked", items, None, Bumper::None, offset)
            },
        )])
    }

    /// `name`'s whole AIR name, so a person page shows who they really are whatever they're
    /// called here. A tap on Copy copies it, as on chk's own profile page. With `qr_code`, a
    /// Display QR Code action opens it.
    fn air_name(name: Name, qr_code: Option<Flow>) -> Display {
        let name = name.to_string();
        let copy = ActionItem::new_with_active(Action::copy(&name), "Copy", "Copied", Icons::Copy);
        let qr_code = qr_code.map(|flow| {
            ActionItem::new(Action::flow(flow), "Display QR Code", Icons::QrCode)
        });
        Display::cta("AirName", None, &name, [Some(copy), qr_code].into_iter().flatten().collect())
    }

    /// This user's AIR name as a QR code, for Add Person's New contact on another device. The
    /// People header and this user's own page both open it.
    fn qr_code(ctx: &mut Context) -> Flow {
        let page = PageType::display_qr_code(
            "My AirName", &ctx.air.me().to_string(), "Scan to add me on Coconut.",
            ctx.window.is_mobile,
        );
        Flow::new(vec![Page::Static(Box::new(page))])
    }

    fn shown(shown: bool) -> &'static str { if shown { "Shown" } else { "Hidden" } }

    /// What a default role means for sharing. Availability gets this user's busy times (`Busy`),
    /// never events, and can send meeting requests. Other roles get every new event; a bot
    /// added as a default is no different: it gets only events made after it's added.
    fn sharing(role: Role) -> &'static str {
        match role {
            Role::Availability => {
                "They see when you're busy, but no titles or details. \
                 Their meeting requests show in Invites."
            }
            _ => "They'll get every new event you create, with this role.",
        }
    }

    /// Add Person: pick people this device knows (or a new contact), then a role, then Review
    /// and Success. People already in People aren't offered, and are skipped on submit. Events
    /// that already exist aren't shared with them.
    fn add(ctx: &mut Context, theme: &Theme, mut settings: Instance<Settings>) -> Form {
        let me = ctx.air.me();
        let members = settings.pending().defaults().keys().copied().chain([me])
            .collect::<Vec<_>>();
        let mut known = ctx.air.instances::<Profile>().list().into_values().filter_map(|profile| {
            let (name, key) = {
                let profile = profile.pending();
                (profile.name.filter(|name| !members.contains(name))?, profile.name())
            };
            let (avatar, username) = Self::person(ctx, &settings, name);
            Some((name, avatar, username, key))
        }).collect::<Vec<_>>();
        known.sort_by_key(|(name, ..)| *name);
        known.dedup_by_key(|(name, ..)| *name);
        let items = known.iter().map(|(name, avatar, username, key)| {
            (ListItem::avatar(avatar.clone(), username, key, None, None), *name)
        }).collect();
        // The review and success pages get no `Context`, so they read usernames from here. A
        // new contact isn't in it and shows as a short key.
        let usernames = known.into_iter().map(|(name, _, username, _)| (name, username))
            .collect::<BTreeMap<_, _>>();
        let username = move |name: &Name| {
            usernames.get(name).cloned().unwrap_or_else(|| Self::key(*name))
        };

        let already = "Already in People.";
        let new_contact = Self::new_contact(theme, members, already);
        let new_contact = Action::flow(Flow::from_form(new_contact));
        let new_contact = FormAction::Custom("New contact".into(), None, Icons::Add, new_contact);
        let search = FormItem::search("Add Person", "people", items, Some(vec![new_contact]));
        let roles = Role::options().map(|role| (role.label(), role.description())).to_vec();
        let inputs = vec![search, FormItem::enumerator("Role", roles)];

        let submit = Box::new(move |ctx: &mut Context, states: &Vec<State>| {
            let [State::Search(names), State::Enumerator(index)] = states.as_slice() else {
                unreachable!()
            };
            let role = Role::options()[*index];
            let busy = (role == Role::Availability).then(|| Busy::current(ctx));
            for name in names.iter().copied().filter(|name| *name != ctx.air.me()) {
                if !settings.pending().defaults().contains_key(&name) {
                    settings.send(SettingsMessage::SetDefault { name, role });
                    if let Some(busy) = &busy { busy.share(name); }
                }
            }
            FormComplete::None
        }) as Box<dyn FormSubmit>;
        let review_username = username.clone();
        let review = move |states: &Vec<State>| {
            let [State::Search(names), State::Enumerator(index)] = states.as_slice() else {
                unreachable!()
            };
            let role = Role::options()[*index];
            let rows = names.iter().map(|name| TableItem::new("Person", &review_username(name)))
                .chain([TableItem::new("Role", role.label())])
                .collect();
            vec![
                Display::table("New person", rows, None),
                Display::instructions(Self::sharing(role)),
            ]
        };
        let success = move |states: Vec<State>| {
            let [State::Search(names), State::Enumerator(index)] = states.as_slice() else {
                unreachable!()
            };
            let role = Role::options()[*index].label();
            let message = match names.as_slice() {
                [name] => format!("{} added as {role}", username(name)),
                names => format!("{} people added as {role}", names.len()),
            };
            (Icons::Checkmark, message)
        };
        let success = Success::new("Person Added", success);
        Form::flow(theme, inputs, Some(Review::new("Review", review)), Some(success), submit)
    }

    /// Paste or scan someone's AIR name. It makes them a profile on this device and selects
    /// them in the search, as chk's group "Add members" does. Anyone in `members` is refused
    /// with the message `already`.
    pub fn new_contact(theme: &Theme, members: Vec<Name>, already: &'static str) -> Form {
        let submit = Box::new(|ctx: &mut Context, states: &Vec<State>| {
            let [State::Text(value)] = states.as_slice() else { unreachable!() };
            let Ok(name) = value.trim().parse::<Name>() else { return FormComplete::None };
            Profile::from_name(ctx, name);
            FormComplete::Return(Box::new(move |ctx: &mut Context, theme: &Theme| {
                Action::choose_search(name).get()(ctx, theme)
            }))
        }) as Box<dyn FormSubmit>;
        let actions = vec![FormAction::Paste, FormAction::scan_qr_code("Scan a profile QR code")];
        let name = FormItem::text(
            "New contact", "AIR name", Some(actions),
            move |_ctx: &mut Context, value: String| match value.trim().parse::<Name>() {
                Ok(name) if members.contains(&name) => {
                    FormValidState::InvalidWithData(already.into())
                }
                Ok(_) => FormValidState::Valid,
                Err(_) => FormValidState::InvalidWithData("Enter a valid AIR name.".into()),
            },
        );
        Form::flow(theme, vec![name], None, None, submit)
    }

    /// chk selects the first option, so put the current role there on this form. Becoming
    /// Availability takes them off this user's upcoming events (`EventRecord::stop_sharing`)
    /// and shares this user's busy times with them; leaving it re-keys them (`Busy::rekey`), so
    /// they stop getting updates. Other changes leave existing events alone.
    fn change_role(theme: &Theme, mut settings: Instance<Settings>, name: Name, current: Role) -> Form {
        let roles = std::iter::once(current)
            .chain(Role::options().into_iter().filter(|role| *role != current))
            .collect::<Vec<_>>();
        let options = roles.iter().map(|role| (role.label(), role.description())).collect();
        let input = FormItem::enumerator("Change Role", options);
        let review_roles = roles.clone();
        let review = move |states: &Vec<State>| {
            let [State::Enumerator(index)] = states.as_slice() else { return vec![] };
            let Some(role) = review_roles.get(*index).copied() else { return vec![] };
            let rows = vec![
                TableItem::new("Current", current.label()), TableItem::new("New", role.label()),
            ];
            let note = match role {
                _ if role == current => "Their role stays the same.",
                Role::Availability => {
                    "They'll be taken off every upcoming event you manage and will see only \
                     when you're busy. Past events stay as they are."
                }
                _ => {
                    "Events they already have stay as they are. \
                     They'll get every new event you create, with this role."
                }
            };
            vec![Display::table("Role", rows, None), Display::instructions(note)]
        };
        let submit = Box::new(move |ctx: &mut Context, states: &Vec<State>| {
            let [State::Enumerator(index)] = states.as_slice() else { unreachable!() };
            let role = roles[*index];
            if role != current && settings.pending().defaults().contains_key(&name) {
                if role == Role::Availability { EventRecord::stop_sharing(ctx, name); }
                settings.send(SettingsMessage::SetDefault { name, role });
                if role == Role::Availability { Busy::current(ctx).share(name); }
                if current == Role::Availability { Busy::rekey(ctx, &settings); }
            }
            EventScreen::back()
        }) as Box<dyn FormSubmit>;
        let review = Some(Review::new("Change Role Review", review));
        Form::flow(theme, vec![input], review, None, submit)
    }

    /// Starts with `current`, the name shown now. Saving `original` (their username) or nothing
    /// clears the nickname; saving `current` again sends nothing.
    fn rename(theme: &Theme, mut settings: Instance<Settings>, name: Name, current: &str, original: String) -> Form {
        let current = current.to_string();
        let input = FormItem::text_with_preset(
            "Rename", &current, None, |_ctx: &mut Context, _value: String| FormValidState::Valid,
        );
        let submit = Box::new(move |_ctx: &mut Context, states: &Vec<State>| {
            let [State::Text(nickname)] = states.as_slice() else { return EventScreen::back() };
            let nickname = nickname.trim();
            if nickname != current && settings.pending().defaults().contains_key(&name) {
                settings.send(match nickname == original {
                    true => SettingsMessage::ClearNickname { name },
                    false => SettingsMessage::SetNickname { name, nickname: nickname.to_string() },
                });
            }
            EventScreen::back()
        }) as Box<dyn FormSubmit>;
        Form::flow(theme, vec![input], None, None, submit)
    }

    /// Starts with `current`, this user's username. Saving a new name sends it to their chk
    /// profile; saving `current` again sends nothing. An empty name is refused here, as chk's
    /// own profile page does, since the profile itself accepts any string.
    fn rename_me(theme: &Theme, current: &str) -> Form {
        let current = current.to_string();
        let input = FormItem::text_with_preset(
            "Rename", &current, None,
            |_ctx: &mut Context, value: String| match value.trim().is_empty() {
                true => FormValidState::InvalidWithData("Name cannot be empty.".into()),
                false => FormValidState::Valid,
            },
        );
        let submit = Box::new(move |ctx: &mut Context, states: &Vec<State>| {
            let [State::Text(username)] = states.as_slice() else { return EventScreen::back() };
            let username = username.trim();
            if username != current {
                Profile::me(ctx).send(ProfileAction::ChangeUsername(username.to_string()));
            }
            EventScreen::back()
        }) as Box<dyn FormSubmit>;
        Form::flow(theme, vec![input], None, None, submit)
    }

    /// Asks first. Remove takes them off this user's upcoming events (`EventRecord::stop_sharing`)
    /// before it takes them out of People, then closes this page and the person's page under it
    /// and shows how many events changed. Cancel closes only this page. Removing someone with
    /// the Availability role re-keys this user's busy times (`Busy::rekey`), so they stop
    /// getting updates.
    fn remove(mut settings: Instance<Settings>, name: Name, avatar: AvatarContent, username: &str) -> Flow {
        let (done, removed) = (avatar.clone(), format!("{username} removed from People."));
        let remove = Action::custom(move |ctx: &mut Context, theme: &Theme| {
            let count = EventRecord::stop_sharing(ctx, name);
            let role = settings.pending().defaults().get(&name).copied();
            settings.send(SettingsMessage::RemoveDefault { name });
            if role == Some(Role::Availability) { Busy::rekey(ctx, &settings); }
            let events = match count {
                0 => "They weren't on any of your upcoming events.".to_string(),
                1 => "Taken off 1 upcoming event. Past events stay as they are.".to_string(),
                count => format!("Taken off {count} upcoming events. Past events stay as they are."),
            };
            let items = vec![
                Display::avatar(done.clone(), AvatarPurpose::None),
                Display::confirmation_message(&removed), Display::instructions(&events),
            ];
            let page =
                PageType::display("Person Removed", items, None, Bumper::Done, Offset::Center);
            let flow = Flow::new(vec![Page::Static(Box::new(page))]);
            FormComplete::Return(Box::new(move |ctx: &mut Context, theme: &Theme| {
                let flow = flow.clone();
                FormComplete::Return(Box::new(move |ctx: &mut Context, theme: &Theme| {
                    flow.clone().build(ctx, theme)(ctx, theme)
                })).run(ctx, theme)
            })).run(ctx, theme)
        });
        let items = vec![
            Display::avatar(avatar, AvatarPurpose::None),
            Display::confirmation_message(&format!("Remove {username}?")),
            Display::instructions(
                "They'll be removed from People and taken off every upcoming event you manage. \
                 Past events stay as they are.",
            ),
        ];
        let bumper = Bumper::double("Remove", remove, "Cancel", Action::None);
        let page = PageType::display("Remove Person", items, None, bumper, Offset::Center);
        Flow::new(vec![Page::Static(Box::new(page))])
    }
}
