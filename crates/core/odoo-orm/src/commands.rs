//! Port of `odoo/orm/commands.py` (unit: orm-domain).
//!
//! Python's `Command` is an `IntEnum`: the members are the numeric codes of
//! the relational-field commands, and the classmethods build the command
//! triples. The Rust port re-uses the `Command` enum of the base crate
//! (`odoo::value::Command`, codes 0-6, with `Command::code()` for the
//! numeric value) and the builders are free functions — Rust cannot add
//! methods to a foreign type — returning [`CommandValue`] triples.

use odoo::prelude::*;

use crate::types::CommandValue;

/// The commands of one2many / many2many fields (`odoo.orm.commands.Command`).
///
/// Those fields expect a special command to manipulate the relation they
/// implement. Internally, each command is a 3-elements tuple where the first
/// element is a mandatory integer that identifies the command, the second
/// element is either the related record id to apply the command on (commands
/// update, delete, unlink and link) either 0 (commands create, clear and
/// set), the third element is either the ``values`` to write on the record
/// (commands create and update) either the new ``ids`` list of related
/// records (command set), either 0 (commands delete, unlink, link, and
/// clear). This triplet is aliased as [`CommandValue`].
///
/// Rust code crafts new commands via the functions of this module, and
/// compares the first element of existing commands against the constants
/// `Command::Create`, ... Over RPC, the literal 3-elements tuples are used
/// instead, with the integer identifier of the command as first element
/// (`Command::code` gives the number of each constant).
pub use odoo::value::Command;

/// `Command.create(values)`
///
/// Create new records in the comodel using ``values``, link the created
/// records to ``self``.
///
/// In case of a many2many relation, one unique new record is created in the
/// comodel such that all records in `self` are linked to the new record.
///
/// In case of a one2many relation, one new record is created in the comodel
/// for every record in ``self`` such that every record in ``self`` is linked
/// to exactly one of the new records.
///
/// Return the command triple `(CREATE, 0, values)`.
pub fn create(values: Object) -> CommandValue {
    (Command::Create, 0, Value::Object(values))
}

/// `Command.update(id, values)`
///
/// Write ``values`` on the related record.
///
/// Return the command triple `(UPDATE, id, values)`.
pub fn update(id: i64, values: Object) -> CommandValue {
    (Command::Update, id, Value::Object(values))
}

/// `Command.delete(id)`
///
/// Remove the related record from the database and remove its relation with
/// ``self``.
///
/// In case of a many2many relation, removing the record from the database may
/// be prevented if it is still linked to other records.
///
/// Return the command triple `(DELETE, id, 0)`.
pub fn delete(id: i64) -> CommandValue {
    (Command::Delete, id, Value::Int(0))
}

/// `Command.unlink(id)`
///
/// Remove the relation between ``self`` and the related record.
///
/// In case of a one2many relation, the given record is deleted from the
/// database if the inverse field is set as ``ondelete='cascade'``. Otherwise,
/// the value of the inverse field is set to False and the record is kept.
///
/// Return the command triple `(UNLINK, id, 0)`.
pub fn unlink(id: i64) -> CommandValue {
    (Command::Unlink, id, Value::Int(0))
}

/// `Command.link(id)`
///
/// Add a relation between ``self`` and the related record.
///
/// Return the command triple `(LINK, id, 0)`.
pub fn link(id: i64) -> CommandValue {
    (Command::Link, id, Value::Int(0))
}

/// `Command.clear()`
///
/// Remove all records from the relation with ``self``. It behaves like
/// executing the `unlink` command on every record.
///
/// Return the command triple `(CLEAR, 0, 0)`.
pub fn clear() -> CommandValue {
    (Command::Clear, 0, Value::Int(0))
}

/// `Command.set(ids)`
///
/// Replace the current relations of ``self`` by the given ones. It behaves
/// like executing the ``unlink`` command on every removed relation then
/// executing the ``link`` command on every new relation.
///
/// Return the command triple `(SET, 0, ids)`.
pub fn set(ids: Vec<i64>) -> CommandValue {
    (Command::Set, 0, Value::from_vec(ids))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_codes() {
        assert_eq!(Command::Create.code(), 0);
        assert_eq!(Command::Update.code(), 1);
        assert_eq!(Command::Delete.code(), 2);
        assert_eq!(Command::Unlink.code(), 3);
        assert_eq!(Command::Link.code(), 4);
        assert_eq!(Command::Clear.code(), 5);
        assert_eq!(Command::Set.code(), 6);
    }

    #[test]
    fn command_triples() {
        let values = vals! {"name": "desk"};
        assert_eq!(create(values.clone()), (Command::Create, 0, Value::Object(values)));
        let values = vals! {"name": "chair"};
        assert_eq!(update(42, values.clone()), (Command::Update, 42, Value::Object(values)));
        assert_eq!(delete(42), (Command::Delete, 42, v!(0)));
        assert_eq!(unlink(42), (Command::Unlink, 42, v!(0)));
        assert_eq!(link(42), (Command::Link, 42, v!(0)));
        assert_eq!(clear(), (Command::Clear, 0, v!(0)));
        assert_eq!(set(vec![42, 43]), (Command::Set, 0, v!([42, 43])));
    }
}
