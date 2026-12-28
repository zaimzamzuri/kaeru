//! Places where a test ends the program at once, as a crash would. A finished build has none of them.

/// `KAERU_BREAK=name:3` ends the program the third time it comes to `name`.
#[cfg(debug_assertions)]
pub fn here(name: &str) {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicU32, Ordering};
    static WHERE: OnceLock<Option<(String, u32)>> = OnceLock::new();
    static SEEN: AtomicU32 = AtomicU32::new(0);
    let wanted = WHERE.get_or_init(|| {
        let text = std::env::var("KAERU_BREAK").ok()?;
        let (name, times) = text.split_once(':').unwrap_or((&text, "1"));
        Some((name.into(), times.parse().ok()?))
    });
    if let Some((wanted, times)) = wanted
        && wanted == name
        && SEEN.fetch_add(1, Ordering::SeqCst) + 1 == *times
    {
        eprintln!("break: {name}");
        std::process::abort();
    }
}

#[cfg(not(debug_assertions))]
pub fn here(_: &str) {}

/// `KAERU_FAIL=place;code;file` lets this step fail with that error of the system as long as the file is there.
#[cfg(debug_assertions)]
pub fn fails(name: &str) -> std::io::Result<()> {
    let Ok(text) = std::env::var("KAERU_FAIL") else { return Ok(()) };
    let mut parts = text.splitn(3, ';');
    let (wanted, code, file) =
        (parts.next(), parts.next().and_then(|c| c.parse().ok()), parts.next().unwrap_or_default());
    match (wanted == Some(name) && std::path::Path::new(file).exists(), code) {
        (true, Some(code)) => Err(std::io::Error::from_raw_os_error(code)),
        _ => Ok(()),
    }
}

#[cfg(not(debug_assertions))]
pub fn fails(_: &str) -> std::io::Result<()> {
    Ok(())
}

/// `KAERU_POINTS=every` notes a point after every segment, however quick the disk is.
#[cfg(debug_assertions)]
pub fn often() -> bool {
    std::env::var("KAERU_POINTS").is_ok()
}

#[cfg(not(debug_assertions))]
pub fn often() -> bool {
    false
}
