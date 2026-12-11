use chk::{
    Action, ActionItem, Bumper, Context, Display, Flow, Form, FormComplete, FormItem, FormSubmit,
    FlowBuilder, FormValidState, Icons, Offset, Page, PageType, State, TableItem, Theme, Watch,
};
use chrono::NaiveDate;
use chrono_tz::Tz;
use ramp::prism::air::Instance;

use crate::{
    Category, Event, EventMessage, EventRecord, Exception, Override, Response, Settings,
    SettingsMessage, Timing,
};

use super::{DayScreen, PeopleScreen};
use super::attendees::AttendeesScreen;
use super::proposal::ProposalScreen;
use super::schedule::{ChangeRepeat, ChangeTime};

/// What an edit applies to: the whole series, one occurrence by its original date, or that
/// occurrence and every later one ("This and following").
#[derive(Clone, Copy)]
pub enum Scope {
    Series,
    Occurrence(NaiveDate),
    Following(NaiveDate),
}

/// One event's detail page and the flows that edit it.
pub struct EventScreen;
impl EventScreen {
    /// Rebuilds after every change to the event, so it always shows the latest values. `date`
    /// is the original date of the tapped occurrence, and the page shows that occurrence's own
    /// values. If an edit to the series means there's no longer an occurrence on `date`, it
    /// shows the first one. Only the buttons this user's role on the event allows show.
    pub fn flow(record: Instance<EventRecord>, settings: &Instance<Settings>, date: NaiveDate) -> Flow {
        let settings = settings.clone();
        Flow::new(vec![Page::watching(
            Watch::contract(record),
            move |ctx: &mut Context, theme: &Theme, record: Instance<EventRecord>| {
                let (series, replaced) = {
                    let state = record.pending();
                    (state.event().cloned(), state.replaced())
                };
                // A re-key moved the event to an instance this page doesn't follow.
                if replaced { return Self::gone("This event was cancelled."); }
                let Some(series) = series else { return Self::gone("This event was deleted.") };
                match series.exception(date) {
                    Some(Exception::Cancelled) => {
                        return Self::gone("This occurrence was cancelled.");
                    }
                    Some(Exception::Detached { .. }) => {
                        return Self::gone("This occurrence moved to its own event.");
                    }
                    _ => {}
                }
                let start = series.timing().start_date();
                let date = match series.series_timing(date) {
                    Some(_) => date,
                    None => series.recurrence().and_then(|rule| rule.first(start)).unwrap_or(start),
                };
                let event = series.effective(date).unwrap_or_else(|| series.clone());
                let changed = series.changes(date).is_some();

                let me = ctx.air.me();
                let following =
                    series.allows(me, &[crate::Action::Recurrence]) && series.split(date).is_some();
                let header_edit = Self::edit(theme, &record, date, &series, following);
                let width = ctx.window.area().size.0;
                let edit = header_edit.clone();
                let actions = Self::actions(ctx, theme, &record, &settings, date, &series, edit);
                // An invitee sees who invited them (the Owner) and their own answer: for this
                // occurrence if they gave one, else for the whole event.
                let invitation = series.invitation(me);
                let answer = invitation.and_then(|_| series.response_for(me, Some(date)));
                let invited = answer.map(|response| {
                    let from = series.owner()
                        .map(|owner| PeopleScreen::person(ctx, &settings, owner).1)
                        .unwrap_or_default();
                    [("From", from), ("Your answer", response.label().to_string())]
                });
                let people = [
                    ("Created by", series.created_by()),
                    ("Last changed by", series.last_changed_by()),
                ]
                    .map(|(label, name)| (label, PeopleScreen::person(ctx, &settings, name).1));
                let rows = Self::rows(&series, &event, date, changed, theme, width).into_iter()
                    .chain(invited.into_iter().flatten().chain(people).map(|(label, value)| {
                        TableItem::new(label, &DayScreen::fit_label(theme, width, &value, true))
                    }))
                    .collect();
                let table = Display::table("Event", rows, Some(actions));
                let changed_line = changed.then(|| {
                    Display::instructions("This occurrence was changed.")
                });
                let invited_line = (answer == Some(Response::Pending))
                    .then(|| Display::instructions("You're invited."));
                // On a repeating event, whether the answer shown is for this occurrence alone.
                let single = series.occurrence_responses().get(&date)
                    .is_some_and(|answers| answers.contains_key(&me));
                let series_line = match (series.recurrence(), answer) {
                    (Some(_), Some(_)) if single => Some("This answer is for this occurrence only."),
                    (Some(_), Some(answer)) if answer != Response::Pending => {
                        Some("This answer is for every occurrence.")
                    }
                    _ => None,
                }.map(Display::instructions);
                let proposals = ProposalScreen::list(ctx, theme, &record, &settings, &series, date);
                let header = Box::new(move |_ctx: &mut Context, _theme: &Theme| {
                    header_edit.clone()
                }) as Box<dyn FlowBuilder>;
                let editable = series.allows(me, &Self::details());
                PageType::display(
                    event.title(),
                    [changed_line, invited_line, Some(table), series_line, proposals].into_iter()
                        .flatten().collect(),
                    editable.then_some((Icons::Edit, header)),
                    Bumper::None,
                    Offset::Start,
                )
            },
        )])
    }

    /// The detail page's time in `zone`: "2:00 PM–3:00 PM, Tue 3 Nov", or "All day, Tue 3 Nov".
    pub fn when(timing: &Timing, zone: Tz) -> String {
        let day = |date: NaiveDate| date.format("%a %-d %b").to_string();
        match *timing {
            Timing::AllDay { first_day, last_day } if first_day == last_day => {
                format!("All day, {}", day(first_day))
            }
            Timing::AllDay { first_day, last_day } => {
                format!("All day, {} – {}", day(first_day), day(last_day))
            }
            Timing::Timed { .. } => {
                // `apply` stores only valid timings and `occurrence` returns only valid ones, so
                // `in_zone` can't panic.
                let (start, end) = timing.in_zone(zone).unwrap();
                let end_time = Timing::format_time(end.time());
                let end_time = match end.date() == start.date() {
                    true => end_time,
                    false => format!("{end_time} ({})", end.format("%-d %b")),
                };
                format!("{}–{end_time}, {}", Timing::format_time(start.time()), day(start.date()))
            }
        }
    }

    /// Ends the current flow and shows the page under it: the detail page, or the day screen
    /// after Delete.
    pub fn back() -> FormComplete { FormComplete::Return(Box::new(|_: &mut Context, _: &Theme| {})) }

    /// Ends the `flows` topmost flows (at least one), each `Return` closing one and then
    /// running the next.
    pub fn back_by(flows: usize) -> FormComplete {
        match flows {
            0 | 1 => Self::back(),
            flows => FormComplete::Return(Box::new(move |ctx: &mut Context, theme: &Theme| {
                Self::back_by(flows - 1).run(ctx, theme)
            })),
        }
    }

    /// Sends the occurrence's changes with `edit` applied, starting from its current ones.
    /// `edit` also gets the series, whose values mean "same as the series". If nothing is left
    /// that differs, it restores the occurrence instead. A cancelled or detached occurrence is
    /// left alone.
    pub fn change(record: &mut Instance<EventRecord>, date: NaiveDate, edit: impl FnOnce(&mut Override, &Event)) {
        let Some(series) = record.pending().event().cloned() else { return };
        let current = match series.exception(date) {
            Some(Exception::Cancelled | Exception::Detached { .. }) => return,
            Some(Exception::Changed(changes)) => Some(changes.clone()),
            None => None,
        };
        let mut changes = current.clone().unwrap_or_default();
        edit(&mut changes, &series);
        if changes.is_empty() && current.is_some() {
            record.send(EventMessage::RestoreOccurrence { date });
        } else if !changes.is_empty() && current.as_ref() != Some(&changes) {
            record.send(EventMessage::ChangeOccurrence { date, changes });
        }
    }

    /// The "Which Events?" step: it runs `this` (This occurrence) or `whole` (Whole series) once
    /// it closes. chk always selects the first option, so This occurrence is first. Attendees'
    /// Invite people uses it too.
    pub fn scope(
        theme: &Theme, date: NaiveDate,
        this: impl FnMut(&mut Context, &Theme) + Clone + 'static,
        whole: impl FnMut(&mut Context, &Theme) + Clone + 'static,
    ) -> Flow {
        Self::which(theme, date, this, None::<fn(&mut Context, &Theme)>, whole)
    }

    /// `scope`, with This and following events (`following`) between its two options when it's
    /// set.
    fn which<F: FnMut(&mut Context, &Theme) + Clone + 'static>(
        theme: &Theme, date: NaiveDate, this: impl FnMut(&mut Context, &Theme) + Clone + 'static,
        following: Option<F>, whole: impl FnMut(&mut Context, &Theme) + Clone + 'static,
    ) -> Flow {
        let offered = following.is_some();
        let submit = Box::new(move |_ctx: &mut Context, states: &Vec<State>| {
            let [State::Enumerator(index)] = states.as_slice() else { return FormComplete::None };
            match (*index, following.clone()) {
                (0, _) => FormComplete::Return(Box::new(this.clone())),
                (1, Some(following)) => FormComplete::Return(Box::new(following)),
                _ => FormComplete::Return(Box::new(whole.clone())),
            }
        }) as Box<dyn FormSubmit>;
        let day = date.format("%a %-d %b");
        let (only, from) = (format!("Only {day}"), format!("{day} and later"));
        let mut options =
            vec![("This occurrence", only.as_str()), ("Whole series", "Every occurrence")];
        if offered { options.insert(1, ("This and following events", from.as_str())); }
        let scope = FormItem::enumerator("Which Events?", options);
        Flow::from_form(Form::flow(theme, vec![scope], None, None, submit))
    }

    /// The detail table for `event`, the occurrence on `date`: Time (and Series time when this
    /// occurrence moved), the repeat rows, Category, Location, Info, Link and Private.
    fn rows(series: &Event, event: &Event, date: NaiveDate, changed: bool, theme: &Theme, width: f32) -> Vec<TableItem> {
        let zone = Timing::device_zone();
        let series_time = series.series_timing(date)
            .filter(|timing| changed && timing != event.timing())
            .map(|timing| ("Series time", Self::when(&timing, zone)));
        let start = series.timing().start_date();
        let repeat = series.recurrence()
            .map(|recurrence| ChangeRepeat::rows(recurrence, start)).unwrap_or_default();
        let rows = [
            [Some(("Time", Self::when(event.timing(), zone))), series_time]
                .into_iter().flatten().collect(),
            repeat,
            [
                Some(("Category", event.category().label().to_string())),
                event.location().map(|location| ("Location", location.to_string())),
                event.info().map(|info| ("Info", info.to_string())),
                event.link().map(|link| ("Link", link.to_string())),
                Some(("Private", if event.private() { "Yes" } else { "No" }.to_string())),
            ].into_iter().flatten().collect(),
        ];
        rows.into_iter().flatten().map(|(label, value)| {
            TableItem::new(label, &DayScreen::fit_label(theme, width, &value, true))
        }).collect()
    }

    /// The detail page's buttons, each only if this user's role on the event allows what
    /// it sends, as `EventRecord::apply` checks. `edit` is the Edit details flow, shared with
    /// the header icon; Restore shows only when this occurrence was changed. Attendees always
    /// shows: everyone on an event can read its list. An invitee (`Event::invitation`) gets
    /// Accept, Tentative and Decline, which stay on this page. On a repeating event they first
    /// ask Which Events?: This occurrence answers for it alone (`RespondOccurrence`), Whole
    /// series for the whole event. Picking the answer already given there sends nothing.
    /// Propose new time shows for anyone who may propose, with Which Events? first on a
    /// repeating event. Edit details, Change time and Delete also offer This and following
    /// events there, when this user may change the repeat and the series can be split at this
    /// occurrence (`Event::split`; never at the first). Hide event shows on an event this user
    /// doesn't own, and Block sender too when someone else made it.
    fn actions(
        ctx: &Context, theme: &Theme, record: &Instance<EventRecord>, settings: &Instance<Settings>,
        date: NaiveDate, series: &Event, edit: Flow,
    ) -> Vec<ActionItem> {
        let (me, width) = (ctx.air.me(), ctx.window.area().size.0);
        let can = |actions: &[crate::Action]| series.allows(me, actions);
        let following = can(&[crate::Action::Recurrence]) && series.split(date).is_some();
        let time = |scope: Scope| {
            let (record, series) = (record.clone(), series.clone());
            Self::open(move |theme: &Theme| {
                ChangeTime::picker(theme, record.clone(), &series, scope)
            })
        };
        let time = Self::scoped(
            theme, series, date, time(Scope::Occurrence(date)),
            following.then(|| time(Scope::Following(date))), time(Scope::Series),
        );
        let propose = |scope: Scope| {
            let (record, series) = (record.clone(), series.clone());
            Self::open(move |theme: &Theme| {
                ChangeTime::proposal(theme, record.clone(), &series, scope, width)
            })
        };
        let (this, whole) = (propose(Scope::Occurrence(date)), propose(Scope::Series));
        let propose =
            Self::scoped(theme, series, date, this, None::<fn(&mut Context, &Theme)>, whole);
        let repeat = Flow::from_form(ChangeRepeat::form(theme, record.clone(), series, width));
        let category = Flow::from_form(Self::category(theme, record.clone(), series));
        let privacy = Self::privacy(theme, record.clone(), series);
        let mut restoring = record.clone();
        let restore = Action::custom(move |_ctx: &mut Context, _theme: &Theme| {
            restoring.send(EventMessage::RestoreOccurrence { date });
        });
        let restorable = series.changes(date).is_some_and(|changes| can(&changes.actions()));
        let invitation = series.invitation(me);
        let single = series.occurrence_responses().get(&date)
            .and_then(|answers| answers.get(&me)).copied();
        let respond = |response: Response| {
            let (mut this, mut whole) = (record.clone(), record.clone());
            let this = move |_ctx: &mut Context, _theme: &Theme| {
                if single != Some(response) {
                    this.send(EventMessage::RespondOccurrence { date, response });
                }
            };
            let whole = move |_ctx: &mut Context, _theme: &Theme| {
                if invitation != Some(response) { whole.send(EventMessage::Respond { response }); }
            };
            Self::scoped(theme, series, date, this, None::<fn(&mut Context, &Theme)>, whole)
        };
        let invited = invitation.is_some();
        let has_others = series.attendees().iter().any(|a| a.name() != me && !a.calendar());
        // Someone else's event can be hidden, and whoever made it blocked.
        let owned = series.owners().contains(&me);
        let sender = record.pending().created_on();
        let hide = Self::hide(settings.clone(), record, series.title());
        let block = {
            let settings = settings.clone();
            Action::custom(move |ctx: &mut Context, theme: &Theme| {
                PeopleScreen::block(ctx, settings.clone(), sender).build(ctx, theme)(ctx, theme)
            })
        };
        [
            (invited, respond(Response::Accepted), "Accept", Icons::Checkmark),
            (invited, respond(Response::Tentative), "Tentative", Icons::Info),
            (invited, respond(Response::Declined), "Decline", Icons::Close),
            (can(&Self::details()), Action::flow(edit), "Edit details", Icons::Edit),
            (can(&[crate::Action::Time]), time, "Change time", Icons::Edit),
            (can(&[crate::Action::ProposeTime]) && has_others, propose, "Propose new time", Icons::Edit),
            (can(&[crate::Action::Recurrence]), Action::flow(repeat), "Change repeat", Icons::Edit),
            (
                can(&[crate::Action::Category]), Action::flow(category), "Change category",
                Icons::Edit,
            ),
            (can(&[crate::Action::Privacy]), Action::flow(privacy), "Change privacy", Icons::Edit),
            (restorable, restore, "Restore", Icons::Back),
            (
                true, Action::flow(AttendeesScreen::flow(record.clone(), settings, date)),
                "Attendees", Icons::Group,
            ),
            (!owned, Action::flow(hide), "Hide event", Icons::Close),
            (!owned && sender != me, block, "Block sender", Icons::Block),
            (
                can(&[crate::Action::Delete]), Self::delete(theme, record, date, series, following),
                "Delete", Icons::Delete,
            ),
        ]
            .into_iter()
            .filter(|(shown, ..)| *shown)
            .map(|(_, action, label, icon)| ActionItem::new(action, label, icon))
            .collect()
    }

    /// What Edit details may send, for both the series and one occurrence.
    fn details() -> [crate::Action; 4] {
        [crate::Action::Title, crate::Action::Location, crate::Action::Info, crate::Action::Link]
    }

    /// The page once there's nothing left to show.
    fn gone(message: &str) -> PageType {
        let message = Display::instructions(message);
        PageType::display("Event", vec![message], None, Bumper::None, Offset::Center)
    }

    /// A callback that opens the form `make` builds. It runs after the scope step has closed,
    /// so the form opens on top of the detail page.
    fn open(make: impl Fn(&Theme) -> Form + Clone + 'static) -> impl FnMut(&mut Context, &Theme) + Clone + 'static {
        move |ctx: &mut Context, theme: &Theme| {
            Flow::from_form(make(theme)).build(ctx, theme)(ctx, theme)
        }
    }

    /// On a repeating event, the "Which Events?" step (`which`), with This and following events
    /// when `following` is set. An event that doesn't repeat runs `whole` straight away.
    fn scoped<F: FnMut(&mut Context, &Theme) + Clone + 'static>(
        theme: &Theme, series: &Event, date: NaiveDate,
        this: impl FnMut(&mut Context, &Theme) + Clone + 'static, following: Option<F>,
        whole: impl FnMut(&mut Context, &Theme) + Clone + 'static,
    ) -> Action {
        match series.recurrence() {
            Some(_) => Action::flow(Self::which(theme, date, this, following, whole)),
            None => Action::custom(whole),
        }
    }

    /// Edit details, as a flow because the header's edit icon opens it too: the scope step
    /// first on a repeating event, with This and following events when `following` is set.
    fn edit(theme: &Theme, record: &Instance<EventRecord>, date: NaiveDate, series: &Event, following: bool) -> Flow {
        let whole = {
            let (record, series) = (record.clone(), series.clone());
            Self::open(move |theme: &Theme| Self::edit_details(theme, record.clone(), &series))
        };
        let this = {
            let (record, series) = (record.clone(), series.clone());
            Self::open(move |theme: &Theme| {
                Self::edit_occurrence(theme, record.clone(), date, &series)
            })
        };
        let later = following.then(|| {
            let (record, series) = (record.clone(), series.clone());
            Self::open(move |theme: &Theme| {
                Self::edit_following(theme, record.clone(), date, &series)
            })
        });
        match series.recurrence() {
            Some(_) => Self::which(theme, date, this, later, whole),
            None => Flow::from_form(Self::edit_details(theme, record.clone(), series)),
        }
    }

    /// Delete. Whole series deletes the event at once, and This and following events (when
    /// `following` is set) ends the series the day before; This occurrence opens the Cancel
    /// Occurrence review first, because cancelling can't be undone. All end on the day screen.
    fn delete(theme: &Theme, record: &Instance<EventRecord>, date: NaiveDate, series: &Event, following: bool) -> Action {
        let whole = {
            let mut record = record.clone();
            move |ctx: &mut Context, theme: &Theme| {
                record.send(EventMessage::Delete);
                Self::back().run(ctx, theme);
            }
        };
        let later = following.then(|| {
            let mut record = record.clone();
            move |ctx: &mut Context, theme: &Theme| {
                EventRecord::split_series(ctx, &mut record, date, None);
                Self::back().run(ctx, theme);
            }
        });
        let this = {
            let (record, series) = (record.clone(), series.clone());
            move |ctx: &mut Context, theme: &Theme| {
                let width = ctx.window.area().size.0;
                let flow = Self::cancel(theme, record.clone(), date, &series, width);
                flow.clone().build(ctx, theme)(ctx, theme)
            }
        };
        Self::scoped(theme, series, date, this, later, whole)
    }

    /// Asks first. Hide adds the event to this user's hide list (`Settings::hidden`), so it
    /// leaves their calendar and Invites, then closes this page and the detail page under it.
    /// People's Hidden & blocked lists it, to unhide it. Cancel closes only this page.
    fn hide(mut settings: Instance<Settings>, record: &Instance<EventRecord>, title: &str) -> Flow {
        let instance = record.id();
        let hide = Action::custom(move |ctx: &mut Context, theme: &Theme| {
            settings.send(SettingsMessage::HideEvent { instance });
            Self::back_by(2).run(ctx, theme);
        });
        let items = vec![
            Display::confirmation_message(&format!("Hide {title}?")),
            Display::instructions(
                "It won't show in your calendar or Invites. \
                 You can unhide it in People, under Hidden & blocked.",
            ),
        ];
        let bumper = Bumper::double("Hide", hide, "Cancel", Action::None);
        let page = PageType::display("Hide Event", items, None, bumper, Offset::Center);
        Flow::new(vec![Page::Static(Box::new(page))])
    }

    /// The Cancel Occurrence review: the occurrence's time and a warning. Continue cancels it
    /// and returns to the day screen.
    fn cancel(theme: &Theme, mut record: Instance<EventRecord>, date: NaiveDate, series: &Event, width: f32) -> Flow {
        let timing = series.occurrence(date).unwrap_or(*series.timing());
        let when = Self::when(&timing, Timing::device_zone());
        let when = DayScreen::fit_label(theme, width, &when, true);
        let title = series.effective(date)
            .map(|event| event.title().to_string()).unwrap_or_default();
        let title = DayScreen::fit_label(theme, width, &title, true);
        let review = move |_states: &Vec<State>| {
            let rows = vec![TableItem::new("Title", &title), TableItem::new("Time", &when)];
            vec![
                Display::table("Occurrence", rows, None),
                Display::instructions("This can't be undone."),
            ]
        };
        let submit = Box::new(move |_ctx: &mut Context, _states: &Vec<State>| {
            record.send(EventMessage::CancelOccurrence { date });
            // Closes the review, then the detail page under it.
            FormComplete::Return(Box::new(|ctx: &mut Context, theme: &Theme| {
                Self::back().run(ctx, theme)
            }))
        }) as Box<dyn FormSubmit>;
        let page = PageType::review("Cancel Occurrence", Box::new(review), submit);
        Flow::new(vec![Page::Static(Box::new(page))])
    }

    /// Save sends one message per field that changed, comparing after trimming.
    fn edit_details(theme: &Theme, mut record: Instance<EventRecord>, event: &Event) -> Form {
        Self::details_page(theme, event, move |_ctx, title, location, info, link| {
            // Compare against the live event so updates received while editing are considered.
            let Some(event) = record.pending().event().cloned() else { return };
            let messages = [
                (title != event.title()).then_some(EventMessage::SetTitle { title }),
                (location.as_deref() != event.location())
                    .then_some(EventMessage::SetLocation { location }),
                (info.as_deref() != event.info()).then_some(EventMessage::SetInfo { info }),
                (link.as_deref() != event.link()).then_some(EventMessage::SetLink { link }),
            ];
            for message in messages.into_iter().flatten() { record.send(message); }
        })
    }

    /// Edit details for one occurrence: filled with its own values. Save sends them as one
    /// `change_occurrence`; a field equal to the series' is stored as "same as the series".
    fn edit_occurrence(theme: &Theme, mut record: Instance<EventRecord>, date: NaiveDate, series: &Event) -> Form {
        let event = series.effective(date).unwrap_or_else(|| series.clone());
        Self::details_page(theme, &event, move |_ctx, title, location, info, link| {
            Self::change(&mut record, date, |changes, series| {
                changes.set_title(title, series.title());
                changes.set_location(location, series.location());
                changes.set_info(info, series.info());
                changes.set_link(link, series.link());
            });
        })
    }

    /// Edit details for this and following events: filled with the series' values. Save splits
    /// the series at `date` (`EventRecord::split_series`) with the fields that differ from them.
    fn edit_following(theme: &Theme, mut record: Instance<EventRecord>, date: NaiveDate, series: &Event) -> Form {
        Self::details_page(theme, series, move |ctx, title, location, info, link| {
            let Some(series) = record.pending().event().cloned() else { return };
            let mut changes = Override::default();
            changes.set_title(title, series.title());
            changes.set_location(location, series.location());
            changes.set_info(info, series.info());
            changes.set_link(link, series.link());
            EventRecord::split_series(ctx, &mut record, date, Some(changes));
        })
    }

    /// The Edit details page, filled with `event`'s values. Save trims every field once and
    /// hands `save` the title, location, info and link; a blank title saves nothing.
    fn details_page(
        theme: &Theme, event: &Event,
        mut save: impl FnMut(&mut Context, String, Option<String>, Option<String>, Option<String>)
            + Clone + 'static,
    ) -> Form {
        let theme = theme.clone();
        let submit = Box::new(move |ctx: &mut Context, states: &Vec<State>| {
            let [State::Text(title), State::Text(location), State::Text(info), State::Text(link)] =
                states.as_slice() else { unreachable!() };
            let Some(title) = Event::optional(title) else { return FormComplete::None };
            // Save is off while Link is invalid, so `web_link` is never `Err` here.
            let link = Event::web_link(link).ok().flatten();
            save(ctx, title, Event::optional(location), Event::optional(info), link);
            // chk edit pages discard the submit callback's return value.
            Self::back().run(ctx, &theme);
            FormComplete::None
        }) as Box<dyn FormSubmit>;
        let optional = |label: &str, value: Option<&str>| {
            FormItem::text_with_preset(
                label, value.unwrap_or(""), None,
                |_ctx: &mut Context, _value: String| FormValidState::Valid,
            )
        };
        let items = vec![
            FormItem::text_with_preset(
                "Title", event.title(), None,
                |_ctx: &mut Context, title: String| match title.trim().is_empty() {
                    true => FormValidState::Invalid,
                    false => FormValidState::Valid,
                },
            ),
            optional("Location", event.location()),
            optional("Info", event.info()),
            FormItem::text_with_preset(
                "Link", event.link().unwrap_or(""), None,
                |_ctx: &mut Context, link: String| match Event::web_link(&link) {
                    Ok(_) => FormValidState::Valid,
                    Err(error) => FormValidState::InvalidWithData(error.into()),
                },
            ),
        ];
        Form::page("Edit Event", items, vec![], submit)
    }

    fn category(theme: &Theme, mut record: Instance<EventRecord>, event: &Event) -> Form {
        let categories = Category::options();
        // `options` lists every category, so `position` always finds it.
        let current = categories.iter().position(|category| *category == event.category()).unwrap();
        Self::choice(theme, "Category", categories.map(Category::label), current, move |index| {
            record.send(EventMessage::SetCategory { category: categories[index] });
        })
    }

    /// Only Owners see a private event through the Owner's calendar, so while someone else who
    /// gets the calendar is on it (`Event::may_be_private`), this says why it can't be made
    /// private instead of offering it. Doing so would need a re-key.
    fn privacy(theme: &Theme, mut record: Instance<EventRecord>, event: &Event) -> Flow {
        if !event.private() && !event.may_be_private() {
            let message = "Only Owners see private events in a shared calendar. \
                           Remove people who get your calendar from this event first.";
            let items = vec![Display::instructions(message)];
            let page = PageType::display("Privacy", items, None, Bumper::None, Offset::Center);
            return Flow::new(vec![Page::Static(Box::new(page))]);
        }
        let current = usize::from(event.private());
        let labels = ["Not private", "Private"];
        Flow::from_form(Self::choice(theme, "Privacy", labels, current, move |index| {
            record.send(EventMessage::SetPrivate { private: index == 1 });
        }))
    }

    /// A one-step radio. chk always selects the first option, so the event's value is marked
    /// "Current" instead. Picking it again sends nothing.
    fn choice(theme: &Theme, title: &str, labels: [&str; 2], current: usize, mut pick: impl FnMut(usize) + Clone + 'static) -> Form {
        let submit = Box::new(move |_ctx: &mut Context, states: &Vec<State>| {
            let [State::Enumerator(index)] = states.as_slice() else { unreachable!() };
            if *index != current { pick(*index); }
            Self::back()
        }) as Box<dyn FormSubmit>;

        let options = labels.iter().enumerate()
            .map(|(index, label)| (*label, if index == current { "Current" } else { "" }))
            .collect();
        Form::flow(theme, vec![FormItem::enumerator(title, options)], None, None, submit)
    }
}
