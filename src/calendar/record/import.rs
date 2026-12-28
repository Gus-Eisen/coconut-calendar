use chrono::Utc;
use ramp::maverick_os::shared::{Sharable, Shared};
use ramp::prism::air::{Air, Id, Name};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use super::{Attendee, Event, EventId, EventInit, EventRecord, Response, Role};
use crate::{EventDetails, Invitation};

impl EventRecord {
    /// Only an explicit Add can reserve an import. Calendar defaults include co-owners even
    /// for private events, so this path deliberately starts with the active owner alone.
    pub fn import(air: &Air, invitation: &Invitation) -> Result<(), &'static str> {
        let me = air.me();
        let request = Import::new(me, invitation);
        let receipt = Shared::<Imports>::new(()).update(request)?;
        let records = air.instances::<EventRecord>();
        for record in records.list().into_values() {
            let state = record.pending();
            if state.id == receipt.id {
                return Err(if state.created_on == me && !state.event.deleted && !state.replaced() {
                    "This invitation was already added. Your event hasn’t changed."
                } else {
                    "This invitation was imported before. It can’t be added again."
                });
            }
        }
        Self::persist(air, receipt.event(me, invitation));
        Ok(())
    }
}

struct Import {
    source: Id,
    details: Id,
}

impl Import {
    fn new(me: Name, invitation: &Invitation) -> Self {
        // A different organizer claiming the same UID is a conflict, never a second event.
        let source = Id::hash(&("CoconutImportV1", me.to_string(), invitation.uid()));
        let details = Id::hash(&(
            invitation.organizer().to_ascii_lowercase(), invitation.title(), invitation.timing(),
        ));
        Self { source, details }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
struct Receipt {
    details: Id,
    id: EventId,
    created: i64,
}

impl Receipt {
    fn event(self, me: Name, invitation: &Invitation) -> EventInit {
        let owner = Attendee {
            name: me, role: Role::Owner, response: Response::Accepted, calendar: false,
        };
        let event = Event {
            private: true, attendees: vec![owner], created: self.created,
            ..Event::draft(invitation.title(), invitation.timing(), &EventDetails::default())
        };
        EventInit { id: self.id, event: Box::new(event), replaces: None }
    }
}

/// Maverick saves the reservation locally before update returns. After an interrupted Add,
/// replay reconstructs the same AIR location. Only a random event ID reaches Busy or peers.
#[derive(Clone, Default, Serialize, Deserialize)]
struct Imports(BTreeMap<Id, Receipt>);

impl Sharable for Imports {
    type Init = ();
    type Request = Import;
    type Response = Result<Receipt, &'static str>;

    fn cache_key(_: &()) -> Option<String> { Some("coconut.imports.v1".into()) }
    async fn init(_: ()) -> Self { Self::default() }

    async fn handle(&mut self, request: Import) -> Self::Response {
        let receipt = self.0.entry(request.source).or_insert_with(|| Receipt {
            details: request.details, id: EventId::random(), created: Utc::now().timestamp(),
        });
        if receipt.details != request.details {
            return Err("This invitation conflicts with an earlier import. Nothing was changed.");
        }
        Ok(*receipt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ramp::prism::{air::{Contract, Metadata}, events::ChangeHandler};

    #[test]
    fn reservation_survives_restart_and_replays_one_private_event() {
        let file = include_str!("../invitation/request.ics");
        let invitation = Invitation::read(file.as_bytes()).unwrap();
        let me = Name::orange_me();
        let mut imports = Imports::default();
        let first = ChangeHandler::ready(imports.handle(Import::new(me, &invitation))).unwrap().unwrap();
        let bytes = postcard::to_allocvec(&imports).unwrap();
        let mut restored = Imports::restore(&(), &bytes);
        let retry = ChangeHandler::ready(restored.handle(Import::new(me, &invitation))).unwrap().unwrap();
        let init = first.event(me, &invitation);
        assert_eq!(Id::hash(&init), Id::hash(&retry.event(me, &invitation)));
        let stored = postcard::to_allocvec(&init).unwrap();
        for secret in ["example.invalid", "100000001", "Synthetic Coconut"] {
            for data in [&stored, &bytes] {
                assert!(!data.windows(secret.len()).any(|part| part == secret.as_bytes()));
            }
        }
        let metadata = Metadata { signer: me, timestamp: 0, confirmed: false };
        let record = EventRecord::init(init, metadata);
        let event = record.event().unwrap();
        assert_eq!(event.title(), "Coconut interoperability TEST — no meeting");
        assert_eq!(event.timing().instants().unwrap().0.to_rfc3339(), "2027-01-14T15:00:00+00:00");
        assert_eq!(event.timing().instants().unwrap().1.to_rfc3339(), "2027-01-14T15:30:00+00:00");
        assert!(event.private() && event.recurrence().is_none());
        assert!(event.link().is_none() && event.location().is_none() && event.info().is_none());
        assert_eq!(event.attendees(), &[Attendee {
            name: me, role: Role::Owner, response: Response::Accepted, calendar: false,
        }]);

        for change in [
            file.replace("organizer@", "other@"), file.replace("TEST", "CHANGED"),
            file.replace("T093000", "T094500"),
        ] {
            let changed = Invitation::read(change.as_bytes()).unwrap();
            assert!(ChangeHandler::ready(restored.handle(Import::new(me, &changed))).unwrap().is_err());
        }
        assert_eq!(postcard::to_allocvec(&restored).unwrap(), bytes);
    }
}
