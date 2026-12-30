use chk::{App, Appearance, Color, Context, Root};

mod calendar;
pub use calendar::*;
#[cfg(any(target_os = "ios", all(test, unix)))]
mod ios;
mod month;
pub use month::*;

#[cfg(not(any(target_os = "ios", all(test, unix))))]
pelican_chk::run!(CoconutCalendar);
#[cfg(any(target_os = "ios", all(test, unix)))]
ramp::run!(CoconutCalendar);

#[derive(Default)]
pub struct CoconutCalendar;

impl App for CoconutCalendar {
    fn name() -> String { "Coconut Calendar".into() }

    fn appearance() -> Appearance { Appearance::Dark(Color::from_hex("#eb343a", 255)) }

    fn roots(&self, ctx: &Context) -> Vec<Root> {
        vec![
            Root::general("Home", "home", false, MonthScreen::root(ctx)),
            Root::general("Invites", "messages", false, InvitesScreen::root(ctx)),
            Root::general("People", "group", false, PeopleScreen::root(ctx)),
        ]
    }
}
