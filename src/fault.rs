//! Failures that tests can cause on purpose. In release builds both functions do nothing.

#[cfg(debug_assertions)]
fn wanted(key: &str) -> Option<usize> {
    std::env::var(key).ok().and_then(|v| v.parse().ok())
}

/// Stop the process here when this is the write named by SVM_FAULT_AT.
pub fn point() {
    #[cfg(debug_assertions)]
    {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(1);
        if wanted("SVM_FAULT_AT") == Some(N.fetch_add(1, Ordering::SeqCst)) {
            std::process::exit(99);
        }
    }
}

/// Called before anything that needs disk space. From the write named by SVM_FULL_AT on, the disk is full.
pub fn space() -> std::io::Result<()> {
    #[cfg(debug_assertions)]
    {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(1);
        if wanted("SVM_FULL_AT").is_some_and(|at| N.fetch_add(1, Ordering::SeqCst) >= at) {
            return Err(std::io::ErrorKind::StorageFull.into());
        }
    }
    Ok(())
}
