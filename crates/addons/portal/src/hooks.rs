//! Port of `odoo/addons/portal/__init__.py` (unit portal-hooks).
//!
//! The only statement of the Python file is the module-level registration of
//! the `slug` template global (portal/__init__.py:7-9):
//!
//! ```python
//! template_env_globals.update({
//!     'slug': lambda value: request.env['ir.http']._slug(value)  # noqa: PLW0108
//! })
//! ```
//!
//! It mutates `template_env_globals` of `odoo/tools/rendering_tools.py` — the
//! globals dict of the template rendering engine. The port keeps that dict
//! only as the names constant
//! `odoo_tools::rendering_tools::TEMPLATE_ENV_GLOBALS` (unit tools-f): the
//! jinja2 environment it belongs to is not ported, and the QWeb engine that
//! resolves `slug` at render time is the base-ir-qweb units. A callable also
//! cannot travel through a `Value`. The registration therefore stays a
//! `todo!()` (see [`register_slug_template_global`]); it will be wired by
//! whoever ports the rendering engine's globals registry, together with
//! `odoo.http.request` and `ir.http._slug`.
//!
//! The manifest of portal names no lifecycle hook (`pre_init_hook`,
//! `post_init_hook`, `uninstall_hook`), so `hooks()` is empty.

// The unit convention: every file starts with the prelude import. Nothing of
// it is used yet (the addon names no hook and the statement above is a
// `todo!()`).
#[allow(unused_imports)]
use odoo::prelude::*;

use odoo_orm::addon::AddonHooks;

/// The module-level statement of `portal/__init__.py:7`: register `slug` in
/// `odoo.tools.rendering_tools.template_env_globals`. Raises until the
/// rendering engine provides the globals registry.
#[allow(dead_code)]
pub fn register_slug_template_global() {
    todo!(
        "TODO(port): portal/__init__.py:7 template_env_globals is not a runtime registry in the \
         port (the jinja2 environment is not ported and odoo_tools::rendering_tools keeps only \
         the names); the callable needs odoo.http.request and ir.http._slug (unit base-ir-qweb)"
    )
}

/// The lifecycle hooks the manifest of the addon names (`pre_init_hook`,
/// `post_init_hook`, `uninstall_hook`); `None` where it names none — portal
/// names none.
pub fn hooks() -> AddonHooks {
    AddonHooks::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_manifest_names_no_hook() {
        // portal/__manifest__.py declares no pre_init_hook / post_init_hook /
        // uninstall_hook
        let hooks = hooks();
        assert!(hooks.pre_init.is_none());
        assert!(hooks.post_init.is_none());
        assert!(hooks.uninstall.is_none());
    }
}
