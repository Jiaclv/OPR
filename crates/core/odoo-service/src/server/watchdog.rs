//! Port of `odoo/service/server.py` lines 117–205 (unit service-server): the
//! file-system watchers for autoreload and cache invalidation
//! (`FSWatcherBase`, `FSWatcherWatchdog`, `FSWatcherInotify`).
//!
//! The Python source picks a backend at import time: `inotify` on Linux,
//! the portable `watchdog` library otherwise. Neither is a dependency of
//! this port (the equivalent of both is the `notify` crate — not listed in
//! `crates/core/odoo-service/Cargo.toml`), so the classes keep their
//! structure and the monitoring itself stays pending; `start()` of the
//! module-level API follows the Python ImportError path instead (warn and
//! disable).

use std::path::Path;

// nothing from the odoo prelude is used here (the watchers are std-only);
// the import would warn

/// `FSWatcherBase`: the autoreload decision for one changed file.
pub struct FSWatcherBase;

impl FSWatcherBase {
    /// `handle_file(path)`: restart the server when a valid python file
    /// changed. Returns `Some(true)` when the server restarts, `None`
    /// otherwise.
    pub fn handle_file(&self, path: &str) -> Option<bool> {
        // if path.endswith('.py') and not os.path.basename(path).startswith('.~')
        if !is_watched_python_file(path) {
            return None;
        }
        let mut source = match std::fs::read(path) {
            Ok(source) => source,
            // except OSError: _logger.exception("autoreload: ... OSError for %s")
            Err(_) => {
                log::error!("autoreload: python code change detected, OSError for {}", path);
                return None;
            }
        };
        // with open(path, 'rb') as file: source = file.read() + b'\n'
        source.push(b'\n');
        let _ = source;
        // else: compile(source, path, 'exec') — the port has no python
        // compiler, and the autoreload restarts on a valid change
        todo!("TODO(port): service/server.py:127 compile(source, path, 'exec') validates the \
               changed python file: the port has no python compiler (autoreload watches the \
               python sources of the original tree)");
    }
}

/// The filter of `handle_file`: a python source that is not an editor
/// temporary file (`path.endswith('.py') and not basename.startswith('.~')`).
pub fn is_watched_python_file(path: &str) -> bool {
    let basename = Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    path.ends_with(".py") && !basename.starts_with(".~")
}

/// The event kinds `dispatch` reacts to (`FileCreatedEvent`,
/// `FileModifiedEvent`, `FileMovedEvent` of the watchdog library).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatchdogEventKind {
    /// `FileCreatedEvent`.
    Created,
    /// `FileModifiedEvent`.
    Modified,
    /// `FileMovedEvent`.
    Moved,
}

/// One file-system event, as `dispatch` sees it (the fields of the watchdog
/// library events the Python source reads).
pub struct WatchdogEvent {
    /// `event.is_directory`.
    pub is_directory: bool,
    /// `event.src_path`.
    pub src_path: String,
    /// `getattr(event, 'dest_path', '')` — `None` when the event has none.
    pub dest_path: Option<String>,
}

/// `FSWatcherWatchdog`: the autoreload watcher on the `watchdog` library
/// (the portable backend of the Python source).
pub struct FSWatcherWatchdog {
    base: FSWatcherBase,
    /// `self.observer` (a watchdog `Observer`): no observer until the
    /// `notify` crate is wired.
    #[allow(dead_code)]
    observer: Option<()>,
}

impl Default for FSWatcherWatchdog {
    fn default() -> Self {
        FSWatcherWatchdog::new()
    }
}

impl FSWatcherWatchdog {
    /// `__init__`: watch every addons path (`odoo.addons.__path__`) with a
    /// watchdog `Observer`.
    pub fn new() -> FSWatcherWatchdog {
        FSWatcherWatchdog { base: FSWatcherBase, observer: None }
    }

    /// `dispatch(event)`: handle the created / modified / moved file events.
    pub fn dispatch(&self, kind: WatchdogEventKind, event: &WatchdogEvent) -> Option<bool> {
        if matches!(
            kind,
            WatchdogEventKind::Created
                | WatchdogEventKind::Modified
                | WatchdogEventKind::Moved
        ) && !event.is_directory
        {
            // path = getattr(event, 'dest_path', '') or event.src_path
            let path = event
                .dest_path
                .clone()
                .filter(|path| !path.is_empty())
                .unwrap_or_else(|| event.src_path.clone());
            return self.base.handle_file(&path);
        }
        None
    }

    /// `start()`: run the observer.
    pub fn start(&mut self) {
        // self.observer = Observer(); for path in odoo.addons.__path__:
        //     _logger.info('Watching addons folder %s', path)
        //     self.observer.schedule(self, path, recursive=True)
        // _logger.info('AutoReload watcher running with watchdog')
        todo!("TODO(port): service/server.py:142 watchdog.Observer + odoo.addons.__path__ \
               (unit modules-graph): add the `notify` crate to odoo-service to wire it");
    }

    /// `stop()`: stop and join the observer.
    pub fn stop(&mut self) {
        // self.observer.stop(); self.observer.join()
        todo!("TODO(port): service/server.py:158 watchdog Observer.stop/join");
    }
}

/// `FSWatcherInotify`: the Linux inotify watcher (`inotify.adapters.
/// InotifyTrees` with `IN_MODIFY | IN_CREATE | IN_MOVED_TO`).
pub struct FSWatcherInotify {
    base: FSWatcherBase,
    /// `self.started`.
    pub started: bool,
    /// `self.watcher` (an `InotifyTrees`): no inotify handle until the
    /// `notify` crate is wired.
    #[allow(dead_code)]
    watcher: Option<()>,
}

impl Default for FSWatcherInotify {
    fn default() -> Self {
        FSWatcherInotify::new()
    }
}

impl FSWatcherInotify {
    /// `__init__`: watch every addons path (`odoo.addons.__path__`).
    pub fn new() -> FSWatcherInotify {
        FSWatcherInotify { base: FSWatcherBase, started: false, watcher: None }
    }

    /// `run()`: the event loop of the watcher thread — handle every file
    /// event, and walk the new directories recursively.
    pub fn run(&mut self) {
        // _logger.info('AutoReload watcher running with inotify')
        // dir_creation_events = {'IN_MOVED_TO', 'IN_CREATE'}
        // while self.started: for event in self.watcher.event_gen(...):
        //     ... self.handle_file(os.path.join(path, filename)) ...
        todo!("TODO(port): service/server.py:176 inotify.adapters.InotifyTrees.event_gen: the \
               inotify backend needs the `notify` crate (Linux)");
    }

    /// The directory-creation side of `run()`: a newly created directory is
    /// walked recursively (`os.walk`) and every file is handled.
    pub fn handle_new_directory(&self, full_path: &str) -> Option<bool> {
        let mut files = Vec::new();
        walk_files(Path::new(full_path), &mut files);
        for file in files {
            // for root, _, files in os.walk(full_path): for file in files:
            //     if self.handle_file(os.path.join(root, file)): return
            if self.base.handle_file(&file) == Some(true) {
                return Some(true);
            }
        }
        None
    }

    /// `start()`: run [`FSWatcherInotify::run`] on the watcher thread.
    pub fn start(&mut self) {
        // self.started = True; self.thread = threading.Thread(target=self.run)
        self.started = true;
        todo!("TODO(port): service/server.py:196 inotify watcher start: needs the inotify \
               backend (the `notify` crate) and the addons paths (unit modules-graph)");
    }

    /// `stop()`: stop the watcher thread and free the inotify watches.
    pub fn stop(&mut self) {
        // self.started = False; self.thread.join(); del self.watcher
        self.started = false;
        todo!("TODO(port): service/server.py:202 inotify watcher stop: needs the inotify \
               backend (the `notify` crate)");
    }
}

/// The files of a directory tree, in `os.walk` order (top-down).
fn walk_files(dir: &Path, files: &mut Vec<String>) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk_files(&path, files);
            } else {
                files.push(path.to_string_lossy().to_string());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watched_python_file_filter() {
        assert!(is_watched_python_file("models/res_partner.py"));
        assert!(is_watched_python_file("res_partner.py"));
        // the editor temporary files are skipped
        assert!(!is_watched_python_file(".~res_partner.py"));
        assert!(!is_watched_python_file("models/.~res_partner.py"));
        // anything that is not a .py file is skipped
        assert!(!is_watched_python_file("static/src/js/file.js"));
        assert!(!is_watched_python_file("data.xml"));
        // a file without a basename still ends with .py
        assert!(is_watched_python_file(".py"));
    }

    #[test]
    fn watchdog_dispatch_selects_the_events() {
        let watcher = FSWatcherWatchdog::new();
        // a directory event is ignored
        let dir_event = WatchdogEvent {
            is_directory: true,
            src_path: "addons/web".to_string(),
            dest_path: None,
        };
        assert_eq!(watcher.dispatch(WatchdogEventKind::Created, &dir_event), None);
        // a file event on a non-python file reaches handle_file, which skips it
        let text_file = WatchdogEvent {
            is_directory: false,
            src_path: "addons/web/README.md".to_string(),
            dest_path: None,
        };
        assert_eq!(watcher.dispatch(WatchdogEventKind::Modified, &text_file), None);
        // dest_path wins over src_path when it is set and non-empty
        let moved = WatchdogEvent {
            is_directory: false,
            src_path: "old.py".to_string(),
            dest_path: Some("new.md".to_string()),
        };
        assert_eq!(watcher.dispatch(WatchdogEventKind::Moved, &moved), None);
    }
}
