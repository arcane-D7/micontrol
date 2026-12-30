//! Panic recovery utilities.
//!
//! Provides:
//! - `lock_or_recover`: recover from poisoned mutexes instead of panicking
//! - `install_panic_hook`: global panic hook that logs to file and stderr

use std::sync::{Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};

/// Lock a `Mutex`, recovering from poison instead of panicking.
///
/// When a mutex is poisoned (a previous holder panicked while holding the lock),
/// `Mutex::lock().unwrap()` would propagate the panic. This helper instead
/// recovers the inner data via `into_inner()`, allowing the app to continue
/// running with potentially-stale but usable state.
///
/// # Example
/// ```ignore
/// let guard = lock_or_recover(&state.performance_mode);
/// *guard = new_mode;
/// ```
pub fn lock_or_recover<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| {
        log::error!("Mutex poisoned, recovering with inner data: {}", e);
        e.into_inner()
    })
}

/// Lock a `RwLock` for reading, recovering from poison instead of panicking.
///
/// Similar to `lock_or_recover` but for `RwLock` read guards.
pub fn lock_read_or_recover<T>(rwlock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    rwlock.read().unwrap_or_else(|e| {
        log::error!("RwLock (read) poisoned, recovering with inner data: {}", e);
        e.into_inner()
    })
}

/// Lock a `RwLock` for writing, recovering from poison instead of panicking.
///
/// Similar to `lock_or_recover` but for `RwLock` write guards.
pub fn lock_write_or_recover<T>(rwlock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    rwlock.write().unwrap_or_else(|e| {
        log::error!("RwLock (write) poisoned, recovering with inner data: {}", e);
        e.into_inner()
    })
}

/// Install a global panic hook that logs the panic to both stderr and the
/// application log file.
///
/// This should be called once at startup (in `lib.rs::run()` or `main.rs`).
/// The hook captures the panic payload, location, and a backtrace, then
/// delegates to the previous hook (which typically aborts or unwinds).
pub fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let location = info.location();
        let payload = info.payload();
        let payload_str = if let Some(s) = payload.downcast_ref::<&str>() {
            s.to_string()
        } else if let Some(s) = payload.downcast_ref::<String>() {
            s.clone()
        } else {
            "Box<dyn Any>".to_string()
        };

        let loc_str = location
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "<unknown>".to_string());

        let backtrace = std::backtrace::Backtrace::force_capture().to_string();
        #[cfg(not(test))]
        {
            let _ = write_panic_record(
                &panic_record_dir(),
                &payload_str,
                &loc_str,
                &backtrace,
                std::process::id(),
                std::time::SystemTime::now(),
            );
        }

        // P4: persist a panic marker so the next start can say "previous
        // session ended in a panic" instead of guessing between crash and kill.
        // `cfg(not(test))` keeps the crate's own unit tests (which install the
        // hook globally and panic on purpose) from writing into the real log
        // directory of the developer/user running the suite.
        #[cfg(not(test))]
        crate::util::session_marker::record_panic_from_hook();

        // Log to the application logger (fern → file + stderr) with the
        // greppable `PANIC:` marker every crash report tool can key on.
        log::error!(target: "applog", "PANIC: at {}: {}", loc_str, payload_str);

        // Also print to stderr directly in case the logger isn't initialized
        eprintln!("PANIC: at {}: {}", loc_str, payload_str);

        // Capture for the crash-report pipeline (no-op when disabled).
        // The location string may contain absolute source paths on debug
        // builds; scrubbed to the file name only here.
        let scrubbed_loc = location
            .map(|l| {
                format!(
                    "{}:{}:{}",
                    std::path::Path::new(l.file())
                        .file_name()
                        .map(|f| f.to_string_lossy().into_owned())
                        .unwrap_or_else(|| l.file().to_string()),
                    l.line(),
                    l.column()
                )
            })
            .unwrap_or_else(|| "<unknown>".to_string());
        crate::util::crash_report::report_panic(
            Some(&scrubbed_loc),
            &payload_str,
            Some(&backtrace),
        );

        // Delegate to the default hook for standard behavior (unwind/abort)
        default_hook(info);
    }));
}

fn panic_record_dir() -> std::path::PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join("MiControl")
        .join("crashdumps")
}

fn write_panic_record(
    dir: &std::path::Path,
    message: &str,
    location: &str,
    backtrace: &str,
    pid: u32,
    at: std::time::SystemTime,
) -> std::io::Result<std::path::PathBuf> {
    let timestamp = humantime::format_rfc3339_millis(at).to_string();
    let filename_timestamp = timestamp.replace([':', '.'], "-");
    let path = dir.join(format!("panic-{filename_timestamp}-{pid}.txt"));
    let tmp = path.with_extension("txt.tmp");
    let body = format!(
        "MiControl panic record\nutc={timestamp}\npid={pid}\nmessage={message}\nlocation={location}\n\nbacktrace:\n{backtrace}\n"
    );
    std::fs::create_dir_all(dir)?;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(&tmp)?;
    use std::io::Write;
    file.write_all(body.as_bytes())?;
    file.flush()?;
    drop(file);
    std::fs::rename(&tmp, &path)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;

    #[test]
    fn panic_record_is_atomic_and_contains_diagnostics() {
        let dir =
            std::env::temp_dir().join(format!("micontrol-panic-record-{}", std::process::id()));
        assert!(panic_record_dir().ends_with("MiControl/crashdumps"));
        let _ = std::fs::remove_dir_all(&dir);
        let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_798_632_000);
        let path = write_panic_record(
            &dir,
            "shutdown failed",
            "lib.rs:42:7",
            "trace line",
            1234,
            at,
        )
        .expect("panic record writes");
        assert!(path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("panic-"));
        let content = std::fs::read_to_string(&path).expect("record readable");
        assert!(content.contains("message=shutdown failed"));
        assert!(content.contains("location=lib.rs:42:7"));
        assert!(content.contains("trace line"));
        assert!(!path.with_extension("txt.tmp").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn test_lock_or_recover_normal() {
        let m = Mutex::new(42);
        let guard = lock_or_recover(&m);
        assert_eq!(*guard, 42);
    }

    #[test]
    fn test_lock_or_recover_after_poison() {
        let m = Arc::new(Mutex::new(10));
        let m2 = Arc::clone(&m);

        // Poison the mutex by panicking while holding the lock
        let handle = thread::spawn(move || {
            let _guard = m2.lock().unwrap();
            panic!("intentional poison");
        });
        let _ = handle.join();

        // lock_or_recover should recover instead of panicking
        let guard = lock_or_recover(&m);
        assert_eq!(*guard, 10); // The inner value is still accessible
    }

    #[test]
    fn test_install_panic_hook_does_not_panic() {
        // Just verify it can be called without error
        install_panic_hook();
    }
}
