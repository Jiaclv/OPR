# sale-tls-const
- Crate: odoo_addon_sale (`crates/addons/sale/src/const.rs`)
- Source: addons/sale/const.py (complete)
- Status: complete

## Ported
- const.rs: `PARAM_CRON_MAPPING` as the static pair table `&[(&str, &str)]`
  with its single Python entry, plus `get(key)` — the Python
  `PARAM_CRON_MAPPING[key]` dict indexing (`None` = the `KeyError`; the
  callers iterate `.items()` or test the key first). Tests: the exact
  Python value (const.py:4), the `.items()` order and the lookup / miss.

## Not ported (todo!() in code)
- none.

## Dropped (no Rust equivalent needed)
- the Python `dict` container itself — a constant table is a `&[(&str, &str)]`
  slice (the repo's shape for constant tables); `.items()` is `PARAM_CRON_MAPPING.iter()`,
  `in` is `.iter().any(..)` and `[]` is `get(..)`.

## Deviations from the Python behaviour
- none beyond the container shape above (insertion order is kept: the slice
  is in the file's order).

## Dependencies added
- none.

## For the integrator
- Consumers to wire when their units land: `sale/__init__.py:16`
  (`_synchronize_crons`, unit sale-hooks) iterates `PARAM_CRON_MAPPING`,
  `models/ir_config_parameter.py:45` (`_get_param_cron_mapping`) returns it
  as-is and indexes by `config.key` — use `r#const::PARAM_CRON_MAPPING` /
  `r#const::get(..)`.
