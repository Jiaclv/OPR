//! Tests of the merge wizard, the reversal wizard, the batch sending wizard
//! and the two small wizards (autopost bills, mail compose extension) ported
//! by unit account-wiz-account_automatic_entry_wizard — the second half of the
//! [`super::tests`] suite, on the same no-database fixture.

use std::sync::atomic::Ordering;

use odoo::prelude::*;
use odoo_orm::method::Ret;

use super::tests::{
    cache_value, cached_value, date, fixture, future_date, new_record, past_date, value_of,
    DANGER_ALERTS_RAISED, INVOICES_GENERATED,
};
use super::key_string;

// ---------------------------------------------------------------------------
// The merge wizard (account_merge_wizard.py).
// ---------------------------------------------------------------------------

/// `default_get` requires at least two active accounts and sets the command.
#[tokio::test]
async fn test_merge_default_get() {
    let env = fixture(
        "test_merge_default_get",
        vals! {"active_model": "account.account", "active_ids": v!([41, 42, 43])},
    ).await;
    let wizard = new_record(&env, "account.merge.wizard", vals! {}).await;
    let res = value_of(
        wizard.call("default_get", &[v!(["account_ids"])], &Object::new()).await.expect("default_get"),
        "default_get",
    );
    let command = res.get("account_ids").and_then(Value::as_slice).and_then(|items| items.first()).expect("command");
    let command = command.as_slice().expect("triple");
    assert_eq!(command[0], v!(6));
    assert_eq!(
        command[2].as_slice().map(|ids| ids.to_vec()),
        Some(vec![Value::Int(41), Value::Int(42), Value::Int(43)])
    );

    // one active account only: "You must select at least 2 accounts."
    let env = fixture(
        "test_merge_default_get_one",
        vals! {"active_model": "account.account", "active_ids": v!([41])},
    ).await;
    let wizard = new_record(&env, "account.merge.wizard", vals! {}).await;
    let err = wizard
        .call("default_get", &[v!(["account_ids"])], &Object::new())
        .await
        .expect_err("single account");
    assert_eq!(err.exception_type(), "UserError");

    // another active model: "This can only be used on accounts."
    let env = fixture(
        "test_merge_default_get_wrong",
        vals! {"active_model": "account.move", "active_ids": v!([41, 42])},
    ).await;
    let wizard = new_record(&env, "account.merge.wizard", vals! {}).await;
    let err = wizard
        .call("default_get", &[v!(["account_ids"])], &Object::new())
        .await
        .expect_err("wrong model");
    assert_eq!(err.exception_type(), "UserError");
}

/// `_get_grouping_key`: the values of the grouping fields; two accounts with
/// the same fields give the same key.
#[tokio::test]
async fn test_merge_grouping_key() {
    let env = fixture("test_merge_grouping_key", vals! {"allowed_company_ids": v!([31])}).await;
    let wizard = new_record(&env, "account.merge.wizard", vals! {"is_group_by_name": false}).await;
    for account_id in [41, 42] {
        let account = env.model("account.account").browse(vec![odoo_orm::identifiers::Id::Db(account_id)]);
        cache_value(&env, &account, "account_type", v!("asset_fixed")).await;
        cache_value(&env, &account, "non_trade", Value::Bool(false)).await;
        cache_value(&env, &account, "currency_id", Value::Int(1)).await;
        cache_value(&env, &account, "reconcile", Value::Bool(true)).await;
        cache_value(&env, &account, "active", Value::Bool(true)).await;
        cache_value(&env, &account, "name", v!("Accounts")).await;
    }
    let key = value_of(
        wizard.call("_get_grouping_key", &[Value::Int(41)], &Object::new()).await.expect("key"),
        "_get_grouping_key",
    );
    assert_eq!(
        key.as_slice().map(|items| items.to_vec()),
        Some(vec![
            v!("asset_fixed"),
            Value::Bool(false),
            Value::Int(1),
            Value::Bool(true),
            Value::Bool(true),
        ])
    );
    // two accounts with the same values give the same canonical key
    let other = value_of(
        wizard.call("_get_grouping_key", &[Value::Int(42)], &Object::new()).await.expect("key"),
        "_get_grouping_key",
    );
    assert_eq!(key_string(&key), key_string(&other));
    // `is_group_by_name` adds the name to the fields
    let named_wizard = new_record(&env, "account.merge.wizard", vals! {"is_group_by_name": true}).await;
    let key_with_name = value_of(
        named_wizard.call("_get_grouping_key", &[Value::Int(41)], &Object::new()).await.expect("key"),
        "_get_grouping_key",
    );
    assert_eq!(key_with_name.as_slice().map(<[Value]>::len), Some(6));
    assert_eq!(key_with_name.as_slice().and_then(|items| items.last()), Some(&v!("Accounts")));
}

/// `_compute_disable_merge_button`: false as soon as a group holds two
/// mergeable lines, true otherwise.
#[tokio::test]
async fn test_merge_disable_merge_button() {
    let env = fixture("test_merge_disable", vals! {"allowed_company_ids": v!([31])}).await;
    let wizard = new_record(&env, "account.merge.wizard", vals! {}).await;
    let line_a = env.model("account.merge.wizard.line").new_record(
        vals! {"display_type": "account", "is_selected": true, "info": false, "grouping_key": "g1"},
        None,
        None,
    ).await.expect("line");
    let line_b = env.model("account.merge.wizard.line").new_record(
        vals! {"display_type": "account", "is_selected": true, "info": false, "grouping_key": "g1"},
        None,
        None,
    ).await.expect("line");
    cache_value(
        &env,
        &wizard,
        "wizard_line_ids",
        Value::from_vec(line_a.ids().iter().chain(line_b.ids().iter()).map(|id| id.to_value()).collect::<Vec<_>>()),
    )
    .await;

    wizard.call("_compute_disable_merge_button", &[], &Object::new()).await.expect("compute");
    assert_eq!(cached_value(&env, &wizard, "disable_merge_button").await, Value::Bool(false));

    // deselect one line: the group holds one line only → the button is enabled
    line_a.set("is_selected", Value::Bool(false)).await.expect("set");
    wizard.call("_compute_disable_merge_button", &[], &Object::new()).await.expect("compute");
    assert_eq!(cached_value(&env, &wizard, "disable_merge_button").await, Value::Bool(true));
}

/// `_get_group_name`: '{Trade} Receivable {USD} {Reconcilable} {Deprecated}'.
#[tokio::test]
async fn test_merge_group_name() {
    let env = fixture("test_merge_group_name", vals! {"allowed_company_ids": v!([31])}).await;
    let wizard = new_record(&env, "account.merge.wizard", vals! {"is_group_by_name": false}).await;
    let account = env.model("account.account").browse(vec![odoo_orm::identifiers::Id::Db(43)]);
    cache_value(&env, &account, "account_type", v!("asset_receivable")).await;
    cache_value(&env, &account, "non_trade", Value::Bool(true)).await;
    cache_value(&env, &account, "currency_id", Value::Int(1)).await;
    cache_value(&env, &account, "reconcile", Value::Bool(true)).await;
    cache_value(&env, &account, "active", Value::Bool(false)).await;
    cache_value(&env, &account, "name", v!("Debtors")).await;
    let currency = env.model("res.currency").browse(vec![odoo_orm::identifiers::Id::Db(1)]);
    cache_value(&env, &currency, "name", v!("USD")).await;
    let line = env.model("account.merge.wizard.line").new_record(
        vals! {"display_type": "line_section", "account_id": 43},
        None,
        None,
    ).await.expect("line");
    cache_value(&env, &line, "wizard_id", wizard.id().expect("id").to_value()).await;

    let name = value_of(line.call("_get_group_name", &[], &Object::new()).await.expect("name"), "_get_group_name");
    assert_eq!(name.as_str(), Some("Non-trade Receivable (USD, Reconcilable, Deprecated)"));

    // a group-by-name wizard: '{name} ({type}, {elements})'
    let named_wizard = new_record(&env, "account.merge.wizard", vals! {"is_group_by_name": true}).await;
    cache_value(&env, &line, "wizard_id", named_wizard.id().expect("id").to_value()).await;
    let name = value_of(line.call("_get_group_name", &[], &Object::new()).await.expect("name"), "_get_group_name");
    assert_eq!(name.as_str(), Some("Debtors (Non-trade Receivable, USD, Reconcilable, Deprecated)"));
}

/// `_apply_hashed_moves_constraint`: the second hashed line of a group is
/// flagged.
#[tokio::test]
async fn test_merge_hashed_moves_constraint() {
    let env = fixture("test_merge_hashed", vals! {"allowed_company_ids": v!([31])}).await;
    for account_id in [41, 42] {
        let account = env.model("account.account").browse(vec![odoo_orm::identifiers::Id::Db(account_id)]);
        cache_value(&env, &account, "display_name", Value::from(format!("Account {account_id}"))).await;
    }
    let line_a = env.model("account.merge.wizard.line").new_record(
        vals! {"is_selected": true, "info": false, "account_has_hashed_entries": true, "account_id": 41},
        None,
        None,
    ).await.expect("line");
    let line_b = env.model("account.merge.wizard.line").new_record(
        vals! {"is_selected": true, "info": false, "account_has_hashed_entries": true, "account_id": 42},
        None,
        None,
    ).await.expect("line");
    let group = line_a.concat_one(&line_b).expect("group");
    group.call("_apply_hashed_moves_constraint", &[], &Object::new()).await.expect("constraint");
    assert_eq!(cached_value(&env, &line_a, "info").await, Value::Null);
    assert_eq!(
        cached_value(&env, &line_b, "info").await.as_str(),
        Some("Contains hashed entries, but Account 41 also has hashed entries.")
    );
}

/// `_apply_different_companies_constraint`: the second line sharing a company
/// is flagged with the account of the first one.
#[tokio::test]
async fn test_merge_companies_constraint() {
    let env = fixture("test_merge_companies", vals! {"allowed_company_ids": v!([31])}).await;
    for account_id in [41, 42] {
        let account = env.model("account.account").browse(vec![odoo_orm::identifiers::Id::Db(account_id)]);
        cache_value(&env, &account, "display_name", Value::from(format!("Account {account_id}"))).await;
    }
    let line_a = env.model("account.merge.wizard.line").new_record(
        vals! {"is_selected": true, "info": false, "account_id": 41},
        None,
        None,
    ).await.expect("line");
    cache_value(&env, &line_a, "company_ids", Value::from_vec([Value::Int(31)])).await;
    let line_b = env.model("account.merge.wizard.line").new_record(
        vals! {"is_selected": true, "info": false, "account_id": 42},
        None,
        None,
    ).await.expect("line");
    cache_value(&env, &line_b, "company_ids", Value::from_vec([Value::Int(31)]))
        .await;
    let group = line_a.concat_one(&line_b).expect("group");
    group.call("_apply_different_companies_constraint", &[], &Object::new()).await.expect("constraint");
    assert_eq!(cached_value(&env, &line_a, "info").await, Value::Null);
    assert_eq!(
        cached_value(&env, &line_b, "info").await.as_str(),
        Some("Belongs to the same company as Account 41.")
    );
}

// ---------------------------------------------------------------------------
// The small wizards.
// ---------------------------------------------------------------------------

/// The three buttons of the autopost bills wizard switch the partner mode.
#[tokio::test]
async fn test_autopost_bills_wizard_actions() {
    let env = fixture("test_autopost", vals! {"allowed_company_ids": v!([31])}).await;
    let partner = env.model("res.partner").new_record(vals! {"autopost_bills": "never"}, None, None).await.expect("partner");
    let wizard = new_record(&env, "account.autopost.bills.wizard", vals! {}).await;
    cache_value(&env, &wizard, "partner_id", partner.id().expect("id").to_value()).await;

    wizard.call("action_automate_partner", &[], &Object::new()).await.expect("action");
    assert_eq!(cached_value(&env, &partner, "autopost_bills").await, v!("always"));
    wizard.call("action_ask_later", &[], &Object::new()).await.expect("action");
    assert_eq!(cached_value(&env, &partner, "autopost_bills").await, v!("ask"));
    wizard.call("action_never_automate_partner", &[], &Object::new()).await.expect("action");
    assert_eq!(cached_value(&env, &partner, "autopost_bills").await, v!("never"));
}

/// `_compute_attachment_ids` of the mail compose extension: the invoice PDF
/// report of the move is appended; a composer of another model stops the
/// whole method (the Python `return`).
#[tokio::test]
async fn test_mail_compose_attachment_ids() {
    let env = fixture("test_mail_compose", vals! {"allowed_company_ids": v!([31])}).await;
    let composer = new_record(&env, "mail.compose.message", vals! {"model": "account.move"}).await;
    cache_value(&env, &composer, "attachment_ids", Value::from_vec([Value::Int(7)])).await;
    let move_ = env.model("account.move").browse(vec![odoo_orm::identifiers::Id::Db(21)]);
    cache_value(&env, &move_, "invoice_pdf_report_id", Value::Int(33)).await;

    composer.call("_compute_attachment_ids", &[], &Object::new()).await.expect("compute");
    // the write of a new record stores the linked ids as new ids wrapping the
    // origin id (the port's `align_new_id`); the origins are 7 and 33
    let attachments = composer.recs("attachment_ids").await.expect("attachments");
    assert_eq!(attachments.origin_ids(), vec![odoo_orm::identifiers::Id::Db(7), odoo_orm::identifiers::Id::Db(33)]);

    // another model: the inherited value is kept (the Python `return` ends the
    // whole method)
    let composer = new_record(&env, "mail.compose.message", vals! {"model": "res.partner"}).await;
    cache_value(&env, &composer, "attachment_ids", Value::from_vec([Value::Int(7)])).await;
    composer.call("_compute_attachment_ids", &[], &Object::new()).await.expect("compute");
    let attachments = composer.recs("attachment_ids").await.expect("attachments");
    assert_eq!(attachments.origin_ids(), vec![odoo_orm::identifiers::Id::Db(7)]);
}

// ---------------------------------------------------------------------------
// The reversal wizard (account_move_reversal.py).
// ---------------------------------------------------------------------------

/// `_compute_from_moves` on a single move: the residual, the currency and the
/// move type.
#[tokio::test]
async fn test_reversal_from_moves() {
    let env = fixture("test_reversal_from_moves", vals! {"allowed_company_ids": v!([31])}).await;
    let wizard = new_record(&env, "account.move.reversal", vals! {}).await;
    cache_value(&env, &wizard, "move_ids", Value::from_vec([Value::Int(21)])).await;
    let move_ = env.model("account.move").browse(vec![odoo_orm::identifiers::Id::Db(21)]);
    cache_value(&env, &move_, "amount_residual", Value::from(42.5)).await;
    cache_value(&env, &move_, "currency_id", Value::Int(2)).await;
    cache_value(&env, &move_, "move_type", v!("entry")).await;

    wizard.call("_compute_from_moves", &[], &Object::new()).await.expect("compute");
    assert_eq!(cached_value(&env, &wizard, "residual").await, Value::from(42.5));
    assert_eq!(cached_value(&env, &wizard, "currency_id").await, Value::Int(2));
    assert_eq!(cached_value(&env, &wizard, "move_type").await, v!("entry"));
}

/// `_compute_from_moves` on several moves: zero residual, no currency and the
/// aggregated move type.
#[tokio::test]
async fn test_reversal_from_moves_multiple() {
    let env = fixture("test_reversal_from_moves_multi", vals! {"allowed_company_ids": v!([31])}).await;
    let wizard = new_record(&env, "account.move.reversal", vals! {}).await;
    cache_value(&env, &wizard, "move_ids", Value::from_vec([Value::Int(21), Value::Int(22)])).await;
    for index in 0..2 {
        let move_ = env.model("account.move").browse(vec![odoo_orm::identifiers::Id::Db(21 + index as i64)]);
        cache_value(&env, &move_, "amount_residual", Value::from(10.0)).await;
        cache_value(&env, &move_, "currency_id", Value::Int(2)).await;
        cache_value(&env, &move_, "move_type", v!("entry")).await;
    }
    wizard.call("_compute_from_moves", &[], &Object::new()).await.expect("compute");
    assert_eq!(cached_value(&env, &wizard, "residual").await, Value::from(0.0));
    assert_eq!(cached_value(&env, &wizard, "currency_id").await, Value::Int(2)); // one distinct currency
    assert_eq!(cached_value(&env, &wizard, "move_type").await, v!("entry")); // all entries
}

/// `default_get` fills the company and the selected posted moves.
#[tokio::test]
async fn test_reversal_default_get() {
    let env = fixture(
        "test_reversal_default_get",
        vals! {"active_model": "account.move", "active_ids": v!([21, 22])},
    ).await;
    for index in 0..2 {
        let move_ = env.model("account.move").browse(vec![odoo_orm::identifiers::Id::Db(21 + index as i64)]);
        cache_value(&env, &move_, "state", v!("posted")).await;
        cache_value(&env, &move_, "company_id", Value::Int(31)).await;
    }
    let wizard = new_record(&env, "account.move.reversal", vals! {}).await;
    let res = value_of(
        wizard.call("default_get", &[v!(["company_id", "move_ids"])], &Object::new()).await.expect("default_get"),
        "default_get",
    );
    assert_eq!(res.get("company_id"), Some(&Value::Int(31)));
    let command = res.get("move_ids").and_then(Value::as_slice).and_then(|items| items.first()).and_then(Value::as_slice).unwrap().to_vec();
    assert_eq!(command[0], v!(6));
    assert_eq!(command[2].as_slice().map(|ids| ids.to_vec()), Some(vec![Value::Int(21), Value::Int(22)]));

    // moves of two companies: "must belong to the same company"
    let env = fixture(
        "test_reversal_default_get_companies",
        vals! {"active_model": "account.move", "active_ids": v!([21, 22])},
    ).await;
    for (index, company_id) in [31i64, 32].iter().enumerate() {
        let move_ = env.model("account.move").browse(vec![odoo_orm::identifiers::Id::Db(21 + index as i64)]);
        cache_value(&env, &move_, "state", v!("posted")).await;
        cache_value(&env, &move_, "company_id", Value::Int(*company_id)).await;
    }
    let wizard = new_record(&env, "account.move.reversal", vals! {}).await;
    let err = wizard
        .call("default_get", &[v!(["company_id"])], &Object::new())
        .await
        .expect_err("two companies");
    assert_eq!(err.exception_type(), "UserError");

    // a draft move: "it has to be posted first"
    let env = fixture(
        "test_reversal_default_get_draft",
        vals! {"active_model": "account.move", "active_ids": v!([21])},
    ).await;
    let move_ = env.model("account.move").browse(vec![odoo_orm::identifiers::Id::Db(21)]);
    cache_value(&env, &move_, "state", v!("draft")).await;
    cache_value(&env, &move_, "company_id", Value::Int(31)).await;
    let wizard = new_record(&env, "account.move.reversal", vals! {}).await;
    let err = wizard
        .call("default_get", &[v!(["move_ids"])], &Object::new())
        .await
        .expect_err("draft move");
    assert_eq!(err.exception_type(), "UserError");
}

/// `reverse_moves` on two posted entries: the batches split the cancellable
/// moves from the auto-posted ones, the reversal moves are collected and the
/// action opens them.
#[tokio::test]
async fn test_reversal_reverse_moves() {
    let env = fixture("test_reversal_reverse", vals! {"allowed_company_ids": v!([31])}).await;
    let wizard = new_record(&env, "account.move.reversal", vals! {}).await;
    cache_value(&env, &wizard, "date", date("2026-01-31")).await;
    cache_value(&env, &wizard, "reason", v!("Mistake")).await;
    cache_value(&env, &wizard, "journal_id", Value::Int(61)).await;
    cache_value(&env, &wizard, "move_type", v!("entry")).await;
    cache_value(&env, &wizard, "move_ids", Value::from_vec([Value::Int(21), Value::Int(22)])).await;
    for index in 0..2 {
        let move_ = env.model("account.move").browse(vec![odoo_orm::identifiers::Id::Db(21 + index as i64)]);
        cache_value(&env, &move_, "name", Value::from(format!("MOV/2026/00{}", index + 1))).await;
        cache_value(&env, &move_, "date", date("2026-01-15")).await;
        cache_value(&env, &move_, "move_type", v!("entry")).await;
        cache_value(&env, &move_, "invoice_payment_term_id", Value::Bool(false)).await;
        cache_value(&env, &move_, "invoice_user_id", Value::Bool(false)).await;
        cache_value(&env, &move_, "invoice_origin", Value::Bool(false)).await;
        cache_value(&env, &move_, "invoice_currency_rate", Value::from(1.0)).await;
        cache_value(&env, &move_, "partner_id", Value::Bool(false)).await;
    }
    // the reversal moves the `_reverse_moves` stand-in answers (their names
    // feed the log bodies of the zip)
    for index in 0..2 {
        let reverse = env.model("account.move").browse(vec![odoo_orm::identifiers::Id::Db(100 + index as i64)]);
        cache_value(&env, &reverse, "name", Value::from(format!("MOV/2026/REV/{}", index + 1))).await;
        cache_value(&env, &reverse, "date", date("2026-01-15")).await;
        cache_value(&env, &reverse, "move_type", v!("entry")).await;
    }

    let action = value_of(
        wizard.call("reverse_moves", &[], &vals! {"is_modify": false}).await.expect("reverse"),
        "reverse_moves",
    );
    assert_eq!(action.get("name").and_then(Value::as_str), Some("Reverse Moves"));
    assert_eq!(action.get("res_model").and_then(Value::as_str), Some("account.move"));
    // two reversal moves (one per batch): a list action
    assert_eq!(action.get("view_mode").and_then(Value::as_str), Some("list,form"));
    assert_eq!(
        action.get("domain").and_then(Value::as_slice).and_then(|items| items.first()).and_then(Value::as_slice).map(|leaf| leaf.to_vec()),
        Some(vec![v!("id"), v!("in"), Value::from_vec([Value::Int(100), Value::Int(101)])])
    );
    // `self.new_move_ids = moves_to_redirect` — the write of a new record
    // stores the linked ids as new ids wrapping the origin id (the port's
    // convention)
    let new_move_ids = wizard.recs("new_move_ids").await.expect("new moves");
    assert_eq!(
        new_move_ids.origin_ids(),
        vec![odoo_orm::identifiers::Id::Db(100), odoo_orm::identifiers::Id::Db(101)]
    );

    // `refund_moves` / `modify_moves` dispatch on `reverse_moves`
    let action = value_of(
        wizard.call("refund_moves", &[], &Object::new()).await.expect("refund"),
        "refund_moves",
    );
    assert_eq!(action.get("name").and_then(Value::as_str), Some("Reverse Moves"));
}

/// `_prepare_default_reversal` builds the ref, the journal and the auto-post
/// date of the reversal of one move.
#[tokio::test]
async fn test_reversal_prepare_default() {
    let env = fixture("test_reversal_prepare", vals! {"allowed_company_ids": v!([31])}).await;
    let wizard = new_record(&env, "account.move.reversal", vals! {}).await;
    cache_value(&env, &wizard, "date", future_date()).await;
    cache_value(&env, &wizard, "reason", v!("Mistake")).await;
    cache_value(&env, &wizard, "journal_id", Value::Int(61)).await;
    let move_ = env.model("account.move").browse(vec![odoo_orm::identifiers::Id::Db(21)]);
    cache_value(&env, &move_, "name", v!("MOV/2026/001")).await;
    cache_value(&env, &move_, "date", date("2026-01-15")).await;
    cache_value(&env, &move_, "invoice_payment_term_id", Value::Bool(false)).await;
    cache_value(&env, &move_, "invoice_origin", v!("SO/001")).await;
    cache_value(&env, &move_, "invoice_currency_rate", Value::from(1.0)).await;
    cache_value(&env, &move_, "invoice_user_id", Value::Bool(false)).await;

    let vals = value_of(
        wizard.call("_prepare_default_reversal", &[Value::Int(21)], &Object::new()).await.expect("vals"),
        "_prepare_default_reversal",
    );
    let vals = vals.as_object().expect("dict");
    // `'Reversal of: %(move_name)s, %(reason)s'`
    assert_eq!(vals.get("ref").and_then(Value::as_str), Some("Reversal of: MOV/2026/001, Mistake"));
    assert_eq!(vals.get("date"), Some(&future_date()));
    assert_eq!(vals.get("invoice_date_due"), Some(&future_date()));
    // `move.is_invoice() and ... or False` — not an invoice in the fixture
    assert_eq!(vals.get("invoice_date"), Some(&Value::Bool(false)));
    assert_eq!(vals.get("journal_id"), Some(&Value::Int(61)));
    // the reversal date is in the future: `at_date`
    assert_eq!(vals.get("auto_post").and_then(Value::as_str), Some("at_date"));
    assert_eq!(vals.get("invoice_origin").and_then(Value::as_str), Some("SO/001"));

    // a past reversal date: `no`
    let wizard = new_record(&env, "account.move.reversal", vals! {}).await;
    cache_value(&env, &wizard, "date", past_date()).await;
    cache_value(&env, &wizard, "reason", Value::Bool(false)).await;
    cache_value(&env, &wizard, "journal_id", Value::Int(61)).await;
    let vals = value_of(
        wizard.call("_prepare_default_reversal", &[Value::Int(21)], &Object::new()).await.expect("vals"),
        "_prepare_default_reversal",
    );
    let vals = vals.as_object().expect("dict");
    assert_eq!(vals.get("auto_post").and_then(Value::as_str), Some("no"));
    assert_eq!(vals.get("ref").and_then(Value::as_str), Some("Reversal of: MOV/2026/001"));
}

/// `_modify_default_reverse_values` keeps the vendor attachment.
#[tokio::test]
async fn test_reversal_modify_defaults() {
    let env = fixture("test_reversal_modify", vals! {"allowed_company_ids": v!([31])}).await;
    let wizard = new_record(&env, "account.move.reversal", vals! {}).await;
    cache_value(&env, &wizard, "date", date("2026-01-31")).await;
    let move_ = env.model("account.move").browse(vec![odoo_orm::identifiers::Id::Db(21)]);
    cache_value(&env, &move_, "move_type", v!("in_invoice")).await;
    cache_value(&env, &move_, "message_main_attachment_id", Value::Int(9)).await;
    cache_value(&env, &move_, "invoice_origin", v!("SO/001")).await;

    let data = value_of(
        wizard.call("_modify_default_reverse_values", &[Value::Int(21)], &Object::new()).await.expect("data"),
        "_modify_default_reverse_values",
    );
    let data = data.as_object().expect("dict");
    assert_eq!(data.get("date"), Some(&date("2026-01-31")));
    // the attachment is copied (`res_id` False) and linked: the fixture copy
    // answers the attachment 90
    assert_eq!(data.get("message_main_attachment_id"), Some(&Value::Int(90)));
    let commands = data.get("attachment_ids").and_then(Value::as_slice).expect("commands");
    let command = commands.first().and_then(Value::as_slice).expect("triple");
    assert_eq!(command[0], v!(4)); // Command.link
    assert_eq!(command[1], v!(90));

    // a customer invoice has no vendor attachment to keep
    let move_ = env.model("account.move").browse(vec![odoo_orm::identifiers::Id::Db(21)]);
    cache_value(&env, &move_, "move_type", v!("out_invoice")).await;
    let data = value_of(
        wizard.call("_modify_default_reverse_values", &[Value::Int(21)], &Object::new()).await.expect("data"),
        "_modify_default_reverse_values",
    );
    let data = data.as_object().expect("dict");
    assert!(data.get("attachment_ids").is_none());
    assert!(data.get("message_main_attachment_id").is_none());
}

// ---------------------------------------------------------------------------
// The batch sending wizard (account_move_send_batch_wizard.py).
// ---------------------------------------------------------------------------

/// `_compute_summary_data` aggregates the per-move settings into the counters.
#[tokio::test]
async fn test_send_batch_summary_data() {
    let env = fixture("test_send_batch_summary", vals! {"allowed_company_ids": v!([31])}).await;
    let wizard = new_record(&env, "account.move.send.batch.wizard", vals! {}).await;
    cache_value(&env, &wizard, "move_ids", Value::from_vec([Value::Int(21), Value::Int(22)])).await;
    let partner = env.model("res.partner").browse(vec![odoo_orm::identifiers::Id::Db(2)]);
    cache_value(&env, &partner, "name", v!("Partner")).await;
    cache_value(&env, &partner, "email", v!("a@b.c")).await;
    for (index, name) in [v!("INV/001"), Value::Bool(false)].iter().enumerate() {
        let move_ = env.model("account.move").browse(vec![odoo_orm::identifiers::Id::Db(21 + index as i64)]);
        cache_value(&env, &move_, "name", name.clone()).await;
        cache_value(&env, &move_, "partner_id", Value::Int(2)).await;
    }

    wizard.call("_compute_summary_data", &[], &Object::new()).await.expect("compute");
    let summary = cached_value(&env, &wizard, "summary_data").await;
    let summary = summary.as_object().expect("dict");
    // the applicable methods of the fixture: email and manual
    let email = summary.get("email").and_then(Value::as_object).expect("email entry");
    assert_eq!(email.get("count"), Some(&Value::Int(2)));
    assert_eq!(email.get("label").and_then(Value::as_str), Some("by Email"));
    let moves = email.get("moves").and_then(Value::as_slice).expect("moves");
    assert_eq!(moves.len(), 2);
    assert_eq!(moves[0].get("id"), Some(&Value::Int(21)));
    assert_eq!(moves[0].get("name").and_then(Value::as_str), Some("INV/001"));
    assert_eq!(moves[0].get("partner_name").and_then(Value::as_str), Some("Partner"));
    assert_eq!(moves[1].get("name").and_then(Value::as_str), Some("Draft"));
    let manual = summary.get("manual").and_then(Value::as_object).expect("manual entry");
    assert_eq!(manual.get("count"), Some(&Value::Int(2)));
    assert_eq!(manual.get("label").and_then(Value::as_str), Some("Manually"));
}

/// `_compute_alerts` keys the per-move settings by the move id and calls the
/// inherited `_get_alerts`.
#[tokio::test]
async fn test_send_batch_alerts() {
    let env = fixture("test_send_batch_alerts", vals! {"allowed_company_ids": v!([31])}).await;
    let wizard = new_record(&env, "account.move.send.batch.wizard", vals! {}).await;
    cache_value(&env, &wizard, "move_ids", Value::from_vec([Value::Int(21)])).await;
    let move_ = env.model("account.move").browse(vec![odoo_orm::identifiers::Id::Db(21)]);
    cache_value(&env, &move_, "name", v!("INV/001")).await;
    cache_value(&env, &move_, "partner_id", Value::Bool(false)).await;

    wizard.call("_compute_alerts", &[], &Object::new()).await.expect("compute");
    let alerts = cached_value(&env, &wizard, "alerts").await;
    // the `_get_alerts` stand-in answers `{}` — the empty alerts of the
    // fixture (a falsy Json value reads back as the falsy cache shape)
    assert!(!alerts.is_truthy());
}

/// `action_send_and_print` with `force_synchronous` sends directly and raises
/// the danger alerts first when there are alerts.
#[tokio::test]
async fn test_send_batch_action_synchronous() {
    let env = fixture("test_send_batch_sync", vals! {"allowed_company_ids": v!([31])}).await;
    let wizard = new_record(&env, "account.move.send.batch.wizard", vals! {}).await;
    cache_value(&env, &wizard, "move_ids", Value::from_vec([Value::Int(21)])).await;
    cache_value(&env, &wizard, "alerts", v!({"email": "Partner has no email address"})).await;
    let move_ = env.model("account.move").browse(vec![odoo_orm::identifiers::Id::Db(21)]);
    cache_value(&env, &move_, "partner_id", Value::Bool(false)).await;

    DANGER_ALERTS_RAISED.store(false, Ordering::SeqCst);
    INVOICES_GENERATED.store(false, Ordering::SeqCst);
    let ret = wizard
        .call("action_send_and_print", &[], &vals! {"force_synchronous": true, "allow_fallback_pdf": true})
        .await
        .expect("action");
    assert!(DANGER_ALERTS_RAISED.load(Ordering::SeqCst));
    assert!(INVOICES_GENERATED.load(Ordering::SeqCst));
    // the Python method returns None after the synchronous sending
    assert!(matches!(ret, Ret::None));

    // without alerts the danger alerts are not raised
    wizard.set("alerts", Value::Bool(false)).await.expect("set");
    DANGER_ALERTS_RAISED.store(false, Ordering::SeqCst);
    wizard
        .call("action_send_and_print", &[], &vals! {"force_synchronous": true, "allow_fallback_pdf": false})
        .await
        .expect("action");
    assert!(!DANGER_ALERTS_RAISED.load(Ordering::SeqCst));
}

/// `_check_move_ids_constraints` delegates to the inherited
/// `_check_move_constraints` of `account.move.send`.
#[tokio::test]
async fn test_send_batch_constraints() {
    let env = fixture("test_send_batch_constraints", vals! {"allowed_company_ids": v!([31])}).await;
    let wizard = new_record(&env, "account.move.send.batch.wizard", vals! {}).await;
    cache_value(&env, &wizard, "move_ids", Value::from_vec([Value::Int(21)])).await;
    wizard.call("_check_move_ids_constraints", &[], &Object::new()).await.expect("constraints");
}
