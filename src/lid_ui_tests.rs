use super::*;
use crate::app::shell::{Category, Panel, Route};
use crate::lid::LidClose;

fn power_page(tag: &str) -> Desk {
    let mut desk = Desk::open(book(tag, true), 100, 30);
    desk.app.deck.simulate();
    desk.app.open_settings_at(&[
        Route::Category(Category::System),
        Route::Panel(Panel::Power),
    ]);
    desk.draw();
    desk
}

#[test]
fn the_lid_choice_shows_only_where_the_session_can_lock() {
    let mut desk = power_page("lid-hidden");
    desk.app.deck.lid_settings = Some(desk.root.join("home/.config/grimoire/lid.json"));
    desk.draw();
    assert!(!desk.shows("When the lid closes"));
}

#[test]
fn the_lid_choice_cycles_and_is_saved() {
    let mut desk = power_page("lid-cycle");
    let settings = desk.root.join("home/.config/grimoire/lid.json");
    desk.app.deck.lid_settings = Some(settings.clone());
    desk.app.deck.lock_available = true;
    desk.app.deck.suspend_available = true;
    desk.draw();
    assert!(desk.shows("When the lid closes: lock and sleep"));
    assert!(desk.shows("On battery, WrOS warns at 20% and 10%."));
    // Lock writing session stays the last row: the VM lock test reaches it with End.
    let rows = desk.rows();
    let row = |label: &str| rows.iter().position(|r| r.contains(label)).unwrap();
    assert!(row("When the lid closes") < row("Shutdown"));
    assert!(row("Restart") < row("Lock writing session"));

    desk.choose("When the lid closes: lock and sleep");
    assert_eq!(crate::lid::load(&settings), LidClose::Lock);
    assert_eq!(
        desk.app.deck.shell.notices.latest(),
        Some("Closing the lid now saves and locks. The laptop stays awake.")
    );
    desk.choose("When the lid closes: lock, stay awake");
    assert_eq!(crate::lid::load(&settings), LidClose::Nothing);
    assert!(desk.shows("When the lid closes: do nothing"));
    desk.choose("When the lid closes: do nothing");
    assert_eq!(crate::lid::load(&settings), LidClose::LockAndSleep);
}

#[test]
fn a_closed_lid_does_what_the_writer_chose_and_a_low_battery_always_sleeps() {
    use crate::battery::{GRACE, Reading};
    use std::time::Instant;
    let plugged = Reading::default();
    let reserve = Reading {
        percent: Some(8),
        discharging: true,
        critical: true,
    };
    let mut desk = power_page("lid-events");
    let deck = &mut desk.app.deck;
    deck.lock_available = true;
    deck.suspend_available = true;
    for (choice, lid) in [
        (LidClose::LockAndSleep, Some(true)),
        (LidClose::Lock, Some(false)),
        (LidClose::Nothing, None),
    ] {
        desk.app.deck.lid_close = choice;
        let now = Instant::now();
        assert_eq!(desk.app.power_event(true, plugged, now), lid, "{choice:?}");
        assert_eq!(
            desk.app.power_event(false, plugged, now),
            None,
            "{choice:?}"
        );
        // The battery counts down first, then sleeps, whatever the lid choice.
        assert_eq!(
            desk.app.power_event(false, reserve, now),
            None,
            "{choice:?}"
        );
        assert_eq!(
            desk.app.power_event(false, reserve, now + GRACE),
            Some(true),
            "{choice:?}"
        );
        desk.app.deck.battery = Default::default();
    }
    // Where sleep is unavailable, lock and sleep only locks, and the battery only warns.
    desk.app.deck.suspend_available = false;
    desk.app.deck.lid_close = LidClose::LockAndSleep;
    let now = Instant::now();
    assert_eq!(desk.app.power_event(true, plugged, now), Some(false));
    assert_eq!(desk.app.power_event(false, reserve, now), None);
    assert_eq!(desk.app.power_event(false, reserve, now + GRACE), None);
    // Without the lock, a closed lid asks for nothing at all.
    desk.app.deck.lock_available = false;
    assert_eq!(desk.app.power_event(true, plugged, now), None);
}

#[test]
fn lock_only_lid_close_waits_for_the_current_system_request() {
    let mut desk = Desk::open(book("lid-waits-for-system", true), 100, 30);
    desk.app.deck.lock_available = true;
    desk.app.deck.lid_close = LidClose::Lock;
    desk.app.overlay = Overlay::None;
    desk.app.focus = Focus::Editor;
    desk.typed("Save this before the lid locks. ");
    desk.app.deck.busy = true;

    let now = std::time::Instant::now();
    let battery = crate::battery::Reading::default();
    assert_eq!(desk.app.power_event(true, battery, now), Some(false));
    assert!(!desk.app.request_power_lock(false));
    assert!(!desk.app.deck.lock_requested);
    // Not for long, if the request takes its time.
    desk.app.deck.lock_since = now.checked_sub(std::time::Duration::from_secs(4));
    assert!(desk.app.request_power_lock(false));
    assert!(std::mem::take(&mut desk.app.deck.lock_requested));
    assert!(
        !desk.app.request_power_lock(false),
        "the next one waits anew"
    );

    desk.app.deck.busy = false;
    desk.app.deck.lock_waiting = true; // Lock was chosen too, just before the lid closed
    assert_eq!(desk.app.power_event(true, battery, now), Some(false));
    assert!(desk.app.request_power_lock(false));
    assert!(desk.app.deck.lock_requested);
    assert!(!desk.app.deck.lock_waiting, "one unlock is enough");
    desk.app.deck.busy = true;
    assert!(
        desk.app.request_power_lock(false),
        "a lock on its way will do"
    );
    desk.app.deck.busy = false;
    assert!(!desk.app.deck.suspend_requested);
    assert!(
        fs::read_to_string(first_scene(&desk.root))
            .unwrap()
            .contains("Save this before the lid locks.")
    );
}

/// A desk that can lock and sleep, with a backup or a system request that takes its time.
fn sleepy(tag: &str) -> Desk {
    let mut desk = Desk::open(book(tag, true), 100, 30);
    desk.app.deck.simulate();
    desk.app.deck.lock_available = true;
    desk.app.deck.suspend_available = true;
    desk.app.deck.sleeps_while_locked = true;
    desk
}

fn running() -> Option<crate::backup_service::Job> {
    Some(crate::backup_service::Job::running_for_test(None))
}

#[test]
fn a_locked_laptop_sleeps_each_time_its_lid_closes() {
    use std::time::{Duration, Instant};
    let mut desk = sleepy("lid-locked");
    let (power, start) = (crate::battery::Reading::default(), Instant::now());
    let (mut handled, mut slept) = (false, 0);
    let mut asks = |desk: &mut Desk, lid: bool, after: u64| {
        let now = start + Duration::from_secs(after);
        let asks = desk
            .app
            .sleep_while_locked(lid, power, now, slept, &mut handled);
        slept += u64::from(asks) * crate::app::wros::SLEPT;
        asks
    };
    // Locked from the menu, then closed. Woken, and closed again without an unlock.
    assert!(!asks(&mut desk, false, 0));
    assert!(asks(&mut desk, true, 1));
    assert!(!asks(&mut desk, true, 2), "once for each time it closes");
    assert!(!asks(&mut desk, false, 3));
    assert!(asks(&mut desk, true, 4));
    // Something else woke it in the bag.
    assert!(!asks(&mut desk, true, 5));
    assert!(!asks(&mut desk, true, 60));
    assert!(asks(&mut desk, true, 66));
    // Only if that is what the lid is for, and only where it can.
    for choice in [LidClose::Lock, LidClose::Nothing] {
        desk.app.deck.lid_close = choice;
        assert!(!asks(&mut desk, false, 70) && !asks(&mut desk, true, 71));
    }
    desk.app.deck.lid_close = LidClose::LockAndSleep;
    desk.app.deck.sleeps_while_locked = false;
    assert!(!asks(&mut desk, true, 72));
}

#[test]
fn locked_at_another_screen_with_the_lid_closed_it_stays_awake() {
    use std::time::{Duration, Instant};
    let mut desk = sleepy("lid-locked-docked");
    let (power, start) = (crate::battery::Reading::default(), Instant::now());
    // The lid was closed long before, and that closing has had its say.
    let mut handled = true;
    for after in [0, 59, 61, 3600] {
        let now = start + Duration::from_secs(after);
        assert!(
            !desk
                .app
                .sleep_while_locked(true, power, now, 7, &mut handled)
        );
    }
    // It can also have slept and woken before the first look at it.
    desk.app.on_unlocked(0);
    desk.app.about_to_lock(true, 7);
    // Asked to sleep there, then woken by the keyboard: unless someone unlocks it, it sleeps again.
    let slept = 7 + crate::app::wros::SLEPT;
    let asks = |desk: &mut Desk, after: u64, handled: &mut bool| {
        let now = start + Duration::from_secs(4000 + after);
        desk.app
            .sleep_while_locked(true, power, now, slept, handled)
    };
    assert!(!asks(&mut desk, 0, &mut handled));
    assert!(!asks(&mut desk, 59, &mut handled));
    assert!(asks(&mut desk, 61, &mut handled));
}

#[test]
fn sleep_behind_the_lock_waits_for_what_runs_and_tries_again_when_refused() {
    use std::time::{Duration, Instant};
    let mut desk = sleepy("lid-locked-waits");
    let (power, now) = (crate::battery::Reading::default(), Instant::now());
    let mut handled = false;
    desk.app.deck.shell.backup.job = running();
    assert!(
        !desk
            .app
            .sleep_while_locked(true, power, now, 0, &mut handled)
    );
    desk.app.deck.shell.backup.job = None;
    // A system request's answer is seen here, and kept for the desk.
    desk.app.deck.request(wros_sys::Request::Refresh);
    assert!(desk.app.deck.busy);
    let end = Instant::now() + Duration::from_secs(10);
    while !desk
        .app
        .sleep_while_locked(true, power, now, 0, &mut handled)
    {
        assert!(Instant::now() < end, "the request never finished");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(desk.app.deck.busy);
    // Refused: not again at once, but again.
    assert!(
        !desk
            .app
            .sleep_while_locked(true, power, now, 0, &mut handled)
    );
    let later = now + Duration::from_secs(31);
    assert!(
        desk.app
            .sleep_while_locked(true, power, later, 0, &mut handled)
    );
    // It took that one.
    let later = now + Duration::from_secs(62);
    assert!(!desk.app.sleep_while_locked(
        true,
        power,
        later,
        crate::app::wros::SLEPT,
        &mut handled
    ));
    assert!(handled);
    desk.app.on_unlocked(0);
    desk.app.tick_deck();
    assert!(!desk.app.deck.busy && desk.app.deck.snapshot.is_some());
}

#[test]
fn a_sleep_that_failed_is_said_after_the_unlock() {
    use crate::app::wros::SLEPT;
    let mut desk = sleepy("sleep-failed");
    let failed = "The laptop didn't sleep. It stayed on, and locked.";
    let usual = "Writing session unlocked.";
    // Whether sleep was asked for, how far the clocks moved, and what WrOS says.
    for (suspend, moved, says) in [
        (true, 0, failed),
        (true, SLEPT - 1, failed),
        (true, SLEPT, usual),
        (false, 0, usual),
    ] {
        desk.app.msg.clear();
        desk.app.about_to_lock(suspend, 40);
        desk.app.on_unlocked(40 + moved);
        assert_eq!(desk.app.deck.shell.notices.latest(), Some(says));
        // In the writing screen too, when there's something to know.
        assert_eq!(desk.app.msg == failed, says == failed);
    }
    // A later one failed, after one that worked.
    let (power, now) = (Default::default(), std::time::Instant::now());
    let mut handled = false;
    desk.app.about_to_lock(true, 0);
    assert!(
        !desk
            .app
            .sleep_while_locked(false, power, now, SLEPT, &mut handled)
    );
    assert!(
        desk.app
            .sleep_while_locked(true, power, now, SLEPT, &mut handled)
    );
    desk.app.on_unlocked(SLEPT);
    assert_eq!(desk.app.deck.shell.notices.latest(), Some(failed));
    // The battery asked for it, but it isn't why it slept: it didn't.
    let low = crate::battery::Reading {
        percent: Some(7),
        discharging: true,
        critical: true,
    };
    desk.app.power_event(false, low, now);
    let due = now + crate::battery::GRACE;
    assert_eq!(desk.app.power_event(false, low, due), Some(true));
    desk.app.about_to_lock(true, 0);
    desk.app.msg.clear();
    desk.app.on_unlocked(0);
    assert_eq!(desk.app.msg, failed);
    desk.app.about_to_lock(false, 0);
    desk.app.on_unlocked(0);
    assert_eq!(desk.app.deck.shell.notices.latest(), Some(usual));
}

#[test]
fn unlocking_during_a_backup_does_not_claim_a_battery_sleep() {
    if !shelf_home("lid_ui_tests::unlocking_during_a_backup_does_not_claim_a_battery_sleep") {
        return;
    }
    let mut desk = sleepy("reserve-during-backup");
    let low = crate::battery::Reading {
        percent: Some(7),
        discharging: true,
        critical: true,
    };
    let now = std::time::Instant::now();
    desk.app.deck.shell.backup.job = running();
    desk.app.about_to_lock(false, 0);
    let mut handled = false;
    for at in [now, now + crate::battery::GRACE] {
        assert!(!desk.app.sleep_while_locked(false, low, at, 0, &mut handled));
    }
    assert!(desk.app.deck.sleep_when_free);
    desk.app.on_unlocked(0);
    assert_eq!(
        desk.app.deck.shell.notices.latest(),
        Some("Writing session unlocked.")
    );
}

#[test]
fn a_sleep_that_failed_is_tried_again_only_while_nobody_is_there() {
    use crate::app::wros::SLEPT;
    use crate::battery::Reading;
    use std::time::{Duration, Instant};
    let low = Reading {
        percent: Some(7),
        discharging: true,
        critical: true,
    };
    // Whether the lid is shut, the battery, what the lid is for, and whether it tries again.
    for (lid, battery, choice, again) in [
        (true, Reading::default(), LidClose::LockAndSleep, true),
        (true, Reading::default(), LidClose::Nothing, true),
        (false, Reading::default(), LidClose::LockAndSleep, false),
        (false, low, LidClose::LockAndSleep, true),
    ] {
        let mut desk = sleepy("sleep-again");
        desk.app.deck.lid_close = choice;
        desk.app.about_to_lock(true, 0);
        let start = Instant::now();
        // Closing the lid has had its answer by the time the lock is up.
        let mut handled = true;
        let mut asks = |lid: bool, after: u64, slept: u64| {
            let now = start + Duration::from_secs(after);
            desk.app
                .sleep_while_locked(lid, battery, now, slept, &mut handled)
        };
        assert!(!asks(lid, 1, 0), "the first one may still be on its way");
        assert_eq!(asks(lid, 31, 0), again, "lid {lid}, {choice:?}");
        assert!(!asks(lid, 32, 0));
        assert_eq!(asks(lid, 62, 0), again);
        // Shut later, it is asked for then. Asleep at last, it isn't any more.
        assert!(asks(true, 93, 0));
        assert!(!asks(true, 124, SLEPT));
    }
}

#[test]
fn a_locked_laptop_sleeps_at_the_battery_reserve() {
    use crate::battery::{GRACE, Reading};
    let mut desk = sleepy("battery-locked");
    let low = Reading {
        percent: Some(7),
        discharging: true,
        critical: true,
    };
    let (now, mut handled) = (std::time::Instant::now(), false);
    desk.app.deck.shell.backup.job = running();
    assert!(
        !desk
            .app
            .sleep_while_locked(false, low, now, 0, &mut handled)
    );
    assert!(
        !desk
            .app
            .sleep_while_locked(false, low, now + GRACE, 0, &mut handled)
    );
    // It is asked for once, and remembered until the backup is done.
    desk.app.deck.shell.backup.job = None;
    assert!(
        desk.app
            .sleep_while_locked(false, low, now + GRACE, 0, &mut handled)
    );
    // The clocks move a little without a sleep. That isn't one.
    let later = now + GRACE + std::time::Duration::from_secs(31);
    assert!(
        desk.app
            .sleep_while_locked(false, low, later, 3, &mut handled)
    );
    let slept = 3 + crate::app::wros::SLEPT;
    assert!(
        !desk
            .app
            .sleep_while_locked(false, low, later, slept, &mut handled)
    );
    assert!(!desk.app.deck.sleep_when_free);
}

#[test]
fn the_battery_can_ask_just_as_a_sleep_ends() {
    use crate::battery::{GRACE, Reading};
    let mut desk = sleepy("battery-after-lid");
    let low = Reading {
        percent: Some(7),
        discharging: true,
        critical: true,
    };
    let (now, mut handled) = (std::time::Instant::now(), false);
    // The lid sleeps it while the battery counts down, and it wakes as that runs out.
    assert!(desk.app.sleep_while_locked(true, low, now, 0, &mut handled));
    let slept = crate::app::wros::SLEPT;
    assert!(
        desk.app
            .sleep_while_locked(false, low, now + GRACE, slept, &mut handled)
    );
}

#[test]
fn sleep_during_a_backup_locks_after_a_moment_and_sleeps_when_it_is_done() {
    use wros_sys::PowerAction;
    let past = || std::time::Instant::now().checked_sub(std::time::Duration::from_secs(4));
    let (power, now) = (
        crate::battery::Reading::default(),
        std::time::Instant::now(),
    );
    // From the menu.
    let mut desk = sleepy("sleep-locks-first");
    desk.app.deck.shell.backup.job = running();
    desk.app.overlay = Overlay::Deck(crate::app::wros::Page::Power {
        action: PowerAction::Suspend,
        yes: true,
    });
    desk.key(KeyCode::Enter);
    desk.app.tick_deck();
    assert!(!desk.app.deck.lock_requested, "it gets a moment");
    desk.app.deck.power_wait.as_mut().unwrap().since = past().unwrap();
    desk.app.tick_deck();
    assert!(std::mem::take(&mut desk.app.deck.lock_requested));
    assert!(!desk.app.deck.suspend_requested, "the backup still runs");
    let mut handled = false;
    assert!(
        !desk
            .app
            .sleep_while_locked(false, power, now, 0, &mut handled)
    );
    desk.app.deck.shell.backup.job = None;
    // Settings, open behind the lock since the choice, can still be reading the system's status.
    let end = now + std::time::Duration::from_secs(60);
    while !desk
        .app
        .sleep_while_locked(false, power, now, 0, &mut handled)
    {
        assert!(std::time::Instant::now() < end, "it never slept");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    // Unlocked before that, it stays awake.
    desk.app.on_unlocked(0);
    let later = now + std::time::Duration::from_secs(60);
    assert!(
        !desk
            .app
            .sleep_while_locked(false, power, later, 0, &mut handled)
    );

    // Something else can lock it in that moment. The sleep is still to come.
    for (suspend, waits) in [(false, true), (true, false)] {
        desk.app.deck.shell.backup.job = running();
        assert!(desk.app.request_suspend());
        desk.app.about_to_lock(suspend, 0);
        assert!(desk.app.deck.power_wait.is_none());
        assert_eq!(desk.app.deck.sleep_when_free, waits);
        desk.app.on_unlocked(0);
        desk.app.deck.shell.backup.job = None;
    }

    // From the lid. It has to be asked again behind the lock, unless it was opened.
    desk.app.deck.shell.backup.job = running();
    assert_eq!(desk.app.power_event(true, power, now), Some(true));
    assert!(!desk.app.request_power_lock(true) && !desk.app.deck.lock_requested);
    desk.app.deck.lock_since = past();
    assert!(
        !desk.app.request_power_lock(true),
        "the sleep is still to come"
    );
    assert!(std::mem::take(&mut desk.app.deck.lock_requested));
    desk.app.deck.shell.backup.job = None;
    assert!(
        !desk
            .app
            .sleep_while_locked(false, power, now, 0, &mut handled)
    );
    assert!(
        desk.app
            .sleep_while_locked(true, power, now, 0, &mut handled)
    );

    // From the battery, which asks once.
    desk.app.on_unlocked(0);
    desk.app.deck.shell.backup.job = running();
    // Also with the lid closed at another screen, where the lid itself asks for nothing.
    for (lid, choice) in [(false, LidClose::LockAndSleep), (true, LidClose::Nothing)] {
        desk.app.deck.lid_close = choice;
        desk.app.power_event(lid, power, now);
        assert!(desk.app.request_power_lock(true));
        assert!(desk.app.deck.power_wait.take().is_some());
    }
}

#[test]
fn battery_warnings_and_the_countdown_show_in_the_status_bar_and_notices() {
    use crate::battery::{GRACE, Reading};
    use std::time::Instant;
    let on = |percent: u8| Reading {
        percent: Some(percent),
        discharging: true,
        critical: percent <= 8,
    };
    let mut desk = Desk::open(book("battery-warnings", true), 120, 30);
    desk.app.deck.lock_available = true;
    desk.app.deck.suspend_available = true;
    let now = Instant::now();
    desk.app.power_event(false, on(20), now);
    desk.draw();
    assert!(
        desk.status()
            .contains("Battery 20%. Plug in soon. At 8% WrOS saves"),
        "{}",
        desk.status()
    );
    desk.app.power_event(false, on(10), now);
    desk.draw();
    assert!(desk.status().contains("Battery 10%. Plug in now."));
    // At the reserve: saved first, then a countdown, and the notices keep it once.
    desk.app.focus = Focus::Editor;
    desk.typed("Words before the battery runs out. ");
    assert!(desk.app.project.dirty_count() > 0);
    assert_eq!(desk.app.power_event(false, on(8), now), None);
    assert_eq!(
        desk.app.project.dirty_count(),
        0,
        "saved when the countdown starts"
    );
    desk.draw();
    assert!(
        desk.status()
            .contains("sleeps in 30 seconds. Plug in to stay awake.")
    );
    desk.app.power_event(false, on(8), now + GRACE / 2);
    let notices: Vec<&str> = desk.app.deck.shell.notices.iter().collect();
    assert_eq!(
        notices.iter().filter(|n| n.contains("seconds")).count(),
        1,
        "{notices:?}"
    );
    assert_eq!(desk.app.power_event(false, on(8), now + GRACE), Some(true));
    // After unlocking, the status bar says why WrOS slept.
    desk.app.about_to_lock(true, 0);
    desk.app.on_unlocked(crate::app::wros::SLEPT);
    desk.draw();
    assert!(desk.app.msg.contains("battery reached its reserve"));
}

#[test]
fn a_reserve_request_survives_reopening_the_lid_during_a_backup() {
    if !shelf_home("lid_ui_tests::a_reserve_request_survives_reopening_the_lid_during_a_backup") {
        return;
    }
    let mut desk = sleepy("reserve-and-lid");
    let now = std::time::Instant::now();
    let low = crate::battery::Reading {
        percent: Some(7),
        discharging: true,
        critical: true,
    };
    desk.app.deck.shell.backup.job = running();
    desk.app.power_event(false, low, now);
    let due = now + crate::battery::GRACE;
    assert_eq!(desk.app.power_event(true, low, due), Some(true));
    assert!(desk.app.request_power_lock(true));
    desk.app.power_event(false, low, due);
    desk.app.deck.shell.backup.job = None;
    desk.app.tick_deck();
    assert!(desk.app.deck.suspend_requested);
}

#[test]
fn the_reserve_warning_does_not_promise_a_failed_save() {
    if !shelf_home("lid_ui_tests::the_reserve_warning_does_not_promise_a_failed_save") {
        return;
    }
    let mut desk = sleepy("reserve-save-conflict");
    desk.app.deck.suspend_available = false;
    desk.app.overlay = Overlay::None;
    desk.app.focus = Focus::Editor;
    desk.typed("Words that need saving. ");
    let scene = first_scene(&desk.root);
    fs::remove_file(&scene).unwrap();
    fs::create_dir(&scene).unwrap();
    let now = std::time::Instant::now();
    let low = crate::battery::Reading {
        percent: Some(7),
        discharging: true,
        critical: true,
    };
    desk.app.power_event(false, low, now);
    assert_ne!(desk.app.project.dirty_count(), 0);
    let warning = desk.app.deck.battery.showing(now).unwrap();
    assert!(warning.contains("Plug in"));
    assert!(!warning.contains("words are saved"));
}
