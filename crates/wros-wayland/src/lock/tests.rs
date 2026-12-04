#![allow(clippy::unwrap_used)]

use super::*;
use std::io::Write;

#[derive(Default)]
struct Input {
    clears: usize,
}

impl LockInput for Input {
    fn clear_entry(&mut self) {
        self.clears += 1;
    }
    fn keyboard_status(&mut self, _: &str, _: bool) {}
    fn key(&mut self, _: u32, _: &str, _: Modifiers) {}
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

    fn requests_for_first_frame(&mut self, serial: u32, width: u32, height: u32) -> [u32; 2] {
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
        self.requests_for_commit(buffers[0], width, height);
        buffers
    }

    fn requests_for_commit(&mut self, buffer: u32, width: u32, height: u32) {
        let scale = self.request();
        assert_eq!((scale.object, scale.opcode), (self.surface, 8));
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
fn configure_ack_precedes_the_exact_buffer_and_slots_wait_for_release() {
    let mut f = Fixture::new();
    assert_eq!(f.paint(), 0);
    f.event(f.role, 0, &[11, 640, 480]);
    f.event(f.role, 0, &[12, 642, 480]);
    f.dispatch();
    assert_eq!(f.paint(), 1);
    let buffers = f.requests_for_first_frame(12, 642, 480);
    f.client.redraw();
    assert_eq!(f.paint(), 1);
    f.requests_for_commit(buffers[1], 642, 480);
    f.client.redraw();
    assert_eq!(f.paint(), 0);
    f.event(buffers[0], 0, &[]);
    f.dispatch();
    assert_eq!(f.paint(), 1);
    f.requests_for_commit(buffers[0], 642, 480);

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
    f.event(f.registry, 1, &[4]);
    f.dispatch();
    assert!(!f.client.state.outputs.contains_key(&4));
    f.global(6, "wl_output", 3);
    f.dispatch();
    assert!(f.client.state.outputs.get(&6).unwrap().surface.is_some());
}

#[test]
fn pending_lock_cannot_unlock_and_success_requires_its_own_sync() {
    let mut f = Fixture::new();
    f.event(f.role, 0, &[11, 640, 480]);
    f.event(f.keyboard, 1, &[1, f.surface, 0]); // enter with no held keys
    f.dispatch();
    assert!(f.client.unlock_after_authentication().is_err());
    assert_eq!(f.paint(), 1);
    let _ = f.requests_for_first_frame(11, 640, 480);
    assert!(f.client.unlock_after_authentication().is_err());
    f.event(f.lock, 0, &[]);
    f.dispatch();
    assert_eq!(f.client.phase(), Phase::Locked);
    f.event(f.keyboard, 2, &[2, f.surface]); // leave
    f.dispatch();
    assert!(f.client.unlock_after_authentication().is_err());
    f.event(f.keyboard, 1, &[3, f.surface, 0]);
    f.dispatch();
    f.client.unlock_after_authentication().unwrap();
    assert_eq!(f.client.phase(), Phase::Unlocking);
    f.client.flush().unwrap();
    let unlock = f.request();
    assert_eq!((unlock.object, unlock.opcode), (f.lock, 2));
    for _ in 0..5 {
        let _ = f.request();
    } // Roles, surface and SHM retirement.
    let sync = f.request();
    assert_eq!((sync.object, sync.opcode), (1, 0));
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
    f.requests_for_first_frame(11, 640, 480);
    f.client.unlock_after_authentication().unwrap();
    f.client.flush().unwrap();
    drop(f.wire);
    assert!(f.client.dispatch().is_err());
    assert_eq!(f.client.phase(), Phase::Unlocking);
}
