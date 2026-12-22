use ramp::prism::air::{Air, Contract, Id, Instance, Metadata, Name};
use serde::{Deserialize, Serialize};

use std::collections::{BTreeMap, BTreeSet};

use super::Role;

/// Postcard encodes variants by position: only append new variants, never insert or reorder.
#[derive(Debug, Clone, Hash, Serialize, Deserialize)]
pub enum SettingsMessage {
    /// Adds `name` as a default, or changes their role.
    SetDefault { name: Name, role: Role },
    RemoveDefault { name: Name },
    HideEvent { instance: Id },
    UnhideEvent { instance: Id },
    HideSender { name: Name },
    UnhideSender { name: Name },
    /// An empty `nickname`, once trimmed, clears it instead.
    SetNickname { name: Name, nickname: String },
    ClearNickname { name: Name },
    /// Shows the events of `owner`'s calendar, shared with this user (`Event::layer`).
    ShowCalendar { owner: Name },
    HideCalendar { owner: Name },
}

/// One user's private settings: the People tab's default roles, nicknames, the shared calendars
/// shown and the hide list. `init` is always `()`, so every device signed in as the same user
/// opens the same instance. It's never shared with anyone.
#[derive(Debug, Clone, Hash, Serialize, Deserialize)]
pub struct Settings {
    creator: Name,
    /// Who gets every new event, and with which role. Never the creator.
    defaults: BTreeMap<Name, Role>,
    /// Event instances (`Instance::id`) this user hid.
    hidden_events: BTreeSet<Id>,
    /// People whose events this user hid.
    hidden_senders: BTreeSet<Name>,
    /// Names this user gave people, shown instead of their username. Never the creator.
    nicknames: BTreeMap<Name, String>,
    /// Owners whose calendars, shared with this user, show. Any other starts hidden.
    shown_calendars: BTreeSet<Name>,
}

impl Settings {
    /// This user's settings. The location is `hash((), signer)`, so every device signed in as
    /// the same user opens the same instance. One this device holds is reused, not created
    /// again: `create` on an existing instance still wakes the views watching `Settings`, so a
    /// view build that opens them would rebuild forever.
    pub fn open(air: &Air) -> Instance<Settings> {
        let (me, instances) = (air.me(), air.instances::<Settings>());
        instances.list().into_values().find(|settings| settings.pending().creator == me)
            .unwrap_or_else(|| instances.create(()))
    }

    pub fn defaults(&self) -> &BTreeMap<Name, Role> { &self.defaults }
    pub fn hidden_events(&self) -> &BTreeSet<Id> { &self.hidden_events }
    pub fn hidden_senders(&self) -> &BTreeSet<Name> { &self.hidden_senders }

    pub fn calendar_shown(&self, owner: Name) -> bool { self.shown_calendars.contains(&owner) }

    pub fn nickname(&self, name: Name) -> Option<&str> {
        self.nicknames.get(&name).map(String::as_str)
    }

    /// Whether the event instance `instance`, made by `sender`, was hidden.
    pub fn hidden(&self, instance: Id, sender: Name) -> bool {
        self.hidden_events.contains(&instance) || self.hidden_senders.contains(&sender)
    }
}

impl Contract for Settings {
    type Init = ();
    type Message = SettingsMessage;
    type Result = ();

    fn id() -> Id { Id::hash("CoconutSettingsV6") }

    fn init(_init: (), metadata: Metadata) -> Self {
        Settings {
            creator: metadata.signer,
            defaults: BTreeMap::new(),
            hidden_events: BTreeSet::new(),
            hidden_senders: BTreeSet::new(),
            nicknames: BTreeMap::new(),
            shown_calendars: BTreeSet::new(),
        }
    }

    /// Only the creator can change their own settings.
    fn apply(&mut self, message: SettingsMessage, metadata: Metadata) {
        if metadata.signer != self.creator { return; }
        match message {
            SettingsMessage::SetDefault { name, role } => {
                if name != self.creator { self.defaults.insert(name, role); }
            }
            SettingsMessage::RemoveDefault { name } => { self.defaults.remove(&name); }
            SettingsMessage::HideEvent { instance } => { self.hidden_events.insert(instance); }
            SettingsMessage::UnhideEvent { instance } => { self.hidden_events.remove(&instance); }
            SettingsMessage::HideSender { name } => { self.hidden_senders.insert(name); }
            SettingsMessage::UnhideSender { name } => { self.hidden_senders.remove(&name); }
            SettingsMessage::SetNickname { name, nickname } => match nickname.trim() {
                "" => { self.nicknames.remove(&name); }
                nickname => {
                    if name != self.creator { self.nicknames.insert(name, nickname.to_string()); }
                }
            },
            SettingsMessage::ClearNickname { name } => { self.nicknames.remove(&name); }
            SettingsMessage::ShowCalendar { owner } => { self.shown_calendars.insert(owner); }
            SettingsMessage::HideCalendar { owner } => { self.shown_calendars.remove(&owner); }
        }
    }
}
