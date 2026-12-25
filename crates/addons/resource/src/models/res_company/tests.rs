//! Tests of the unit (no database): the model classes registered in the
//! Python file order, their fields and the flags of the methods — the
//! assertions run on the `ModelDef` descriptions, like the Python metaclass
//! products they describe. The pure scheduling core has its own tests in
//! [`super::intervals::tests`].

use odoo_orm::fields::{FieldArgs, FieldType};

use super::timezones;

/// The fields of a `ModelDef` by name (the Python `_fields` keys in
/// declaration order).
fn field_names(defs: &[std::sync::Arc<dyn odoo_orm::addon::ModelDef>], index: usize) -> Vec<String> {
    defs[index].fields().iter().map(|field| field.name.clone()).collect()
}

/// The methods of a `ModelDef` by name (the Python `def` order of the file).
fn method_names(defs: &[std::sync::Arc<dyn odoo_orm::addon::ModelDef>], index: usize) -> Vec<&'static str> {
    defs[index].methods().iter().map(|method| method.name).collect()
}

#[test]
fn defs_lists_the_classes_in_python_order() {
    let defs = super::defs();
    assert_eq!(defs.len(), 3, "res_company.py, res_users.py, resource_calendar.py");
    // every class belongs to the `resource` addon
    assert!(defs.iter().all(|def| def.module() == "resource"));
    // `_inherit = 'res.company'` without `_name`: a pure extension
    let company_meta = defs[0].meta();
    assert_eq!(company_meta.name, None);
    assert_eq!(company_meta.inherit, vec!["res.company".to_string()]);
    // `_inherit = 'res.users'` without `_name`: a pure extension
    let users_meta = defs[1].meta();
    assert_eq!(users_meta.name, None);
    assert_eq!(users_meta.inherit, vec!["res.users".to_string()]);
    // `_name = 'resource.calendar'`, `_description = "Resource Working Time"`
    let calendar_meta = defs[2].meta();
    assert_eq!(calendar_meta.name, Some("resource.calendar".to_string()));
    assert_eq!(calendar_meta.description, Some("Resource Working Time".to_string()));
    assert!(!calendar_meta.abstract_);
    assert!(!calendar_meta.transient);
}

#[test]
fn res_company_carries_the_working_hours_fields() {
    let defs = super::defs();
    // res_company.py:11-17, in file order
    let names = field_names(&defs, 0);
    assert_eq!(names, vec!["resource_calendar_ids", "resource_calendar_id", "tz"]);
    let fields = defs[0].fields();
    // `fields.One2many('resource.calendar', 'company_id', 'Working Hours')`
    assert_eq!(fields[0].ty, FieldType::One2many);
    match &fields[0].args {
        FieldArgs::One2many { comodel, inverse_name, .. } => {
            assert_eq!(comodel.as_deref(), Some("resource.calendar"));
            assert_eq!(inverse_name.as_deref(), Some("company_id"));
        }
        _other => panic!("resource_calendar_ids: unexpected field arguments"),
    }
    // `fields.Many2one('resource.calendar', 'Default Working Hours', ondelete='restrict')`
    assert_eq!(fields[1].ty, FieldType::Many2one);
    match &fields[1].args {
        FieldArgs::Many2one { comodel, ondelete, .. } => {
            assert_eq!(comodel.as_deref(), Some("resource.calendar"));
            assert_eq!(ondelete.as_deref(), Some("restrict"));
        }
        _other => panic!("resource_calendar_id: unexpected field arguments"),
    }
    // `fields.Selection(_tz_get, string='Timezone', compute='_compute_tz', store=True, readonly=False)`
    let tz = &fields[2];
    assert_eq!(tz.name, "tz");
    assert_eq!(tz.ty, FieldType::Selection);
    assert_eq!(tz.compute.as_ref().and_then(odoo_orm::fields::MethodSpec::as_name), Some("_compute_tz"));
    assert_eq!(tz.store, Some(true));
    assert_eq!(tz.readonly, Some(false));
    assert_eq!(tz.string.as_deref(), Some("Timezone"));
}

#[test]
fn res_users_carries_the_resource_fields() {
    let defs = super::defs();
    // res_users.py:10-14, in file order
    let names = field_names(&defs, 1);
    assert_eq!(names, vec!["resource_ids", "resource_calendar_id"]);
    let fields = defs[1].fields();
    match &fields[0].args {
        FieldArgs::One2many { comodel, inverse_name, .. } => {
            assert_eq!(comodel.as_deref(), Some("resource.resource"));
            assert_eq!(inverse_name.as_deref(), Some("user_id"));
        }
        _other => panic!("resource_ids: unexpected field arguments"),
    }
    // `fields.Many2one(..., related='resource_ids.calendar_id', readonly=False)`
    assert_eq!(fields[1].related.as_deref(), Some("resource_ids.calendar_id"));
    assert_eq!(fields[1].readonly, Some(false));
    assert_eq!(fields[1].string.as_deref(), Some("Default Working Hours"));
}

#[test]
fn resource_calendar_fields_in_python_order() {
    let defs = super::defs();
    // resource_calendar.py:56-103, in file order
    let names = field_names(&defs, 2);
    assert_eq!(
        names,
        vec![
            "name",
            "active",
            "attendance_ids",
            "company_id",
            "country_id",
            "country_code",
            "leave_ids",
            "full_time_required_hours",
            "global_leave_ids",
            "days_per_week",
            "hours_per_day",
            "hours_per_week",
            "is_fulltime",
            "work_resources_count",
            "work_time_rate",
            "calendar_type",
            "reference_calendar_id",
        ]
    );
    let fields = defs[2].fields();
    // `name = fields.Char(required=True)`
    assert_eq!(fields[0].ty, FieldType::Char);
    assert_eq!(fields[0].required, Some(true));
    // `active = fields.Boolean("Active", default=True, help=...)`
    assert!(matches!(&fields[1].default, Some(odoo_orm::fields::MethodSpec::Static(value)) if value.is_truthy()),
        "active defaults to True");
    assert_eq!(fields[1].string.as_deref(), Some("Active"));
    // `attendance_ids`: the compute/store/readonly/copy/precompute parameters
    let attendance = &fields[2];
    assert_eq!(attendance.compute.as_ref().and_then(odoo_orm::fields::MethodSpec::as_name), Some("_compute_attendance_ids"));
    assert_eq!(attendance.store, Some(true));
    assert_eq!(attendance.readonly, Some(false));
    assert_eq!(attendance.copy, Some(true));
    assert_eq!(attendance.precompute, Some(true));
    match &attendance.args {
        FieldArgs::One2many { comodel, inverse_name, .. } => {
            assert_eq!(comodel.as_deref(), Some("resource.calendar.attendance"));
            assert_eq!(inverse_name.as_deref(), Some("calendar_id"));
        }
        _other => panic!("attendance_ids: unexpected field arguments"),
    }
    // `company_id`: the Python `domain=lambda self:` became the callable
    // domain spec and the lambda default a `_default_company_id` method
    let company = &fields[3];
    assert!(matches!(&company.args, FieldArgs::Many2one { domain: odoo_orm::fields::DomainSpec::Callable(_), .. }));
    assert_eq!(company.default.as_ref().and_then(odoo_orm::fields::MethodSpec::as_name), Some("_default_company_id"));
    assert_eq!(company.index, Some(odoo_orm::fields::IndexSpec::BTreeNotNull));
    // `country_id` / `country_code`: the related fields of the company
    assert_eq!(fields[4].related.as_deref(), Some("company_id.country_id"));
    assert_eq!(fields[5].related.as_deref(), Some("country_id.code"));
    assert_eq!(fields[5].depends, Some(vec!["country_id".to_string()]));
    // `global_leave_ids`: the Global Time Off one2many keeps its domain
    assert_eq!(fields[8].string.as_deref(), Some("Global Time Off"));
    // `days_per_week` / `hours_per_day` / `hours_per_week`: digits (10, 5) and
    // `copy=False`
    for name in ["days_per_week", "hours_per_day", "hours_per_week"] {
        let field = fields.iter().find(|field| field.name == name).expect(name);
        assert_eq!(field.ty, FieldType::Float, "{name}");
        assert_eq!(field.copy, Some(false), "{name}");
        assert_eq!(field.store, Some(true), "{name}");
    }
    // `calendar_type`: the fixed/variable/undefined selection, default 'fixed'
    let calendar_type = fields.iter().find(|field| field.name == "calendar_type").expect("calendar_type");
    match &calendar_type.args {
        FieldArgs::Selection { selection: Some(odoo_orm::fields::SelectionSpec::Static(pairs)), .. } => {
            let keys: Vec<&str> = pairs.iter().map(|(key, _)| key.as_str()).collect();
            assert_eq!(keys, vec!["fixed", "variable", "undefined"]);
        }
        _other => panic!("calendar_type: unexpected field arguments"),
    }
    assert!(matches!(&calendar_type.default,
            Some(odoo_orm::fields::MethodSpec::Static(value)) if value.as_str() == Some("fixed")),
        "calendar_type defaults to 'fixed'");
    assert_eq!(calendar_type.required, Some(true));
    // `reference_calendar_id`: check_company=True and the btree_not_null index
    match &fields[16].args {
        FieldArgs::Many2one { comodel, check_company, .. } => {
            assert_eq!(comodel.as_deref(), Some("resource.calendar"));
            assert_eq!(*check_company, Some(true));
        }
        _other => panic!("reference_calendar_id: unexpected field arguments"),
    }
    assert_eq!(fields[16].index, Some(odoo_orm::fields::IndexSpec::BTreeNotNull));
}

#[test]
fn resource_calendar_methods_in_python_order() {
    let defs = super::defs();
    // the methods of resource_calendar.py in file order (`_default_company_id`
    // is the `default=lambda self:` of `company_id`, defined at line 64)
    assert_eq!(
        method_names(&defs, 2),
        vec![
            "default_get",
            "copy_data",
            "_default_company_id",
            "_is_flexible",
            "_is_fully_flexible",
            "_is_duration_based",
            "_get_attendances_to_unlink",
            "_convert_single_occurrence_recurrencies",
            "_clean_excluded_occurrences",
            "_calendar_clean_up",
            "_compute_full_time_required_hours",
            "_compute_attendance_ids",
            "_compute_global_leave_ids",
            "_compute_days_per_week",
            "_compute_hours_per_day",
            "_compute_hours_per_week",
            "_compute_work_resources_count",
            "_verify_hours",
            "_compute_is_fulltime",
            "_compute_work_time_rate",
            "is_calendar_referenced",
            "create",
            "write",
            "_attendance_intervals_batch",
            "_handle_flexible_leave_interval",
            "_leave_intervals",
            "_leave_intervals_batch",
            "_work_intervals_batch",
            "_unavailable_intervals",
            "_unavailable_intervals_batch",
            "_get_attendance_intervals_days_data",
            "_get_reference_hours_per_day",
            "_get_closest_work_time",
            "_get_unusual_days",
            "_get_default_attendance_ids",
            "get_work_hours_count",
            "get_work_duration_data",
            "plan_hours",
            "plan_days",
            "_works_on_date",
            "_get_attendances_by_date",
            "get_attendances",
        ]
    );
}

#[test]
fn resource_calendar_method_flags() {
    let defs = super::defs();
    let methods = defs[2].methods();
    let find = |name: &str| methods.iter().find(|method| method.name == name).expect(name);
    // @api.model
    assert!(find("default_get").flags.model);
    // @api.model_create_multi
    assert!(find("create").flags.create_multi);
    // @api.constrains('hours_per_week', 'hours_per_day')
    assert_eq!(
        find("_verify_hours").flags.constrains,
        vec!["hours_per_week".to_string(), "hours_per_day".to_string()]
    );
    // @api.depends('company_id', 'calendar_type')
    assert_eq!(find("_compute_attendance_ids").flags.depends, vec!["company_id".to_string(), "calendar_type".to_string()]);
    // @api.depends('reference_calendar_id.hours_per_week', 'hours_per_week',
    // 'company_id.resource_calendar_id.hours_per_week')
    assert_eq!(
        find("_compute_full_time_required_hours").flags.depends,
        vec![
            "reference_calendar_id.hours_per_week".to_string(),
            "hours_per_week".to_string(),
            "company_id.resource_calendar_id.hours_per_week".to_string(),
        ]
    );
    // the compute methods carry their `compute=` on the fields
    let fields = defs[2].fields();
    let days_per_week = fields.iter().find(|field| field.name == "days_per_week").expect("days_per_week");
    assert_eq!(days_per_week.compute.as_ref().and_then(odoo_orm::fields::MethodSpec::as_name), Some("_compute_days_per_week"));
    let work_time_rate = fields.iter().find(|field| field.name == "work_time_rate").expect("work_time_rate");
    assert_eq!(work_time_rate.compute.as_ref().and_then(odoo_orm::fields::MethodSpec::as_name), Some("_compute_work_time_rate"));
    assert_eq!(work_time_rate.store, Some(true));
}

#[test]
fn res_company_methods_and_flags() {
    let defs = super::defs();
    // res_company.py in `def` order
    assert_eq!(
        method_names(&defs, 0),
        vec![
            "_compute_tz",
            "_init_data_resource_calendar",
            "_create_resource_calendar",
            "_prepare_resource_calendar_values",
            "create",
            "_get_company_tz",
            "_get_company_today",
        ]
    );
    let methods = defs[0].methods();
    let find = |name: &str| methods.iter().find(|method| method.name == name).expect(name);
    // @api.depends('country_id')
    assert_eq!(find("_compute_tz").flags.depends, vec!["country_id".to_string()]);
    // @api.model
    assert!(find("_init_data_resource_calendar").flags.model);
    // @api.model_create_multi
    assert!(find("create").flags.create_multi);
}

#[test]
fn res_users_has_no_methods() {
    let defs = super::defs();
    // res_users.py only declares fields
    assert_eq!(method_names(&defs, 1), Vec::<&'static str>::new());
}

#[test]
fn tz_selection_matches_all_timezones_with_etc_last() {
    // `_tz_get` (res_partner.py:138 over `_tzs`, res_partner.py:137): every
    // timezone of `all_timezones`, sorted, the `Etc/*` entries at the end
    // (bug 1086728)
    let tzs = timezones::_tz_get();
    assert_eq!(tzs.len(), odoo_tools::date_utils::all_timezones().len());
    assert!(!tzs.is_empty());
    let mut seen_etc = false;
    let mut previous = String::new();
    for (key, value) in &tzs {
        assert_eq!(key, value, "every entry is a (tz, tz) pair");
        if key.starts_with("Etc/") {
            seen_etc = true;
        } else {
            assert!(!seen_etc, "the Etc/* entries come last");
            if !previous.is_empty() {
                assert!(previous.as_str() < key.as_str(), "{previous} < {key} (sorted)");
            }
        }
        previous = key.clone();
    }
    assert!(seen_etc, "the POSIX Etc/* timezones are part of the list");
}

#[test]
fn country_timezones_is_a_cached_mapping() {
    // `country_timezones()` (odoo/modules/db.py:279): the zone.tab mapping;
    // without a timezone database on the machine the mapping is empty (the
    // Python result in that case too)
    let zonemap = timezones::country_timezones();
    // the same value comes back every time (Python: @functools.cache)
    let zonemap2 = timezones::country_timezones();
    assert!(std::ptr::eq(zonemap, zonemap2));
}
