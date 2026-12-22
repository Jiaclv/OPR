//! The computed / inverse / search helpers of the fields of `account_tax.py`:
//! `_compute_country_id`, `_compute_tax_group_id`, `_inverse_tax_group_id`,
//! `_compute_price_include`, `_search_price_include`, `_compute_is_domestic`,
//! `_compute_display_alternative_taxes_field`, `_compute_is_used`,
//! `_compute_repartition_lines_str`, `_message_log_repartition_lines`,
//! `_track_execute` (lines 283-455), `_compute_invoice_repartition_line_ids`,
//! `_compute_refund_repartition_line_ids`, `_compute_has_negative_factor`
//! (lines 457-479) and `_compute_display_name`, `_compute_tax_label`,
//! `_compute_non_deductible_amount`, `onchange_amount_type`,
//! `onchange_price_include` (lines 654-706).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

method! {
    /// `_compute_country_id()` — `@api.depends('company_id')`
    /// (account_tax.py:283).
    pub async fn _compute_country_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for tax in recs.iter() {
            // tax.country_id = tax.tax_group_id.country_id or
            //     tax.company_id.account_fiscal_country_id or
            //     tax.company_id.country_id or tax.country_id
            let tax_group_country = tax.recs("tax_group_id").await?.recs("country_id").await?;
            let country = if !tax_group_country.is_empty() {
                tax_group_country
            } else {
                let company = tax.recs("company_id").await?;
                let fiscal_country = company.recs("account_fiscal_country_id").await?;
                if !fiscal_country.is_empty() {
                    fiscal_country
                } else {
                    let company_country = company.recs("country_id").await?;
                    if !company_country.is_empty() {
                        company_country
                    } else {
                        tax.recs("country_id").await?
                    }
                }
            };
            tax.set("country_id", super::single_id_value(&country)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_tax_group_id()` — `@api.depends('company_id', 'country_id')`
    /// (account_tax.py:288): give each tax the tax group of its country and
    /// company.
    pub async fn _compute_tax_group_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // by_country_company = defaultdict(self.browse), keyed by
        // (country, company); the port keeps the insertion order
        let mut by_country_company: Vec<((Records, Records), Records)> = Vec::new();
        for tax in recs.iter() {
            let company = tax.recs("company_id").await?;
            let own_country = tax.recs("country_id").await?;
            let country = if !own_country.is_empty() {
                own_country
            } else {
                let fiscal_country = company.recs("account_fiscal_country_id").await?;
                if !fiscal_country.is_empty() {
                    fiscal_country
                } else {
                    company.recs("country_id").await?
                }
            };
            let tax_group = tax.recs("tax_group_id").await?;
            if tax_group.is_empty()
                || tax_group.recs("country_id").await? != country
                || tax_group.recs("company_id").await? != company
            {
                let entry = by_country_company
                    .iter_mut()
                    .find(|((key_country, key_company), _)| key_country == &country && key_company == &company)
                    .map(|(_, taxes)| taxes);
                match entry {
                    Some(taxes) => {
                        *taxes = taxes.union_one(&tax)?;
                    }
                    None => by_country_company.push(((country, company), tax)),
                }
            }
        }
        let tax_group_model = recs.model("account.tax.group");
        for ((country, company), taxes) in by_country_company {
            // `*self.env['account.tax.group']._check_company_domain(company)`
            let company_domain = super::call_value(
                tax_group_model
                    .call(
                        "_check_company_domain",
                        &[super::rec_ids_value(&company)?],
                        &Object::new(),
                    )
                    .await?,
            );
            let mut domain_items = company_domain.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
            domain_items.push(v!(["country_id", "=", super::single_id_value(&country)]));
            let group = tax_group_model
                .search(&Value::from_vec(domain_items.clone()), 0, Some(1), None)
                .await?;
            let group = if !group.is_empty() {
                group
            } else {
                let last = domain_items.len() - 1;
                domain_items[last] = v!(["country_id", "=", Value::Bool(false)]);
                tax_group_model.search(&Value::from_vec(domain_items), 0, Some(1), None).await?
            };
            taxes.set("tax_group_id", super::single_id_value(&group)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_tax_group_id()` (account_tax.py:308).
    pub async fn _inverse_tax_group_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for tax in recs.iter() {
            let group_country = tax.recs("tax_group_id").await?.recs("country_id").await?;
            if !group_country.is_empty() {
                tax.set("country_id", super::single_id_value(&group_country)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_price_include()` — `@api.depends('price_include_override')`
    /// (account_tax.py:313).
    pub async fn _compute_price_include(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for tax in recs.iter() {
            let price_include_override = tax.get("price_include_override").await?;
            let company_price_include = tax.get("company_price_include").await?;
            let price_include = price_include_override == v!("tax_included")
                || (company_price_include == v!("tax_included") && !price_include_override.is_truthy());
            tax.set("price_include", Value::from(price_include)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_price_include(operator, value)` (account_tax.py:322).
    pub async fn _search_price_include(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        if operator != "in" && operator != "not in" {
            // Python returns NotImplemented, which the field machinery
            // reports as an unsupported search on the field
            return Err(OdooError::internal(format!(
                "NotImplemented: _search_price_include does not support the operator {operator:?}"
            )));
        }
        // assert list(value) == [True]
        let is_true = matches!(value.as_slice(), Some([single]) if single.py_eq(&Value::Bool(true)));
        if !is_true {
            return Err(OdooError::internal("assert list(value) == [True] failed"));
        }
        let tax_value = if operator == "in" { "tax_included" } else { "tax_excluded" };
        Ok(Ret::Value(v!([
            "|",
            v!(["price_include_override", "=", tax_value]),
            "&",
            v!(["price_include_override", "=", Value::Bool(false)]),
            v!(["company_price_include", "=", tax_value]),
        ])))
    }
}

method! {
    /// `_compute_is_domestic()` — `@api.depends('company_id',
    /// 'company_id.domestic_fiscal_position_id', 'fiscal_position_ids')`
    /// (account_tax.py:333).
    pub async fn _compute_is_domestic(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for tax in recs.iter() {
            let fiscal_position_ids = tax.recs("fiscal_position_ids").await?;
            let is_domestic = fiscal_position_ids.is_empty()
                || tax
                    .recs("company_id")
                    .await?
                    .recs("domestic_fiscal_position_id")
                    .await?
                    .contains(&fiscal_position_ids.origin())?;
            tax.set("is_domestic", Value::from(is_domestic)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_display_alternative_taxes_field()` —
    /// `@api.depends('fiscal_position_ids')` (account_tax.py:338).
    pub async fn _compute_display_alternative_taxes_field(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for tax in recs.iter() {
            let fiscal_position_ids = tax.recs("fiscal_position_ids").await?;
            let display = !tax.recs("original_tax_ids").await?.is_empty()
                || (!fiscal_position_ids.is_empty()
                    // `_origin` used to get the actual records
                    && fiscal_position_ids.origin()
                        != tax.recs("company_id").await?.recs("domestic_fiscal_position_id").await?);
            tax.set("display_alternative_taxes_field", Value::from(display)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_is_used()` — `@api.depends('account_move_line_ids',
    /// 'account_reconcile_model_line_ids')` (account_tax.py:349).
    pub async fn _compute_is_used(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let taxes_sudo = recs.model("account.tax").sudo(true);
        let mut used_taxes = taxes_sudo
            .search(
                &v!([
                    v!(["id", "in", super::ids_value_list(&recs.origin())]),
                    v!(["account_move_line_ids", "!=", Value::Bool(false)]),
                ]),
                0,
                None,
                None,
            )
            .await?;
        let taxes_to_check = recs.origin().difference(&used_taxes)?;
        if !taxes_to_check.is_empty() {
            let reconciled = taxes_sudo
                .search(
                    &v!([
                        v!(["id", "in", super::ids_value_list(&taxes_to_check)]),
                        v!(["account_reconcile_model_line_ids", "!=", Value::Bool(false)]),
                    ]),
                    0,
                    None,
                    None,
                )
                .await?;
            used_taxes = used_taxes.union_one(&reconciled)?;
        }
        for tax in recs.iter() {
            let is_used = used_taxes.contains(&tax.origin())?;
            tax.set("is_used", Value::from(is_used)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_repartition_lines_str()` — `@api.depends('is_used',
    /// 'repartition_line_ids.account_id', 'repartition_line_ids.sequence',
    /// 'repartition_line_ids.factor_percent',
    /// 'repartition_line_ids.use_in_tax_closing',
    /// 'repartition_line_ids.tag_ids')` (account_tax.py:364): the
    /// `str()` of a `{(document_type, sequence): {...}}` dict describing the
    /// repartition lines, used by the tracking.
    pub async fn _compute_repartition_lines_str(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for tax in recs.iter() {
            let existing = tax.get("repartition_lines_str").await?;
            let mut repartition_lines_str = if existing.is_truthy() { existing.to_string() } else { String::new() };
            if tax.get("is_used").await?.is_truthy() {
                let mut repartition_line_info: Vec<((String, i64), Object)> = Vec::new();
                let mut invoice_sequence = 0;
                let mut refund_sequence = 0;
                let lines = tax.recs("repartition_line_ids").await?;
                // `.sorted(key=lambda r: (r.document_type, r.sequence))`
                let lines = lines
                    .sorted_by(
                        |line| async move {
                            Ok(Value::Tuple(vec![
                                line.get("document_type").await?,
                                line.get("sequence").await?,
                            ]))
                        },
                        false,
                    )
                    .await?;
                for repartition_line in lines.iter() {
                    // Clean sequence numbers to avoid unnecessary logging when
                    // complex operations are executed such as:
                    //   1. Create a invoice repartition line with a factor of 50%
                    //   2. Delete the invoice line above
                    //   3. Update the last refund repartition line factor to 50%
                    let document_type = repartition_line.get("document_type").await?.to_string();
                    let sequence = if document_type == "invoice" {
                        invoice_sequence += 1;
                        invoice_sequence
                    } else {
                        refund_sequence += 1;
                        refund_sequence
                    };
                    let account_display = repartition_line.recs("account_id").await?.get("display_name").await?;
                    let tag_names = repartition_line.recs("tag_ids").await?.mapped("name").await?;
                    let mut entry = Object::new();
                    entry.insert("Factor Percent".to_string(), repartition_line.get("factor_percent").await?);
                    entry.insert(
                        "Account".to_string(),
                        Value::from(if account_display.is_truthy() {
                            account_display.to_string()
                        } else {
                            "None".to_string()
                        }),
                    );
                    // `rep_line.tag_ids.mapped('name') or _('None')`: a
                    // non-empty list is truthy in Python
                    entry.insert(
                        "Tax Grids".to_string(),
                        if tag_names.is_empty() {
                            Value::from("None")
                        } else {
                            Value::from_vec(tag_names)
                        },
                    );
                    entry.insert(
                        "Use in tax closing".to_string(),
                        Value::from(if repartition_line.get("use_in_tax_closing").await?.is_truthy() {
                            "True"
                        } else {
                            "False"
                        }),
                    );
                    repartition_line_info.push(((document_type, sequence), entry));
                }
                repartition_lines_str = py_dict_repr(&repartition_line_info);
            }
            tax.set("repartition_lines_str", Value::from(repartition_lines_str)).await?;
        }
        Ok(Ret::None)
    }
}

/// `str(repartition_line_info)` (account_tax.py:385): the Python `repr()` of a
/// dict keyed by `(document_type, sequence)` tuples, rendered in insertion
/// order.
pub(crate) fn py_dict_repr(info: &[((String, i64), Object)]) -> String {
    let mut parts = Vec::new();
    for ((document_type, sequence), entry) in info {
        let key = Value::Tuple(vec![Value::from(document_type.as_str()), Value::Int(*sequence)]).py_repr();
        parts.push(format!("{key}: {}", Value::Object(entry.clone()).py_repr()));
    }
    format!("{{{}}}", parts.join(", "))
}

/// `ast.literal_eval(old_values_str or '{}')` (account_tax.py:393): the port
/// parses the exact shape [`py_dict_repr`] renders — a dict literal keyed by
/// `(document_type, sequence)` tuples whose values are dicts of scalars.
pub(crate) fn parse_repartition_lines_str(text: &str) -> OdooResult<Vec<((String, i64), Object)>> {
    let mut parser = ReprParser::new(text);
    let mut result = Vec::new();
    parser.skip_spaces();
    parser.expect_char('{')?;
    loop {
        parser.skip_spaces();
        if parser.peek() == Some('}') {
            break;
        }
        // ('invoice', 1)
        parser.expect_char('(')?;
        let document_type = parser.parse_string()?;
        parser.skip_spaces();
        parser.expect_char(',')?;
        parser.skip_spaces();
        let sequence = parser.parse_int()?;
        parser.skip_spaces();
        parser.expect_char(')')?;
        parser.skip_spaces();
        parser.expect_char(':')?;
        parser.skip_spaces();
        // {'Factor Percent': 10.0, ...}
        parser.expect_char('{')?;
        let mut entry = Object::new();
        loop {
            parser.skip_spaces();
            if parser.peek() == Some('}') {
                break;
            }
            let key = parser.parse_string()?;
            parser.skip_spaces();
            parser.expect_char(':')?;
            parser.skip_spaces();
            let value = parser.parse_scalar()?;
            entry.insert(key, value);
            parser.skip_spaces();
            if parser.peek() == Some(',') {
                parser.bump();
            } else {
                break;
            }
        }
        parser.expect_char('}')?;
        result.push(((document_type, sequence), entry));
        parser.skip_spaces();
        if parser.peek() == Some(',') {
            parser.bump();
        } else {
            break;
        }
    }
    parser.skip_spaces();
    parser.expect_char('}')?;
    Ok(result)
}

/// The little scanner [`parse_repartition_lines_str`] runs on the rendered
/// `str(dict)`.
struct ReprParser<'a> {
    chars: Vec<char>,
    pos: usize,
    source: &'a str,
}

impl<'a> ReprParser<'a> {
    fn new(source: &'a str) -> Self {
        ReprParser { chars: source.chars().collect(), pos: 0, source }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn bump(&mut self) {
        self.pos += 1;
    }

    fn skip_spaces(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t' | '\n' | '\r')) {
            self.bump();
        }
    }

    fn expect_char(&mut self, expected: char) -> OdooResult<()> {
        match self.peek() {
            Some(c) if c == expected => {
                self.bump();
                Ok(())
            }
            _ => Err(OdooError::internal(format!(
                "ast.literal_eval: expected {expected:?} at offset {} in {self_source:?}",
                self.pos,
                self_source = self.source
            ))),
        }
    }

    /// A single-quoted Python string literal, with its escapes.
    fn parse_string(&mut self) -> OdooResult<String> {
        self.expect_char('\'')?;
        let mut out = String::new();
        loop {
            match self.peek() {
                Some('\'') => {
                    self.bump();
                    return Ok(out);
                }
                Some('\\') => {
                    self.bump();
                    match self.peek() {
                        Some('n') => out.push('\n'),
                        Some('t') => out.push('\t'),
                        Some('r') => out.push('\r'),
                        Some(c) => out.push(c),
                        None => return Err(OdooError::internal("ast.literal_eval: unterminated escape")),
                    }
                    self.bump();
                }
                Some(_) => {
                    out.push(self.peek().expect("peek returned a char"));
                    self.bump();
                }
                None => return Err(OdooError::internal("ast.literal_eval: unterminated string")),
            }
        }
    }

    fn parse_int(&mut self) -> OdooResult<i64> {
        let start = self.pos;
        while matches!(self.peek(), Some(c) if c.is_ascii_digit() || c == '-') {
            self.bump();
        }
        self.source[start..self.pos]
            .parse::<i64>()
            .map_err(|_| OdooError::internal("ast.literal_eval: invalid integer"))
    }

    /// A scalar dict value: a string, a number, `[...]` of strings, or the
    /// `True` / `False` / `None` constants.
    fn parse_scalar(&mut self) -> OdooResult<Value> {
        match self.peek() {
            Some('\'') => Ok(Value::from(self.parse_string()?)),
            Some('[') => {
                self.bump();
                let mut items = Vec::new();
                loop {
                    self.skip_spaces();
                    if self.peek() == Some(']') {
                        break;
                    }
                    items.push(Value::from(self.parse_string()?));
                    self.skip_spaces();
                    if self.peek() == Some(',') {
                        self.bump();
                    } else {
                        break;
                    }
                }
                self.expect_char(']')?;
                Ok(Value::from_vec(items))
            }
            _ => {
                let start = self.pos;
                while matches!(self.peek(), Some(c) if c != ',' && c != '}') {
                    self.bump();
                }
                let word = self.source[start..self.pos].trim();
                match word {
                    "True" => Ok(Value::Bool(true)),
                    "False" => Ok(Value::Bool(false)),
                    "None" => Ok(Value::Null),
                    word => {
                        if let Ok(int) = word.parse::<i64>() {
                            return Ok(Value::Int(int));
                        }
                        word.parse::<f64>()
                            .map(Value::Float)
                            .map_err(|_| OdooError::internal(format!("ast.literal_eval: unsupported value {word:?}")))
                    }
                }
            }
        }
    }
}

method! {
    /// `_message_log_repartition_lines(old_values_str, new_values_str)`
    /// (account_tax.py:388): log in the chatter the repartition lines that
    /// were added, removed or modified, from the two tracking strings.
    pub async fn _message_log_repartition_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let old_values_str: Value = p.get("old_values_str", Value::Null)?;
        let new_values_str: Value = p.get("new_values_str", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        if !recs.get("is_used").await?.is_truthy() {
            return Ok(Ret::None);
        }

        let old_text = if old_values_str.is_truthy() { old_values_str.to_string() } else { "{}".to_string() };
        let new_text = new_values_str.to_string();
        let old_line_values_dict = parse_repartition_lines_str(&old_text)?;
        let new_line_values_dict = parse_repartition_lines_str(&new_text)?;

        // Categorize the lines that were added/removed/modified
        let mut modified_lines = Vec::new();
        let mut added_and_deleted_lines = Vec::new();
        for (key, old_value) in &old_line_values_dict {
            match new_line_values_dict.iter().find(|(new_key, _)| new_key == key) {
                Some((_, new_value)) => modified_lines.push((key.clone(), old_value.clone(), new_value.clone())),
                None => added_and_deleted_lines.push((key.clone(), "Removed", old_value.clone())),
            }
        }
        for (key, new_value) in &new_line_values_dict {
            if !old_line_values_dict.iter().any(|(old_key, _)| old_key == key) {
                added_and_deleted_lines.push((key.clone(), "New", new_value.clone()));
            }
        }

        let record_id = recs.id()?.to_value().to_string();
        for ((document_type, sequence), old_value, new_value) in &modified_lines {
            let mut diff_keys = Vec::new();
            for (key, old_field_value) in old_value {
                if !new_value.get(key).map(|new_field_value| new_field_value.py_eq(old_field_value)).unwrap_or(false) {
                    diff_keys.push(key.clone());
                }
            }
            if !diff_keys.is_empty() {
                let mut first = Object::new();
                let mut end_values = Object::new();
                let mut fields_info = Object::new();
                for fname in &diff_keys {
                    // everything logged as pure char
                    first.insert(fname.clone(), Value::from(old_value.get(fname).map(Value::to_string).unwrap_or_default()));
                    end_values.insert(fname.clone(), Value::from(new_value.get(fname).map(Value::to_string).unwrap_or_default()));
                    fields_info.insert(fname.clone(), Value::Object(vals! {"type": "char", "string": fname}));
                }
                let body = format!(
                    "<b>{}</b> repartition line {sequence}",
                    capitalize(document_type),
                );
                let first = Value::from_pairs([(record_id.as_str(), Value::Object(first))]);
                let end_values = Value::from_pairs([(record_id.as_str(), Value::Object(end_values))]);
                let fields_info = Value::from_pairs([(record_id.as_str(), Value::Object(fields_info))]);
                recs.call("_track_add", &[first], &vals! {"end_values": end_values, "fields_info": fields_info, "body": body})
                    .await?;
                recs.call("_track_finalize", &[], &Object::new()).await?;
            }
        }

        for ((document_type, sequence), operation, value) in &added_and_deleted_lines {
            let changed: Vec<String> = value
                .iter()
                .filter(|(_, field_value)| field_value.is_truthy())
                .map(|(key, _)| key.clone())
                .collect();
            if !changed.is_empty() {
                let mut first = Object::new();
                let mut end_values = Object::new();
                let mut fields_info = Object::new();
                for fname in &changed {
                    first.insert(fname.clone(), Value::Bool(false));
                    // everything logged as pure char
                    end_values.insert(fname.clone(), Value::from(value.get(fname).map(Value::to_string).unwrap_or_default()));
                    fields_info.insert(fname.clone(), Value::Object(vals! {"type": "char", "string": fname}));
                }
                let body = format!(
                    "<b>{} {}</b> repartition line {sequence}",
                    operation,
                    capitalize(document_type),
                );
                let first = Value::from_pairs([(record_id.as_str(), Value::Object(first))]);
                let end_values = Value::from_pairs([(record_id.as_str(), Value::Object(end_values))]);
                let fields_info = Value::from_pairs([(record_id.as_str(), Value::Object(fields_info))]);
                recs.call("_track_add", &[first], &vals! {"end_values": end_values, "fields_info": fields_info, "body": body})
                    .await?;
                recs.call("_track_finalize", &[], &Object::new()).await?;
            }
        }
        Ok(Ret::None)
    }
}

/// `document_type.capitalize()` (account_tax.py:416): first letter upper,
/// the rest lower.
fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + &chars.as_str().to_lowercase(),
        None => String::new(),
    }
}

method! {
    /// `_track_execute(track_init_values, trackings, track_records=None)`
    /// (account_tax.py:440): the mail.thread tracking hook, extended to log
    /// the repartition lines changes through
    /// [`_message_log_repartition_lines`].
    pub async fn _track_execute(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let track_init_values: Value = p
            .opt("track_init_values")?
            .ok_or_else(|| OdooError::internal("TypeError: _track_execute() missing required argument 'track_init_values'"))?;
        let trackings: Value = p
            .opt("trackings")?
            .ok_or_else(|| OdooError::internal("TypeError: _track_execute() missing required argument 'trackings'"))?;
        p.done()?;
        let trackings = match trackings {
            Value::Object(trackings) => trackings,
            _ => Object::new(),
        };
        let mut to_update: Vec<Records> = Vec::new();
        let mut old_values: Vec<Value> = Vec::new();
        let mut new_values: Vec<Value> = Vec::new();
        let mut super_trackings = Object::new();
        for record in recs.iter() {
            let record_id = record.id()?.to_value().to_string();
            let (changes, tracking_values) = match trackings.get(&record_id) {
                Some(Value::Array(pair) | Value::Tuple(pair)) if pair.len() == 2 => {
                    (pair[0].clone(), pair[1].clone())
                }
                _ => (Value::Null, Value::Null),
            };
            if changes.is_truthy() && contains_value(&changes, "repartition_lines_str") {
                to_update.push(record.clone());
                // next((value for value in tracking_values if value.get('field_name') == 'repartition_lines_str'), {})
                let track = tracking_values
                    .as_slice()
                    .and_then(|items| {
                        items
                            .iter()
                            .find(|value| value.get("field_name").map(|f| f == &v!("repartition_lines_str")).unwrap_or(false))
                    })
                    .cloned()
                    .unwrap_or(Value::Object(Object::new()));
                old_values.push(track.get("old_value_char").cloned().unwrap_or(Value::Null));
                new_values.push(track.get("new_value_char").cloned().unwrap_or(Value::Null));
            }
            // [fname for fname in changes if fname != 'repartition_lines_str']
            let super_changes = Value::from_vec(
                changes
                    .as_slice()
                    .map(|items| {
                        items
                            .iter()
                            .filter(|fname| fname.as_str() != Some("repartition_lines_str"))
                            .cloned()
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default(),
            );
            super_trackings.insert(record_id, Value::from_vec(vec![super_changes, tracking_values]));
        }
        let res = cx
            .call_super(
                recs,
                &[track_init_values, Value::Object(super_trackings)],
                &vals! {"track_records": p.opt::<Value>("track_records")?.unwrap_or(Value::Null)},
            )
            .await?;
        for ((record, old_value), new_value) in to_update.iter().zip(old_values).zip(new_values) {
            record.call("_message_log_repartition_lines", &[old_value, new_value], &Object::new()).await?;
        }
        Ok(res)
    }
}

/// `'repartition_lines_str' in changes`: membership of a scalar in a list.
fn contains_value(list: &Value, item: &str) -> bool {
    list.as_slice()
        .map(|items| items.iter().any(|value| value.as_str() == Some(item)))
        .unwrap_or(false)
}

method! {
    /// `_compute_invoice_repartition_line_ids()` — `@api.depends('company_id')`
    /// (account_tax.py:457).
    pub async fn _compute_invoice_repartition_line_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for tax in recs.iter() {
            if tax.recs("invoice_repartition_line_ids").await?.is_empty() {
                tax.set(
                    "invoice_repartition_line_ids",
                    Value::from_vec(vec![
                        command_create(vals! {"document_type": "invoice", "repartition_type": "base", "tag_ids": v!([])}),
                        command_create(vals! {"document_type": "invoice", "repartition_type": "tax", "tag_ids": v!([])}),
                    ]),
                )
                .await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_refund_repartition_line_ids()` — `@api.depends('company_id')`
    /// (account_tax.py:466).
    pub async fn _compute_refund_repartition_line_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for tax in recs.iter() {
            if tax.recs("refund_repartition_line_ids").await?.is_empty() {
                tax.set(
                    "refund_repartition_line_ids",
                    Value::from_vec(vec![
                        command_create(vals! {"document_type": "refund", "repartition_type": "base", "tag_ids": v!([])}),
                        command_create(vals! {"document_type": "refund", "repartition_type": "tax", "tag_ids": v!([])}),
                    ]),
                )
                .await?;
            }
        }
        Ok(Ret::None)
    }
}

/// `Command.create(values)` as the value a one2many write carries:
/// the `(0, 0, values)` triple.
fn command_create(values: Object) -> Value {
    Value::from_vec(vec![Value::Int(Command::Create.code()), Value::Int(0), Value::Object(values)])
}

method! {
    /// `_compute_has_negative_factor()` — `@api.depends(
    /// 'invoice_repartition_line_ids.factor',
    /// 'invoice_repartition_line_ids.repartition_type')`
    /// (account_tax.py:475).
    pub async fn _compute_has_negative_factor(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for tax in recs.iter() {
            let tax_reps = tax
                .recs("invoice_repartition_line_ids")
                .await?
                .filtered(|line| {
                    Box::pin(async move { Ok(line.get("repartition_type").await? == v!("tax")) })
                })
                .await?;
            let negatives = tax_reps
                .filtered(|tax_rep| {
                    Box::pin(async move { Ok(tax_rep.get("factor").await?.to_f64().unwrap_or(0.0) < 0.0) })
                })
                .await?;
            tax.set("has_negative_factor", Value::from(!negatives.is_empty())).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_display_name()` — `@api.depends('type_tax_use', 'tax_scope')
    /// @api.depends_context('append_fields', 'formatted_display_name')`
    /// (account_tax.py:654).
    pub async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        use odoo_orm::fields_selection::selection_description_selection;
        let p = Params::new(args, kwargs);
        p.done()?;
        let type_tax_use_field = recs.class().get_field("type_tax_use")?;
        let type_tax_uses: Object = selection_description_selection(type_tax_use_field, recs)
            .await?
            .into_iter()
            .map(|(value, label)| (value, Value::from(label)))
            .collect();
        let tax_scope_field = recs.class().get_field("tax_scope")?;
        let scopes: Object = selection_description_selection(tax_scope_field, recs)
            .await?
            .into_iter()
            .map(|(value, label)| (value, Value::from(label)))
            .collect();

        let needs_markdown = recs.env().context().get("formatted_display_name").map(Value::is_truthy).unwrap_or(false);
        let wrap = |label: &str| {
            if needs_markdown {
                format!("\t--{label}--")
            } else {
                format!(" ({label})")
            }
        };
        let fields_to_include: Vec<String> = recs
            .env()
            .context()
            .get("append_fields")
            .and_then(Value::as_slice)
            .map(|items| items.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
            .unwrap_or_default();

        for record in recs.iter() {
            let name_value = record.get("name").await?;
            if name_value.is_truthy() {
                let mut name = name_value.to_string();
                if fields_to_include.iter().any(|field| field == "type_tax_use") {
                    let type_tax_use = record.get("type_tax_use").await?.to_string();
                    if let Some(use_label) = type_tax_uses.get(&type_tax_use) {
                        if use_label.is_truthy() {
                            name += &wrap(&use_label.to_string());
                        }
                    }
                }
                if fields_to_include.iter().any(|field| field == "company_id") && recs.env().companies().await?.len() > 1 {
                    let company_display = record.recs("company_id").await?.get("display_name").await?.to_string();
                    name += &wrap(&company_display);
                }
                if needs_markdown {
                    let tax_scope = record.get("tax_scope").await?.to_string();
                    if let Some(scope) = scopes.get(&tax_scope) {
                        if scope.is_truthy() {
                            name += &wrap(&scope.to_string());
                        }
                    }
                }
                let company = record.recs("company_id").await?;
                let branches = super::call_recs(
                    company.call("_accessible_branches", &[], &Object::new()).await?,
                    &company,
                );
                let fiscal_country = branches.slice(0, Some(1)).recs("account_fiscal_country_id").await?;
                if record.recs("country_id").await? != fiscal_country {
                    name += &wrap(&record.get("country_code").await?.to_string());
                }
                record.set("display_name", Value::from(name)).await?;
            } else {
                record.set("display_name", name_value).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_tax_label()` — `@api.depends('name', 'invoice_label')`
    /// (account_tax.py:677).
    pub async fn _compute_tax_label(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for tax in recs.iter() {
            let invoice_label = tax.get("invoice_label").await?;
            let label = if invoice_label.is_truthy() { invoice_label } else { tax.get("name").await? };
            tax.set("tax_label", label).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_non_deductible_amount()` — `@api.depends(
    /// 'invoice_repartition_line_ids.repartition_type',
    /// 'invoice_repartition_line_ids.use_in_tax_closing',
    /// 'invoice_repartition_line_ids.factor_percent')` (account_tax.py:682).
    pub async fn _compute_non_deductible_amount(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for tax in recs.iter() {
            let mut total = 0.0;
            for rep_line in tax.recs("invoice_repartition_line_ids").await?.iter() {
                if rep_line.get("repartition_type").await? == v!("tax")
                    && !rep_line.get("use_in_tax_closing").await?.is_truthy()
                {
                    total += rep_line.get("factor_percent").await?.to_f64().unwrap_or(0.0) / 100.0;
                }
            }
            tax.set("non_deductible_amount", Value::from(total)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `onchange_amount_type()` — `@api.onchange('amount_type')`
    /// (account_tax.py:695).
    pub async fn onchange_amount_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let amount_type = recs.get("amount_type").await?;
        if amount_type != v!("group") {
            // self.children_tax_ids = [(5,)]
            recs.set("children_tax_ids", Value::from_vec(vec![Value::from(Command::Clear)])).await?;
        }
        if amount_type == v!("group") {
            // self.invoice_label = None
            recs.set("invoice_label", Value::Bool(false)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `onchange_price_include()` — `@api.onchange('price_include')`
    /// (account_tax.py:702).
    pub async fn onchange_price_include(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if recs.get("price_include").await?.is_truthy() {
            recs.set("include_base_amount", Value::Bool(true)).await?;
        }
        Ok(Ret::None)
    }
}
