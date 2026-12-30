use async_channel::{Receiver, Sender};
use chk::{Action, Activity, App, Display, Name, Utility};
use chrono::Timelike;
use pelican_chk::{ActivityView, Application, Color, Theme};
use pelican_ui::theme::Button;
use prism::{Context, drawable::{Component, Drawable}, events::{OnChange, on_change}};
use ptsd::layout::Stack;
use std::{fs::File, os::fd::{FromRawFd, RawFd}, sync::LazyLock};

use crate::{CoconutCalendar, EventRecord, EventScreen, Invitation};

#[cfg(target_os = "ios")]
unsafe extern "C" {
    fn coconut_invitation_scene() -> *const std::ffi::c_void;
}

type Preview = Result<Invitation, &'static str>;

// UIKit may deliver a file before Prism has constructed the first page.
static INBOX: LazyLock<(Sender<Preview>, Receiver<Preview>)> =
    LazyLock::new(|| async_channel::bounded(1));

impl prism::Application for CoconutCalendar {
    fn name() -> String { <Self as App>::name() }

    fn new(ctx: &mut Context) -> impl Drawable {
        #[cfg(target_os = "ios")]
        unsafe { coconut_invitation_scene(); }
        let assets = vec![include_dir::include_dir!("$CARGO_MANIFEST_DIR/resources")];
        Calendar {
            layout: Stack::fill(), app: Application::new::<Self>(ctx, &assets),
            inbox: INBOX.1.clone(),
        }
    }
}

#[derive(Clone, Debug, Component)]
struct Calendar {
    layout: Stack,
    app: Application,
    #[skip] inbox: Receiver<Preview>,
}

#[on_change(async { self.inbox.recv().await.unwrap() })]
impl OnChange<Preview> for Calendar {
    fn on_change(&mut self, ctx: &mut Context, preview: Preview) {
        let mut theme = ctx.resource::<Theme>().unwrap();
        // Keep the white action label legible against Coconut red.
        Button::map(theme.colors_mut(), true, Color::from_hex("#cd2932", 255));
        ActivityView::show(ctx, &theme, Self::activity(ctx.air.me(), preview), None);
    }
}

impl Calendar {
    fn activity(owner: Name, preview: Preview) -> Activity {
        let invitation = match preview {
            Ok(invitation) => invitation,
            Err(message) => {
                let close = Action::run("Close", |_| Ok(chk::Outcome::Back(1)));
                return Activity::view(Some(close), None, None, move |_| {
                    ("Invitation".into(), None, vec![Display::text(message)])
                });
            }
        };
        let review = Self::review(&invitation);
        let add = Action::run("Add to Calendar", move |ctx| {
            let air = ctx.air();
            if air.me() != owner {
                return Err("Your profile changed. Open the invitation again.".into());
            }
            EventRecord::import(&air, &invitation)?;
            Ok(EventScreen::done("Invitation", "Private event added. No RSVP was sent."))
        });
        Activity::view(Some(add), None, None, move |_| review.clone())
    }

    fn review(invitation: &Invitation) -> (String, Option<Utility>, Vec<Display>) {
        let (start, end) = (invitation.start(), invitation.end());
        let format = if start.second() == 0 && end.second() == 0 {
            "%b %-d, %Y · %-I:%M %p %Z"
        } else {
            "%b %-d, %Y · %-I:%M:%S %p %Z"
        };
        let details = vec![
            Display::data("Unverified event", invitation.title(), vec![]),
            Display::data("When", format!(
                "Starts {}\nEnds {}\n{}", start.format(format), end.format(format), start.timezone(),
            ), vec![]),
            Display::data("Organizer (unverified)", invitation.organizer(), vec![]),
            Display::text("Adds a private copy. No guests are invited and no RSVP is sent."),
            Display::text("If you share availability, this time will appear as busy."),
        ];
        ("Invitation".into(), Some(("close".into(), Action::Cancel, false)), details)
    }
}

/// # Safety
/// Transfer one open descriptor, or a negative value when no file could be opened.
#[unsafe(no_mangle)]
unsafe extern "C" fn coconut_invitation_open(fd: RawFd) {
    let one = "Open one invitation at a time.";
    let preview = match fd {
        -2 => Err(one),
        ..0 => Err("Coconut couldn’t read the invitation. Open a local .ics file from Files."),
        _ => {
            let file = unsafe { File::from_raw_fd(fd) };
            file.metadata().ok().filter(|info| info.is_file())
                .and_then(|_| Invitation::read(file))
                .ok_or("Open one new, non-repeating invitation up to 64 KB with a start and end in \
                    UTC or an unambiguous named time zone. Updates and cancellations aren’t supported.")
        }
    };
    if INBOX.0.try_send(preview).is_err() { INBOX.0.force_send(Err(one)).unwrap(); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::IntoRawFd;

    #[test]
    fn file_delivery_opens_a_review_only_and_rejects_unreadable_or_multiple_files() {
        let open = || {
            let file = File::open("src/calendar/invitation/request.ics").unwrap();
            unsafe { coconut_invitation_open(file.into_raw_fd()); }
        };
        open();
        let preview = INBOX.1.try_recv().unwrap();
        let (_, utility, details) = Calendar::review(preview.as_ref().unwrap());
        let Some((icon, Action::Cancel, false)) = utility else { panic!() };
        assert_eq!(icon, "close");
        let text = details.iter().map(|item| match item {
            Display::Data { label, body, actions, .. } => {
                assert!(actions.is_empty());
                format!("{label}\n{body}")
            }
            Display::Text(text) => text.clone(),
            _ => unreachable!(),
        }).collect::<Vec<_>>().join("\n");
        for value in [
            "Coconut interoperability TEST — no meeting", "Jan 14, 2027 · 9:00 AM CST",
            "Jan 14, 2027 · 9:30 AM CST", "America/Chicago",
            "Organizer (unverified)\norganizer@example.invalid", "no RSVP is sent",
        ] {
            assert!(text.contains(value), "{value}");
        }
        for private in ["example-event-01", "100000001", "guest@", "Synthetic Coconut"] {
            assert!(!text.contains(private));
        }
        let activity = Calendar::activity(Name::orange_me(), preview);
        let Activity::View {
            primary: Some(add), secondary: None, instances: None, ..
        } = activity else { panic!() };
        assert_eq!(add.label(), "Add to Calendar");
        drop(add);
        open();
        open();
        let multiple = INBOX.1.try_recv().unwrap();
        assert!(matches!(multiple, Err("Open one invitation at a time.")));
        for fd in [-1, -2, File::open("src/calendar/invitation").unwrap().into_raw_fd()] {
            unsafe { coconut_invitation_open(fd); }
            let preview = INBOX.1.try_recv().unwrap();
            assert!(preview.is_err());
            let activity = Calendar::activity(Name::orange_me(), preview);
            let Activity::View { primary: Some(close), secondary: None, .. } = activity else {
                panic!()
            };
            assert_eq!(close.label(), "Close");
        }
    }
}
