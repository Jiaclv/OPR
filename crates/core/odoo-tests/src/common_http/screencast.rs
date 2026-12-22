//! Port of `odoo/tests/common.py` L2395-2498 (unit: tests-http): `NoScreencast`
//! and `Screencaster`, the two page-screencast handlers of the browser.
//!
//! Python assigns either instance to `browser.screencaster` and calls it as
//! the `Page.screencastFrame` handler (`self.screencaster(**params)`), with
//! `start` / `__exit__` / `save` around the test. The port keeps the same
//! surface on the [`Screencast`] trait; the browser is passed to the methods
//! instead of being stored (the Python `self.browser` back-reference would
//! keep the browser alive in Rust — see the status file).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use odoo::prelude::*;

use crate::common::get_db_name;

use super::chrome::ChromeBrowser;
use super::encoding;

/// The `log` target of the Python module (`_logger`).
const TARGET: &str = "odoo.tests.common";

/// The screencast handler of a browser (`NoScreencast` or `Screencaster`).
pub trait Screencast: Send + Sync {
    /// `screencaster.start()`.
    fn start(&self, browser: &ChromeBrowser);
    /// `screencaster(sessionId, data, metadata)` — the `Page.screencastFrame`
    /// handler.
    fn call(&self, browser: &ChromeBrowser, session_id: &str, data: &str, metadata: &Value);
    /// `screencaster.__exit__` — the context-manager exit.
    fn exit(&self, browser: &ChromeBrowser);
    /// `screencaster.save()`.
    fn save(&self, browser: &ChromeBrowser);
}

/// `NoScreencast` (common.py:2395): everything is a no-op.
pub struct NoScreencast;

impl Screencast for NoScreencast {
    /// `NoScreencast.start`.
    fn start(&self, _browser: &ChromeBrowser) {}

    /// `NoScreencast.__call__`.
    fn call(&self, _browser: &ChromeBrowser, _session_id: &str, _data: &str, _metadata: &Value) {}

    /// `NoScreencast.__exit__`.
    fn exit(&self, _browser: &ChromeBrowser) {}

    /// `NoScreencast.save`.
    fn save(&self, _browser: &ChromeBrowser) {}
}

/// `Screencaster` (common.py:2412): records the screencast frames as png
/// files and, at `save`, encodes them into a video with ffmpeg.
pub struct Screencaster {
    /// `self.stopped`.
    stopped: AtomicBool,
    /// `self._logger` — the logging target (the browser's logger).
    logger_target: String,
    /// `self.directory` — `<directory>/<db>/screencasts` (the Python keeps
    /// it; only the derived `frames_dir` is used after the constructor).
    #[allow(dead_code)]
    directory: PathBuf,
    /// `self.frames_dir` — `<directory>/frames-<timestamp>`.
    frames_dir: PathBuf,
    /// `self.frames` — `{file_path, timestamp}` per recorded frame.
    frames: Mutex<Vec<Object>>,
}

impl Screencaster {
    /// `Screencaster.__init__(browser, directory)` (common.py:2413): the
    /// browser only provides the logger here (`browser._logger`).
    pub fn new(logger_target: &str, directory: &str) -> Screencaster {
        let directory = Path::new(directory)
            .join(get_db_name())
            .join("screencasts");
        // `ts = datetime.now()` — `frames-{ts:%Y%m%dT%H%M%S.%f}`
        let ts = chrono::Local::now().naive_local();
        let frames_dir = directory.join(format!("frames-{}", ts.format("%Y%m%dT%H%M%S%.6f")));
        std::fs::create_dir_all(&frames_dir)
            .map_err(|e| log::error!(target: logger_target, "could not create {}: {e}", frames_dir.display()))
            .ok();
        Screencaster {
            stopped: AtomicBool::new(false),
            logger_target: logger_target.to_string(),
            directory,
            frames_dir,
            frames: Mutex::new(Vec::new()),
        }
    }

    /// `Screencaster.start` (common.py:2423).
    fn start_cast(&self, browser: &ChromeBrowser) {
        log::info!(target: &self.logger_target, "Starting screencast");
        browser._websocket_send("Page.startScreencast", None, false);
    }

    /// `Screencaster.__call__` (common.py:2427).
    fn handle_frame(&self, browser: &ChromeBrowser, session_id: &str, data: &str, metadata: &Value) {
        browser._websocket_send("Page.screencastFrameAck", Some(v!({"sessionId": session_id})), false);
        if self.stopped.load(Ordering::SeqCst) {
            // if already stopped, drop the frames as we might have removed
            // the directory already
            return;
        }
        let count = self.frames.lock().unwrap_or_else(|p| p.into_inner()).len();
        let outfile = self.frames_dir.join(format!("frame_{count:05}.png"));
        // `outfile.write_bytes(binascii.a2b_base64(data.encode()))`
        let decoded = encoding::a2b_base64(data);
        if let Err(error) = std::fs::write(&outfile, &decoded) {
            if error.kind() == std::io::ErrorKind::NotFound {
                // `except FileNotFoundError: return`
                return;
            }
            log::error!(target: TARGET, "could not write {}: {error}", outfile.display());
            return;
        }
        self.frames
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(v!({
                "file_path": outfile.display().to_string(),
                "timestamp": metadata.get("timestamp").cloned().unwrap_or_else(|| null),
            })
            .as_object()
            .cloned()
            .unwrap_or_default());
    }

    /// `Screencaster.__exit__` (common.py:2445).
    fn exit_cast(&self, browser: &ChromeBrowser) {
        browser._websocket_send("Page.stopScreencast", None, false);
        self.stopped.store(true, Ordering::SeqCst);
        if self.frames_dir.is_dir() {
            // `shutil.rmtree(self.frames_dir, ignore_errors=True)`
            let _ = std::fs::remove_dir_all(&self.frames_dir);
        }
    }

    /// The concat script of `Screencaster.save` (common.py:2463-2475): the
    /// frame list with their durations, written next to the frames.
    fn write_concat_script(&self, frames: &[Object]) -> OdooResult<PathBuf> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        let mut duration = 1.0 / 24.0;
        let concat_script_path = self.frames_dir.with_extension("txt");
        let mut content = String::new();
        for (index, frame) in frames.iter().enumerate() {
            let frame_file_path = frame.get("file_path").map(Value::to_string).unwrap_or_default();
            // `if f['timestamp'] is not None: end_time = next_frame['timestamp']
            //  if next_frame else t; duration = end_time - f['timestamp']`
            let timestamp = frame.get("timestamp").filter(|ts| !ts.is_null());
            if let Some(timestamp) = timestamp.and_then(Value::as_f64) {
                let end_time = frames
                    .get(index + 1)
                    .and_then(|next_frame| next_frame.get("timestamp"))
                    .filter(|ts| !ts.is_null())
                    .and_then(Value::as_f64)
                    .unwrap_or(now);
                duration = end_time - timestamp;
            }
            content.push_str(&format!("file '{frame_file_path}'\nduration {duration}\n"));
        }
        // `concat_file.write(f"file '{frame_file_path}'")  # needed by the
        //  concat plugin` — the last frame path, repeated
        if let Some(last) = frames.last() {
            let frame_file_path = last.get("file_path").map(Value::to_string).unwrap_or_default();
            content.push_str(&format!("file '{frame_file_path}'"));
        }
        std::fs::write(&concat_script_path, content)
            .map_err(|e| OdooError::internal(format!("could not write {concat_script_path:?}: {e}")))?;
        Ok(concat_script_path)
    }

    /// `Screencaster.save` (common.py:2451).
    fn save_cast(&self, browser: &ChromeBrowser) {
        if self.stopped.load(Ordering::SeqCst) {
            return;
        }
        browser._websocket_send("Page.stopScreencast", None, false);
        // Wait for frames just in case, ideally we'd wait for the Browse.close
        // event or something but that doesn't exist.
        std::thread::sleep(std::time::Duration::from_secs(5));
        self.stopped.store(true, Ordering::SeqCst);
        let frames: Vec<Object> = {
            let mut stored = self.frames.lock().unwrap_or_else(|p| p.into_inner());
            std::mem::take(&mut *stored)
        };
        if frames.is_empty() {
            // `self._logger.debug('No screencast frames to encode')`
            log::debug!(target: &self.logger_target, "No screencast frames to encode");
            return;
        }

        let concat_script_path = match self.write_concat_script(&frames) {
            Ok(path) => path,
            Err(error) => {
                log::error!(target: &self.logger_target, "{error}");
                return;
            }
        };

        // `try: ffmpeg_path = find_in_path('ffmpeg') except IOError: ...`
        let ffmpeg_path = match odoo_tools::misc::find_in_path("ffmpeg") {
            Ok(path) => path,
            Err(_) => {
                log::info!(target: &self.logger_target, "Screencast frames in: {}", self.frames_dir.display());
                return;
            }
        };

        let outfile = self.frames_dir.with_extension("mp4");
        let output = std::process::Command::new(ffmpeg_path)
            .args([
                "-y",
                "-loglevel",
                "warning",
                "-f",
                "concat",
                "-safe",
                "0",
                "-i",
            ])
            .arg(&concat_script_path)
            .args([
                "-vf",
                "pad=ceil(iw/2)*2:ceil(ih/2)*2",
                "-c:v",
                "libx265",
                "-x265-params",
                "lossless=1",
            ])
            .arg(&outfile)
            .output();
        match output {
            Ok(output) if output.status.success() => {
                // `concat_script_path.unlink(); shutil.rmtree(..., ignore_errors=True)`
                let _ = std::fs::remove_file(&concat_script_path);
                let _ = std::fs::remove_dir_all(&self.frames_dir);
                log::info!(target: &self.logger_target, "Screencast in: {}", outfile.display());
            }
            Ok(_) => {
                // `except subprocess.CalledProcessError`
                log::error!(
                    target: &self.logger_target,
                    "Failed to encode screencast, screencast frames in {}",
                    self.frames_dir.display()
                );
            }
            Err(error) => {
                log::error!(
                    target: &self.logger_target,
                    "Failed to encode screencast, screencast frames in {}: {error}",
                    self.frames_dir.display()
                );
            }
        }
    }
}

impl Screencast for Screencaster {
    fn start(&self, browser: &ChromeBrowser) {
        self.start_cast(browser);
    }

    fn call(&self, browser: &ChromeBrowser, session_id: &str, data: &str, metadata: &Value) {
        self.handle_frame(browser, session_id, data, metadata);
    }

    fn exit(&self, browser: &ChromeBrowser) {
        self.exit_cast(browser);
    }

    fn save(&self, browser: &ChromeBrowser) {
        self.save_cast(browser);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::common_http::chrome::{WsError, WsSocket};
    use std::sync::Arc;

    /// A `websocket.WebSocket` stand-in for the tests: records the sent
    /// payloads, replays queued incoming messages, then reports a closed
    /// connection.
    #[derive(Clone)]
    pub(crate) struct RecordingSocket {
        sent: Arc<Mutex<Vec<String>>>,
        incoming: Arc<Mutex<Vec<String>>>,
        closed: Arc<AtomicBool>,
    }

    impl RecordingSocket {
        pub(crate) fn new() -> RecordingSocket {
            RecordingSocket {
                sent: Arc::new(Mutex::new(Vec::new())),
                incoming: Arc::new(Mutex::new(Vec::new())),
                closed: Arc::new(AtomicBool::new(false)),
            }
        }

        /// Queue a message the next `recv` returns.
        pub(crate) fn queue(&self, message: &str) {
            self.incoming
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .push(message.to_string());
        }

        /// The payloads `send` recorded so far.
        pub(crate) fn sent(&self) -> Vec<String> {
            self.sent.lock().unwrap_or_else(|p| p.into_inner()).clone()
        }
    }

    impl WsSocket for RecordingSocket {
        fn send(&self, payload: &str) -> Result<(), WsError> {
            self.sent
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .push(payload.to_string());
            Ok(())
        }

        fn recv(&self) -> Result<Option<String>, WsError> {
            let mut incoming = self.incoming.lock().unwrap_or_else(|p| p.into_inner());
            if !incoming.is_empty() {
                return Ok(Some(incoming.remove(0)));
            }
            if self.closed.load(Ordering::SeqCst) {
                Err(WsError::Closed)
            } else {
                Ok(None)
            }
        }

        fn connected(&self) -> bool {
            !self.closed.load(Ordering::SeqCst)
        }

        fn close(&self) {
            self.closed.store(true, Ordering::SeqCst);
        }
    }

    /// `close()` flips the socket to the closed state (the receive loop then
    /// reports the lost connection).
    #[test]
    fn test_recording_socket_round_trip() {
        let socket = RecordingSocket::new();
        socket.queue("hello");
        assert_eq!(socket.recv().unwrap().as_deref(), Some("hello"));
        // nothing queued: a timeout (Ok(None))
        assert_eq!(socket.recv().unwrap(), None);
        socket.close();
        assert!(matches!(socket.recv(), Err(WsError::Closed)));
        assert!(!socket.connected());
    }

    #[test]
    fn test_no_screencast_is_all_noops() {
        let browser = ChromeBrowser::for_test("test_http_noscreencast", "test successful", None);
        let screencast = NoScreencast;
        screencast.start(&browser);
        screencast.call(&browser, "S1", "aGk=", &v!({"timestamp": 1.0}));
        screencast.exit(&browser);
        screencast.save(&browser);
        // nothing was sent, nothing recorded
        assert!(browser.responses.lock().unwrap().is_empty());
    }

    fn screencaster(directory: &Path) -> Screencaster {
        // Screencaster::new derives the directory from get_db_name(); the
        // thread dbname stands in for the config (the tests run without a
        // configured database).
        crate::common::set_thread_dbname(Some("test_db".to_string()));
        Screencaster::new(TARGET, directory.display().to_string().as_str())
    }

    /// `Screencaster.__call__` writes the frames and acks them.
    #[test]
    fn test_screencaster_records_frames() {
        let root = std::env::temp_dir().join(format!("odoo_tests_sc_{}", encoding::uuid4_str()));
        let screencast = screencaster(&root);
        let socket = RecordingSocket::new();
        let recorder = socket.clone();
        let browser = ChromeBrowser::for_test(
            "test_http_screencast",
            "test successful",
            Some(Box::new(socket)),
        );
        screencast.start(&browser);
        screencast.call(
            &browser,
            "S1",
            &encoding::b64encode(b"png-data-1"),
            &v!({"timestamp": 10.0}),
        );
        screencast.call(
            &browser,
            "S1",
            &encoding::b64encode(b"png-data-2"),
            &v!({"timestamp": 10.5}),
        );
        // the frames are acked (`Page.screencastFrameAck`) and started
        let sent = recorder.sent();
        assert_eq!(sent.len(), 3);
        let payloads: Vec<serde_json::Value> = sent
            .iter()
            .map(|payload| serde_json::from_str(payload).unwrap())
            .collect();
        assert_eq!(payloads[0]["method"], "Page.startScreencast");
        assert_eq!(payloads[1]["method"], "Page.screencastFrameAck");
        assert_eq!(payloads[1]["params"]["sessionId"], "S1");
        assert_eq!(payloads[2]["method"], "Page.screencastFrameAck");
        // the png files exist under frames-*/ and the frames are recorded
        let frames = screencast.frames.lock().unwrap().clone();
        assert_eq!(frames.len(), 2);
        let first_path = frames[0].str("file_path").unwrap();
        assert!(first_path.ends_with("frame_00000.png"), "{first_path}");
        let second_path = frames[1].str("file_path").unwrap();
        assert!(second_path.ends_with("frame_00001.png"), "{second_path}");
        assert_eq!(std::fs::read(first_path).unwrap(), b"png-data-1");
        assert_eq!(std::fs::read(second_path).unwrap(), b"png-data-2");
        assert_eq!(frames[0].float("timestamp").unwrap(), 10.0);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The concat script: one `file`/`duration` pair per frame plus the
    /// repeated last one, the durations from the timestamps.
    #[test]
    fn test_screencaster_concat_script() {
        let root = std::env::temp_dir().join(format!("odoo_tests_sc_{}", encoding::uuid4_str()));
        let screencast = screencaster(&root);
        std::fs::create_dir_all(&screencast.frames_dir).unwrap();
        let frames = vec![
            v!({"file_path": "/tmp/frame_00000.png", "timestamp": Value::from(10.0)}),
            v!({"file_path": "/tmp/frame_00001.png", "timestamp": Value::from(10.5)}),
            v!({"file_path": "/tmp/frame_00002.png", "timestamp": null}),
        ]
        .into_iter()
        .map(|value| value.as_object().unwrap().clone())
        .collect::<Vec<_>>();
        let script = screencast.write_concat_script(&frames).unwrap();
        assert!(script.display().to_string().ends_with(".txt"), "{script:?}");
        let content = std::fs::read_to_string(&script).unwrap();
        let lines: Vec<&str> = content.lines().collect();
        assert_eq!(lines[0], "file '/tmp/frame_00000.png'");
        assert_eq!(lines[1], "duration 0.5");
        assert_eq!(lines[2], "file '/tmp/frame_00001.png'");
        // the second frame's duration ends at `now` (its next frame has no
        // timestamp — nondeterministic, only the shape is checked)
        assert!(lines[3].starts_with("duration 179"), "{}", lines[3]);
        assert_eq!(lines[4], "file '/tmp/frame_00002.png'");
        // the last frame has no timestamp: the duration is the one left from
        // the previous iteration (the Python variable persists)
        assert!(lines[5].starts_with("duration 179"), "{}", lines[5]);
        // the trailing `file` line the concat plugin needs
        assert_eq!(lines[6], "file '/tmp/frame_00002.png'");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A stopped screencaster drops the frames and skips everything.
    #[test]
    fn test_screencaster_stopped_drops_frames() {
        let root = std::env::temp_dir().join(format!("odoo_tests_sc_{}", encoding::uuid4_str()));
        let screencast = screencaster(&root);
        let socket = RecordingSocket::new();
        let recorder = socket.clone();
        let browser = ChromeBrowser::for_test(
            "test_http_sc_stopped",
            "test successful",
            Some(Box::new(socket)),
        );
        screencast.exit(&browser);
        screencast.call(&browser, "S1", &encoding::b64encode(b"x"), &v!({"timestamp": 1.0}));
        screencast.save(&browser);
        // the exit sent the stopScreencast and the call still acked (it
        // happens before the stop check), but no frame was recorded and
        // save returned immediately (already stopped — no third send)
        assert_eq!(recorder.sent().len(), 2);
        assert!(screencast.frames.lock().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
