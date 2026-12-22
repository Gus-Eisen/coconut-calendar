use chk::{
    Context, Display, Form, FormAction, FormComplete, FormItem, FormSubmit, FormValidState,
    Icons, Review, State, Success, TableItem, Theme,
};
use chrono::NaiveDate;
use ramp::prism::air::Instance;

use crate::{DateScope, Event, EventRecord, Settings, TimeList, Timing};

use super::DayScreen;
use super::schedule::{ChangeRepeat, ChangeTime};

pub struct NewEvent;
impl NewEvent {
    /// The Regular form: a timed event with no repeat, opened straight from Create Event, so
    /// Back and Done go to the page it was opened from (the month, or a Day view). From a Day
    /// view, `day` is that day: the form skips Date and starts on it. From the month, Date is a
    /// list from today, read once here and used by the review, save and submit. All-day and
    /// repeating events come from Change time and Change repeat after saving.
    pub fn form(theme: &Theme, settings: Instance<Settings>, day: Option<NaiveDate>, width: f32) -> Form {
        let dates = DateScope::new(day);
        let review_theme = theme.clone();
        let review = move |states: &Vec<State>| match Event::from_states(states, dates) {
            Some(event) => Self::review(&event, &review_theme, width),
            None => vec![Display::instructions("Go back and check the dates and times.")],
        };

        // Continue saves nothing when the steps fail their checks, and this says so.
        let success = move |states: Vec<State>| {
            let Some(event) = Event::from_states(&states, dates) else {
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
            if let Some(event) = Event::from_states(states, dates) {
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
        let end = vec![
            FormItem::text(
                "Location", "Location (optional)", None,
                |_ctx: &mut Context, _location: String| FormValidState::Valid,
            ),
            FormItem::text(
                "Info", "Info (optional)", None,
                |_ctx: &mut Context, _info: String| FormValidState::Valid,
            ),
            FormItem::text(
                "Link", "Link (optional)", Some(vec![FormAction::Paste]),
                |_ctx: &mut Context, link: String| match Event::web_link(&link) {
                    Ok(_) => FormValidState::Valid,
                    Err(error) => FormValidState::InvalidWithData(error.into()),
                },
            ),
        ];

        let items = [start, timing, end].into_iter().flatten().collect();
        Form::flow(theme, items, Some(review), Some(success), submit)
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
            [
                event.location().map(|location| ("Location", location.to_string())),
                event.info().map(|info| ("Info", info.to_string())),
                event.link().map(|link| ("Link", link.to_string())),
            ].into_iter().flatten().collect(),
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

