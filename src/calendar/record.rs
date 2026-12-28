use chk::profile::Profile;
use chrono::{DateTime, NaiveDate, Utc};
use chrono_tz::Tz;
use ramp::prism::air::{Air, Contract, Id, Instance, Metadata, Name};
use serde::{Deserialize, Serialize};

use std::collections::{BTreeMap, BTreeSet};

use super::{
    Action, Attendee, Busy, Category, Event, EventId, Exception, Override, Recurrence, Response,
    Role, Settings, TimeProposal, Timing,
};

mod import;

/// AIR hashes the whole init into the location. Replaying an import must reuse it exactly.
#[derive(Debug, Clone, Hash, Serialize, Deserialize)]
pub struct EventInit {
    id: EventId,
    event: Box<Event>,
    /// Set on a re-key: the event this instance takes over from.
    replaces: Option<EventId>,
}

/// Postcard encodes variants by position: only append new variants, never insert or reorder.
#[derive(Debug, Clone, Hash, Serialize, Deserialize)]
pub enum EventMessage {
    /// Marks the whole event deleted; this is also how it's cancelled.
    Delete,
    SetTitle { title: String },
    SetTiming { timing: Timing },
    SetLocation { location: Option<String> },
    SetInfo { info: Option<String> },
    SetLink { link: Option<String> },
    SetCategory { category: Category },
    SetPrivate { private: bool },
    /// `None` stops the event repeating.
    SetRecurrence { recurrence: Option<Recurrence> },
    /// Cancels one occurrence for good, identified by its original date `date`.
    CancelOccurrence { date: NaiveDate },
    /// Replaces the occurrence's changes with `changes`.
    ChangeOccurrence { date: NaiveDate, changes: Override },
    /// Removes the occurrence's changes, so it matches the series again.
    RestoreOccurrence { date: NaiveDate },
    AddAttendee { name: Name, role: Role },
    SetAttendeeRole { name: Name, role: Role },
    RemoveAttendee { name: Name },
    /// The sender's own answer to the whole event.
    Respond { response: Response },
    /// The event moved to the instance whose `EventId` is `by`; this one takes no more changes.
    MarkReplaced { by: EventId },
    /// The occurrence on its original date `date` moved to its own event, `by`.
    DetachOccurrence { date: NaiveDate, by: EventId },
    /// The sender's own answer to the occurrence on its original date `date`.
    RespondOccurrence { date: NaiveDate, response: Response },
    /// Suggests `timing` for the whole event, or for the occurrence on its original date.
    ProposeTime { occurrence: Option<NaiveDate>, timing: Timing },
    /// A counterparty agrees to, or declines, `proposer`'s proposal for `occurrence`.
    AnswerProposal { proposer: Name, occurrence: Option<NaiveDate>, agree: bool },
}

/// One event in its own AIR instance, shared with everyone on its role list. Deleting only
/// marks it; AIR never erases data.
#[derive(Debug, Clone, Hash, Serialize, Deserialize)]
pub struct EventRecord {
    /// From `EventInit`; `replaces` and `replaced_by` refer to events by it.
    id: EventId,
    event: Event,
    /// Who made this instance (the signer of its `Init`). Used to show where an event came
    /// from and for the contacts-only filter, never for permissions.
    created_on: Name,
    replaces: Option<EventId>,
    replaced_by: Option<EventId>,
}

impl EventRecord {
    /// Makes a new event this user owns. Everyone in the People tab's defaults who may hold it
    /// (`Event::may_hold`) is on it with their default role, and it's shared with them.
    pub fn create(air: &Air, settings: &Instance<Settings>, event: Event) -> Instance<EventRecord> {
        Self::create_with(air, settings, event, vec![])
    }

    /// `create`, with `extra` entries after the defaults, each kept only if it may hold the
    /// event and isn't this user. An accepted meeting request adds its requester this way.
    pub fn create_with(air: &Air, settings: &Instance<Settings>, event: Event, extra: Vec<Attendee>) -> Instance<EventRecord> {
        let me = air.me();
        let owner =
            Attendee { name: me, role: Role::Owner, response: Response::Accepted, calendar: false };
        let defaults = settings.pending().defaults().clone();
        let invited = defaults.into_iter()
            .filter(|(name, _)| *name != me)
            .map(|(name, role)| {
                Attendee { name, role, response: Response::Pending, calendar: true }
            })
            .chain(extra.into_iter().filter(|attendee| attendee.name != me))
            .filter(|attendee| event.may_hold(attendee));
        let attendees = [owner].into_iter().chain(invited).collect();
        Self::open(air, Event { attendees, created: Utc::now().timestamp(), ..event }, None).1
    }

    /// Takes `name` off the event. If the event is over, it just drops them. Otherwise it
    /// moves to a new instance they don't hold: a copy without them, with the rest of the role
    /// list unchanged, shared with everyone left; then the old one is marked replaced (by the
    /// new `EventId` only, never its location). An Owner can't be removed, and nothing happens
    /// unless this user may manage attendees, so no instance is made that `apply` would ignore.
    pub fn remove_attendee(air: &Air, record: &mut Instance<EventRecord>, name: Name) {
        let (old, event) = {
            let state = record.pending();
            if state.replaced_by.is_some() || state.event.deleted { return; }
            (state.id, state.event.clone())
        };
        let me = air.me();
        let manager = event.allows(me, &[Action::Attendee]);
        // An Editor leaves by hiding the layer or declining, not by removing their own row.
        if !manager || name == me || event.role(name).is_none_or(|role| role == Role::Owner) {
            return;
        }
        if event.is_over(Utc::now()) {
            record.send(EventMessage::RemoveAttendee { name });
            return;
        }
        let attendees = event.attendees.iter().copied()
            .filter(|attendee| attendee.name != name).collect();
        let (by, _) = Self::open(air, Event { attendees, ..event }, Some(old));
        record.send(EventMessage::MarkReplaced { by });
    }

    /// Invites `invitees` to the occurrence on `date` alone. It becomes a standalone event (no
    /// repeat) with the occurrence's values and the series' role list, plus each invitee as a
    /// pending Viewer, shared with everyone on it; only then is the series told to drop that
    /// day. If that second message is lost, the occurrence shows twice, never zero times.
    /// `None`, sending nothing, unless this user may both delete and manage attendees on a
    /// repeating series that still has that occurrence, and at least one invitee is new to it.
    /// A private series' copy stays private: invitees aren't `calendar: true` entries. The
    /// attendees' answers for the occurrence become their answers to the new event, and its
    /// open proposals become proposals for the whole new event, with their approvals.
    pub fn detach_occurrence(
        air: &Air, series: &mut Instance<EventRecord>, date: NaiveDate, invitees: &[Name],
    ) -> Option<Instance<EventRecord>> {
        let me = air.me();
        let event = {
            let state = series.pending();
            if state.replaced_by.is_some() || state.event.deleted { return None; }
            state.event.clone()
        };
        let manager = event.allows(me, &[Action::Delete, Action::Attendee]);
        if event.recurrence.is_none() || !manager { return None; }
        // `None` if the rule doesn't pick `date` or the occurrence is cancelled or detached.
        let mut single = Event { recurrence: None, ..event.effective(date)? };
        let answers = event.occurrence_responses.get(&date).cloned().unwrap_or_default();
        for attendee in &mut single.attendees {
            if let Some(response) = answers.get(&attendee.name) { attendee.response = *response; }
        }
        single.occurrence_responses = BTreeMap::new();
        single.time_proposals = event.time_proposals.iter()
            .filter(|proposal| proposal.occurrence == Some(date))
            .map(|proposal| TimeProposal { occurrence: None, ..proposal.clone() })
            .collect();
        single.created = Utc::now().timestamp();
        let before = single.attendees.len();
        for name in invitees.iter().copied() {
            let invited = Attendee::invited(name, Role::Viewer);
            if name != me && single.role(name).is_none() && single.may_hold(&invited) {
                single.attendees.push(invited);
            }
        }
        if single.attendees.len() == before { return None; }
        // Not a re-key: with `replaces` set, the new event would hide the whole series.
        let (by, record) = Self::open(air, single, None);
        series.send(EventMessage::DetachOccurrence { date, by });
        Some(record)
    }

    /// "This and following events" from the occurrence whose original date is `from`: applies
    /// `changes` to them, or deletes them when it's `None`. From the first occurrence that's the
    /// whole series, so it's changed or deleted directly. Deleting the rest only ends the
    /// series the day before `from`. Changing them makes the rest a new series (`Event::split`)
    /// with `changes` applied, made and shared first; then its exceptions and this user's own
    /// single answers are sent to it, as a new event can't start with them, and only then is
    /// the old series told to end. If that last message is lost, the rest shows twice, never
    /// zero times. Sends nothing unless this user may change the repeat and everything
    /// `changes` sets (`Delete` when deleting), `changes` sets something, and its new time
    /// still fits the rule. Returns the new series' record only when the rest was split off.
    pub fn split_series(air: &Air, series: &mut Instance<EventRecord>, from: NaiveDate, changes: Option<Override>) -> Option<Instance<EventRecord>> {
        let me = air.me();
        let event = {
            let state = series.pending();
            if state.replaced_by.is_some() || state.event.deleted { return None; }
            state.event.clone()
        };
        let mut actions = changes.as_ref().map_or(vec![Action::Delete], Override::actions);
        if actions.is_empty() { return None; }
        actions.push(Action::Recurrence);
        let start = event.timing.start_date();
        let first = event.recurrence.as_ref().and_then(|rule| rule.first(start));
        if !event.allows(me, &actions) || first.is_none() { return None; }
        let text = |value: Option<&str>| value.map(str::to_string);
        if first == Some(from) {
            let messages = match changes {
                None => vec![EventMessage::Delete],
                Some(changes) => [
                    changes.title().map(|title| EventMessage::SetTitle { title: title.into() }),
                    changes.location().map(|location| {
                        EventMessage::SetLocation { location: text(location) }
                    }),
                    changes.info().map(|info| EventMessage::SetInfo { info: text(info) }),
                    changes.link().map(|link| EventMessage::SetLink { link: text(link) }),
                    changes.timing().map(|timing| EventMessage::SetTiming { timing: *timing }),
                ].into_iter().flatten().collect(),
            };
            for message in messages { series.send(message); }
            return None;
        }
        let (head, mut tail) = event.split(from)?;
        let end = EventMessage::SetRecurrence { recurrence: Some(head) };
        let Some(changes) = changes else {
            series.send(end);
            return None;
        };
        if let Some(title) = changes.title() { tail.title = title.to_string(); }
        if let Some(location) = changes.location() { tail.location = text(location); }
        if let Some(info) = changes.info() { tail.info = text(info); }
        if let Some(link) = changes.link() { tail.link = text(link); }
        if let Some(timing) = changes.timing() {
            // `retime` ignores a time the moved rule doesn't fit.
            tail.retime(*timing);
            if tail.timing != *timing { return None; }
        }
        let exceptions = tail.recurrence.as_mut()
            .map(|rule| std::mem::take(rule.exceptions_mut())).unwrap_or_default();
        let answers = std::mem::take(&mut tail.occurrence_responses);
        tail.created = Utc::now().timestamp();
        let (_, mut record) = Self::open(air, tail, None);
        for (date, exception) in exceptions {
            record.send(match exception {
                Exception::Cancelled => EventMessage::CancelOccurrence { date },
                Exception::Changed(changes) => EventMessage::ChangeOccurrence { date, changes },
                Exception::Detached { by } => EventMessage::DetachOccurrence { date, by },
            });
        }
        // Others' single answers can't be sent for them; they fall back to their whole answer.
        for (date, answers) in answers {
            if let Some(response) = answers.get(&me).copied() {
                record.send(EventMessage::RespondOccurrence { date, response });
            }
        }
        series.send(end);
        Some(record)
    }

    /// Stops sharing upcoming events: takes `name` off every event this user holds that isn't
    /// deleted, replaced or over, where they're on the role list but not as an Owner and this
    /// user may manage attendees, each through `remove_attendee`. Past events are left alone.
    /// Returns how many. They keep anything they already saw. People's Remove and its change to
    /// Availability call it.
    pub fn stop_sharing(air: &Air, name: Name) -> usize {
        let (me, now) = (air.me(), Utc::now());
        let mut count = 0;
        for mut record in air.instances::<EventRecord>().list().into_values() {
            let removable = {
                let state = record.pending();
                let event = &state.event;
                state.replaced_by.is_none() && !event.deleted && !event.is_over(now)
                    && event.role(name).is_some_and(|role| role != Role::Owner)
                    && event.allows(me, &[Action::Attendee])
            };
            if removable {
                Self::remove_attendee(air, &mut record, name);
                count += 1;
            }
        }
        count
    }

    /// From `EventInit`; a re-key changes it.
    pub fn id(&self) -> EventId { self.id }
    /// `None` once it's deleted.
    pub fn event(&self) -> Option<&Event> { (!self.event.deleted).then_some(&self.event) }
    /// Whether the event moved to a new instance.
    pub fn replaced(&self) -> bool { self.replaced_by.is_some() }
    /// Who made this instance: the sender Block and the hide list go by.
    pub fn created_on(&self) -> Name { self.created_on }

    /// Makes an instance holding `event` and shares it with everyone on its role list who may
    /// hold it (`Event::may_hold`), except this user: AIR panics if an instance is shared with
    /// its own identity.
    fn open(air: &Air, event: Event, replaces: Option<EventId>) -> (EventId, Instance<EventRecord>) {
        let id = EventId::random();
        (id, Self::persist(air, EventInit { id, event: Box::new(event), replaces }))
    }

    fn persist(air: &Air, init: EventInit) -> Instance<EventRecord> {
        let (me, event) = (air.me(), &init.event);
        let names = event.attendees.iter()
            .filter(|attendee| attendee.name != me && event.may_hold(attendee))
            .map(|attendee| attendee.name)
            .collect::<BTreeSet<_>>();
        let record = air.instances::<EventRecord>().create(init);
        for name in names { record.share(name); }
        record
    }

    /// `init`'s copy of the sent event, cleaned as the edit messages clean their values. One
    /// that can't be stored (blank title, invalid timing or repeat rule) is kept deleted, since
    /// `init` can't refuse it. A new event can't start with exceptions or answers to single
    /// occurrences, and `signer` becomes its creator, and its Owner if it names none. A re-key
    /// (`rekey`) keeps its exceptions and single answers that still fit, its creator and its
    /// role list exactly as sent. Proposals are kept if their timing is valid and their
    /// proposer may still propose (a detached occurrence brings its own), and any that
    /// everyone has already agreed to go through.
    fn first(event: Event, signer: Name, rekey: bool) -> Event {
        let exceptions =
            event.recurrence.as_ref().is_some_and(|rule| !rule.exceptions().is_empty());
        let start = event.timing.start_date();
        let recurrence = event.recurrence.clone().map(Recurrence::normalised).map(|mut rule| {
            let exceptions = std::mem::take(rule.exceptions_mut()).into_iter()
                .filter_map(|(date, exception)| match exception {
                    Exception::Changed(changes) => {
                        Some((date, Exception::Changed(changes.normalised()?)))
                    }
                    exception @ (Exception::Cancelled | Exception::Detached { .. }) => {
                        Some((date, exception))
                    }
                })
                .collect();
            *rule.exceptions_mut() = exceptions;
            // Working out an invalid rule's dates could panic (an `interval` of 0), and `valid`
            // below stores such an event deleted anyway.
            match rule.is_valid(&event.timing) {
                true => rule.pruned(start),
                false => rule,
            }
        });
        let valid = !event.title.trim().is_empty() && event.timing.is_valid()
            && (rekey || !exceptions)
            && recurrence.as_ref().is_none_or(|rule| rule.is_valid(&event.timing));
        let mut attendees = event.attendees.clone();
        if !rekey && !attendees.iter().any(|attendee| attendee.role == Role::Owner) {
            let owner = Attendee {
                name: signer, role: Role::Owner, response: Response::Accepted, calendar: false,
            };
            attendees.insert(0, owner);
        }
        let event = Event {
            title: event.title.trim().to_string(),
            location: event.location.as_deref().and_then(Event::optional),
            info: event.info.as_deref().and_then(Event::optional),
            link: event.link.as_deref().and_then(Event::optional),
            attendees,
            recurrence,
            occurrence_responses: if rekey { event.occurrence_responses } else { BTreeMap::new() },
            deleted: !valid,
            created_by: if rekey { event.created_by } else { signer },
            last_changed_by: signer,
            ..event
        };
        let mut event = Event { private: event.private && event.may_be_private(), ..event };
        let proposals = std::mem::take(&mut event.time_proposals);
        // A deleted event's rule may be invalid, and working out its occurrences could panic.
        if event.deleted {
            event.occurrence_responses.clear();
            return event;
        }
        event.time_proposals = proposals.into_iter()
            .filter(|proposal| {
                proposal.timing.is_valid() && event.allows(proposal.proposer, &[Action::ProposeTime])
            })
            .collect();
        event.prune_occurrences();
        event.settle();
        event
    }

    /// What `message` needs the sender's role to allow. Changing or restoring an occurrence
    /// needs one action per field it sets or clears, and detaching one needs both `Delete` and
    /// `Attendee`. Empty (so it's ignored) for restoring an occurrence that wasn't changed, a
    /// change that sets nothing, and the answers (`Respond`, `RespondOccurrence` and
    /// `AnswerProposal`), which `apply` checks on its own.
    fn actions(&self, message: &EventMessage) -> Vec<Action> {
        let action = match message {
            EventMessage::Delete | EventMessage::CancelOccurrence { .. } => Action::Delete,
            EventMessage::SetTitle { .. } => Action::Title,
            EventMessage::SetTiming { .. } => Action::Time,
            EventMessage::SetLocation { .. } => Action::Location,
            EventMessage::SetInfo { .. } => Action::Info,
            EventMessage::SetLink { .. } => Action::Link,
            EventMessage::SetCategory { .. } => Action::Category,
            EventMessage::SetPrivate { .. } => Action::Privacy,
            EventMessage::SetRecurrence { .. } => Action::Recurrence,
            EventMessage::ChangeOccurrence { changes, .. } => return changes.actions(),
            EventMessage::RestoreOccurrence { date } => {
                return self.event.changes(*date).map(Override::actions).unwrap_or_default();
            }
            EventMessage::AddAttendee { .. } | EventMessage::RemoveAttendee { .. }
            | EventMessage::MarkReplaced { .. } => Action::Attendee,
            // Only an Owner changes roles.
            EventMessage::SetAttendeeRole { .. } => Action::Members,
            EventMessage::Respond { .. } | EventMessage::RespondOccurrence { .. }
            | EventMessage::AnswerProposal { .. } => return vec![],
            EventMessage::DetachOccurrence { .. } => return vec![Action::Delete, Action::Attendee],
            EventMessage::ProposeTime { .. } => Action::ProposeTime,
        };
        vec![action]
    }

    /// Applies a message `apply` has already checked. `signer` sent it. A deleted event only
    /// takes `MarkReplaced`. No message can remove or demote an Owner or make a new one.
    fn change(&mut self, message: EventMessage, signer: Name) {
        let event = &mut self.event;
        if event.deleted && !matches!(message, EventMessage::MarkReplaced { .. }) { return; }
        match message {
            EventMessage::Delete => event.deleted = true,
            EventMessage::SetTitle { title } => {
                if let Some(title) = Event::optional(&title) { event.title = title; }
            }
            EventMessage::SetTiming { timing } => event.retime(timing),
            EventMessage::SetLocation { location } => {
                event.location = location.as_deref().and_then(Event::optional);
            }
            EventMessage::SetInfo { info } => {
                event.info = info.as_deref().and_then(Event::optional);
            }
            EventMessage::SetLink { link } => {
                event.link = link.as_deref().and_then(Event::optional);
            }
            EventMessage::SetCategory { category } => event.category = category,
            EventMessage::SetPrivate { private } => {
                if !private || event.may_be_private() { event.private = private; }
            }
            EventMessage::SetRecurrence { recurrence } => {
                let recurrence = match recurrence {
                    None => None,
                    Some(mut recurrence) => {
                        // Exceptions only change through their own messages, so the event's own
                        // are kept and any sent here are ignored.
                        let exceptions = event.recurrence.as_ref()
                            .map(|current| current.exceptions().clone()).unwrap_or_default();
                        *recurrence.exceptions_mut() = exceptions;
                        let recurrence = recurrence.normalised();
                        if !recurrence.is_valid(&event.timing) { return; }
                        // Single changes the new rule no longer picks are dropped.
                        Some(recurrence.pruned(event.timing.start_date()))
                    }
                };
                event.recurrence = recurrence;
                // Proposals for the whole series were made under the old rule.
                event.time_proposals.retain(|proposal| proposal.occurrence.is_some());
                event.prune_occurrences();
            }
            EventMessage::CancelOccurrence { date } => {
                // A detached occurrence keeps its link to the event it moved to.
                if let Some(exceptions) = event.exceptions_on(date)
                    && !matches!(exceptions.get(&date), Some(Exception::Detached { .. })) {
                    exceptions.insert(date, Exception::Cancelled);
                }
                event.prune_occurrences();
            }
            EventMessage::ChangeOccurrence { date, changes } => {
                let before = event.occurrence(date);
                // Cancelling and detaching are permanent, so such an occurrence can't be changed.
                if let Some(changes) = changes.normalised()
                    && let Some(exceptions) = event.exceptions_on(date)
                    && !matches!(
                        exceptions.get(&date), Some(Exception::Cancelled | Exception::Detached { .. })
                    ) {
                    exceptions.insert(date, Exception::Changed(changes));
                }
                // Answers and proposals for a moved occurrence were about its old time.
                if event.occurrence(date) != before {
                    event.occurrence_responses.remove(&date);
                    event.time_proposals.retain(|proposal| proposal.occurrence != Some(date));
                }
            }
            EventMessage::RestoreOccurrence { date } => {
                if let Some(exceptions) = event.exceptions_on(date)
                    && matches!(exceptions.get(&date), Some(Exception::Changed(_))) {
                    exceptions.remove(&date);
                }
            }
            EventMessage::AddAttendee { name, role } => {
                let invited = Attendee::invited(name, role);
                if role != Role::Owner && event.may_hold(&invited) && event.role(name).is_none() {
                    event.attendees.push(invited);
                }
            }
            EventMessage::SetAttendeeRole { name, role } => {
                let current = event.role(name);
                // Each of their entries keeps its `calendar`, so each must still fit.
                let holds = event.attendees.iter().filter(|attendee| attendee.name == name)
                    .all(|attendee| event.may_hold(&Attendee { role, ..*attendee }));
                if role != Role::Owner && holds
                    && current.is_some_and(|current| current != Role::Owner) {
                    event.attendees.iter_mut().filter(|attendee| attendee.name == name)
                        .for_each(|attendee| attendee.role = role);
                }
            }
            EventMessage::RemoveAttendee { name } => {
                if event.role(name).is_some_and(|role| role != Role::Owner) {
                    event.attendees.retain(|attendee| attendee.name != name);
                }
            }
            EventMessage::Respond { response } => {
                event.attendees.iter_mut().filter(|attendee| attendee.name == signer)
                    .for_each(|attendee| attendee.response = response);
                // Someone who stops accepting has no say, so a proposal may now go through.
                event.settle();
            }
            EventMessage::MarkReplaced { by } => self.replaced_by = Some(by),
            EventMessage::DetachOccurrence { date, by } => {
                // The occurrence's own changes, answers and proposals were copied into `by`; the
                // first detach wins.
                if let Some(exceptions) = event.exceptions_on(date)
                    && !matches!(
                        exceptions.get(&date), Some(Exception::Cancelled | Exception::Detached { .. })
                    ) {
                    exceptions.insert(date, Exception::Detached { by });
                }
                event.prune_occurrences();
            }
            EventMessage::RespondOccurrence { date, response } => {
                if event.has_occurrence(date) {
                    event.occurrence_responses.entry(date).or_default().insert(signer, response);
                    event.settle();
                }
            }
            EventMessage::ProposeTime { occurrence, timing } => {
                event.propose(signer, occurrence, timing);
            }
            EventMessage::AnswerProposal { proposer, occurrence, agree } => {
                event.answer(signer, proposer, occurrence, agree);
            }
        }
    }
}

impl Contract for EventRecord {
    type Init = EventInit;
    type Message = EventMessage;
    type Result = ();

    fn id() -> Id { Id::hash("CoconutEventV7") }

    /// `metadata.signer` made this instance; on a re-key that may be an Editor, so it gets no
    /// role from that.
    fn init(init: EventInit, metadata: Metadata) -> Self {
        let EventInit { id, event, replaces } = init;
        let event = Self::first(*event, metadata.signer, replaces.is_some());
        EventRecord { id, event, created_on: metadata.signer, replaces, replaced_by: None }
    }

    /// AIR checked the signature, so `metadata.signer` is the sender. Their role on the role
    /// list must allow every action the message needs, or it's ignored whole; the answers
    /// (`Respond`, `RespondOccurrence`, `AnswerProposal`) only need them on the list. A replaced
    /// event ignores everything, and no one removes their own row (an Owner can't be removed
    /// anyway, so this stops Editors).
    fn apply(&mut self, message: EventMessage, metadata: Metadata) {
        let signer = metadata.signer;
        if self.replaced_by.is_some() { return; }
        if matches!(message, EventMessage::RemoveAttendee { name } if name == signer) { return; }
        let Some(role) = self.event.role(signer) else { return };
        let answer = matches!(
            message,
            EventMessage::Respond { .. } | EventMessage::RespondOccurrence { .. }
            | EventMessage::AnswerProposal { .. }
        );
        let quiet = answer || matches!(message, EventMessage::ProposeTime { .. });
        let actions = self.actions(&message);
        let allowed = !actions.is_empty() && actions.into_iter().all(|action| role.allows(action));
        if !answer && !allowed { return; }
        // The event as it was, so `last_changed_by` only moves if the message changed it.
        // Answering and proposing aren't changes to the event, unless a proposal goes through.
        let before = self.event.clone();
        self.change(message, signer);
        let changed = match quiet {
            true => self.event.timing != before.timing || self.event.recurrence != before.recurrence,
            false => self.event != before,
        };
        if changed { self.event.last_changed_by = signer; }
    }
}

/// The events the month and day views and Invites show, read once per page build so each day
/// doesn't borrow every instance again.
pub struct Agenda {
    /// This user.
    me: Name,
    /// Each with this user's answer if they're invited to it (`Event::invitation`).
    records: Vec<(Instance<EventRecord>, Event, Option<Response>)>,
    /// Everyone whose calendar is shared with this user, shown or not, with this user's role on
    /// its newest event, or Availability if they share their busy times.
    layers: BTreeMap<Name, Role>,
    /// The busy times of the shown Availability layers, as stand-in events (`Busy::events`),
    /// each with its owner.
    busy: Vec<(Name, Event)>,
}

impl Agenda {
    /// Keeps each event record `air` holds that isn't deleted or replaced and passes the
    /// contacts-only filter: made by this user or a contact (someone with a chk `Profile`
    /// record on this device, or in the People tab's defaults), or by someone on the role list
    /// of a held event, with the same Owners, that this user or a contact made. It must also
    /// not be hidden in `settings` or in a shared calendar (`Event::layer`) this user hasn't
    /// turned on. The second rule covers an Editor's detached occurrence or re-key, and only
    /// events that pass the first rule vouch for anyone, so trust doesn't chain. A record that
    /// says it replaces another counts only if it keeps the old event's Owners and whoever
    /// made it could manage the old event's attendees; one that fails is ignored and the old
    /// one stays. If the old one isn't held here, there's nothing to replace and it shows as an
    /// event of its own.
    ///
    /// From the `Busy` instances `air` holds, it keeps each contact's newest epoch that isn't
    /// retired, unless they're a hidden sender. Each such owner is a layer with the
    /// Availability role, whatever their events say, and their blocks show while that layer is
    /// turned on, except a block for an event kept here that this user hasn't declined.
    pub fn new(air: &Air, settings: &Instance<Settings>) -> Agenda { Self::build(air, settings, None) }

    /// What `new` keeps, narrowed to the calendar `owner` shares with this user: the events they
    /// hold through it (`Event::layer`) and `owner`'s busy times, whether or not the layer is
    /// turned on in `settings`. Hidden events, blocked senders and the contacts-only filter apply
    /// as in `new`. With no access to `owner`'s calendar it holds nothing.
    pub fn for_calendar(air: &Air, settings: &Instance<Settings>, owner: Name) -> Agenda {
        Self::build(air, settings, Some(owner))
    }

    fn build(air: &Air, settings: &Instance<Settings>, scope: Option<Name>) -> Agenda {
        let me = air.me();
        let records = air.instances::<EventRecord>().list().into_values();
        let busy = air.instances::<Busy>().list().into_values().collect::<Vec<_>>();
        let settings = settings.pending();
        let contacts = air.instances::<Profile>().list().into_values()
            .map(|profile| profile.pending().name)
            .chain(settings.defaults().keys().copied())
            .chain([me])
            .collect::<BTreeSet<_>>();
        let states = records.map(|record| {
            let state = record.pending().clone();
            (record, state)
        }).collect::<Vec<_>>();
        // Each Owners and member pair from an event a contact made, deleted and replaced ones
        // too: a re-key replaces the event that vouches for it.
        let members = states.iter().filter(|(_, state)| contacts.contains(&state.created_on))
            .flat_map(|(_, state)| {
                let owners = state.event.owners();
                state.event.attendees.iter().map(move |attendee| (owners.clone(), attendee.name))
            })
            .collect::<BTreeSet<_>>();
        let held = states.iter().map(|(_, state)| (state.id, state)).collect::<BTreeMap<_, _>>();
        let accepted = |state: &EventRecord| {
            state.replaces.and_then(|old| held.get(&old)).is_none_or(|old| {
                old.event.owners() == state.event.owners()
                    && old.event.allows(state.created_on, &[Action::Attendee])
            })
        };
        let replaced = states.iter()
            .filter(|(_, state)| accepted(state))
            .filter_map(|(_, state)| state.replaces)
            .collect::<BTreeSet<_>>();
        let visible = states.iter().map(|(record, state)| {
            let sender = state.created_on;
            !state.event.deleted && state.replaced_by.is_none() && !replaced.contains(&state.id)
                && accepted(state)
                && (contacts.contains(&sender) || members.contains(&(state.event.owners(), sender)))
                && !settings.hidden(record.id(), sender)
        }).collect::<Vec<_>>();
        // Sorted by owner, creation time, start and id, so collecting keeps this user's role on
        // each owner's newest event (the later start, then the larger id, on a tie).
        let mut layers = states.iter().zip(&visible).filter(|(_, visible)| **visible)
            .filter_map(|((_, state), _)| {
                let (event, start) = (&state.event, state.event.timing.starts(Tz::UTC));
                Some((event.layer(me)?, event.created, start, state.id, event.role(me)?))
            })
            .collect::<Vec<_>>();
        layers.sort();
        let mut layers = layers.into_iter().map(|(owner, .., role)| (owner, role))
            .collect::<BTreeMap<_, _>>();
        // Sorted by owner and epoch, so collecting keeps each owner's newest.
        let mut live = busy.iter().filter_map(|busy| {
            let state = busy.pending();
            let owner = state.owner();
            let trusted = owner != me && contacts.contains(&owner)
                && !settings.hidden(busy.id(), owner);
            (trusted && !state.retired()).then(|| (owner, state.epoch(), state.events()))
        }).collect::<Vec<_>>();
        live.sort_by_key(|(owner, epoch, _)| (*owner, *epoch));
        let live = live.into_iter().map(|(owner, _, events)| (owner, events))
            .collect::<BTreeMap<_, _>>();
        layers.extend(live.keys().map(|owner| (*owner, Role::Availability)));
        let records = states.into_iter().zip(visible)
            .filter(|((_, state), visible)| {
                *visible && match scope {
                    Some(owner) => state.event.layer(me) == Some(owner),
                    None => state.event.layer(me).is_none_or(|owner| settings.calendar_shown(owner)),
                }
            })
            .map(|((record, state), _)| {
                let response = state.event.invitation(me);
                (record, state.event, response)
            })
            .collect::<Vec<_>>();
        // A block for an event the views already show in full would be a second row for it.
        let shown = records.iter().filter(|(.., response)| *response != Some(Response::Declined))
            .map(|(record, ..)| record.pending().id())
            .collect::<BTreeSet<_>>();
        let busy = live.into_iter()
            .filter(|(owner, _)| scope.map_or(settings.calendar_shown(*owner), |scope| *owner == scope))
            .flat_map(|(owner, events)| events.into_iter().map(move |event| (owner, event)))
            .filter(|(_, (id, _))| !shown.contains(id))
            .map(|(owner, (_, event))| (owner, event))
            .collect();
        Agenda { me, records, layers, busy }
    }

    pub fn layers(&self) -> &BTreeMap<Name, Role> { &self.layers }

    /// `owner`'s busy times as `new` picks them: their newest epoch that isn't retired. `None`
    /// if this user holds none. A meeting request checks its time against it.
    pub fn live_busy(air: &Air, owner: Name) -> Option<Busy> {
        air.instances::<Busy>().list().into_values()
            .map(|busy| busy.pending().clone())
            .filter(|busy| busy.owner() == owner && !busy.retired())
            .max_by_key(Busy::epoch)
    }

    /// The events in this user's own calendar (`Event::layer` is `None`) that they haven't
    /// declined, by `EventId`: the times `Busy::reconcile` blocks out.
    pub fn own(&self, me: Name) -> Vec<(EventId, &Event)> {
        self.records.iter()
            .filter(|(_, event, response)| {
                *response != Some(Response::Declined) && event.layer(me).is_none()
            })
            .map(|(record, event, _)| (record.pending().id(), event))
            .collect()
    }

    /// The shown Availability layers' busy times on `date` in `zone`, each with its owner.
    pub fn busy_on(&self, date: NaiveDate, zone: Tz) -> Vec<(Name, Timing)> {
        self.busy.iter()
            .flat_map(|(owner, event)| {
                event.covering(date, zone).into_iter().map(move |(_, timing)| (*owner, timing))
            })
            .collect()
    }

    /// The events this user is invited to one by one, with their answer, declined ones too.
    pub fn invites(&self) -> Vec<(&Instance<EventRecord>, &Event, Response)> {
        self.records.iter()
            .filter_map(|(record, event, response)| Some((record, event, (*response)?)))
            .collect()
    }

    /// The open time proposals waiting for this user's answer, on events that aren't over at
    /// `now`: they're a counterparty (`Event::counterparty`) and haven't agreed yet.
    pub fn proposals(&self, now: DateTime<Utc>) -> Vec<(&Instance<EventRecord>, &Event, &TimeProposal)> {
        let me = self.me;
        self.records.iter()
            .filter(|(_, event, _)| !event.is_over(now))
            .flat_map(|(record, event, _)| {
                event.time_proposals.iter().map(move |proposal| (record, event, proposal))
            })
            .filter(|(_, event, proposal)| {
                event.counterparty(proposal, me) && !event.agreed(proposal, me)
            })
            .collect()
    }

    /// Occurrences on `date` in the viewer's time zone `zone`, including every occurrence of a
    /// repeating event that covers it: all-day ones first, then by start. Occurrences of events
    /// this user was invited to and declined are left out: their answer for that occurrence,
    /// else for the whole event.
    pub fn on(&self, date: NaiveDate, zone: Tz) -> Vec<Occurrence<'_>> {
        let me = self.me;
        let mut occurrences = self.records.iter()
            .flat_map(|(record, event, response)| {
                event.covering(date, zone).into_iter()
                    .filter(move |(original, _)| {
                        response.is_none()
                            || event.response_for(me, Some(*original)) != Some(Response::Declined)
                    })
                    .map(move |(original, timing)| {
                        Occurrence { record, event, date: original, timing }
                    })
            })
            .collect::<Vec<_>>();
        occurrences.sort_by_key(|occurrence| occurrence.timing.instants().map(|(start, _)| start));
        occurrences
    }
}

/// One appearance of an event on a day.
#[derive(Debug, Clone, Copy)]
pub struct Occurrence<'a> {
    record: &'a Instance<EventRecord>,
    event: &'a Event,
    date: NaiveDate,
    timing: Timing,
}

impl<'a> Occurrence<'a> {
    /// The event's instance, for its detail page.
    pub fn record(&self) -> &'a Instance<EventRecord> { self.record }
    /// The series. Use `title` and `timing` for this occurrence's own values.
    pub fn event(&self) -> &'a Event { self.event }
    /// Its own title if it was renamed, else the series'.
    pub fn title(&self) -> &'a str {
        self.event.changes(self.date).and_then(Override::title).unwrap_or(&self.event.title)
    }
    /// The date it would normally start on, in the event's own zone. It identifies the
    /// occurrence within its series.
    pub fn date(&self) -> NaiveDate { self.date }
    /// This occurrence's own timing; the event's `timing` is only the first one's.
    pub fn timing(&self) -> &Timing { &self.timing }
}
