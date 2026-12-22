use chk::{App, Assets, ChkTheme, Color, Context, Icons, RootInfo, Theme};
use include_dir::include_dir;
use prism::drawable::Drawable;
use ramp::prism;

mod calendar;
pub use calendar::*;
mod month;
pub use month::*;

ramp::run!(CoconutCalendar);

pub struct CoconutCalendar;

impl prism::Application for CoconutCalendar {
    fn name() -> String {
        "Coconut Calendar".into()
    }

    fn new(ctx: &mut Context) -> impl Drawable {
        CoconutCalendar.build(ctx, Assets::new(vec![include_dir!("$CARGO_MANIFEST_DIR/resources")]))
    }
}

impl App for CoconutCalendar {
    fn roots(&self, ctx: &mut Context, theme: &Theme) -> Vec<RootInfo> {
        let settings = Settings::open(ctx);
        let home = MonthScreen::root(settings.clone());
        let (invites, people) = (InvitesScreen::root(settings.clone()), PeopleScreen::root(settings));
        vec![
            MonthPage::icon(ctx, theme, Icons::Home, "Home", home),
            RootInfo::icon(ctx, theme, Icons::Messages, "Invites", invites),
            RootInfo::icon(ctx, theme, Icons::Group, "People", people),
        ]
    }

    fn theme(&self) -> ChkTheme {
        ChkTheme::Dark(Color::from_hex("#eb343a", 255))
    }
}
