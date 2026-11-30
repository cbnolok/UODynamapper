use core::ffi::{CStr, c_int};
use core::panic::PanicInfo;

const STARTUP_FAILURE: c_int = 1;

// The workspace's libc dependency expects std to supply these native libraries.
#[link(name = "c")]
#[link(name = "dl")]
unsafe extern "C" {}

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    unsafe { libc::abort() }
}

pub(crate) fn launch(tool: &str, runtime: &[u8], symbol: &CStr) -> c_int {
    // Protect the tool's standard streams from files it opens later and keep
    // the Rust launcher's broken-pipe behavior.
    unsafe {
        for fd in [libc::STDIN_FILENO, libc::STDOUT_FILENO, libc::STDERR_FILENO] {
            if libc::fcntl(fd, libc::F_GETFD) == -1
                && libc::open(c"/dev/null".as_ptr(), libc::O_RDWR) != fd
            {
                libc::abort();
            }
        }
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }

    let mut path = [0u8; libc::PATH_MAX as usize];
    let count = unsafe { libc::readlink(c"/proc/self/exe".as_ptr(), path.as_mut_ptr().cast(), path.len()) };
    let Some(executable) = usize::try_from(count).ok().and_then(|len| path.get(..len)) else {
        return fail(tool, &[b"could not locate the executable"]);
    };
    if executable.len() == path.len() {
        return fail(tool, &[b"executable path is too long"]);
    }
    let Some(separator) = executable.iter().rposition(|&byte| byte == b'/') else {
        return fail(tool, &[b"could not locate the executable directory"]);
    };
    let end = separator + 1 + runtime.len();
    let Some(name) = path.get_mut(separator + 1..end) else {
        return fail(tool, &[b"runtime path is too long"]);
    };
    name.copy_from_slice(runtime);
    let path_bytes = &path[..end - 1];

    let library = unsafe { libc::dlopen(path.as_ptr().cast(), libc::RTLD_LAZY | libc::RTLD_LOCAL) };
    if library.is_null() {
        return fail_load(tool, &[b"could not load '", path_bytes, b"'"]);
    }
    let entry = unsafe { libc::dlsym(library, symbol.as_ptr()) };
    if entry.is_null() {
        return fail_load(tool, &[b"could not find ", symbol.to_bytes(), b" in '", path_bytes, b"'"]);
    }

    // glibc supplies the original argv to the loaded Rust runtime's initializer.
    // Run on this thread and keep the library loaded through process exit.
    let entry: unsafe extern "C" fn() -> c_int = unsafe { core::mem::transmute(entry) };
    unsafe { entry() }
}

fn fail_load(tool: &str, message: &[&[u8]]) -> c_int {
    report(tool, message);
    let error = unsafe { libc::dlerror() };
    if !error.is_null() {
        write_stderr(b" (");
        write_stderr(unsafe { CStr::from_ptr(error) }.to_bytes());
        write_stderr(b")");
    }
    write_stderr(b"\n");
    STARTUP_FAILURE
}

fn fail(tool: &str, message: &[&[u8]]) -> c_int {
    report(tool, message);
    write_stderr(b"\n");
    STARTUP_FAILURE
}

fn report(tool: &str, message: &[&[u8]]) {
    write_stderr(tool.as_bytes());
    write_stderr(b": ");
    for part in message {
        write_stderr(part);
    }
}

fn write_stderr(bytes: &[u8]) {
    unsafe { libc::write(libc::STDERR_FILENO, bytes.as_ptr().cast(), bytes.len()) };
}
