//! The stack a program of paapeOS runs on, the same on every system.
//!
//! Linux and macOS give a program's first thread eight mebibytes of stack;
//! Windows gives it one, and so does the thread the Windows service control
//! manager calls a service on. Built without optimisation, a program needs
//! more than one: clap's derived command tree of `paapeos` alone puts over a
//! mebibyte on the stack while it parses the command line (issue 61). So
//! every program does its work on a thread of its own, with
//! [`PROGRAM_STACK_BYTES`], whatever the system gave the first one.

use std::io;
use std::panic;
use std::thread;

/// The stack of the thread a program does its work on, in bytes: eight
/// mebibytes, what Linux and macOS give a program's first thread.
pub const PROGRAM_STACK_BYTES: usize = 8 * 1024 * 1024;

/// Runs `work` on a thread with [`PROGRAM_STACK_BYTES`] of stack, waits for
/// it and returns what it returned.
///
/// The thread is named `main`, so a panic or an overflow reads as it would
/// on the first thread. It may borrow from the caller.
///
/// # Errors
///
/// When the system cannot start the thread.
///
/// # Panics
///
/// When `work` panics: the same panic, carried on to the caller.
///
/// # Examples
///
/// ```
/// use paapeos_core::stack::on_program_stack;
///
/// let deep = on_program_stack(|| {
///     // Two mebibytes: more than Windows gives a program's first thread.
///     let buffer = [1u8; 2 * 1024 * 1024];
///     std::hint::black_box(&buffer).iter().map(|&byte| usize::from(byte)).sum::<usize>()
/// })?;
/// assert_eq!(deep, 2 * 1024 * 1024);
/// # Ok::<(), std::io::Error>(())
/// ```
pub fn on_program_stack<T, F>(work: F) -> io::Result<T>
where
    T: Send,
    F: FnOnce() -> T + Send,
{
    thread::scope(|scope| {
        let handle = thread::Builder::new()
            .name("main".to_string())
            .stack_size(PROGRAM_STACK_BYTES)
            .spawn_scoped(scope, work)?;
        match handle.join() {
            Ok(value) => Ok(value),
            Err(payload) => panic::resume_unwind(payload),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What Windows gives a program's first thread.
    const WINDOWS_FIRST_THREAD: usize = 1024 * 1024;

    #[test]
    fn work_gets_the_program_stack_even_from_a_thread_with_one_mebibyte() {
        let sum = thread::Builder::new()
            .stack_size(WINDOWS_FIRST_THREAD)
            .spawn(|| {
                on_program_stack(|| {
                    let buffer = [1u8; 4 * WINDOWS_FIRST_THREAD];
                    std::hint::black_box(&buffer)
                        .iter()
                        .map(|&byte| usize::from(byte))
                        .sum::<usize>()
                })
                .unwrap()
            })
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(sum, 4 * WINDOWS_FIRST_THREAD);
    }

    #[test]
    fn work_may_borrow_and_its_panic_reaches_the_caller() {
        let mut seen = Vec::new();
        on_program_stack(|| seen.push(thread::current().name().map(str::to_string))).unwrap();
        assert_eq!(seen, [Some("main".to_string())]);
        let caught = panic::catch_unwind(|| on_program_stack(|| panic!("it broke")));
        let payload = caught.unwrap_err();
        assert_eq!(payload.downcast_ref::<&str>(), Some(&"it broke"));
    }
}
