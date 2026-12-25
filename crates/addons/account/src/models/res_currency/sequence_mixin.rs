//! Port of `odoo/addons/account/models/sequence_mixin.py` (unit
//! account-mdl-res_currency): `SequenceMixin` (`sequence.mixin`) — the
//! editable sequence mechanism `account.move`, `account.payment` and the
//! bank statements build their `name` on. This module holds the `ModelDef`
//! description; the method bodies live in [`super::sequence_methods`] and the
//! pattern matching in [`super::sequence_regex`].
//!
//! The Python class attributes (`_sequence_field`, `_sequence_date_field`,
//! `_sequence_index` and the five `_sequence_*_regex` patterns) are
//! registered as methods so a subclass override (e.g. `account.move`
//! setting `_sequence_index = "journal_id"`, account_move.py:89, and the
//! `sequence_override_regex` properties, account_move.py:93-111) takes
//! precedence through the dynamic dispatch — see the status file.

use std::sync::Arc;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
/// `class SequenceMixin(models.AbstractModel)` (sequence_mixin.py:18):
/// mechanism used to have an editable sequence number.
///
/// Be careful of how you use this regarding the prefixes. More info in the
/// docstring of _get_last_sequence.
pub struct SequenceMixin;

impl ModelDef for SequenceMixin {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("sequence.mixin")      // _name
            .abstract_()                      // models.AbstractModel
            .description("Automatic sequence") // _description
        // the class attributes `_sequence_field = "name"`,
        // `_sequence_date_field = "date"` and `_sequence_index = False`
        // (sequence_mixin.py:28-30) are registered as methods below
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("sequence_prefix").compute("_compute_split_sequence").store(true),
            FieldDef::integer("sequence_number").compute("_compute_split_sequence").store(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("init", init),
            // the class attributes, resolvable per model through the dispatch
            Method::new("_sequence_field", _sequence_field),
            Method::new("_sequence_date_field", _sequence_date_field),
            Method::new("_sequence_index", _sequence_index),
            Method::new("_sequence_year_range_monthly_regex", _sequence_year_range_monthly_regex),
            Method::new("_sequence_year_range_regex", _sequence_year_range_regex),
            Method::new("_sequence_monthly_regex", _sequence_monthly_regex),
            Method::new("_sequence_yearly_regex", _sequence_yearly_regex),
            Method::new("_sequence_fixed_regex", _sequence_fixed_regex),
            // the methods of the mixin, in the Python file order
            Method::new("_get_sequence_cache", _get_sequence_cache),
            Method::new("write", write),
            Method::new("_get_sequence_date_range", _get_sequence_date_range),
            Method::new("_must_check_constrains_date_sequence", _must_check_constrains_date_sequence),
            Method::new("_year_match", _year_match),
            Method::new("_truncate_year_to_length", _truncate_year_to_length),
            Method::new("_sequence_matches_date", _sequence_matches_date),
            // `@api.constrains(lambda self: (self._sequence_field,
            //  self._sequence_date_field))` — the port registers the default
            // field names (see the status file, Deviations)
            Method::new("_constrains_date_sequence", _constrains_date_sequence).constrains(&["name", "date"]),
            // `@api.depends(lambda self: [self._sequence_field])` — the
            // default `name` (see the status file, Deviations)
            Method::new("_compute_split_sequence", _compute_split_sequence).depends(&["name"]),
            // @api.model
            Method::new("_deduce_sequence_number_reset", _deduce_sequence_number_reset).model(),
            Method::new("_validate_fiscalyear_difference", _validate_fiscalyear_difference),
            Method::new("_make_regex_non_capturing", _make_regex_non_capturing),
            Method::new("_get_last_sequence_domain", _get_last_sequence_domain),
            Method::new("_get_starting_sequence", _get_starting_sequence),
            Method::new("_get_last_sequence", _get_last_sequence),
            Method::new("_get_sequence_format_param", _get_sequence_format_param),
            Method::new("_locked_increment", _locked_increment),
            Method::new("_set_next_sequence", _set_next_sequence),
            Method::new("_get_next_sequence_format", _get_next_sequence_format),
            Method::new("_is_last_from_seq_chain", _is_last_from_seq_chain),
            Method::new("_is_end_of_seq_chain", _is_end_of_seq_chain),
        ]
    }
}

// The method bodies live in the sibling module, registered here by name.
use super::sequence_methods::{
    _compute_split_sequence, _constrains_date_sequence, _deduce_sequence_number_reset,
    _get_last_sequence, _get_last_sequence_domain, _get_next_sequence_format, _get_sequence_cache,
    _get_sequence_date_range, _get_sequence_format_param, _get_starting_sequence, _is_end_of_seq_chain,
    _is_last_from_seq_chain, _locked_increment, _make_regex_non_capturing, _must_check_constrains_date_sequence,
    _sequence_matches_date, _sequence_date_field, _sequence_field, _sequence_index,
    _sequence_year_range_monthly_regex, _sequence_year_range_regex, _sequence_monthly_regex,
    _sequence_yearly_regex, _sequence_fixed_regex, _set_next_sequence, _truncate_year_to_length,
    _validate_fiscalyear_difference, _year_match, init, write,
};

#[allow(dead_code)] // kept for the real-crate API / not-yet-integrated units
/// The classes of this unit file: the mixin itself.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(SequenceMixin)]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::sequence_regex;

    #[test]
    fn test_meta_describes_the_python_mixin() {
        let def = SequenceMixin;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("sequence.mixin"));
        assert!(meta.abstract_);
        assert_eq!(meta.description.as_deref(), Some("Automatic sequence"));
    }

    #[test]
    fn test_fields_are_the_stored_split_fields() {
        let fields = SequenceMixin.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["sequence_prefix", "sequence_number"]);
        for field in &fields {
            assert_eq!(field.compute.as_ref().and_then(odoo_orm::fields::MethodSpec::as_name), Some("_compute_split_sequence"));
            assert_eq!(field.store, Some(true));
        }
    }

    #[test]
    fn test_methods_are_all_registered_in_python_order() {
        let names: Vec<&str> = SequenceMixin.methods().iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "init",
                "_sequence_field",
                "_sequence_date_field",
                "_sequence_index",
                "_sequence_year_range_monthly_regex",
                "_sequence_year_range_regex",
                "_sequence_monthly_regex",
                "_sequence_yearly_regex",
                "_sequence_fixed_regex",
                "_get_sequence_cache",
                "write",
                "_get_sequence_date_range",
                "_must_check_constrains_date_sequence",
                "_year_match",
                "_truncate_year_to_length",
                "_sequence_matches_date",
                "_constrains_date_sequence",
                "_compute_split_sequence",
                "_deduce_sequence_number_reset",
                "_validate_fiscalyear_difference",
                "_make_regex_non_capturing",
                "_get_last_sequence_domain",
                "_get_starting_sequence",
                "_get_last_sequence",
                "_get_sequence_format_param",
                "_locked_increment",
                "_set_next_sequence",
                "_get_next_sequence_format",
                "_is_last_from_seq_chain",
                "_is_end_of_seq_chain",
            ]
        );
        // every name is unique (a duplicated registration is a porting bug)
        let mut sorted = names.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), names.len());
        let flags_of = |name: &str| {
            SequenceMixin.methods().iter().find(|m| m.name == name).unwrap().flags.clone()
        };
        assert!(flags_of("_deduce_sequence_number_reset").model); // @api.model
        assert_eq!(flags_of("_constrains_date_sequence").constrains, vec!["name", "date"]);
        assert_eq!(flags_of("_compute_split_sequence").depends, vec!["name"]);
    }

    #[test]
    fn test_builtin_regexes_match_the_python_source_strings() {
        // the five built-ins, as the Python f-strings build them
        assert_eq!(
            sequence_regex::builtin_regex(sequence_regex::SequencePattern::Fixed),
            r"^(?P<prefix1>.*?)(?P<seq>\d{0,9})(?P<suffix>\D*?)$",
        );
        assert!(sequence_regex::is_builtin(
            sequence_regex::SequencePattern::Fixed,
            r"^(?P<prefix1>.*?)(?P<seq>\d{0,9})(?P<suffix>\D*?)$",
        ));
        assert!(!sequence_regex::is_builtin(sequence_regex::SequencePattern::Fixed, r"^other$"));
        // the yearly one carries the optional century
        assert!(sequence_regex::builtin_regex(sequence_regex::SequencePattern::Yearly)
            .contains(r"((19|20|21)?\d{2})"));
        // the year_range one wraps its block in a non-capturing optional group
        assert!(sequence_regex::builtin_regex(sequence_regex::SequencePattern::YearRange).starts_with(
            "^(?:(?P<prefix1>.*?)",
        ));
    }

    #[test]
    fn test_defs_lists_the_mixin() {
        let defs = defs();
        assert_eq!(defs.len(), 1);
        assert_eq!(defs[0].meta().name.as_deref(), Some("sequence.mixin"));
    }
}
