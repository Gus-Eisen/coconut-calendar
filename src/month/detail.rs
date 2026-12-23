use chk::{Action, ActionFn, Activity, Context, Display, Get, Item, Outcome, Tone, Value, Visual};
use chk::air::Instance;
use chrono::NaiveDate;
use chrono_tz::Tz;

use std::rc::Rc;

use crate::{
    Category, Event, EventMessage, EventRecord, Exception, Override, Response, Settings,
    SettingsMessage, Timing,
};

use super::{MonthScreen, PeopleScreen};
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
    /// shows the first one. Only the buttons this user's role on the event allows show. chk
    /// fixes the header's buttons when the page opens, so its edit icon shows by the role then
    /// and checks it again when tapped; the table's Edit details follows the latest.
    pub fn activity(ctx: &Context, record: Instance<EventRecord>, date: NaiveDate) -> Activity {
        let air = ctx.air();
        let me = air.me();
        let editable = record.pending().event()
            .is_some_and(|series| series.allows(me, &Self::details()));
        let edit = editable.then(|| {
            let record = record.clone();
            let edit = Action::run("Edit details", move |ctx: &Context| Self::edit(ctx, &record, date));
            ("edit", edit, false)
        });
        Activity::view(None, None, edit, Some(MonthScreen::sources(&air)), move |ctx: &Context| {
            let (series, replaced) = {
                let state = record.pending();
                (state.event().cloned(), state.replaced())
            };
            // A re-key moved the event to an instance this page doesn't follow.
            if replaced { return Self::gone("This event was cancelled."); }
            let Some(series) = series else { return Self::gone("This event was deleted.") };
            match series.exception(date) {
                Some(Exception::Cancelled) => return Self::gone("This occurrence was cancelled."),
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
            let (me, settings) = (ctx.air().me(), Settings::open(&ctx.air()));
            let actions = Self::actions(ctx, &record, date, &series);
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
                ("Created by", series.created_by()), ("Last changed by", series.last_changed_by()),
            ]
                .map(|(label, name)| (label, PeopleScreen::person(ctx, &settings, name).1));
            let rows = Self::rows(&series, &event, date, changed).into_iter()
                .chain(invited.into_iter().flatten()).chain(people).collect();
            let table = Self::table("Event", rows, actions);
            let changed_line = changed.then(|| Display::text("This occurrence was changed."));
            let invited_line =
                (answer == Some(Response::Pending)).then(|| Display::text("You're invited."));
            // On a repeating event, whether the answer shown is for this occurrence alone.
            let single = series.occurrence_responses().get(&date)
                .is_some_and(|answers| answers.contains_key(&me));
            let series_line = match (series.recurrence(), answer) {
                (Some(_), Some(_)) if single => Some("This answer is for this occurrence only."),
                (Some(_), Some(answer)) if answer != Response::Pending => {
                    Some("This answer is for every occurrence.")
                }
                _ => None,
            }.map(Display::text);
            let proposals = ProposalScreen::list(ctx, &record, &settings, &series, date);
            let displays = [changed_line, invited_line, Some(table), series_line, proposals];
            (event.title().to_string(), displays.into_iter().flatten().collect())
        })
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

    /// A review page: `displays`, and Continue, which runs `run`. Its outcome says where to go.
    pub fn review(title: &str, displays: Vec<Display>, run: impl Fn(&Context) -> Result<Outcome, String> + 'static) -> Activity {
        let title = title.to_string();
        Activity::view(Some(Action::run("Continue", run)), None, None, None, move |_ctx: &Context| {
            (title.clone(), displays.clone())
        })
    }

    /// A page that asks first: `action` does it, and Cancel closes only this page.
    pub fn confirm(title: &str, displays: Vec<Display>, action: Action) -> Activity {
        let title = title.to_string();
        Activity::view(Some(action), Some(Action::Cancel), None, None, move |_ctx: &Context| {
            (title.clone(), displays.clone())
        })
    }

    /// The success page that ends a flow. Done returns to the page it was started from.
    pub fn done(title: &str, message: &str) -> Outcome {
        let visual = Visual::Icon("checkmark".into());
        Outcome::confirmation(title, message, visual, "checkmark", Tone::Success)
    }

    pub fn table(label: &str, rows: Vec<(&str, String)>, actions: Vec<(&str, Action)>) -> Display {
        let rows = rows.into_iter().map(|(label, value)| (label.to_string(), value)).collect();
        Display::table(label, rows, actions)
    }

    /// Link: empty, or a web link (`Event::web_link`).
    pub fn link(solutions: Vec<Action>) -> Get {
        let validate = |value: &Value| match value {
            Value::String(link) => Event::web_link(link).map(|_| ()).map_err(str::to_string),
            _ => Ok(()),
        };
        Get::string("Link", false, solutions, Some(Rc::new(validate)))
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

    /// Where a save that may have split a series goes: back past both old pages, then to the detail page
    /// of the new series' first occurrence when there is one, or just back one page when not.
    pub fn split_outcome(ctx: &Context, tail: Option<Instance<EventRecord>>) -> Outcome {
        let Some(tail) = tail else { return Outcome::Back(1) };
        let Some(event) = tail.pending().event().cloned() else { return Outcome::Back(1) };
        let start = event.timing().start_date();
        let first = match event.recurrence() {
            Some(rule) => {
                let last = rule.last(start);
                std::iter::successors(rule.first(start), |date| rule.next(*date, start))
                    .take_while(|date| last.is_none_or(|last| *date <= last))
                    .find(|date| !matches!(event.exception(*date),
                        Some(Exception::Cancelled | Exception::Detached { .. })))
            }
            None => Some(start),
        };
        match first {
            Some(first) => Outcome::BackAndOpen(2, Self::activity(ctx, tail, first)),
            None => Outcome::Back(2),
        }
    }

    /// The "Which Events?" step: it runs `this` (This occurrence), `following` (This and
    /// following events, between the two when it's set) or `whole` (Whole series). chk selects
    /// the first option, so This occurrence is first. Each is written as if run from the page
    /// under this step, so one that goes back some pages goes back one more here, past this
    /// step. One that opens a page replaces this step with it. Attendees' Invite people uses it
    /// too.
    pub fn which(date: NaiveDate, this: ActionFn, following: Option<ActionFn>, whole: ActionFn) -> Activity {
        let day = date.format("%a %-d %b");
        let (only, from) = (format!("Only {day}"), format!("{day} and later"));
        let mut options = vec![("This occurrence", only.as_str()), ("Whole series", "Every occurrence")];
        if following.is_some() { options.insert(1, ("This and following events", from.as_str())); }
        let gets = vec![Get::choice("Which Events?", options)];
        Activity::collect("Which Events?", gets, None, move |ctx: &Context, values: &[Value]| {
            let run = match (values[0].choice(), &following) {
                (0, _) => &this,
                (1, Some(following)) => following,
                _ => &whole,
            };
            match run(ctx)? {
                Outcome::Back(pages) => Ok(Outcome::Back(pages + 1)),
                Outcome::BackAndOpen(pages, activity) => Ok(Outcome::BackAndOpen(pages + 1, activity)),
                outcome => Ok(outcome),
            }
        })
    }

    /// The detail table for `event`, the occurrence on `date`: Time (and Series time when this
    /// occurrence moved), the repeat rows, Category, Location, Info, Link and Private.
    fn rows(series: &Event, event: &Event, date: NaiveDate, changed: bool) -> Vec<(&'static str, String)> {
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
        rows.into_iter().flatten().collect()
    }

    /// The detail page's buttons, each only if this user's role on the event allows what
    /// it sends, as `EventRecord::apply` checks. Restore shows only when this occurrence was
    /// changed. Attendees always shows: everyone on an event can read its list. An invitee
    /// (`Event::invitation`) gets Accept, Tentative and Decline, which stay on this page. On a
    /// repeating event they first ask Which Events?: This occurrence answers for it alone
    /// (`RespondOccurrence`), Whole series for the whole event. Picking the answer already
    /// given there sends nothing. Propose new time shows for anyone who may propose, with
    /// Which Events? first on a repeating event. Edit details, Change time and Delete also
    /// offer This and following events there, when this user may change the repeat and the
    /// series can be split at this occurrence (`Event::split`; never at the first). Hide event
    /// shows on an event this user doesn't own, and Block sender too when someone else made it.
    fn actions(ctx: &Context, record: &Instance<EventRecord>, date: NaiveDate, series: &Event) -> Vec<(&'static str, Action)> {
        let me = ctx.air().me();
        let can = |actions: &[crate::Action]| series.allows(me, actions);
        let following = can(&[crate::Action::Recurrence]) && series.split(date).is_some();
        let open = |make: fn(Instance<EventRecord>, &Event, Scope) -> Activity, scope: Scope| {
            let (record, series) = (record.clone(), series.clone());
            Rc::new(move |_ctx: &Context| {
                Ok(Outcome::Open(make(record.clone(), &series, scope)))
            }) as ActionFn
        };
        let time = Self::scoped(
            "Change time", "edit", series, date, open(ChangeTime::picker, Scope::Occurrence(date)),
            following.then(|| open(ChangeTime::picker, Scope::Following(date))),
            open(ChangeTime::picker, Scope::Series),
        );
        let propose = Self::scoped(
            "Propose new time", "edit", series, date,
            open(ChangeTime::proposal, Scope::Occurrence(date)), None,
            open(ChangeTime::proposal, Scope::Series),
        );
        let repeat = ChangeRepeat::activity(record.clone(), series);
        let repeat = Action::open("Change repeat", "edit", repeat);
        let category = Action::open("Change category", "edit", Self::category(record.clone(), series));
        let privacy = Action::open("Change privacy", "edit", Self::privacy(record.clone(), series));
        let restoring = record.clone();
        let restore = Action::run("Restore", move |_ctx: &Context| {
            restoring.clone().send(EventMessage::RestoreOccurrence { date });
            Ok(Outcome::None)
        });
        let restorable = series.changes(date).is_some_and(|changes| can(&changes.actions()));
        let invitation = series.invitation(me);
        let single = series.occurrence_responses().get(&date)
            .and_then(|answers| answers.get(&me)).copied();
        let respond = |label: &str, icon: &str, response: Response| {
            let (this, whole) = (record.clone(), record.clone());
            let this = Rc::new(move |_ctx: &Context| {
                if single != Some(response) {
                    this.clone().send(EventMessage::RespondOccurrence { date, response });
                }
                Ok(Outcome::None)
            });
            let whole = Rc::new(move |_ctx: &Context| {
                if invitation != Some(response) {
                    whole.clone().send(EventMessage::Respond { response });
                }
                Ok(Outcome::None)
            });
            Self::scoped(label, icon, series, date, this, None, whole)
        };
        let invited = invitation.is_some();
        let has_others = series.attendees().iter().any(|a| a.name() != me && !a.calendar());
        // Someone else's event can be hidden, and whoever made it blocked.
        let owned = series.owners().contains(&me);
        let sender = record.pending().created_on();
        let editing = record.clone();
        let edit = Action::run("Edit details", move |ctx: &Context| Self::edit(ctx, &editing, date));
        let attending = record.clone();
        let attendees = Action::run("Attendees", move |ctx: &Context| {
            Ok(Outcome::Open(AttendeesScreen::activity(ctx, attending.clone(), date)))
        });
        let hide = Action::open("Hide event", "close", Self::hide(record, series.title()));
        let block = Action::run("Block sender", move |ctx: &Context| {
            Ok(Outcome::Open(PeopleScreen::block(ctx, sender)))
        });
        [
            (invited, "checkmark", respond("Accept", "checkmark", Response::Accepted)),
            (invited, "info", respond("Tentative", "info", Response::Tentative)),
            (invited, "close", respond("Decline", "close", Response::Declined)),
            (can(&Self::details()), "edit", edit),
            (can(&[crate::Action::Time]), "edit", time),
            (can(&[crate::Action::ProposeTime]) && has_others, "edit", propose),
            (can(&[crate::Action::Recurrence]), "edit", repeat),
            (can(&[crate::Action::Category]), "edit", category),
            (can(&[crate::Action::Privacy]), "edit", privacy),
            (restorable, "back", restore),
            (true, "group", attendees),
            (!owned, "close", hide),
            (!owned && sender != me, "block", block),
            (can(&[crate::Action::Delete]), "delete", Self::delete(record, date, series, following)),
        ]
            .into_iter()
            .filter(|(shown, ..)| *shown)
            .map(|(_, icon, action)| (icon, action))
            .collect()
    }

    /// What Edit details may send, for both the series and one occurrence.
    fn details() -> [crate::Action; 4] {
        [crate::Action::Title, crate::Action::Location, crate::Action::Info, crate::Action::Link]
    }

    /// The page once there's nothing left to show.
    fn gone(message: &str) -> (String, Vec<Display>) {
        ("Event".to_string(), vec![Display::text(message)])
    }

    /// On a repeating event, the "Which Events?" step (`which`), with This and following events
    /// when `following` is set. An event that doesn't repeat runs `whole` straight away.
    fn scoped(
        label: &str, icon: &str, series: &Event, date: NaiveDate, this: ActionFn,
        following: Option<ActionFn>, whole: ActionFn,
    ) -> Action {
        match series.recurrence() {
            Some(_) => Action::open(label, icon, Self::which(date, this, following, whole)),
            None => Action::Run { label: label.to_string(), run: whole },
        }
    }

    /// Edit details for the event as it is now: the scope step first on a repeating event,
    /// with This and following events when this user may change the repeat and the series can
    /// be split at `date`.
    fn edit(ctx: &Context, record: &Instance<EventRecord>, date: NaiveDate) -> Result<Outcome, String> {
        let series = record.pending().event().cloned()
            .ok_or_else(|| "This event was deleted.".to_string())?;
        // The header's edit button is fixed when the page opens.
        if !series.allows(ctx.air().me(), &Self::details()) {
            return Err("You can no longer edit this event.".to_string());
        }
        let following = series.allows(ctx.air().me(), &[crate::Action::Recurrence])
            && series.split(date).is_some();
        let open = |make: fn(Instance<EventRecord>, NaiveDate, &Event) -> Activity| {
            let (record, series) = (record.clone(), series.clone());
            Rc::new(move |_ctx: &Context| {
                Ok(Outcome::Open(make(record.clone(), date, &series)))
            }) as ActionFn
        };
        let whole = {
            let (record, series) = (record.clone(), series.clone());
            Rc::new(move |_ctx: &Context| {
                Ok(Outcome::Open(Self::edit_details(record.clone(), &series)))
            })
        };
        Ok(Outcome::Open(match series.recurrence() {
            Some(_) => {
                let later = following.then(|| open(Self::edit_following));
                Self::which(date, open(Self::edit_occurrence), later, whole)
            }
            None => Self::edit_details(record.clone(), &series),
        }))
    }

    /// Delete. Whole series deletes the event at once, and This and following events (when
    /// `following` is set) ends the series the day before; This occurrence opens the Cancel
    /// Occurrence review first, because cancelling can't be undone. All end on the day screen.
    fn delete(record: &Instance<EventRecord>, date: NaiveDate, series: &Event, following: bool) -> Action {
        let deleting = record.clone();
        let whole = Rc::new(move |_ctx: &Context| {
            deleting.clone().send(EventMessage::Delete);
            Ok(Outcome::Back(1))
        });
        let later = following.then(|| {
            let record = record.clone();
            Rc::new(move |ctx: &Context| {
                EventRecord::split_series(&ctx.air(), &mut record.clone(), date, None);
                Ok(Outcome::Back(1))
            }) as ActionFn
        });
        let (record, occurrence) = (record.clone(), series.clone());
        let this = Rc::new(move |_ctx: &Context| {
            Ok(Outcome::Open(Self::cancel(record.clone(), date, &occurrence)))
        });
        Self::scoped("Delete", "delete", series, date, this, later, whole)
    }

    /// Asks first. Hide adds the event to this user's hide list (`Settings::hidden`), so it
    /// leaves their calendar and Invites, then closes this page and the detail page under it.
    /// People's Hidden & blocked lists it, to unhide it.
    fn hide(record: &Instance<EventRecord>, title: &str) -> Activity {
        let instance = record.id();
        let hide = Action::run("Hide", move |ctx: &Context| {
            Settings::open(&ctx.air()).send(SettingsMessage::HideEvent { instance });
            Ok(Outcome::Back(2))
        });
        let displays = vec![
            Display::text(format!("Hide {title}?")),
            Display::text(
                "It won't show in your calendar or Invites. \
                 You can unhide it in People, under Hidden & blocked.",
            ),
        ];
        Self::confirm("Hide Event", displays, hide)
    }

    /// The Cancel Occurrence review: the occurrence's time and a warning. Continue cancels it
    /// and returns to the day screen, past the detail page.
    fn cancel(record: Instance<EventRecord>, date: NaiveDate, series: &Event) -> Activity {
        let timing = series.occurrence(date).unwrap_or(*series.timing());
        let title = series.effective(date).map(|event| event.title().to_string()).unwrap_or_default();
        let rows = vec![("Title", title), ("Time", Self::when(&timing, Timing::device_zone()))];
        let displays = vec![
            Self::table("Occurrence", rows, vec![]), Display::text("This can't be undone."),
        ];
        Self::review("Cancel Occurrence", displays, move |_ctx: &Context| {
            record.clone().send(EventMessage::CancelOccurrence { date });
            Ok(Outcome::Back(2))
        })
    }

    /// Save sends one message per field that changed, comparing after trimming.
    fn edit_details(record: Instance<EventRecord>, event: &Event) -> Activity {
        Self::details_page(event, move |_ctx, title, location, info, link| {
            // Compare against the live event so updates received while editing are considered.
            let Some(event) = record.pending().event().cloned() else { return Outcome::Back(1) };
            let messages = [
                (title != event.title()).then_some(EventMessage::SetTitle { title }),
                (location.as_deref() != event.location())
                    .then_some(EventMessage::SetLocation { location }),
                (info.as_deref() != event.info()).then_some(EventMessage::SetInfo { info }),
                (link.as_deref() != event.link()).then_some(EventMessage::SetLink { link }),
            ];
            for message in messages.into_iter().flatten() { record.clone().send(message); }
            Outcome::Back(1)
        })
    }

    /// Edit details for one occurrence: filled with its own values. Save sends them as one
    /// `change_occurrence`; a field equal to the series' is stored as "same as the series".
    fn edit_occurrence(record: Instance<EventRecord>, date: NaiveDate, series: &Event) -> Activity {
        let event = series.effective(date).unwrap_or_else(|| series.clone());
        Self::details_page(&event, move |_ctx, title, location, info, link| {
            Self::change(&mut record.clone(), date, |changes, series| {
                changes.set_title(title, series.title());
                changes.set_location(location, series.location());
                changes.set_info(info, series.info());
                changes.set_link(link, series.link());
            });
            Outcome::Back(1)
        })
    }

    /// Edit details for this and following events: filled with the series' values. Save splits
    /// the series at `date` (`EventRecord::split_series`) with the fields that differ from them,
    /// then opens the new series' detail page in place of this page and the old detail page.
    fn edit_following(record: Instance<EventRecord>, date: NaiveDate, series: &Event) -> Activity {
        Self::details_page(series, move |ctx, title, location, info, link| {
            let Some(series) = record.pending().event().cloned() else { return Outcome::Back(1) };
            let mut changes = Override::default();
            changes.set_title(title, series.title());
            changes.set_location(location, series.location());
            changes.set_info(info, series.info());
            changes.set_link(link, series.link());
            let tail = EventRecord::split_series(&ctx.air(), &mut record.clone(), date, Some(changes));
            Self::split_outcome(ctx, tail)
        })
    }

    /// The Edit details page, filled with `event`'s values. Save trims every field once and
    /// hands `save` the title, location, info and link, and goes where `save` says: usually
    /// back to the page the edit started from. chk keeps Save off while the title is blank or
    /// the link is invalid.
    fn details_page(event: &Event, save: impl Fn(&Context, String, Option<String>, Option<String>, Option<String>) -> Outcome + 'static) -> Activity {
        let values = [
            event.title(), event.location().unwrap_or(""), event.info().unwrap_or(""),
            event.link().unwrap_or(""),
        ]
            .map(|value| Value::String(value.to_string()));
        let items = move |_ctx: &Context| {
            let gets = [
                Get::string("Title", true, vec![], None), Get::string("Location", false, vec![], None),
                Get::string("Info", false, vec![], None), Self::link(vec![]),
            ];
            gets.into_iter().zip(values.clone()).map(|(get, value)| Item::Edit(get, value)).collect()
        };
        Activity::view_and_edit_then("Edit Event", None, None, items, move |ctx: &Context, values: &[Value]| {
            let [
                Value::String(title), Value::String(location), Value::String(info),
                Value::String(link),
            ] = values else { unreachable!() };
            let title = Event::optional(title).ok_or_else(|| "Title can't be blank.".to_string())?;
            let link = Event::web_link(link).map_err(str::to_string)?;
            Ok(save(ctx, title, Event::optional(location), Event::optional(info), link))
        })
    }

    fn category(record: Instance<EventRecord>, event: &Event) -> Activity {
        let categories = Category::options();
        // `options` lists every category, so `position` always finds it.
        let current = categories.iter().position(|category| *category == event.category()).unwrap();
        Self::choice("Category", categories.map(Category::label), current, move |index| {
            record.clone().send(EventMessage::SetCategory { category: categories[index] });
        })
    }

    /// Only Owners see a private event through the Owner's calendar, so while someone else who
    /// gets the calendar is on it (`Event::may_be_private`), this says why it can't be made
    /// private instead of offering it. Doing so would need a re-key.
    fn privacy(record: Instance<EventRecord>, event: &Event) -> Activity {
        if !event.private() && !event.may_be_private() {
            let message = "Only Owners see private events in a shared calendar. \
                           Remove people who get your calendar from this event first.";
            return Activity::view(None, None, None, None, move |_ctx: &Context| {
                ("Privacy".to_string(), vec![Display::text(message)])
            });
        }
        let current = usize::from(event.private());
        Self::choice("Privacy", ["Not private", "Private"], current, move |index| {
            record.clone().send(EventMessage::SetPrivate { private: index == 1 });
        })
    }

    /// A one-step radio that closes once picked. chk selects the first option, so the event's
    /// value is marked "Current" instead. Picking it again sends nothing.
    fn choice(title: &str, labels: [&str; 2], current: usize, pick: impl Fn(usize) + 'static) -> Activity {
        let options = labels.iter().enumerate()
            .map(|(index, label)| (*label, if index == current { "Current" } else { "" }))
            .collect();
        let gets = vec![Get::choice(title, options)];
        Activity::collect(title, gets, None, move |_ctx: &Context, values: &[Value]| {
            if values[0].choice() != current { pick(values[0].choice()); }
            Ok(Outcome::None)
        })
    }
}
