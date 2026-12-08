use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use eevee_domains::VaultEvent;
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, Eq, PartialEq)]
struct FileStamp {
    modified_at_unix_ms: u64,
    length: u64,
    digest: String,
}

/// Incremental Markdown watcher for one configured Obsidian vault.
///
/// The watcher retains only metadata and a digest. Markdown is read only for a
/// file that appeared or materially changed, and raw note contents travel in a
/// bounded event directly to the parser. A scan never rebuilds the whole
/// index; it emits only appeared, changed, moved, and deleted note events.
pub struct ObsidianVaultWatcher {
    root: PathBuf,
    known: BTreeMap<PathBuf, FileStamp>,
}

impl ObsidianVaultWatcher {
    pub fn new(root: impl AsRef<Path>) -> Result<Self, String> {
        let root = root
            .as_ref()
            .canonicalize()
            .map_err(|error| format!("Could not resolve Obsidian vault: {error}"))?;
        if !root.is_dir() {
            return Err("Obsidian vault path is not a directory".into());
        }
        Ok(Self {
            root,
            known: BTreeMap::new(),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn scan_once(&mut self) -> Result<Vec<VaultEvent>, String> {
        let paths = markdown_paths(&self.root)?;
        let mut current = BTreeMap::new();
        let mut contents = BTreeMap::new();
        for path in paths {
            let markdown = fs::read_to_string(&path)
                .map_err(|error| format!("Could not read '{}': {error}", path.display()))?;
            let metadata = fs::metadata(&path)
                .map_err(|error| format!("Could not inspect '{}': {error}", path.display()))?;
            let relative = path
                .strip_prefix(&self.root)
                .map_err(|_| "Obsidian note escaped the configured vault".to_string())?
                .to_path_buf();
            let stamp = FileStamp {
                modified_at_unix_ms: modified_at_unix_ms(&metadata),
                length: metadata.len(),
                digest: format!("sha256:{:x}", Sha256::digest(markdown.as_bytes())),
            };
            contents.insert(relative.clone(), markdown);
            current.insert(relative, stamp);
        }

        let appeared: BTreeSet<PathBuf> = current
            .keys()
            .filter(|path| !self.known.contains_key(*path))
            .cloned()
            .collect();
        let deleted: BTreeSet<PathBuf> = self
            .known
            .keys()
            .filter(|path| !current.contains_key(*path))
            .cloned()
            .collect();
        let mut paired_appeared = BTreeSet::new();
        let mut paired_deleted = BTreeSet::new();
        let mut events = Vec::new();

        // A rename on macOS is often delivered as delete+create. Pair only a
        // unique digest match; ambiguity remains two honest events rather than
        // guessing which note moved where.
        for old_path in &deleted {
            let Some(old_stamp) = self.known.get(old_path) else {
                continue;
            };
            let matches: Vec<_> = appeared
                .iter()
                .filter(|new_path| {
                    current
                        .get(*new_path)
                        .is_some_and(|stamp| stamp.digest == old_stamp.digest)
                })
                .collect();
            if matches.len() != 1 {
                continue;
            }
            let new_path = matches[0];
            if paired_appeared.contains(new_path) {
                continue;
            }
            let stamp = &current[new_path];
            events.push(VaultEvent::Moved {
                old_path: path_string(old_path),
                new_path: path_string(new_path),
                markdown: contents[new_path].clone(),
                modified_at_unix_ms: stamp.modified_at_unix_ms,
            });
            paired_deleted.insert(old_path.clone());
            paired_appeared.insert((*new_path).clone());
        }

        for path in appeared.difference(&paired_appeared) {
            let stamp = &current[path];
            events.push(VaultEvent::Appeared {
                path: path_string(path),
                markdown: contents[path].clone(),
                modified_at_unix_ms: stamp.modified_at_unix_ms,
            });
        }
        for path in current.keys().filter(|path| self.known.contains_key(*path)) {
            let before = &self.known[path];
            let after = &current[path];
            if before.digest != after.digest {
                events.push(VaultEvent::Changed {
                    path: path_string(path),
                    markdown: contents[path].clone(),
                    modified_at_unix_ms: after.modified_at_unix_ms,
                });
            }
        }
        let observed_at_unix_ms = now_unix_ms();
        for path in deleted.difference(&paired_deleted) {
            events.push(VaultEvent::Deleted {
                path: path_string(path),
                observed_at_unix_ms,
            });
        }
        self.known = current;
        Ok(events)
    }

    pub fn spawn(mut self, poll_interval: Duration) -> Result<ObsidianWatcherHandle, String> {
        if poll_interval < Duration::from_millis(100) {
            return Err("Obsidian watcher interval must be at least 100ms".into());
        }
        let (event_sender, event_receiver) = mpsc::channel();
        let (stop_sender, stop_receiver) = mpsc::channel();
        let join = thread::Builder::new()
            .name("eevee-obsidian-watcher".into())
            .spawn(move || {
                loop {
                    match self.scan_once() {
                        Ok(events) => {
                            for event in events {
                                if event_sender.send(Ok(event)).is_err() {
                                    return;
                                }
                            }
                        }
                        Err(error) => {
                            if event_sender.send(Err(error)).is_err() {
                                return;
                            }
                        }
                    }
                    if stop_receiver.recv_timeout(poll_interval).is_ok() {
                        return;
                    }
                }
            })
            .map_err(|error| format!("Could not start Obsidian watcher: {error}"))?;
        Ok(ObsidianWatcherHandle {
            receiver: event_receiver,
            stop_sender,
            join: Some(join),
        })
    }
}

pub struct ObsidianWatcherHandle {
    receiver: Receiver<Result<VaultEvent, String>>,
    stop_sender: Sender<()>,
    join: Option<JoinHandle<()>>,
}

impl ObsidianWatcherHandle {
    pub fn drain(&self) -> Vec<Result<VaultEvent, String>> {
        self.receiver.try_iter().collect()
    }

    pub fn shutdown(mut self) {
        let _ = self.stop_sender.send(());
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for ObsidianWatcherHandle {
    fn drop(&mut self) {
        let _ = self.stop_sender.send(());
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn markdown_paths(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut found = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory)
            .map_err(|error| format!("Could not scan '{}': {error}", directory.display()))?
        {
            let entry = entry.map_err(|error| error.to_string())?;
            let file_type = entry.file_type().map_err(|error| error.to_string())?;
            if file_type.is_symlink() {
                continue;
            }
            let path = entry.path();
            if file_type.is_dir() {
                if entry.file_name() != ".obsidian" && entry.file_name() != ".trash" {
                    pending.push(path);
                }
            } else if file_type.is_file()
                && path.extension().and_then(|extension| extension.to_str()) == Some("md")
            {
                found.push(path);
            }
        }
    }
    found.sort();
    Ok(found)
}

fn modified_at_unix_ms(metadata: &fs::Metadata) -> u64 {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |duration| {
            duration.as_millis().min(u128::from(u64::MAX)) as u64
        })
}

fn path_string(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            duration.as_millis().min(u128::from(u64::MAX)) as u64
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incremental_scan_detects_create_change_move_and_delete() {
        let root = std::env::temp_dir().join(format!("eevee-obsidian-watcher-{}", now_unix_ms()));
        fs::create_dir_all(&root).unwrap();
        let first = root.join("first.md");
        fs::write(&first, "# First\nOne").unwrap();
        let mut watcher = ObsidianVaultWatcher::new(&root).unwrap();
        assert!(matches!(
            watcher.scan_once().unwrap().as_slice(),
            [VaultEvent::Appeared { .. }]
        ));
        fs::write(&first, "# First\nTwo").unwrap();
        assert!(matches!(
            watcher.scan_once().unwrap().as_slice(),
            [VaultEvent::Changed { .. }]
        ));
        let second = root.join("second.md");
        fs::rename(&first, &second).unwrap();
        assert!(matches!(
            watcher.scan_once().unwrap().as_slice(),
            [VaultEvent::Moved { .. }]
        ));
        fs::remove_file(&second).unwrap();
        assert!(matches!(
            watcher.scan_once().unwrap().as_slice(),
            [VaultEvent::Deleted { .. }]
        ));
        fs::remove_dir(&root).unwrap();
    }
}
