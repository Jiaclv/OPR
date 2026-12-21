//! Port of `odoo/orm/types.py` (unit: orm-domain).
//!
//! The type aliases the ORM shares across its modules. The Python file also
//! imports `Domain`, `Environment`, `Field`, `BaseModel` and `Registry` for
//! its annotations; those types belong to the later units of the ORM port, so
//! the alias that needs one (`DomainType`) is expressed with the dynamic
//! `Value` for now, and `ModelType` has no equivalent at all (see the module
//! docs of `commands` for `Command`, of `identifiers` for `IdType`).
//!
//! `ModelType = TypeVar("ModelType", bound=BaseModel)` is dropped: the Rust
//! ORM is not generic over model classes, its methods take the `Records`
//! recordset (docs/ORM_DESIGN.md §6) and the model is identified by name.

use odoo::prelude::*;

use crate::commands::Command;

/// `DomainType = Domain | list[str | tuple[str, str, Any]]`: a search domain
/// in its raw form. The typed APIs of the ORM take the normalized `Domain`
/// (`domains.rs`, unit step 2 of orm-domain); this alias marks the dynamic
/// values that may still hold a raw domain list, e.g. arguments coming from
/// RPC.
pub type DomainType = Value;

/// `ContextType = Mapping[str, Any]`: an environment context.
pub type ContextType = Object;

/// `ValuesType = dict[str, Any]`: a mapping of field values.
pub type ValuesType = Object;

/// `CommandValue = tuple[Command, int, Literal[0] | ValuesType | Collection[int]]`:
/// the 3-elements tuple of a one2many / many2many command; the third element
/// is the `values` to write (create, update), the new `ids` list (set), or
/// `0` (delete, unlink, link, clear). See the builders in [`crate::commands`].
pub type CommandValue = (Command, i64, Value);
