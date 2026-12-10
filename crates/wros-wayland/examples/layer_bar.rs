//! Try the layer-shell bars under a running sway: a 16 px bar on the top edge and a 32 px
//! bar on the bottom edge of every output, with some text. Windows tile between them.
//! Bars follow outputs as they are plugged and unplugged. Press Ctrl-C to quit.

#[cfg(target_os = "linux")]
fn main() {
    use ratatui::{backend::Backend, buffer::Cell, style::Color};
    use std::{
        collections::{HashMap, HashSet},
        time::Duration,
    };
    use wros_wayland::{BarEdge, LayerShellSupport, OutputChange, OutputId, Presenter, WindowId};

    let mut presenter = match Presenter::connect() {
        Ok(p) => p,
        Err(err) => {
            eprintln!("layer_bar: connect failed: {err}");
            std::process::exit(1);
        }
    };
    if presenter.layer_shell_support() == LayerShellSupport::Absent {
        eprintln!("layer_bar: compositor has no zwlr_layer_shell_v1 (per-view bars would be used)");
        std::process::exit(1);
    }

    fn paint(presenter: &mut Presenter, id: WindowId, text: &str, bg: Color) {
        let Some(slot) = presenter.window_mut(id) else {
            return;
        };
        let (columns, rows) = (slot.cell_size.columns, slot.cell_size.rows);
        let mut cells = Vec::new();
        for row in 0..rows {
            for column in 0..columns {
                let mut cell = Cell::new(" ");
                if row == 0
                    && let Some(ch) = text.chars().nth(usize::from(column))
                {
                    cell.set_char(ch);
                }
                cell.fg = Color::Rgb(0xd6, 0xad, 0x60);
                cell.bg = bg;
                cells.push((column, row, cell));
            }
        }
        let _ = slot.raster.draw(cells.iter().map(|(x, y, c)| (*x, *y, c)));
        let _ = presenter.present(id);
    }

    // Per output: its top and bottom bar.
    let mut bars: HashMap<OutputId, (WindowId, WindowId)> = HashMap::new();
    let mut label: HashMap<WindowId, (String, Color)> = HashMap::new();
    let mut painted: HashSet<WindowId> = HashSet::new();
    loop {
        let mut pending = presenter
            .outputs()
            .into_iter()
            .map(|info| (info.id, info.name.unwrap_or_default()))
            .filter(|(id, _)| !bars.contains_key(id))
            .collect::<Vec<_>>();
        for (output, name) in pending.drain(..) {
            let top = presenter.open_bar(output, BarEdge::Top, 16);
            let bottom = presenter.open_bar(output, BarEdge::Bottom, 32);
            match (top, bottom) {
                (Ok(top), Ok(bottom)) => {
                    label.insert(
                        top,
                        (
                            format!(" WrOS top bar on {name}"),
                            Color::Rgb(0x20, 0x40, 0x60),
                        ),
                    );
                    label.insert(
                        bottom,
                        (
                            format!(" WrOS bottom bar on {name}"),
                            Color::Rgb(0x12, 0x12, 0x16),
                        ),
                    );
                    bars.insert(output, (top, bottom));
                }
                (top, bottom) => {
                    eprintln!("layer_bar: open failed: {:?} {:?}", top.err(), bottom.err());
                    std::process::exit(1);
                }
            }
        }
        let events = match presenter.poll_events(Duration::from_millis(100)) {
            Ok(events) => events,
            Err(err) => {
                eprintln!("layer_bar: {err}");
                std::process::exit(1);
            }
        };
        for change in presenter.take_output_changes() {
            if let OutputChange::Removed(output) = change {
                bars.remove(&output);
            }
        }
        // The first configure may keep the placeholder size, so paint once it has arrived.
        let ready: Vec<WindowId> = label
            .keys()
            .copied()
            .filter(|id| presenter.is_configured(*id) && !painted.contains(id))
            .collect();
        for id in ready {
            if let Some((text, bg)) = label.get(&id).cloned() {
                paint(&mut presenter, id, &text, bg);
                painted.insert(id);
            }
        }
        for event in events {
            match event {
                wros_wayland::WindowEvent::Resized { window, .. } => {
                    if let Some((text, bg)) = label.get(&window).cloned() {
                        paint(&mut presenter, window, &text, bg);
                    }
                }
                wros_wayland::WindowEvent::CloseRequested { window } => {
                    // Take the other bar of the pair down too; the loop reopens both
                    // if the output is still there.
                    let pair = bars
                        .iter()
                        .find(|(_, (top, bottom))| *top == window || *bottom == window)
                        .map(|(output, pair)| (*output, *pair));
                    if let Some((output, (top, bottom))) = pair {
                        bars.remove(&output);
                        for id in [top, bottom] {
                            label.remove(&id);
                            painted.remove(&id);
                            presenter.close_window(id);
                        }
                    }
                    presenter.close_window(window);
                }
                _ => {}
            }
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {}
