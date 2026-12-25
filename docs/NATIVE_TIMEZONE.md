# Native timezone selection

Settings → System → Date and time → Choose timezone loads the local systemd
timezone catalog. Type a city/region to filter it, use arrows to select, then
Enter. The confirmation defaults to Cancel. A failed/denied request retains the
choice for an explicit retry; it never reports success or changes cached status.
Leaving Settings returns to the same editor, caret, selection and undo history.

The bounded system worker calls systemd's maintained
[timedatectl interface](https://manpages.debian.org/trixie/systemd/timedatectl.1.en.html)
with fixed argv, no shell, null stdin and `--no-ask-password --no-pager`.
Identifiers and the entire catalog are validated before use. Setting a timezone
must be followed by a matching authoritative `Timezone` readback. Status also
reads timedated: `/etc/timezone` can remain stale when `/etc/localtime` changes.
Errors/mismatched readback keep writing available and require refresh/retry.

Timezone selection uses `org.freedesktop.timedate1.set-timezone` for active local
members of both `wros` and the `writingdeck` compatibility group, without a custom timezone helper or
password prompt. Manual clock setting and returning to network time are also
available through the separate `wros-clock` helper and its `org.wros.clock`
action. RTC controls and arbitrary commands are not exposed.
Selecting an installed timezone needs no network.

Above the timezone, a row reads `Network time: on · synchronized`, `on · not
yet synchronized`, `off` or `unknown`, from `timedatectl show --property=NTP
--property=NTPSynchronized`. WrOS runs `systemd-timesyncd`, so the clock
follows the network once online.

Timezone changes affect future local dates; historical writing records retain
their recorded dates/offsets. The existing tutorial's SystemOpened event proves
navigation only, not that a timezone was changed. Offline help includes an
optional cancel-first exercise.

Results from Debian builds are in the [archive](archive/DEBIAN_QUALIFICATION.md#time-zone).
