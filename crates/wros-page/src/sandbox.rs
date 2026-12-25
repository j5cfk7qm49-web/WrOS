//! The PDF reader's Linux process limits, with more memory for Typst.

use std::io;

pub fn limit(parent: u32) -> io::Result<()> {
    // The app starts a new helper long before this one gets here.
    const ADDRESS_SPACE: libc::rlim_t = 1024 * 1024 * 1024;
    // Check both sides of PR_SET_PDEATHSIG to catch a parent that exited during setup.
    // SAFETY: plain system calls on this process, with live arguments.
    let ok = unsafe {
        libc::getppid() as u32 == parent
            && libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) == 0
            && libc::getppid() as u32 == parent
            && libc::syscall(libc::SYS_close_range, 2u32, u32::MAX, 0u32) == 0
            && [(libc::RLIMIT_AS, ADDRESS_SPACE), (libc::RLIMIT_CORE, 0)]
                .into_iter()
                .all(|(resource, size)| {
                    libc::setrlimit(
                        resource,
                        &libc::rlimit {
                            rlim_cur: size,
                            rlim_max: size,
                        },
                    ) == 0
                })
            && libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0
    };
    if ok {
        Ok(())
    } else {
        Err(io::Error::other("could not limit the page helper"))
    }
}

pub fn confine() -> io::Result<()> {
    const ALLOW: u32 = 0x7fff_0000;
    const KILL: u32 = 0x8000_0000;
    const DENY: u32 = 0x0005_0000 | libc::EPERM as u32;
    let arch = if cfg!(target_arch = "x86_64") {
        0xc000_003e
    } else if cfg!(target_arch = "aarch64") {
        0xc000_00b7
    } else {
        return Err(io::ErrorKind::Unsupported.into());
    };
    let filter = |code, jt, jf, k| libc::sock_filter { code, jt, jf, k };
    let mut filters = vec![
        filter(0x20, 0, 0, 4), // seccomp_data.arch
        filter(0x15, 1, 0, arch),
        filter(0x06, 0, 0, KILL),
        filter(0x20, 0, 0, 0), // seccomp_data.nr
    ];
    for number in [
        libc::SYS_read,
        libc::SYS_pread64,
        libc::SYS_write,
        libc::SYS_close,
        libc::SYS_futex,
        libc::SYS_sched_yield,
        libc::SYS_brk,
        libc::SYS_mmap,
        libc::SYS_mremap,
        libc::SYS_munmap,
        libc::SYS_mprotect,
        libc::SYS_madvise,
        libc::SYS_clock_gettime,
        libc::SYS_getrandom,
        libc::SYS_rt_sigprocmask,
        libc::SYS_rt_sigreturn,
        libc::SYS_sigaltstack,
        libc::SYS_exit,
        libc::SYS_exit_group,
    ] {
        filters.push(filter(0x15, 0, 1, number as u32));
        filters.push(filter(0x06, 0, 0, ALLOW));
    }
    // Its fonts are in memory by now. Everything else is refused.
    filters.push(filter(0x06, 0, 0, DENY));
    let program = libc::sock_fprog {
        len: filters.len() as u16,
        filter: filters.as_mut_ptr(),
    };
    // SAFETY: the kernel copies the complete filter from the live array during prctl.
    if unsafe {
        libc::prctl(
            libc::PR_SET_SECCOMP,
            libc::SECCOMP_MODE_FILTER,
            &program,
            0,
            0,
        ) == 0
    } {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}
