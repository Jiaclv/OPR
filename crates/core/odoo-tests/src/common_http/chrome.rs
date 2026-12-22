//! Port of `odoo/tests/common.py` L1533-2393 (unit: tests-http):
//! `ChromeBrowserException`, `run`, `save_test_file` and `ChromeBrowser`, the
//! helper object to control a Chrome headless process.
//!
//! Python drives the Chrome DevTools protocol through a `websocket-client`
//! connection on a receiver thread, with `concurrent.futures.Future` handles
//! for the requests. The port keeps the same shapes: the [`WsSocket`] trait
//! stands for the websocket connection (its real implementation needs a
//! websocket crate the unit does not carry — see the status file), the
//! receiver is a spawned task and the futures are [`SettableFuture`]s.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use odoo::prelude::*;
use regex::Regex;

use crate::case::{skip_test, ClassCleanupFn};
use crate::common::helpers::{
    get_db_name, set_thread_dbname, BROWSER_WAIT, CHECK_BROWSER_ITERATIONS, CHECK_BROWSER_SLEEP,
    DISABLE_TIMEOUTS, HOST, IGNORED_MSGS,
};

use super::encoding;
use super::executable::_find_executable;
use super::screencast::{NoScreencast, Screencast, Screencaster};

/// The `log` target of the Python module (`_logger =
/// logging.getLogger(__name__)`); the browser logger is a child of it.
const TARGET: &str = "odoo.tests.common";

/// `ChromeBrowserException` (common.py:1533).
#[derive(Debug, Clone)]
pub struct ChromeBrowserException(pub String);

impl ChromeBrowserException {
    /// the message of the exception.
    pub fn message(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for ChromeBrowserException {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ChromeBrowserException {}

impl From<ChromeBrowserException> for OdooError {
    fn from(exception: ChromeBrowserException) -> OdooError {
        OdooError::internal(exception.0)
    }
}

/// `run(gen_func)` (common.py:1536): the trampoline driving the
/// generator-of-futures coroutines (`_get_heap`, `_check_form` of
/// `_handle_console`). The port runs the chained awaits as one spawned task
/// (the scheduling belongs to the tokio runtime — see the status file).
pub fn run<F>(task: F)
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    tokio::spawn(task);
}

/// The `logging` levels the file uses, plus Odoo's `RUNBOT` level (logged at
/// INFO in the port, like the other units decided).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
    /// `logging.DEBUG`.
    Debug,
    /// `logging.INFO`.
    Info,
    /// `logging.WARNING`.
    Warning,
    /// `logging.ERROR`.
    Error,
    /// `logging.RUNBOT` (logged at INFO).
    Runbot,
}

impl LogLevel {
    /// the `log` level the macros take (RUNBOT logs at INFO).
    pub fn to_level(self) -> log::Level {
        match self {
            LogLevel::Debug => log::Level::Debug,
            LogLevel::Info | LogLevel::Runbot => log::Level::Info,
            LogLevel::Warning => log::Level::Warn,
            LogLevel::Error => log::Level::Error,
        }
    }
}

/// Python's `%f` (microseconds, six digits) is chrono's `%6f`.
fn py_strftime_format(date_format: &str) -> String {
    date_format.replace("%f", "%6f")
}

/// `save_test_file` (common.py:1558): write a screenshot/log of a test under
/// `config['screenshots']/<db>/<directory>` and log its location.
pub fn save_test_file(
    test_name: &str,
    content: &[u8],
    prefix: &str,
    extension: &str,
    logger: &str,
    document_type: &str,
    date_format: &str,
    loglevel: LogLevel,
    directory: &str,
) -> OdooResult<()> {
    // `assert re.fullmatch(r'\w*_', prefix)` (and the two other asserts)
    static PREFIX_PATTERN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A\w*_\z").unwrap());
    static EXTENSION_PATTERN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A[a-z]+\z").unwrap());
    static NAME_PATTERN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A\w+\z").unwrap());
    if !PREFIX_PATTERN.is_match(prefix) {
        return Err(OdooError::internal(format!("invalid prefix {prefix:?}: must match \\w*_")));
    }
    if !EXTENSION_PATTERN.is_match(extension) {
        return Err(OdooError::internal(format!(
            "invalid extension {extension:?}: must match [a-z]+"
        )));
    }
    if !NAME_PATTERN.is_match(test_name) {
        return Err(OdooError::internal(format!(
            "invalid test_name {test_name:?}: must match \\w+"
        )));
    }

    // `now = datetime.now().strftime(date_format)`
    let now = chrono::Local::now()
        .naive_local()
        .format(&py_strftime_format(date_format))
        .to_string();
    // `dest = pathlib.Path(odoo.tools.config['screenshots']) / get_db_name() / directory`
    let mut dest = PathBuf::from(&odoo::config::config().screenshots);
    dest.push(get_db_name());
    if !directory.is_empty() {
        dest.push(directory);
    }
    std::fs::create_dir_all(&dest)
        .map_err(|e| OdooError::internal(format!("could not create {}: {e}", dest.display())))?;
    // `full_path = dest / f'{prefix}{now}_{test_name}.{extension}'`
    let full_path = dest.join(format!("{prefix}{now}_{test_name}.{extension}"));
    std::fs::write(&full_path, content)
        .map_err(|e| OdooError::internal(format!("could not write {}: {e}", full_path.display())))?;
    // `logger.log(loglevel, "%s in: %s", document_type, full_path)`
    let level = loglevel.to_level();
    log::log!(target: logger, level, "{} in: {}", document_type, full_path.display());
    Ok(())
}

/// The `--remote-debugging-port` value (`ChromeBrowser.remote_debugging_port`,
/// 0 by default — "9222, change it in a non-git-tracked file").
static REMOTE_DEBUGGING_PORT: AtomicI64 = AtomicI64::new(0);

/// Read the class attribute (a deployment may change it).
pub fn remote_debugging_port() -> i64 {
    REMOTE_DEBUGGING_PORT.load(Ordering::SeqCst)
}

/// Set the class attribute.
pub fn set_remote_debugging_port(port: i64) {
    REMOTE_DEBUGGING_PORT.store(port, Ordering::SeqCst);
}

/// A `concurrent.futures.Future` stand-in: the result of a devtools request,
/// set by the receiver task and awaited with a timeout by the requesters.
pub struct SettableFuture {
    state: Mutex<FutureState>,
    notify: tokio::sync::Notify,
}

enum FutureState {
    /// the future is still running (`STATE = PENDING`).
    Pending,
    /// `Future.cancel()` succeeded (`STATE = CANCELLED`).
    Cancelled,
    /// `Future.set_result` / `set_exception` (`STATE = FINISHED`).
    Done(Result<Value, ChromeBrowserException>),
}

/// How a pending operation ended (the `result()` outcomes).
#[derive(Debug)]
pub enum FutureOutcome {
    /// the future was cancelled (`CancelledError`).
    Cancelled,
    /// the wait timed out (`concurrent.futures.TimeoutError`).
    Timeout,
    /// the future finished with an exception (`exception()`).
    Failed(ChromeBrowserException),
}

/// The error `set_result` / `set_exception` raise on a settled future
/// (`concurrent.futures.InvalidStateError`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidStateError;

impl SettableFuture {
    /// `Future()`.
    pub fn new() -> Arc<SettableFuture> {
        Arc::new(SettableFuture {
            state: Mutex::new(FutureState::Pending),
            notify: tokio::sync::Notify::new(),
        })
    }

    /// `Future.set_result(result)`.
    pub fn set_result(&self, value: Value) -> Result<(), InvalidStateError> {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if matches!(*state, FutureState::Pending) {
            *state = FutureState::Done(Ok(value));
            drop(state);
            self.notify.notify_one();
            Ok(())
        } else {
            Err(InvalidStateError)
        }
    }

    /// `Future.set_exception(exception)`.
    pub fn set_exception(&self, exception: ChromeBrowserException) -> Result<(), InvalidStateError> {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if matches!(*state, FutureState::Pending) {
            *state = FutureState::Done(Err(exception));
            drop(state);
            self.notify.notify_one();
            Ok(())
        } else {
            Err(InvalidStateError)
        }
    }

    /// `Future.cancel()` — returns whether the future was cancelled.
    pub fn cancel(&self) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if matches!(*state, FutureState::Pending) {
            *state = FutureState::Cancelled;
            drop(state);
            self.notify.notify_one();
            true
        } else {
            false
        }
    }

    /// `Future.done()` — finished or cancelled.
    pub fn done(&self) -> bool {
        !matches!(*self.state.lock().unwrap_or_else(|p| p.into_inner()), FutureState::Pending)
    }

    /// `Future.cancelled()`.
    pub fn cancelled(&self) -> bool {
        matches!(*self.state.lock().unwrap_or_else(|p| p.into_inner()), FutureState::Cancelled)
    }

    /// The settled state snapshot (shared by `result` and its fast paths).
    fn snapshot(&self, state: &FutureState) -> Option<Result<Value, FutureOutcome>> {
        match state {
            FutureState::Pending => None,
            FutureState::Cancelled => Some(Err(FutureOutcome::Cancelled)),
            FutureState::Done(Ok(value)) => Some(Ok(value.clone())),
            FutureState::Done(Err(exception)) => Some(Err(FutureOutcome::Failed(exception.clone()))),
        }
    }

    /// `Future.result(timeout)` — the value, or how it ended. A cancelled
    /// future is the Cancelled outcome, a timed-out wait the Timeout one.
    pub async fn result(&self, timeout: Option<f64>) -> Result<Value, FutureOutcome> {
        let deadline = timeout.map(|t| Instant::now() + Duration::from_secs_f64(t));
        loop {
            {
                let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
                if let Some(outcome) = self.snapshot(&state) {
                    return outcome;
                }
            }
            let notified = self.notify.notified();
            tokio::pin!(notified);
            let wait_result = match deadline {
                Some(deadline) => {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    tokio::time::timeout(remaining, notified.as_mut()).await
                }
                None => Ok(notified.await),
            };
            if wait_result.is_err() {
                // re-check once: the setter may hold the permit already
                let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
                return self
                    .snapshot(&state)
                    .unwrap_or(Err(FutureOutcome::Timeout));
            }
        }
    }

    /// `Future.exception()` — the exception the future finished with, None
    /// when it finished with a result; Err for a cancelled future
    /// (CancelledError).
    pub async fn exception(&self) -> Result<Option<ChromeBrowserException>, ()> {
        match self.result(None).await {
            Ok(_) => Ok(None),
            Err(FutureOutcome::Failed(exception)) => Ok(Some(exception)),
            _ => Err(()),
        }
    }

    /// `concurrent.futures.wait(self._responses.values(), 10)` of
    /// `_ws_winddown`: wait for every future until done or the timeout
    /// elapsed.
    pub async fn wait_all(futures: Vec<Arc<SettableFuture>>, timeout: f64) {
        let deadline = Instant::now() + Duration::from_secs_f64(timeout);
        for future in futures {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return;
            }
            let _ = tokio::time::timeout(remaining, future.result(None)).await;
        }
    }
}

/// The websocket connection (`websocket.WebSocket`). The `settimeout(0.01)`
/// of the Python becomes the contract of [`WsSocket::recv`]: it returns
/// `Ok(None)` when nothing arrived within the (short) timeout.
pub trait WsSocket: Send + Sync + 'static {
    /// `ws.send(payload)`.
    fn send(&self, payload: &str) -> Result<(), WsError>;
    /// `ws.recv()` — `Ok(None)` on `WebSocketTimeoutException`.
    fn recv(&self) -> Result<Option<String>, WsError>;
    /// `ws.connected`.
    fn connected(&self) -> bool;
    /// `ws.close()`.
    fn close(&self);
}

/// The websocket errors the receive loop distinguishes.
#[derive(Debug, Clone)]
pub enum WsError {
    /// `websocket.WebSocketTimeoutException` — keep looping.
    Timeout,
    /// `websocket.WebSocketConnectionClosedException` /
    /// `ConnectionResetError` — the browser is gone.
    Closed,
    /// any other error — fatal when the socket is still connected.
    Other(String),
}

/// The text of a websocket error for the logs.
fn ws_error_text(error: &WsError) -> String {
    match error {
        WsError::Timeout => "timeout".to_string(),
        WsError::Closed => "connection closed".to_string(),
        WsError::Other(text) => text.clone(),
    }
}

/// The error type of the devtools calls: the Python raises `TimeoutError`,
/// `CancelledError` or re-raises the `ChromeBrowserException` depending on
/// where the flow stopped.
#[derive(Debug, Clone)]
pub enum BrowserError {
    /// the future was cancelled (`CancelledError`).
    Cancelled,
    /// the request timed out (`TimeoutError(f'{method}({params or ""})')`).
    Timeout(String),
    /// the browser reported an error or the connection was lost.
    Browser(ChromeBrowserException),
}

impl std::fmt::Display for BrowserError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BrowserError::Cancelled => f.write_str("cancelled"),
            BrowserError::Timeout(message) => f.write_str(message),
            BrowserError::Browser(exception) => f.write_str(&exception.0),
        }
    }
}

impl From<FutureOutcome> for BrowserError {
    fn from(outcome: FutureOutcome) -> BrowserError {
        match outcome {
            FutureOutcome::Cancelled => BrowserError::Cancelled,
            FutureOutcome::Timeout => BrowserError::Timeout("timed out".to_string()),
            FutureOutcome::Failed(exception) => BrowserError::Browser(exception),
        }
    }
}

impl From<BrowserError> for OdooError {
    /// the one error type of the port carries the message; a cancelled or
    /// timed-out request becomes an internal error.
    fn from(error: BrowserError) -> OdooError {
        match error {
            BrowserError::Browser(exception) => exception.into(),
            other => OdooError::internal(other.to_string()),
        }
    }
}

/// `Callable[[str], bool]` — the `error_checker` of `_wait_code_ok`.
pub type ErrorChecker = Box<dyn Fn(&str) -> bool + Send + Sync>;

/// One entry of the `cleanup` `ExitStack` (the same shape as the class
/// cleanups of `case.rs`).
pub type CleanupFn = ClassCleanupFn;

/// The `contextlib.ExitStack` of `ChromeBrowser.__init__`: the cleanups run
/// last-in first-out at [`ExitStack::close`]; the first error is returned
/// after all of them ran (the Python unwinding order).
#[derive(Default)]
pub struct ExitStack {
    callbacks: Vec<CleanupFn>,
}

impl ExitStack {
    /// `ExitStack()`.
    pub fn new() -> ExitStack {
        ExitStack { callbacks: Vec::new() }
    }

    /// `ExitStack.callback(callback, *args, **kwargs)`.
    pub fn callback(
        &mut self,
        callback: impl FnOnce() -> std::pin::Pin<Box<dyn std::future::Future<Output = OdooResult<()>> + Send>>
            + Send
            + 'static,
    ) {
        self.callbacks.push(Box::new(callback));
    }

    /// `ExitStack.close()` — run the callbacks LIFO.
    pub async fn close(&mut self) -> OdooResult<()> {
        let mut result = Ok(());
        while let Some(callback) = self.callbacks.pop() {
            if let Err(error) = callback().await {
                if result.is_ok() {
                    result = Err(error);
                }
            }
        }
        result
    }
}

/// The mutable state of the browser, shared with the receiver task (the
/// Python shares the object with its receiver thread).
pub struct BrowserState {
    /// `self.cleanup`.
    pub cleanup: Mutex<ExitStack>,
    /// `self.throttling_factor`.
    pub throttling_factor: Mutex<i64>,
    /// `self._logger` — the logging target (`module.Class.method`).
    pub logger_target: String,
    /// `self.test_case._testMethodName`.
    pub test_method_name: &'static str,
    /// `self.success_signal`.
    pub success_signal: String,
    /// `self.user_data_dir`.
    pub user_data_dir: PathBuf,
    /// `self.chrome_log_level`.
    pub chrome_log_level: Mutex<LogLevel>,
    /// `self.chrome` — the browser process (taken out by the cleanup).
    pub chrome: Mutex<Option<Child>>,
    /// `self.devtools_port`.
    pub devtools_port: Mutex<u16>,
    /// `self.ws` — deleted on a lost connection (`del self.ws`), so the
    /// `hasattr(self, 'ws')` checks become `None` checks.
    pub ws: Mutex<Option<Box<dyn WsSocket>>>,
    /// `self.screencaster`.
    pub screencaster: Mutex<Option<Box<dyn Screencast>>>,
    /// `self._request_id` (`itertools.count()`).
    pub request_id: AtomicU64,
    /// `self._result`.
    pub result: Arc<SettableFuture>,
    /// `self.error_checker`.
    pub error_checker: Mutex<Option<ErrorChecker>>,
    /// `self.had_failure`.
    pub had_failure: AtomicBool,
    /// `self._responses` — maps request_id to Futures.
    pub responses: Mutex<HashMap<u64, Arc<SettableFuture>>>,
    /// `self._frames` — maps frame ids to callbacks (`threading.Event.set`).
    pub frames: Mutex<HashMap<String, Arc<tokio::sync::Notify>>>,
}

/// `ChromeBrowser` (common.py:1581): helper object to control a Chrome
/// headless process. The port wraps the shared [`BrowserState`] in an `Arc`
/// (the Python object is shared with its receiver thread).
#[derive(Clone)]
pub struct ChromeBrowser(pub Arc<BrowserState>);

impl std::ops::Deref for ChromeBrowser {
    type Target = BrowserState;

    fn deref(&self) -> &BrowserState {
        &self.0
    }
}

impl ChromeBrowser {
    /// `ChromeBrowser.__init__` (common.py:1585). The `browser_size` of the
    /// case is rewritten in place (`'x' -> ','`) like the Python does.
    ///
    /// The Python skips the test (`unittest.SkipTest`) when the
    /// `websocket-client` module is not installed; the port's websocket is
    /// the [`WsSocket`] seam — the real connection is made in
    /// [`ChromeBrowser::_open_websocket`].
    pub async fn new(
        test_case: &mut super::http_case::HttpCase,
        success_signal: &str,
        headless: bool,
        debug: Option<String>,
    ) -> OdooResult<ChromeBrowser> {
        let logger_target = test_case
            .logger_target
            .clone()
            .ok_or_else(|| OdooError::internal("the HttpCase has no logger yet (call set_up first)"))?;
        let test_method_name = test_case.txn.base.case.test_method_name;
        let user_data_dir = temp_directory("_chrome_odoo");
        let mut cleanup = ExitStack::new();
        {
            // the `TemporaryDirectory` cleanup and the profile log
            let dir = user_data_dir.clone();
            cleanup.callback(move || {
                Box::pin(async move {
                    let _ = std::fs::remove_dir_all(&dir);
                    Ok(())
                })
            });
            let target = logger_target.clone();
            let dir = user_data_dir.clone();
            cleanup.callback(move || {
                Box::pin(async move {
                    log::info!(target: &target, "Removing chrome user profile \"{}\"", dir.display());
                    Ok(())
                })
            });
        }
        // `self.chrome_log_level = logging.RUNBOT` + the chrome log cleanup
        {
            let method = test_method_name;
            let state_slot: Arc<Mutex<Option<ChromeBrowser>>> = Arc::new(Mutex::new(None));
            let reader = Arc::clone(&state_slot);
            cleanup.callback(move || {
                Box::pin(async move {
                    // `save_test_file(self.test_case._testMethodName,
                    //  self.read_log(), prefix='chrome_log_', ...)`
                    let browser = reader.lock().unwrap_or_else(|p| p.into_inner()).clone();
                    if let Some(browser) = browser {
                        let _ = save_test_file(
                            method,
                            &browser.read_log(),
                            "chrome_log_",
                            "txt",
                            &browser.0.logger_target,
                            "Chrome Log",
                            "%Y%m%d_%H%M%S_%f",
                            LogLevel::Runbot,
                            "chrome_logs",
                        );
                    }
                    Ok(())
                })
            });
            *state_slot.lock().unwrap_or_else(|p| p.into_inner()) = None;
        }

        // `test_case.browser_size = test_case.browser_size.replace('x', ',')`
        test_case.browser_size = test_case.browser_size.replace('x', ",");
        let browser_size = test_case.browser_size.clone();
        let touch_enabled = test_case.touch_enabled;

        let browser = ChromeBrowser(Arc::new(BrowserState {
            cleanup: Mutex::new(cleanup),
            throttling_factor: Mutex::new(1),
            logger_target,
            test_method_name,
            success_signal: success_signal.to_string(),
            user_data_dir: user_data_dir.clone(),
            chrome_log_level: Mutex::new(LogLevel::Runbot),
            chrome: Mutex::new(None),
            devtools_port: Mutex::new(0),
            ws: Mutex::new(None),
            screencaster: Mutex::new(None),
            request_id: AtomicU64::new(0),
            result: SettableFuture::new(),
            error_checker: Mutex::new(None),
            had_failure: AtomicBool::new(false),
            responses: Mutex::new(HashMap::new()),
            frames: Mutex::new(HashMap::new()),
        }));

        // `self.chrome, self.devtools_port = self.cleanup.enter_context(
        //     self._chrome_start(user_data_dir=..., touch_enabled=..., headless=..., debug=...))`
        let (chrome, devtools_port) = browser
            ._chrome_start(&user_data_dir, touch_enabled, headless, debug.as_deref())
            .await?;
        *browser.chrome.lock().unwrap_or_else(|p| p.into_inner()) = Some(chrome);
        *browser.devtools_port.lock().unwrap_or_else(|p| p.into_inner()) = devtools_port;
        {
            // the `finally` of `_chrome_start`: terminate the process
            let state = Arc::clone(&browser.0);
            browser.cleanup.lock().unwrap_or_else(|p| p.into_inner()).callback(move || {
                Box::pin(async move { terminate_chrome(&state).await })
            });
        }

        // `self.ws = self.cleanup.enter_context(self._open_websocket())`
        let ws = browser._open_websocket().await?;
        *browser.ws.lock().unwrap_or_else(|p| p.into_inner()) = Some(ws);
        {
            // the `finally` of `_open_websocket`: close the websocket
            let state = Arc::clone(&browser.0);
            browser.cleanup.lock().unwrap_or_else(|p| p.into_inner()).callback(move || {
                Box::pin(async move {
                    log::info!(target: TARGET, "Closing websocket connection");
                    if let Some(ws) = state.ws.lock().unwrap_or_else(|p| p.into_inner()).take() {
                        ws.close();
                    }
                    Ok(())
                })
            });
        }

        // `if scs := odoo.tools.config['screencasts']: ... else: NoScreencast()`
        let scs = odoo::config::config().screencasts.clone();
        let screencaster: Box<dyn Screencast> = if !scs.is_empty() {
            Box::new(Screencaster::new(&browser.0.logger_target, &scs))
        } else {
            Box::new(NoScreencast)
        };
        *browser.screencaster.lock().unwrap_or_else(|p| p.into_inner()) = Some(screencaster);
        {
            // the `__exit__` of the screencaster context manager
            let state = Arc::clone(&browser.0);
            browser.cleanup.lock().unwrap_or_else(|p| p.into_inner()).callback(move || {
                Box::pin(async move {
                    if let Some(screencaster) =
                        state.screencaster.lock().unwrap_or_else(|p| p.into_inner()).as_ref()
                    {
                        screencaster.exit(&ChromeBrowser(Arc::clone(&state)));
                    }
                    Ok(())
                })
            });
        }

        // `self._receiver = threading.Thread(target=self._receive, ...); start()`
        let receiver_state = Arc::clone(&browser.0);
        let dbname = get_db_name();
        let receiver = tokio::spawn(async move { ChromeBrowser(receiver_state).receive(dbname).await });
        // the thread is never joined; detach the task
        drop(receiver);

        // `self._logger.info('Enable chrome headless console log notification')`
        log::info!(target: &browser.0.logger_target, "Enable chrome headless console log notification");
        browser._websocket_send("Runtime.enable", None, false);
        browser._websocket_request("Fetch.enable", None, 10.0).await?;
        log::info!(target: &browser.0.logger_target, "Chrome headless enable page notifications");
        browser._websocket_send("Page.enable", None, false);
        browser._websocket_send(
            "Page.setDownloadBehavior",
            Some(v!({"behavior": "deny", "eventsEnabled": false})),
            false,
        );
        browser._websocket_send("Emulation.setFocusEmulationEnabled", Some(v!({"enabled": true})), false);
        let mut emulated_device = v!({
            "mobile": false,
            "width": null,
            "height": null,
            "deviceScaleFactor": 1,
        });
        // `emulated_device['width'], emulated_device['height'] =
        //  [int(size) for size in test_case.browser_size.split(",")]`
        let mut sizes = browser_size.split(',').map(|size| {
            size.trim()
                .parse::<i64>()
                .map_err(|_| OdooError::internal(format!("invalid browser_size {browser_size:?}")))
        });
        let width = sizes.next().transpose()?;
        let height = sizes.next().transpose()?;
        if let Some(device) = emulated_device.as_object_mut() {
            device.insert("width".to_string(), Value::from(width));
            device.insert("height".to_string(), Value::from(height));
        }
        browser
            ._websocket_request("Emulation.setDeviceMetricsOverride", Some(emulated_device), 10.0)
            .await?;

        // `self.cleanup.callback(self._ws_winddown)`
        {
            let state = Arc::clone(&browser.0);
            browser.cleanup.lock().unwrap_or_else(|p| p.into_inner()).callback(move || {
                Box::pin(async move { ChromeBrowser(state).ws_winddown().await })
            });
        }
        Ok(browser)
    }

    /// A browser state for the tests: no chrome process, no receiver (the
    /// test injects a mock socket and drives the handlers).
    #[cfg(test)]
    pub fn for_test(
        test_method_name: &'static str,
        success_signal: &str,
        ws: Option<Box<dyn WsSocket>>,
    ) -> ChromeBrowser {
        ChromeBrowser(Arc::new(BrowserState {
            cleanup: Mutex::new(ExitStack::new()),
            throttling_factor: Mutex::new(1),
            logger_target: TARGET.to_string(),
            test_method_name,
            success_signal: success_signal.to_string(),
            user_data_dir: temp_directory("_chrome_odoo_test"),
            chrome_log_level: Mutex::new(LogLevel::Runbot),
            chrome: Mutex::new(None),
            devtools_port: Mutex::new(0),
            ws: Mutex::new(ws),
            screencaster: Mutex::new(Some(Box::new(NoScreencast))),
            request_id: AtomicU64::new(0),
            result: SettableFuture::new(),
            error_checker: Mutex::new(None),
            had_failure: AtomicBool::new(false),
            responses: Mutex::new(HashMap::new()),
            frames: Mutex::new(HashMap::new()),
        }))
    }

    /// `ChromeBrowser._ws_winddown` (common.py:1679).
    pub async fn ws_winddown(&self) -> OdooResult<()> {
        let result: Result<(), BrowserError> = async {
            self._websocket_request("Page.stopLoading", None, 10.0).await?;
            self._websocket_request(
                "Runtime.evaluate",
                Some(v!({
                    "expression": "
            ('serviceWorker' in navigator) &&
                navigator.serviceWorker.getRegistrations().then(
                    registrations => Promise.all(registrations.map(r => r.unregister()))
                )
            ",
                    "awaitPromise": true,
                })),
                10.0,
            )
            .await?;
            // wait for the screenshot or whatever
            let pending: Vec<Arc<SettableFuture>> = {
                let responses = self.responses.lock().unwrap_or_else(|p| p.into_inner());
                responses.values().cloned().collect()
            };
            SettableFuture::wait_all(pending, 10.0).await;
            self.result.cancel();
            let pid = self.chrome.lock().unwrap_or_else(|p| p.into_inner()).as_ref().map(Child::id);
            log::info!(target: TARGET, "Closing chrome headless with pid {:?}", pid);
            // `try: Browser.close except CancelledError: ...`
            match self._websocket_request("Browser.close", None, 10.0).await {
                Err(BrowserError::Cancelled) => {
                    log::info!(target: TARGET, "Chrome closed the devtools connection without answering");
                }
                _ => {}
            }
            Ok(())
        }
        .await;
        match result {
            Ok(()) => Ok(()),
            Err(BrowserError::Browser(exception)) => {
                // `except ChromeBrowserException as e: _logger.runbot(...)`
                log::info!(target: TARGET, "WS error during browser shutdown: {exception}");
                *self.chrome_log_level.lock().unwrap_or_else(|p| p.into_inner()) = LogLevel::Runbot;
                Ok(())
            }
            Err(error) => {
                // `except Exception: _logger.warning("Error during browser shutdown")`
                log::warn!(target: TARGET, "Error during browser shutdown: {error}");
                *self.chrome_log_level.lock().unwrap_or_else(|p| p.into_inner()) = LogLevel::Runbot;
                Ok(())
            }
        }
    }

    /// `ChromeBrowser.throttle` (common.py:1710).
    pub async fn throttle(&self, factor: Option<i64>) -> OdooResult<()> {
        let Some(factor) = factor else {
            // `if not factor: return`
            return Ok(());
        };
        if !(1..=50).contains(&factor) {
            // `assert 1 <= factor <= 50  # arbitrary upper limit`
            return Err(OdooError::internal("the throttling factor must be between 1 and 50"));
        }
        *self.throttling_factor.lock().unwrap_or_else(|p| p.into_inner()) = factor;
        self._websocket_request("Emulation.setCPUThrottlingRate", Some(v!({"rate": factor})), 10.0)
            .await?;
        Ok(())
    }

    /// `ChromeBrowser.stop` (common.py:1718). (The `ExitStack` is taken out
    /// of its mutex for the await — a guard across an await point is not
    /// Send, the same shape as `terminate_chrome`.)
    pub async fn stop(&self) -> OdooResult<()> {
        let mut stack = std::mem::replace(
            &mut *self.cleanup.lock().unwrap_or_else(|p| p.into_inner()),
            ExitStack::new(),
        );
        let result = stack.close().await;
        *self.cleanup.lock().unwrap_or_else(|p| p.into_inner()) = stack;
        result
    }

    /// `ChromeBrowser.executable` (common.py:1722).
    pub fn executable(&self) -> OdooResult<String> {
        match _find_executable() {
            Ok(path) => Ok(path),
            Err(error) => {
                log::warn!(target: TARGET, "Chrome executable not found");
                Err(error)
            }
        }
    }

    /// `ChromeBrowser._spawn_chrome` (common.py:1729): spawn the process and
    /// wait for the devtools port file. The `_preexec` of the Python (the
    /// posix `RLIMIT_AS` unlimited) is not ported (see the status file).
    async fn _spawn_chrome(&self, cmd: &[String]) -> OdooResult<(Child, u16)> {
        let mut command = Command::new(&cmd[0]);
        command.args(&cmd[1..]).stderr(Stdio::null()).env("TMPDIR", &self.user_data_dir);
        let proc = command
            .spawn()
            .map_err(|error| OdooError::internal(format!("could not spawn chrome: {error}")))?;

        let port_file = Path::new(&self.user_data_dir).join("DevToolsActivePort");
        for _ in 0..CHECK_BROWSER_ITERATIONS {
            tokio::time::sleep(Duration::from_secs_f64(CHECK_BROWSER_SLEEP)).await;
            if let Ok(metadata) = std::fs::metadata(&port_file) {
                if metadata.len() >= 5 {
                    let content = std::fs::read_to_string(&port_file)
                        .map_err(|e| OdooError::internal(format!("could not read {port_file:?}: {e}")))?;
                    let port = content
                        .lines()
                        .next()
                        .unwrap_or_default()
                        .trim()
                        .parse::<u16>()
                        .map_err(|_| OdooError::internal("DevToolsActivePort does not hold a port"))?;
                    return Ok((proc, port));
                }
            }
        }

        // `if proc.poll() is None: proc.terminate(); proc.wait(5)`
        let mut proc = proc;
        if proc.try_wait().map_err(|e| OdooError::internal(e.to_string()))?.is_none() {
            // std has no terminate (SIGTERM); the port kills (see the status
            // file, Deviations)
            let _ = proc.kill();
            wait_with_timeout(&mut proc, 5).await;
        }
        log::warn!(
            target: TARGET,
            "Chrome headless failed to start:\n{}",
            String::from_utf8_lossy(&self.read_log())
        );
        if port_file.is_file() {
            let content = std::fs::read_to_string(&port_file).unwrap_or_default();
            log::warn!(target: TARGET, "DevToolsActivePort content: {content:?}");
        } else {
            log::warn!(target: TARGET, "DevToolsActivePort not found");
        }
        self.stop().await?;
        Err(skip_test(format!(
            "Failed to detect chrome devtools port after {BROWSER_WAIT:.1}s."
        )))
    }

    /// `ChromeBrowser._chrome_start` (common.py:1766): the context manager
    /// building the command line and spawning the process. The `finally`
    /// (the process-tree termination) is [`terminate_chrome`], registered as
    /// a cleanup by the caller.
    async fn _chrome_start(
        &self,
        user_data_dir: &Path,
        touch_enabled: bool,
        headless: bool,
        debug: Option<&str>,
    ) -> OdooResult<(Child, u16)> {
        let switches = chrome_switches(&user_data_dir.to_string_lossy(), touch_enabled, headless, debug)?;
        let executable = self.executable()?;
        let mut cmd = vec![executable];
        for (key, value) in &switches {
            // `'%s=%s' % (k, v) if v else k`
            if value.is_empty() {
                cmd.push(key.clone());
            } else {
                cmd.push(format!("{key}={value}"));
            }
        }
        // `url = 'about:blank'; cmd.append(url)`
        cmd.push("about:blank".to_string());
        let (proc, devtools_port) = match self._spawn_chrome(&cmd).await {
            Ok(pair) => pair,
            // `except OSError: raise unittest.SkipTest("%s not found" % cmd[0])`
            Err(error) if is_spawn_failure(&error) => {
                return Err(skip_test(format!("{} not found", cmd[0])));
            }
            Err(error) => return Err(error),
        };
        let pid = proc.id();
        log::info!(target: &self.logger_target, "Chrome pid: {pid}");
        log::info!(
            target: &self.logger_target,
            "Chrome headless temporary user profile dir: {}",
            self.user_data_dir.display()
        );
        Ok((proc, devtools_port))
    }

    /// `ChromeBrowser.read_log` (common.py:1869).
    pub fn read_log(&self) -> Vec<u8> {
        std::fs::read(Path::new(&self.user_data_dir).join("chrome_debug.log")).unwrap_or_default()
    }

    /// `ChromeBrowser._json_command` (common.py:1875): query the browser
    /// state over the devtools HTTP endpoint.
    ///
    /// Available commands: ``''`` (list of tabs with their id), ``list`` /
    /// ``json/`` (list tabs), ``new`` (open a new tab), ``activate/{id}``
    /// (activate a tab), ``close/{id}`` (close a tab), ``version`` (chrome
    /// and dev tools version), ``protocol`` (the full protocol).
    pub async fn _json_command(&self, command: &str, mut timeout: f64) -> OdooResult<Value> {
        let devtools_port = *self.devtools_port.lock().unwrap_or_else(|p| p.into_inner());
        let url = format!("http://{HOST}:{devtools_port}/json/{command}")
            .trim_end_matches('/')
            .to_string();
        log::info!(target: &self.logger_target, "Issuing json command {url}");
        let mut delay = 0.1;
        let mut tries: i64 = 0;
        let mut failure_info: Option<String> = None;
        let mut message: &str = "";
        while timeout > 0.0 {
            let crashed = self
                .chrome
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .as_mut()
                .map(|chrome| chrome.try_wait().map(|state| state.is_some()).unwrap_or(false))
                .unwrap_or(false);
            if crashed {
                message = "Chrome crashed at startup";
                break;
            }
            let client = reqwest::Client::new();
            match client.get(&url).timeout(Duration::from_secs(3)).send().await {
                Ok(response) if response.status().is_success() => {
                    let json: serde_json::Value =
                        response.json().await.map_err(|e| OdooError::internal(e.to_string()))?;
                    return Ok(Value::from_json(json));
                }
                Ok(_) => {}
                Err(error) if error.is_timeout() => {
                    failure_info = Some(error.to_string());
                    message = "Connection Timeout while trying to connect to Chrome debugger";
                    break;
                }
                Err(error) => {
                    failure_info = Some(error.to_string());
                    message = "Connection Error while trying to connect to Chrome debugger";
                }
            }

            tokio::time::sleep(Duration::from_secs_f64(delay)).await;
            timeout -= delay;
            delay *= 1.5;
            tries += 1;
        }
        log::error!(target: TARGET, "{} after {} tries", message, tries);
        if let Some(failure_info) = failure_info {
            log::info!(target: TARGET, "{failure_info}");
        }
        self.stop().await?;
        Err(skip_test("Error during Chrome headless connection"))
    }

    /// `ChromeBrowser._open_websocket` (common.py:1928): the devtools
    /// websocket of the `about:blank` page. The `websocket.create_connection`
    /// call is the seam — the port needs a websocket crate to make the real
    /// connection (see the status file).
    async fn _open_websocket(&self) -> OdooResult<Box<dyn WsSocket>> {
        let version = self._json_command("version", 3.0).await?;
        log::info!(
            target: &self.logger_target,
            "Browser version: {}",
            version.get("Browser").map(Value::to_string).unwrap_or_default()
        );

        let start = Instant::now();
        let mut ws_url: Option<String> = None;
        while (Instant::now() - start).as_secs_f64() < 5.0 {
            let targets = self._json_command("", 3.0).await?;
            // `next((target['webSocketDebuggerUrl'] for target in ...
            //        if target['type'] == 'page' if target['url'] == 'about:blank'), None)`
            if let Some(targets) = targets.as_array() {
                ws_url = targets
                    .iter()
                    .find(|target| {
                        target.get("type").and_then(Value::as_str) == Some("page")
                            && target.get("url").and_then(Value::as_str) == Some("about:blank")
                    })
                    .and_then(|target| target.get("webSocketDebuggerUrl"))
                    .and_then(Value::as_str)
                    .map(str::to_string);
            }
            if ws_url.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let Some(ws_url) = ws_url else {
            self.stop().await?;
            return Err(skip_test("Error during Chrome connection: never found 'page' target"));
        };

        log::info!(target: &self.logger_target, "Websocket url found: {ws_url}");
        todo!(
            "TODO(port): tests/common.py:1949 needs a websocket client dependency \
             (websocket.create_connection, e.g. tokio-tungstenite) to connect to the devtools page"
        );
    }

    /// `ChromeBrowser._receive` (common.py:1959): the body of the receiver
    /// thread.
    pub async fn receive(&self, dbname: String) {
        // `threading.current_thread().dbname = dbname`
        set_thread_dbname(Some(dbname));
        self.receive_events().await;
        // `finally: while True: popitem -> f.cancel()`
        loop {
            let ids: Vec<u64> = {
                let responses = self.responses.lock().unwrap_or_else(|p| p.into_inner());
                responses.keys().cloned().collect()
            };
            let Some(id) = ids.first().cloned() else { break };
            if let Some(future) = self.responses.lock().unwrap_or_else(|p| p.into_inner()).remove(&id) {
                future.cancel();
            }
        }
    }

    /// `ChromeBrowser._receive_events` (common.py:1972): the streamed
    /// JSON-RPC loop of the devtools protocol.
    async fn receive_events(&self) {
        loop {
            let message = {
                let ws_slot = self.ws.lock().unwrap_or_else(|p| p.into_inner());
                let Some(ws) = ws_slot.as_ref() else {
                    // `del self.ws` — the loop ends with the connection
                    return;
                };
                match ws.recv() {
                    Ok(Some(message)) if !message.is_empty() => {
                        log::debug!(target: TARGET, "\n<- {}", shorten(&message, 500));
                        Some(message)
                    }
                    Ok(_) => continue, // `if not msg: continue`
                    Err(WsError::Timeout) => continue,
                    Err(WsError::Closed) => None,
                    Err(WsError::Other(error)) => {
                        // if the socket is still connected something bad
                        // happened, otherwise the client was just shut down
                        let still_connected = ws.connected();
                        drop(ws_slot);
                        if still_connected {
                            let _ = self.result.set_exception(ChromeBrowserException(error));
                            return;
                        }
                        self.result.cancel();
                        return;
                    }
                }
            };
            let Some(message) = message else {
                // `except (WebSocketConnectionClosedException, ConnectionResetError)`
                if !self.result.done() {
                    *self.ws.lock().unwrap_or_else(|p| p.into_inner()) = None;
                    // the child is taken out of the lock for the await (a
                    // guard across an await point is not Send)
                    let mut child = self.chrome.lock().unwrap_or_else(|p| p.into_inner()).take();
                    let status = match child.as_mut() {
                        Some(chrome) => match wait_with_timeout(chrome, 5).await {
                            Some(status) => format!("exit status {status}"),
                            None => "still running".to_string(),
                        },
                        None => "still running".to_string(),
                    };
                    *self.chrome.lock().unwrap_or_else(|p| p.into_inner()) = child;
                    let _ = self
                        .result
                        .set_exception(ChromeBrowserException(format!("Lost connection to browser: {status}")));
                }
                return;
            };
            let res: Value = match serde_json::from_str(&message) {
                Ok(json) => Value::from_json(json),
                Err(error) => {
                    log::error!(target: TARGET, "While processing message {}: {error}", shorten(&message, 500));
                    continue;
                }
            };
            self.process_message(&res);
        }
    }

    /// The body of the try in `_receive_events`: dispatch one message to the
    /// handlers or the pending futures (the failures are logged like the
    /// Python's `except Exception: _logger.exception(...)`).
    fn process_message(&self, res: &Value) {
        let request_id = res.get("id").filter(|id| !id.is_null());
        match request_id {
            None => {
                // a notification: `if handler := self._handlers.get(res['method'])`
                let method = res
                    .get("method")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let params = res.get("params").cloned().unwrap_or_else(|| v!({}));
                if let Err(error) = self.handle_event(&method, &params) {
                    log::error!(target: TARGET, "While processing a {method} event: {error}");
                }
            }
            Some(request_id) => {
                let id = request_id.to_i64().unwrap_or_default() as u64;
                // `elif f := self._responses.pop(request_id, None):`
                let future = {
                    let mut responses = self.responses.lock().unwrap_or_else(|p| p.into_inner());
                    responses.remove(&id)
                };
                if let Some(future) = future {
                    if res.contains_key("result") {
                        let _ = future.set_result(res.get("result").cloned().unwrap_or_else(|| null));
                    } else {
                        let message = res
                            .get("error")
                            .and_then(|error| error.get("message"))
                            .map(Value::to_string)
                            .unwrap_or_default();
                        let _ = future.set_exception(ChromeBrowserException(message));
                    }
                }
            }
        }
    }

    /// The `_handlers` table (common.py:1646) — the notification dispatch.
    fn handle_event(&self, method: &str, params: &Value) -> OdooResult<()> {
        match method {
            "Fetch.requestPaused" => self.handle_request_paused(params),
            "Runtime.consoleAPICalled" => self.handle_console(params),
            "Runtime.exceptionThrown" => self.handle_exception(params),
            "Page.frameStoppedLoading" => self.handle_frame_stopped_loading(params),
            "Page.screencastFrame" => {
                // `self.screencaster(**params)` — {sessionId, data, metadata}
                let screencaster = self.screencaster.lock().unwrap_or_else(|p| p.into_inner());
                if let Some(screencaster) = screencaster.as_ref() {
                    let session_id = params.get("sessionId").map(Value::to_string).unwrap_or_default();
                    let data = params.get("data").and_then(Value::as_str).unwrap_or_default();
                    let metadata = params.get("metadata").unwrap_or(&null).clone();
                    screencaster.call(self, &session_id, data, &metadata);
                }
                Ok(())
            }
            // no handler registered: the Python ignores the notification
            _ => Ok(()),
        }
    }

    /// `ChromeBrowser._websocket_request` (common.py:2022). The assert on
    /// the receiver thread is not portable (no thread identities across the
    /// runtime — see the status file).
    pub async fn _websocket_request(
        &self,
        method: &str,
        params: Option<Value>,
        timeout: f64,
    ) -> Result<Value, BrowserError> {
        {
            let ws = self.ws.lock().unwrap_or_else(|p| p.into_inner());
            if ws.is_none() {
                // `if not hasattr(self, 'ws'): return None`
                return Ok(Value::Null);
            }
        }
        let timeout = if *DISABLE_TIMEOUTS {
            None
        } else {
            Some(timeout * *self.throttling_factor.lock().unwrap_or_else(|p| p.into_inner()) as f64)
        };

        let Some(future) = self._websocket_send(method, params.clone(), true) else {
            // the socket vanished between the check and the send
            return Ok(Value::Null);
        };
        match future.result(timeout).await {
            Ok(value) => Ok(value),
            Err(outcome) => match outcome {
                FutureOutcome::Cancelled => Err(BrowserError::Cancelled),
                FutureOutcome::Timeout => Err(BrowserError::Timeout(format!(
                    "{method}({})",
                    params
                        .filter(|params| params.is_truthy())
                        .map(|params| params.to_string())
                        .unwrap_or_default()
                ))),
                FutureOutcome::Failed(exception) => Err(BrowserError::Browser(exception)),
            },
        }
    }

    /// `ChromeBrowser._websocket_send` (common.py:2038): send chrome devtools
    /// protocol commands through websocket.
    ///
    /// If ``with_future`` is set, returns a ``Future`` for the operation.
    pub fn _websocket_send(
        &self,
        method: &str,
        params: Option<Value>,
        with_future: bool,
    ) -> Option<Arc<SettableFuture>> {
        {
            let ws = self.ws.lock().unwrap_or_else(|p| p.into_inner());
            if ws.is_none() {
                // `if not hasattr(self, 'ws'): return None`
                return None;
            }
        }

        // `request_id = next(self._request_id)` — one id per send, shared by
        // the payload and the registered future
        let request_id = self.request_id.fetch_add(1, Ordering::SeqCst);
        let result = if with_future {
            let future = SettableFuture::new();
            self.responses
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(request_id, Arc::clone(&future));
            Some(future)
        } else {
            None
        };
        let mut payload = v!({"method": method, "id": Value::from(request_id as i64)});
        if let Some(params) = params.filter(|params| params.is_truthy()) {
            if let Some(payload) = payload.as_object_mut() {
                payload.insert("params".to_string(), params);
            }
        }
        log::debug!(target: TARGET, "\n-> {}", payload.py_repr());
        let ws_slot = self.ws.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(ws) = ws_slot.as_ref() {
            let _ = ws.send(&payload.to_json().to_string());
        }
        result
    }

    /// `ChromeBrowser._handle_request_paused` (common.py:2057).
    fn handle_request_paused(&self, params: &Value) -> OdooResult<()> {
        let url = params
            .get("request")
            .and_then(|request| request.get("url"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let request_id = params.get("requestId").cloned().unwrap_or_else(|| null);
        let (cmd, response): (&str, Value) = if url.starts_with(&format!("http://{HOST}")) {
            ("Fetch.continueRequest", v!({}))
        } else {
            ("Fetch.fulfillRequest", v!(super::http_case::HttpCase::fetch_proxy(&url)))
        };
        // `self._websocket_send(cmd, params={'requestId': ..., **response})`
        let mut send_params = response;
        if let Some(send_params) = send_params.as_object_mut() {
            send_params.insert("requestId".to_string(), request_id);
        }
        let mut payload = v!({});
        if let Some(payload) = payload.as_object_mut() {
            payload.insert("method".to_string(), Value::from(cmd));
            payload.insert("params".to_string(), send_params);
        }
        let ws_slot = self.ws.lock().unwrap_or_else(|p| p.into_inner());
        let result = ws_slot.as_ref().map(|ws| ws.send(&payload.to_json().to_string()));
        drop(ws_slot);
        match result {
            None | Some(Ok(())) => {}
            Some(Err(WsError::Closed)) => {
                // `except websocket.WebSocketConnectionClosedException: pass`
            }
            // `except (BrokenPipeError, ConnectionResetError, OSError)` —
            // this can happen if the browser is closed. Just ignore it.
            Some(Err(error)) => {
                log::info!(
                    target: TARGET,
                    "Websocket error while handling request {url}: {}",
                    ws_error_text(&error)
                );
            }
        }
        Ok(())
    }

    /// `ChromeBrowser._handle_console` (common.py:2073).
    pub fn handle_console(&self, params: &Value) -> OdooResult<()> {
        // `(type, args=None, stackTrace=None, **kw)`
        let log_type = params
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let args: Vec<Value> = params
            .get("args")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let stack_trace = params.get("stackTrace").cloned().filter(|trace| !trace.is_null());

        // console formatting differs somewhat from Python's, if args[0] has
        // format modifiers that many of args[1:] get formatted in, missing
        // args are replaced by empty strings and extra args are concatenated
        // (space-separated)
        let (arg0, mut rest): (String, Vec<Value>) = if !args.is_empty() {
            let mut rest = args.clone();
            let first = rest.remove(0);
            (self._from_remoteobject(&first)?.to_string(), rest)
        } else {
            (String::new(), Vec::new())
        };
        let mut formatter = self.console_formatter(&mut rest);
        let mut formatted = vec![CONSOLE_FORMAT.replace_all(&arg0, &mut formatter).into_owned()];
        drop(formatter);
        // formatter consumes args it uses, leaves unformatted args untouched
        for arg in &rest {
            formatted.push(self._from_remoteobject(arg)?.to_string());
        }
        let mut message = formatted.join(" ");
        let mut logrecord = v!({"type": log_type.clone()});
        if let Some(stack_trace) = stack_trace {
            if let Some(record) = logrecord.as_object_mut() {
                record.insert("stackTrace".to_string(), stack_trace);
            }
        }
        let stack = self._format_stack(&logrecord).join("");
        if !stack.is_empty() {
            message.push('\n');
            message.push_str(&stack);
        }

        let mut log_type = log_type;
        let browser_target = format!("{}.browser", self.logger_target);
        if self.result.done() && IGNORED_MSGS.is_match(&message) {
            log_type = "dir".to_string();
        }
        let prefix = if self.result.done() { "Error received after termination: " } else { "" };
        let level = to_level(&log_type);
        log::log!(target: &browser_target, level, "{}{}", prefix, message);

        if log_type == "error" {
            self.had_failure.store(true, Ordering::SeqCst);
            if self.result.done() {
                return Ok(());
            }
            let should_fail = match self.error_checker.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
                Some(error_checker) => error_checker(&message),
                None => true,
            };
            if should_fail {
                self.take_screenshot("sc_");
                // `try: self._result.set_exception(...) except CancelledError:
                //  ... except InvalidStateError: warning`
                if self.result.set_exception(ChromeBrowserException(message.clone())).is_err() {
                    let settled = if self.result.done() { "settled" } else { "pending" };
                    log::warn!(
                        target: TARGET,
                        "Trying to set result to failed ({message}) but found the future settled ({settled})"
                    );
                }
            }
        } else if message == self.success_signal {
            // `@run def _get_heap()`
            {
                let state = Arc::clone(&self.0);
                run(async move {
                    let browser = ChromeBrowser(state);
                    let first = browser._websocket_send("HeapProfiler.collectGarbage", None, true);
                    if let Some(first) = first {
                        let _ = first.result(None).await;
                    }
                    let second = browser._websocket_send("Runtime.getHeapUsage", None, true);
                    if let Some(second) = second {
                        if let Ok(heap) = second.result(None).await {
                            let used = heap.get("usedSize").map(Value::to_string).unwrap_or_default();
                            let total = heap.get("totalSize").map(Value::to_string).unwrap_or_default();
                            log::info!(target: TARGET, "heap {used} (allocated {total})");
                        }
                    }
                });
            }
            // `@run def _check_form()`
            {
                let state = Arc::clone(&self.0);
                run(async move {
                    let browser = ChromeBrowser(state);
                    let mut node_id = Value::from(0);
                    // `with contextlib.suppress(Exception)`
                    if let Ok(found) = browser.dirty_form_node_id().await {
                        node_id = found;
                    }

                    if node_id.is_truthy() {
                        browser.take_screenshot("unsaved_form_");
                        let msg = "\
Tour finished with a dirty form view being open.

Dirty form views are automatically saved when the page is closed, \
which leads to stray network requests and inconsistencies.";
                        if browser.result.done() {
                            log::error!(target: TARGET, "{msg}");
                        } else {
                            let _ = browser.result.set_exception(ChromeBrowserException(msg.to_string()));
                        }
                        return;
                    }

                    if !browser.result.done() {
                        let _ = browser.result.set_result(Value::from(true));
                    } else if browser
                        .result
                        .exception()
                        .await
                        .map(|exception| exception.is_none())
                        .unwrap_or(false)
                    {
                        log::error!(target: TARGET, "Tried to make the tour successful twice.");
                    }
                });
            }
        }
        Ok(())
    }

    /// The DOM queries of `_check_form`: the `.o_form_dirty` node id, when
    /// the page has one.
    async fn dirty_form_node_id(&self) -> Result<Value, ()> {
        let Some(document) = self._websocket_send("DOM.getDocument", Some(v!({"depth": 0})), true)
        else {
            return Err(());
        };
        let Ok(document) = document.result(None).await else { return Err(()) };
        let Some(root) = document.get("root").and_then(|root| root.get("nodeId")).cloned() else {
            return Err(());
        };
        let Some(form) = self._websocket_send(
            "DOM.querySelector",
            Some(v!({"nodeId": root, "selector": ".o_form_dirty"})),
            true,
        ) else {
            return Err(());
        };
        let Ok(form) = form.result(None).await else { return Err(()) };
        form.get("nodeId").cloned().ok_or(())
    }

    /// `ChromeBrowser._handle_exception` (common.py:2157).
    fn handle_exception(&self, params: &Value) -> OdooResult<()> {
        // `(exceptionDetails, timestamp)` — the timestamp is unused
        let exception_details = params.get("exceptionDetails").cloned().unwrap_or_else(|| v!({}));
        let mut message = exception_details.get("text").map(Value::to_string).unwrap_or_default();
        let exception = exception_details.get("exception").filter(|exception| !exception.is_null());
        if let Some(exception) = exception {
            message.push_str(&self._from_remoteobject(exception)?.to_string());
        }
        // `exceptionDetails['type'] = 'trace'  # fake this so _format_stack works`
        let mut logrecord = exception_details;
        if let Some(record) = logrecord.as_object_mut() {
            record.insert("type".to_string(), Value::from("trace"));
        }
        let stack = self._format_stack(&logrecord).join("");
        if !stack.is_empty() {
            message.push('\n');
            message.push_str(&stack);
        }

        if self.result.done() {
            if !IGNORED_MSGS.is_match(&message) {
                log::error!(
                    target: &format!("{}.browser", self.logger_target),
                    "Exception received after termination: {message}"
                );
            }
            return Ok(());
        }

        self.take_screenshot("sc_");
        if self.result.set_exception(ChromeBrowserException(message.clone())).is_err() {
            let settled = if self.result.done() { "settled" } else { "pending" };
            log::warn!(
                target: TARGET,
                "Trying to set result to failed ({message}) but found the future settled ({settled})"
            );
        }
        Ok(())
    }

    /// `ChromeBrowser._handle_frame_stopped_loading` (common.py:2184).
    fn handle_frame_stopped_loading(&self, params: &Value) -> OdooResult<()> {
        let frame_id = params.get("frameId").map(Value::to_string).unwrap_or_default();
        // `wait = self._frames.pop(frameId, None); if wait: wait()`
        let wait = {
            let mut frames = self.frames.lock().unwrap_or_else(|p| p.into_inner());
            frames.remove(&frame_id)
        };
        if let Some(wait) = wait {
            wait.notify_one();
        }
        Ok(())
    }

    /// `ChromeBrowser.take_screenshot` (common.py:2201) — returns the future
    /// of the `Page.captureScreenshot` request (None when there is no
    /// websocket anymore).
    pub fn take_screenshot(&self, prefix: &str) -> Option<Arc<SettableFuture>> {
        log::info!(target: &self.logger_target, "Asking for screenshot");
        let future = self._websocket_send("Page.captureScreenshot", None, true);
        if let Some(future) = future.clone() {
            // `f.add_done_callback(handler)`
            let state = Arc::clone(&self.0);
            let prefix = prefix.to_string();
            run(async move {
                let outcome = future.result(None).await;
                match outcome {
                    Ok(result) => {
                        // `base_png = f.result(timeout=0)['data']`
                        let base_png = result.get("data").map(Value::to_string).unwrap_or_default();
                        if base_png.is_empty() || base_png == "None" {
                            log::info!(
                                target: TARGET,
                                "Couldn't capture screenshot: expected image data, got {base_png:?}"
                            );
                            return;
                        }
                        // `decoded = binascii.a2b_base64(base_png)`
                        let decoded = encoding::a2b_base64(&base_png);
                        let _ = save_test_file(
                            state.test_method_name,
                            &decoded,
                            &prefix,
                            "png",
                            &state.logger_target,
                            "Screenshot",
                            "%Y%m%d_%H%M%S_%f",
                            LogLevel::Runbot,
                            "screenshots",
                        );
                    }
                    Err(outcome) => {
                        // `self._logger.runbot("Couldn't capture screenshot: %s", e)`
                        let error = match outcome {
                            FutureOutcome::Cancelled => "cancelled".to_string(),
                            FutureOutcome::Timeout => "timed out".to_string(),
                            FutureOutcome::Failed(exception) => exception.0,
                        };
                        log::info!(target: TARGET, "Couldn't capture screenshot: {error}");
                    }
                }
            });
        }
        future
    }

    /// `ChromeBrowser.set_cookie` (common.py:2220).
    pub async fn set_cookie(
        &self,
        name: &str,
        value: &str,
        path: &str,
        domain: &str,
    ) -> Result<Value, BrowserError> {
        let params = v!({"name": name, "value": value, "path": path, "domain": domain});
        self._websocket_request("Network.setCookie", Some(params), 10.0).await
    }

    /// `ChromeBrowser.delete_cookie` (common.py:2224).
    pub async fn delete_cookie(&self, name: &str, kwargs: Object) -> Result<Value, BrowserError> {
        // `params = {k: v for k, v in kwargs.items() if k in ['url', 'domain', 'path']}`
        let mut params = v!({});
        if let Some(target) = params.as_object_mut() {
            for key in ["url", "domain", "path"] {
                if let Some(value) = kwargs.get(key) {
                    target.insert(key.to_string(), value.clone());
                }
            }
            target.insert("name".to_string(), Value::from(name));
        }
        self._websocket_request("Network.deleteCookies", Some(params), 10.0).await
    }

    /// `ChromeBrowser._wait_ready` (common.py:2229).
    pub async fn _wait_ready(&self, ready_code: Option<&str>, timeout: f64) -> Result<bool, BrowserError> {
        let timeout = if timeout != 0.0 {
            timeout * *self.throttling_factor.lock().unwrap_or_else(|p| p.into_inner()) as f64
        } else {
            timeout
        };
        let ready_code = ready_code
            .filter(|code| !code.is_empty())
            .unwrap_or("document.readyState === 'complete'")
            .to_string();
        log::info!(target: &self.logger_target, "Evaluate ready code \"{ready_code}\"");
        let start_time = Instant::now();
        let mut result: Option<Value> = None;
        loop {
            let taken = start_time.elapsed().as_secs_f64();
            if taken > timeout {
                break;
            }

            match self
                ._websocket_request(
                    "Runtime.evaluate",
                    Some(v!({
                        "expression": format!("try {{ {ready_code} }} catch {{}}"),
                        "awaitPromise": true,
                    })),
                    timeout - taken,
                )
                .await
            {
                Ok(value) => result = value.get("result").cloned(),
                Err(BrowserError::Cancelled) => {
                    // `exc = self._result.done() and self._result.exception()`
                    let exception = if self.result.done() {
                        self.result.exception().await.ok().flatten()
                    } else {
                        None
                    };
                    if let Some(exception) = exception {
                        return Err(BrowserError::Browser(exception));
                    }
                    result = Some(Value::from("cancelled"));
                }
                Err(other) => return Err(other),
            }

            // `if result == {'type': 'boolean', 'value': True}`
            let ready = result
                .as_ref()
                .map(|result| result.py_eq(&v!({"type": "boolean", "value": true})))
                .unwrap_or(false);
            if ready {
                let time_to_ready = start_time.elapsed().as_secs_f64();
                if taken > 2.0 {
                    log::info!(target: TARGET, "The ready code tooks too much time : {time_to_ready}");
                }
                return Ok(true);
            }
        }

        let exception = if self.result.done() {
            self.result.exception().await.ok().flatten()
        } else {
            None
        };
        if let Some(exception) = exception {
            return Err(BrowserError::Browser(exception));
        }
        self.take_screenshot("sc_failed_ready_");
        log::info!(
            target: &self.logger_target,
            "Ready code last try result: {}",
            result.map(|result| result.to_string()).unwrap_or_else(|| "None".to_string())
        );
        Ok(false)
    }

    /// `ChromeBrowser._wait_code_ok` (common.py:2265).
    pub async fn _wait_code_ok(
        &self,
        code: &str,
        timeout: f64,
        error_checker: Option<ErrorChecker>,
    ) -> Result<(), BrowserError> {
        let timeout = if timeout != 0.0 {
            timeout * *self.throttling_factor.lock().unwrap_or_else(|p| p.into_inner()) as f64
        } else {
            timeout
        };
        *self.error_checker.lock().unwrap_or_else(|p| p.into_inner()) = error_checker;
        log::info!(target: &self.logger_target, "Evaluate test code \"{code}\"");
        let start = Instant::now();
        let res = match self
            ._websocket_request(
                "Runtime.evaluate",
                Some(v!({"expression": code, "awaitPromise": true})),
                timeout,
            )
            .await
        {
            Ok(value) => value.get("result").cloned().unwrap_or_else(|| null),
            Err(BrowserError::Cancelled) => {
                let exception = if self.result.done() {
                    self.result.exception().await.ok().flatten()
                } else {
                    None
                };
                if let Some(exception) = exception {
                    return Err(BrowserError::Browser(exception));
                }
                return Err(BrowserError::Cancelled);
            }
            Err(other) => return Err(other),
        };
        // `if res.get('subtype') == 'error'`
        if res.get("subtype").and_then(Value::as_str) == Some("error") {
            return Err(BrowserError::Browser(ChromeBrowserException(format!(
                "Running code returned an error: {}",
                res.py_repr()
            ))));
        }

        // `err = ChromeBrowserException("failed")` — the port keeps the
        // reason of the generic failure
        let mut timed_out = false;
        let waited = start.elapsed().as_secs_f64();
        // if the runcode was a promise which took some time to execute,
        // discount that from the timeout
        match self.result.result(Some(waited + timeout)).await {
            Ok(value) if value.is_truthy() && !self.had_failure.load(Ordering::SeqCst) => {
                *self.chrome_log_level.lock().unwrap_or_else(|p| p.into_inner()) = LogLevel::Info;
                return Ok(());
            }
            Ok(_) => {}
            Err(FutureOutcome::Cancelled) => {
                // regular-ish shutdown
                *self.chrome_log_level.lock().unwrap_or_else(|p| p.into_inner()) = LogLevel::Info;
                return Ok(());
            }
            Err(FutureOutcome::Failed(exception)) => {
                {
                    let screencaster = self.screencaster.lock().unwrap_or_else(|p| p.into_inner());
                    if let Some(screencaster) = screencaster.as_ref() {
                        screencaster.save(self);
                    }
                }
                return Err(BrowserError::Browser(exception));
            }
            Err(FutureOutcome::Timeout) => {
                timed_out = true;
            }
        }

        self.take_screenshot("sc_");
        {
            let screencaster = self.screencaster.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(screencaster) = screencaster.as_ref() {
                screencaster.save(self);
            }
        }

        if timed_out {
            return Err(BrowserError::Browser(ChromeBrowserException(
                "Script timeout exceeded".to_string(),
            )));
        }
        Err(BrowserError::Browser(ChromeBrowserException(
            "Unknown error: ChromeBrowserException('failed')".to_string(),
        )))
    }

    /// `ChromeBrowser.navigate_to` (common.py:2308).
    pub async fn navigate_to(&self, url: &str, wait_stop: bool) -> Result<(), BrowserError> {
        log::info!(target: &self.logger_target, "Navigating to: \"{url}\"");
        let timeout = if *DISABLE_TIMEOUTS { 1e6 } else { 20.0 };
        let nav_result = self
            ._websocket_request("Page.navigate", Some(v!({"url": url})), timeout)
            .await?;
        log::info!(target: &self.logger_target, "Navigation result: {}", nav_result.to_string());
        if wait_stop {
            let frame_id = nav_result.get("frameId").map(Value::to_string).unwrap_or_default();
            let event = Arc::new(tokio::sync::Notify::new());
            self.frames
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(frame_id.clone(), Arc::clone(&event));
            log::info!(target: &self.logger_target, "Waiting for frame {frame_id:?} to stop loading");
            // `e.wait(10)`
            let _ = tokio::time::timeout(Duration::from_secs(10), event.notified()).await;
        }
        Ok(())
    }

    /// `ChromeBrowser._from_remoteobject` (common.py:2320): attempts to make
    /// a CDT RemoteObject comprehensible.
    pub fn _from_remoteobject(&self, arg: &Value) -> OdooResult<Value> {
        let objtype = arg.get("type").map(Value::to_string).unwrap_or_default();
        let subtype = arg.get("subtype").filter(|subtype| !subtype.is_null()).map(Value::to_string);
        if objtype == "undefined" {
            // the undefined remoteobject is literally just {type: undefined}...
            return Ok(Value::from("undefined"));
        } else if objtype != "object" || !matches!(subtype.as_deref(), None | Some("array")) {
            // value is the json representation for json object
            // otherwise fallback on the description which is "a string
            // representation of the object" e.g. the traceback for errors, the
            // source for functions, ... finally fallback on the entire arg mess
            return Ok(arg
                .get("value")
                .cloned()
                .or_else(|| arg.get("description").cloned())
                .unwrap_or_else(|| arg.clone()));
        } else if subtype.as_deref() == Some("array") {
            // apparently value is *not* the JSON representation for arrays
            // instead it's just Array(3) which is useless, however the preview
            // properties are the same as object which is useful (just ignore the
            // name which is the index)
            let mut parts = Vec::new();
            if let Some(properties) = arg
                .get("preview")
                .and_then(|preview| preview.get("properties"))
                .and_then(Value::as_array)
            {
                for property in properties {
                    let name = property.get("name").map(Value::to_string).unwrap_or_default();
                    // `if re.match(r'\d+', p['name'])`
                    if !name.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false) {
                        continue;
                    }
                    let value = property.get("value").cloned().unwrap_or_else(|| null);
                    // `repr(p['value']) if p['type'] == 'string' else str(p['value'])`
                    let rendered =
                        if property.get("type").and_then(Value::as_str) == Some("string") {
                            value.py_repr()
                        } else {
                            value.to_string()
                        };
                    parts.push(rendered);
                }
            }
            return Ok(Value::from(format!("[{}]", parts.join(", "))));
        }
        // all that's left is type=object, subtype=None aka custom or
        // non-standard objects, print as TypeName(param=val, ...), sadly because
        // of the way Odoo widgets are created they all appear as Class(...)
        // nb: preview properties are *not* recursive, the value is *all* we get
        let class_name = arg
            .get("className")
            .filter(|name| !name.is_null())
            .map(Value::to_string)
            .unwrap_or_else(|| "object".to_string());
        let mut parts = Vec::new();
        if let Some(properties) = arg
            .get("preview")
            .and_then(|preview| preview.get("properties"))
            .and_then(Value::as_array)
        {
            for property in properties {
                let Some(value) = property.get("value").filter(|value| !value.is_null()) else {
                    continue;
                };
                let name = property.get("name").map(Value::to_string).unwrap_or_default();
                let rendered = if property.get("type").and_then(Value::as_str) == Some("string") {
                    value.py_repr()
                } else {
                    value.to_string()
                };
                parts.push(format!("{name}={rendered}"));
            }
        }
        Ok(Value::from(format!("{class_name}({})", parts.join(", "))))
    }

    /// `ChromeBrowser.LINE_PATTERN` + `_format_stack` (common.py:2358): the
    /// generator yields one line per call frame; the port returns the lines.
    pub fn _format_stack(&self, logrecord: &Value) -> Vec<String> {
        if logrecord.get("type").and_then(Value::as_str) != Some("trace") {
            return Vec::new();
        }

        let mut lines = Vec::new();
        let mut trace = logrecord.get("stackTrace").cloned();
        while let Some(current) = trace {
            if let Some(frames) = current.get("callFrames").and_then(Value::as_array) {
                for frame in frames {
                    // '\tat %(functionName)s (%(url)s:%(lineNumber)d:%(columnNumber)d)\n'
                    let function_name =
                        frame.get("functionName").map(Value::to_string).unwrap_or_default();
                    let url = frame.get("url").map(Value::to_string).unwrap_or_default();
                    let line_number =
                        frame.get("lineNumber").map(Value::to_string).unwrap_or_default();
                    let column_number =
                        frame.get("columnNumber").map(Value::to_string).unwrap_or_default();
                    lines.push(format!(
                        "\tat {function_name} ({url}:{line_number}:{column_number})\n"
                    ));
                }
            }
            trace = current.get("parent").cloned().filter(|parent| !parent.is_null());
        }
        lines
    }

    /// `ChromeBrowser.console_formatter` (common.py:2368): formats similarly
    /// to the console API.
    ///
    /// * if there are no args, don't format (return string as-is)
    /// * `%%` -> `%`
    /// * `%c` -> replace by styling directives (ignore for us)
    /// * other known formatters -> replace by corresponding argument
    /// * leftover known formatters (args exhausted) -> replace by empty string
    /// * unknown formatters -> return as-is
    pub fn console_formatter<'a>(
        &'a self,
        args: &'a mut Vec<Value>,
    ) -> impl FnMut(&regex::Captures<'_>) -> String + 'a {
        let identity = args.is_empty();
        move |m: &regex::Captures<'_>| {
            let matched = m
                .get(0)
                .map(|matched| matched.as_str())
                .unwrap_or_default()
                .to_string();
            if identity {
                // `return lambda m: m[0]`
                return matched;
            }
            let mut chars = matched.chars();
            let _percent = chars.next();
            let fmt = chars.next().unwrap_or('%');
            if fmt == '%' {
                return "%".to_string();
            }
            if matches!(fmt, 's' | 'd' | 'f' | 'o' | 'O' | 'c') {
                if args.is_empty() {
                    return "".to_string();
                }
                let repl = args.remove(0);
                if fmt == 'c' {
                    return "".to_string();
                }
                return self
                    ._from_remoteobject(&repl)
                    .map(|value| value.to_string())
                    .unwrap_or_default();
            }
            matched
        }
    }

    /// `self._result` (the Future the console handlers settle).
    pub fn result(&self) -> Arc<SettableFuture> {
        Arc::clone(&self.result)
    }
}

/// `self._TO_LEVEL` (common.py:2189): the console types mapped to logging
/// levels; unknown types default to INFO.
fn to_level(log_type: &str) -> log::Level {
    match log_type {
        "debug" => log::Level::Debug,
        "log" | "info" => log::Level::Info,
        "warning" => log::Level::Warn,
        "error" => log::Level::Error,
        "dir" => log::Level::Info, // RUNBOT
        // TODO: what do with
        // dirxml, table, trace, clear, startGroup, startGroupCollapsed,
        // endGroup, assert, profile, profileEnd, count, timeEnd
        _ => log::Level::Info,
    }
}

/// `'%[%sdfoOc]'` — the console format specifiers.
static CONSOLE_FORMAT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"%[%sdfoOc]").unwrap());

/// The `--v` value: `str(int(os.environ.get("ODOO_BROWSER_LOG_VERBOSITY",
/// "0")))` — a non-integer is an error like Python's `int(...)`.
fn browser_log_verbosity() -> OdooResult<String> {
    let raw = std::env::var("ODOO_BROWSER_LOG_VERBOSITY").unwrap_or_else(|_| "0".to_string());
    raw.parse::<i64>()
        .map(|verbosity| verbosity.to_string())
        .map_err(|_| OdooError::internal(format!("invalid ODOO_BROWSER_LOG_VERBOSITY {raw:?}")))
}

/// The `switches` of `_chrome_start` (common.py:1773), built as a pure
/// function so the command line can be tested without starting Chrome: an
/// ordered map `flag -> value` where an empty value means the bare flag.
pub fn chrome_switches(
    user_data_dir: &str,
    touch_enabled: bool,
    headless: bool,
    debug: Option<&str>,
) -> OdooResult<indexmap::IndexMap<String, String>> {
    let headless_switches: indexmap::IndexMap<&str, &str> = indexmap::indexmap! {
        "--headless" => "",
        "--disable-extensions" => "",  // Disable all chrome extensions
        "--disable-component-extensions-with-background-pages" => "",  // Disable built-in extensions (e.g., PDF viewer, Hangouts...)
        "--disable-background-networking" => "",  // Stop background requests (telemetry, updates, safe browsing)
        "--disable-background-timer-throttling" => "",  // Prevent Chrome from slowing down JS in inactive tabs
        "--disable-backgrounding-occluded-windows" => "",  // Prevent Chrome from suspending hidden windows
        "--disable-renderer-backgrounding" => "",  // Keep background rendering processes running at normal priority
        "--disable-breakpad" => "",  // Disable the Breakpad crash reporting system
        "--disable-client-side-phishing-detection" => "",  // Disable local machine-learning phishing analysis
        "--disable-crash-reporter" => "",  // Disable crash report generation
        "--disable-dev-shm-usage" => "",  // Use /tmp instead of /dev/shm
        "--disable-namespace-sandbox" => "",  // Disable Linux namespace sandboxing
        "--disable-sync" => "",  // Completely disable Google account synchronization engine
        "--no-crash-upload" => "",  // Prevent uploading crash dumps to Google servers
        "--no-sandbox" => "",  // Disable OS-level sandboxing
        "--disable-gpu" => "",  // Disable hardware GPU acceleration
        "--enable-unsafe-swiftshader" => "",  // Allow software rendering fallback for WebGL when GPU is disabled
        "--mute-audio" => "",  // Prevent audio playback from allocating system resources
        "--font-render-hinting" => "none",  // Disable sub-pixel font rendering calculations
        "--disable-gpu-early-init" => "",  // Disable proactive early init of GPU process
        "--disable-gpu-sandbox" => "",  // Disables the GPU process sandbox
        "--disable-gpu-driver-bug-workarounds" => "",  // Disable workarounds for various GPU driver bugs
    };
    let mut switches: indexmap::IndexMap<String, String> = indexmap::indexmap! {
        // required for tours that use Youtube autoplay conditions (namely website_slides' "course_tour")
        "--autoplay-policy".to_string() => "no-user-gesture-required".to_string(),  // Allow media autoplay without requiring a user click
        "--disable-default-apps".to_string() => "".to_string(),  // Disable installation of default apps
        "--disable-domain-reliability".to_string() => "".to_string(),  // Stop tracking and sending telemetry for failed network requests
        "--disable-search-engine-choice-screen".to_string() => "".to_string(),  // Bypass the EU search engine selection prompt on startup
        "--disable-features".to_string() => [
            "Translate",  // Disables Chrome translation
            "MediaRouter",  // Stop scanning for local Cast or media devices
            "InterestFeedContentSuggestions",  // Disables the Discover feed on NTP
        ]
        .join(",")
        .to_string(),
        "--ash-no-nudges".to_string() => "".to_string(),  // Avoids blue bubble "user education" nudges (eg., "… give your browser a new look", Memory Saver)
        "--propagate-iph-for-testing".to_string() => "".to_string(),  // Disable all in-product help (IPH) features
        "--no-default-browser-check".to_string() => "".to_string(),  // Bypass the prompt asking to make Chrome the default browser
        "--no-first-run".to_string() => "".to_string(),  // Skip the welcome screen and first-run setup wizards
        "--proxy-server".to_string() => "\"direct://\"".to_string(),  // Force a direct connection, bypassing any system proxies
        "--proxy-bypass-list".to_string() => "*".to_string(),  // Bypass proxy for all domains (eliminates local resolution delays)
        "--remote-debugging-address".to_string() => HOST.to_string(),
        "--remote-debugging-port".to_string() => remote_debugging_port().to_string(),
        "--user-data-dir".to_string() => user_data_dir.to_string(),
        "--enable-logging".to_string() => "".to_string(),
        "--v".to_string() => browser_log_verbosity()?,
        // FIXME: these next 2 flags are temporarily uncommented to allow client
        // code to manually run garbage collection. This is done as currently
        // the Chrome unit test process doesn't have access to its available
        // memory, so it cannot run the GC efficiently and may run out of memory
        // and crash. These should be re-commented when the process is correctly
        // configured.
        "--enable-precise-memory-info".to_string() => "".to_string(),
        "--js-flags".to_string() => "--expose-gc".to_string(),
    };
    if headless {
        switches
            .extend(headless_switches.into_iter().map(|(key, value)| (key.to_string(), value.to_string())));
    }
    if touch_enabled {
        // enable Chrome's Touch mode, useful to detect touch capabilities using
        // "'ontouchstart' in window"
        switches.insert("--touch-events".to_string(), "".to_string());
    }
    if debug.is_some() {
        switches.insert("--auto-open-devtools-for-tabs".to_string(), "".to_string());
        switches.insert("--start-fullscreen".to_string(), "".to_string());
    }
    Ok(switches)
}

/// Wait for a child up to `seconds` (the `proc.wait(5)` of the Python);
/// returns the exit code when it exited in time.
async fn wait_with_timeout(child: &mut Child, seconds: u64) -> Option<i32> {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.code(),
            Ok(None) => {}
            Err(_) => return None,
        }
        if Instant::now() >= deadline {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The `finally` of `_chrome_start` (common.py:1850): terminate the browser.
/// The psutil descendants sweep (`main.children(recursive=True)`) is not
/// ported (see the status file); the main process is killed and the chrome
/// log level drops to RUNBOT when it survived the grace period.
async fn terminate_chrome(state: &BrowserState) -> OdooResult<()> {
    // the child is taken out of the lock for the awaits (a guard across an
    // await point is not Send — the cleanup runs on a spawned task)
    let mut chrome = state.chrome.lock().unwrap_or_else(|p| p.into_inner()).take();
    if let Some(chrome) = chrome.as_mut() {
        if chrome.try_wait().map_err(|e| OdooError::internal(e.to_string()))?.is_none() {
            log::info!(target: TARGET, "Terminating chrome headless with pid {}", chrome.id());
            // `proc.terminate()` — std kills (no SIGTERM); see the status file
            let _ = chrome.kill();
            if wait_with_timeout(chrome, 5).await.is_none() {
                // `proc.kill(); proc.wait()` — still alive after the grace
                // period
                let _ = chrome.kill();
                let _ = chrome.wait();
                *state.chrome_log_level.lock().unwrap_or_else(|p| p.into_inner()) = LogLevel::Runbot;
            }
        }
    }
    *state.chrome.lock().unwrap_or_else(|p| p.into_inner()) = chrome;
    Ok(())
}

/// Whether the error is the spawn failure of `_spawn_chrome` (mapped to the
/// `unittest.SkipTest("%s not found")` of `_chrome_start`).
fn is_spawn_failure(error: &OdooError) -> bool {
    error.to_string().contains("could not spawn chrome")
}

/// `textwrap.shorten` for the receive-loop logs (the `shorten(msg, 500)` of
/// `_receive_events`): keep the head and append the placeholder.
fn shorten(message: &str, width: usize) -> String {
    if message.chars().count() <= width {
        return message.to_string();
    }
    let head: String = message.chars().take(width).collect();
    format!("{head}...")
}

/// A temporary directory standing in for
/// `tempfile.TemporaryDirectory(suffix='_chrome_odoo')` (the crate has no
/// `tempfile` dependency; see the status file). The cleanup is registered by
/// the caller on the exit stack.
fn temp_directory(suffix: &str) -> PathBuf {
    let dir = std::env::temp_dir()
        .join(format!("{}_{}_{suffix}", std::process::id(), encoding::uuid4_str()))
        .join("_chrome_odoo");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common_http::screencast::tests::RecordingSocket;

    fn browser() -> ChromeBrowser {
        ChromeBrowser::for_test("test_http_thing", "test successful", None)
    }

    /// The tests touching `ODOO_BROWSER_LOG_VERBOSITY` run serialized (they
    /// read and write the same process env — the tests of a binary run in
    /// parallel threads).
    static VERBOSITY_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn test_chrome_switches_headless_command_line() {
        let _env = VERBOSITY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let switches = chrome_switches("/tmp/profile", false, true, None).unwrap();
        let mut cmd: Vec<String> = vec!["/usr/bin/google-chrome".to_string()];
        for (key, value) in &switches {
            if value.is_empty() {
                cmd.push(key.clone());
            } else {
                cmd.push(format!("{key}={value}"));
            }
        }
        cmd.push("about:blank".to_string());
        let command_line = cmd.join(" ");
        // a few of the headless switches
        assert!(command_line.contains("--headless"));
        assert!(command_line.contains("--disable-gpu"));
        assert!(command_line.contains("--no-sandbox"));
        assert!(command_line.contains("--font-render-hinting=none"));
        assert!(command_line.contains("--mute-audio"));
        assert!(command_line.contains("--enable-unsafe-swiftshader"));
        // the switches with values
        assert!(command_line.contains("--autoplay-policy=no-user-gesture-required"));
        assert!(command_line
            .contains("--disable-features=Translate,MediaRouter,InterestFeedContentSuggestions"));
        assert!(command_line.contains("--proxy-server=\"direct://\""));
        assert!(command_line.contains(format!("--remote-debugging-address={HOST}").as_str()));
        assert!(command_line.contains("--remote-debugging-port=0"));
        assert!(command_line.contains("--user-data-dir=/tmp/profile"));
        assert!(command_line.contains("--v=0"));
        assert!(command_line.contains("--js-flags=--expose-gc"));
        // not touch, not debug
        assert!(!command_line.contains("--touch-events"));
        assert!(!command_line.contains("--auto-open-devtools-for-tabs"));
        // the url is appended last
        assert_eq!(cmd.last().map(String::as_str), Some("about:blank"));
    }

    #[test]
    fn test_chrome_switches_non_headless_touch_and_debug() {
        let _env = VERBOSITY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let switches = chrome_switches("/tmp/p", true, false, Some("assets")).unwrap();
        assert!(!switches.contains_key("--headless"), "the headless switches are not added");
        assert!(switches.contains_key("--touch-events"));
        assert!(switches.contains_key("--auto-open-devtools-for-tabs"));
        assert!(switches.contains_key("--start-fullscreen"));
        // headless=true without touch/debug
        let switches = chrome_switches("/tmp/p", false, true, None).unwrap();
        assert!(switches.contains_key("--headless"));
        assert!(!switches.contains_key("--touch-events"));
        assert!(!switches.contains_key("--auto-open-devtools-for-tabs"));
    }

    #[test]
    fn test_chrome_switches_rejects_a_bad_verbosity() {
        // `int(os.environ.get("ODOO_BROWSER_LOG_VERBOSITY", "0"))` raises on
        // garbage
        let _env = VERBOSITY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let guard = EnvGuard::set("ODOO_BROWSER_LOG_VERBOSITY", "loud");
        let error = chrome_switches("/tmp/p", false, true, None).unwrap_err();
        assert!(error.to_string().contains("invalid ODOO_BROWSER_LOG_VERBOSITY"));
        drop(guard);
        let switches = chrome_switches("/tmp/p", false, true, None).unwrap();
        assert_eq!(switches.get("--v").map(String::as_str), Some("0"));
    }

    /// An env-var guard restoring the previous value (the tests of this
    /// module are the only readers of these variables).
    struct EnvGuard {
        name: &'static str,
        previous: Option<std::ffi::OsString>,
    }

    impl EnvGuard {
        fn set(name: &'static str, value: &str) -> EnvGuard {
            let previous = std::env::var_os(name);
            // SAFETY: no other thread of the test binary reads this variable
            // (the porting rules run the unit tests single-threaded per
            // variable).
            std::env::set_var(name, value);
            EnvGuard { name, previous }
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            if let Some(previous) = &self.previous {
                std::env::set_var(self.name, previous);
            } else {
                std::env::remove_var(self.name);
            }
        }
    }

    #[test]
    fn test_to_level() {
        assert_eq!(to_level("debug"), log::Level::Debug);
        assert_eq!(to_level("log"), log::Level::Info);
        assert_eq!(to_level("info"), log::Level::Info);
        assert_eq!(to_level("warning"), log::Level::Warn);
        assert_eq!(to_level("error"), log::Level::Error);
        assert_eq!(to_level("dir"), log::Level::Info);
        assert_eq!(to_level("profile"), log::Level::Info);
    }

    #[test]
    fn test_from_remoteobject_shapes() {
        let browser = browser();
        // undefined
        let undefined = v!({"type": "undefined"});
        assert_eq!(browser._from_remoteobject(&undefined).unwrap().to_string(), "undefined");
        // json primitives come through `value` (the Python str() of them)
        let number = v!({"type": "number", "value": 3, "description": "3"});
        assert_eq!(browser._from_remoteobject(&number).unwrap().to_string(), "3");
        let boolean = v!({"type": "boolean", "value": true});
        assert_eq!(browser._from_remoteobject(&boolean).unwrap().to_string(), "True");
        // a string value
        let string = v!({"type": "string", "value": "hello"});
        assert_eq!(browser._from_remoteobject(&string).unwrap().to_string(), "hello");
        // a non-object with a description falls back on it
        let function = v!({"type": "function", "description": "function foo() {}"});
        assert_eq!(
            browser._from_remoteobject(&function).unwrap().to_string(),
            "function foo() {}"
        );
        // an object without preview prints as ClassName(...)
        let mess = v!({"type": "object", "className": "Object"});
        assert_eq!(browser._from_remoteobject(&mess).unwrap().to_string(), "Object()");
    }

    #[test]
    fn test_from_remoteobject_array_and_object_previews() {
        let browser = browser();
        // arrays: the preview properties, repr for strings, non-index skipped
        let array = v!({
            "type": "object",
            "subtype": "array",
            "value": v!({"a": 1}),
            "preview": v!({"properties": vec![
                v!({"name": "0", "type": "string", "value": "alpha"}),
                v!({"name": "1", "type": "number", "value": 2}),
                v!({"name": "length", "type": "number", "value": 2}),
            ]}),
        });
        assert_eq!(
            browser._from_remoteobject(&array).unwrap().to_string(),
            "['alpha', 2]"
        );
        // custom objects: ClassName(name=value, ...), null values skipped
        let object = v!({
            "type": "object",
            "className": "Class",
            "preview": v!({"properties": vec![
                v!({"name": "name", "type": "string", "value": "order"}),
                v!({"name": "qty", "type": "number", "value": 12}),
                v!({"name": "empty", "type": "object", "value": null}),
            ]}),
        });
        assert_eq!(
            browser._from_remoteobject(&object).unwrap().to_string(),
            "Class(name='order', qty=12)"
        );
        // no className: 'object'
        let plain = v!({
            "type": "object",
            "preview": v!({"properties": vec![v!({"name": "a", "type": "number", "value": 1})]}),
        });
        assert_eq!(browser._from_remoteobject(&plain).unwrap().to_string(), "object(a=1)");
    }

    #[test]
    fn test_format_stack() {
        let browser = browser();
        // not a trace: nothing
        assert!(browser._format_stack(&v!({"type": "error"})).is_empty());
        let trace = v!({
            "type": "trace",
            "stackTrace": v!({
                "callFrames": vec![
                    v!({"functionName": "click", "url": "http://127.0.0.1:8069/web.js", "lineNumber": 10, "columnNumber": 4}),
                ],
                "parent": v!({
                    "callFrames": vec![
                        v!({"functionName": "dispatch", "url": "http://127.0.0.1:8069/core.js", "lineNumber": 0, "columnNumber": 9}),
                    ],
                }),
            }),
        });
        assert_eq!(
            browser._format_stack(&trace).join(""),
            "\tat click (http://127.0.0.1:8069/web.js:10:4)\n\
             \tat dispatch (http://127.0.0.1:8069/core.js:0:9)\n"
        );
    }

    #[test]
    fn test_console_formatter_consumes_args() {
        let browser = browser();
        let mut args = vec![
            v!({"type": "string", "value": "world"}),
            v!({"type": "number", "value": 3}),
            v!({"type": "string", "value": "leftover"}),
        ];
        let formatted = {
            let mut formatter = browser.console_formatter(&mut args);
            CONSOLE_FORMAT
                .replace_all("hello %s, %d ok %% %c unknown %x", &mut formatter)
                .into_owned()
        };
        assert_eq!(formatted, "hello world, 3 ok %  unknown %x");
        // the formatter consumed the args it used (%s, %d and the %c styling
        // directive); the unknown %x stays in the string
        assert_eq!(args.len(), 0);
    }

    #[test]
    fn test_console_formatter_without_args_is_identity() {
        let browser = browser();
        let mut args = Vec::new();
        let mut formatter = browser.console_formatter(&mut args);
        let formatted = CONSOLE_FORMAT.replace_all("100% of %s", &mut formatter).into_owned();
        assert_eq!(formatted, "100% of %s");
    }

    #[test]
    fn test_set_future_lifecycle() {
        let future = SettableFuture::new();
        assert!(!future.done());
        let _ = future.set_result(v!({"ok": true}));
        assert!(future.done());
        assert!(!future.cancelled());
        // a second set is an InvalidStateError
        assert_eq!(future.set_result(v!({})), Err(InvalidStateError));
        assert_eq!(future.set_exception(ChromeBrowserException("x".into())), Err(InvalidStateError));

        let cancelled = SettableFuture::new();
        assert!(cancelled.cancel());
        assert!(cancelled.cancelled());
        assert!(cancelled.done());
        // set on a cancelled future is an InvalidStateError too
        assert_eq!(cancelled.set_result(v!({})), Err(InvalidStateError));
    }

    #[tokio::test]
    async fn test_set_future_cross_task() {
        let future = SettableFuture::new();
        let setter = Arc::clone(&future);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            let _ = setter.set_result(v!(42));
        });
        let value = future.result(Some(2.0)).await.unwrap();
        assert_eq!(value.to_i64(), Some(42));

        let failing = SettableFuture::new();
        let _ = failing.set_exception(ChromeBrowserException("boom".to_string()));
        match failing.result(Some(0.1)).await {
            Err(FutureOutcome::Failed(exception)) => assert_eq!(exception.message(), "boom"),
            other => panic!("expected a failed future, got {other:?}"),
        }

        let timing_out = SettableFuture::new();
        assert!(matches!(timing_out.result(Some(0.05)).await, Err(FutureOutcome::Timeout)));
    }

    #[tokio::test]
    async fn test_websocket_send_records_and_registers_the_future() {
        let browser = browser();
        // without a websocket, nothing is sent
        assert!(browser._websocket_send("Runtime.enable", None, true).is_none());
        let no_socket = browser._websocket_request("Runtime.enable", None, 0.1).await.unwrap();
        assert!(no_socket.is_null());
        // with one, the payload carries the id and params, the future is
        // registered under the same id
        let socket = RecordingSocket::new();
        let recorder = socket.clone();
        *browser.ws.lock().unwrap() = Some(Box::new(socket));
        let future =
            browser._websocket_send("Page.navigate", Some(v!({"url": "http://x/"})), true)
                .expect("a future when with_future");
        let sent = recorder.sent();
        assert_eq!(sent.len(), 1);
        let payload: serde_json::Value = serde_json::from_str(&sent[0]).unwrap();
        let id = payload["id"].as_u64().unwrap();
        assert_eq!(payload["method"], "Page.navigate");
        assert_eq!(payload["params"]["url"], "http://x/");
        assert!(browser.responses.lock().unwrap().contains_key(&id));
        // the response settles the future
        let _ = future.set_result(v!({"frameId": "F1"}));
    }

    #[tokio::test]
    async fn test_handle_console_formats_and_fails_on_error() {
        let socket = RecordingSocket::new();
        let browser = ChromeBrowser::for_test("test_http_console", "test successful", Some(Box::new(socket)));
        let console = v!({
            "type": "error",
            "args": vec![
                v!({"type": "string", "value": "failure %s"}),
                v!({"type": "string", "value": "detail"}),
            ],
            "stackTrace": v!({
                "callFrames": vec![
                    v!({"functionName": "fail", "url": "http://127.0.0.1/x.js", "lineNumber": 3, "columnNumber": 7}),
                ],
            }),
        });
        browser.handle_console(&console).unwrap();
        // the error settled the result future with the formatted message
        match browser.result().result(Some(0.1)).await {
            Err(FutureOutcome::Failed(exception)) => {
                assert_eq!(exception.message(), "failure detail");
            }
            other => panic!("expected a failure, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn test_handle_console_success_signal() {
        let browser = ChromeBrowser::for_test("test_http_success", "test successful", None);
        let console = v!({
            "type": "log",
            "args": vec![v!({"type": "string", "value": "test successful"})],
        });
        browser.handle_console(&console).unwrap();
        // the success settled the result future with True (the _check_form
        // task has no websocket to talk to, so no dirty form is found)
        match browser.result().result(Some(1.0)).await {
            Ok(value) => assert_eq!(value, Value::from(true)),
            other => panic!("expected success, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn test_handle_frame_stopped_loading_notifies() {
        let browser = browser();
        let event = Arc::new(tokio::sync::Notify::new());
        browser.frames.lock().unwrap().insert("F1".to_string(), Arc::clone(&event));
        browser.handle_frame_stopped_loading(&v!({"frameId": "F1"})).unwrap();
        // the wait callback was popped and called
        assert!(browser.frames.lock().unwrap().is_empty());
        // an unknown frame is ignored
        browser.handle_frame_stopped_loading(&v!({"frameId": "F2"})).unwrap();
    }

    #[tokio::test]
    async fn test_handle_request_paused_uses_fetch_proxy_for_foreign_urls() {
        let socket = RecordingSocket::new();
        let recorder = socket.clone();
        let browser = ChromeBrowser::for_test("test_http_paused", "test successful", Some(Box::new(socket)));
        // the fonts css requests get the empty-file answer (a 200)
        browser
            .handle_request_paused(&v!({
                "requestId": "R1",
                "request": v!({"url": "https://fonts.googleapis.com/css?family=x"}),
            }))
            .unwrap();
        let payload: serde_json::Value = serde_json::from_str(&recorder.sent()[0]).unwrap();
        assert_eq!(payload["method"], "Fetch.fulfillRequest");
        assert_eq!(payload["params"]["requestId"], "R1");
        assert_eq!(payload["params"]["responseCode"], 200);
        assert_eq!(payload["params"]["body"], "");
        // any other foreign url gets the 404 dict
        browser
            .handle_request_paused(&v!({
                "requestId": "R2",
                "request": v!({"url": "https://www.google.com/analytics.js"}),
            }))
            .unwrap();
        let payload: serde_json::Value = serde_json::from_str(&recorder.sent()[1]).unwrap();
        assert_eq!(payload["method"], "Fetch.fulfillRequest");
        assert_eq!(payload["params"]["responseCode"], 404);
        // a local url is continued
        browser
            .handle_request_paused(&v!({
                "requestId": "R3",
                "request": v!({"url": "http://127.0.0.1:8069/web/login"}),
            }))
            .unwrap();
        let payload: serde_json::Value = serde_json::from_str(&recorder.sent()[2]).unwrap();
        assert_eq!(payload["method"], "Fetch.continueRequest");
        assert_eq!(payload["params"]["requestId"], "R3");
    }

    #[test]
    fn test_save_test_file_validations() {
        // `assert re.fullmatch(r'\w*_', prefix)`
        let err = save_test_file(
            "test_x", b"", "no-underscore", "png", TARGET, "Screenshot", "%f", LogLevel::Runbot, "",
        )
        .unwrap_err();
        assert!(err.to_string().contains("invalid prefix"), "{err}");
        // `assert re.fullmatch(r'[a-z]+', extension)`
        let err = save_test_file(
            "test_x", b"", "sc_", "PNG", TARGET, "Screenshot", "%f", LogLevel::Runbot, "",
        )
        .unwrap_err();
        assert!(err.to_string().contains("invalid extension"), "{err}");
        // `assert re.fullmatch(r'\w+', test_name)`
        let err = save_test_file(
            "test x!", b"", "sc_", "png", TARGET, "Screenshot", "%f", LogLevel::Runbot, "",
        )
        .unwrap_err();
        assert!(err.to_string().contains("invalid test_name"), "{err}");
    }

    #[tokio::test]
    async fn test_save_test_file_writes_under_screenshots() {
        let root =
            std::env::temp_dir().join(format!("odoo_tests_http_{}", encoding::uuid4_str()));
        // the database name comes from the thread (no configured database)
        crate::common::set_thread_dbname(Some("test_db".to_string()));
        odoo::config::update_config(|config| config.screenshots = root.display().to_string());
        save_test_file(
            "test_http_save",
            b"content",
            "sc_",
            "png",
            TARGET,
            "Screenshot",
            "%Y%m%d_%H%M%S_%f",
            LogLevel::Runbot,
            "screenshots",
        )
        .unwrap();
        let db_dir = root.join(get_db_name()).join("screenshots");
        let mut entries = std::fs::read_dir(&db_dir).expect("the directory exists").flatten();
        let path = entries.next().expect("one file").path();
        assert!(
            path.file_name()
                .and_then(|name| name.to_str())
                .map(|name| name.starts_with("sc_") && name.ends_with("_test_http_save.png"))
                .unwrap_or(false),
            "{path:?}"
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"content");
        let _ = std::fs::remove_dir_all(&root);
        std::env::remove_var("OPR_TEST_SCREENSHOTS");
    }

    #[test]
    fn test_process_message_dispatches_results() {
        let socket = RecordingSocket::new();
        let browser = ChromeBrowser::for_test("test_http_process", "test successful", Some(Box::new(socket)));
        let future = browser._websocket_send("Page.navigate", None, true).unwrap();
        let id = {
            let responses = browser.responses.lock().unwrap();
            *responses.keys().next().unwrap()
        };
        // a result message settles the future
        browser.process_message(&v!({
            "id": Value::from(id as i64),
            "result": v!({"frameId": "F"}),
        }));
        browser.runtime_block_on(async {
            let outcome = future.result(Some(0.0)).await;
            assert_eq!(outcome.unwrap().str("frameId").unwrap(), "F");
        });
        // an error message settles it with a ChromeBrowserException
        let future = browser._websocket_send("Page.navigate", None, true).unwrap();
        let id = {
            let responses = browser.responses.lock().unwrap();
            *responses.keys().next().unwrap()
        };
        browser.process_message(&v!({
            "id": Value::from(id as i64),
            "error": v!({"message": "no such frame"}),
        }));
        browser.runtime_block_on(async {
            match future.result(Some(0.0)).await {
                Err(FutureOutcome::Failed(exception)) => {
                    assert_eq!(exception.message(), "no such frame")
                }
                other => panic!("expected a failure, got {other:?}"),
            }
        });
    }

    #[test]
    fn test_ws_winddown_is_tolerant_without_a_socket() {
        // the `_ws_winddown` runs on a browser without a websocket: every
        // request returns None and the future is cancelled
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let browser = browser();
            browser.ws_winddown().await.unwrap();
            assert!(browser.result().cancelled());
        });
    }

    /// Python's `%f` (six microseconds digits) maps to chrono's `%6f`.
    #[test]
    fn test_py_strftime_format_translates_f() {
        assert_eq!(py_strftime_format("%Y%m%d_%H%M%S_%f"), "%Y%m%d_%H%M%S_%6f");
        assert_eq!(py_strftime_format("%f%f"), "%6f%6f");
    }

    impl ChromeBrowser {
        /// Run a future on a scratch runtime (the sync test bodies).
        fn runtime_block_on(&self, future: impl std::future::Future<Output = ()>) {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(future);
        }
    }
}
