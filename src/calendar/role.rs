use serde::{Deserialize, Serialize};

/// What a person on an event may do, and how much of it they see. Least powerful first, so
/// the derived order ranks them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Role {
    Availability,
    Viewer,
    Editor,
    Owner,
}

impl Role {
    /// In the order the role lists show them: least powerful first, so it's the default.
    pub fn options() -> [Role; 4] { [Role::Availability, Role::Viewer, Role::Editor, Role::Owner] }

    pub fn label(self) -> &'static str {
        match self {
            Role::Availability => "Availability",
            Role::Viewer => "Viewer",
            Role::Editor => "Editor",
            Role::Owner => "Owner",
        }
    }

    /// The role list's subtitle.
    pub fn description(self) -> &'static str {
        match self {
            Role::Availability => "Can propose a new meeting in a free slot. Sees when you're busy.",
            Role::Viewer => "Sees event details. Can't make changes.",
            Role::Editor => "Can create and change events. Doesn't see private events.",
            Role::Owner => "Full control; sees private events.",
        }
    }

    /// The person page's "Can" row.
    pub fn abilities(self) -> &'static str {
        match self {
            Role::Availability => "Propose meetings",
            Role::Viewer => "Nothing; view only",
            Role::Editor => "Add and edit events",
            Role::Owner => "Everything",
        }
    }

    /// The People list's subtitle for someone with this role on this user's calendar.
    pub fn on_yours(self) -> &'static str {
        match self {
            Role::Availability => "Sees your availability",
            Role::Viewer => "Sees your calendar",
            Role::Editor => "Can edit your calendar",
            Role::Owner => "Co-owns your calendar",
        }
    }

    /// The People list's subtitle for a calendar shared with this user with this role.
    pub fn on_theirs(self) -> &'static str {
        match self {
            Role::Availability => "You see their availability",
            Role::Viewer => "You can see their calendar",
            Role::Editor => "You can edit their calendar",
            Role::Owner => "You co-own their calendar",
        }
    }

    pub fn visibility(self) -> Visibility {
        match self {
            Role::Availability => Visibility::FreeBusy,
            Role::Viewer | Role::Editor => Visibility::Details,
            Role::Owner => Visibility::Private,
        }
    }

    pub fn allows(self, action: Action) -> bool {
        match self {
            Role::Availability => action == Action::ProposeTime,
            Role::Viewer => false,
            Role::Editor => !matches!(action, Action::Privacy | Action::Members),
            Role::Owner => true,
        }
    }
}

/// How much of a calendar a role sees. Reads can't be checked, so it's enforced by who is given
/// which instance: see `Event::may_hold` and `Busy`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Visibility {
    None,
    FreeBusy,
    Details,
    Private,
}

impl Visibility {
    /// The person page's "Sees" row.
    pub fn label(self) -> &'static str {
        match self {
            Visibility::None => "Nothing",
            Visibility::FreeBusy => "Busy times only",
            Visibility::Details => "Event details",
            Visibility::Private => "Private events",
        }
    }
}

/// What a message does, for the role check in `EventRecord::apply`. Not chk's UI `Action`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Create,
    Delete,
    Title,
    Time,
    Info,
    Location,
    Recurrence,
    Attendee,
    Link,
    ProposeTime,
    Privacy,
    Category,
    /// Adding people, changing their roles and removing them.
    Members,
}
