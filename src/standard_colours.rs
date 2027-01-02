//! `grimoire --wros-reset-gamma`: every display back to its standard colours.
//! The session runs it before sign-in and when Night light ends, so no colour
//! table stays behind. Only wl_output and gamma-control are bound; no seat or
//! surface is opened.
use anyhow::{Context, Result, bail};
use std::{
    fs::File,
    io::{Seek, Write},
    os::fd::{AsFd, AsRawFd, FromRawFd},
    time::{Duration, Instant},
};
use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle, delegate_noop,
    protocol::{wl_callback, wl_output, wl_registry},
};
use wayland_protocols_wlr::gamma_control::v1::client::{
    zwlr_gamma_control_manager_v1 as manager, zwlr_gamma_control_v1 as gamma,
};

struct Output {
    global: u32,
    object: wl_output::WlOutput,
    control: Option<gamma::ZwlrGammaControlV1>,
    points: Option<u32>,
}

#[derive(Default)]
struct State {
    manager: Option<(u32, manager::ZwlrGammaControlManagerV1)>,
    outputs: Vec<Output>,
    settled: bool,
    failed: Option<&'static str>,
    done: u64,
}

struct Protocol {
    connection: Connection,
    queue: EventQueue<State>,
    state: State,
    serial: u64,
}

/// Sends the standard colour curve to every output and returns how many it reached.
pub(crate) fn reset() -> Result<usize> {
    if unsafe { libc::geteuid() } == 0 {
        bail!("screen colours must run as the writer");
    }
    Protocol::new(Connection::connect_to_env()?)?.identity()
}

impl Protocol {
    fn new(connection: Connection) -> Result<Self> {
        let queue = connection.new_event_queue();
        connection.display().get_registry(&queue.handle(), ());
        let mut this = Self {
            connection,
            queue,
            state: State::default(),
            serial: 0,
        };
        this.sync()?;
        if this.state.manager.is_none() || this.state.outputs.is_empty() {
            bail!("this display does not offer colour control");
        }
        this.acquire()?;
        this.clear();
        this.sync()?;
        this.state.settled = true;
        Ok(this)
    }

    fn sync(&mut self) -> Result<()> {
        self.serial += 1;
        let serial = self.serial;
        self.connection.display().sync(&self.queue.handle(), serial);
        let deadline = Instant::now() + Duration::from_secs(2);
        while self.state.done < serial {
            if Instant::now() >= deadline {
                bail!("the display did not answer the colour request");
            }
            self.wait(deadline)?;
        }
        self.check()
    }

    fn check(&self) -> Result<()> {
        if let Some(reason) = self.state.failed {
            bail!(reason);
        }
        Ok(())
    }

    fn acquire(&mut self) -> Result<()> {
        self.check()?;
        let manager = &self
            .state
            .manager
            .as_ref()
            .context("the display has no colour control manager")?
            .1;
        let handle = self.queue.handle();
        for output in &mut self.state.outputs {
            if output.control.is_none() {
                output.points = None;
                output.control =
                    Some(manager.get_gamma_control(&output.object, &handle, output.global));
            }
        }
        self.sync()?;
        if self
            .state
            .outputs
            .iter()
            .any(|output| output.points.is_none())
        {
            bail!("the display did not provide colour curve sizes");
        }
        Ok(())
    }

    fn clear(&mut self) {
        for output in &mut self.state.outputs {
            if let Some(control) = output.control.take() {
                control.destroy();
            }
            output.points = None;
        }
    }

    fn identity(&mut self) -> Result<usize> {
        self.write_identity()?;
        let outputs = self.state.outputs.len();
        // Sway schedules the KMS commit for an output frame. Keep the
        // control alive briefly so disconnect cannot cancel the queued LUT.
        let deadline = Instant::now() + Duration::from_millis(150);
        while Instant::now() < deadline {
            self.wait(deadline)?;
        }
        self.clear();
        self.sync()?;
        Ok(outputs)
    }

    /// Handles what the compositor sends until it has sent something, or `deadline`.
    fn wait(&mut self, deadline: Instant) -> Result<()> {
        self.queue.dispatch_pending(&mut self.state)?;
        self.check()?;
        self.connection.flush()?;
        let Some(read) = self.connection.prepare_read() else {
            return Ok(());
        };
        let mut fd = libc::pollfd {
            fd: self.connection.as_fd().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let left = deadline.saturating_duration_since(Instant::now());
        let timeout = left.as_millis().saturating_add(1).min(i32::MAX as u128) as i32;
        let rc = unsafe { libc::poll(&mut fd, 1, timeout) };
        if rc < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::Interrupted {
                return Ok(());
            }
            return Err(error.into());
        }
        if fd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
            bail!("the display connection ended");
        }
        if fd.revents & libc::POLLIN != 0 {
            read.read()?;
        } else {
            drop(read);
        }
        self.queue.dispatch_pending(&mut self.state)?;
        self.check()
    }
}

/// A straight line from dark to light for each of the three colours.
fn identity_curve(points: u32) -> Vec<u16> {
    let last = points - 1;
    let line = (0..points).map(|i| ((i * 65535 + last / 2) / last) as u16);
    line.clone().chain(line.clone()).chain(line).collect()
}

impl Protocol {
    fn write_identity(&mut self) -> Result<()> {
        self.acquire()?;
        for output in &self.state.outputs {
            let values = identity_curve(
                output
                    .points
                    .context("the display did not provide a colour curve size")?,
            );
            let fd = unsafe {
                libc::memfd_create(
                    c"wros-gamma".as_ptr(),
                    libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
                )
            };
            if fd < 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            let mut file = unsafe { File::from_raw_fd(fd) };
            let bytes: Vec<_> = values.into_iter().flat_map(u16::to_ne_bytes).collect();
            file.write_all(&bytes)?;
            file.rewind()?;
            let seals =
                libc::F_SEAL_WRITE | libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_SEAL;
            if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_ADD_SEALS, seals) } < 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            output
                .control
                .as_ref()
                .context("the display colour control was lost")?
                .set_gamma(file.as_fd());
        }
        // Protocol acceptance only: gamma-control provides no ramp readback
        // or presentation acknowledgement. Never describe this as either.
        self.sync()
    }
}

impl Drop for Protocol {
    fn drop(&mut self) {
        self.clear();
        let _ = self.connection.flush();
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        handle: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name, interface, ..
            } if interface == "wl_output" => {
                if state.settled || state.outputs.len() >= 32 {
                    state.failed = Some("the displays changed meanwhile");
                    return;
                }
                state.outputs.push(Output {
                    global: name,
                    object: registry.bind(name, 1, handle, ()),
                    control: None,
                    points: None,
                });
            }
            wl_registry::Event::Global {
                name, interface, ..
            } if interface == "zwlr_gamma_control_manager_v1" => {
                if state.manager.is_some() {
                    state.failed = Some("the display offered conflicting colour controls");
                } else {
                    state.manager = Some((name, registry.bind(name, 1, handle, ())));
                }
            }
            wl_registry::Event::GlobalRemove { name }
                if state.outputs.iter().any(|o| o.global == name)
                    || state.manager.as_ref().is_some_and(|m| m.0 == name) =>
            {
                state.failed = Some("a display was disconnected");
            }
            _ => {}
        }
    }
}

impl Dispatch<gamma::ZwlrGammaControlV1, u32> for State {
    fn event(
        state: &mut Self,
        control: &gamma::ZwlrGammaControlV1,
        event: gamma::Event,
        name: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            gamma::Event::GammaSize { size } if (2..=4096).contains(&size) => {
                if let Some(output) = state.outputs.iter_mut().find(|o| o.global == *name) {
                    output.points = Some(size);
                }
            }
            gamma::Event::Failed => {
                control.destroy();
                if let Some(output) = state.outputs.iter_mut().find(|o| o.global == *name) {
                    output.control = None;
                }
                state.failed =
                    Some("this display cannot take colours, or another colour tool owns it");
            }
            _ => {
                state.failed = Some("the display offered an unsupported colour curve size");
            }
        }
    }
}
impl Dispatch<wl_callback::WlCallback, u64> for State {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        serial: &u64,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.done = *serial;
    }
}
delegate_noop!(State: ignore wl_output::WlOutput);
delegate_noop!(State: ignore manager::ZwlrGammaControlManagerV1);

#[cfg(test)]
#[path = "../tests/support/gamma.rs"]
mod fixture;

#[cfg(test)]
mod tests {
    use super::fixture::Server;
    use super::*;
    use std::os::unix::net::UnixStream;

    fn connect(server: &Server) -> Result<Protocol> {
        let stream = UnixStream::connect(server.dir.join("gamma-test"))?;
        Protocol::new(Connection::from_socket(stream)?)
    }

    #[test]
    fn unsupported_missing_and_oversized_protocols_never_set_a_curve() {
        for mode in ["absent", "unsupported", "oversized", "missing-size"] {
            let server = Server::start(mode);
            assert!(connect(&server).is_err(), "{mode}");
            assert!(!server.log().contains("set "), "{mode}");
        }
    }

    #[test]
    fn a_reset_sets_identity_on_each_output_before_releasing_it() {
        let server = Server::start("positive");
        let mut screen = connect(&server).unwrap();
        assert_eq!(screen.identity().unwrap(), 2, "outputs reset");
        assert!(
            server.log().ends_with(
                "set 0 65535 65535 65535\nset 1 65535 65535 65535\nrestore 0\nrestore 1\n"
            )
        );
    }

    fn restored(log: &str) -> bool {
        log.ends_with("restore 0\nrestore 1\n")
    }

    #[test]
    fn r14_cleanup_waits_for_both_outputs_after_setting() {
        let init = "restore 0\nrestore 1\n";
        for (a, b) in [(1, 0), (0, 1)] {
            let first = format!("{init}set 0 65535 65535 65535\nrestore {a}\n");
            assert!(!restored(&first));
            assert!(restored(&format!("{first}restore {b}\n")));
        }
        assert!(!restored(init));
    }

    #[test]
    fn partial_failure_hotplug_and_disconnect_release_all_outputs() {
        for mode in ["partial", "remove", "disconnect"] {
            let server = Server::start(mode);
            let mut screen = connect(&server).unwrap();
            assert!(screen.identity().is_err(), "{mode}");
            drop(screen);
            let deadline = Instant::now() + Duration::from_secs(60);
            while !restored(&server.log()) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            let log = server.log();
            let after_write = &log[log.find("set ").unwrap()..];
            assert!(
                after_write.contains("restore 0\n") && after_write.contains("restore 1\n"),
                "{mode}: {log}"
            );
        }
    }
}
