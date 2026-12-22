//! Port of `odoo/addons/account/controllers/webmanifest.py` (unit
//! account-ctl-download_docs).
//!
//! ```python
//! from odoo.addons.web.controllers import webmanifest
//!
//! class WebManifest(webmanifest.WebManifest):
//!     def _has_share_target(self):
//!         return True
//! ```
//!
//! The Python class only overrides one helper of `web.controllers.webmanifest`
//! (`web/controllers/webmanifest.py:203`, unit web-ctl-session): the
//! `/web/manifest.webmanifest` handler of `web` consults it when it builds the
//! manifest (`if self._has_share_target(): manifest['share_target'] = {...}`).
//! The port has no controller inheritance (docs/HTTP_DESIGN.md §3): the
//! override is the function below — INTEGRATION: make `web`'s
//! `_get_webmanifest` resolve the most-derived `_has_share_target` of the
//! installed addons, exactly like the routing map merges the `Route`s of an
//! override chain.

/// `_has_share_target(self)`: whether the web manifest advertises a PWA share
/// target — always `true` in `account`.
pub fn _has_share_target() -> bool {
    true
}

#[cfg(test)]
mod tests {
    /// `_has_share_target`: the account override answers `true` (the `web`
    /// base answers `false`).
    #[test]
    fn test_has_share_target() {
        assert!(super::_has_share_target());
    }
}
