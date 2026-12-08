//! Render the owner's real trail to stdout.
//!
//! The unit tests prove the reader against seeded rows. This proves it against
//! the database Eevee has actually been writing to for weeks, which is where
//! the shapes turn out to be different from the ones anyone imagined.
//!
//!     cargo run -p eevee-db --example trail_smoke -- [limit] [--routine]

use eevee_db::trail::TrailReader;

fn main() -> Result<(), String> {
    let mut arguments = std::env::args().skip(1);
    let limit = arguments
        .next()
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(25);
    let routine = std::env::args().any(|value| value == "--routine");

    let home = std::env::var("HOME").map_err(|error| error.to_string())?;
    let path = std::path::Path::new(&home)
        .join("Library/Application Support/com.eevee.desktop/runtime.sqlite3");

    let trail = TrailReader::new(&path).read(limit, routine)?;
    println!(
        "{} of {} recorded, {} routine withheld\n",
        trail.entries.len(),
        trail.total_recorded,
        trail.routine_withheld
    );
    for entry in &trail.entries {
        println!(
            "{:>14}  {:<12} {:<28} {}",
            entry.at_unix_ms,
            format!("{:?}", entry.kind),
            entry.headline,
            entry.detail.as_deref().unwrap_or("")
        );
    }
    Ok(())
}
