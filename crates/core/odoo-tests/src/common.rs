//! Port of `odoo/tests/common.py` (unit: tests-common): the Odoo base test
//! cases and the helpers the addons' tests are written with.
//!
//! The unit carries the parts of the Python file the other units build on
//! (the ranges refer to `odoo/tests/common.py`):
//!
//! - L1-372 — the module-level helpers and globals: `get_db_name`,
//!   `standalone_tests` / `standalone`, the registry test lock,
//!   `release_test_lock`, `flushing_cursor`, `test_xsd`, `new_test_user`,
//!   `loaded_demo_data`, `RecordCapturer`, `_enter_context`,
//!   `_normalize_arch_for_assert` and the module constants — in
//!   [`helpers`];
//! - L565-1184 — `DummyRLock` and `BaseCase` — in [`base_case`];
//! - L1187-1197 — `CrossModule` — in [`cross_module`];
//! - L1200-1302 — the comparison helpers `Like`, `QueryLike`,
//!   `WhitespaceInsensitive` and `Approx` — in [`matchers`];
//! - L1305-1530 — `TransactionCase` — in [`transaction_case`];
//! - L3076-3215 — `no_retry`, `users`, `warmup`, `can_import`, `tagged`,
//!   `freeze_time` — in [`decorators`].
//!
//! Not ported here (unit tests-http): L373-562 (`BlockedRequest`,
//! `MockHTTPClient`) and L1533-3073 (`ChromeBrowserException`, `run`,
//! `save_test_file`, `ChromeBrowser`, `NoScreencast`, `Screencaster`,
//! `_find_executable`, `Opener`, `Response`, `Transport`,
//! `JsonRpcException`, `HttpCase`).
//!
//! Python inherits `BaseCase` from `unittest.TestCase` and `TransactionCase`
//! from `BaseCase`; Rust has no inheritance, so the port composes: a
//! [`BaseCase`] owns a [`crate::case::TestCase`], a [`TransactionCase`]
//! owns a [`BaseCase`], and `Deref` chains the method surface (see the
//! status file for the exact shapes the other units build against).

#[path = "common/helpers.rs"]
pub mod helpers;
#[path = "common/base_case.rs"]
pub mod base_case;
#[path = "common/cross_module.rs"]
pub mod cross_module;
#[path = "common/matchers.rs"]
pub mod matchers;
#[path = "common/transaction_case.rs"]
pub mod transaction_case;
#[path = "common/decorators.rs"]
pub mod decorators;

pub use base_case::{
    default_test_tags, registry_patched, set_registry_readonly_mode, set_registry_patched,
    test_cursor_lock_timeout, test_module_of, BaseCase, DummyRLock, CaseBody,
};
pub use cross_module::CrossModule;
pub use decorators::{
    can_import, class_freeze_time, freeze_time_set_class, no_retry, retry_enabled, tagged, users,
    warmup, FreezeTime, UsersFn,
};
pub use helpers::{
    flushing_cursor, get_db_name, loaded_demo_data, new_test_user, registry_test_lock,
    release_test_lock, set_thread_dbname, standalone, test_xsd, _enter_context,
    _normalize_arch_for_assert, ContextManager, RecordCapturer, ADMIN_USER_ID, BROWSER_WAIT,
    CHECK_BROWSER_ITERATIONS, CHECK_BROWSER_SLEEP, DEFAULT_SUCCESS_SIGNAL, DISABLE_TIMEOUTS, HOST,
    IGNORED_MSGS, TEST_CURSOR_COOKIE_NAME,
};
pub use matchers::{Approx, Like, QueryLike, Rounding, WhitespaceInsensitive};
pub use transaction_case::TransactionCase;
