# orm-tables
- Crate: odoo-orm
- Source: orm/table_objects.py
- Status: partial
## Ported
- table_objects.rs: `TableObject` (`name` / `message` / `module` (Python `_module`) / `kind`), `Constraint` and `Index` / `UniqueIndex` as [`TableObjectKind`] variants with the `constraint` / `index` / `unique_index` constructors (names are explicit constructor arguments, like `FieldDef` builders); `get_definition` (both Python overrides, `UNIQUE INDEX <def>` composition and the empty-definition case), `full_name` (table + name through `sql.make_identifier`, the unnamed assert becomes an `OdooError::internal`), `get_error_message`, `apply_to_database` / `matches_database` (the Constraint/Index SQL against the database via `odoo_tools::sql::{constraint_definition, drop_constraint, add_constraint, index_definition, drop_index, add_index}` — see the todo! below for the post_constraint part), `Display` for `__str__`, `PartialEq`/`Clone` by value, the `_not_null` PostgreSQL 18 warning of `Constraint.__set_name__` (moved to the `constraint` constructor).
## Not ported (todo!() in code)
- `TableObject::apply_to_database` — the final `model.pool.post_constraint(...)` call (`odoo_tools::sql::add_constraint` / `add_index` closure): `Registry.post_constraint` (registry.py:790) is unit orm-core and not referenceable from this unit (table_objects.rs, todo at the Python lines 140 and 200)
- `IndexDefinitionType` callable form (`Callable[[Registry], str]`) and callable `ConstraintMessageType` (`Callable[[Environment, Diagnostics | None], str]`) — `Registry` / `Environment` are unit orm-core; only the string forms are carried (the types are currently `pub type ... = String`, documented in code)
## Dropped (no Rust equivalent needed)
- `__set_name__` hook as such — Rust has no class attributes; the name is a constructor argument (precedent: `FieldDef::char("name")`). The two asserts on the raw attribute name ("must start with `_`", "must not be mangled") are Python attribute machinery with no equivalent; the `_not_null` warning and `self.name = name[1:]` semantics are kept (see Ported)
- `__set_name__`'s registration `owner._table_object_definitions.append(self)` / `self._module = owner._module` — belongs to the model-class machinery (see For the integrator)
- module-level `typing` / `warnings` imports and the `TYPE_CHECKING` block — import mapping only
## Deviations from the Python behaviour
- `apply_to_database` / `matches_database` take `(cr: &Cursor, table: &str)` instead of `model: BaseModel` (the recordset / `Environment` / `Registry` types belong to unit orm-core); `full_name` takes the table name
- `get_definition` drops the `registry` parameter (only the callable index definitions need it) and returns `String`
- `get_error_message` drops the `model` / `diagnostics` parameters (only the callable message form needs them)
- `Display` (`__str__`) formats the strings in single quotes like Python reprs but does not reproduce Python's escaping rules
## Dependencies added
- none (`odoo-tools` is already a dependency of odoo-orm)
## For the integrator
- `crates/core/odoo-orm/src/lib.rs` needs `pub use odoo_tools;` so that the `use crate::odoo_tools as odoo_tools;` import of this file (same pattern as `utils.rs` of unit orm-domain) resolves in the real crate
- the model-class machinery (units orm-core / orm-registry, `model_classes.py:493` equivalent) must collect the `TableObject`s declared by each `ModelDef` and set `TableObject::module` from the declaring module (Python `__set_name__`)
- when `Registry` (unit orm-core) is available, replace the two `todo!()` in `apply_to_database` with `registry.post_constraint(cr, closure, key)` calls; the intended closures are spelled out in the comments right above the `todo!()`s (they use `odoo_tools::sql::add_constraint` / `add_index`)
- the task description listed `check_object_name` / `check_pg_name`, `_init`, `add`, `drop`, `exists`, `definition`, `_reflect`, `rename`, `_rename`, `copy`/`deepcopy` — none of these exist in the current `odoo/orm/table_objects.py` (242 lines; it contains `TableObject` / `Constraint` / `Index` / `UniqueIndex` only). Ported what the file actually contains; nothing calls `crate::utils` from it, so no `utils` todo! was needed
- tests: 8 unit tests, no database needed (apply_to_database / matches_database need a live PostgreSQL and are not exercised by tests)
