use chk::{Action, Activity, Context, Display, Get, Item, ListItem, Outcome, Tone, Value, Visual};
use chk::air::{Id, Instance, Name, WatchInstances};
use chk::profile::{Block, Profile, ProfileAction, ProfileVisibility, PublicProfile};

use std::collections::BTreeSet;
use std::rc::Rc;

use crate::{Agenda, Busy, EventRecord, MeetingRequest, Role, Settings, SettingsMessage, Timing};

use super::{EventScreen, MonthScreen};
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
    pub fn root(ctx: &Context) -> Activity {
        let add = Action::run("Add Person", |ctx: &Context| Ok(Outcome::Open(Self::add(ctx))));
        let qr_code = Action::run("My AirName", |ctx: &Context| Ok(Outcome::Open(Self::qr_code(ctx))));
        let sources = MonthScreen::sources(&ctx.air());
        Activity::view(Some(add), None, Some(sources), move |ctx: &Context| {
            let air = ctx.air();
            let (me, settings) = (air.me(), Settings::open(&air));
            let defaults = settings.pending().defaults().clone();
            let mut people = [(me, Role::Owner)].into_iter().chain(defaults).map(|(name, role)| {
                let (profile, username) = Self::person(ctx, &settings, name);
                (name, role, profile.is_some(), username)
            }).collect::<Vec<_>>();
            people.sort_by_key(|(name, _, _, username)| (*name != me, username.clone()));
            let rows = people.into_iter().map(|(name, role, known, username)| {
                let (subtitle, open) = match name == me {
                    true => {
                        let open = Action::run("Open", |ctx: &Context| Ok(Outcome::Open(Self::me(ctx))));
                        (format!("{} · created this calendar", role.label()), open)
                    }
                    false => {
                        let open = Action::run("Open", move |ctx: &Context| {
                            Ok(Outcome::Open(Self::detail(ctx, name)))
                        });
                        (role.on_yours().to_string(), open)
                    }
                };
                Self::row(name, known, &username, &subtitle, Some(open))
            }).collect();
            let layers = Agenda::new(&air, &settings).layers().clone();
            let mut shared = layers.into_iter().map(|(owner, role)| {
                let (profile, username) = Self::person(ctx, &settings, owner);
                (owner, role, profile.is_some(), username)
            }).collect::<Vec<_>>();
            shared.sort_by_key(|(_, _, _, username)| username.clone());
            let shared = shared.into_iter().map(|(owner, role, known, username)| {
                let subtitle = match settings.pending().calendar_shown(owner) {
                    true => role.on_theirs().to_string(),
                    false => format!("{} · Hidden", role.on_theirs()),
                };
                let open = Action::run("Open", move |ctx: &Context| {
                    Ok(Outcome::Open(Self::shared(ctx, owner, role)))
                });
                Self::row(owner, known, &username, &subtitle, Some(open))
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
                let open = Action::run("Open", |ctx: &Context| Ok(Outcome::Open(Self::hidden(ctx))));
                let row = MonthScreen::row("Hidden & blocked", &counts.join(" · "), None, Some(open));
                Display::list(vec![row], None)
            });
            let mut lists = vec![Display::list(rows, None)];
            if !shared.is_empty() {
                lists.push(Display::data_list("Shared with me", "", shared, vec![]));
            }
            lists.extend(hidden);
            ("People".to_string(), Some(("qr_code".into(), qr_code.clone(), false)), lists)
        })
    }

    /// `name`'s profile, if this device has one, and the name to show: this user's nickname
    /// for them, or else their username. This device's user has no nickname and shows as
    /// "{username} (you)". Someone with no profile here shows a short form of their key.
    pub fn person(ctx: &Context, settings: &Instance<Settings>, name: Name) -> (Option<Profile>, String) {
        let profile = Self::profile(ctx, name);
        let username = Self::username(profile.as_ref(), name);
        match name == ctx.air().me() {
            true => (profile, format!("{username} (you)")),
            false => {
                let nickname = settings.pending().nickname(name).map(str::to_string);
                (profile, nickname.unwrap_or(username))
            }
        }
    }

    /// Shares this user's public profile, with its real username, with `names`: people this user
    /// just explicitly gave a role or an invite to, so they see the username instead of a
    /// random local alias. It sends nothing for a private profile, this user, or anyone this
    /// user blocked or hid, and makes this user's public profile only if someone is left. Their
    /// nicknames and settings are untouched. Callers pass only who really got access.
    pub fn share_profile(ctx: &Context, names: &[Name]) {
        if ctx.accounts.visibility() != ProfileVisibility::Public { return; }
        let air = ctx.air();
        let settings = Settings::open(&air);
        let names = names.iter().copied().filter(|name| {
            *name != air.me() && !settings.pending().hidden_senders().contains(name)
                && !Block::blocked(&air, air.me(), *name)
        }).collect::<BTreeSet<_>>();
        if names.is_empty() { return; }
        let profile = PublicProfile::own(&air);
        for name in names { profile.share(name); }
    }

    /// A person's row. Only someone with a profile here gets chk's avatar for them: drawing it
    /// makes a profile for anyone without one, which would make them a contact.
    pub fn row(name: Name, known: bool, title: &str, subtitle: &str, action: Option<Action>) -> ListItem {
        let visual = match known {
            true => Visual::Identity(name),
            false => Visual::Icon("profile".into()),
        };
        let row = MonthScreen::row(title, subtitle, None, action);
        ListItem { id: Id::hash(&name), visual: Some(visual), ..row }
    }

    /// `profile`'s username, or a short form of `name`'s key without one.
    fn username(profile: Option<&Profile>, name: Name) -> String {
        profile.map_or_else(|| Profile::short_name(name), |profile| profile.username.clone())
    }

    /// `name`'s profile, without making one: chk's own lookups make a private profile for
    /// anyone who has none, and a profile makes them a contact (`Agenda::new`).
    fn profile(ctx: &Context, name: Name) -> Option<Profile> {
        let air = ctx.air();
        if name == air.me() { return Some(Profile::me(ctx)); }
        let known = PublicProfile::lookup(&air, name).is_some()
            || air.instances::<Profile>().list().values().any(|profile| profile.pending().name == name);
        known.then(|| Profile::for_air(&air, name))
    }

    /// `name`'s avatar, or the profile icon.
    fn avatar(profile: Option<&Profile>) -> Display {
        Display::avatar(profile.and_then(Profile::avatar_image), "profile", None)
    }

    /// One person's page: their default role, what it sees, what it can do and their AIR name.
    /// If they're removed while it's open, it says so.
    fn detail(ctx: &Context, name: Name) -> Activity {
        Activity::view(None, None, Some(MonthScreen::sources(&ctx.air())), move |ctx: &Context| {
            let settings = Settings::open(&ctx.air());
            let Some(role) = settings.pending().defaults().get(&name).copied() else {
                return ("Person".to_string(), None, vec![Display::text("They're no longer in People.")]);
            };
            let (profile, username) = Self::person(ctx, &settings, name);
            let rows = vec![
                ("Their role", role.label().to_string()),
                ("Sees", role.visibility().label().to_string()), ("Can", role.abilities().to_string()),
            ];
            let original = Self::username(profile.as_ref(), name);
            let remove = Self::remove(name, Self::avatar(profile.as_ref()), &username);
            let remove = Action::run("Remove", move |_ctx: &Context| {
                Ok(Outcome::Next(remove.clone()))
            });
            let actions = vec![
                ("edit", Action::open("Rename", "edit", Self::rename(name, &username, original))),
                ("edit", Action::open("Change role", "edit", Self::change_role(name, role))),
                ("delete", remove),
            ];
            let displays = vec![
                Self::avatar(profile.as_ref()), EventScreen::table("Access", rows, actions),
                Self::air_name(name, None), Display::text(Self::sharing(role)),
            ];
            (username, None, displays)
        })
    }

    /// This user's own page. Their name here is their chk profile's username, never a nickname,
    /// so Rename changes the profile (`rename_me`). Their AIR name gets Display QR Code too, for
    /// others to add them.
    fn me(ctx: &Context) -> Activity {
        Activity::view(None, None, Some(MonthScreen::sources(&ctx.air())), |ctx: &Context| {
            let me = Profile::me(ctx);
            let rows = vec![
                ("Your role", Role::Owner.label().to_string()),
                ("Calendar", "Created by you".to_string()),
            ];
            let rename = vec![("edit", Action::open("Rename", "edit", Self::rename_me(&me.username)))];
            let displays = vec![
                Self::avatar(Some(&me)), EventScreen::table("You", rows, rename),
                Self::air_name(me.name, Some(Self::qr_code(ctx))),
                Display::text("Give your AirName to someone so they can add you on Coconut."),
            ];
            (me.username, None, displays)
        })
    }

    /// One calendar shared with this user: their `role` on it, whether its events show in the
    /// month and day lists, and the owner's AIR name. It starts hidden. With Availability, what
    /// shows is the owner's busy times, and this user can propose a meeting to them
    /// (`RequestScreen::activity`) and sees their requests to them. Block asks first (`block`).
    fn shared(ctx: &Context, owner: Name, role: Role) -> Activity {
        let air = ctx.air();
        let availability = role == Role::Availability;
        let propose = availability.then(|| {
            Action::run("Propose a Meeting", move |ctx: &Context| {
                Ok(Outcome::Open(RequestScreen::activity(ctx, owner)))
            })
        });
        let mut sources = MonthScreen::sources(&air);
        sources.push(air.instances::<MeetingRequest>().watch_all());
        Activity::view(propose, None, Some(sources), move |ctx: &Context| {
            let settings = Settings::open(&ctx.air());
            let (profile, username) = Self::person(ctx, &settings, owner);
            let shown = settings.pending().calendar_shown(owner);
            let rows = vec![
                ("Role on their events", role.label().to_string()),
                ("Events", Self::shown(shown).to_string()),
            ];
            let (label, icon, message) = match shown {
                true => ("Hide", "close", SettingsMessage::HideCalendar { owner }),
                false => ("Show", "check", SettingsMessage::ShowCalendar { owner }),
            };
            let toggle = Action::send(label, settings.clone(), message);
            let block = Action::run("Block", move |ctx: &Context| {
                Ok(Outcome::Open(Self::block(ctx, owner)))
            });
            let instructions = match (role, shown) {
                (Role::Availability, true) => {
                    "Turn it off to hide when they're busy from your calendar."
                }
                (Role::Availability, false) => "Turn it on to see when they're busy in your calendar.",
                _ => {
                    "Turn it on to see their events in your calendar. \
                     Your role comes from the events they've shared with you."
                }
            };
            let sent = availability.then(|| RequestScreen::sent(ctx, owner)).flatten();
            // Opens their calendar on its own, whether or not it's shown in Home.
            let open = Action::run("View Calendar", move |ctx: &Context| {
                Ok(Outcome::Open(MonthScreen::calendar(ctx, owner)))
            });
            let view = MonthScreen::row("View Calendar", "Only their calendar", None, Some(open));
            let displays = [
                Some(Self::avatar(profile.as_ref())),
                Some(EventScreen::table("Calendar", rows, vec![(icon, toggle), ("block", block)])),
                Some(Display::list(vec![view], None)), sent,
                Some(Self::air_name(owner, None)), Some(Display::text(instructions)),
            ];
            (username, None, displays.into_iter().flatten().collect())
        })
    }

    /// Asks first. Block adds `name` to this user's hide list (`Settings::hidden`): the events
    /// they made, their meeting requests and their busy times are hidden. Then it closes this
    /// page and the one under it (their Shared with me page, or an event's detail page). Cancel
    /// closes only this page. Hidden & blocked lists them, to unblock them.
    pub fn block(ctx: &Context, name: Name) -> Activity {
        let (profile, username) = Self::person(ctx, &Settings::open(&ctx.air()), name);
        let block = Action::run("Block", move |ctx: &Context| {
            Settings::open(&ctx.air()).send(SettingsMessage::HideSender { name });
            Ok(Outcome::Back(2))
        });
        let displays = vec![
            Self::avatar(profile.as_ref()), Display::text(format!("Block {username}?")),
            Display::text(
                "All events and meeting requests from them will be hidden, and so will their \
                 busy times. You can unblock them in People, under Hidden & blocked.",
            ),
        ];
        EventScreen::confirm("Block", displays, block)
    }

    /// Hidden & blocked, opened from People: the events this user hid, each with its title and
    /// time if it's still held here (else a short form of its id), and the people they blocked,
    /// each with Unhide or Unblock. It lists only what's still hidden.
    fn hidden(ctx: &Context) -> Activity {
        Activity::view(None, None, Some(MonthScreen::sources(&ctx.air())), |ctx: &Context| {
            let air = ctx.air();
            let settings = Settings::open(&air);
            let (events, senders) = {
                let state = settings.pending();
                (state.hidden_events().clone(), state.hidden_senders().clone())
            };
            let records = air.instances::<EventRecord>().list().into_values().collect::<Vec<_>>();
            let zone = Timing::device_zone();
            let events = events.into_iter().map(|instance| {
                let event = records.iter().find(|record| record.id() == instance)
                    .and_then(|record| record.pending().event().cloned());
                let rows = match event {
                    Some(event) => vec![
                        ("Title", event.title().to_string()),
                        ("Time", EventScreen::when(event.timing(), zone)),
                    ],
                    None => {
                        let id = instance.to_string().chars().take(8).collect::<String>();
                        vec![("Event", format!("{id}…"))]
                    }
                };
                let unhide = SettingsMessage::UnhideEvent { instance };
                let unhide = Action::send("Unhide", settings.clone(), unhide);
                EventScreen::table("Hidden event", rows, vec![("check", unhide)])
            }).collect::<Vec<_>>();
            let senders = senders.into_iter().map(|name| {
                let rows = vec![("Person", Self::person(ctx, &settings, name).1)];
                let unblock = SettingsMessage::UnhideSender { name };
                let unblock = Action::send("Unblock", settings.clone(), unblock);
                EventScreen::table("Blocked", rows, vec![("unblock", unblock)])
            }).collect::<Vec<_>>();
            let mut displays = [events, senders].into_iter().flatten().collect::<Vec<_>>();
            if displays.is_empty() { displays.push(Display::text("Nothing is hidden or blocked.")); }
            ("Hidden & blocked".to_string(), None, displays)
        })
    }

    /// `name`'s whole AIR name, so a person page shows who they really are whatever they're
    /// called here, with Copy. With `qr_code`, a Display QR Code action opens it.
    fn air_name(name: Name, qr_code: Option<Activity>) -> Display {
        let name = name.to_string();
        let copy = Some(("copy", Action::copy_text(name.clone())));
        let qr_code = qr_code.map(|qr_code| {
            ("qr_code", Action::open("Display QR Code", "qr_code", qr_code))
        });
        Display::data("AirName", name, [copy, qr_code].into_iter().flatten().collect())
    }

    /// This user's AIR name as a QR code, for Add Person's New contact on another device. The
    /// People header and this user's own page both open it.
    fn qr_code(ctx: &Context) -> Activity {
        let me = ctx.air().me().to_string();
        Activity::view(None, None, None, move |_ctx: &Context| {
            ("My AirName".to_string(), None, vec![Display::qr_code(me.clone(), "Scan to add me on Coconut.")])
        })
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

    /// Add Person: pick contacts (or a new contact), then a role, then Review and a
    /// confirmation. People already in People aren't offered, and are skipped on Continue.
    /// Events that already exist aren't shared with them.
    fn add(ctx: &Context) -> Activity {
        let air = ctx.air();
        let me = air.me();
        let members = Settings::open(&air).pending().defaults().keys().copied().chain([me])
            .collect::<Vec<_>>();
        let new_contact = Self::new_contact(members.clone(), "Already in People.");
        let new_contact = Action::open("New contact", "add", new_contact);
        let roles = Role::options().map(|role| (role.label(), role.description())).to_vec();
        let contacts = Profile::selectable_contacts(ctx, &members);
        let gets = vec![
            Get::select("Add Person", contacts, 1.., vec![new_contact]), Get::choice("Role", roles),
        ];
        Activity::collect("Add Person", gets, None, |ctx: &Context, values: &[Value]| {
            let names = Profile::selected(ctx, values[0].select());
            let (role, settings) = (Role::options()[values[1].choice()], Settings::open(&ctx.air()));
            let usernames = names.iter().map(|name| Self::person(ctx, &settings, *name).1)
                .collect::<Vec<_>>();
            let rows = usernames.iter().map(|username| ("Person", username.clone()))
                .chain([("Role", role.label().to_string())]).collect();
            let displays = vec![
                EventScreen::table("New person", rows, vec![]), Display::text(Self::sharing(role)),
            ];
            let message = match usernames.as_slice() {
                [username] => format!("{username} added as {}", role.label()),
                usernames => format!("{} people added as {}", usernames.len(), role.label()),
            };
            Ok(Outcome::Next(EventScreen::review("Review", displays, move |ctx: &Context| {
                let air = ctx.air();
                let mut settings = Settings::open(&air);
                let busy = (role == Role::Availability).then(|| Busy::current(&air));
                let mut added = vec![];
                for name in names.iter().copied().filter(|name| *name != air.me()) {
                    if !settings.pending().defaults().contains_key(&name) {
                        settings.send(SettingsMessage::SetDefault { name, role });
                        if let Some(busy) = &busy { busy.share(name); }
                        added.push(name);
                    }
                }
                Self::share_profile(ctx, &added);
                Ok(EventScreen::done("Person Added", &message))
            })))
        })
    }

    /// Paste or scan someone's AIR name. It makes them a profile on this device and selects
    /// them in the list it was opened from, as chk's own contact pickers do. Anyone in
    /// `members` is refused with the message `already`.
    pub fn new_contact(members: Vec<Name>, already: &'static str) -> Activity {
        let scan = Activity::collect(
            "Scan QR Code", vec![Get::scan_qr("Scan a profile QR code", None)], None,
            |_ctx: &Context, _values: &[Value]| Ok(Outcome::None),
        );
        let validate = move |value: &Value| match value {
            Value::Text(input) => match input.trim().parse::<Name>() {
                Ok(name) if members.contains(&name) => Err(already.to_string()),
                Ok(_) => Ok(()),
                Err(_) => Err("Enter a valid AIR name.".to_string()),
            },
            _ => Ok(()),
        };
        let solutions = vec![Action::Paste, Action::open("Scan QR code", "scan", scan)];
        let name = Get::string("AIR name", true, solutions, Some(Rc::new(validate)));
        Activity::collect("New contact", vec![name], None, |ctx: &Context, values: &[Value]| {
            let [Value::Text(input)] = values else { unreachable!() };
            let name = input.trim().parse::<Name>().map_err(|_| "Enter a valid AIR name.".to_string())?;
            let name = Profile::validate_contact(ctx, name)?;
            let air = ctx.air();
            Profile::open(&air, name);
            let username = Profile::username(&air, name);
            Ok(Outcome::Select(Self::row(name, true, &username, &Profile::short_name(name), None)))
        })
    }

    /// chk selects the first option, so the current role is first here. Becoming Availability
    /// takes them off this user's upcoming events (`EventRecord::stop_sharing`) and shares
    /// this user's busy times with them; leaving it re-keys them (`Busy::rekey`), so they stop
    /// getting updates. Other changes leave existing events alone.
    fn change_role(name: Name, current: Role) -> Activity {
        let roles = std::iter::once(current)
            .chain(Role::options().into_iter().filter(|role| *role != current))
            .collect::<Vec<_>>();
        let options = roles.iter().map(|role| (role.label(), role.description())).collect();
        let gets = vec![Get::choice("Change Role", options)];
        Activity::collect("Change Role", gets, None, move |_ctx: &Context, values: &[Value]| {
            let role = roles[values[0].choice()];
            let rows = vec![("Current", current.label().to_string()), ("New", role.label().to_string())];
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
            let displays = vec![EventScreen::table("Role", rows, vec![]), Display::text(note)];
            Ok(Outcome::Next(EventScreen::review("Change Role Review", displays, move |ctx: &Context| {
                let air = ctx.air();
                let mut settings = Settings::open(&air);
                if role != current && settings.pending().defaults().contains_key(&name) {
                    if role == Role::Availability { EventRecord::stop_sharing(&air, name); }
                    settings.send(SettingsMessage::SetDefault { name, role });
                    if role == Role::Availability { Busy::current(&air).share(name); }
                    if current == Role::Availability { Busy::rekey(&air, &settings); }
                }
                Ok(Outcome::Back(1))
            })))
        })
    }

    /// Starts with `current`, the name shown now. Saving `original` (their username) or nothing
    /// clears the nickname; saving `current` again sends nothing. A save returns to the page
    /// it was opened from.
    fn rename(name: Name, current: &str, original: String) -> Activity {
        let current = current.to_string();
        let preset = current.clone();
        let items = move |_ctx: &Context| {
            (None, vec![Item::Edit(Get::string("Name", false, vec![], None), Value::Text(preset.clone()))])
        };
        Activity::view_and_edit_then("Rename", None, items, move |ctx: &Context, values: &[Value]| {
            let [Value::Text(nickname)] = values else { unreachable!() };
            let (nickname, mut settings) = (nickname.trim(), Settings::open(&ctx.air()));
            if nickname != current && settings.pending().defaults().contains_key(&name) {
                settings.send(match nickname == original {
                    true => SettingsMessage::ClearNickname { name },
                    false => SettingsMessage::SetNickname { name, nickname: nickname.to_string() },
                });
            }
            Ok(Outcome::Back(1))
        })
    }

    /// Starts with `current`, this user's username. Saving a new name sends it to their chk
    /// profile, the public one when this account's profile is public; saving `current` again
    /// sends nothing. An empty name is refused, as chk's own profile page does. A save returns
    /// to the page it was opened from.
    fn rename_me(current: &str) -> Activity {
        let current = current.to_string();
        let preset = current.clone();
        let items = move |_ctx: &Context| {
            (None, vec![Item::Edit(Get::string("Name", true, vec![], None), Value::Text(preset.clone()))])
        };
        Activity::view_and_edit_then("Rename", None, items, move |ctx: &Context, values: &[Value]| {
            let [Value::Text(username)] = values else { unreachable!() };
            let username = username.trim();
            if username.is_empty() { return Err("Name cannot be empty.".into()); }
            if username != current {
                let (air, action) = (ctx.air(), ProfileAction::ChangeUsername(username.to_string()));
                match ctx.accounts.visibility() {
                    ProfileVisibility::Public => { PublicProfile::own(&air).send(action); }
                    ProfileVisibility::Private => { Profile::open(&air, air.me()).send(action); }
                }
            }
            Ok(Outcome::Back(1))
        })
    }

    /// Asks first, as the next page of their page. Remove takes them off this user's upcoming
    /// events (`EventRecord::stop_sharing`) before it takes them out of People, then shows how
    /// many events changed in place of both pages, so Done returns to People. Cancel closes
    /// only this page.
    /// Removing someone with the Availability role re-keys this user's busy times
    /// (`Busy::rekey`), so they stop getting updates.
    fn remove(name: Name, avatar: Display, username: &str) -> Activity {
        let removed = format!("{username} removed from People.");
        let remove = Action::run("Remove", move |ctx: &Context| {
            let air = ctx.air();
            let mut settings = Settings::open(&air);
            let count = EventRecord::stop_sharing(&air, name);
            let role = settings.pending().defaults().get(&name).copied();
            settings.send(SettingsMessage::RemoveDefault { name });
            if role == Some(Role::Availability) { Busy::rekey(&air, &settings); }
            let events = match count {
                0 => "They weren't on any of your upcoming events.".to_string(),
                1 => "Taken off 1 upcoming event. Past events stay as they are.".to_string(),
                count => format!("Taken off {count} upcoming events. Past events stay as they are."),
            };
            let message = format!("{removed} {events}");
            let visual = Visual::Icon("profile".into());
            Ok(Outcome::confirmation("Person Removed", message, visual, "checkmark", Tone::Success))
        });
        let displays = vec![
            avatar, Display::text(format!("Remove {username}?")),
            Display::text(
                "They'll be removed from People and taken off every upcoming event you manage. \
                 Past events stay as they are.",
            ),
        ];
        EventScreen::confirm("Remove Person", displays, remove)
    }
}
