//! Pure decisions for the graphical desk. The adapter applies effects in place.

use std::path::{Path, PathBuf};

use crate::app::layout::{ContextId, Layout, Mode};
use crate::app::outline::DeskView;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Ticket(u64);

pub(super) struct WorkerContext {
    id: ContextId,
    project: PathBuf,
    setup: String,
}

impl WorkerContext {
    pub(super) fn new(id: ContextId, project: PathBuf, setup: String) -> Self {
        Self { id, project, setup }
    }

    pub(super) fn matches(&self, id: ContextId, project: &Path, setup: &str) -> bool {
        self.id == id && self.project == project && self.setup == setup
    }

    pub(super) fn setup(&self) -> &str {
        &self.setup
    }
}

pub(super) struct Operation<T> {
    pub(super) ticket: Ticket,
    pub(super) context: WorkerContext,
    pub(super) request: T,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DiscoveryPurpose {
    Project,
    Edit,
    Restore,
    Book,
}

pub(super) struct Flight {
    pub(super) layout: Option<Layout>,
    pub(super) mode: Mode,
    pub(super) preview: bool,
    pub(super) solo_rollback: Option<(Layout, Mode)>,
}

#[derive(Default)]
pub(super) struct Operations {
    // Tickets share a sequence, but query and mutation ownership are independent.
    next_ticket: u64,
    flight: Option<Operation<Flight>>,
    discovery: Option<Operation<DiscoveryPurpose>>,
}

impl Operations {
    fn next_ticket(&mut self) -> Ticket {
        let ticket = Ticket(self.next_ticket);
        self.next_ticket += 1;
        ticket
    }

    pub(super) fn flight(&self) -> Option<&Operation<Flight>> {
        self.flight.as_ref()
    }

    pub(super) fn discovery(&self) -> Option<&Operation<DiscoveryPurpose>> {
        self.discovery.as_ref()
    }

    pub(super) fn start_flight(&mut self, context: WorkerContext, request: Flight) -> Ticket {
        assert!(self.flight.is_none());
        let ticket = self.next_ticket();
        self.flight = Some(Operation {
            ticket,
            context,
            request,
        });
        ticket
    }

    pub(super) fn start_discovery(
        &mut self,
        context: WorkerContext,
        request: DiscoveryPurpose,
    ) -> Ticket {
        assert!(self.discovery.is_none());
        let ticket = self.next_ticket();
        self.discovery = Some(Operation {
            ticket,
            context,
            request,
        });
        ticket
    }

    pub(super) fn complete_flight(&mut self, ticket: Ticket) -> Option<Operation<Flight>> {
        Self::complete(&mut self.flight, ticket)
    }

    pub(super) fn complete_discovery(
        &mut self,
        ticket: Ticket,
    ) -> Option<Operation<DiscoveryPurpose>> {
        Self::complete(&mut self.discovery, ticket)
    }

    fn complete<T>(slot: &mut Option<Operation<T>>, ticket: Ticket) -> Option<Operation<T>> {
        if slot.as_ref()?.ticket == ticket {
            slot.take()
        } else {
            None
        }
    }

    pub(super) fn abandon_discovery(&mut self) {
        self.discovery = None;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FocusIntent {
    ContentPress,
    KeyRelease,
    Click,
    DeskShortcut,
    FocusGained,
    FocusLost,
    Ignored,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum InputRoute {
    Active,
    Companion,
    Notice,
}

pub(super) enum Event {
    FocusInput {
        source: DeskView,
        requested: bool,
        active: DeskView,
        modal: bool,
        intent: FocusIntent,
        route: InputRoute,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Effect {
    Ignore,
    Forward,
    Activate(DeskView),
    RefocusModal,
}

pub(super) fn reduce(event: Event) -> Effect {
    let Event::FocusInput {
        source,
        requested,
        active,
        modal,
        intent,
        route,
    } = event;
    if !requested {
        return Effect::Ignore;
    }
    if route == InputRoute::Notice {
        // The notice filters delivery even when the input adopts its view.
        return match intent {
            _ if modal || source == active => Effect::Forward,
            FocusIntent::FocusLost => Effect::Ignore,
            FocusIntent::ContentPress | FocusIntent::Click => Effect::Activate(source),
            _ => Effect::Forward,
        };
    }
    if route == InputRoute::Active {
        return Effect::Forward;
    }
    if modal && source != active {
        // Sway can focus another tile before the app sees the click. Return
        // focus to the box and keep accepting its keys while IPC catches up.
        return match intent {
            FocusIntent::FocusGained => Effect::RefocusModal,
            FocusIntent::ContentPress | FocusIntent::KeyRelease => Effect::Forward,
            _ => Effect::Ignore,
        };
    }
    match intent {
        FocusIntent::ContentPress | FocusIntent::Click => Effect::Activate(source),
        // Desk controls start from the requested focus while Sway catches up.
        FocusIntent::DeskShortcut => Effect::Forward,
        // A keyboard enter queued during mapping can arrive after IPC has
        // already focused the requested tile.
        _ => Effect::Ignore,
    }
}
