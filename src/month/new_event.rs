use chk::{
    Action, ActionItem, Context, Display, Flow, Form, FormAction, FormComplete, FormItem,
    FormSubmit, FormValidState, Icons, Review, State, Success, TableItem, Theme,
};
use chrono::NaiveDate;
use ramp::prism::air::Instance;

use std::cell::RefCell;
use std::rc::Rc;

use crate::{DateScope, Event, EventDetails, EventRecord, Settings, TimeList, Timing};

use super::{DayScreen, EventScreen};
use super::schedule::{ChangeRepeat, ChangeTime};

pub struct NewEvent;
impl NewEvent {
    /// The Regular form: a timed event with no repeat, opened straight from Create Event, so
    /// Back and Done go to the page it was opened from (the month, or a Day view). From a Day
    /// view, `day` is that day: the form skips Date and starts on it. From the month, Date is a
    /// list from today, read once here and used by the review, save and submit. The review has
    /// an Additional options button for Location, Info and Link. Their saved values live in a
    /// draft made here, so each open starts without any, and the submit and success read it
    /// when they run. All-day and repeating events come from Change time and Change repeat
    /// after saving.
    pub fn form(theme: &Theme, settings: Instance<Settings>, day: Option<NaiveDate>, width: f32) -> Form {
        let dates = DateScope::new(day);
        let draft = Rc::new(RefCell::new(EventDetails::default()));
        let review_theme = theme.clone();
        let review_draft = draft.clone();
        let review = move |states: &Vec<State>| {
            // chk keeps the review while the core answers stay the same, so it shows no details.
            let mut displays = match Event::from_states(states, dates, &EventDetails::default()) {
                Some(event) => Self::review(&event, &review_theme, width),
                None => vec![Display::instructions("Go back and check the dates and times.")],
            };
            let options = Self::options(review_draft.clone());
            displays.push(Display::actions(vec![options], false));
            displays
        };

        // Continue saves nothing when the steps fail their checks, and this says so.
        let success_draft = draft.clone();
        let success = move |states: Vec<State>| {
            let Some(event) = Event::from_states(&states, dates, &success_draft.borrow()) else {
                return (Icons::Error, "Event not saved.".to_string());
            };
            let Timing::Timed { time_zone, .. } = *event.timing() else { unreachable!() };
            // `Event::from_states` checked `is_valid`, so `in_zone` can't panic.
            let (start, _) = event.timing().in_zone(time_zone).unwrap();
            let date = start.date().format("%-d %b %Y").to_string();
            let time = Timing::format_time(start.time());
            (Icons::Checkmark, format!("Event saved for {date} at {time}"))
        };

        let mut timing = vec![TimeList::Start.step(), TimeList::End.step()];
        if let Some(date) = dates.step() { timing.insert(0, date); }

        // chk cuts long titles short, so the review has a short title.
        let review = Review::new("New Event Review", review);
        let success = Success::new("New Event", success);

        // Submit makes the event's own instance and shares it with the People tab's defaults.
        let submit = Box::new(move |ctx: &mut Context, states: &Vec<State>| {
            if let Some(event) = Event::from_states(states, dates, &draft.borrow()) {
                EventRecord::create(ctx, &settings, event);
            }
            FormComplete::None
        }) as Box<dyn FormSubmit>;

        let start = vec![
            FormItem::text(
                "Event Title", "Event title", None,
                |_ctx: &mut Context, title: String| match title.trim().is_empty() {
                    true => FormValidState::Invalid,
                    false => FormValidState::Valid,
                },
            ),
        ];

        let items = [start, timing].into_iter().flatten().collect();
        Form::flow(theme, items, Some(review), Some(success), submit)
    }

    /// The review's Additional options button. The page is built on each tap, filled with the
    /// draft's values then. Save replaces the draft and returns to the review; Back leaves it.
    fn options(draft: Rc<RefCell<EventDetails>>) -> ActionItem {
        let open = Action::custom(move |ctx: &mut Context, theme: &Theme| {
            let details = draft.borrow().clone();
            let optional = |label: &str, value: Option<&str>| {
                FormItem::text_with_preset(
                    label, value.unwrap_or(""), None,
                    |_ctx: &mut Context, _value: String| FormValidState::Valid,
                )
            };
            let items = vec![
                optional("Location", details.location()),
                optional("Info", details.info()),
                FormItem::text_with_preset(
                    "Link", details.link().unwrap_or(""), Some(vec![FormAction::Paste]),
                    |_ctx: &mut Context, link: String| match Event::web_link(&link) {
                        Ok(_) => FormValidState::Valid,
                        Err(error) => FormValidState::InvalidWithData(error.into()),
                    },
                ),
            ];
            let (draft, page_theme) = (draft.clone(), theme.clone());
            let submit = Box::new(move |ctx: &mut Context, states: &Vec<State>| {
                // Save is off while Link is invalid, so this is always `Some`.
                if let Some(details) = EventDetails::from_states(states) {
                    *draft.borrow_mut() = details;
                    // chk edit pages discard the submit callback's return value.
                    EventScreen::back().run(ctx, &page_theme);
                }
                FormComplete::None
            }) as Box<dyn FormSubmit>;
            let form = Form::page("Additional options", items, vec![], submit);
            Flow::from_form(form).build(ctx, theme)(ctx, theme)
        });
        ActionItem::new(open, "Additional options", Icons::Edit)
    }

    /// The table's values are cut to fit a window `width` wide.
    fn review(event: &Event, theme: &Theme, width: f32) -> Vec<Display> {
        let start = event.timing().start_date();
        let repeat = event.recurrence()
            .map(|recurrence| ChangeRepeat::rows(recurrence, start)).unwrap_or_default();
        let rows = [
            vec![
                ("Title", event.title().to_string()),
                ("Category", event.category().label().to_string()),
            ],
            ChangeTime::rows(event.timing()),
            repeat,
        ];
        vec![Display::table(
            "New event",
            rows.into_iter().flatten().map(|(label, value)| {
                TableItem::new(label, &DayScreen::fit_label(theme, width, &value, true))
            }).collect(),
            None,
        )]
    }
}
