use super::{Deck, PendingPower, PowerWait};
use crate::app::App;
use grimoire_core::tutorial;
use std::time::Duration;
use wros_sys::{PowerAction, Request};

impl PowerWait {
    fn action(self) -> PowerAction {
        match self {
            PowerWait::Shutdown => PowerAction::Shutdown,
            PowerWait::Sleep => PowerAction::Suspend,
            PowerWait::Restart | PowerWait::UpdateRestart => PowerAction::Restart,
        }
    }
    fn noun(self) -> &'static str {
        match self {
            PowerWait::Shutdown => "Shutting down",
            PowerWait::Sleep => "Going to sleep",
            PowerWait::Restart => "Restarting",
            PowerWait::UpdateRestart => "Restarting to install the update",
        }
    }
    fn refused(self) -> &'static str {
        match self {
            PowerWait::Restart | PowerWait::Shutdown | PowerWait::Sleep => "Power unchanged:",
            PowerWait::UpdateRestart => "Not restarting:",
        }
    }
}

/// How long a lock waits for what is running.
const LOCK_WAIT: Duration = Duration::from_secs(3);
/// Behind the lock, how long until sleep is asked for again if the laptop is still awake.
const SLEEP_RETRY: Duration = Duration::from_secs(30);
/// `sleep_while_locked` takes this much more in `slept` for a sleep.
pub(crate) const SLEPT: u64 = 500;
/// Something other than the lid can wake a laptop. With its lid still closed, and nobody unlocking
/// it, it goes back to sleep after this long.
const AWAKE_CLOSED: Duration = Duration::from_secs(60);

/// Give up on a waiting restart or shutdown after this long (an offline sync that hangs).
const POWER_WAIT_LIMIT: Duration = Duration::from_secs(10 * 60);

fn capitalise(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

impl Deck {
    /// "Restarting when the sync finishes · 0:12 · Esc cancels" while a power action waits.
    pub(in crate::app) fn power_wait_line(&self) -> Option<String> {
        let pending = self.power_wait?;
        let time = wros_sys::elapsed_label(pending.since.elapsed())
            .map(|time| format!(" · {time}"))
            .unwrap_or_default();
        Some(format!(
            "{} when {} finishes{time} · Esc cancels",
            pending.kind.noun(),
            pending.what
        ))
    }
}

impl App {
    pub(crate) fn request_suspend(&mut self) -> bool {
        if !self.deck.suspend_available || !self.deck.lock_available || self.deck.live_session {
            self.deck.note = wros_sys::SUSPEND_UNAVAILABLE.into();
            self.deck.shell.notices.push(&self.deck.note);
            return true;
        }
        // A sync never holds sleep up: the lock never waits for the network (#168).
        if let Some(what) = self.sleep_blocker() {
            if !self.deck.sleeps_while_locked {
                self.deck.note = format!(
                    "{} is running. Wait for it to finish, then try again.",
                    capitalise(what)
                );
                self.deck.shell.notices.push(&self.deck.note);
                return false;
            }
            if self.deck.battery_due || !self.lid_sleeps() {
                // The battery asks once, so the wait has to remember it.
                self.power_hold(PowerWait::Sleep, what);
                return true;
            }
            // Behind the lock, a lid that is still closed asks again.
            if self.deck.lock_requested || self.lock_waits_for(true) {
                return false;
            }
            self.lock_now();
            if self.deck.lock_requested {
                self.start_final_sync();
            }
            return !self.deck.lock_requested;
        }
        self.request_console_lock();
        if self.deck.lock_requested {
            // Locking never waits for the network: start the final sync and lock now. If
            // sleep interrupts it, it finishes after wake.
            self.start_final_sync();
            self.deck.suspend_requested = true;
        }
        true
    }

    /// What a closed lid or a nearly empty battery asks for right now: nothing,
    /// a lock (`Some(false)`), or a lock and sleep (`Some(true)`). The battery
    /// warns first and counts down before it asks for sleep, whatever the lid choice.
    pub(crate) fn power_event(
        &mut self,
        lid_closed: bool,
        battery: crate::battery::Reading,
        now: std::time::Instant,
    ) -> Option<bool> {
        use crate::battery::Step;
        self.deck.lid_closed = lid_closed;
        if !lid_closed && !self.deck.lock_waiting {
            self.deck.lock_since = None; // it was opened again before the lock
        }
        let shown = self.deck.battery.showing(now).map(str::to_string);
        let step = self
            .deck
            .battery
            .read(battery, self.deck.suspend_available, now);
        self.deck.battery_due = step == Step::Sleep;
        // The notices keep each warning, and a countdown once, not every second of it.
        if let Some(said) = self.deck.battery.showing(now)
            && shown.as_deref() != Some(said)
            && (step == Step::Save || !said.contains(" seconds"))
        {
            self.deck.shell.notices.push(said);
            if battery.discharging {
                self.observe_deck(tutorial::Event::BatteryWarningShown);
            }
        }
        match step {
            Step::Sleep => return Some(true),
            Step::Save => {
                self.commit_saves();
            }
            Step::Nothing => {}
        }
        if !lid_closed || !self.deck.lock_available {
            return None;
        }
        match self.deck.lid_close {
            crate::lid::LidClose::Nothing => None,
            crate::lid::LidClose::Lock => Some(false),
            crate::lid::LidClose::LockAndSleep => Some(self.deck.suspend_available),
        }
    }

    /// Whether a lock still waits for the current system request. One can take minutes, downloading an
    /// update say, and nobody who chose Lock should leave an open laptop behind. So it waits for a
    /// moment only.
    fn lock_waits(&mut self) -> bool {
        self.lock_waits_for(self.deck.busy)
    }

    fn lock_waits_for(&mut self, running: bool) -> bool {
        let waits = running
            && self
                .deck
                .lock_since
                .get_or_insert_with(std::time::Instant::now)
                .elapsed()
                < LOCK_WAIT;
        if !waits {
            self.deck.lock_since = None;
        }
        waits
    }

    /// Lock now if it was chosen during a system request and has waited enough.
    pub(super) fn tick_lock_wait(&mut self) {
        if self.deck.lock_waiting && !self.lock_waits() {
            self.lock_now();
        }
    }

    /// Acts on `power_event`. False means the event must be retried after
    /// the current system or backup operation finishes, or in a moment.
    pub(crate) fn request_power_lock(&mut self, sleep: bool) -> bool {
        if sleep {
            return self.request_suspend();
        }
        if self.deck.lock_requested {
            return true; // that one will do
        }
        if self.deck.live_session || !self.deck.lock_available {
            self.request_console_lock(); // says why not
            return true;
        }
        if self.lock_waits() {
            return false;
        }
        self.lock_now();
        true
    }

    pub(in crate::app) fn cycle_lid_close(&mut self) {
        let Some(settings) = self.deck.lid_settings.clone() else {
            return;
        };
        let next = self.deck.lid_close.next();
        let saved = crate::lid::save(&settings, next);
        self.deck.note = match &saved {
            Ok(()) => {
                self.deck.lid_close = next;
                match next {
                    crate::lid::LidClose::LockAndSleep => {
                        "Closing the lid now saves, locks and sleeps."
                    }
                    crate::lid::LidClose::Lock => {
                        "Closing the lid now saves and locks. The laptop stays awake."
                    }
                    crate::lid::LidClose::Nothing => {
                        "Closing the lid now does nothing. Your project stays open."
                    }
                }
                .to_string()
            }
            Err(error) => format!("Couldn't save the lid choice: {error}"),
        };
        self.deck.shell.notices.push(&self.deck.note);
        if saved.is_ok() {
            self.observe_deck(tutorial::Event::LidChoiceSaved);
        }
    }

    /// What sleep waits for: a system request or a backup, never a sync.
    pub(super) fn sleep_blocker(&mut self) -> Option<&'static str> {
        self.deck.shell.backup.tick();
        if self.deck.busy {
            Some("the system request")
        } else if self.deck.shell.backup.job.is_some() {
            Some("the backup")
        } else {
            None
        }
    }

    /// What has to finish before WrOS can restart or shut down, if anything.
    fn power_blocker(&mut self) -> Option<&'static str> {
        self.deck.shell.backup.tick();
        if self.deck.busy {
            Some("the system request")
        } else if self.deck.shell.backup.job.is_some() {
            Some("the backup")
        } else if self.deck.shell.backup.sync.job.is_some() {
            Some("the sync")
        } else if self.deck.shell.backup.shelved_sync_running().is_some() {
            Some("the previous project's sync")
        } else {
            None
        }
    }

    /// Restart or shut down (#168): save, close this writing session, sync once, then go.
    /// Anything still running is waited for, not refused: the action is kept and tried
    /// again, every check included, once it finishes. Esc cancels the wait.
    /// False when refused (nothing will happen); true when sent or waiting.
    pub(in crate::app) fn power_off(&mut self, kind: PowerWait) -> bool {
        self.deck.power_wait = None;
        if !self.words_are_safe() || self.tree_stale || !self.conflicts().is_empty() {
            self.power_notice(format!(
                "{} unsaved buffers or source conflicts need attention. Return to writing to review them.",
                kind.refused()
            ));
            return false;
        }
        if !self.notes_are_safe() {
            self.power_notice(format!("{} {}", kind.refused(), self.msg));
            return false;
        }
        if kind == PowerWait::UpdateRestart && !self.update_staged_confirmed() {
            self.power_notice(
                "Not restarting: the system has not confirmed a staged update. Refresh Recovery status first.",
            );
            return false;
        }
        if let Some(what) = self.power_blocker() {
            self.power_hold(kind, what);
            return true;
        }
        self.save_deck();
        self.end_timeline_session(chrono::Local::now());
        if !self.final_sync_done() {
            // The final sync started; it is what we wait for now.
            self.power_hold(kind, "the final sync");
            return true;
        }
        if !self.final_copy_done() {
            self.power_hold(kind, "the copy to Google Drive");
            return true;
        }
        self.deck.shell.update_flow.last_result = None;
        self.deck.request(Request::Power(kind.action()));
        true
    }

    pub(super) fn power_hold(&mut self, kind: PowerWait, what: &'static str) {
        let since = match self.deck.power_wait {
            Some(PendingPower { since, .. }) => since,
            None => std::time::Instant::now(),
        };
        self.deck.power_wait = Some(PendingPower { kind, what, since });
        let line = self.deck.power_wait_line().unwrap_or_default();
        self.power_notice(line);
    }

    /// Said in Settings and in the writing status line.
    fn power_notice(&mut self, text: impl Into<String>) {
        self.deck.note = text.into();
        self.deck.shell.notices.push(&self.deck.note);
        self.msg = self.deck.note.clone();
    }

    /// Esc while a restart or shutdown waits: keep WrOS running.
    pub(super) fn cancel_power_wait(&mut self) -> bool {
        let Some(pending) = self.deck.power_wait.take() else {
            return false;
        };
        self.deck.shell.backup.copies.stay();
        self.power_notice(format!(
            "{} cancelled. {} carries on.",
            pending.kind.noun(),
            capitalise(pending.what)
        ));
        true
    }

    /// Go ahead with a waiting restart or shutdown once nothing runs, or give up after a while.
    pub(super) fn tick_power_wait(&mut self) {
        let Some(pending) = self.deck.power_wait else {
            return;
        };
        if pending.since.elapsed() >= POWER_WAIT_LIMIT {
            self.deck.power_wait = None;
            if pending.kind != PowerWait::Sleep {
                self.deck.shell.backup.copies.stay();
            }
            self.power_notice(format!(
                "{} cancelled: {} did not finish in {} minutes. Try again, or check Backups and accounts.",
                pending.kind.noun(),
                pending.what,
                POWER_WAIT_LIMIT.as_secs() / 60
            ));
            return;
        }
        if pending.kind == PowerWait::Sleep {
            if self.sleep_blocker().is_none() {
                self.deck.power_wait = None;
                self.request_suspend();
            } else if self.deck.sleeps_while_locked && pending.since.elapsed() >= LOCK_WAIT {
                // Nobody who chose Sleep should leave an open laptop behind either.
                self.deck.power_wait = None;
                self.lock_now();
                if self.deck.lock_requested {
                    self.start_final_sync();
                    self.deck.sleep_when_free = true;
                }
            }
            return;
        }
        if self.words_wait() {
            // The writer went back to writing: their words come first.
            self.deck.power_wait = None;
            self.deck.shell.backup.copies.stay();
            self.power_notice(format!(
                "{} cancelled: you went back to writing.",
                pending.kind.noun()
            ));
            return;
        }
        // A final sync that brought files from Drive leaves the book to be re-read first
        // (sync_tick does it); going ahead before then would refuse as 'unsaved'.
        if self.power_blocker().is_none() && !self.tree_stale {
            self.power_off(pending.kind);
            // Still waiting (a final sync started): keep the original start time.
            if let Some(waiting) = &mut self.deck.power_wait {
                waiting.since = pending.since;
            }
        }
    }

    pub(crate) fn request_console_lock(&mut self) {
        #[cfg(target_os = "linux")]
        if crate::session::wayland() {
            crate::console_lock::log_lock_event(&format!(
                "request_console_lock entered (live={}, available={}, busy={}, dirty={}, stale={}, conflicts={})",
                self.deck.live_session,
                self.deck.lock_available,
                self.deck.busy,
                self.project.dirty_count(),
                self.tree_stale,
                self.conflicts().len(),
            ));
        }
        if self.deck.live_session {
            self.deck
                .shell
                .notices
                .push("Live sessions have no personal screen lock.");
            return;
        }
        if !self.deck.lock_available {
            self.deck
                .shell
                .notices
                .push("Console locking is unavailable in this session.");
            return;
        }
        if self.lock_waits() {
            self.deck.lock_waiting = true;
            let notice = "Locking in a moment: a system request is finishing.";
            self.deck.shell.notices.push(notice);
            self.msg = notice.into();
            return;
        }
        self.lock_now();
    }

    fn lock_now(&mut self) {
        // One lock answers whatever else was waiting for one, or it would lock again right after.
        self.deck.lock_waiting = false;
        self.deck.lock_since = None;
        let saved = self.commit_saves();
        if !saved || !self.words_are_safe() || self.tree_stale || !self.conflicts().is_empty() {
            let notice = "Lock not started: unsaved buffers or source conflicts need attention.";
            self.deck.shell.notices.push(notice);
            if saved {
                // On screen too: the laptop stays unlocked, and awake if it was to sleep. A save that
                // failed has said why there already.
                self.msg = notice.into();
            }
            return;
        }
        self.save_deck();
        self.end_timeline_session(chrono::Local::now());
        // One that can't be kept doesn't hold up the lock.
        self.keep_open_notes();
        self.deck.lock_requested = true;
        #[cfg(target_os = "linux")]
        if crate::session::wayland() {
            crate::console_lock::log_lock_event(
                "request_console_lock accepted (lock_requested=true)",
            );
        }
    }

    /// The lock screen comes up now, and the laptop goes to sleep right after if `suspend`. `slept` is
    /// as for `sleep_while_locked`.
    pub(crate) fn about_to_lock(&mut self, suspend: bool, slept: u64) {
        self.deck.slept_at_lock = Some(slept);
        if suspend {
            self.deck.sleep_asked = Some((slept, std::time::Instant::now() + SLEEP_RETRY));
        }
        // Sleep can have been waiting for a backup when something else asked for the lock.
        let waiting = self.deck.power_wait.map(|pending| pending.kind);
        if self.deck.sleeps_while_locked && waiting == Some(PowerWait::Sleep) {
            self.deck.power_wait = None;
            self.deck.sleep_when_free = !suspend;
        }
    }

    /// Whether a closed lid is asking for sleep.
    fn lid_sleeps(&self) -> bool {
        self.deck.lid_closed && self.deck.lid_close == crate::lid::LidClose::LockAndSleep
    }

    /// Whether to ask for sleep now, while the lock screen is up. The main loop waits for the unlock
    /// then, so nothing else looks at the lid and the battery. `slept` goes up by `SLEPT` or more when
    /// the laptop has slept: asking only starts it, and it can still be refused.
    /// `handled` is whether this closing of the lid has had its sleep.
    pub(crate) fn sleep_while_locked(
        &mut self,
        lid_closed: bool,
        battery: crate::battery::Reading,
        now: std::time::Instant,
        slept: u64,
        handled: &mut bool,
    ) -> bool {
        if !self.deck.sleeps_while_locked || !self.deck.suspend_available {
            return false;
        }
        if self.deck.sleep_asked.is_some() && !self.sleep_failed(slept) {
            self.forget_sleep();
            *handled = true;
        }
        // After that, or what the battery asks for now would go with the sleep that is over.
        if self.power_event(false, battery, now) == Some(true) {
            self.deck.sleep_when_free = true;
        }
        self.deck.lid_closed = lid_closed;
        let lid = self.lid_sleeps();
        *handled &= lid;
        // One that hasn't slept since it was locked wasn't woken either: with its lid closed it can
        // stand at another screen, and whoever locked it left it awake.
        let woken = slept
            >= self
                .deck
                .slept_at_lock
                .get_or_insert(slept)
                .saturating_add(SLEPT);
        if !*handled || !woken {
            self.deck.awake_closed = None;
        } else if now.saturating_duration_since(*self.deck.awake_closed.get_or_insert(now))
            >= AWAKE_CLOSED
        {
            *handled = false;
        }
        let asked = self.deck.sleep_asked;
        // With the lid open, somebody can be there. After they unlock it, WrOS says it didn't sleep.
        let alone = lid_closed || (battery.discharging && battery.critical);
        let wanted = self.deck.sleep_when_free || (lid && !*handled) || (asked.is_some() && alone);
        if !wanted || asked.is_some_and(|(_, again)| now < again) || self.runs_while_locked() {
            return false;
        }
        self.deck.sleep_asked = Some((slept, now + SLEEP_RETRY));
        self.deck.sleep_when_free = false;
        true
    }

    /// Whether sleep was asked for behind this lock and hasn't come.
    fn sleep_failed(&self, slept: u64) -> bool {
        let asked = self.deck.sleep_asked;
        asked.is_some_and(|(before, _)| slept < before.saturating_add(SLEPT))
    }

    /// Nothing is asking for sleep behind the lock any more.
    fn forget_sleep(&mut self) {
        self.deck.sleep_when_free = false;
        self.deck.sleep_asked = None;
        self.deck.awake_closed = None;
    }

    /// `sleep_blocker` for when the main loop isn't there to take a finished request's answer.
    fn runs_while_locked(&mut self) -> bool {
        self.deck.take_reply();
        self.deck.shell.backup.tick();
        (self.deck.busy && self.deck.late_reply.is_none()) || self.deck.shell.backup.job.is_some()
    }

    /// The console lock handed the session back after the writer's password.
    pub(crate) fn on_unlocked(&mut self, slept: u64) {
        let failed = self.sleep_failed(slept);
        let still_waiting = self.deck.sleep_when_free;
        // Whoever unlocked it is here, and wants it awake.
        self.forget_sleep();
        let slept_here = self
            .deck
            .slept_at_lock
            .take()
            .is_some_and(|before| slept >= before.saturating_add(SLEPT));
        let why = self
            .deck
            .battery
            .unlocked()
            .filter(|_| slept_here && !still_waiting);
        self.deck.note = if failed {
            "The laptop didn't sleep. It stayed on, and locked."
        } else {
            why.unwrap_or("Writing session unlocked.")
        }
        .into();
        if self.deck.note != "Writing session unlocked." {
            self.msg = self.deck.note.clone();
        }
        self.deck.shell.notices.push(&self.deck.note);
        self.observe_deck(tutorial::Event::SessionUnlocked);
    }
}

#[cfg(test)]
impl App {
    pub(crate) fn expire_copy_wait(&mut self) {
        self.power_hold(PowerWait::Shutdown, "the final copy");
        self.deck.power_wait.as_mut().unwrap().since -= POWER_WAIT_LIMIT;
        self.tick_power_wait();
    }
}
