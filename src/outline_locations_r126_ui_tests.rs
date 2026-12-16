//! Round 126 checks for Item locations (#250, finding 4906653575):
//! paging through every route when a note sits in more places than one page
//! holds, opening a route on a later page, and never calling a reachable
//! location "in Unfiled" just because its routes fall past the first page.

use super::*;
use grimoire_brain::bounded_store::PagedBrain;
use grimoire_brain::model::NodeId;
use std::collections::BTreeSet;

struct Outlined {
    d: Desk,
    _data: tempfile::TempDir,
}

fn outlined(tag: &str, notes: &[&str]) -> Outlined {
    let data = tempfile::tempdir().unwrap();
    let library = data.path().join("Commonplace");
    let mut d = Desk::open(book(&format!("r126-{tag}"), true), 80, 24);
    d.app
        .commonplace
        .set_paths(library, data.path().join("cache"));
    d.press(KeyEvent::new(KeyCode::Char('3'), KeyModifiers::SUPER));
    for note in notes {
        d.key(KeyCode::Char('n'));
        d.typed(note);
        d.key(KeyCode::Enter);
    }
    Outlined { d, _data: data }
}

fn today() -> NodeId {
    NodeId::Today(chrono::Local::now().date_naive())
}

fn store(d: &mut Desk) -> &mut PagedBrain {
    d.app.outline_store_for_test().expect("the Outline's store")
}

fn select(d: &mut Desk, title: &str) {
    for _ in 0..40 {
        d.key(KeyCode::Up);
    }
    for _ in 0..40 {
        if d.rows().iter().any(|row| {
            row.contains(&format!("› • {title}")) || row.contains(&format!("› ▸ {title}"))
        }) {
            return;
        }
        d.key(KeyCode::Down);
    }
    panic!("no {title} row:\n{}", d.rows().join("\n"));
}

fn collect_details_screen_lines(d: &mut Desk, scrolls: usize) -> Vec<String> {
    let mut seen = Vec::new();
    for _ in 0..=scrolls {
        for row in d.rows() {
            if !seen.contains(&row) {
                seen.push(row);
            }
        }
        d.key(KeyCode::Down);
    }
    seen
}

/// 4906653575: a note in 30 places shows the first page with page and route
/// counts, moves to the second page with PageDown (and back with PageUp), and
/// opens a route on the second page just like one on the first page.
#[test]
fn item_locations_pages_through_thirty_places_and_opens_second_page_route_r126() {
    let mut o = outlined("thirty", &["Shared"]);
    let d = &mut o.d;
    let day = today();
    let shared = store(d)
        .outline_children(Some(day), 0, 64)
        .unwrap()
        .into_iter()
        .find(|entry| entry.row.body.lines().next() == Some("Shared"))
        .expect("Shared in Today")
        .row
        .id;

    // Place Shared under 29 named folders under Today (30 places in all).
    let mut after = None;
    for index in 1..=29 {
        let title = format!("Folder {index:02}");
        let (folder, placement) = store(d)
            .create_placed_note(Some(day), after, &title, None, BTreeSet::new())
            .unwrap();
        after = Some(placement);
        store(d).place_existing(shared, Some(folder), None).unwrap();
    }

    // Reload Today and open Item locations on Shared.
    d.key(KeyCode::Char('t'));
    select(d, "Shared");
    d.key(KeyCode::Char('i'));

    let page1_screen = d.rows().join("\n");
    assert!(
        d.shows("Locations · 30 places"),
        "expected 30 places header:\n{page1_screen}"
    );
    assert!(
        d.shows("30 routes"),
        "expected total route count on page 1:\n{page1_screen}"
    );
    assert!(
        d.shows("Page 1 of"),
        "expected Page 1 indicator:\n{page1_screen}"
    );

    // Move to page 2 with PageDown.
    d.key(KeyCode::PageDown);
    let page2_screen = d.rows().join("\n");
    assert!(
        d.shows("Page 2 of"),
        "expected Page 2 indicator after PageDown:\n{page2_screen}"
    );

    // Find the first numbered route on page 2 and extract its folder name.
    let route_row = d
        .rows()
        .iter()
        .find(|row| row.trim_start().starts_with("1 ") && row.contains("Folder "))
        .cloned()
        .unwrap_or_else(|| panic!("expected a numbered Folder route on page 2:\n{page2_screen}"));
    let folder_name = route_row
        .split("› ")
        .last()
        .expect("folder name at end of route")
        .trim()
        .to_owned();
    assert!(
        !page1_screen.contains("1  Today") || !route_row.ends_with("Today"),
        "page 2 route 1 should not be page 1's Today route:\n{page2_screen}"
    );

    // PageUp returns to page 1, and PageDown returns to page 2.
    d.key(KeyCode::PageUp);
    assert!(
        d.shows("Page 1 of"),
        "expected Page 1 after PageUp:\n{}",
        d.rows().join("\n")
    );
    d.key(KeyCode::PageDown);
    assert!(
        d.shows("Page 2 of"),
        "expected Page 2 after second PageDown:\n{}",
        d.rows().join("\n")
    );

    // Pressing 1 on page 2 opens that route, with Shared selected and Left going back.
    d.key(KeyCode::Char('1'));
    assert!(
        d.info().contains(&folder_name),
        "expected breadcrumb to show {folder_name}, got: {}",
        d.info()
    );
    assert!(
        d.shows("› • Shared") || d.shows("› ▸ Shared"),
        "expected Shared selected after opening page 2 route:\n{}",
        d.rows().join("\n")
    );
    d.key(KeyCode::Left);
    assert!(
        d.info().contains("Outline · Today"),
        "expected Left to go back to Today, got: {}",
        d.info()
    );
}

/// 4906653575: a reachable location whose routes fall past the first page is
/// never labelled "in Unfiled"; only a location whose parent truly has no
/// route from the top is labelled "in Unfiled".
#[test]
fn reachable_location_past_first_page_is_not_called_unfiled_r126() {
    let mut o = outlined("unfiled-label", &["Target", "Hub", "Reachable", "Orphan"]);
    let d = &mut o.d;
    let day = today();
    let find_in_today = |d: &mut Desk, title: &str| {
        store(d)
            .outline_children(Some(day), 0, 64)
            .unwrap()
            .into_iter()
            .find(|entry| entry.row.body.lines().next() == Some(title))
            .unwrap_or_else(|| panic!("no {title} in Today"))
    };
    let target = find_in_today(d, "Target");
    let hub = find_in_today(d, "Hub");
    let reachable = find_in_today(d, "Reachable");
    let orphan = find_in_today(d, "Orphan");

    // Build a 5-layer diamond above Hub so Hub has 32 routes from Today
    // (more than both the old 24-route cap and the new page size).
    let mut layer = hub.row.id;
    store(d).remove_placement(hub.placement).unwrap();
    for depth in 0..5 {
        let (left, _) = store(d)
            .create_placed_note(
                Some(day),
                None,
                &format!("D{depth}L"),
                None,
                BTreeSet::new(),
            )
            .unwrap();
        let (right, _) = store(d)
            .create_placed_note(
                Some(day),
                None,
                &format!("D{depth}R"),
                None,
                BTreeSet::new(),
            )
            .unwrap();
        if depth > 0 {
            // Detach the previous layer from Today so only the top layer sits in Today.
            for placement in store(d).locations_page(layer, 2).unwrap() {
                if placement.parent == Some(day) {
                    store(d).remove_placement(placement.placement).unwrap();
                }
            }
        }
        store(d).place_existing(layer, Some(left), None).unwrap();
        store(d).place_existing(layer, Some(right), None).unwrap();
        let (next, _) = store(d)
            .create_placed_note(
                Some(day),
                None,
                &format!("Top{depth}"),
                None,
                BTreeSet::new(),
            )
            .unwrap();
        // Move left and right under next.
        for child_id in [left, right] {
            for loc in store(d).locations_page(child_id, 2).unwrap() {
                if loc.parent == Some(day) {
                    store(d).remove_placement(loc.placement).unwrap();
                }
            }
            store(d).place_existing(child_id, Some(next), None).unwrap();
        }
        layer = next;
    }

    // Place Target under Hub (32 routes), Reachable (1 route) and Orphan (0 routes).
    store(d).remove_placement(target.placement).unwrap();
    store(d)
        .place_existing(target.row.id, Some(hub.row.id), None)
        .unwrap();
    store(d)
        .place_existing(target.row.id, Some(reachable.row.id), None)
        .unwrap();
    store(d)
        .place_existing(target.row.id, Some(orphan.row.id), None)
        .unwrap();
    // Remove Orphan from Today so Orphan is truly Unfiled (0 routes from the top).
    store(d).remove_placement(orphan.placement).unwrap();

    // Open Reachable in Today, select Target, and open Item locations.
    d.key(KeyCode::Char('t'));
    select(d, "Reachable");
    d.key(KeyCode::Right);
    select(d, "Target");
    d.key(KeyCode::Char('i'));

    let lines = collect_details_screen_lines(d, 20);
    let all_text = lines.join("\n");

    assert!(
        !all_text.contains("Under Reachable, in Unfiled"),
        "Reachable is reachable from Today and must not be labelled in Unfiled:\n{all_text}"
    );
    assert!(
        all_text.contains("Under Reachable") && all_text.contains("another page"),
        "expected Reachable to say its route is on another page:\n{all_text}"
    );
    assert!(
        all_text.contains("Under Orphan, in Unfiled"),
        "expected truly Unfiled parent Orphan to still be labelled in Unfiled:\n{all_text}"
    );
}
