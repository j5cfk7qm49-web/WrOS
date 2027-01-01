use crate::{
    CellPos, CellSize, Modifiers, PixelSize, PointerButton, WindowConfig, WindowEvent,
    layer::{
        BarEdge, LayerAnchors, LayerBook, LayerKeyboard, LayerLevel, LayerShellSupport, LayerSpec,
        OutputChange, OutputId, OutputTable, PixelRect, resolve_configure,
    },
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

#[test]
fn layer_bar_geometry_anchors_and_exclusive_zone() {
    let top = LayerSpec::bar(BarEdge::Top, 16);
    let bottom = LayerSpec::bar(BarEdge::Bottom, 32);
    let (Ok(top), Ok(bottom)) = (top, bottom) else {
        panic!("bars with a height must build");
    };
    assert_eq!(top.level, LayerLevel::Top);
    assert_eq!(top.anchors.bits(), 0b1101); // top | left | right
    assert_eq!(top.size, (0, 16));
    assert_eq!(top.exclusive_zone, 16);
    assert_eq!(top.keyboard, LayerKeyboard::None);
    assert_eq!(bottom.anchors.bits(), 0b1110); // bottom | left | right
    assert_eq!(bottom.size, (0, 32));
    assert_eq!(bottom.exclusive_zone, 32);
    assert_ne!(top.namespace, bottom.namespace);
    assert_eq!(top.initial_pixels().height, 16);
    assert!(LayerSpec::bar(BarEdge::Top, 0).is_err());
    assert!(LayerSpec::bar(BarEdge::Top, u32::MAX).is_err());
}

#[test]
fn layer_overlay_geometry_margin_and_keyboard() {
    let spec = LayerSpec::overlay(PixelRect {
        x: 24,
        y: 16,
        width: 200,
        height: 120,
    });
    let Ok(spec) = spec else {
        panic!("overlay must build");
    };
    assert_eq!(spec.level, LayerLevel::Overlay);
    assert_eq!(
        spec.anchors,
        LayerAnchors {
            top: true,
            left: true,
            ..LayerAnchors::default()
        }
    );
    assert_eq!((spec.margin.left, spec.margin.top), (24, 16));
    assert_eq!((spec.margin.right, spec.margin.bottom), (0, 0));
    assert_eq!(spec.size, (200, 120));
    assert_eq!(spec.exclusive_zone, -1);
    assert_eq!(spec.keyboard, LayerKeyboard::OnDemand);
    assert_eq!(
        spec.initial_pixels(),
        PixelSize {
            width: 200,
            height: 120
        }
    );
    let empty = PixelRect {
        x: 0,
        y: 0,
        width: 0,
        height: 10,
    };
    assert!(LayerSpec::overlay(empty).is_err());
}

#[test]
fn layer_configure_keeps_current_size_for_zero_components() {
    let current = PixelSize {
        width: 640,
        height: 16,
    };
    assert_eq!(
        resolve_configure(current, 1920, 16),
        PixelSize {
            width: 1920,
            height: 16
        }
    );
    assert_eq!(resolve_configure(current, 0, 0), current);
    assert_eq!(
        resolve_configure(current, 0, 32),
        PixelSize {
            width: 640,
            height: 32
        }
    );
}

#[test]
fn layer_shell_absence_is_a_fallback_value() {
    assert_eq!(
        LayerShellSupport::from_offered(None),
        LayerShellSupport::Absent
    );
    assert_eq!(
        LayerShellSupport::from_offered(Some(0)),
        LayerShellSupport::Absent
    );
    assert!(!LayerShellSupport::Absent.is_available());
    assert!(!LayerShellSupport::Absent.supports_on_demand());
    let v3 = LayerShellSupport::from_offered(Some(3));
    assert!(v3.is_available() && !v3.supports_on_demand());
    // Versions above what WrOS binds are clamped.
    let v5 = LayerShellSupport::from_offered(Some(5));
    assert_eq!(v5, LayerShellSupport::Available { version: 4 });
    assert!(v5.supports_on_demand());
}

#[test]
fn layer_output_table_announces_on_done_and_reports_removal() {
    let mut outputs = OutputTable::default();
    let (a, b) = (OutputId(7), OutputId(9));
    outputs.add(a);
    outputs.add(a);
    outputs.add(b);
    assert!(outputs.announced().is_empty());
    outputs.set_name(a, "eDP-1".to_owned());
    outputs.set_scale(a, 0);
    outputs.mark_done(a);
    outputs.mark_done(a);
    let announced = outputs.announced();
    assert_eq!(announced.len(), 1);
    assert_eq!(announced[0].name.as_deref(), Some("eDP-1"));
    assert_eq!(announced[0].scale, 1);
    assert_eq!(outputs.take_changes(), vec![OutputChange::Added(a)]);
    // An output removed before it was announced leaves no trace for the caller.
    assert!(outputs.remove(b));
    assert!(outputs.take_changes().is_empty());
    assert!(outputs.remove(a));
    assert!(!outputs.remove(a));
    assert_eq!(outputs.take_changes(), vec![OutputChange::Removed(a)]);
    assert!(!outputs.contains(a));
}

#[test]
fn layer_book_removes_only_the_unplugged_outputs_surfaces() {
    let mut surfaces = SurfaceTable::new();
    let mut ids = Vec::new();
    for _ in 0..3 {
        let id = surfaces.open_window(
            WindowConfig::new("wros.bar.top", "bar"),
            PixelSize {
                width: 64,
                height: 16,
            },
        );
        let Ok(id) = id else {
            panic!("window must open");
        };
        ids.push(id);
    }
    let (one, two) = (OutputId(1), OutputId(2));
    let mut book = LayerBook::default();
    book.add(ids[0], one);
    book.add(ids[1], one);
    book.add(ids[2], two);
    assert_eq!(book.len(), 3);
    assert_eq!(book.output_of(ids[2]), Some(two));
    assert_eq!(book.remove_output(one), vec![ids[0], ids[1]]);
    assert_eq!(book.len(), 1);
    assert!(book.remove_output(one).is_empty());
    assert!(book.contains(ids[2]));
    assert!(book.remove(ids[2]));
    assert!(!book.remove(ids[2]));
    assert!(book.is_empty());
}

/// The raster's own clear fills with navy. A cell the theme leaves alone then stayed blue until
/// something redrew it: at sign-in, and after every unlock (#196).
#[test]
fn a_cleared_window_is_black_where_nothing_is_drawn() {
    use ratatui::backend::ClearType;
    let mut table = SurfaceTable::new();
    let size = PixelSize {
        width: (CELL_WIDTH * 4) as u32,
        height: (CELL_HEIGHT * 2) as u32,
    };
    let window = table
        .open_window(WindowConfig::new("wros.grimoire", "Grimoire"), size)
        .unwrap();
    let slot = table.window_mut(window).unwrap();
    let mut lit = Cell::new("█");
    lit.set_fg(Color::Red);
    for kind in [
        ClearType::All,
        ClearType::AfterCursor,
        ClearType::BeforeCursor,
        ClearType::CurrentLine,
        ClearType::UntilNewLine,
    ] {
        slot.clear_region(kind);
        let blue = slot
            .raster
            .get_pixmap_data()
            .as_chunks::<3>()
            .0
            .iter()
            .filter(|pixel| pixel[2] > 0)
            .count();
        assert_eq!(blue, 0, "{kind:?} left blue pixels");
        slot.raster.draw([(0, 0, &lit)].into_iter()).unwrap();
    }
}

#[test]
fn only_the_empty_cells_of_an_overlay_can_be_seen_through() {
    let size = PixelSize {
        width: 24,
        height: 32,
    };
    let mut frame = vec![0xff; buffer_bytes(size).unwrap()];
    let holes = [
        CellPos { column: 1, row: 1 },
        // Outside the surface: nothing to clear, and nothing goes wrong.
        CellPos { column: 9, row: 9 },
    ];
    crate::shm::clear_cells(&holes, size, &mut frame);
    for (i, pixel) in frame.as_chunks::<4>().0.iter().enumerate() {
        let (x, y) = (i % 24, i / 24);
        let hole = (8..16).contains(&x) && y >= 16;
        assert_eq!(*pixel, if hole { [0; 4] } else { [0xff; 4] }, "{x},{y}");
    }
}

/// Super+Ctrl+Shift+2 is still a 2, and so is Super+2 where Shift types the digits.
#[cfg(target_os = "linux")]
#[test]
fn number_keys_with_super_give_their_number() {
    const TWO: u32 = 3;
    for layout in ["us", "fr"] {
        let mut xkb = crate::client::XkbState::default();
        assert!(xkb.load_named_layout(layout, ""), "{layout}");
        // Shift is 0x1, Control 0x4, Super 0x40.
        for held in [0x40, 0x44, 0x45] {
            xkb.update_modifiers(held, 0, 0, 0);
            let (sym, text, modifiers) = xkb.translate_key(TWO, true).unwrap();
            assert_eq!((sym, text), (u32::from('2'), None), "{layout} {held:#x}");
            assert_eq!(modifiers.shift, held & 1 == 1);
        }
        xkb.update_modifiers(0x1, 0, 0, 0);
        let (sym, _, _) = xkb.translate_key(TWO, true).unwrap();
        assert_eq!(sym == u32::from('2'), layout == "fr");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn system_super_number_cancels_a_pending_accent() {
    let mut xkb = crate::client::XkbState::default();
    assert!(xkb.load_named_layout("us", "intl"));
    assert!(xkb.load_compose_buffer(b"<dead_acute> <e> : \"\xc3\xa9\" eacute\n".to_vec()));
    assert!(xkb.translate_key(40, true).is_none());
    xkb.update_modifiers(0x40, 0, 0, 0);
    let (sym, text, held) = xkb.translate_key(3, true).unwrap();
    assert!(held.logo);
    assert_eq!((sym, text), (u32::from('2'), None));
    xkb.update_modifiers(0, 0, 0, 0);
    assert_eq!(xkb.translate_key(18, true).unwrap().1.as_deref(), Some("e"));
}

#[test]
fn system_clearing_cells_stops_at_the_frame_edge() {
    let size = PixelSize {
        width: 24,
        height: 32,
    };
    let bytes = buffer_bytes(size).unwrap();
    let mut frames = vec![0xff; bytes * 2];
    crate::shm::clear_cells(&[CellPos { column: 0, row: 2 }], size, &mut frames);
    assert!(frames[bytes..].iter().all(|&byte| byte == 0xff));
}
