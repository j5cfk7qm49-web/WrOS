//! Real Wayland two-toplevel verification helper for #190.
//! Opens two `xdg_toplevel` surfaces (`wros.grimoire` and `wros.grimoire.notes`) from one
//! process, commits distinct frames, and logs JSON events until both windows close.

#[cfg(target_os = "linux")]
fn main() {
    use ratatui::{backend::Backend, buffer::Cell, style::Color};
    use std::time::{Duration, Instant};
    use wros_wayland::{PixelSize, Presenter, WindowConfig, WindowEvent};

    let mut presenter = match Presenter::connect() {
        Ok(p) => p,
        Err(err) => {
            eprintln!("two_toplevels: connect failed: {err}");
            std::process::exit(1);
        }
    };
    let initial = PixelSize {
        width: 400,
        height: 240,
    };
    let win_a =
        match presenter.open_window(WindowConfig::new("wros.grimoire", "Grimoire Main"), initial) {
            Ok(id) => id,
            Err(err) => {
                eprintln!("two_toplevels: open A failed: {err}");
                std::process::exit(1);
            }
        };
    let win_b = match presenter.open_window(
        WindowConfig::new("wros.grimoire.notes", "Grimoire Notes"),
        initial,
    ) {
        Ok(id) => id,
        Err(err) => {
            eprintln!("two_toplevels: open B failed: {err}");
            std::process::exit(1);
        }
    };

    let deadline = Instant::now() + Duration::from_secs(5);
    while (!presenter.is_configured(win_a) || !presenter.is_configured(win_b))
        && Instant::now() < deadline
    {
        let _ = presenter.poll_events(Duration::from_millis(25));
    }

    let mut cell_a = Cell::new("A");
    cell_a.bg = Color::Rgb(0x20, 0x40, 0x60);
    if let Some(slot) = presenter.window_mut(win_a) {
        let _ = slot.raster.draw([(0, 0, &cell_a)].into_iter());
    }
    let mut cell_b = Cell::new("B");
    cell_b.bg = Color::Rgb(0xd6, 0xad, 0x60);
    if let Some(slot) = presenter.window_mut(win_b) {
        let _ = slot.raster.draw([(0, 0, &cell_b)].into_iter());
    }
    let _ = presenter.present(win_a);
    let _ = presenter.present(win_b);

    let frame_deadline = Instant::now() + Duration::from_secs(5);
    while (!presenter.first_frame_committed(win_a) || !presenter.first_frame_committed(win_b))
        && Instant::now() < frame_deadline
    {
        let _ = presenter.poll_events(Duration::from_millis(25));
    }
    if !presenter.first_frame_committed(win_a) || !presenter.first_frame_committed(win_b) {
        eprintln!(
            "two_toplevels: missing committed frame (a={}, b={})",
            presenter.first_frame_committed(win_a),
            presenter.first_frame_committed(win_b)
        );
        std::process::exit(1);
    }
    println!(
        "{{\"event\":\"ready\",\"a_frame\":{},\"b_frame\":{}}}",
        presenter.first_frame_committed(win_a),
        presenter.first_frame_committed(win_b)
    );

    let mut open_a = true;
    let mut open_b = true;
    let run_deadline = Instant::now() + Duration::from_secs(20);
    while (open_a || open_b) && Instant::now() < run_deadline {
        let events = match presenter.poll_events(Duration::from_millis(50)) {
            Ok(ev) => ev,
            Err(_) => break,
        };
        for ev in events {
            match ev {
                WindowEvent::FocusGained { window } => {
                    println!("{{\"event\":\"focus\",\"window\":{}}}", window.raw());
                }
                WindowEvent::Key {
                    window,
                    text,
                    pressed: true,
                    ..
                } => {
                    println!(
                        "{{\"event\":\"key\",\"window\":{},\"text\":\"{}\"}}",
                        window.raw(),
                        text.unwrap_or_default()
                    );
                }
                WindowEvent::Resized { window, pixels, .. } => {
                    println!(
                        "{{\"event\":\"resize\",\"window\":{},\"w\":{},\"h\":{}}}",
                        window.raw(),
                        pixels.width,
                        pixels.height
                    );
                    let _ = presenter.present(window);
                }
                WindowEvent::CloseRequested { window } => {
                    println!("{{\"event\":\"close\",\"window\":{}}}", window.raw());
                    presenter.close_window(window);
                    if window == win_a {
                        open_a = false;
                    }
                    if window == win_b {
                        open_b = false;
                    }
                }
                _ => {}
            }
        }
    }
    if open_a || open_b {
        eprintln!(
            "two_toplevels: timed out waiting for both windows to close (open_a={open_a}, open_b={open_b})"
        );
        std::process::exit(1);
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {}
