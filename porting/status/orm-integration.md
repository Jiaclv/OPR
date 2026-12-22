# orm-integration
- Crate: odoo-orm (crate-level integration of the two unit waves: the lead's finishing pass over the three integration passes A/B/C)
- Source: odoo/orm/models.py, fields.py, fields_relational.py, fields_binary.py, fields_properties.py, fields_textual.py, fields_misc.py, domains.py, query.py, registry.py, model_classes.py (via the port files)
- Status: partial — the crate compiles with zero warnings and its test suite is green; the remaining `todo!()` are listed in `orm-integration-b.md` and `orm-integration-c.md`
## Ported
- The three integration passes (A: fields/query side, B: write/create/read/search side, C: access/onchange/import-export/registry) wired the unit `todo!()` whose waiter had landed: `crates/core/odoo-orm/**` (+5245/-1120 lines). B and C describe their own work in their status files; A had not written one when the workers were stopped by the plan's usage cap.
- Lead's finishing pass (`c.cmd check -p odoo-orm`, `c.cmd test -p odoo-orm --no-fail-fast`):
  - fields_binary.rs: the missing `Id` import, a borrow and two `.into()` of `vals!`.
  - async recursion cycles cut with `Box::pin` (fields_properties.rs `write` → `Records::set`; models_recordset.rs `field_write` → `fields_relational::write`, `field_set` → the new parents' `set`; fields_relational.rs `create` → `write_batch`).
  - models_fields_access.rs `uses_base_method`: `std::ptr::fn_addr_eq` instead of a function-pointer `==` (a warning since rustc 1.85).
  - models_search.rs `push_order_groupby`: wired to `Query::push_order_groupby` (query.rs); models_read_group.rs `_read_group_orderby` ports the `_order_groupby` bookkeeping of models.py:2258-2262.
  - fields.rs `setup_attrs`: `store` is made concrete — `Some(true)` for a plain field (Python `Field.store = True`, fields.py:289). The crate read the flag both ways (`store == Some(true)` in about 90 places, `store.unwrap_or(true)` in 6), and the addon units declare stored fields without `.store(true)` (e.g. `ir_attachment.rs`: 20 fields, 0 `.store(true)`), so every such field was seen as non-stored by the core. This is the Python behaviour; the tests that relied on `None` meaning non-stored now say `.store(false)`.
  - models_recordset.rs `field_get`: `Id.__get__` (fields_misc.py:102) is its own getter — the record id, no access check, cache or fetch; `field_set` on `id` refuses (fields_misc.py:117). Reading `record.id` of a real record used to go to the database.
  - fields_textual.rs `base_string_write`: the non-translated branch of `BaseString.write` (fields_textual.py:324-326) uses the base `Field.write`; every plain `Char`/`Text`/`Html` write used to hit the `todo!` of the translated branch.
  - model_class.rs / model_classes.rs: `ModelMeta::check_company_auto` (`_check_company_auto`, models.py:493) and the composition of it and of `allow_sudo_commands` from the definitions; models_write.rs `check_company_auto` reads it.
  - models_schema.rs `_sql_error_to_message_generic`: the fallback on the exception text (models.py:2674) when no message is built for the kind.
  - environments.rs `Environment::null_cursor` (a `Cursor::null` fixture for the tests that go through flush/commit); `odoo` crate sql_db.rs: `Cursor::now()` on a null cursor is the UTC clock.
  - The tests written against the unit `todo!()` messages were rewritten to the real behaviour (the fetch on a detached cursor fails with "Cursor already closed", the null cursor runs the path to the end, the registered forms are exercised where Python has the method).
## Not ported (todo!() in code)
- See `orm-integration-b.md` ("Not ported") and `orm-integration-c.md` ("Not ported") — the waiters are the base addon (`ir.access`, `res.currency._current_rate_sql`, `get_lang`), `odoo-modules` (`StoredTranslations`, `Manifest`, `db::is_initialized`), the compute_sql / Index table objects and a few Python features with no equivalent.
- fields_textual.rs `base_string_write`: the translation-aware path of a translated field (fields_textual.py:328-380).
## Dropped (no Rust equivalent needed)
- (see the two per-pass status files)
## Deviations from the Python behaviour
- `TableSQL::get` (the synchronous `table[field]`) answers a plain stored column without the `check_field_access` of `Field.to_sql`; the related / company-dependent cases need `get_field_sql`.
- The null cursor of the test fixtures: `now()` is the clock, every statement succeeds and selects nothing.
## Dependencies added
- sha1, hex (crates/core/odoo-orm/Cargo.toml, both `{ workspace = true }`, by pass B)
## For the integrator
- The unit crates' shims are snapshots of git HEAD: regenerate the addon unit crates (`porting\scripts\make_unit_crates.cmd <unit>`) after this commit so that the base units see the integrated ORM (`check_access` through the chain, `search`, `search_fetch`, the real `_has_onchange`, the `store` default).
- When passes A/B/C are resumed after the cap: tell them the crate is green and that the lead changed files of theirs (fields.rs, fields_binary.rs, fields_textual.rs, fields_properties.rs, fields_relational.rs, models_recordset.rs, models_read_group.rs, models_schema.rs, models_search.rs, model_class.rs, model_classes.rs, query.rs, records.rs, environments.rs, registry.rs, models_company.rs, models_create.rs, models_write.rs, models_misc.rs, models_onchange.rs, models_recompute.rs, models_translations.rs, models_import_export.rs — mostly test modules); their job is then only to update their status files and to port the remaining `todo!()` whose waiter has landed since.
- The addon units that declared stored fields without `.store(true)` are right (Python default); keep it that way and do not add `.store(true)` everywhere.
