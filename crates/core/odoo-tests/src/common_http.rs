//! Port of `odoo/tests/common.py` L373-562 and L1533-3073 (unit: tests-http):
//! the HTTP-side helpers of the test framework — the mocked requests client,
//! the headless browser (`ChromeBrowser`), the screencasts and `HttpCase`.
//!
//! The unit carries the parts of the Python file unit tests-common does not
//! (the ranges refer to `odoo/tests/common.py`):
//!
//! - L373-562 — `BlockedRequest` and `MockHTTPClient` — in [`mock_client`];
//! - L1533-1567 — `ChromeBrowserException`, `run`, `save_test_file` — in
//!   [`chrome`];
//! - L1581-2393 — `ChromeBrowser` — in [`chrome`];
//! - L2395-2498 — `NoScreencast`, `Screencaster` — in [`screencast`];
//! - L2502-2534 — `_find_executable` — in [`executable`];
//! - L2537-2619 — `Opener`, `Response`, `Transport`, `JsonRpcException` — in
//!   [`opener`];
//! - L2622-3073 — `HttpCase` — in [`http_case`].
//!
//! Two files carry the stand-ins of the Python libraries the unit replaces
//! (see the status file, "Deviations"):
//!
//! - [`url_utils`] — the `urllib.parse` functions common.py imports
//!   (`urlsplit`, `urljoin`, `parse_qsl`, `urlencode`, `urlunsplit`);
//! - [`encoding`] — the `binascii`/`uuid` stand-ins (the crate carries no
//!   `base64`/`uuid` dependency; the integrator replaces them).
//!
//! Python inherits `HttpCase` from `TransactionCase`; like the other units of
//! this crate the port composes (`HttpCase` owns a [`crate::common::TransactionCase`])
//! and `Deref`s to it.

#[path = "common_http/url_utils.rs"]
pub mod url_utils;
#[path = "common_http/encoding.rs"]
pub mod encoding;
#[path = "common_http/mock_client.rs"]
pub mod mock_client;
#[path = "common_http/chrome.rs"]
pub mod chrome;
#[path = "common_http/screencast.rs"]
pub mod screencast;
#[path = "common_http/executable.rs"]
pub mod executable;
#[path = "common_http/opener.rs"]
pub mod opener;
#[path = "common_http/http_case.rs"]
pub mod http_case;

pub use chrome::{save_test_file, ChromeBrowser, ChromeBrowserException, LogLevel};
pub use encoding::{a2b_base64, b64encode, uuid4_str};
pub use executable::_find_executable;
pub use http_case::HttpCase;
pub use mock_client::{BlockedRequest, MockHTTPClient, MockResponse, PreparedRequest};
pub use opener::{JsonRpcException, Opener, Response, Transport};
pub use screencast::{NoScreencast, Screencast, Screencaster};
pub use url_utils::SplitResult;
