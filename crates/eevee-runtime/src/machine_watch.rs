//! A second set of eyes: his machine, and the things nobody is watching.
//!
//! # Why this exists
//!
//! Owner instruction, 2026-08-10: "her actually having access to do everything,
//! especially unprompted? That's where the magic happens." And earlier, "have
//! it defend against cyber security attacks on not only itself, but my
//! computer."
//!
//! She could already run every command in this file. What she could not do was
//! *notice* — the initiative gate accepts only an [`Observation`], and the only
//! watcher feeding it was [`work_watch`], which knows about tests, uncommitted
//! files and branch changes. Three git facts. That is the entire surface of
//! what she has ever been able to spot on her own.
//!
//! So teaching her to say "I'd check your launch agents" was never going to
//! produce a single autonomous act. There was nothing to act on. This module is
//! the missing half: it looks at the machine on a timer and turns what it finds
//! into notices the existing loop already knows how to route.
//!
//! # What it deliberately does not do
//!
//! Every check here is READ-ONLY. Nothing is killed, blocked, quarantined or
//! deleted. A watcher that acts is a watcher that can be wrong destructively,
//! and the recovery from "she killed the wrong process at 4am" is much worse
//! than the recovery from "she mentioned something and was wrong".
//!
//! It also never reads a secret in order to protect one. Noticing that a
//! process opened `~/.ssh/id_ed25519` does not involve opening it. The
//! money-and-secrets boundary is not suspended by an incident; an incident is
//! the case where it matters most.
//!
//! # Noise is the failure mode
//!
//! A security watcher that cries wolf trains him to ignore it, and then it is
//! worse than nothing on the day it is right. Every threshold here is set so
//! that firing means something, and each notice carries the evidence — a count,
//! a path, an address — rather than an adjective.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Something about the machine worth one sentence.
///
/// Split from [`work_watch::Notice`] rather than added to it: that enum is
/// about the work he is doing, this one is about the machine underneath it.
/// They have different cadences and different urgencies.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MachineNotice {
    /// A login item appeared that was not there last time.
    ///
    /// This is how anything makes itself permanent on macOS, so it is the
    /// first place to look and the least noisy thing to watch — a new one is
    /// rare, and always either an install he did or something he should know
    /// about.
    NewLaunchAgent { path: String },

    /// Repeated failed authentication in a short window.
    ///
    /// A handful of failures is a typo. Dozens in minutes is somebody trying.
    RepeatedAuthFailures { attempts: u32, minutes: u32 },

    /// The boot volume is nearly full.
    ///
    /// Renders fail silently long before the disk is actually full, so this
    /// fires with room to act rather than at the cliff.
    DiskNearlyFull { percent_used: u8 },

    /// A signing certificate is close to expiring.
    ///
    /// Nothing breaks until the day it lapses, and then every build stops at
    /// once with an error that does not mention the date.
    CertificateExpiring { name: String, days_left: i64 },

    /// Memory pressure has been critical long enough to be a leak.
    SustainedMemoryPressure { minutes: u32 },

    /// A file that runs on every shell or login changed, unprompted.
    StartupFileChanged { path: String },
}

impl MachineNotice {
    /// The observation, in plain words, for her to say in her own.
    ///
    /// Same contract as [`work_watch::Notice::observed`]: this states what was
    /// seen and never how to feel about it. A finished sentence here would be
    /// a canned line, and canned lines are the thing he ruled out.
    pub fn observed(&self) -> String {
        match self {
            Self::NewLaunchAgent { path } => format!(
                "A login item appeared at {path} that was not there before. \
                 Login items run automatically at every startup."
            ),
            Self::RepeatedAuthFailures { attempts, minutes } => {
                format!("{attempts} failed authentication attempts in the last {minutes} minutes.")
            }
            Self::DiskNearlyFull { percent_used } => format!(
                "The boot volume is {percent_used}% full. Renders and builds \
                 start failing before it is completely full."
            ),
            Self::CertificateExpiring { name, days_left } => format!(
                "The signing certificate {name} expires in {days_left} days. \
                 Every build stops on the day it lapses."
            ),
            Self::SustainedMemoryPressure { minutes } => format!(
                "Memory pressure has been critical for {minutes} minutes, which \
                 is long enough to be a leak rather than a spike."
            ),
            Self::StartupFileChanged { path } => {
                format!("{path} changed. That file runs every time a shell or login starts.")
            }
        }
    }

    /// Does this need him now, or does it keep until morning?
    ///
    /// Only two things here can cost him something irreversible while he
    /// sleeps: an intruder getting in, and a disk filling up so every
    /// overnight job fails. Everything else keeps, and waking him for it is
    /// how a watcher gets muted.
    pub fn interrupts_quiet_hours(&self) -> bool {
        matches!(
            self,
            Self::RepeatedAuthFailures { .. } | Self::DiskNearlyFull { .. }
        )
    }
}

/// What the machine looked like last time she checked.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct MachineSnapshot {
    pub launch_agents: BTreeSet<String>,
    pub startup_file_mtimes: Vec<(String, u64)>,
    pub percent_used: Option<u8>,
    pub critical_memory_since_unix_ms: Option<u64>,
}

/// How bad a thing has to be before it is worth a sentence.
#[derive(Clone, Copy, Debug)]
pub struct MachineThresholds {
    pub disk_percent: u8,
    pub auth_failures: u32,
    pub auth_window_minutes: u32,
    pub memory_minutes: u32,
    pub certificate_days: i64,
}

impl Default for MachineThresholds {
    fn default() -> Self {
        Self {
            // 92% rather than 98%: a render needs headroom, so the useful
            // warning is the one that arrives while there is still room to act.
            disk_percent: 92,
            // Twenty in ten minutes is nobody's typo.
            auth_failures: 20,
            auth_window_minutes: 10,
            // Ten minutes of critical pressure is a leak, not a compile.
            memory_minutes: 10,
            // Two weeks is enough to renew without it becoming an emergency.
            certificate_days: 14,
        }
    }
}

/// Everything worth saying, given what changed since last time.
///
/// Returns all of them rather than the first: unlike a work snapshot, two
/// machine facts can matter at once and picking one would hide the other.
pub fn notice(
    previous: &MachineSnapshot,
    current: &MachineSnapshot,
    auth_failures: u32,
    certificates: &[(String, i64)],
    thresholds: MachineThresholds,
    now_unix_ms: u64,
) -> Vec<MachineNotice> {
    let mut notices = Vec::new();

    // A login item that was not there before. Deliberately only NEW ones —
    // listing the existing set every time would be noise, and he installed
    // most of them himself.
    //
    // The empty-previous case is her looking for the first time. Announcing
    // every login item on this machine as "new" would be both wrong and the
    // loudest possible introduction.
    if !previous.launch_agents.is_empty() {
        for path in current.launch_agents.difference(&previous.launch_agents) {
            notices.push(MachineNotice::NewLaunchAgent { path: path.clone() });
        }
    }

    if auth_failures >= thresholds.auth_failures {
        notices.push(MachineNotice::RepeatedAuthFailures {
            attempts: auth_failures,
            minutes: thresholds.auth_window_minutes,
        });
    }

    // Only on the crossing. Repeating "disk is full" every fifteen minutes for
    // a week is how he learns to ignore it.
    if let Some(now) = current.percent_used
        && now >= thresholds.disk_percent
        && previous
            .percent_used
            .is_none_or(|before| before < thresholds.disk_percent)
    {
        notices.push(MachineNotice::DiskNearlyFull { percent_used: now });
    }

    for (name, days_left) in certificates {
        if *days_left <= thresholds.certificate_days && *days_left >= 0 {
            notices.push(MachineNotice::CertificateExpiring {
                name: name.clone(),
                days_left: *days_left,
            });
        }
    }

    if let Some(since) = current.critical_memory_since_unix_ms {
        let minutes = now_unix_ms.saturating_sub(since) / 60_000;
        if minutes >= u64::from(thresholds.memory_minutes)
            && previous.critical_memory_since_unix_ms.is_none()
        {
            notices.push(MachineNotice::SustainedMemoryPressure {
                minutes: minutes as u32,
            });
        }
    }

    for (path, mtime) in &current.startup_file_mtimes {
        if let Some((_, before)) = previous
            .startup_file_mtimes
            .iter()
            .find(|(known, _)| known == path)
            && before != mtime
        {
            notices.push(MachineNotice::StartupFileChanged { path: path.clone() });
        }
    }

    notices
}

/// The files that run on every shell or login, and are therefore worth watching.
fn startup_files(home: &Path) -> Vec<PathBuf> {
    [
        ".zshrc",
        ".zprofile",
        ".bashrc",
        ".bash_profile",
        ".profile",
        ".ssh/authorized_keys",
    ]
    .iter()
    .map(|name| home.join(name))
    .filter(|path| path.exists())
    .collect()
}

/// Look at the machine. Read-only, and never at the contents of a secret.
pub fn snapshot(home: &Path) -> MachineSnapshot {
    let mut launch_agents = BTreeSet::new();
    for directory in [
        home.join("Library/LaunchAgents"),
        PathBuf::from("/Library/LaunchAgents"),
    ] {
        if let Ok(entries) = std::fs::read_dir(&directory) {
            for entry in entries.flatten() {
                launch_agents.insert(entry.path().to_string_lossy().into_owned());
            }
        }
    }

    // `authorized_keys` is watched by MTIME only. Whether it changed is the
    // security question; what is in it is a credential and stays unread.
    let startup_file_mtimes = startup_files(home)
        .into_iter()
        .filter_map(|path| {
            let modified = std::fs::metadata(&path).ok()?.modified().ok()?;
            let seconds = modified.duration_since(UNIX_EPOCH).ok()?.as_secs();
            Some((path.to_string_lossy().into_owned(), seconds))
        })
        .collect();

    MachineSnapshot {
        launch_agents,
        startup_file_mtimes,
        percent_used: boot_volume_percent_used(),
        critical_memory_since_unix_ms: None,
    }
}

fn boot_volume_percent_used() -> Option<u8> {
    let output = Command::new("/bin/df").arg("-P").arg("/").output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text.lines().nth(1)?;
    let field = line.split_whitespace().nth(4)?;
    field.trim_end_matches('%').parse().ok()
}

/// Failed authentications in the recent past, from the system log.
///
/// Returns zero rather than an error when the log is unreadable: a watcher
/// that cannot see is not the same as a machine under attack, and reporting
/// the former as the latter is exactly the noise this module avoids.
pub fn recent_auth_failures(window: Duration) -> u32 {
    let minutes = window.as_secs().div_ceil(60).max(1);
    let output = Command::new("/usr/bin/log")
        .args([
            "show",
            "--last",
            &format!("{minutes}m"),
            "--predicate",
            "eventMessage CONTAINS 'Failed' AND eventMessage CONTAINS 'authentication'",
            "--style",
            "compact",
        ])
        .output();
    match output {
        Ok(output) => String::from_utf8_lossy(&output.stdout).lines().count() as u32,
        Err(_) => 0,
    }
}

/// Days until each signing identity expires.
pub fn certificate_days_left() -> Vec<(String, i64)> {
    let Ok(output) = Command::new("/usr/bin/security")
        .args(["find-identity", "-v", "-p", "codesigning"])
        .output()
    else {
        return Vec::new();
    };
    let listing = String::from_utf8_lossy(&output.stdout);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default();

    listing
        .lines()
        .filter_map(|line| {
            let name = line.split('"').nth(1)?;
            let expiry = certificate_expiry_seconds(name)?;
            Some((name.to_string(), (expiry - now) / 86_400))
        })
        .collect()
}

fn certificate_expiry_seconds(name: &str) -> Option<i64> {
    let output = Command::new("/usr/bin/security")
        .args(["find-certificate", "-c", name, "-p"])
        .output()
        .ok()?;
    let mut openssl = Command::new("/usr/bin/openssl")
        .args(["x509", "-noout", "-enddate"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .ok()?;
    use std::io::Write;
    openssl.stdin.as_mut()?.write_all(&output.stdout).ok()?;
    let parsed = openssl.wait_with_output().ok()?;
    let text = String::from_utf8_lossy(&parsed.stdout);
    let date = text.trim().strip_prefix("notAfter=")?;
    let seconds = Command::new("/bin/date")
        .args(["-j", "-f", "%b %e %T %Y %Z", date, "+%s"])
        .output()
        .ok()?;
    String::from_utf8_lossy(&seconds.stdout).trim().parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot_with(agents: &[&str]) -> MachineSnapshot {
        MachineSnapshot {
            launch_agents: agents.iter().map(|a| (*a).to_string()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn a_new_login_item_is_worth_saying() {
        let before = snapshot_with(&["/a.plist"]);
        let after = snapshot_with(&["/a.plist", "/evil.plist"]);
        let found = notice(&before, &after, 0, &[], MachineThresholds::default(), 0);
        assert_eq!(
            found,
            vec![MachineNotice::NewLaunchAgent {
                path: "/evil.plist".into()
            }]
        );
    }

    #[test]
    fn the_first_look_does_not_announce_the_whole_machine() {
        // Every login item is "new" the first time. Reporting them all would
        // be both wrong and the loudest possible introduction.
        let found = notice(
            &MachineSnapshot::default(),
            &snapshot_with(&["/a.plist", "/b.plist"]),
            0,
            &[],
            MachineThresholds::default(),
            0,
        );
        assert!(found.is_empty());
    }

    #[test]
    fn a_removed_login_item_is_not_an_incident() {
        let before = snapshot_with(&["/a.plist", "/b.plist"]);
        let after = snapshot_with(&["/a.plist"]);
        assert!(notice(&before, &after, 0, &[], MachineThresholds::default(), 0).is_empty());
    }

    #[test]
    fn a_handful_of_failed_logins_is_a_typo_and_stays_quiet() {
        let quiet = snapshot_with(&["/a.plist"]);
        assert!(notice(&quiet, &quiet, 3, &[], MachineThresholds::default(), 0).is_empty());
        let loud = notice(&quiet, &quiet, 47, &[], MachineThresholds::default(), 0);
        assert_eq!(
            loud,
            vec![MachineNotice::RepeatedAuthFailures {
                attempts: 47,
                minutes: 10
            }]
        );
    }

    #[test]
    fn the_disk_warning_fires_on_the_crossing_and_not_every_tick() {
        let thresholds = MachineThresholds::default();
        let below = MachineSnapshot {
            percent_used: Some(80),
            ..Default::default()
        };
        let above = MachineSnapshot {
            percent_used: Some(94),
            ..Default::default()
        };

        assert_eq!(
            notice(&below, &above, 0, &[], thresholds, 0),
            vec![MachineNotice::DiskNearlyFull { percent_used: 94 }]
        );
        // Still full a tick later — already said, so nothing.
        assert!(notice(&above, &above, 0, &[], thresholds, 0).is_empty());
    }

    #[test]
    fn an_expiring_certificate_is_flagged_with_room_to_renew() {
        let quiet = snapshot_with(&["/a.plist"]);
        let certificates = [("Eevee Dev".to_string(), 11_i64)];
        assert_eq!(
            notice(
                &quiet,
                &quiet,
                0,
                &certificates,
                MachineThresholds::default(),
                0
            ),
            vec![MachineNotice::CertificateExpiring {
                name: "Eevee Dev".into(),
                days_left: 11
            }]
        );
        // A year out is not news.
        let distant = [("Eevee Dev".to_string(), 300_i64)];
        assert!(notice(&quiet, &quiet, 0, &distant, MachineThresholds::default(), 0).is_empty());
    }

    #[test]
    fn an_edited_shell_profile_is_worth_one_sentence() {
        let before = MachineSnapshot {
            startup_file_mtimes: vec![("/Users/x/.zshrc".into(), 100)],
            ..Default::default()
        };
        let after = MachineSnapshot {
            startup_file_mtimes: vec![("/Users/x/.zshrc".into(), 200)],
            ..Default::default()
        };
        assert_eq!(
            notice(&before, &after, 0, &[], MachineThresholds::default(), 0),
            vec![MachineNotice::StartupFileChanged {
                path: "/Users/x/.zshrc".into()
            }]
        );
    }

    #[test]
    fn only_an_intruder_or_a_full_disk_wakes_him() {
        assert!(
            MachineNotice::RepeatedAuthFailures {
                attempts: 40,
                minutes: 10
            }
            .interrupts_quiet_hours()
        );
        assert!(MachineNotice::DiskNearlyFull { percent_used: 96 }.interrupts_quiet_hours());
        assert!(
            !MachineNotice::CertificateExpiring {
                name: "Eevee Dev".into(),
                days_left: 3
            }
            .interrupts_quiet_hours()
        );
        assert!(
            !MachineNotice::NewLaunchAgent {
                path: "/x.plist".into()
            }
            .interrupts_quiet_hours()
        );
    }

    #[test]
    fn two_things_can_matter_at_once() {
        // A work snapshot returns the first notice; a machine can genuinely
        // have two problems, and reporting one would hide the other.
        let before = snapshot_with(&["/a.plist"]);
        let after = MachineSnapshot {
            launch_agents: ["/a.plist", "/new.plist"]
                .iter()
                .map(|a| (*a).to_string())
                .collect(),
            percent_used: Some(95),
            ..Default::default()
        };
        let found = notice(&before, &after, 30, &[], MachineThresholds::default(), 0);
        assert_eq!(
            found.len(),
            3,
            "login item, disk, and auth failures: {found:?}"
        );
    }
}
