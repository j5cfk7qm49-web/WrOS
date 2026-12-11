use super::*;
use crate::app::outline::DeskView::{Outline, Read, Study, Write};
use std::collections::VecDeque;
use wros_wayland::Modifiers;

#[derive(Clone, Copy, Debug)]
enum Step {
    Input(DeskView, FocusIntent, Effect),
    Modal(bool),
}

// Visit every prefix of the two streams in breadth-first order so a failing
// assertion reports the shortest trace. Each stream keeps its own order.
fn explore(active: DeskView, requested: &[DeskView], ordered: &[Step], noise: &[Step]) -> usize {
    let mut pending = VecDeque::from([(0, 0, active, false, Vec::new())]);
    let mut completed = 0;
    while let Some((i, j, active, modal, trace)) = pending.pop_front() {
        if i == ordered.len() && j == noise.len() {
            completed += 1;
        }
        for (step, i, j) in [(ordered.get(i), i + 1, j), (noise.get(j), i, j + 1)] {
            let Some(&step) = step else { continue };
            let mut trace = trace.clone();
            trace.push(step);
            let (mut active, mut modal) = (active, modal);
            match step {
                Step::Modal(open) => modal = open,
                Step::Input(source, intent, expected) => {
                    let effect = transaction::reduce(transaction::Event::FocusInput {
                        source,
                        requested: requested.contains(&source),
                        active,
                        modal,
                        intent,
                        route: InputRoute::Companion,
                    });
                    assert_eq!(effect, expected, "focus effects after {trace:?}");
                    if let Effect::Activate(view) = effect {
                        active = view;
                    }
                }
            }
            pending.push_back((i, j, active, modal, trace));
        }
    }
    completed
}

#[test]
fn reducer_preserves_focus_effects_at_each_interleaved_prefix() {
    use Effect::{Activate, Forward, Ignore, RefocusModal};
    use FocusIntent::{
        Click, ContentPress, DeskShortcut, FocusGained, FocusLost, Ignored, KeyRelease,
    };
    use Step::{Input, Modal};

    let ordered = [
        Input(Read, FocusGained, Ignore),
        Input(Read, FocusLost, Ignore),
        Input(Read, DeskShortcut, Forward),
        Input(Read, Click, Activate(Read)),
        Modal(true),
        Input(Write, Click, Ignore),
        Input(Write, FocusGained, RefocusModal),
        Input(Write, ContentPress, Forward),
        Input(Write, KeyRelease, Forward),
        Modal(false),
        Input(Write, FocusGained, Ignore),
        Input(Write, ContentPress, Activate(Write)),
    ];
    let noise = [Input(Read, Ignored, Ignore), Input(Outline, Click, Ignore)];
    // The same two confirmed sources can deliver these events while a third
    // surface is mapping. Binding the new surface is outside this transition.
    for requested in [&[Write, Read][..], &[Write, Read, Study][..]] {
        assert_eq!(explore(Write, requested, &ordered, &noise), 91);
    }

    let solo = [
        Input(Read, FocusGained, Ignore),
        Input(Write, Click, Ignore),
    ];
    assert_eq!(explore(Read, &[Read], &solo, &noise), 6);
}

#[test]
fn translated_input_advances_requested_focus_and_preserves_queued_closes() {
    // Try the shortest pair of cycles first, then interleave the same presses
    // with the notifications and input that can arrive as Sway catches up.
    translated_focus_trace(false);
    translated_focus_trace(true);
}

fn translated_focus_trace(with_noise: bool) {
    let (_dir, mut app) = paired_app();
    use layout::Command::{Close, OpenBelow, OpenBeside};
    app.pair.command(OpenBeside(Study), Read);
    let arranged = app.pair.saved.as_mut().unwrap();
    assert_eq!(arranged.views(), [Write, Read, Study]);
    arranged.focus = Write;
    let root = arranged.root.clone();
    app.pair.pending = false;
    app.pair.check_screens_before_edit = true;
    for (command, source) in [
        (OpenBelow(Outline), Write),
        (Close, Study),
        (OpenBeside(Outline), Read),
        (Close, Write),
    ] {
        app.pair.queue_screen_edit(command, source);
    }
    let queued = app.pair.edits_waiting_for_screens.clone();
    let closes = [queued[1].clone(), queued[3].clone()];

    let mut windows = SurfaceTable::new();
    let write = test_window(&mut windows, 0);
    let read = test_window(&mut windows, 1);
    let study = test_window(&mut windows, 2);
    let key = |window, keysym, text: Option<&str>, modifiers, pressed| WindowEvent::Key {
        window,
        keysym,
        text: text.map(str::to_owned),
        modifiers,
        pressed,
    };
    let mods = Modifiers::default();
    let ctrl_alt = Modifiers {
        ctrl: true,
        alt: true,
        ..mods
    };
    let cell = CellPos { column: 1, row: 1 };

    enum Outcome {
        Ignore,
        CycleTo(DeskView),
        Activate(DeskView),
    }
    use Outcome::{Activate, CycleTo, Ignore};
    let steps = [
        (
            "Ctrl on Read",
            Read,
            key(read, 0xffe3, None, mods, true),
            Ignore,
        ),
        (
            "late frame on Read",
            Read,
            WindowEvent::FrameDone { window: read },
            Ignore,
        ),
        (
            "Alt on Read",
            Read,
            key(read, 0xffe9, None, mods, true),
            Ignore,
        ),
        (
            "late enter on Read",
            Read,
            WindowEvent::FocusGained { window: read },
            Ignore,
        ),
        (
            "cycle from Write",
            Write,
            key(write, 0xff09, None, ctrl_alt, true),
            CycleTo(Read),
        ),
        (
            "Shift on Write",
            Write,
            key(write, 0xffe1, None, mods, true),
            Ignore,
        ),
        (
            "Tab release on Study",
            Study,
            key(study, 0xff09, None, ctrl_alt, false),
            Ignore,
        ),
        (
            "cycle again from Write",
            Write,
            key(write, 0xff09, None, ctrl_alt, true),
            CycleTo(Study),
        ),
        (
            "click Read",
            Read,
            WindowEvent::PointerButton {
                window: read,
                cell,
                button: PointerButton::Left,
                pressed: true,
            },
            Activate(Read),
        ),
        (
            "late enter on Study",
            Study,
            WindowEvent::FocusGained { window: study },
            Ignore,
        ),
        (
            "content key on Write",
            Write,
            key(write, u32::from(b'k'), Some("k"), mods, true),
            Activate(Write),
        ),
    ];

    let mut expected_focus = Write;
    let mut expected_pending = false;
    let mut expected_queue = queued.as_slice();
    let mut trace = Vec::new();
    for (label, source, event, outcome) in steps {
        if !with_noise && !matches!(outcome, CycleTo(_)) {
            continue;
        }
        trace.push(label);
        let forwarded = if source == app.desk_view {
            forward_view_input(&mut app, source, &event, InputRoute::Active)
        } else if activate_view_from_input(&mut app, source, &event) {
            wros_wayland::to_crossterm_event(&event)
        } else {
            None
        };
        match outcome {
            Ignore => {}
            CycleTo(view) => {
                let Some(Event::Key(key)) = forwarded else {
                    panic!("cycle must be forwarded after {trace:?}");
                };
                crate::route_key(&mut app, key, &mut false);
                expected_focus = view;
                expected_pending = true;
            }
            Activate(view) => {
                expected_focus = view;
                expected_pending = true;
                expected_queue = &closes;
            }
        }
        let saved = app.pair.saved.as_ref().unwrap();
        assert_eq!(
            saved.focus, expected_focus,
            "requested focus after {trace:?}"
        );
        assert_eq!(app.desk_view, expected_focus, "active view after {trace:?}");
        assert_eq!(
            app.pair.pending, expected_pending,
            "placement after {trace:?}"
        );
        assert_eq!(
            app.pair.edits_waiting_for_screens, expected_queue,
            "queue after {trace:?}"
        );
        assert_eq!(saved.root, root, "tree after {trace:?}");
        assert_eq!(
            forwarded.is_some(),
            !matches!(outcome, Ignore),
            "delivery after {trace:?}"
        );
    }
}

#[test]
fn modal_focus_is_reasserted_without_adopting_the_companion() {
    let (_dir, mut app) = paired_app();
    app.pair.pending = false;
    app.overlay = Overlay::Scratchpad;
    app.pair
        .queue_screen_edit(layout::Command::OpenBelow(Study), Write);
    let queued = app.pair.edits_waiting_for_screens.clone();
    let window = companion_window();
    let click = WindowEvent::PointerButton {
        window,
        cell: CellPos { column: 1, row: 1 },
        button: PointerButton::Left,
        pressed: true,
    };
    let focus = WindowEvent::FocusGained { window };
    let key = WindowEvent::Key {
        window,
        keysym: 0xff1b,
        text: None,
        modifiers: Modifiers::default(),
        pressed: true,
    };
    for (event, forwarded, pending) in [
        (&click, false, false),
        (&focus, false, true),
        (&key, true, true),
    ] {
        assert_eq!(
            forward_view_input(&mut app, Read, event, InputRoute::Companion),
            forwarded.then(|| wros_wayland::to_crossterm_event(event).unwrap())
        );
        assert_eq!(app.pair.pending, pending);
        assert_eq!(app.desk_view, Write);
        assert_eq!(app.pair.saved.as_ref().unwrap().focus, Write);
        assert_eq!(app.overlay, Overlay::Scratchpad);
        assert_eq!(app.pair.edits_waiting_for_screens, queued);
    }
    app.overlay = Overlay::None;
    assert!(activate_view_from_input(&mut app, Read, &click));
    assert_eq!(app.desk_view, Read);
    assert_eq!(app.pair.saved.as_ref().unwrap().focus, Read);
    assert!(app.pair.edits_waiting_for_screens.is_empty());
}

#[test]
fn narrow_notice_preserves_focus_loss_ownership_and_filters_content() {
    let (_dir, mut app) = paired_app();
    app.pair.pending = false;
    app.pair
        .queue_screen_edit(layout::Command::OpenBelow(Study), Write);
    let mut windows = SurfaceTable::new();
    let write = test_window(&mut windows, 0);
    let read = test_window(&mut windows, 1);
    let lost = |window| WindowEvent::FocusLost { window };
    let click = WindowEvent::PointerButton {
        window: read,
        cell: CellPos { column: 1, row: 1 },
        button: PointerButton::Left,
        pressed: true,
    };
    let key = |keysym, text: Option<&str>| WindowEvent::Key {
        window: read,
        keysym,
        text: text.map(str::to_owned),
        modifiers: Modifiers::default(),
        pressed: true,
    };
    let esc = key(0xff1b, None);
    let content = key(u32::from(b'k'), Some("k"));

    for (modal, source, event, forwarded, focus) in [
        (true, Read, click.clone(), false, Write),
        (true, Read, esc, true, Write),
        (false, Read, lost(read), false, Write),
        (false, Write, lost(write), true, Write),
        (false, Read, click, false, Read),
        (false, Read, content, false, Read),
        (false, Read, lost(read), true, Read),
    ] {
        app.overlay = if modal {
            Overlay::Scratchpad
        } else {
            Overlay::None
        };
        let translated = wros_wayland::to_crossterm_event(&event);
        let expected = forwarded.then(|| translated.clone().unwrap());
        assert_eq!(
            focus_notice_input(&mut app, source, &event, translated),
            expected,
            "{event:?}"
        );
        assert_eq!(app.desk_view, focus, "{event:?}");
        assert_eq!(app.pair.saved.as_ref().unwrap().focus, focus, "{event:?}");
        assert_eq!(app.pair.pending, focus == Read, "{event:?}");
        assert_eq!(
            app.pair.edits_waiting_for_screens.is_empty(),
            focus == Read,
            "{event:?}"
        );
    }
}
