//! Errors a user can see from a program that has no console.
//!
//! On Windows the app and the GUI tools are built for the GUI subsystem (`#![windows_subsystem = "windows"]`), so
//! Windows opens no console window beside them. What they print then goes nowhere, unless a terminal started them,
//! whose console [`attach_parent_console`] joins, or a program that passed its own handles down (a pipe, a file). An
//! error that stops the program, or a warning to read before it goes on, is shown in a message box only when there is
//! nowhere to print it: errors with [`show_error`] and panics through [`install_panic_hook`], warnings with
//! [`show_warning`]. Elsewhere these functions do nothing.

use std::any::Any;
use std::panic::{self, Location};

/// The longest message a box shows, in characters: a box grows with its text, and a longer message is cut.
pub const MAX_MESSAGE_CHARS: usize = 800;

/// What a panic location names as its file in a build without locations (`-Zlocation-detail=none`, as CI builds).
const REDACTED_FILE: &str = "<redacted>";

/// Joins the console of the terminal that started the program, so what it prints shows there. Call it first, before
/// anything is printed. Does nothing when the program already has somewhere to print (handles passed down by the
/// program that started it), or when no terminal started it.
pub fn attach_parent_console() {
    platform::attach_parent_console();
}

/// Shows `message` in an error box titled `title` when the program has nowhere to print it; print the error first.
/// Only the first call of a process shows a box. A thread calling while it is open waits until it is closed, so a
/// second panic can't end the process before the first error is read; later calls show nothing.
pub fn show_error(title: &str, message: &str) {
    platform::show_error(title, &cut(message));
}

/// Shows `message` in a warning box titled `title` when the program has nowhere to print it; print the warning first.
/// Returns once the box is closed. Each call shows its box, and a later [`show_error`] still shows its own.
pub fn show_warning(title: &str, message: &str) {
    platform::show_warning(title, &cut(message));
}

/// Installs a panic hook that runs the hook installed before it, which prints the panic, then shows the panic with
/// [`show_error`]. Install it after color_eyre's, which replaces the hook instead of chaining.
pub fn install_panic_hook(title: &'static str) {
    let previous = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        previous(info);
        let thread = std::thread::current();
        let text = panic_text(title, thread.name().unwrap_or("unnamed"), &payload_text(info.payload()), info.location());
        show_error(title, &text);
    }));
}

fn payload_text(payload: &(dyn Any + Send)) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "an error with no message".to_string()
    }
}

fn panic_text(title: &str, thread: &str, message: &str, location: Option<&Location<'_>>) -> String {
    let place = match location {
        Some(location) if location.file() != REDACTED_FILE => {
            format!("thread {thread}, {}:{}", location.file(), location.line())
        }
        _ => format!("thread {thread}"),
    };
    format!("{title} stopped because of an error:\n\n{message}\n\n({place})")
}

fn cut(message: &str) -> String {
    match message.char_indices().nth(MAX_MESSAGE_CHARS) {
        Some((end, _)) => format!("{}…", &message[..end]),
        None => message.to_string(),
    }
}

#[cfg(windows)]
mod platform {
    use std::sync::Once;

    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_HANDLE, STD_OUTPUT_HANDLE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MB_ICONERROR, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MB_TOPMOST, MESSAGEBOX_STYLE, MessageBoxW,
    };

    static SHOWN: Once = Once::new();

    fn has_handle(which: STD_HANDLE) -> bool {
        // SAFETY: GetStdHandle only reads the process's standard handles.
        let handle = unsafe { GetStdHandle(which) };
        !handle.is_null() && handle != INVALID_HANDLE_VALUE
    }

    pub(super) fn attach_parent_console() {
        if !has_handle(STD_OUTPUT_HANDLE) && !has_handle(STD_ERROR_HANDLE) {
            // Fails when no console started the program, which then still has nowhere to print.
            // SAFETY: no handle is read or freed; std asks for the standard handles at each write.
            unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
        }
    }

    pub(super) fn show_error(title: &str, message: &str) {
        if has_handle(STD_ERROR_HANDLE) {
            return;
        }
        SHOWN.call_once(|| show_box(title, message, MB_ICONERROR));
    }

    pub(super) fn show_warning(title: &str, message: &str) {
        if !has_handle(STD_ERROR_HANDLE) {
            show_box(title, message, MB_ICONWARNING);
        }
    }

    /// Shows a box with `icon` and waits until it is closed.
    fn show_box(title: &str, message: &str, icon: MESSAGEBOX_STYLE) {
        let (title, message) = (wide(title), wide(message));
        // On a thread of its own: the box runs a message loop, which on the thread of the program's window could call
        // into that window's code while it is failing.
        let thread = std::thread::Builder::new().name("message box".to_string()).spawn({
            let (title, message) = (title.clone(), message.clone());
            move || message_box(&title, &message, icon)
        });
        match thread {
            Ok(thread) => {
                let _ = thread.join();
            }
            Err(_) => message_box(&title, &message, icon),
        }
    }

    fn message_box(title: &[u16], message: &[u16], icon: MESSAGEBOX_STYLE) {
        // SAFETY: both strings end with a NUL; no owner window.
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                message.as_ptr(),
                title.as_ptr(),
                MB_OK | icon | MB_SETFOREGROUND | MB_TOPMOST,
            )
        };
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }
}

#[cfg(not(windows))]
mod platform {
    pub(super) fn attach_parent_console() {}

    pub(super) fn show_error(_title: &str, _message: &str) {}

    pub(super) fn show_warning(_title: &str, _message: &str) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panic_text_names_the_thread_and_a_known_place() {
        let location = Location::caller();
        let text = panic_text("Tool", "main", "no map can be opened", Some(location));
        assert!(text.starts_with("Tool stopped because of an error:\n\nno map can be opened\n\n(thread main, "));
        assert!(text.ends_with(&format!("{}:{})", location.file(), location.line())));
        assert_eq!(panic_text("Tool", "main", "lost", None), "Tool stopped because of an error:\n\nlost\n\n(thread main)");
    }

    #[test]
    fn a_long_message_is_cut_at_the_limit() {
        let long = "é".repeat(MAX_MESSAGE_CHARS + 5);
        let cut_text = cut(&long);
        assert_eq!(cut_text.chars().count(), MAX_MESSAGE_CHARS + 1);
        assert!(cut_text.ends_with('…'));
        assert_eq!(cut("short"), "short");
    }

    #[test]
    fn a_panic_payload_reads_as_text() {
        assert_eq!(payload_text(&"static text"), "static text");
        assert_eq!(payload_text(&String::from("owned text")), "owned text");
        assert_eq!(payload_text(&7_u32), "an error with no message");
    }
}
