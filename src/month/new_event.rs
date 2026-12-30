use chk::{Action, Activity, Context, Get, Item, Outcome, Value};
use chrono::NaiveDate;

use std::cell::RefCell;
use std::rc::Rc;

use crate::{Attendee, DateScope, Event, EventDetails, EventRecord, Settings, TimeList, Timing};

use super::{EventScreen, PeopleScreen};
use super::schedule::{ChangeRepeat, ChangeTime};

pub struct NewEvent;
impl NewEvent {
    /// The Regular form: a timed event with no repeat, opened straight from Create Event, so
    /// Done goes back to the page it was opened from (the month, or a Day view). From a Day
    /// view, `day` is that day: the form skips Date and starts on it. From the month, Date is a
    /// list from today, read once here and used by the review and save. Title, Date and Start
    /// Time are one collect; its Continue opens End Time as the next page, a list that opens
    /// 30 minutes after the chosen Start (`TimeList::End`). End Time keeps the first answers,
    /// checks the dates and times, and stays on its page with the reason if they fail. The
    /// review follows End Time, so Back from it returns to End Time with its choice kept, and
    /// Continue there makes a new review. Back from End Time to Start Time and Continue again
    /// builds a new End Time that opens on the new default. The review shows only the core
    /// answers and has an Additional options
    /// button for Location, Info and Link, whose saved values live in a draft made with the
    /// form, so they survive Back to the steps and a new review, and a new form starts without
    /// them. All-day and repeating events come from Change time and Change repeat after saving.
    pub fn activity(day: Option<NaiveDate>) -> Activity {
        let dates = DateScope::new(day);
        let draft = Rc::new(RefCell::new(EventDetails::default()));
        let title = Get::string("Event title", true, vec![], None);
        let gets = [Some(title), dates.step()].into_iter().flatten().collect();
        let mut steps = Get::steps("New Event".into(), gets, None);
        steps.push(("New Event".into(), vec![TimeList::Start.step()]));
        Activity::form(steps, "Continue", move |_ctx: &Context, first: &[Value]| {
            let (first, draft) = (first.to_vec(), draft.clone());
            let end = TimeList::End(first.last().unwrap().choice()).step();
            let finish = move |_ctx: &Context, last: &[Value]| {
                let values = [first.as_slice(), last].concat();
                let event = Event::from_values(&values, dates, &EventDetails::default())
                    .ok_or_else(|| "Go back and check the dates and times.".to_string())?;
                Ok(Outcome::Next(Self::review(&event, values, dates, draft.clone())))
            };
            Ok(Outcome::Next(Activity::form(vec![("New Event".into(), vec![end])], "Continue", finish)))
        })
    }

    /// The review of the steps' `values`: the core answers only, read once from the validated
    /// `event`, so it is static and never shows the optional details. Additional options
    /// opens the editor, which fills from the form's latest saved `draft`; Continue reads that
    /// draft and checks the values again. It makes the event's own instance and shares it with
    /// the People tab's defaults, then the confirmation replaces the whole form.
    fn review(event: &Event, values: Vec<Value>, dates: DateScope, draft: Rc<RefCell<EventDetails>>) -> Activity {
        let options = Action::open("Additional options", "edit", Self::options(draft.clone()));
        let save = Action::run("Continue", move |ctx: &Context| {
            let unsaved = || "Event not saved. Go back and check the dates and times.".to_string();
            let event = Event::from_values(&values, dates, &draft.borrow()).ok_or_else(unsaved)?;
            let Timing::Timed { time_zone, .. } = *event.timing() else { return Err(unsaved()) };
            let (start, _) = event.timing().in_zone(time_zone).ok_or_else(unsaved)?;
            let air = ctx.air();
            let record = EventRecord::create(&air, &Settings::open(&air), event);
            let attendees = record.pending().event()
                .map(|event| event.attendees().iter().map(Attendee::name).collect::<Vec<_>>())
                .unwrap_or_default();
            PeopleScreen::share_profile(ctx, &attendees);
            let date = start.date().format("%-d %b %Y").to_string();
            let time = Timing::format_time(start.time());
            Ok(EventScreen::done("New Event", &format!("Event saved for {date} at {time}")))
        });
        let start = event.timing().start_date();
        let repeat = event.recurrence()
            .map(|recurrence| ChangeRepeat::rows(recurrence, start)).unwrap_or_default();
        let rows = [
            vec![
                ("Title", event.title().to_string()),
                ("Category", event.category().label().to_string()),
            ],
            ChangeTime::rows(event.timing()), repeat,
        ].into_iter().flatten().collect();
        let table = EventScreen::table("New event", rows, vec![("edit", options)]);
        // A short title, so the header doesn't cut it.
        Activity::view(Some(save), None, None, move |_ctx: &Context| {
            ("New Event Review".to_string(), None, vec![table.clone()])
        })
    }

    /// The review's Additional options page, filled with the latest saved draft. Save replaces
    /// the draft only and returns to the review; Back returns to it without saving.
    fn options(draft: Rc<RefCell<EventDetails>>) -> Activity {
        let shown = draft.clone();
        let items = move |_ctx: &Context| {
            let details = shown.borrow().clone();
            let value = |value: Option<&str>| Value::Text(value.unwrap_or("").to_string());
            (None, vec![
                Item::Edit(Get::string("Location", false, vec![], None), value(details.location())),
                Item::Edit(Get::string("Info", false, vec![], None), value(details.info())),
                Item::Edit(EventScreen::link(vec![Action::Paste]), value(details.link())),
            ])
        };
        let title = "Additional options";
        Activity::view_and_edit_then(title, None, items, move |_ctx: &Context, values: &[Value]| {
            // chk keeps Save off while Link is invalid, so this is always `Some`.
            *draft.borrow_mut() = EventDetails::from_values(values)
                .ok_or_else(|| "Check the link.".to_string())?;
            Ok(Outcome::Back(1))
        })
    }
}
