# digest-ctl-portal
- Crate: odoo_addon_digest (`crates/addons/digest/src/controllers/portal.rs` +
  `controllers/tests.rs`)
- Source: addons/digest/controllers/portal.py
- Status: complete — the three routes of `DigestController` are registered and
  both handler cores are fully ported; the only gap is the shim's non-`Send`
  `Request::render` future (see Deviations).

## Ported
- portal.rs: the three handlers `digest_unsubscribe_oneclick`,
  `digest_unsubscribe` and `digest_set_periodicity` (route-argument binding
  with the Python defaults — `token`/`user_id`/`one_click` optional,
  `periodicity='weekly'`), and `defs()` with the three `Route`s in decorator
  order (`/digest/<int:digest_id>/unsubscribe_oneclik` POST csrf=False
  website, `/digest/<int:digest_id>/unsubscribe` GET+POST website, and
  `/digest/<int:digest_id>/set_periodicity` auth='user' website; `csrf=None`
  where the decorator does not set it — the per-type default).
- `unsubscribe_core` (portal.py:41-60): the rfc8058 one-click guard
  (`one_click and int(one_click)` with the POST-only check, `ValueError` on a
  non-number), the `browse(digest_id).exists()` sudo digest, the new-style
  token branch (`_get_unsubscribe_token(int(user_id))` + `tools.consteq`
  through `odoo_tools::misc::consteq_str`, the NotFound on a mismatch,
  `_action_unsubscribe_users(res.users.sudo().browse(int(user_id)))`), the
  old authenticated branch (`action_unsubscribe` for a logged-in non-share
  user without token/user_id) and the final `else → NotFound`.
- `set_periodicity_core` (portal.py:63-70): the `base.group_erp_manager`
  check (Forbidden), the periodicity membership check (`ValueError`
  `Invalid periodicity set on digest` → `OdooError::internal`), the
  `action_set_periodicity` call and the `/odoo/digest.digest/{id}` redirect
  URL (an empty digest yields `None` in the URL, like the Python f-string).
- Tests (6, all passing): the route table against the Python decorators, the
  one-click guard truth table (incl. the `int()` ValueError), the NotFound of
  an unknown digest without token, the Forbidden without the ERP-manager
  group, the invalid-periodicity ValueError and the control flow of the
  applied periodicity — the cores run on a `Cursor::null` environment with
  `res.users.has_group` / `digest.digest.action_set_periodicity` stubs (the
  real methods are other units).

## Not ported (todo!() in code)
- none — every line of portal.py is ported.

## Dropped (no Rust equivalent needed)
- `from werkzeug.exceptions import Forbidden, NotFound` — the port raises
  `OdooError::access` (HTTP 403) with werkzeug's default Forbidden description
  and `OdooError::missing` / `req.not_found(None)` (HTTP 404) with the
  werkzeug default NotFound description.
- The `Controller` class machinery — controllers are data (`Route` entries,
  docs/HTTP_DESIGN.md §3).

## Deviations from the Python behaviour
- `digest_unsubscribe_oneclick` returns an empty `Response` with status 200
  (`Response(status=200)` in Python); the MUA only reads the status.
- `request.render('digest.portal_digest_unsubscribed', {...})` is the lazy
  branch of `Request::render` inlined (`Response::new` +
  `set_default(template, qcontext, None)`): the shim's `render` future is not
  `Send` (its non-lazy branch borrows the non-`Sync` `Response`), which the
  handler contract (`BoxedHandler: Send`) forbids. The rendering itself stays
  the dispatcher's `post_dispatch` job, exactly as for a lazy Python render.
  INTEGRATION: call `req.render(..)` again once the shim's future is `Send`.
- The digest recordset of the render context travels as ids (`digest`: id
  list / `False`, contract §14); the template reads it through `browse`.
- `digest_unsubscribe_oneclick` calls the unsubscribe core with `one_click`
  absent (Python passes only `digest_id, token, user_id` to
  `self.digest_unsubscribe`), so the deprecated flag of the form is ignored on
  that route.

## Dependencies added
- none.

## For the integrator
- Switch the `digest_unsubscribe` handler back to
  `req.render("digest.portal_digest_unsubscribed", Some(qcontext), true)`
  once `odoo_http::requestlib::Request::render` is `Send`.
- Runtime model calls (all dynamic, nothing to rewrite):
  `digest.digest._get_unsubscribe_token` / `_action_unsubscribe_users` /
  `action_unsubscribe` / `action_set_periodicity` (unit digest-mdl-digest),
  `res.users.has_group` / the `share` field (the base addon's res.users with
  the digest extension).

## Integration pass (digest-integration, 2026-12-25)
- The crate compiled and tested as a whole: `u.cmd digest-integration test`
  19 passed (this unit's 6 included), 0 failed; the check is warning-free.
- **No code change in this file**: the `req.render(..)` switch-back the
  INTEGRATION note asked for is still blocked — the snapshot's
  `Request::render` future is still not `Send` (`ResponseBody::Stream(
  axum::body::Body)` makes `Response` `!Sync`, and the non-lazy branch
  holds the `Response` across an await). The inlined lazy-render form
  stays.
