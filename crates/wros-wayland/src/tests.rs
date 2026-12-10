use crate::{
    CellPos, CellSize, Modifiers, PixelSize, PointerButton, WindowConfig, WindowEvent,
    shm::{
        BufferRing, SlotState, blit_pixels_xrgb8888, buffer_bytes, cells_for_pixels, pixel_to_cell,
    },
    surface::SurfaceTable,
    to_crossterm_event,
};
use ratatui::{
    backend::Backend,
    buffer::Cell,
    crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers},
    style::Color,
};
use wros_graphics::{
    TextSize,
    unifont::{CELL_HEIGHT, CELL_WIDTH},
};

#[test]
fn wayland_shm_matches_unifont_pixels_and_cell_hits() {
    let pixels_size = PixelSize {
        width: (CELL_WIDTH * 10) as u32,
        height: (CELL_HEIGHT * 4) as u32,
    };
    let cells = cells_for_pixels(pixels_size);
    assert_eq!(
        cells,
        CellSize {
            columns: 10,
            rows: 4
        }
    );

    let mut raster = TextSize::Writing.raster(cells.columns, cells.rows);
    let mut cell = Cell::new("A");
    cell.fg = Color::Rgb(0xd6, 0xad, 0x60);
    cell.bg = Color::Rgb(0x12, 0x12, 0x16);
    assert!(raster.draw([(2, 1, &cell)].into_iter()).is_ok());

    let total = buffer_bytes(pixels_size).unwrap_or(0);
    assert!(total > 0);
    let mut shm_buf = vec![0u8; total];
    assert!(blit_pixels_xrgb8888(&raster, pixels_size, &mut shm_buf));

    let src = raster.rgb_pixmap.data();
    let src_w = raster.rgb_pixmap.width();
    let sample_x = 2 * CELL_WIDTH;
    let sample_y = CELL_HEIGHT;
    let si = (sample_y * src_w + sample_x) * 3;
    let di = (sample_y * pixels_size.width as usize + sample_x) * 4;
    assert_eq!(shm_buf[di], src[si + 2]);
    assert_eq!(shm_buf[di + 1], src[si + 1]);
    assert_eq!(shm_buf[di + 2], src[si]);
    assert_eq!(shm_buf[di + 3], 0xff);

    assert_eq!(
        pixel_to_cell((2 * CELL_WIDTH + 3) as f64, (CELL_HEIGHT + 5) as f64, cells),
        CellPos { column: 2, row: 1 }
    );
    assert_eq!(
        pixel_to_cell(9999.0, 9999.0, cells),
        CellPos { column: 9, row: 3 }
    );
}

#[test]
fn wayland_buffers_wait_for_release() {
    let mut ring = BufferRing::new();
    assert_eq!(ring.acquire(), Some(0));
    assert_eq!(ring.acquire(), Some(1));
    assert_eq!(ring.acquire(), None);
    assert_eq!(ring.in_flight_count(), 2);

    ring.release(0);
    assert_eq!(ring.state(0), Some(SlotState::Free));
    assert_eq!(ring.acquire(), Some(0));
    assert_eq!(ring.acquire(), None);
}

#[test]
fn wayland_drops_input_on_focus_loss() {
    let mut table = SurfaceTable::new();
    let win = table
        .open_window(
            WindowConfig::new("wros.grimoire", "Grimoire"),
            PixelSize {
                width: 640,
                height: 400,
            },
        )
        .unwrap_or_else(|err| panic!("open_window failed: {err}"));

    table.handle_key(0x61, Some("a".to_owned()), Modifiers::default(), true);
    assert!(table.drain_events().is_empty());

    table.handle_keyboard_enter(win);
    table.handle_key(0x61, Some("a".to_owned()), Modifiers::default(), true);
    table.handle_keyboard_leave(win);
    table.handle_key(0x62, Some("b".to_owned()), Modifiers::default(), true);

    let events = table.drain_events();
    assert_eq!(
        events,
        vec![
            WindowEvent::FocusGained { window: win },
            WindowEvent::Key {
                window: win,
                keysym: 0x61,
                text: Some("a".to_owned()),
                modifiers: Modifiers::default(),
                pressed: true,
            },
            WindowEvent::FocusLost { window: win },
        ]
    );
}

#[test]
fn wayland_two_surfaces_get_independent_frames_and_input() {
    let mut table = SurfaceTable::new();
    let size_a = PixelSize {
        width: (CELL_WIDTH * 20) as u32,
        height: (CELL_HEIGHT * 10) as u32,
    };
    let size_b = PixelSize {
        width: (CELL_WIDTH * 12) as u32,
        height: (CELL_HEIGHT * 6) as u32,
    };

    let win_a = table
        .open_window(WindowConfig::new("wros.grimoire", "Grimoire"), size_a)
        .unwrap_or_else(|err| panic!("open_window A failed: {err}"));
    let win_b = table
        .open_window(WindowConfig::new("wros.greeter", "Sign in"), size_b)
        .unwrap_or_else(|err| panic!("open_window B failed: {err}"));
    assert_ne!(win_a, win_b);
    assert_eq!(table.window_count(), 2);

    let mut cell_a = Cell::new(" ");
    cell_a.bg = Color::Rgb(0x20, 0x40, 0x60);
    if let Some(slot_a) = table.window_mut(win_a) {
        assert!(slot_a.raster.draw([(0, 0, &cell_a)].into_iter()).is_ok());
    }
    let mut cell_b = Cell::new(" ");
    cell_b.bg = Color::Rgb(0xd6, 0xad, 0x60);
    if let Some(slot_b) = table.window_mut(win_b) {
        assert!(slot_b.raster.draw([(0, 0, &cell_b)].into_iter()).is_ok());
    }

    let mut buf_a = vec![0u8; buffer_bytes(size_a).unwrap_or(0)];
    let mut buf_b = vec![0u8; buffer_bytes(size_b).unwrap_or(0)];
    assert_eq!(
        table
            .render_into_slot(win_a, &mut buf_a)
            .unwrap_or_else(|err| panic!("render A failed: {err}")),
        Some(0)
    );
    assert_eq!(
        table
            .render_into_slot(win_b, &mut buf_b)
            .unwrap_or_else(|err| panic!("render B failed: {err}")),
        Some(0)
    );
    assert_eq!(&buf_a[0..4], &[0x60, 0x40, 0x20, 0xff]);
    assert_eq!(&buf_b[0..4], &[0x60, 0xad, 0xd6, 0xff]);

    assert_eq!(
        table
            .render_into_slot(win_a, &mut buf_a)
            .unwrap_or_else(|err| panic!("render A2 failed: {err}")),
        Some(1)
    );
    assert_eq!(
        table
            .render_into_slot(win_a, &mut buf_a)
            .unwrap_or_else(|err| panic!("render A3 failed: {err}")),
        None
    );
    assert_eq!(
        table
            .render_into_slot(win_b, &mut buf_b)
            .unwrap_or_else(|err| panic!("render B2 failed: {err}")),
        Some(1)
    );

    table.handle_frame_done(win_a);
    assert_eq!(table.window(win_a).map(|s| s.completed_frames), Some(1));
    assert_eq!(table.window(win_b).map(|s| s.completed_frames), Some(0));

    table.handle_keyboard_enter(win_a);
    table.handle_key(0x61, Some("a".to_owned()), Modifiers::default(), true);
    table.handle_keyboard_enter(win_b);
    table.handle_key(0x62, Some("b".to_owned()), Modifiers::default(), true);
    table.handle_pointer_enter(win_b, (CELL_WIDTH * 3) as f64, (CELL_HEIGHT * 2) as f64);
    table.handle_pointer_button(PointerButton::Left, true);
    table.handle_close_request(win_a);

    let events = table.drain_events();
    assert_eq!(
        events,
        vec![
            WindowEvent::FrameDone { window: win_a },
            WindowEvent::FocusGained { window: win_a },
            WindowEvent::Key {
                window: win_a,
                keysym: 0x61,
                text: Some("a".to_owned()),
                modifiers: Modifiers::default(),
                pressed: true,
            },
            WindowEvent::FocusLost { window: win_a },
            WindowEvent::FocusGained { window: win_b },
            WindowEvent::Key {
                window: win_b,
                keysym: 0x62,
                text: Some("b".to_owned()),
                modifiers: Modifiers::default(),
                pressed: true,
            },
            WindowEvent::PointerMove {
                window: win_b,
                cell: CellPos { column: 3, row: 2 },
                pixel: (24, 32),
            },
            WindowEvent::PointerButton {
                window: win_b,
                button: PointerButton::Left,
                pressed: true,
                cell: CellPos { column: 3, row: 2 },
            },
            WindowEvent::CloseRequested { window: win_a },
        ]
    );
}

#[test]
fn wayland_drain_input_keeps_lifecycle_events() {
    let mut table = SurfaceTable::new();
    let win = table
        .open_window(
            WindowConfig::new("wros.greeter", "Sign in"),
            PixelSize {
                width: 640,
                height: 400,
            },
        )
        .unwrap_or_else(|err| panic!("open_window failed: {err}"));
    table.handle_keyboard_enter(win);
    table.handle_key(0x61, Some("a".to_owned()), Modifiers::default(), true);
    table.handle_frame_done(win);
    table.handle_close_request(win);
    table.drain_input();
    let events = table.drain_events();
    assert_eq!(
        events,
        vec![
            WindowEvent::FocusGained { window: win },
            WindowEvent::FrameDone { window: win },
            WindowEvent::CloseRequested { window: win },
        ]
    );
}

#[test]
fn wayland_compose_and_colemak_decode_events() {
    #[cfg(target_os = "linux")]
    {
        let mut xkb = crate::client::XkbState::default();
        if xkb.load_named_layout("us", "colemak") {
            // Physical QWERTY 'e' (evdev 18) produces 'f' in Colemak.
            let decoded = xkb.translate_key(18, true);
            assert!(decoded.is_some());
            if let Some((sym, text, mods)) = decoded {
                assert_eq!(text.as_deref(), Some("f"));
                let ev = WindowEvent::Key {
                    window: crate::WindowId(1),
                    keysym: sym,
                    text,
                    modifiers: mods,
                    pressed: true,
                };
                assert_eq!(
                    to_crossterm_event(&ev),
                    Some(Event::Key(KeyEvent::new_with_kind(
                        KeyCode::Char('f'),
                        KeyModifiers::NONE,
                        KeyEventKind::Press,
                    )))
                );
            }
        }
        // Minimal compose table: <Multi_key> <e> <apostrophe> -> "é"
        let compose = b"<Multi_key> <e> <apostrophe> : \"\xc3\xa9\" eacute\n".to_vec();
        assert!(xkb.load_compose_buffer(compose));
    }

    let enter_ev = WindowEvent::Key {
        window: crate::WindowId(1),
        keysym: 0xff0d,
        text: None,
        modifiers: Modifiers::default(),
        pressed: true,
    };
    assert_eq!(
        to_crossterm_event(&enter_ev),
        Some(Event::Key(KeyEvent::new_with_kind(
            KeyCode::Enter,
            KeyModifiers::NONE,
            KeyEventKind::Press,
        )))
    );
}

#[test]
fn wayland_app_id_validation() {
    assert!(WindowConfig::is_valid_app_id("wros.grimoire"));
    assert!(WindowConfig::is_valid_app_id("wros.greeter"));
    assert!(WindowConfig::is_valid_app_id("wros.installer"));
    assert!(!WindowConfig::is_valid_app_id(""));
    assert!(!WindowConfig::is_valid_app_id(".leading-dot"));
    assert!(!WindowConfig::is_valid_app_id("bad id with spaces"));
}

#[test]
fn wayland_ctrl_k_decodes_as_control_k_press() {
    #[cfg(target_os = "linux")]
    {
        let mut xkb = crate::client::XkbState::default();
        if xkb.load_named_layout("us", "") {
            // Standard XKB Control modifier bit is 1 << 2 (0x4); evdev KEY_K is 37.
            xkb.update_modifiers(0x4, 0, 0, 0);
            let decoded = xkb.translate_key(37, true);
            assert!(decoded.is_some());
            if let Some((sym, text, mods)) = decoded {
                assert!(mods.ctrl, "Control modifier must be active");
                let ev = WindowEvent::Key {
                    window: crate::WindowId(1),
                    keysym: sym,
                    text,
                    modifiers: mods,
                    pressed: true,
                };
                assert_eq!(
                    to_crossterm_event(&ev),
                    Some(Event::Key(KeyEvent::new_with_kind(
                        KeyCode::Char('k'),
                        KeyModifiers::CONTROL,
                        KeyEventKind::Press,
                    )))
                );
            }
        }
    }
}

#[test]
fn wayland_deferred_present_retries_after_buffer_release() {
    let pixels = PixelSize {
        width: 640,
        height: 400,
    };
    let mut table = SurfaceTable::new();
    let win = table
        .open_window(
            WindowConfig::new("wros.installer", "WrOS Installer"),
            pixels,
        )
        .unwrap_or_else(|err| panic!("open_window failed: {err}"));
    let mut shm = vec![0u8; buffer_bytes(pixels).unwrap_or(0)];

    // First two frames occupy both SHM ring slots.
    assert_eq!(table.render_into_slot(win, &mut shm).unwrap(), Some(0));
    assert_eq!(table.render_into_slot(win, &mut shm).unwrap(), Some(1));
    assert!(!table.window(win).unwrap().pending_present);

    // A third frame drawn while both slots are held defers and records pending_present.
    assert_eq!(table.render_into_slot(win, &mut shm).unwrap(), None);
    assert!(table.window(win).unwrap().pending_present);
    assert_eq!(table.pending_present_windows(), vec![win]);

    // Once the compositor releases a buffer, presenting succeeds and clears pending_present.
    table.release_buffer(win, 0);
    assert_eq!(table.render_into_slot(win, &mut shm).unwrap(), Some(0));
    assert!(!table.window(win).unwrap().pending_present);
    assert!(table.pending_present_windows().is_empty());
}
