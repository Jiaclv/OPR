//! Test fixtures shared by the account_report submodules: a null-cursor
//! environment whose registry holds the five `account.report.*` models of
//! this unit (the fields the tests read, the unit's methods over the base
//! chains) and the stub comodels the methods touch, like the registry
//! composition would build them.

use std::collections::HashMap;
use std::sync::Arc as StdArc;

use odoo::prelude::*;

use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::{MethodChain, ModelClass};
use odoo_orm::prelude::*;
use odoo_orm::records::Records;
use odoo_orm::registry::Registry;

/// A field of ``model`` with the attributes the registry composition computes
/// ([`FieldDef::setup_attrs`]).
pub fn defined(model: &str, field: FieldDef) -> FieldDef {
    let name = field.name.clone();
    let mut field = field;
    field.setup_attrs(model, &name);
    field
}

/// A `block_on` for the async tests: the futures never await real I/O, so a
/// poll loop with a no-op waker is enough.
pub fn block_on<F: std::future::Future>(fut: F) -> F::Output {
    use std::task::{Context, Poll, Wake, Waker};
    struct NoopWake;
    impl Wake for NoopWake {
        fn wake(self: StdArc<Self>) {}
    }
    let waker = Waker::from(StdArc::new(NoopWake));
    let mut cx = Context::from_waker(&waker);
    let mut fut = Box::pin(fut);
    loop {
        match fut.as_mut().poll(&mut cx) {
            Poll::Ready(output) => return output,
            Poll::Pending => std::thread::yield_now(),
        }
    }
}

/// A `ModelClass` with only the `id` field (a stub comodel).
fn stub_class(name: &str) -> ModelClass {
    let mut class = ModelClass::new(name, odoo_orm::model_class::ModelMeta::new(name));
    class.fields.insert("id".into(), defined(name, FieldDef::id()));
    class
}

/// The registry of the fixture. The models carry exactly the fields the tests
/// read; the methods are this unit's over the base chains.
pub fn fixture_registry() -> Registry {
    let mut registry = Registry::init("account_report", Vec::new());

    // -- account.report -----------------------------------------------------
    let mut report = ModelClass::new("account.report", odoo_orm::model_class::ModelMeta::new("account.report"));
    report.fields.insert("id".into(), defined("account.report", FieldDef::id()));
    report.fields.insert("name".into(), defined("account.report", FieldDef::char("name")));
    report.fields.insert("active".into(), defined("account.report", FieldDef::boolean("active")));
    report
        .fields
        .insert("active_fallback".into(), defined("account.report", FieldDef::boolean("active_fallback")));
    report.fields.insert(
        "active_selection".into(),
        defined(
            "account.report",
            FieldDef::selection(
                "active_selection",
                odoo_orm::fields::SelectionSpec::Static(vec![
                    ("False".into(), "False".into()),
                    ("True".into(), "True".into()),
                ]),
            ),
        ),
    );
    report.fields.insert(
        "line_ids".into(),
        defined("account.report", FieldDef::one2many("line_ids", "account.report.line", "report_id")),
    );
    report.fields.insert("groupby".into(), defined("account.report", FieldDef::char("groupby")));
    report.fields.insert("user_groupby".into(), defined("account.report", FieldDef::char("user_groupby")));
    report.fields.insert(
        "column_ids".into(),
        defined("account.report", FieldDef::one2many("column_ids", "account.report.column", "report_id")),
    );
    report.fields.insert(
        "root_report_id".into(),
        defined("account.report", FieldDef::many2one("root_report_id", "account.report")),
    );
    report.fields.insert(
        "variant_report_ids".into(),
        defined("account.report", FieldDef::one2many("variant_report_ids", "account.report", "root_report_id")),
    );
    report.fields.insert(
        "section_report_ids".into(),
        defined(
            "account.report",
            FieldDef::many2many("section_report_ids", "account.report", "", "", ""),
        ),
    );
    report.fields.insert(
        "section_main_report_ids".into(),
        defined(
            "account.report",
            FieldDef::many2many("section_main_report_ids", "account.report", "", "", ""),
        ),
    );
    report.fields.insert(
        "use_sections".into(),
        defined("account.report", FieldDef::boolean("use_sections")),
    );
    report.fields.insert(
        "country_id".into(),
        defined("account.report", FieldDef::many2one("country_id", "res.country")),
    );
    report.fields.insert(
        "availability_condition".into(),
        defined(
            "account.report",
            FieldDef::selection(
                "availability_condition",
                odoo_orm::fields::SelectionSpec::Static(vec![
                    ("country".into(), "Country Matches".into()),
                    ("coa".into(), "Chart of Accounts Matches".into()),
                    ("always".into(), "Always".into()),
                    ("consolidation".into(), "Consolidation".into()),
                ]),
            ),
        ),
    );
    report.fields.insert(
        "display_name".into(),
        defined("account.report", FieldDef::char("display_name")),
    );
    // log-access columns the cache/flush machinery fills
    for fname in ["create_uid", "write_uid"] {
        report.fields.insert(
            fname.into(),
            defined("account.report", FieldDef::many2one(fname, "res.users")),
        );
    }
    for fname in ["create_date", "write_date"] {
        report.fields.insert(fname.into(), defined("account.report", FieldDef::datetime(fname)));
    }
    install_methods(&mut report, super::report::AccountReport.methods());

    // -- account.report.line ------------------------------------------------
    let mut line = ModelClass::new(
        "account.report.line",
        odoo_orm::model_class::ModelMeta::new("account.report.line"),
    );
    line.fields.insert("id".into(), defined("account.report.line", FieldDef::id()));
    line.fields.insert("name".into(), defined("account.report.line", FieldDef::char("name")));
    line.fields.insert(
        "report_id".into(),
        defined("account.report.line", FieldDef::many2one("report_id", "account.report")),
    );
    line.fields.insert(
        "hierarchy_level".into(),
        defined("account.report.line", FieldDef::integer("hierarchy_level")),
    );
    line.fields.insert(
        "parent_id".into(),
        defined("account.report.line", FieldDef::many2one("parent_id", "account.report.line")),
    );
    line.fields.insert(
        "children_ids".into(),
        defined("account.report.line", FieldDef::one2many("children_ids", "account.report.line", "parent_id")),
    );
    line.fields.insert("groupby".into(), defined("account.report.line", FieldDef::char("groupby")));
    line.fields.insert("user_groupby".into(), defined("account.report.line", FieldDef::char("user_groupby")));
    line.fields.insert("sequence".into(), defined("account.report.line", FieldDef::integer("sequence")));
    line.fields.insert("code".into(), defined("account.report.line", FieldDef::char("code")));
    line.fields.insert(
        "foldability".into(),
        defined(
            "account.report.line",
            FieldDef::selection(
                "foldability",
                odoo_orm::fields::SelectionSpec::Static(vec![
                    ("always_unfolded".into(), "Always Unfolded".into()),
                    ("never_unfolded".into(), "Never Unfolded".into()),
                    ("foldable".into(), "Foldable".into()),
                ]),
            ),
        ),
    );
    line.fields.insert(
        "expression_ids".into(),
        defined(
            "account.report.line",
            FieldDef::one2many("expression_ids", "account.report.expression", "report_line_id"),
        ),
    );
    line.fields.insert(
        "horizontal_split_side".into(),
        defined(
            "account.report.line",
            FieldDef::selection(
                "horizontal_split_side",
                odoo_orm::fields::SelectionSpec::Static(vec![
                    ("left".into(), "Left".into()),
                    ("right".into(), "Right".into()),
                ]),
            ),
        ),
    );
    for fname in ["domain_formula", "account_codes_formula", "aggregation_formula", "external_formula", "tax_tags_formula"] {
        line.fields.insert(fname.into(), defined("account.report.line", FieldDef::char(fname)));
    }
    line.fields.insert(
        "display_name".into(),
        defined("account.report.line", FieldDef::char("display_name")),
    );
    for fname in ["create_uid", "write_uid"] {
        line.fields.insert(
            fname.into(),
            defined("account.report.line", FieldDef::many2one(fname, "res.users")),
        );
    }
    for fname in ["create_date", "write_date"] {
        line.fields.insert(fname.into(), defined("account.report.line", FieldDef::datetime(fname)));
    }
    install_methods(&mut line, super::line::AccountReportLine.methods());

    // -- account.report.expression ------------------------------------------
    let mut expression = ModelClass::new(
        "account.report.expression",
        odoo_orm::model_class::ModelMeta::new("account.report.expression"),
    );
    expression.fields.insert("id".into(), defined("account.report.expression", FieldDef::id()));
    expression.fields.insert(
        "report_line_id".into(),
        defined(
            "account.report.expression",
            FieldDef::many2one("report_line_id", "account.report.line"),
        ),
    );
    expression.fields.insert("label".into(), defined("account.report.expression", FieldDef::char("label")));
    expression.fields.insert(
        "report_line_name".into(),
        defined("account.report.expression", FieldDef::char("report_line_name")),
    );
    expression.fields.insert(
        "engine".into(),
        defined(
            "account.report.expression",
            FieldDef::selection("engine", super::selection_pairs(super::ENGINE_SELECTION)),
        ),
    );
    expression.fields.insert("formula".into(), defined("account.report.expression", FieldDef::text("formula")));
    expression
        .fields
        .insert("subformula".into(), defined("account.report.expression", FieldDef::text("subformula")));
    expression.fields.insert(
        "auditable".into(),
        defined("account.report.expression", FieldDef::boolean("auditable")),
    );
    expression.fields.insert(
        "carryover_target".into(),
        defined("account.report.expression", FieldDef::char("carryover_target")),
    );
    expression.fields.insert(
        "model_id".into(),
        defined("account.report.expression", FieldDef::many2one("model_id", "ir.model")),
    );
    expression.fields.insert(
        "display_name".into(),
        defined("account.report.expression", FieldDef::char("display_name")),
    );
    for fname in ["create_uid", "write_uid"] {
        expression.fields.insert(
            fname.into(),
            defined("account.report.expression", FieldDef::many2one(fname, "res.users")),
        );
    }
    for fname in ["create_date", "write_date"] {
        expression.fields.insert(fname.into(), defined("account.report.expression", FieldDef::datetime(fname)));
    }
    install_methods(&mut expression, super::expression::AccountReportExpression.methods());

    // -- the definition-only classes and the stub comodels -------------------
    let mut column = ModelClass::new(
        "account.report.column",
        odoo_orm::model_class::ModelMeta::new("account.report.column"),
    );
    column.fields.insert("id".into(), defined("account.report.column", FieldDef::id()));
    column.fields.insert("name".into(), defined("account.report.column", FieldDef::char("name")));
    column.fields.insert(
        "report_id".into(),
        defined("account.report.column", FieldDef::many2one("report_id", "account.report")),
    );
    let mut external = ModelClass::new(
        "account.report.external.value",
        odoo_orm::model_class::ModelMeta::new("account.report.external.value"),
    );
    external.fields.insert("id".into(), defined("account.report.external.value", FieldDef::id()));
    external.fields.insert("name".into(), defined("account.report.external.value", FieldDef::char("name")));

    // -- account.root (the string-id model: only the meta/fields are used) --
    let mut root = ModelClass::new("account.root", odoo_orm::model_class::ModelMeta::new("account.root"));
    root.fields.insert("id".into(), defined("account.root", FieldDef::id()));
    root.fields.insert("name".into(), defined("account.root", FieldDef::char("name")));
    root.fields.insert(
        "parent_id".into(),
        defined("account.root", FieldDef::many2one("parent_id", "account.root")),
    );
    install_methods(&mut root, super::root::AccountRoot.methods());

    // res.country with the `code` field the display name reads
    let mut country = stub_class("res.country");
    country.fields.insert("code".into(), defined("res.country", FieldDef::char("code")));

    registry.set_model("account.report", StdArc::new(report));
    registry.set_model("account.report.line", StdArc::new(line));
    registry.set_model("account.report.expression", StdArc::new(expression));
    registry.set_model("account.report.column", StdArc::new(column));
    registry.set_model("account.report.external.value", StdArc::new(external));
    registry.set_model("account.root", StdArc::new(root));
    registry.set_model("res.users", StdArc::new(stub_class("res.users")));
    registry.set_model("res.country", StdArc::new(country));
    registry.set_model("ir.model", StdArc::new(stub_class("ir.model")));
    registry.set_model("ir.actions.client", StdArc::new(stub_class("ir.actions.client")));

    // `ir.model.data` whose `_xmlid_to_res_model_res_id` finds nothing (the
    // base addon is not ported): `env.ref` then resolves to None.
    odoo_orm::method! {
        async fn _xmlid_to_res_model_res_id(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(v!(["", 0])))
        }
    }
    let mut ir_model_data = stub_class("ir.model.data");
    ir_model_data.methods.insert(
        "_xmlid_to_res_model_res_id".to_string(),
        StdArc::new(MethodChain::from_methods(vec![Method::new(
            "_xmlid_to_res_model_res_id",
            _xmlid_to_res_model_res_id,
        )])),
    );
    registry.set_model("ir.model.data", StdArc::new(ir_model_data));

    registry
}

/// This unit's methods (most-derived) over the base chains, like the registry
/// composition does.
fn install_methods(class: &mut ModelClass, unit_methods: Vec<Method>) {
    let mut chains: HashMap<String, Vec<Method>> = HashMap::new();
    for method in unit_methods {
        chains.entry(method.name.to_string()).or_default().push(method);
    }
    for method in odoo_orm::models::base_model_methods() {
        chains.entry(method.name.to_string()).or_default().push(method);
    }
    for (name, methods) in chains {
        class.methods.insert(name, StdArc::new(MethodChain::from_methods(methods)));
    }
}

thread_local! {
    /// The fixture environment of the test thread: one registry + one
    /// null-cursor environment, shared by every `recs_of`/`cached` call so
    /// that the cached records see each other (like one Python test env).
    static FIXTURE_ENV: odoo_orm::environments::Environment = {
        let registry = StdArc::new(fixture_registry());
        odoo_orm::environments::Environment::null_cursor(registry)
    };
}

/// A recordset of ``model`` in the (shared) null-cursor fixture environment.
pub fn recs_of(model: &str) -> Records {
    FIXTURE_ENV.with(|env| env.model(model))
}

/// A record of ``model`` (database id ``db_id``) with ``values`` in the cache.
pub fn cached(model: &str, db_id: i64, values: Object) -> Records {
    let record = recs_of(model).browse(Id::Db(db_id));
    block_on(async { record.update_cache(values, false).await }).expect("update_cache");
    record
}
