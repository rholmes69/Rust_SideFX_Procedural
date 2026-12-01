//! Autosave, crash recovery, numbered backups and the recent-files list.
//!
//! Each running ProcForge holds an exclusive lock on `session-<pid>.lock` and autosaves to
//! `autosave-<pid>.procforge`. On a clean exit both are deleted. At startup, an autosave whose
//! lock can be taken belongs to a session that crashed, so it is offered for recovery.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const INTERVAL: Duration = Duration::from_secs(120);
pub const BACKUPS: usize = 5;
pub const RECENT_MAX: usize = 10;

/// `%APPDATA%\ProcForge\autosave` (next to the settings file).
pub fn default_dir() -> PathBuf {
    crate::settings::path().parent().map(Path::to_path_buf).unwrap_or_else(std::env::temp_dir).join("autosave")
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct Meta {
    original: Option<String>,
    saved_at: u64,
}

pub struct Session {
    dir: PathBuf,
    pid: u32,
    lock: Option<File>,
    last_json: String,
    last_time: Instant,
}

impl Session {
    pub fn start(dir: PathBuf) -> std::io::Result<Session> {
        Self::start_as(dir, std::process::id())
    }

    fn start_as(dir: PathBuf, pid: u32) -> std::io::Result<Session> {
        fs::create_dir_all(&dir)?;
        let lock = File::create(dir.join(format!("session-{pid}.lock")))?;
        lock.lock()?;
        Ok(Session { dir, pid, lock: Some(lock), last_json: String::new(), last_time: Instant::now() })
    }

    pub fn network_path(&self) -> PathBuf {
        self.dir.join(format!("autosave-{}.procforge", self.pid))
    }

    fn meta_path(&self) -> PathBuf {
        self.dir.join(format!("autosave-{}.json", self.pid))
    }

    pub fn due(&self) -> bool {
        self.last_time.elapsed() >= INTERVAL
    }

    /// Writes the network if it changed since the last autosave. Returns true if it wrote.
    pub fn save(&mut self, json: &str, original: Option<&Path>) -> Result<bool, String> {
        self.last_time = Instant::now();
        if json == self.last_json {
            return Ok(false);
        }
        let meta = Meta { original: original.map(|p| p.display().to_string()), saved_at: now_secs() };
        crate::io::write_atomic(&self.network_path(), json.as_bytes()).map_err(|e| format!("autosave failed: {e}"))?;
        crate::io::write_atomic(&self.meta_path(), serde_json::to_string(&meta).unwrap_or_default().as_bytes()).map_err(|e| format!("autosave failed: {e}"))?;
        self.last_json = json.to_string();
        Ok(true)
    }

    /// Clean exit: nothing to recover next time.
    pub fn finish(mut self) {
        let _ = fs::remove_file(self.network_path());
        let _ = fs::remove_file(self.meta_path());
        if let Some(l) = self.lock.take() {
            let _ = l.unlock();
        }
        let _ = fs::remove_file(self.dir.join(format!("session-{}.lock", self.pid)));
    }
}

/// An autosave left behind by a session that didn't exit cleanly.
#[derive(Clone, Debug, PartialEq)]
pub struct Recovery {
    pub network: PathBuf,
    pub original: Option<PathBuf>,
    pub saved_at: u64,
    pub nodes: usize,
    pid: u32,
    dir: PathBuf,
}

impl Recovery {
    pub fn age_text(&self) -> String {
        let mins = now_secs().saturating_sub(self.saved_at) / 60;
        match mins {
            0 => "just now".into(),
            1..=59 => format!("{mins} min ago"),
            60..=2879 => format!("{} h ago", mins / 60),
            _ => format!("{} days ago", mins / 1440),
        }
    }

    pub fn title(&self) -> String {
        self.original.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "untitled".into())
    }

    pub fn discard(&self) {
        let _ = fs::remove_file(&self.network);
        let _ = fs::remove_file(self.dir.join(format!("autosave-{}.json", self.pid)));
        let _ = fs::remove_file(self.dir.join(format!("session-{}.lock", self.pid)));
    }
}

/// Autosaves from sessions that are no longer running, newest first.
pub fn find_recoverable(dir: &Path, own_pid: u32) -> Vec<Recovery> {
    let Ok(entries) = fs::read_dir(dir) else { return vec![] };
    let mut out = vec![];
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Some(pid) = name.strip_prefix("autosave-").and_then(|r| r.strip_suffix(".procforge")).and_then(|p| p.parse::<u32>().ok()) else { continue };
        if pid == own_pid {
            continue;
        }
        // still running? its lock is held
        let lock = dir.join(format!("session-{pid}.lock"));
        if let Ok(f) = File::options().read(true).write(true).open(&lock) {
            if f.try_lock().is_err() {
                continue;
            }
            let _ = f.unlock();
        }
        let Ok(g) = crate::document::load(&e.path()) else { continue };
        let meta: Meta = fs::read_to_string(dir.join(format!("autosave-{pid}.json"))).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        out.push(Recovery {
            network: e.path(),
            original: meta.original.map(PathBuf::from),
            saved_at: meta.saved_at,
            nodes: g.nodes.len(),
            pid,
            dir: dir.to_path_buf(),
        });
    }
    // locks of dead sessions that never autosaved are just litter
    if let Ok(entries) = fs::read_dir(dir) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let Some(pid) = name.strip_prefix("session-").and_then(|r| r.strip_suffix(".lock")).and_then(|p| p.parse::<u32>().ok()) else { continue };
            if pid == own_pid || dir.join(format!("autosave-{pid}.procforge")).exists() {
                continue;
            }
            let free = File::options().read(true).write(true).open(e.path()).map(|f| f.try_lock().is_ok()).unwrap_or(false);
            if free {
                let _ = fs::remove_file(e.path());
            }
        }
    }
    out.sort_by(|a, b| b.saved_at.cmp(&a.saved_at));
    out
}

fn backup_path(path: &Path, n: usize) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(format!(".bak{n}"));
    PathBuf::from(s)
}

/// Before overwriting `path`: name.bak1 is the previous version, up to name.bak5.
pub fn rotate_backups(path: &Path, keep: usize) -> std::io::Result<()> {
    if !path.exists() || keep == 0 {
        return Ok(());
    }
    let _ = fs::remove_file(backup_path(path, keep));
    for n in (1..keep).rev() {
        let from = backup_path(path, n);
        if from.exists() {
            fs::rename(&from, backup_path(path, n + 1))?;
        }
    }
    fs::copy(path, backup_path(path, 1))?;
    Ok(())
}

/// Moves `path` to the front of the recent list (no duplicates, at most RECENT_MAX).
pub fn push_recent(list: &mut Vec<String>, path: &str) {
    list.retain(|p| !p.eq_ignore_ascii_case(path));
    list.insert(0, path.to_string());
    list.truncate(RECENT_MAX);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("procforge_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn crashed_sessions_are_recoverable_running_ones_are_not() {
        let dir = temp("autosave");
        let json = crate::document::to_json(&crate::examples::twisted_tower());
        // a session that "crashed": its lock is released without cleaning up
        let mut crashed = Session::start_as(dir.clone(), 4_000_001).unwrap();
        assert!(crashed.save(&json, Some(Path::new("C:/work/tower.procforge"))).unwrap());
        assert!(!crashed.save(&json, None).unwrap(), "unchanged networks aren't rewritten");
        drop(crashed.lock.take());
        drop(crashed);
        // a session that is still running holds its lock
        let mut alive = Session::start_as(dir.clone(), 4_000_002).unwrap();
        alive.save(&json, None).unwrap();
        let found = find_recoverable(&dir, 4_000_003);
        assert_eq!(found.len(), 1, "{found:?}");
        let r = &found[0];
        assert_eq!(r.nodes, 4);
        assert_eq!(r.title(), "tower.procforge");
        assert_eq!(r.age_text(), "just now");
        r.discard();
        // an orphaned lock (crash before any autosave) is cleaned up
        fs::write(dir.join("session-4000009.lock"), b"").unwrap();
        assert!(find_recoverable(&dir, 4_000_003).is_empty());
        assert!(!dir.join("session-4000009.lock").exists());
        // a clean exit leaves nothing behind
        alive.finish();
        assert!(fs::read_dir(&dir).unwrap().next().is_none());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn backups_rotate_and_keep_five() {
        let dir = temp("backups");
        let p = dir.join("net.procforge");
        for i in 0..8 {
            rotate_backups(&p, BACKUPS).unwrap();
            fs::write(&p, format!("v{i}")).unwrap();
        }
        assert_eq!(fs::read_to_string(&p).unwrap(), "v7");
        assert_eq!(fs::read_to_string(backup_path(&p, 1)).unwrap(), "v6");
        assert_eq!(fs::read_to_string(backup_path(&p, 5)).unwrap(), "v2");
        assert!(!backup_path(&p, 6).exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn recent_list_dedupes_and_caps() {
        let mut l = vec![];
        for i in 0..12 {
            push_recent(&mut l, &format!("C:/n{i}.procforge"));
        }
        push_recent(&mut l, "c:/N5.procforge");
        assert_eq!(l.len(), RECENT_MAX);
        assert_eq!(l[0], "c:/N5.procforge");
        assert_eq!(l.iter().filter(|p| p.eq_ignore_ascii_case("C:/n5.procforge")).count(), 1);
    }
}
