//! Crashes the panic hook never sees, put where the log finds them. A signal that ends the
//! process (a stack overflow or bad access, an abort, the trap a fatal GLib error raises, an
//! illegal instruction or arithmetic fault) writes `crash-report.txt` beside the app's data
//! before the process dies: what happened, on which thread, and on the UI thread the backtrace.
//! A run that ends with no report at all (killed, out of memory, the power gone) leaves its
//! `running` mark behind. The next launch logs both under "crash", so they reach the auto-sent
//! logs.

use std::cell::Cell;
use std::ffi::{CString, c_int, c_void};
use std::fmt::Write as _;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

const REPORT: &str = "crash-report.txt";
const MARK: &str = "running";
/// The handler's own stack on a prepared thread: room to read the binary's line tables.
const HANDLER_STACK: usize = 8 << 20;
/// Frames kept from the top and from the bottom of a long backtrace: a recursion's loop, and
/// where it began.
const TOP_FRAMES: usize = 120;
const BOTTOM_FRAMES: usize = 40;
/// The report's time limit: past it the process ends without the rest of the report.
const REPORT_SECONDS: u32 = 10;
const SIGNALS: [c_int; 6] = [
    libc::SIGSEGV,
    libc::SIGBUS,
    libc::SIGABRT,
    libc::SIGTRAP,
    libc::SIGILL,
    libc::SIGFPE,
];

static REPORT_PATH: OnceLock<CString> = OnceLock::new();
static REPORTING: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// A prepared thread's own stack, lowest address first: an overflow faults just below it.
    static STACK: Cell<Option<(usize, usize)>> = const { Cell::new(None) };
}

/// Catches the fatal signals for the whole process, the report going under `root`.
pub fn install(root: &Path) {
    let _ = std::fs::create_dir_all(root);
    let Ok(path) = CString::new(root.join(REPORT).as_os_str().as_bytes()) else {
        return;
    };
    if REPORT_PATH.set(path).is_err() {
        return;
    }
    for signal in SIGNALS {
        // A zeroed sigaction with this handler, run on the thread's alternate stack.
        unsafe {
            let handler: extern "C" fn(c_int, *mut libc::siginfo_t, *mut c_void) = on_signal;
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = handler as usize;
            action.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
            libc::sigemptyset(&mut action.sa_mask);
            libc::sigaction(signal, &action, std::ptr::null_mut());
        }
    }
}

/// Gives the calling thread a handler stack big enough to read the backtrace on, and notes
/// its own stack, so an overflow is told apart from any other bad access.
pub fn prepare_thread() {
    let page = page_size();
    // A private mapping for the handler, never unmapped: the thread may fault at any time.
    let base = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            HANDLER_STACK + page,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_STACK,
            -1,
            0,
        )
    };
    if base == libc::MAP_FAILED {
        return;
    }
    // Its lowest page left inaccessible, so the handler overflowing its own stack faults.
    unsafe { libc::mprotect(base, page, libc::PROT_NONE) };
    let stack = libc::stack_t {
        ss_sp: base.wrapping_byte_add(page),
        ss_flags: 0,
        ss_size: HANDLER_STACK,
    };
    // The mapping above, as this thread's alternate signal stack.
    if unsafe { libc::sigaltstack(&stack, std::ptr::null_mut()) } != 0 {
        return;
    }
    STACK.set(own_stack());
}

/// What the last run left behind, as lines for the log; then this run's mark, saying
/// `this_run`.
pub fn previous_run(root: &Path, this_run: &str) -> Vec<String> {
    let (report, mark) = (root.join(REPORT), root.join(MARK));
    let left = std::fs::read_to_string(&mark).ok();
    let run = left.as_deref().map(|m| format!(" ({})", m.trim())).unwrap_or_default();
    let mut lines = Vec::new();
    match std::fs::read(&report) {
        Ok(bytes) => {
            let text = String::from_utf8_lossy(&bytes);
            lines.push(format!("the last run{run} ended in {}", text.trim_end()));
            let _ = std::fs::remove_file(&report);
        }
        Err(_) if left.is_some() => lines.push(format!(
            "the last run{run} ended without closing and without a crash report: killed, out of memory, or the power went"
        )),
        Err(_) => {}
    }
    if let Err(error) = std::fs::write(&mark, this_run) {
        lines.push(format!(
            "this run's mark could not be written ({error}): its end goes unnoticed"
        ));
    }
    lines
}

/// The run closed as it should: its mark goes.
pub fn closed(root: &Path) {
    let _ = std::fs::remove_file(root.join(MARK));
}

extern "C" fn on_signal(signal: c_int, info: *mut libc::siginfo_t, _: *mut c_void) {
    if REPORTING.swap(true, Ordering::SeqCst) {
        // Another thread is writing the report, and ends the process when it is done (or the
        // time limit does).
        loop {
            // Waits without spinning, as the signal handler may.
            unsafe { libc::pause() };
        }
    }
    // The fault's address: set for SIGSEGV and SIGBUS, the only ones it is shown for.
    let address = unsafe { (*info).si_addr() } as usize;
    report(signal, address);
    // Back to the default action and raised again, so the process ends as it would have.
    unsafe {
        libc::signal(signal, libc::SIG_DFL);
        libc::raise(signal);
    }
}

fn report(signal: c_int, address: usize) {
    // The report gets its time, then the default action of SIGALRM ends the process.
    unsafe { libc::alarm(REPORT_SECONDS) };
    let stack = STACK.get();
    let fault = signal == libc::SIGSEGV || signal == libc::SIGBUS;
    let overflow = fault && stack.is_some_and(|(low, _)| below_stack(address, low));
    let mut name = [0u8; 16];
    let mut head = Line::default();
    let _ = write!(
        head,
        "{} on the {} thread",
        what(signal, overflow),
        thread_name(&mut name)
    );
    if fault {
        let _ = write!(head, " at address {address:#x}");
    }
    let _ = head.write_str("\n");
    write_all(2, b"sonic: ");
    write_all(2, head.bytes());
    let Some(path) = REPORT_PATH.get() else { return };
    // The report file, created or emptied.
    let fd = unsafe {
        libc::open(
            path.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC | libc::O_CLOEXEC,
            0o644,
        )
    };
    if fd < 0 {
        return;
    }
    write_all(fd, head.bytes());
    // Only a prepared thread's handler stack has the room the backtrace needs.
    if stack.is_some() {
        let backtrace = std::backtrace::Backtrace::force_capture().to_string();
        write_all(fd, summary(&backtrace).as_bytes());
    }
    // Onto the disk before the process goes, then closed.
    unsafe {
        libc::fsync(fd);
        libc::close(fd);
    }
}

fn what(signal: c_int, overflow: bool) -> &'static str {
    match signal {
        libc::SIGSEGV if overflow => "a stack overflow (SIGSEGV)",
        libc::SIGSEGV => "a bad memory access (SIGSEGV)",
        libc::SIGBUS => "a bus error (SIGBUS)",
        libc::SIGABRT => "an abort (SIGABRT)",
        libc::SIGTRAP => "a trap, as a fatal GLib error raises (SIGTRAP)",
        libc::SIGILL => "an illegal instruction (SIGILL)",
        libc::SIGFPE => "an arithmetic fault (SIGFPE)",
        _ => "a fatal signal",
    }
}

/// An address in the guard pages under a stack, or just above its end.
fn below_stack(address: usize, low: usize) -> bool {
    address < low.saturating_add(64 << 10) && address.saturating_add(1 << 20) >= low
}

/// The backtrace one line a frame, the reporter's own frames left out, and of a long one only
/// the top and the bottom.
fn summary(backtrace: &str) -> String {
    let mut frames: Vec<String> = Vec::new();
    for line in backtrace.lines().map(str::trim_start) {
        if let Some(place) = line.strip_prefix("at ") {
            if let Some(frame) = frames.last_mut() {
                let _ = write!(frame, " ({place})");
            }
        } else if let Some((number, name)) = line.split_once(": ")
            && number.parse::<usize>().is_ok()
        {
            frames.push(name.to_string());
        }
    }
    // The handler's frame: its whole path with a symbol table, its bare name with line tables.
    let start = frames
        .iter()
        .position(|f| {
            let name = f.split(" (").next().unwrap_or(f);
            name == "on_signal" || name.ends_with("crash_report::on_signal")
        })
        .map_or(0, |i| i + 1);
    let frames = &frames[start..];
    let mut out = format!("backtrace, {} frames:\n", frames.len());
    let long = frames.len() > TOP_FRAMES + BOTTOM_FRAMES;
    let bottom = if long {
        frames.len() - BOTTOM_FRAMES
    } else {
        frames.len()
    };
    for (index, frame) in frames.iter().enumerate() {
        if long && index == TOP_FRAMES {
            let _ = writeln!(out, "  ... {} frames left out ...", bottom - TOP_FRAMES);
        }
        if !long || index < TOP_FRAMES || index >= bottom {
            let _ = writeln!(out, "  {index}: {frame}");
        }
    }
    out
}

/// The calling thread's own stack, from the thread library.
fn own_stack() -> Option<(usize, usize)> {
    // The calling thread's attributes, read and destroyed again.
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

fn page_size() -> usize {
    // Reads a constant of the system.
    usize::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).unwrap_or(4096)
}

/// The calling thread's name as the kernel keeps it, at most 15 bytes.
fn thread_name(buffer: &mut [u8; 16]) -> &str {
    // Copies the name into the 16 bytes the call asks for.
    unsafe { libc::prctl(libc::PR_GET_NAME, buffer.as_mut_ptr()) };
    let end = buffer.iter().position(|b| *b == 0).unwrap_or(buffer.len());
    std::str::from_utf8(&buffer[..end]).unwrap_or("unnamed")
}

fn write_all(fd: c_int, mut bytes: &[u8]) {
    while !bytes.is_empty() {
        // A plain write of the bytes left, as a signal handler may make.
        let written = unsafe { libc::write(fd, bytes.as_ptr().cast(), bytes.len()) };
        let Ok(written) = usize::try_from(written) else { return };
        if written == 0 {
            return;
        }
        bytes = &bytes[written..];
    }
}

/// One line formatted with no allocation, for the part of the report written first.
struct Line {
    buffer: [u8; 256],
    length: usize,
}

impl Default for Line {
    fn default() -> Self {
        Self {
            buffer: [0; 256],
            length: 0,
        }
    }
}

impl Line {
    fn bytes(&self) -> &[u8] {
        &self.buffer[..self.length]
    }
}

impl std::fmt::Write for Line {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        let room = self.buffer.len() - self.length;
        let taken = text.len().min(room);
        self.buffer[self.length..self.length + taken].copy_from_slice(&text.as_bytes()[..taken]);
        self.length += taken;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn backtrace_of(names: &[&str]) -> String {
        names
            .iter()
            .enumerate()
            .map(|(i, name)| format!("  {i}: {name}\n             at ./src/thing.rs:{i}:5\n"))
            .collect()
    }

    #[test]
    fn the_summary_starts_at_the_signal_with_one_line_a_frame() {
        let text = backtrace_of(&[
            "std::backtrace::Backtrace::force_capture",
            "sonic::crash_report::report",
            "sonic::crash_report::on_signal",
            "sonic::now_playing::arrange",
            "main",
        ]);
        assert_eq!(
            summary(&text),
            "backtrace, 2 frames:\n  0: sonic::now_playing::arrange (./src/thing.rs:3:5)\n  1: main (./src/thing.rs:4:5)\n"
        );
    }

    #[test]
    fn line_tables_alone_still_leave_out_the_reporter() {
        let text = "  0: report\n             at ./src/crash_report.rs:179:25\n  1: on_signal\n             at ./src/crash_report.rs:136:5\n  2: arrange\n             at ./src/now_playing.rs:40:9\n";
        assert_eq!(
            summary(text),
            "backtrace, 1 frames:\n  0: arrange (./src/now_playing.rs:40:9)\n"
        );
    }

    #[test]
    fn a_long_backtrace_keeps_its_top_and_its_bottom() {
        let mut names = vec!["sonic::crash_report::on_signal"];
        names.extend(std::iter::repeat_n("sonic::deep::again", 10_000));
        names.push("sonic::deep::start");
        let summary = summary(&backtrace_of(&names));
        let lines: Vec<&str> = summary.lines().collect();
        assert_eq!(lines[0], "backtrace, 10001 frames:");
        assert_eq!(lines.len(), 1 + TOP_FRAMES + 1 + BOTTOM_FRAMES);
        assert_eq!(lines[1 + TOP_FRAMES], "  ... 9841 frames left out ...");
        assert_eq!(
            lines.last().copied(),
            Some("  10000: sonic::deep::start (./src/thing.rs:10001:5)")
        );
    }

    #[test]
    fn the_next_launch_logs_a_report_and_removes_it() {
        let root = std::env::temp_dir().join(format!("crash-report-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join(MARK), "build A").unwrap();
        std::fs::write(root.join(REPORT), "a stack overflow (SIGSEGV) on the ui thread\n").unwrap();
        assert_eq!(
            previous_run(&root, "build B"),
            ["the last run (build A) ended in a stack overflow (SIGSEGV) on the ui thread"]
        );
        assert!(!root.join(REPORT).exists());
        assert_eq!(
            previous_run(&root, "build C"),
            [
                "the last run (build B) ended without closing and without a crash report: killed, out of memory, or the power went"
            ]
        );
        closed(&root);
        assert!(previous_run(&root, "build D").is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Run by `a_stack_overflow_leaves_a_report` in a process of its own, which it crashes.
    #[test]
    #[ignore]
    fn overflowing_child() {
        let Some(root) = std::env::var_os("CRASH_REPORT_CHILD") else {
            return;
        };
        install(Path::new(&root));
        let deep = std::thread::Builder::new().stack_size(256 << 10).spawn(|| {
            prepare_thread();
            recurse(0)
        });
        let _ = deep.unwrap().join();
    }

    #[inline(never)]
    fn recurse(depth: u64) -> u64 {
        if depth == u64::MAX {
            return 0;
        }
        let frame = std::hint::black_box([depth; 64]);
        recurse(frame[1] + 1) + frame[0]
    }

    #[test]
    fn a_stack_overflow_leaves_a_report() {
        use std::os::unix::process::ExitStatusExt;
        let root = std::env::temp_dir().join(format!("crash-report-child-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "crash_report::tests::overflowing_child",
                "--ignored",
                "--nocapture",
            ])
            .env("CRASH_REPORT_CHILD", &root)
            .stderr(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert_eq!(status.signal(), Some(libc::SIGSEGV));
        let report = std::fs::read_to_string(root.join(REPORT)).unwrap();
        assert!(report.starts_with("a stack overflow (SIGSEGV) on the "), "{report}");
        assert!(report.contains("recurse"), "{report}");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
