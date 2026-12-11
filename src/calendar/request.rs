use chk::Context;
use chrono::{DateTime, Utc};
use ramp::prism::air::{Contract, Id, Instance, Metadata, Name};
use serde::{Deserialize, Serialize};

use std::collections::BTreeMap;

use super::{Attendee, Category, Event, EventId, EventRecord, Response, Role, Settings, Timing};

/// The first state of one meeting request's instance. `id` is random, and AIR hashes the init
/// into the location, so every `RequestInit` makes a new instance.
#[derive(Debug, Clone, Hash, Serialize, Deserialize)]
pub struct RequestInit {
    id: EventId,
    owner: Name,
    title: String,
    timing: Timing,
}

/// Postcard encodes variants by position: only append new variants, never insert or reorder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RequestAnswer {
    Accepted,
    Declined,
}

/// Postcard encodes variants by position: only append new variants, never insert or reorder.
#[derive(Debug, Clone, Hash, Serialize, Deserialize)]
pub enum RequestMessage {
    /// The owner's answer. Accepting means the owner's device already made the event.
    Answer { accepted: bool },
}

/// One new meeting that an Availability member (the requester) asks a calendar's owner for,
/// in its own instance shared with the owner. It's not part of `Busy`, whose messages only
/// its owner may send. Accepting makes a real event on the owner's calendar.
#[derive(Debug, Clone, Hash, Serialize, Deserialize)]
pub struct MeetingRequest {
    /// From `RequestInit`.
    id: EventId,
    /// The signer of the `Init`.
    requester: Name,
    owner: Name,
    title: String,
    timing: Timing,
    /// `None` while it waits; the first answer stays.
    answer: Option<RequestAnswer>,
}

impl MeetingRequest {
    /// Asks `owner` for a meeting titled `title` at `timing` and shares the request with them.
    /// `None`, making nothing, for `owner` being this user: AIR panics if an instance is shared
    /// with its own identity.
    pub fn create(ctx: &mut Context, owner: Name, title: String, timing: Timing) -> Option<Instance<MeetingRequest>> {
        if owner == ctx.air.me() { return None; }
        let init = RequestInit { id: EventId::random(), owner, title, timing };
        let request = ctx.air.instances::<MeetingRequest>().create(init);
        request.share(owner);
        Some(request)
    }

    /// Makes the event first, then sends the answer, so a lost answer leaves the request
    /// waiting (it could be accepted again, making a second event) and never loses the event.
    /// The event has the request's title and time; the owner's People defaults are on it as
    /// `EventRecord::create` adds them, and the requester as a Viewer who has already accepted.
    /// Nothing happens unless it still waits and `shows_to_owner`.
    pub fn accept(ctx: &mut Context, request: &mut Instance<MeetingRequest>, settings: &Instance<Settings>) {
        let me = ctx.air.me();
        let state = request.pending().clone();
        let shown = state.shows_to_owner(me, &settings.pending(), request.id(), Utc::now());
        if state.answer.is_some() || !shown { return; }
        let requester = Attendee {
            name: state.requester, role: Role::Viewer, response: Response::Accepted, calendar: false,
        };
        let event = Event {
            title: state.title,
            timing: state.timing,
            location: None,
            info: None,
            attendees: vec![],
            link: None,
            recurrence: None,
            category: Category::Personal,
            time_proposals: vec![],
            occurrence_responses: BTreeMap::new(),
            private: false,
            deleted: false,
            // Placeholders: `apply` sets both from the sender, and `create_with` the time.
            created_by: me,
            last_changed_by: me,
            created: 0,
        };
        EventRecord::create_with(ctx, settings, event, vec![requester]);
        request.send(RequestMessage::Answer { accepted: true });
    }

    /// Sends nothing else: no event is made. Nothing happens once it's answered.
    pub fn decline(request: &mut Instance<MeetingRequest>) {
        let waiting = request.pending().answer.is_none();
        if waiting { request.send(RequestMessage::Answer { accepted: false }); }
    }

    pub fn id(&self) -> EventId { self.id }
    pub fn requester(&self) -> Name { self.requester }
    pub fn owner(&self) -> Name { self.owner }
    pub fn title(&self) -> &str { &self.title }
    pub fn timing(&self) -> &Timing { &self.timing }
    pub fn answer(&self) -> Option<RequestAnswer> { self.answer }

    /// Whether the views can show it: a title of 1 to 100 characters and a valid set time.
    /// `init` can't refuse a request, so every view checks this first; `Timing::instants`
    /// panics on a timing `is_valid` refuses.
    pub fn is_valid(&self) -> bool {
        let length = self.title.chars().count();
        (1..=100).contains(&length) && matches!(self.timing, Timing::Timed { .. })
            && self.timing.is_valid()
    }

    /// Whether this user `me`, its owner, sees it (instance `instance`) at `now`: valid, not
    /// ended, from someone who is an Availability member in People now and isn't hidden. One
    /// from anyone else is hidden, not deleted.
    pub fn shows_to_owner(&self, me: Name, settings: &Settings, instance: Id, now: DateTime<Utc>) -> bool {
        let member = settings.defaults().get(&self.requester) == Some(&Role::Availability);
        self.owner == me && member && !settings.hidden(instance, self.requester)
            && self.unended(now)
    }

    /// Whether this user `me` sent it to `owner` and it's valid and not ended at `now`.
    pub fn shows_to_requester(&self, me: Name, owner: Name, now: DateTime<Utc>) -> bool {
        self.requester == me && self.owner == owner && self.unended(now)
    }

    /// Valid, and its time hasn't ended at `now`.
    fn unended(&self, now: DateTime<Utc>) -> bool {
        self.is_valid() && self.timing.instants().is_some_and(|(_, end)| end > now)
    }
}

impl Contract for MeetingRequest {
    type Init = RequestInit;
    type Message = RequestMessage;
    type Result = ();

    fn id() -> Id { Id::hash("CoconutRequestV7") }

    /// The signer is the requester. The title is trimmed; one the views can't show is kept
    /// anyway, since `init` can't refuse it (see `is_valid`).
    fn init(init: RequestInit, metadata: Metadata) -> Self {
        let RequestInit { id, owner, title, timing } = init;
        let title = title.trim().to_string();
        MeetingRequest { id, requester: metadata.signer, owner, title, timing, answer: None }
    }

    /// Only the owner answers, so a requester can't answer their own request, and only once.
    fn apply(&mut self, message: RequestMessage, metadata: Metadata) {
        if metadata.signer != self.owner || self.answer.is_some() { return; }
        match message {
            RequestMessage::Answer { accepted } => {
                self.answer = Some(match accepted {
                    true => RequestAnswer::Accepted,
                    false => RequestAnswer::Declined,
                });
            }
        }
    }
}
