//! Port of `odoo/addons/account/wizard/account_resequence.py` (unit
//! account-wiz-account_resequence): `AccountResequenceWizard`
//! (`account.resequence.wizard`), the transient wizard that renumbers the
//! journal entries of a period.

use std::sync::Arc;

use chrono::Datelike;
use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::lang;
use odoo_orm::method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;
use odoo_tools::date_utils;

use super::{command_set, id_key, json_dumps, json_loads, py_format_str, py_or, ret_object, ret_value};

// ---------------------------------------------------------------------------
// `AccountResequenceWizard` (account_resequence.py:10-168).
// ---------------------------------------------------------------------------

/// `class AccountResequenceWizard(models.TransientModel)` (account_resequence.py:10):
/// "Remake the sequence of Journal Entries."
pub struct AccountResequenceWizard;

impl ModelDef for AccountResequenceWizard {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.resequence.wizard") // _name
            .description("Remake the sequence of Journal Entries.") // _description
            .transient()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("sequence_number_reset").compute("_compute_sequence_number_reset"),
            FieldDef::date("first_date")
                .help("Date (inclusive) from which the numbers are resequenced."),
            FieldDef::date("end_date")
                .help("Date (inclusive) to which the numbers are resequenced. If not set, all Journal Entries up to the end of the period are resequenced."),
            FieldDef::char("first_name")
                .compute("_compute_first_name")
                .readonly(false)
                .store(true)
                .required(true)
                .string("First New Sequence"),
            FieldDef::selection(
                "ordering",
                SelectionSpec::Static(vec![
                    ("keep".to_string(), "Keep current order".to_string()),
                    ("date".to_string(), "Reorder by accounting date".to_string()),
                ]),
            )
            .required(true)
            .default("keep"),
            FieldDef::many2many("move_ids", "account.move", "", "", ""),
            FieldDef::text("new_values").compute("_compute_new_values"),
            FieldDef::text("preview_moves").compute("_compute_preview_moves"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("default_get", default_get).model(),
            Method::new("_compute_sequence_number_reset", _compute_sequence_number_reset).depends(&["first_name"]),
            Method::new("_compute_first_name", _compute_first_name).depends(&["move_ids"]),
            Method::new("_compute_preview_moves", _compute_preview_moves).depends(&["new_values", "ordering"]),
            Method::new("_compute_new_values", _compute_new_values)
                .depends(&["first_name", "move_ids", "sequence_number_reset"]),
            Method::new("resequence", resequence),
        ]
    }
}

method! {
    /// `default_get(self, fields)` (account_resequence.py:24), `@api.model`
    /// — adds the active moves to the defaults, checking they share the
    /// journal and its sequences.
    pub async fn default_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Vec<String> = p.opt("fields")?
            .ok_or_else(|| OdooError::internal("default_get() missing 1 required positional argument: 'fields'"))?;
        p.done()?;
        let mut values = ret_object(cx.call_super(recs, args, kwargs).await?, "default_get")?;
        if !fields.iter().any(|name| name == "move_ids") {
            return Ok(Ret::Value(Value::Object(values)));
        }
        let moves_model = recs.model("account.move");
        let mut active_move_ids = moves_model.browse(());
        // `self.env.context['active_model'] == 'account.move' and 'active_ids' in self.env.context`
        let context = recs.env().context();
        let active_model = context
            .get("active_model")
            .ok_or_else(|| OdooError::internal("KeyError: 'active_model'"))?;
        if active_model.as_str() == Some("account.move") {
            if let Some(active_ids) = context.get("active_ids") {
                active_move_ids = moves_model.browse(super::ids_of_value(active_ids));
            }
        }
        // `len(active_move_ids.journal_id) > 1` — the union of the journals
        let journals = active_move_ids.mapped_recs("journal_id").await?;
        if journals.len() > 1 {
            return Err(OdooError::user("You can only resequence items from the same journal"));
        }
        let move_types = distinct_values(&active_move_ids.mapped("move_type").await?);
        // `active_move_ids.journal_id.refund_sequence` — `False` on an empty
        // journal recordset, the boolean on the singleton (the union has at
        // most one journal after the check above)
        let refund_sequence = if journals.len() == 1 {
            journals.get("refund_sequence").await?.is_truthy()
        } else {
            false
        };
        if refund_sequence
            && (move_types.iter().any(|t| t.as_str() == Some("in_refund"))
                || move_types.iter().any(|t| t.as_str() == Some("out_refund")))
            && move_types.len() > 1
        {
            return Err(OdooError::user("The sequences of this journal are different for Invoices and Refunds but you selected some of both types."));
        }
        // `set(active_move_ids.mapped(lambda x: bool(x.origin_payment_id)))`
        let mut is_payment: Vec<bool> = Vec::new();
        for mv in active_move_ids.iter() {
            let payment = mv.get("origin_payment_id").await?.is_truthy();
            if !is_payment.contains(&payment) {
                is_payment.push(payment);
            }
        }
        let payment_sequence = if journals.len() == 1 {
            journals.get("payment_sequence").await?.is_truthy()
        } else {
            false
        };
        if payment_sequence && is_payment.len() > 1 {
            return Err(OdooError::user("The sequences of this journal are different for Payments and non-Payments but you selected some of both types."));
        }
        values.insert("move_ids".to_string(), v!([command_set(active_move_ids.int_ids()?)]));
        Ok(Ret::Value(Value::Object(values)))
    }
}

/// Python `set(values)`: the distinct values, in first-occurrence order (the
/// Python set is unordered; the port keeps a deterministic order).
pub(crate) fn distinct_values(values: &[Value]) -> Vec<Value> {
    let mut distinct: Vec<Value> = Vec::new();
    for value in values {
        if !distinct.iter().any(|seen| seen.py_eq(value)) {
            distinct.push(value.clone());
        }
    }
    distinct
}

method! {
    /// `_compute_sequence_number_reset(self)` (account_resequence.py:50),
    /// `@api.depends('first_name')`.
    pub async fn _compute_sequence_number_reset(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let first_move = record.recs("move_ids").await?.at(0)?;
            let first_name = record.get("first_name").await?;
            let reset = ret_value(
                first_move.call("_deduce_sequence_number_reset", &[first_name], &Object::new()).await?,
                "account.move._deduce_sequence_number_reset",
            )?;
            record.set("sequence_number_reset", reset).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_first_name(self)` (account_resequence.py:55),
    /// `@api.depends('move_ids')`.
    pub async fn _compute_first_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.set("first_name", "").await?;
        for record in recs.iter() {
            let move_ids = record.recs("move_ids").await?;
            if !move_ids.is_empty() {
                // `min(move_ids._origin.mapped(lambda move: move.name or ""))`
                let mut smallest: Option<String> = None;
                for mv in move_ids.origin().iter() {
                    let name = py_or(&mv.get("name").await?, &Value::from(""));
                    let name = name.to_string();
                    if smallest.as_ref().is_none_or(|seen| name < *seen) {
                        smallest = Some(name);
                    }
                }
                record.set("first_name", smallest.unwrap_or_default()).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_preview_moves(self)` (account_resequence.py:62),
    /// `@api.depends('new_values', 'ordering')` — reduce the computed
    /// new_values to a smaller set to display in the preview.
    pub async fn _compute_preview_moves(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let reset = record.get("sequence_number_reset").await?;
            let reset = reset.as_str().unwrap_or_default().to_string();
            // `sorted(json.loads(record.new_values).values(), key=lambda x: x['server-date'], reverse=True)`
            let new_values = json_loads(&record.get("new_values").await?.to_string())?;
            let mut lines: Vec<Value> = new_values
                .as_object()
                .ok_or_else(|| OdooError::internal("_compute_preview_moves: new_values is not a dict"))?
                .values()
                .cloned()
                .collect();
            // stable descending sort on the 'server-date' string
            lines.sort_by(|a, b| {
                let key = |line: &Value| line.get("server-date").cloned().unwrap_or(Value::Bool(false));
                key(b).py_cmp(&key(a)).unwrap_or(std::cmp::Ordering::Equal)
            });
            let mut change_lines: Vec<Value> = Vec::new();
            let mut in_elipsis: i64 = 0;
            let mut previous_line: Option<Value> = None;
            for (i, line) in lines.iter().enumerate() {
                // `i < 3 or i == len(new_values) - 1 or line['new_by_name'] != line['new_by_date']`
                // or the reset-dependent date-prefix checks against the previous line
                let different_by_name = !line
                    .get("new_by_name")
                    .unwrap_or(&Value::Null)
                    .py_eq(line.get("new_by_date").unwrap_or(&Value::Null));
                let year_boundary = |line: &Value, previous: &Value, field: &str, width: usize| {
                    slice_of(line, field, width) != slice_of(previous, field, width)
                };
                let show = i < 3
                    || i == lines.len() - 1
                    || different_by_name
                    || (reset == "year" && previous_line.as_ref().is_some_and(|previous| {
                        year_boundary(line, previous, "server-date", 4)
                    }))
                    || (reset == "year_range" && previous_line.as_ref().is_some_and(|previous| {
                        year_boundary(line, previous, "server-year-start-date", 4)
                    }))
                    || (reset == "month" && previous_line.as_ref().is_some_and(|previous| {
                        year_boundary(line, previous, "server-date", 7)
                    }));
                if show {
                    if in_elipsis > 0 {
                        // `'... (%(nb_of_values)s other)', nb_of_values=in_elipsis`
                        change_lines.push(v!({
                            "id": format!("other_{}", line.get("id").cloned().unwrap_or(Value::Bool(false)).to_string()),
                            "current_name": format!("... ({in_elipsis} other)"),
                            "new_by_name": "...",
                            "new_by_date": "...",
                            "date": "...",
                        }));
                        in_elipsis = 0;
                    }
                    change_lines.push(line.clone());
                } else {
                    in_elipsis += 1;
                }
                previous_line = Some(line.clone());
            }
            let preview = v!({
                "ordering": record.get("ordering").await?,
                "changeLines": change_lines,
            });
            record.set("preview_moves", json_dumps(&preview)?).await?;
        }
        Ok(Ret::None)
    }
}

/// Python `line[field][0:width]`: the first ``width`` characters of the
/// string value (an empty string when the value is missing or not a string).
fn slice_of(line: &Value, field: &str, width: usize) -> String {
    line.get(field)
        .and_then(Value::as_str)
        .map(|text| text.chars().take(width).collect())
        .unwrap_or_default()
}

method! {
    /// `_compute_new_values(self)` (account_resequence.py:94),
    /// `@api.depends('first_name', 'move_ids', 'sequence_number_reset')` —
    /// compute the proposed new values.
    ///
    /// Sets a json string on new_values representing a dictionary thats maps
    /// account.move ids to a dictionary containing the name if we execute the
    /// action, and information relative to the preview widget.
    pub async fn _compute_new_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.set("new_values", "{}").await?;
        for record in recs.filtered_field("first_name").await?.iter() {
            let first_name = record.get("first_name").await?;
            // Sort the moves by period depending on the sequence number reset
            let move_ids = record.recs("move_ids").await?.origin();
            let wizard = record.clone();
            let moves_by_period = move_ids
                .grouped(|move_rec| {
                    let wizard = wizard.clone();
                    async move { get_move_key(&wizard, &move_rec).await }
                })
                .await?;
            let first_move = move_ids.at(0)?;
            // `seq_format, format_values = move._get_sequence_format_param(first_name)`
            let (seq_format, format_values) = {
                let ret = first_move
                    .call("_get_sequence_format_param", &[first_name.clone()], &Object::new())
                    .await?;
                let items = ret_value(ret, "account.move._get_sequence_format_param")?
                    .as_slice()
                    .ok_or_else(|| {
                        OdooError::internal("_get_sequence_format_param did not return (format, values)")
                    })?
                    .to_vec();
                if items.len() != 2 {
                    return Err(OdooError::internal(
                        "_get_sequence_format_param did not return (format, values)",
                    ));
                }
                let format = items[0]
                    .as_str()
                    .ok_or_else(|| OdooError::internal("_get_sequence_format_param: format is not a str"))?
                    .to_string();
                let values = items[1]
                    .as_object()
                    .cloned()
                    .ok_or_else(|| OdooError::internal("_get_sequence_format_param: values is not a dict"))?;
                (format, values)
            };
            let sequence_number_reset = ret_value(
                first_move
                    .call("_deduce_sequence_number_reset", &[first_name.clone()], &Object::new())
                    .await?,
                "account.move._deduce_sequence_number_reset",
            )?;
            let mut new_values: Object = Object::new();
            let period_count = moves_by_period.len();
            for (j, (_key, period_recs)) in moves_by_period.values().enumerate() {
                // compute the new values period by period
                let range = ret_value(
                    period_recs
                        .at(0)?
                        .call("_get_sequence_date_range", &[sequence_number_reset.clone()], &Object::new())
                        .await?,
                    "account.move._get_sequence_date_range",
                )?
                .as_slice()
                .map(<[Value]>::to_vec)
                .ok_or_else(|| OdooError::internal("_get_sequence_date_range did not return 4 values"))?;
                if range.len() != 4 {
                    return Err(OdooError::internal(
                        "_get_sequence_date_range did not return 4 values",
                    ));
                }
                let date_start = range[0]
                    .as_date()
                    .ok_or_else(|| OdooError::internal("_get_sequence_date_range: date_start is not a date"))?;
                let date_end = range[1]
                    .as_date()
                    .ok_or_else(|| OdooError::internal("_get_sequence_date_range: date_end is not a date"))?;
                for mv in period_recs.iter() {
                    let move_id = mv.id()?;
                    let date = mv.get("date").await?;
                    new_values.insert(
                        id_key(&move_id),
                        v!({
                            "id": move_id.to_value(),
                            "current_name": mv.get("name").await?,
                            "state": mv.get("state").await?,
                            "date": lang::format_date(recs, &date, None, None).await?,
                            "server-date": date.to_string(),
                            "server-year-start-date": date_start.to_string(),
                        }),
                    );
                }
                let year_length = int_of(&format_values, "year_length")?;
                let year_end_length = int_of(&format_values, "year_end_length")?;
                let mut new_name_list = Vec::with_capacity(period_recs.len());
                for i in 0..period_recs.len() as i64 {
                    // `i + (format_values['seq'] if j == (len(moves_by_period) - 1) else 1)`
                    let seq = i + if j == period_count - 1 { int_of(&format_values, "seq")? } else { 1 };
                    let year = py_or(
                        &range[2],
                        &Value::from(date_start.year()),
                    )
                    .to_i64()
                    .unwrap_or(0)
                        % pow10(year_length)?;
                    let year_end = py_or(
                        &range[3],
                        &Value::from(date_end.year()),
                    )
                    .to_i64()
                    .unwrap_or(0)
                        % pow10(year_end_length)?;
                    let mut values = format_values.clone();
                    values.insert("month".to_string(), Value::Int(date_start.month() as i64));
                    values.insert("year_end".to_string(), Value::Int(year_end));
                    values.insert("year".to_string(), Value::Int(year));
                    values.insert("seq".to_string(), Value::Int(seq));
                    new_name_list.push(py_format_str(&seq_format, &values)?);
                }
                // For all the moves of this period, assign the name by
                // increasing initial name
                let by_name = period_recs
                    .sorted_by(
                        |move_rec| {
                            Box::pin(async move {
                                Ok(Value::Tuple(vec![
                                    move_rec.get("sequence_prefix").await?,
                                    move_rec.get("sequence_number").await?,
                                ]))
                            })
                        },
                        false,
                    )
                    .await?;
                for (mv, new_name) in by_name.iter().zip(new_name_list.iter()) {
                    assign_new_name(&mut new_values, &mv.id()?, "new_by_name", new_name)?;
                }
                // For all the moves of this period, assign the name by
                // increasing date
                let by_date = period_recs
                    .sorted_by(
                        |move_rec| {
                            Box::pin(async move {
                                let name = py_or(&move_rec.get("name").await?, &Value::from(""));
                                Ok(Value::Tuple(vec![
                                    move_rec.get("date").await?,
                                    name,
                                    move_rec.id()?.to_value(),
                                ]))
                            })
                        },
                        false,
                    )
                    .await?;
                for (mv, new_name) in by_date.iter().zip(new_name_list.iter()) {
                    assign_new_name(&mut new_values, &mv.id()?, "new_by_date", new_name)?;
                }
            }
            record.set("new_values", json_dumps(&Value::Object(new_values))?).await?;
        }
        Ok(Ret::None)
    }
}

/// Insert `new_values[move_id][key] = name` (`KeyError` when the move was not
/// added above, like the Python dict access).
fn assign_new_name(new_values: &mut Object, move_id: &Id, key: &str, name: &str) -> OdooResult<()> {
    let entry = new_values
        .get_mut(&id_key(move_id))
        .and_then(Value::as_object_mut)
        .ok_or_else(|| OdooError::internal(format!("KeyError: {}", id_key(move_id))))?;
    entry.insert(key.to_string(), Value::from(name));
    Ok(())
}

/// The int ``format_values[key]`` (`KeyError`/`TypeError` of the Python dict
/// access when it is missing or not an int).
fn int_of(format_values: &Object, key: &str) -> OdooResult<i64> {
    format_values
        .get(key)
        .and_then(Value::to_i64)
        .ok_or_else(|| OdooError::internal(format!("KeyError: {key:?}")))
}

/// Python `10 ** n`.
fn pow10(n: i64) -> OdooResult<i64> {
    10i64
        .checked_pow(n.max(0) as u32)
        .ok_or_else(|| OdooError::internal("10 ** n overflows"))
}

/// `_get_move_key(move_id)` (account_resequence.py:101): the period key of a
/// move, depending on `self.sequence_number_reset`.
async fn get_move_key(recs: &Records, move_rec: &Records) -> OdooResult<Value> {
    let company = move_rec.recs("company_id").await?;
    let date = move_rec
        .get("date")
        .await?
        .as_date()
        .ok_or_else(|| OdooError::internal("_get_move_key: move has no date"))?;
    // `get_fiscal_year(move.date, day=company.fiscalyear_last_day, month=int(company.fiscalyear_last_month))`
    let day = company
        .get("fiscalyear_last_day")
        .await?
        .to_i64()
        .ok_or_else(|| OdooError::internal("_get_move_key: fiscalyear_last_day is not an int"))?;
    let month = company
        .get("fiscalyear_last_month")
        .await?
        .to_string()
        .parse::<u32>()
        .map_err(|err| OdooError::internal(format!("_get_move_key: int(fiscalyear_last_month): {err}")))?;
    let (date_start, date_end) = date_utils::get_fiscal_year(date, day.max(0) as u32, month)?;
    let reset = recs.get("sequence_number_reset").await?;
    match reset.as_str() {
        Some("year") => Ok(Value::Int(date.year() as i64)),
        Some("year_range") => Ok(Value::from(format!("{}-{}", date_start.year(), date_end.year()))),
        Some("year_range_month") => Ok(Value::from(format!(
            "{}-{}/{}",
            date_start.year(),
            date_end.year(),
            date.month()
        ))),
        Some("month") => Ok(Value::Tuple(vec![
            Value::Int(date.year() as i64),
            Value::Int(date.month() as i64),
        ])),
        _ => Ok(v!("default")),
    }
}

method! {
    /// `resequence(self)` (account_resequence.py:153): rename the moves with
    /// the computed names, following the chosen ordering.
    pub async fn resequence(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let new_values = json_loads(&recs.get("new_values").await?.to_string())?
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("resequence: new_values is not a dict"))?;
        let move_ids = recs.recs("move_ids").await?;
        let journals = move_ids.mapped_recs("journal_id").await?;
        // `self.move_ids.journal_id.restrict_mode_hash_table` reads the field
        // on a (non-empty) recordset: a list of flags, truthy whenever the
        // recordset is non-empty, like Python's list truthiness.
        let hash_flags = Value::from_vec(journals.mapped("restrict_mode_hash_table").await?);
        if !journals.is_empty() && hash_flags.is_truthy() {
            let ordering = recs.get("ordering").await?;
            if ordering.as_str() == Some("date") {
                return Err(OdooError::user(
                    "You can not reorder sequence by date when the journal is locked with a hash.",
                ));
            }
        }
        let moves_model = recs.model("account.move");
        // `browse(int(k) for k in new_values.keys())`
        let mut rename_ids = Vec::with_capacity(new_values.len());
        for key in new_values.keys() {
            let id = key
                .parse::<i64>()
                .map_err(|err| OdooError::internal(format!("resequence: int({key:?}): {err}")))?;
            rename_ids.push(id);
        }
        let moves_to_rename = moves_model.browse(rename_ids);
        moves_to_rename.set("name", Value::Bool(false)).await?;
        moves_to_rename.flush_recordset(Some(&["name"])).await?;
        // If the db is not forcibly updated, the temporary renaming could only happen in cache and still trigger the constraint
        let ordering = recs.get("ordering").await?;
        for mv in move_ids.iter() {
            let key = id_key(&mv.id()?);
            if let Some(entry) = new_values.get(&key) {
                let field = if ordering.as_str() == Some("keep") { "new_by_name" } else { "new_by_date" };
                let name = entry.get(field).cloned().unwrap_or(Value::Bool(false));
                mv.set("name", name).await?;
            }
        }
        Ok(Ret::None)
    }
}

/// The classes of this unit file, for `defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(AccountResequenceWizard)]
}
