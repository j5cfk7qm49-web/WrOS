#![allow(clippy::unwrap_used)]

use super::*;
use std::io::{Read, Seek, Write};

#[derive(Default)]
struct Input {
    clears: usize,
    keys: Vec<u32>,
    typed: String,
}

impl LockInput for Input {
    fn clear_entry(&mut self) {
        self.clears += 1;
    }
    fn keyboard_status(&mut self, _: &str, _: bool) {}
    fn key(&mut self, sym: u32, text: &str, _: Modifiers) {
        self.typed.push_str(text);
        self.keys.push(sym);
    }
}

#[derive(Debug)]
struct Request {
    object: u32,
    opcode: u16,
    bytes: Vec<u8>,
}

impl Request {
    fn arg(&self, index: usize) -> u32 {
        u32::from_ne_bytes(self.bytes[index * 4..index * 4 + 4].try_into().unwrap())
    }

    fn last(&self) -> u32 {
        self.arg(self.bytes.len() / 4 - 1)
    }
}

struct Fixture {
    wire: UnixStream,
    client: LockPresenter<Input>,
    registry: u32,
    lock: u32,
    role: u32,
    surface: u32,
    keyboard: u32,
}

impl Fixture {
    fn new() -> Self {
        let (client, wire) = UnixStream::pair().unwrap();
        wire.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        let mut fixture = Self {
            wire,
            client: LockPresenter::connect(client, Input::default()).unwrap(),
            registry: 0,
            lock: 0,
            role: 0,
            surface: 0,
            keyboard: 0,
        };
        fixture.client.flush().unwrap();
        fixture.registry = fixture.request().arg(0);
        fixture.global(1, "wl_compositor", 5);
        fixture.global(2, "wl_shm", 1);
        fixture.global(3, "ext_session_lock_manager_v1", 1);
        fixture.global(4, "wl_output", 3);
        fixture.global(5, "wl_seat", 7);
        fixture.dispatch();
        let compositor = fixture.request().last();
        let _shm = fixture.request();
        let manager = fixture.request().last();
        let request = fixture.request();
        assert_eq!((request.object, request.opcode), (manager, 1));
        fixture.lock = request.arg(0);
        let _destroy_manager = fixture.request();
        let output = fixture.request().last();
        let request = fixture.request();
        assert_eq!((request.object, request.opcode), (compositor, 0));
        fixture.surface = request.arg(0);
        let request = fixture.request();
        assert_eq!((request.object, request.opcode), (fixture.lock, 1));
        fixture.role = request.arg(0);
        assert_eq!(request.arg(1), fixture.surface);
        assert_eq!(request.arg(2), output);
        let seat = fixture.request().last();
        fixture.event(seat, 0, &[2]); // Keyboard capability
        fixture.dispatch();
        fixture.keyboard = fixture.request().arg(0);
        fixture
    }

    fn global(&mut self, name: u32, interface: &str, version: u32) {
        let mut data = name.to_ne_bytes().to_vec();
        let len = interface.len() + 1;
        data.extend_from_slice(&(len as u32).to_ne_bytes());
        data.extend_from_slice(interface.as_bytes());
        data.push(0);
        data.resize(data.len().next_multiple_of(4), 0);
        data.extend_from_slice(&version.to_ne_bytes());
        self.message(self.registry, 0, &data);
    }

    fn add_output(&mut self, name: u32) -> (u32, u32) {
        self.global(name, "wl_output", 3);
        self.dispatch();
        let _output = self.request();
        let surface = self.request().arg(0);
        let role = self.request().arg(0);
        (surface, role)
    }

    fn message(&mut self, object: u32, opcode: u16, bytes: &[u8]) {
        let mut packet = object.to_ne_bytes().to_vec();
        packet.extend_from_slice(
            &(((bytes.len() as u32 + 8) << 16) | u32::from(opcode)).to_ne_bytes(),
        );
        packet.extend_from_slice(bytes);
        self.wire.write_all(&packet).unwrap();
    }

    fn event(&mut self, object: u32, opcode: u16, args: &[u32]) {
        let bytes: Vec<_> = args.iter().flat_map(|arg| arg.to_ne_bytes()).collect();
        self.message(object, opcode, &bytes);
    }

    fn dispatch(&mut self) {
        self.client.dispatch().unwrap();
        self.client.flush().unwrap();
    }

    fn request(&mut self) -> Request {
        let mut header = [0; 8];
        self.wire.read_exact(&mut header).unwrap();
        let object = u32::from_ne_bytes(header[..4].try_into().unwrap());
        let word = u32::from_ne_bytes(header[4..].try_into().unwrap());
        let opcode = word as u16;
        let mut bytes = vec![0; (word >> 16) as usize - 8];
        self.wire.read_exact(&mut bytes).unwrap();
        Request {
            object,
            opcode,
            bytes,
        }
    }

    fn paint(&mut self) -> usize {
        let painted = self.client.paint(|_, _| {}).unwrap();
        self.client.flush().unwrap();
        painted
    }

    fn requests_for_first_frame(
        &mut self,
        serial: u32,
        width: u32,
        height: u32,
        scale: u32,
    ) -> [u32; 2] {
        let pool = self.request().arg(0);
        let buffers = std::array::from_fn(|_| {
            let buffer = self.request();
            assert_eq!((buffer.object, buffer.opcode), (pool, 0));
            assert_eq!(
                (buffer.arg(2), buffer.arg(3), buffer.arg(4)),
                (width, height, width * 4)
            );
            buffer.arg(0)
        });
        let ack = self.request();
        assert_eq!((ack.object, ack.opcode, ack.arg(0)), (self.role, 1, serial));
        self.requests_for_commit(buffers[0], width, height, scale);
        buffers
    }

    fn requests_for_commit(&mut self, buffer: u32, width: u32, height: u32, expected_scale: u32) {
        let scale = self.request();
        assert_eq!(
            (scale.object, scale.opcode, scale.arg(0)),
            (self.surface, 8, expected_scale)
        );
        let attach = self.request();
        assert_eq!(
            (attach.object, attach.opcode, attach.arg(0)),
            (self.surface, 1, buffer)
        );
        let damage = self.request();
        assert_eq!(
            (damage.object, damage.opcode, damage.arg(2), damage.arg(3)),
            (self.surface, 9, width, height)
        );
        let commit = self.request();
        assert_eq!((commit.object, commit.opcode), (self.surface, 6));
    }
}

#[test]
fn consecutive_lockers_read_the_keymap_without_moving_the_shared_offset() {
    let keymap = b"xkb_keymap { xkb_keycodes { include \"evdev+aliases(qwerty)\" }; \
        xkb_types { include \"complete\" }; xkb_compatibility { include \"complete\" }; \
        xkb_symbols { include \"pc+us\" }; };\0";
    // Use the same anonymous descriptor type as the compositor's keymap.
    let fd = unsafe { libc::memfd_create(c"lock-keymap-test".as_ptr(), libc::MFD_CLOEXEC) };
    assert!(fd >= 0);
    use std::os::fd::FromRawFd;
    let mut file = unsafe { File::from_raw_fd(fd) };
    file.write_all(keymap).unwrap();
    let mut shared = file.try_clone().unwrap();
    for _ in 0..2 {
        let mut f = Fixture::new();
        f.client.state.load_keymap(&shared, keymap.len());
        assert!(f.client.state.xkb.layout_status().is_some());
    }
    assert_eq!(file.stream_position().unwrap(), keymap.len() as u64);
    assert_eq!(shared.read(&mut [0]).unwrap(), 0);
}

#[test]
fn configure_ack_precedes_the_exact_buffer_and_slots_wait_for_release() {
    let mut f = Fixture::new();
    assert_eq!(f.paint(), 0);
    f.event(f.role, 0, &[11, 640, 480]);
    f.event(f.role, 0, &[12, 642, 480]);
    f.dispatch();
    assert_eq!(f.paint(), 1);
    let buffers = f.requests_for_first_frame(12, 642, 480, 1);
    f.client.redraw();
    assert_eq!(f.paint(), 1);
    f.requests_for_commit(buffers[1], 642, 480, 1);
    f.client.redraw();
    assert_eq!(f.paint(), 0);
    f.event(buffers[0], 0, &[]);
    f.dispatch();
    assert_eq!(f.paint(), 1);
    f.requests_for_commit(buffers[0], 642, 480, 1);

    f.event(f.role, 0, &[13, 640, 400]);
    f.dispatch();
    assert_eq!(f.paint(), 1);
    let _pool = f.request();
    for _ in 0..5 {
        let _ = f.request();
    } // New buffers and old pool retirement.
    let ack = f.request();
    assert_eq!((ack.object, ack.opcode, ack.arg(0)), (f.role, 1, 13));
    let _scale = f.request();
    let attach = f.request();
    assert!(!buffers.contains(&attach.arg(0)));
    let damage = f.request();
    assert_eq!((damage.arg(2), damage.arg(3)), (640, 400));
    let _commit = f.request();
    f.event(f.lock, 0, &[]);
    f.dispatch();
    assert_eq!(f.client.phase(), Phase::Locked);
    f.event(f.registry, 1, &[4]);
    f.dispatch();
    assert!(!f.client.state.outputs.contains_key(&4));
    let destroy = f.request();
    assert_eq!((destroy.object, destroy.opcode), (f.role, 0));
    let destroy = f.request();
    assert_eq!((destroy.object, destroy.opcode), (f.surface, 0));
    f.event(1, 1, &[f.role]); // wl_display.delete_id, with no queued client event
    f.event(1, 1, &[f.surface]);
    f.dispatch();
    assert_eq!(f.client.phase(), Phase::Locked);
    f.global(6, "wl_output", 3);
    f.dispatch();
    assert!(f.client.state.outputs.get(&6).unwrap().surface.is_some());
}

#[test]
fn editing_repeats_on_the_seat_schedule_but_enter_and_invalidated_input_do_not() {
    let mut f = Fixture::new();
    f.client.set_accepting_input(true);
    f.event(f.role, 0, &[11, 640, 480]);
    f.event(f.keyboard, 1, &[1, f.surface, 0]);
    f.event(f.lock, 0, &[]);
    f.event(f.keyboard, 5, &[20, 400]); // repeat at 20 Hz after 400 ms
    f.dispatch();
    assert!(f.client.state.xkb.load_named_layout("us", ""));
    f.event(f.keyboard, 4, &[2, 0, 0, 0, 0]);
    f.dispatch();
    assert_eq!(f.paint(), 1);
    f.requests_for_first_frame(11, 640, 480, 1);

    let start = Instant::now();
    f.event(f.keyboard, 3, &[3, 0, 14, 1]); // Backspace press
    f.dispatch();
    let next = f.client.state.held_edit.as_ref().unwrap().next;
    assert!(next >= start + Duration::from_millis(400));
    f.client.state.repeat_edit(next - Duration::from_millis(1));
    assert_eq!(f.client.input().keys, [keysyms::KEY_BackSpace]);
    f.client.state.repeat_edit(next);
    assert_eq!(f.client.input().keys, [keysyms::KEY_BackSpace; 2]);
    assert_eq!(
        f.client.state.held_edit.as_ref().unwrap().next,
        next + Duration::from_millis(50)
    );
    f.event(f.keyboard, 3, &[4, 0, 14, 0]); // release
    f.dispatch();
    assert!(f.client.repeat_timeout().is_none());

    f.event(f.keyboard, 3, &[5, 0, 28, 1]); // Enter
    f.dispatch();
    assert_eq!(f.client.input().keys.last(), Some(&keysyms::KEY_Return));
    assert!(f.client.repeat_timeout().is_none());

    f.event(f.keyboard, 3, &[6, 0, 14, 1]);
    f.dispatch();
    assert!(f.client.repeat_timeout().is_some());
    f.client.set_accepting_input(false);
    assert!(f.client.repeat_timeout().is_none());
    f.client.set_accepting_input(true);
    f.event(f.keyboard, 3, &[7, 0, 14, 1]);
    f.event(f.keyboard, 2, &[8, f.surface]); // focus lost
    f.dispatch();
    assert!(f.client.repeat_timeout().is_none());
}

#[test]
fn only_a_new_size_empties_the_entry_and_waits_for_a_new_frame() {
    let mut f = Fixture::new();
    f.client.set_accepting_input(true);
    f.event(f.role, 0, &[11, 640, 480]);
    f.event(f.keyboard, 1, &[1, f.surface, 0]);
    f.event(f.lock, 0, &[]);
    f.dispatch();
    assert!(f.client.state.xkb.load_named_layout("us", ""));
    f.event(f.keyboard, 4, &[2, 0, 0, 0, 0]);
    f.dispatch();
    assert_eq!(f.paint(), 1);
    let buffers = f.requests_for_first_frame(11, 640, 480, 1);
    let clears = f.client.input().clears;

    // Sway says the size again, twice, when the screen comes back on after a sleep (#315).
    f.event(f.keyboard, 3, &[3, 0, 30, 1]); // a
    f.event(f.role, 0, &[12, 640, 480]);
    f.event(f.keyboard, 3, &[4, 0, 48, 1]); // b
    f.event(f.role, 0, &[13, 640, 480]);
    f.dispatch();
    assert!(f.client.can_unlock());
    assert_eq!(f.client.input().keys, [keysyms::KEY_a, keysyms::KEY_b]);
    assert_eq!(f.client.input().clears, clears);
    // The newest one is still answered with a frame.
    assert_eq!(f.paint(), 1);
    let ack = f.request();
    assert_eq!((ack.object, ack.opcode, ack.arg(0)), (f.role, 1, 13));
    f.requests_for_commit(buffers[1], 640, 480, 1);

    f.event(f.role, 0, &[14, 800, 600]);
    f.event(f.role, 0, &[15, 640, 480]); // back again, before the new size was drawn
    f.event(f.keyboard, 3, &[5, 0, 46, 1]); // c
    f.dispatch();
    assert!(!f.client.can_unlock());
    assert_eq!(f.client.input().keys, [keysyms::KEY_a, keysyms::KEY_b]);
    assert_eq!(f.client.input().clears, clears + 2);
}

#[test]
fn resume_sync_accepts_only_later_keys_in_the_same_dispatch() {
    let mut f = Fixture::new();
    f.event(f.role, 0, &[11, 640, 480]);
    f.event(f.keyboard, 1, &[1, f.surface, 0]);
    f.event(f.lock, 0, &[]);
    f.dispatch();
    assert!(f.client.state.xkb.load_named_layout("us", ""));
    f.event(f.keyboard, 4, &[2, 0, 0, 0, 0]);
    f.dispatch();
    assert_eq!(f.paint(), 1);
    f.requests_for_first_frame(11, 640, 480, 1);

    for preparing in [true, false] {
        let serial = f.client.completed_sync() + 1;
        f.client.set_accepting_input(!preparing);
        f.client.block_input_until_sync(serial);
        f.client.sync(serial);
        f.client.flush().unwrap();
        let callback = f.request().arg(0);
        f.event(f.keyboard, 3, &[3, 0, 30, 1]); // a, before the barrier
        f.event(callback, 0, &[4]);
        f.event(f.keyboard, 3, &[5, 0, 48, 1]); // b, after the barrier
        f.dispatch();
        assert_eq!(f.client.completed_sync(), serial);
        assert_eq!(
            f.client.input().keys.as_slice(),
            if preparing {
                &[]
            } else {
                &[keysyms::KEY_b][..]
            }
        );
    }
}

#[test]
fn an_oversized_hotplug_keeps_the_focused_form_and_can_later_fit_at_scale_one() {
    let mut f = Fixture::new();
    f.event(f.role, 0, &[11, 640, 480]);
    f.event(f.keyboard, 1, &[1, f.surface, 0]);
    f.event(f.lock, 0, &[]);
    f.dispatch();
    assert_eq!(f.paint(), 1);
    let buffers = f.requests_for_first_frame(11, 640, 480, 1);

    f.global(6, "wl_output", 3);
    f.dispatch();
    let output = f.request().last();
    let surface = f.request().arg(0);
    let role = f.request().arg(0);
    f.event(role, 0, &[12, 5120, 2880]);
    f.dispatch();
    f.client.redraw();
    assert_eq!(f.paint(), 1);
    f.requests_for_commit(buffers[1], 640, 480, 1);
    assert!(f.client.state.focused_form());
    assert!(
        !f.client.state.outputs[&6]
            .surface
            .as_ref()
            .unwrap()
            .committed
    );

    f.event(output, 3, &[2]); // scale
    f.event(output, 2, &[]); // done
    f.event(role, 0, &[13, 4200, 200]);
    f.dispatch();
    assert_eq!(f.paint(), 1);
    f.role = role;
    f.surface = surface;
    f.requests_for_first_frame(13, 4200, 200, 1);
    assert!(f.client.state.focused_form());
}

#[test]
fn resizing_an_unfocused_form_past_the_limit_frees_its_pool_for_a_waiting_output() {
    let mut f = Fixture::new();
    let (_, second) = f.add_output(6);
    let (_, third) = f.add_output(7);
    f.event(f.role, 0, &[11, 4096, 2160]);
    f.event(second, 0, &[12, 4096, 2160]);
    f.event(f.keyboard, 1, &[1, f.surface, 0]);
    f.event(f.lock, 0, &[]);
    f.dispatch();
    assert_eq!(f.paint(), 2);
    f.event(third, 0, &[13, 4096, 2160]);
    f.dispatch();
    assert_eq!(f.paint(), 0);
    f.event(second, 0, &[14, 5120, 2880]);
    f.dispatch();
    assert_eq!(f.paint(), 1);
    let outputs = &f.client.state.outputs;
    assert!(f.client.state.focused_form());
    assert!(outputs[&6].surface.as_ref().unwrap().pool.is_none());
    assert!(outputs[&7].surface.as_ref().unwrap().committed);
}

#[test]
fn an_oversized_focused_form_waits_boundedly_for_an_alternate_buffer_release() {
    for (resized, release) in [(true, true), (true, false), (false, false)] {
        let mut f = Fixture::new();
        f.event(f.role, 0, &[11, 640, 480]);
        f.event(f.keyboard, 1, &[1, f.surface, 0]);
        f.event(f.lock, 0, &[]);
        f.dispatch();
        assert_eq!(f.paint(), 1);
        f.requests_for_first_frame(11, 640, 480, 1);

        let focused_role = f.role;
        (f.surface, f.role) = f.add_output(6);
        f.event(f.role, 0, &[12, 640, 480]);
        f.dispatch();
        assert_eq!(f.paint(), 1);
        let buffers = f.requests_for_first_frame(12, 640, 480, 1);
        f.event(f.role, 0, &[13, 640, 480]);
        f.dispatch();
        assert_eq!(f.paint(), 1);
        f.request(); // configure acknowledgement
        f.requests_for_commit(buffers[1], 640, 480, 1);

        f.event(focused_role, 0, &[14, 5120, 2880]);
        if resized {
            f.event(f.role, 0, &[15, 800, 600]);
        }
        f.event(f.role, 0, &[16, 640, 480]);
        f.dispatch();
        assert_eq!(f.paint(), 0);
        assert!(!f.client.can_unlock());
        if !resized {
            // The other form is still on its screen, so it can have the keyboard at once.
            assert!(f.client.release_deadline.is_none());
            assert_eq!(f.client.state.focus, None);
            continue;
        }
        assert!(f.client.release_deadline.is_some());
        if release {
            f.event(buffers[0], 0, &[]);
            f.dispatch();
            assert_eq!(f.paint(), 1);
            assert!(
                f.client.state.outputs[&6]
                    .surface
                    .as_ref()
                    .unwrap()
                    .committed
            );
            assert!(f.client.release_deadline.is_none());
        } else {
            f.client.release_deadline = Some(Instant::now());
            assert!(f.client.paint(|_, _| {}).is_err());
        }
    }
}

#[test]
fn a_scale_two_output_commits_a_buffer_at_twice_its_logical_size() {
    let mut f = Fixture::new();
    let output = f.client.state.outputs[&4].proxy.id().protocol_id();
    f.event(output, 3, &[2]); // scale
    f.event(output, 2, &[]); // done
    f.event(f.role, 0, &[11, 640, 480]);
    f.dispatch();
    assert_eq!(f.paint(), 1);
    f.requests_for_first_frame(11, 1280, 960, 2);
}

#[test]
fn an_oversized_focused_form_yields_to_a_committed_form_and_recovers_after_resize() {
    let mut f = Fixture::new();
    f.client.set_accepting_input(true);
    f.event(f.role, 0, &[11, 640, 480]);
    f.event(f.keyboard, 1, &[1, f.surface, 0]);
    f.event(f.lock, 0, &[]);
    f.dispatch();
    assert!(f.client.state.xkb.load_named_layout("us", ""));
    f.event(f.keyboard, 4, &[2, 0, 0, 0, 0]);
    f.dispatch();
    assert_eq!(f.paint(), 1);
    f.requests_for_first_frame(11, 640, 480, 1);

    let (focused_role, focused_surface) = (f.role, f.surface);
    f.global(6, "wl_output", 3);
    f.dispatch();
    let _output = f.request();
    f.surface = f.request().arg(0);
    f.role = f.request().arg(0);
    f.event(f.role, 0, &[12, 640, 480]);
    f.dispatch();
    assert_eq!(f.paint(), 1);
    f.requests_for_first_frame(12, 640, 480, 1);
    assert!(f.client.can_unlock());

    f.event(focused_role, 0, &[13, 5120, 2880]);
    f.dispatch();
    assert_eq!(f.paint(), 0);
    assert_eq!(f.client.phase(), Phase::Locked);
    assert!(!f.client.can_unlock());
    for _ in 0..3 {
        let _ = f.request();
    } // Old SHM buffers and pool.
    for object in [focused_role, focused_surface] {
        let destroy = f.request();
        assert_eq!((destroy.object, destroy.opcode), (object, 0));
    }
    let replacement_surface = f.request().arg(0);
    let replacement = f.request();
    assert_eq!((replacement.object, replacement.opcode), (f.lock, 1));
    assert_eq!(replacement.arg(1), replacement_surface);
    assert_eq!(
        replacement.arg(2),
        f.client.state.outputs[&4].proxy.id().protocol_id()
    );
    let replacement_role = replacement.arg(0);

    f.event(f.keyboard, 3, &[3, 0, 30, 1]); // no new focus yet
    f.event(f.keyboard, 2, &[4, focused_surface]);
    f.event(f.keyboard, 1, &[5, f.surface, 0]);
    f.event(f.keyboard, 4, &[5, 0, 0, 0, 0]);
    f.event(replacement_role, 0, &[14, 5120, 2880]);
    f.dispatch();
    assert!(f.client.input().keys.is_empty());
    assert!(f.client.can_unlock());
    assert_eq!(f.paint(), 0);
    f.event(f.keyboard, 3, &[6, 0, 30, 1]);
    f.dispatch();
    assert_eq!(f.client.input().keys, [keysyms::KEY_a]);

    f.event(replacement_role, 0, &[15, 800, 600]);
    f.dispatch();
    assert_eq!(f.paint(), 1);
    f.surface = replacement_surface;
    f.role = replacement_role;
    f.requests_for_first_frame(15, 800, 600, 1);
    assert_eq!(f.client.state.focus, Some(6));
}

#[test]
fn an_oversized_focused_form_without_a_committed_alternative_still_fails_paint() {
    let mut f = Fixture::new();
    f.event(f.role, 0, &[11, 640, 480]);
    f.event(f.keyboard, 1, &[1, f.surface, 0]);
    f.event(f.lock, 0, &[]);
    f.dispatch();
    assert_eq!(f.paint(), 1);
    f.requests_for_first_frame(11, 640, 480, 1);
    f.event(f.role, 0, &[12, 5120, 2880]);
    f.dispatch();
    assert_eq!(
        f.client.paint(|_, _| {}).unwrap_err().to_string(),
        "no lock output fits the rendering budget"
    );
    assert_eq!(f.client.phase(), Phase::Locked);
    assert_eq!(f.client.state.focus, Some(4));
    assert!(!f.client.state.focused_form());
}

#[test]
fn pending_lock_cannot_unlock_and_success_requires_its_own_sync() {
    let mut f = Fixture::new();
    f.client.set_accepting_input(true);
    f.event(f.role, 0, &[11, 640, 480]);
    f.event(f.keyboard, 1, &[1, f.surface, 0]); // enter with no held keys
    f.dispatch();
    assert!(f.client.unlock_after_authentication().is_err());
    assert_eq!(f.paint(), 1);
    let _ = f.requests_for_first_frame(11, 640, 480, 1);
    assert!(f.client.unlock_after_authentication().is_err());
    f.event(f.lock, 0, &[]);
    f.dispatch();
    assert_eq!(f.client.phase(), Phase::Locked);
    f.event(f.keyboard, 2, &[2, f.surface]); // leave
    f.dispatch();
    assert!(f.client.unlock_after_authentication().is_err());
    f.event(f.keyboard, 1, &[3, f.surface, 0]);
    f.dispatch();
    f.client.set_accepting_input(false);
    assert!(f.client.unlock_after_authentication().is_err());
    assert_eq!(f.client.phase(), Phase::Locked);
    f.client.set_accepting_input(true);
    f.client.sync(10);
    f.client.unlock_after_authentication().unwrap();
    assert_eq!(f.client.phase(), Phase::Unlocking);
    f.client.flush().unwrap();
    let heartbeat = f.request();
    assert_eq!((heartbeat.object, heartbeat.opcode), (1, 0));
    let unlock = f.request();
    assert_eq!((unlock.object, unlock.opcode), (f.lock, 2));
    for _ in 0..5 {
        let _ = f.request();
    } // Roles, surface and SHM retirement.
    let sync = f.request();
    assert_eq!((sync.object, sync.opcode), (1, 0));
    f.event(heartbeat.arg(0), 0, &[1]);
    f.dispatch();
    assert_eq!(f.client.completed_sync(), 10);
    assert_eq!(f.client.phase(), Phase::Unlocking);
    // Surface and lock deletions can arrive in a read before the unlock callback.
    f.event(1, 1, &[f.lock]); // wl_display.delete_id
    f.event(1, 1, &[f.surface]);
    f.dispatch();
    assert_eq!(f.client.phase(), Phase::Unlocking);
    f.event(sync.arg(0), 0, &[1]);
    f.dispatch();
    assert_eq!(f.client.phase(), Phase::Unlocked);
}

#[test]
fn denial_before_locked_and_finished_after_locked_both_fail() {
    for locked in [false, true] {
        let mut f = Fixture::new();
        if locked {
            f.event(f.lock, 0, &[]);
        }
        f.event(f.lock, 1, &[]);
        f.dispatch();
        assert_eq!(f.client.phase(), Phase::Failed);
        assert!(f.client.unlock_after_authentication().is_err());
        if !locked {
            let destroy = f.request();
            assert_eq!((destroy.object, destroy.opcode), (f.lock, 0));
        }
    }
}

#[test]
fn disconnect_after_unlock_request_cannot_report_round_trip_success() {
    let mut f = Fixture::new();
    f.event(f.role, 0, &[11, 640, 480]);
    f.event(f.keyboard, 1, &[1, f.surface, 0]);
    f.event(f.lock, 0, &[]);
    f.dispatch();
    assert_eq!(f.paint(), 1);
    f.requests_for_first_frame(11, 640, 480, 1);
    f.client.set_accepting_input(true);
    f.client.unlock_after_authentication().unwrap();
    f.client.flush().unwrap();
    drop(f.wire);
    assert!(f.client.dispatch().is_err());
    assert_eq!(f.client.phase(), Phase::Unlocking);
}

#[test]
fn a_new_password_prompt_forgets_accents_and_repeats_from_the_check() {
    let mut f = Fixture::new();
    f.client.set_accepting_input(true);
    f.event(f.role, 0, &[11, 640, 480]);
    f.event(f.keyboard, 1, &[1, f.surface, 0]);
    f.event(f.lock, 0, &[]);
    f.event(f.keyboard, 5, &[20, 400]);
    f.dispatch();
    let xkb = &mut f.client.state.xkb;
    assert!(xkb.load_named_layout("us", "intl"));
    assert!(xkb.load_compose_buffer(b"<dead_acute> <e> : \"\xc3\xa9\" eacute\n".to_vec()));
    f.event(f.keyboard, 4, &[2, 0, 0, 0, 0]);
    f.dispatch();
    assert_eq!(f.paint(), 1);
    f.requests_for_first_frame(11, 640, 480, 1);

    for key in [40, 14] {
        f.event(f.keyboard, 3, &[3, 0, key, 1]);
        f.dispatch();
        f.client.input().typed.clear();
        f.client.block_input_until_sync(key.into());
        assert!(f.client.repeat_timeout().is_none());
        f.client.sync(key.into());
        f.client.flush().unwrap();
        let callback = f.request().arg(0);
        f.event(f.keyboard, 3, &[4, 0, 30, 1]);
        f.event(callback, 0, &[5]);
        f.event(f.keyboard, 3, &[6, 0, 18, 1]);
        f.dispatch();
        assert_eq!(f.client.input().typed, "e");
    }
}
