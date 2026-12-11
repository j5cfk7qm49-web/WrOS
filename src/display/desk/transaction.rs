//! Pure decisions for the graphical desk. The adapter applies effects in place.

use crate::app::outline::DeskView;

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
