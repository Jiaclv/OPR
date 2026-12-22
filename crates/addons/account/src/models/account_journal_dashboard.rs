//! Port of `odoo/addons/account/models/account_journal_dashboard.py` — the
//! dashboard fields, KPIs, graphs and button actions that `account` adds to
//! `account.journal` (unit account-mdl-account_journal_dashboard).
//!
//! The Python file is a pure `_inherit = "account.journal"` extension; the
//! model definition (the earlier fields and methods of `account.journal`) is
//! ported by unit account-mdl-account_journal in `models/account_journal.rs`,
//! so [`AccountJournalDashboard`] below is a pure extension carrying the new
//! fields and the methods of this file.
//!
//! The methods are split into topic submodules under
//! `account_journal_dashboard/`:
//! - [`helpers`]: `group_by_journal` and the small shared utilities,
//! - [`computes`]: the compute methods (lines 41-87),
//! - [`kpis`]: the dashboard KPIs (lines 89-269),
//! - [`activity`]: the mail-activity feed (lines 271-335),
//! - [`sequence`]: the sequence-hole/hash computes and actions (lines 337-443,
//!   1355-1398),
//! - [`graphs`]: the kanban graph data (lines 445-595),
//! - [`dashboard`]: the kanban dashboard data (lines 597-914),
//! - [`queries`]: the SQL query builders and balances (lines 916-1113),
//! - [`actions`]: the button actions (lines 1115-1415).

#[path = "account_journal_dashboard/helpers.rs"]
pub mod helpers;
#[path = "account_journal_dashboard/computes.rs"]
pub mod computes;
#[path = "account_journal_dashboard/kpis.rs"]
pub mod kpis;
#[path = "account_journal_dashboard/activity.rs"]
pub mod activity;
#[path = "account_journal_dashboard/sequence.rs"]
pub mod sequence;
#[path = "account_journal_dashboard/graphs.rs"]
pub mod graphs;
#[path = "account_journal_dashboard/dashboard.rs"]
pub mod dashboard;
#[path = "account_journal_dashboard/queries.rs"]
pub mod queries;
#[path = "account_journal_dashboard/actions.rs"]
pub mod actions;

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::prelude::*;

/// `class AccountJournal(models.Model)` with
/// `_inherit = "account.journal"` (account_journal_dashboard.py:23-1415): the
/// dashboard extension of the journals.
pub struct AccountJournalDashboard;

impl ModelDef for AccountJournalDashboard {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["account.journal"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::text("kanban_dashboard").compute("_kanban_dashboard"),
            FieldDef::text("kanban_dashboard_graph").compute("_kanban_dashboard_graph"),
            FieldDef::text("json_activity_data").compute("_get_json_activity_data"),
            FieldDef::boolean("show_on_dashboard")
                .string("Show journal on dashboard")
                .help("Whether this journal should be displayed on the dashboard or not")
                .default(v!(true)),
            FieldDef::boolean("disable_dashboard_graph").string("Disable chart to speed up dashboard"),
            FieldDef::integer("color").string("Color Index").default(v!(0)),
            // technical field used to avoid computing the value multiple times
            FieldDef::monetary("current_statement_balance", "currency_id")
                .compute("_compute_current_statement_balance"),
            // technical field used to avoid computing the value multiple times
            FieldDef::boolean("has_statement_lines").compute("_compute_current_statement_balance"),
            FieldDef::integer("entries_count").compute("_compute_entries_count"),
            FieldDef::boolean("has_posted_entries").compute("_compute_has_entries"),
            FieldDef::boolean("has_entries").compute("_compute_has_entries"),
            FieldDef::boolean("has_sequence_holes").compute("_compute_has_sequence_holes"),
            FieldDef::boolean("has_unhashed_entries")
                .string("Unhashed Entries")
                .compute("_compute_has_unhashed_entries"),
            FieldDef::many2one("last_statement_id", "account.bank.statement")
                .compute("_compute_last_bank_statement"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_current_statement_balance", computes::_compute_current_statement_balance)
                .depends_context(&["allowed_company_ids"]),
            Method::new("_compute_last_bank_statement", computes::_compute_last_bank_statement),
            Method::new("_kanban_dashboard", computes::_kanban_dashboard),
            Method::new("_kanban_dashboard_graph", computes::_kanban_dashboard_graph)
                .depends(&["current_statement_balance", "disable_dashboard_graph"]),
            Method::new("_get_profitability_kpi_amounts", kpis::_get_profitability_kpi_amounts).model(),
            Method::new("_get_sale_purchase_kpi_amounts", kpis::_get_sale_purchase_kpi_amounts).model(),
            Method::new("_get_cashflow_kpi_amount", kpis::_get_cashflow_kpi_amount).model(),
            Method::new("get_account_dashboard_kpis", kpis::get_account_dashboard_kpis).model(),
            Method::new("_transform_activity_dict", activity::_transform_activity_dict),
            Method::new("_get_json_activity_data", activity::_get_json_activity_data),
            Method::new("_query_has_sequence_holes", sequence::_query_has_sequence_holes),
            Method::new("_get_moves_to_hash", sequence::_get_moves_to_hash),
            Method::new("_compute_has_sequence_holes", sequence::_compute_has_sequence_holes),
            Method::new("_compute_has_unhashed_entries", sequence::_compute_has_unhashed_entries),
            Method::new("_compute_has_entries", sequence::_compute_has_entries),
            Method::new("_compute_entries_count", sequence::_compute_entries_count),
            Method::new("_graph_title_and_key", graphs::_graph_title_and_key),
            Method::new("_get_bank_cash_graph_data", graphs::_get_bank_cash_graph_data),
            Method::new("_get_sale_purchase_graph_data", graphs::_get_sale_purchase_graph_data),
            Method::new("_get_journal_dashboard_data_batched", dashboard::_get_journal_dashboard_data_batched),
            Method::new("_fill_dashboard_data_count", dashboard::_fill_dashboard_data_count),
            Method::new("_fill_bank_cash_dashboard_data", dashboard::_fill_bank_cash_dashboard_data),
            Method::new("_fill_sale_purchase_dashboard_data", dashboard::_fill_sale_purchase_dashboard_data),
            Method::new("_fill_general_dashboard_data", dashboard::_fill_general_dashboard_data),
            Method::new("_fill_onboarding_data", dashboard::_fill_onboarding_data),
            Method::new("_get_bills_field_list", queries::_get_bills_field_list).model(),
            Method::new("_get_draft_sales_purchases_query", queries::_get_draft_sales_purchases_query),
            Method::new("_get_to_pay_select", queries::_get_to_pay_select),
            Method::new("_get_open_sale_purchase_query", queries::_get_open_sale_purchase_query),
            Method::new("_get_to_check_payment_query", queries::_get_to_check_payment_query),
            Method::new("_count_results_and_sum_amounts", queries::_count_results_and_sum_amounts),
            Method::new("_get_onboarding_action_data", queries::_get_onboarding_action_data),
            Method::new(
                "_get_journal_dashboard_bank_running_balance",
                queries::_get_journal_dashboard_bank_running_balance,
            ),
            Method::new("_get_direct_bank_payments", queries::_get_direct_bank_payments),
            Method::new(
                "_get_journal_dashboard_outstanding_payments",
                queries::_get_journal_dashboard_outstanding_payments,
            ),
            Method::new("_get_move_action_context", actions::_get_move_action_context),
            Method::new("action_create_new", actions::action_create_new),
            Method::new("_build_no_journal_error_msg", actions::_build_no_journal_error_msg),
            Method::new("action_create_vendor_bill", actions::action_create_vendor_bill),
            Method::new("to_check_ids", actions::to_check_ids),
            Method::new("_select_action_to_open", actions::_select_action_to_open),
            Method::new("open_action", actions::open_action),
            Method::new("open_payments_action", actions::open_payments_action),
            Method::new("action_post_all_entries", actions::action_post_all_entries),
            Method::new("open_action_with_context", actions::open_action_with_context),
            Method::new("open_bank_difference_action", actions::open_bank_difference_action),
            Method::new("open_invalid_statements_action", actions::open_invalid_statements_action),
            Method::new("_show_sequence_holes", sequence::_show_sequence_holes),
            Method::new("show_sequence_holes", sequence::show_sequence_holes),
            Method::new("show_unhashed_entries", sequence::show_unhashed_entries),
            Method::new("create_bank_statement", actions::create_bank_statement),
            Method::new("create_customer_payment", actions::create_customer_payment),
            Method::new("create_supplier_payment", actions::create_supplier_payment),
        ]
    }
}

/// The model classes of this unit file, in the order of the Python file.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(AccountJournalDashboard)]
}

// -------------------------------------------------------------------------
// Tests
// -------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::model_class::MethodChain;

    #[test]
    fn test_meta_is_a_pure_extension() {
        let def = AccountJournalDashboard;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["account.journal".to_string()]);
    }

    #[test]
    fn test_fields_match_the_python_declaration_order() {
        let fields = AccountJournalDashboard.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "kanban_dashboard",
                "kanban_dashboard_graph",
                "json_activity_data",
                "show_on_dashboard",
                "disable_dashboard_graph",
                "color",
                "current_statement_balance",
                "has_statement_lines",
                "entries_count",
                "has_posted_entries",
                "has_entries",
                "has_sequence_holes",
                "has_unhashed_entries",
                "last_statement_id",
            ]
        );
        // the store flags are still None on the raw definitions: the registry's
        // setup_attrs derives store=false for computes and store=true for plain
        // fields, exactly like the Python field defaults
        let kanban = fields.iter().find(|f| f.name == "kanban_dashboard").unwrap();
        assert_eq!(kanban.compute.as_ref().and_then(|c| c.as_name()), Some("_kanban_dashboard"));
        assert_eq!(kanban.store, None);
        let show_on_dashboard = fields.iter().find(|f| f.name == "show_on_dashboard").unwrap();
        assert_eq!(show_on_dashboard.store, None);
    }

    #[test]
    fn test_methods_are_all_registered() {
        let names: Vec<&str> = AccountJournalDashboard.methods().iter().map(|m| m.name).collect();
        assert_eq!(names.len(), 53);
        assert!(names.contains(&"get_account_dashboard_kpis"));
        assert!(names.contains(&"action_create_vendor_bill"));
        assert!(names.contains(&"show_unhashed_entries"));
    }

    #[test]
    fn test_group_by_journal_groups_and_defaults() {
        let mut row1 = Object::new();
        row1.insert("journal_id".to_string(), Value::Int(1));
        row1.insert("amount".to_string(), Value::from(2.5));
        let mut row2 = Object::new();
        row2.insert("journal_id".to_string(), Value::Int(2));
        let mut row3 = Object::new();
        row3.insert("journal_id".to_string(), Value::Int(1));
        let grouped = helpers::group_by_journal(vec![row1, row2, row3]);
        // a defaultdict: a missing journal has no rows
        assert_eq!(grouped.len(), 2);
        assert_eq!(helpers::grouped_rows(&grouped, 1).len(), 2);
        assert_eq!(helpers::grouped_rows(&grouped, 2).len(), 1);
        assert!(helpers::grouped_rows(&grouped, 3).is_empty());
    }

    #[test]
    fn test_babel_format_date_matches_the_patterns() {
        let date = chrono::NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
        // format_date(date, 'd LLLL Y', locale=locale)
        assert_eq!(helpers::babel_format_date(date, "d LLLL Y", "en_US"), "22 December 2026");
        // format_date(date, 'd MMM', locale=locale)
        assert_eq!(helpers::babel_format_date(date, "d MMM", "en_US"), "22 Dec");
        // format_date(month, 'MMM', locale=locale)
        assert_eq!(helpers::babel_format_date(date, "MMM", "en_US"), "Dec");
    }

    #[test]
    fn test_randint_stays_in_range() {
        for _ in 0..200 {
            let value = helpers::randint(-5, 15);
            assert!((-5..=15).contains(&value), "{value}");
        }
    }

    #[test]
    fn test_json_dumps_is_json() {
        let value = v!({"a": 1, "b": v!(["x", null])});
        assert_eq!(helpers::json_dumps(&value).unwrap(), r#"{"a":1,"b":["x",null]}"#);
    }

    #[test]
    fn test_date_of_value_shapes() {
        assert_eq!(helpers::date_of_value(&Value::Bool(false)).unwrap(), None);
        assert_eq!(helpers::date_of_value(&Value::Null).unwrap(), None);
        assert_eq!(
            helpers::date_of_value(&Value::Date(chrono::NaiveDate::from_ymd_opt(2026, 1, 2).unwrap()))
                .unwrap(),
            Some(chrono::NaiveDate::from_ymd_opt(2026, 1, 2).unwrap()),
        );
        assert!(helpers::date_of_value(&Value::Int(3)).is_err());
    }

    /// A registry holding `account.journal` with the fields and a few methods
    /// of this file, for the record fixtures below.
    async fn journal_recs(methods: Vec<Method>) -> Records {
        let mut registry = odoo_orm::registry::Registry::init("account_journal_dashboard", Vec::new());
        let mut class = odoo_orm::model_class::ModelClass::new(
            "account.journal",
            ModelMeta::new("account.journal"),
        );
        class.fields.insert("type".to_string(), FieldDef::char("type"));
        class.fields.insert("code".to_string(), FieldDef::char("code"));
        for method in methods {
            class.methods.insert(
                method.name.to_string(),
                Arc::new(MethodChain::from_methods(vec![method])),
            );
        }
        registry.set_model("account.journal", Arc::new(class));
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        let journal = env.model("account.journal").browse(vec![Id::Db(1)]);
        journal
            .update_cache(vals! {"type": "bank", "code": "BNK"}, false)
            .await
            .expect("seed the journal cache");
        journal
    }

    #[tokio::test]
    async fn test_graph_title_and_key_by_type() {
        // bank: ['', _('Bank: Balance')]
        let journal = journal_recs(vec![Method::new("_graph_title_and_key", graphs::_graph_title_and_key)]).await;
        let ret = journal.call("_graph_title_and_key", &[], &Object::new()).await.unwrap();
        let value = match ret {
            Ret::Value(value) => value,
            _ => panic!("expected a value"),
        };
        let items = value.as_slice().unwrap();
        assert_eq!(items[0], v!(""));
        assert_eq!(items[1], v!("Bank: Balance"));

        // another type: sale gives 'Total'
        let sale = journal.clone();
        sale.update_cache(vals! {"type": "sale"}, false).await.unwrap();
        let ret = sale.call("_graph_title_and_key", &[], &Object::new()).await.unwrap();
        assert!(matches!(ret, Ret::Value(ref v) if v.as_slice().unwrap()[1] == v!("Total")));
    }

    #[tokio::test]
    async fn test_build_no_journal_error_msg() {
        let journal = journal_recs(vec![Method::new(
            "_build_no_journal_error_msg",
            actions::_build_no_journal_error_msg,
        )])
        .await;
        let ret = journal
            .call(
                "_build_no_journal_error_msg",
                &[v!("My Company"), v!(["purchase", "bank"])],
                &Object::new(),
            )
            .await
            .unwrap();
        let message = match ret {
            Ret::Value(value) => value.to_string(),
            _ => panic!("expected a value"),
        };
        assert_eq!(
            message,
            "No journal could be found in company My Company for any of those types: purchase, bank"
        );
    }

    #[tokio::test]
    async fn test_select_action_to_open_by_type_and_context() {
        let journal =
            journal_recs(vec![Method::new("_select_action_to_open", actions::_select_action_to_open)]).await;
        // no action_name in the context: the bank action
        let ret = journal.call("_select_action_to_open", &[], &Object::new()).await.unwrap();
        assert!(matches!(ret, Ret::Value(ref v) if *v == v!("action_bank_statement_tree")));

        // the action_name of the context wins
        let renamed = journal.with_context(vals! {"action_name": "account.my_action"});
        let ret = renamed.call("_select_action_to_open", &[], &Object::new()).await.unwrap();
        assert!(matches!(ret, Ret::Value(ref v) if *v == v!("account.my_action")));
    }

    #[tokio::test]
    async fn test_get_move_action_context_defaults() {
        let journal = journal_recs(vec![Method::new("_get_move_action_context", actions::_get_move_action_context)]).await;
        let ret = journal.call("_get_move_action_context", &[], &Object::new()).await.unwrap();
        let ctx = match ret {
            Ret::Value(value) => value.as_object().cloned().unwrap(),
            _ => panic!("expected a dict"),
        };
        // no default_journal_id in the context: the journal id is injected,
        // and a bank journal gets the entry move type + view_no_maturity
        assert_eq!(ctx.get("default_journal_id"), Some(&Value::Int(1)));
        assert_eq!(ctx.get("default_move_type"), Some(&Value::from("entry")));
        assert_eq!(ctx.get("view_no_maturity"), Some(&Value::Bool(true)));
    }

    #[tokio::test]
    async fn test_ids_helpers() {
        let journal = journal_recs(Vec::new()).await;
        assert_eq!(helpers::ids_param(&journal).unwrap(), Value::Array(vec![Value::Int(1)]));
        assert_eq!(
            helpers::ids_tuple_param(&journal).unwrap(),
            Value::Tuple(vec![Value::Int(1)])
        );
        assert_eq!(helpers::id_value(&journal).unwrap(), Value::Int(1));
        let empty = journal.browse(());
        assert_eq!(helpers::ids_param(&empty).unwrap(), Value::Array(Vec::new()));
        assert_eq!(helpers::id_value(&empty).unwrap(), Value::Bool(false));
    }
}
