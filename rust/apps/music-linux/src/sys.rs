use std::ffi::{CStr, c_int, c_void};
use std::net::Ipv4Addr;
use std::sync::OnceLock;

static SIGNAL_HANDLER: OnceLock<fn(c_int, usize)> = OnceLock::new();

extern "C" fn on_signal(signal: c_int, info: *mut libc::siginfo_t, _: *mut c_void) {
    // SAFETY: The kernel hands a valid siginfo to a handler installed with SA_SIGINFO.
    let address = unsafe { (*info).si_addr() } as usize;
    if let Some(handler) = SIGNAL_HANDLER.get() {
        handler(signal, address);
    }
}

pub fn catch_signals(signals: &[c_int], handler: fn(c_int, usize)) {
    if SIGNAL_HANDLER.set(handler).is_err() {
        return;
    }
    let trampoline: extern "C" fn(c_int, *mut libc::siginfo_t, *mut c_void) = on_signal;
    for &signal in signals {
        // SAFETY: A zeroed sigaction is valid; only the handler, flags and mask are set.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = trampoline as usize;
            action.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
            libc::sigemptyset(&mut action.sa_mask);
            libc::sigaction(signal, &action, std::ptr::null_mut());
        }
    }
}

pub fn alternate_signal_stack(size: usize) -> bool {
    let page = page_size();
    // SAFETY: A fresh anonymous mapping, never unmapped: the thread may fault at any time.
    let base = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            size + page,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_STACK,
            -1,
            0,
        )
    };
    if base == libc::MAP_FAILED {
        return false;
    }
    // SAFETY: The mapping's first page becomes a guard against the handler overflowing its stack.
    unsafe { libc::mprotect(base, page, libc::PROT_NONE) };
    let stack = libc::stack_t {
        ss_sp: base.wrapping_byte_add(page),
        ss_flags: 0,
        ss_size: size,
    };
    // SAFETY: The stack describes the mapping above, which stays mapped for the process's life.
    unsafe { libc::sigaltstack(&stack, std::ptr::null_mut()) == 0 }
}

pub fn pause_forever() -> ! {
    loop {
        // SAFETY: pause takes no arguments and only waits for a signal.
        unsafe { libc::pause() };
    }
}

pub fn end_by(signal: c_int) {
    // SAFETY: Restoring the default action and raising a signal take no pointers.
    unsafe {
        libc::signal(signal, libc::SIG_DFL);
        libc::raise(signal);
    }
}

pub fn alarm(seconds: u32) {
    // SAFETY: alarm takes a plain number.
    unsafe { libc::alarm(seconds) };
}

pub fn create_truncated(path: &CStr) -> Option<c_int> {
    // SAFETY: The path is a valid NUL-terminated string for the length of the call.
    let fd = unsafe {
        libc::open(
            path.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC | libc::O_CLOEXEC,
            0o644,
        )
    };
    (fd >= 0).then_some(fd)
}

pub fn write_all(fd: c_int, mut bytes: &[u8]) {
    while !bytes.is_empty() {
        // SAFETY: The pointer and length come from a live slice.
        let written = unsafe { libc::write(fd, bytes.as_ptr().cast(), bytes.len()) };
        let Ok(written) = usize::try_from(written) else { return };
        if written == 0 {
            return;
        }
        bytes = &bytes[written..];
    }
}

pub fn sync_and_close(fd: c_int) {
    // SAFETY: The descriptor is one this process opened and closes once.
    unsafe {
        libc::fsync(fd);
        libc::close(fd);
    }
}

pub fn thread_stack() -> Option<(usize, usize)> {
    // SAFETY: The attributes are initialised by pthread_getattr_np and destroyed after the read.
    unsafe {
        let mut attributes: libc::pthread_attr_t = std::mem::zeroed();
        if libc::pthread_getattr_np(libc::pthread_self(), &mut attributes) != 0 {
            return None;
        }
        let (mut address, mut size) = (std::ptr::null_mut(), 0);
        let found = libc::pthread_attr_getstack(&attributes, &mut address, &mut size) == 0;
        libc::pthread_attr_destroy(&mut attributes);
        found.then_some((address as usize, address as usize + size))
    }
}

pub fn page_size() -> usize {
    // SAFETY: sysconf reads a constant of the system.
    usize::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).unwrap_or(4096)
}

pub fn thread_name(buffer: &mut [u8; 16]) -> &str {
    // SAFETY: PR_GET_NAME writes at most the 16 bytes the buffer holds.
    unsafe { libc::prctl(libc::PR_GET_NAME, buffer.as_mut_ptr()) };
    let end = buffer.iter().position(|b| *b == 0).unwrap_or(buffer.len());
    std::str::from_utf8(&buffer[..end]).unwrap_or("unnamed")
}

pub fn interface_addresses() -> Vec<(String, Ipv4Addr)> {
    let mut found = Vec::new();
    let mut raw: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs fills a list this function walks and frees before returning.
    unsafe {
        if libc::getifaddrs(&mut raw) != 0 {
            return found;
        }
        let mut entry = raw;
        while !entry.is_null() {
            let current = &*entry;
            let addr = current.ifa_addr;
            if !addr.is_null() && (*addr).sa_family == libc::AF_INET as u16 {
                let ip = Ipv4Addr::from(u32::from_be((*(addr as *const libc::sockaddr_in)).sin_addr.s_addr));
                let name = CStr::from_ptr(current.ifa_name).to_string_lossy().into_owned();
                found.push((name, ip));
            }
            entry = current.ifa_next;
        }
        libc::freeifaddrs(raw);
    }
    found
}
