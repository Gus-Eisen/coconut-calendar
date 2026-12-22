use chk::{Context, Flow, Icons, Listener, Root, RootInfo, RootPage, Theme};
use chrono::Datelike;
use pelican_ui::Callback;
use pelican_ui::components::list_item::{Group, ListItem, ListItemGroup, ListItemSection};
use pelican_ui::interface::general::{Bumper, Content, Page};
use pelican_ui::interface::navigation::{AppPage, RootInfo as PelicanRootInfo};
use ramp::prism::drawable::{Component, Drawable, Instruction, LayoutTree, Rect};
use ramp::prism::events::{self, ChildEvent, DynEvent, ListenCallback, ListenFuture};

use std::any::Any;

use crate::{NewEvent, Settings, Timing};

/// The month root with Create Event and Today in its bumper. Today scrolls today's row to the
/// top of the month without leaving it. Temporary, until chk can scroll to an item
/// (ramp-stack/chk#3): delete this file and use `RootInfo::icon` and chk's Create Event again.
#[derive(Debug, Clone)]
pub struct MonthPage {
    page: Box<dyn AppPage>,
    theme: Theme,
}

impl AppPage for MonthPage {}
impl MonthPage {
    /// `RootInfo::icon` for `MonthScreen::root`, which has no chk bumper.
    pub fn icon(ctx: &mut Context, theme: &Theme, icon: Icons, label: &str, root: Root) -> RootInfo {
        let mut page = MonthPage { page: root.0.build_root(ctx, theme), theme: theme.clone() };
        page.install();
        RootInfo(PelicanRootInfo::icon(icon, label, Box::new(page)))
    }

    /// chk's pelican page, inside its `Listener` and `RootPage`.
    fn pelican(&mut self) -> &mut Page {
        let root = self.page.downcast_mut::<Listener>().unwrap().page.downcast_mut::<RootPage>();
        Component::children_mut(root.unwrap()).into_iter()
            .find_map(|child| child.downcast_mut::<Page>()).unwrap()
    }

    /// Adds the bumper to a page chk just built. Each rebuild replaces the page with one
    /// without a bumper, so a page that has one is left alone. Create Event opens the settings
    /// when tapped: the page can't see the latest watched ones.
    fn install(&mut self) {
        let theme = self.theme.clone();
        let page = self.pelican();
        if page.bumper.is_some() { return; }
        let create = Box::new(|ctx: &mut Context, theme: &Theme| {
            let width = ctx.window.area().size.0;
            let form = NewEvent::form(theme, Settings::open(ctx), None, width);
            Flow::from_form(form).build(ctx, theme)(ctx, theme)
        }) as Box<dyn Callback>;
        let today = Box::new(|ctx: &mut Context, _: &Theme| ctx.emit(TodayRequested));
        page.bumper = Some(Bumper::home(
            &theme, Some(("Create Event".into(), create)), Some(("Today".into(), today)),
        ));
    }

    /// Scrolls today's row to the top of the month's scroll area, or as near as its bounds
    /// allow, from `layout`, this page's last layout. The list starts at
    /// `Event::window_start()`, today's month, so today's row is in the first section. Without
    /// that row, such as on a list built before midnight, the scroll stays where it is.
    fn scroll_to_today(&mut self, layout: &LayoutTree) -> Option<()> {
        let page = self.pelican();
        // The `Listener` and `RootPage` each lay out only the page inside them.
        let page_tree = &layout.1.first()?.1.1.first()?.1;
        let index = Component::children(page).iter().position(|child| child.is::<Content>())?;
        // As pelican's `Content::focused_input`: the scroll area, then the list it scrolls.
        let (_, scroll_tree) = page_tree.1.get(index)?.1.1.first()?;
        let (body_offset, body_tree) = scroll_tree.1.first()?;
        let (month_offset, month_tree) = body_tree.1.first()?;
        let day = Timing::today().day().to_string();
        let row = Self::row(&**page.content.children().first()?, month_tree, month_offset.1, &day)?;
        let scroll = page.content.children.scroll();
        page.content.children.set_scroll(scroll + body_offset.1 + row);
        Some(())
    }

    /// The top of the row in `item`, laid out as `tree` from `y`, titled `day` and marked
    /// "Today". It looks through a month's list section and group to their rows.
    fn row(item: &dyn Drawable, tree: &LayoutTree, y: f32, day: &str) -> Option<f32> {
        if let Some(row) = item.downcast_ref::<ListItem>() {
            return (row.title() == day && row.subtitle().ends_with("· Today")).then_some(y);
        }
        let children = item.downcast_ref::<ListItemSection>().map(Component::children)
            .or_else(|| item.downcast_ref::<ListItemGroup>().map(Component::children))
            .or_else(|| item.downcast_ref::<Group>().map(Component::children))?;
        children.into_iter().zip(&tree.1)
            .find_map(|(child, (offset, tree))| Self::row(child, tree, y + offset.1, day))
    }
}

impl Drawable for MonthPage {
    fn request_width(&mut self) -> (f32, f32) {self.page.request_width()}
    fn request_height(&mut self, width: f32) -> (f32, f32) {self.page.request_height(width)}
    fn layout(&mut self, size: (f32, f32)) -> LayoutTree {self.page.layout(size)}
    fn draw(&self, layout: &LayoutTree, offset: (f32, f32), bound: Rect) -> Vec<Instruction> {
        self.page.draw(layout, offset, bound)
    }

    fn event(&mut self, ctx: &mut Context, layout: &LayoutTree, event: Box<dyn DynEvent>) {
        match event.downcast_ref::<TodayRequested>() {
            Some(_) => {self.scroll_to_today(layout);}
            None => self.page.event(ctx, layout, event),
        }
    }

    fn changed(&mut self) -> ListenFuture<'_> {
        Box::pin(async move {
            let callback = self.page.changed().await;
            Box::new(move |target: &mut dyn Any, ctx: &mut Context| {
                let target = target.downcast_mut::<Self>().unwrap();
                callback(&mut target.page as &mut dyn Any, ctx);
                target.install();
            }) as ListenCallback
        })
    }
}

#[derive(Debug, Clone, Copy)]
struct TodayRequested;
impl events::Event for TodayRequested {
    fn pass(&self, _ctx: &mut Context, children: &mut [ChildEvent<'_, Self>]) {
        for child in children { *child.event = Some(*self); }
    }
}
