use chk::Context;
use ramp::prism::air::{Contract, Id, Instance, Metadata, Name};
use serde::{Deserialize, Serialize};

use std::collections::{BTreeMap, BTreeSet};

use super::{
    Agenda, Attendee, Category, Event, EventId, Exception, Recurrence, Response, Role, Settings,
    Timing,
};

/// One event's times as Availability members see them: no title, place, people or anything
/// else. Its own type, not `Event`, so a change to `Event`'s layout doesn't break `Busy`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BusyBlock {
    timing: Timing,
    /// The rule with its exceptions cut down to times: a detached occurrence counts as
    /// cancelled (its own event gets its own block), and a changed one keeps only its timing.
    recurrence: Option<Recurrence>,
}

impl BusyBlock {
    /// An occurrence `me` declined doesn't block their time, so it counts as cancelled.
    fn new(event: &Event, me: Name) -> BusyBlock {
        let declined = event.occurrence_responses.iter()
            .filter(|(_, answers)| answers.get(&me) == Some(&Response::Declined))
            .map(|(date, _)| (*date, Exception::Cancelled));
        let recurrence = event.recurrence.clone().map(|mut rule| {
            // Collecting keeps the last entry for a date, so a declined one wins.
            let exceptions = std::mem::take(rule.exceptions_mut()).into_iter()
                .filter_map(|(date, exception)| match exception {
                    Exception::Cancelled | Exception::Detached { .. } => {
                        Some((date, Exception::Cancelled))
                    }
                    Exception::Changed(changes) => {
                        Some((date, Exception::Changed(changes.timing_only()?)))
                    }
                })
                .chain(declined)
                .collect();
            *rule.exceptions_mut() = exceptions;
            rule
        });
        BusyBlock { timing: event.timing, recurrence }
    }

    /// Whether the views can show it: `Timing::instants` panics on a timing `is_valid` refuses.
    fn is_valid(&self) -> bool {
        let moved = |exception: &Exception| match exception {
            Exception::Changed(changes) => changes.timing().is_none_or(Timing::is_valid),
            Exception::Cancelled | Exception::Detached { .. } => true,
        };
        self.timing.is_valid() && self.recurrence.as_ref().is_none_or(|rule| {
            rule.is_valid(&self.timing) && rule.exceptions().values().all(moved)
        })
    }
}

/// Postcard encodes variants by position: only append new variants, never insert or reorder.
#[derive(Debug, Clone, Hash, Serialize, Deserialize)]
pub enum BusyMessage {
    /// Sets each block in `set`, replacing one with the same `EventId`, and drops those in
    /// `remove`.
    Sync { set: BTreeMap<EventId, BusyBlock>, remove: BTreeSet<EventId> },
    /// This epoch takes no more changes: `Busy::rekey` moved it to the next one.
    Retire,
}

/// One user's busy times, shared with the Availability members in their People, keyed by each
/// event's current `EventId`. Only that user's devices write it, rebuilding it from the events
/// they hold (`Busy::reconcile`), so it's never the source of truth and can lag. Removing an
/// Availability member moves it to a new epoch, a new instance they don't hold.
#[derive(Debug, Clone, Hash, Serialize, Deserialize)]
pub struct Busy {
    /// The signer of the `Init`.
    owner: Name,
    epoch: u32,
    blocks: BTreeMap<EventId, BusyBlock>,
    retired: bool,
}

impl Busy {
    /// This user's live epoch. A device may not list the instances made on this user's other
    /// devices, so it opens epoch 0, then the next one while the one it opened is retired. The
    /// location is `hash(epoch, signer)`, so every device signed in as the same user opens the
    /// same instance for an epoch, as `Settings::open` does. An epoch this device already holds
    /// is reused, not created again: `create` on an existing instance still wakes every
    /// `Watch::list::<Busy>()`, so the page build that calls `reconcile` would rebuild forever.
    pub fn current(ctx: &mut Context) -> Instance<Busy> {
        let me = ctx.air.me();
        let instances = ctx.air.instances::<Busy>();
        let held = instances.list().into_values().filter_map(|busy| {
            let epoch = {
                let state = busy.pending();
                (state.owner == me).then_some(state.epoch)
            }?;
            Some((epoch, busy))
        }).collect::<BTreeMap<_, _>>();
        let open = |epoch| held.get(&epoch).cloned().unwrap_or_else(|| instances.create(epoch));
        let mut busy = open(0);
        loop {
            let next = {
                let state = busy.pending();
                state.epoch.checked_add(1).filter(|_| state.retired)
            };
            match next {
                Some(epoch) => busy = open(epoch),
                None => return busy,
            }
        }
    }

    /// Brings this user's live epoch up to date with `agenda`: a block for every event in
    /// their own calendar that they haven't declined, private ones too. It sends one `Sync`
    /// with the difference from the pending state, or nothing, so the page build that calls
    /// it settles after one send. Nothing happens while no one in People has the Availability
    /// role. An epoch's first `Sync` also shares it with them, which covers the epoch 0 that
    /// `current` makes.
    pub fn reconcile(ctx: &mut Context, agenda: &Agenda, settings: &Instance<Settings>) {
        let me = ctx.air.me();
        let members = Self::members(settings, me);
        if members.is_empty() { return; }
        // `apply` drops a block it can't show, so asking for one would send it on every build.
        let mut wanted = agenda.own(me).into_iter()
            .map(|(id, event)| (id, BusyBlock::new(event, me)))
            .filter(|(_, block)| block.is_valid())
            .collect::<BTreeMap<_, _>>();
        let mut busy = Self::current(ctx);
        let (remove, first) = {
            let state = busy.pending();
            let remove = state.blocks.keys().filter(|id| !wanted.contains_key(id)).copied()
                .collect::<BTreeSet<_>>();
            wanted.retain(|id, block| state.blocks.get(id) != Some(block));
            (remove, state.blocks.is_empty())
        };
        if wanted.is_empty() && remove.is_empty() { return; }
        busy.send(BusyMessage::Sync { set: wanted, remove });
        if first {
            for name in members { busy.share(name); }
        }
    }

    /// Moves this user's busy times to the next epoch, shared only with the Availability
    /// members in People now, so someone who no longer is one stops getting updates. They keep
    /// the old epoch as it was, retired. The new epoch is made, filled and shared before the
    /// old one is retired, so a device that stops halfway leaves the old one live, never none.
    pub fn rekey(ctx: &mut Context, settings: &Instance<Settings>) {
        let me = ctx.air.me();
        let mut old = Self::current(ctx);
        let (epoch, blocks) = {
            let state = old.pending();
            (state.epoch.checked_add(1), state.blocks.clone())
        };
        let Some(epoch) = epoch else { return };
        let mut new = ctx.air.instances::<Busy>().create(epoch);
        if !blocks.is_empty() {
            new.send(BusyMessage::Sync { set: blocks, remove: BTreeSet::new() });
        }
        for name in Self::members(settings, me) { new.share(name); }
        old.send(BusyMessage::Retire);
    }

    pub fn owner(&self) -> Name { self.owner }
    pub fn epoch(&self) -> u32 { self.epoch }
    pub fn retired(&self) -> bool { self.retired }

    /// Whether the valid set time `timing` overlaps a block, checking the occurrences on each
    /// day it touches in its own zone, and one day either side. All-day blocks have no times,
    /// so they don't count, and neither does an all-day `timing`.
    pub fn overlaps(&self, timing: &Timing) -> bool {
        let Timing::Timed { start, end, time_zone } = *timing else { return false };
        let Some((from, to)) = timing.instants() else { return false };
        let Some((first, last)) = start.date().pred_opt().zip(end.date().succ_opt()) else {
            return false;
        };
        let events = self.events();
        first.iter_days().take_while(|day| *day <= last).any(|day| {
            events.iter().flat_map(|(_, event)| event.covering(day, time_zone)).any(|(_, block)| {
                block.instants().is_some_and(|(start, end)| start < to && end > from)
            })
        })
    }

    /// Each block as a stand-in event titled "Busy" with the owner as its only Owner, so the
    /// views can reuse `Event::covering`, each with its event's `EventId`. Never stored.
    pub fn events(&self) -> Vec<(EventId, Event)> {
        let owner = Attendee {
            name: self.owner, role: Role::Owner, response: Response::Accepted, calendar: false,
        };
        self.blocks.iter().map(|(id, block)| (*id, Event {
            title: "Busy".to_string(),
            timing: block.timing,
            location: None,
            info: None,
            attendees: vec![owner],
            link: None,
            recurrence: block.recurrence.clone(),
            category: Category::Personal,
            time_proposals: vec![],
            occurrence_responses: BTreeMap::new(),
            private: false,
            deleted: false,
            created_by: self.owner,
            last_changed_by: self.owner,
            created: 0,
        })).collect()
    }

    /// Everyone in People with the Availability role. Never this user: AIR panics if an
    /// instance is shared with its own identity.
    fn members(settings: &Instance<Settings>, me: Name) -> Vec<Name> {
        settings.pending().defaults().iter()
            .filter(|(name, role)| **role == Role::Availability && **name != me)
            .map(|(name, _)| *name)
            .collect()
    }
}

impl Contract for Busy {
    type Init = u32;
    type Message = BusyMessage;
    type Result = ();

    fn id() -> Id { Id::hash("CoconutBusyV7") }

    /// The init is the epoch; its signer is the owner.
    fn init(epoch: u32, metadata: Metadata) -> Self {
        Busy { owner: metadata.signer, epoch, blocks: BTreeMap::new(), retired: false }
    }

    /// Only the owner's messages apply, and a retired epoch takes none. Blocks the views
    /// couldn't show are dropped.
    fn apply(&mut self, message: BusyMessage, metadata: Metadata) {
        if metadata.signer != self.owner || self.retired { return; }
        match message {
            BusyMessage::Sync { set, remove } => {
                self.blocks.retain(|id, _| !remove.contains(id));
                self.blocks.extend(set.into_iter().filter(|(_, block)| block.is_valid()));
            }
            BusyMessage::Retire => self.retired = true,
        }
    }
}
