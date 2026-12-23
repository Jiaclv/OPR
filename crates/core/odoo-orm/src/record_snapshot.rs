//! The record variables of the `safe_eval` eval contexts — the Rust stand-in
//! for `safe_eval(expr, {'object': record, 'o': record, ...})` (the report
//! names of `ir.actions.report`, the eval context of `ir.actions.server`, the
//! report file names of `account.move`).
//!
//! A `Value` carries no recordset (contract §13), so the attributes an
//! expression reads on its record variables are resolved *beforehand* into
//! nested objects: the snapshot the expression is evaluated against. Python
//! raises "Expected singleton" on the attribute of a multi-record variable;
//! the snapshot reads the first record. Names bound by a comprehension over
//! a one2many/many2many attribute (`[l.name for l in object.line_ids]`) are
//! followed as well.

use odoo::prelude::*;
use odoo_tools::safe_eval::ast::{Comprehension, CodeObj, EvalMode, Expr, JStrPart, Stmt, Target};
use odoo_tools::safe_eval::parser;

use crate::fields::{FieldDef, FieldType};
use crate::identifiers::Id;
use crate::records::Records;

/// The attribute paths an expression reads on its record variables —
/// `object.name`, `o.partner_id.name`, `line.tax_ids.name` for a `line` bound
/// by a comprehension over `object.line_ids` — as `(variable, path)`, in
/// order of appearance and without duplicates.
pub fn expression_record_paths(code: &CodeObj, variables: &[&str]) -> Vec<(String, Vec<String>)> {
    let mut collector = PathCollector { variables, bindings: Vec::new(), paths: Vec::new() };
    if let Some(expr) = &code.expression {
        collector.visit_expr(expr);
    }
    for stmt in &code.body {
        collector.visit_stmt(stmt);
    }
    collector.paths
}

/// The snapshot of the record variables of an expression for `safe_eval`:
/// `{"object": {"name": ..., "partner_id": {"name": ...}}, ...}` — every
/// attribute path of [`expression_record_paths`] resolved on the first
/// record of its variable. An attribute that is not a field is left out (the
/// evaluation reports it, like Python's `AttributeError`).
pub async fn record_snapshots(source: &str, variables: &[(&str, Records)]) -> OdooResult<Object> {
    let code = parser::parse(source, "<record snapshot>", EvalMode::Eval)?;
    let names: Vec<&str> = variables.iter().map(|(name, _)| *name).collect();
    let paths = expression_record_paths(&code, &names);
    let mut context = Object::new();
    for (name, recs) in variables {
        let paths: Vec<Vec<String>> = paths.iter().filter(|(root, _)| root == name).map(|(_, path)| path.clone()).collect();
        context.insert((*name).to_string(), Value::Object(snapshot(recs, &paths).await?));
    }
    Ok(context)
}

/// `safe_eval(source, {variable: record, **extra})`: the expression evaluated
/// against the snapshot of its record variables and the extra context.
pub async fn eval_with_records(source: &str, variables: &[(&str, Records)], extra: Object) -> OdooResult<Value> {
    let mut context = record_snapshots(source, variables).await?;
    for (key, value) in extra {
        context.insert(key, value);
    }
    odoo_tools::safe_eval::safe_eval(source, Some(&mut context), "eval", None)
}

/// The attributes of one record, nested by the paths read on it.
async fn snapshot(recs: &Records, paths: &[Vec<String>]) -> OdooResult<Object> {
    let mut object = Object::new();
    if recs.is_empty() {
        // Python: the attributes of an empty recordset are the empty values
        return Ok(object);
    }
    let record = recs.browse(vec![recs.ids()[0].clone()]);
    // group the paths by their first attribute
    let mut groups: Vec<(String, Vec<Vec<String>>)> = Vec::new();
    for path in paths {
        let Some((first, rest)) = path.split_first() else { continue };
        match groups.iter_mut().find(|(name, _)| name == first) {
            Some((_, sub_paths)) => sub_paths.push(rest.to_vec()),
            None => groups.push((first.clone(), vec![rest.to_vec()])),
        }
    }
    for (name, sub_paths) in groups {
        let Some(field) = record.class().field(&name).cloned() else { continue };
        let value = record.get(&name).await?;
        object.insert(name, snapshot_value(recs, &field, value, &sub_paths).await?);
    }
    Ok(object)
}

/// A field value as the expression reads it: itself when the path stops
/// there, the nested snapshot of the record(s) it points to otherwise.
async fn snapshot_value(recs: &Records, field: &FieldDef, value: Value, sub_paths: &[Vec<String>]) -> OdooResult<Value> {
    if sub_paths.is_empty() {
        return Ok(value);
    }
    // only the relational values can carry deeper attributes
    let Some(comodel) = field.comodel() else {
        return Ok(value);
    };
    match field.ty {
        FieldType::Many2one => {
            if !value.is_truthy() {
                return Ok(value);
            }
            let id = Id::from_value(&value)?;
            let comodel = recs.model(comodel).browse(vec![id]);
            Ok(Value::Object(Box::pin(snapshot(&comodel, sub_paths)).await?))
        }
        FieldType::One2many | FieldType::Many2many => {
            let mut items = Vec::new();
            for item in value.as_slice().unwrap_or(&[]) {
                let id = Id::from_value(item)?;
                let comodel = recs.model(comodel).browse(vec![id]);
                items.push(Value::Object(Box::pin(snapshot(&comodel, sub_paths)).await?));
            }
            Ok(Value::Array(items))
        }
        _ => Ok(value),
    }
}

/// Collects the attribute chains rooted at the record variables.
struct PathCollector<'a> {
    variables: &'a [&'a str],
    /// the comprehension bindings in scope: `(name, root variable, path)`,
    /// innermost last
    bindings: Vec<(String, String, Vec<String>)>,
    paths: Vec<(String, Vec<String>)>,
}

impl<'a> PathCollector<'a> {
    /// The record path of an expression: an attribute chain rooted at a
    /// record variable, or at a name a comprehension bound under one.
    fn chain(&self, expr: &Expr) -> Option<(String, Vec<String>)> {
        let mut attrs = Vec::new();
        let mut current = expr;
        while let Expr::Attribute { value, attr } = current {
            attrs.push(attr.clone());
            current = value;
        }
        attrs.reverse();
        let Expr::Name(name) = current else { return None };
        if self.variables.contains(&name.as_str()) {
            return Some((name.clone(), attrs));
        }
        let (_, root, path) = self.bindings.iter().rev().find(|(binding, _, _)| binding == name)?;
        let mut full = path.clone();
        full.extend(attrs);
        Some((root.clone(), full))
    }

    fn visit_expr(&mut self, expr: &Expr) {
        match expr {
            // the outermost attribute of a chain rooted at a record variable
            // stands for the whole chain (its inner part is a prefix of it)
            Expr::Attribute { value, .. } => match self.chain(expr) {
                Some(path) => {
                    if !self.paths.contains(&path) {
                        self.paths.push(path);
                    }
                }
                None => self.visit_expr(value),
            },
            Expr::ListComp { elt, generators } => self.visit_comprehension(elt, None, generators),
            Expr::SetComp { elt, generators } => self.visit_comprehension(elt, None, generators),
            Expr::GeneratorExp { elt, generators } => self.visit_comprehension(elt, None, generators),
            Expr::DictComp { key, value, generators } => self.visit_comprehension(key, Some(value), generators),
            other => {
                let mut children = Vec::new();
                sub_expressions(other, &mut children);
                for child in children {
                    self.visit_expr(child);
                }
            }
        }
    }

    /// The comprehension: its iterations are visited first (they bind their
    /// target when they run over a record path), then its conditions and
    /// result, within the bindings of its scope.
    fn visit_comprehension(&mut self, elt: &Expr, key: Option<&Expr>, generators: &[Comprehension]) {
        let scope_start = self.bindings.len();
        for generator in generators {
            self.visit_expr(&generator.iter);
            if let Target::Name(name) = &generator.target {
                if let Some(path) = self.chain(&generator.iter) {
                    self.bindings.push((name.clone(), path.0, path.1));
                }
            }
            for condition in &generator.ifs {
                self.visit_expr(condition);
            }
        }
        self.visit_expr(elt);
        if let Some(key) = key {
            self.visit_expr(key);
        }
        self.bindings.truncate(scope_start);
    }

    fn visit_stmt(&mut self, stmt: &Stmt) {
        let mut exprs = Vec::new();
        stmt_expressions(stmt, &mut exprs);
        for expr in exprs {
            self.visit_expr(expr);
        }
    }
}

/// The direct sub-expressions of an expression (the comprehensions included:
/// the collector dispatches them before calling this).
fn sub_expressions<'e>(expr: &'e Expr, out: &mut Vec<&'e Expr>) {
    match expr {
        Expr::Constant(_) | Expr::Name(_) | Expr::Yield(None) => {}
        Expr::Tuple(items) | Expr::List(items) | Expr::Set(items) | Expr::BoolOp { values: items, .. } => {
            out.extend(items)
        }
        Expr::Dict { keys, values } => {
            out.extend(keys.iter().flatten());
            out.extend(values);
        }
        Expr::BinOp { left, right, .. } => {
            out.push(left);
            out.push(right);
        }
        Expr::UnaryOp { operand, .. } | Expr::Starred(operand) | Expr::Await(operand) => out.push(operand),
        Expr::Compare { left, comparators, .. } => {
            out.push(left);
            out.extend(comparators);
        }
        Expr::IfExp { test, body, orelse } => {
            out.push(test);
            out.push(body);
            out.push(orelse);
        }
        Expr::Lambda { params, body } => {
            out.extend(params.defaults.iter().map(|(_, default)| default));
            out.push(body);
        }
        Expr::Call { func, args, keywords } => {
            out.push(func);
            out.extend(args);
            out.extend(keywords.iter().map(|keyword| &keyword.value));
        }
        Expr::Attribute { value, .. } => out.push(value),
        Expr::Subscript { value, slice } => {
            out.push(value);
            out.push(slice);
        }
        Expr::Slice { lower, upper, step } => {
            out.extend(lower.iter().map(|part| &**part));
            out.extend(upper.iter().map(|part| &**part));
            out.extend(step.iter().map(|part| &**part));
        }
        Expr::ListComp { .. } | Expr::SetComp { .. } | Expr::DictComp { .. } | Expr::GeneratorExp { .. } => {}
        Expr::JoinedStr { parts } => {
            for part in parts {
                if let JStrPart::Value(formatted) = part {
                    out.push(&formatted.value);
                }
            }
        }
        Expr::NamedExpr { target, value } => {
            out.push(target);
            out.push(value);
        }
        Expr::Yield(Some(inner)) => out.push(inner),
    }
}

fn target_expressions<'e>(target: &'e Target, out: &mut Vec<&'e Expr>) {
    match target {
        Target::Name(_) => {}
        Target::Tuple(items) => {
            for item in items {
                target_expressions(item, out);
            }
        }
        Target::Starred(inner) => target_expressions(inner, out),
        Target::Subscript { obj, index } => {
            out.push(obj);
            out.push(index);
        }
        Target::Attribute { obj, .. } => out.push(obj),
    }
}

/// The expressions of a statement, those of its nested statements included.
fn stmt_expressions<'e>(stmt: &'e Stmt, out: &mut Vec<&'e Expr>) {
    match stmt {
        Stmt::Expr(expr) => out.push(expr),
        Stmt::Assign { targets, value } => {
            for target in targets {
                target_expressions(target, out);
            }
            out.push(value);
        }
        Stmt::AugAssign { target, value, .. } => {
            target_expressions(target, out);
            out.push(value);
        }
        Stmt::Return(Some(expr)) => out.push(expr),
        Stmt::Return(None) | Stmt::Break | Stmt::Continue | Stmt::Pass => {}
        Stmt::If { test, body, orelse } | Stmt::While { test, body, orelse } => {
            out.push(test);
            for stmt in body.iter().chain(orelse) {
                stmt_expressions(stmt, out);
            }
        }
        Stmt::For { target, iter, body, orelse } => {
            target_expressions(target, out);
            out.push(iter);
            for stmt in body.iter().chain(orelse) {
                stmt_expressions(stmt, out);
            }
        }
        Stmt::FunctionDef(func) | Stmt::AsyncFunctionDef(func) => {
            out.extend(func.decorators.iter());
            out.extend(func.params.defaults.iter().map(|(_, default)| default));
            if let Some(expr) = &func.lambda_expr {
                out.push(expr);
            }
            for stmt in &func.body {
                stmt_expressions(stmt, out);
            }
        }
        Stmt::ClassDef { body, .. } => {
            for stmt in body {
                stmt_expressions(stmt, out);
            }
        }
        Stmt::Raise { exc, cause } => {
            out.extend(exc);
            out.extend(cause);
        }
        Stmt::Try { body, handlers, orelse, finalbody } => {
            for stmt in body.iter().chain(orelse).chain(finalbody) {
                stmt_expressions(stmt, out);
            }
            for handler in handlers {
                out.extend(&handler.type_);
                for stmt in &handler.body {
                    stmt_expressions(stmt, out);
                }
            }
        }
        Stmt::Assert { test, msg } => {
            out.push(test);
            out.extend(msg);
        }
        Stmt::Delete { targets } => {
            for target in targets {
                target_expressions(target, out);
            }
        }
        Stmt::Import { .. } | Stmt::GlobalLike { .. } | Stmt::With { .. } | Stmt::Unsupported { .. } => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environments::Environment;
    use crate::model_class::{ModelClass, ModelMeta};
    use crate::registry::Registry;
    use std::sync::Arc;

    fn paths(source: &str) -> Vec<(String, Vec<String>)> {
        let code = parser::parse(source, "<test>", EvalMode::Eval).unwrap();
        expression_record_paths(&code, &["object", "o"])
    }

    #[test]
    fn test_expression_record_paths() {
        // an attribute chain on a record variable
        assert_eq!(paths("'Invoice - %s' % (object.name)"), vec![("object".to_string(), vec!["name".to_string()])]);
        // a chain through a relational field, and several paths
        assert_eq!(
            paths("o.partner_id.name + o.amount_total - o.amount_total"),
            vec![
                ("o".to_string(), vec!["partner_id".to_string(), "name".to_string()]),
                ("o".to_string(), vec!["amount_total".to_string()]),
            ]
        );
        // other names are not followed
        assert!(paths("time.strftime('%Y') + str(object)").is_empty());
        // a comprehension over a one2many: the bound name is followed
        assert_eq!(
            paths("[l.name for l in object.line_ids if l.tax_ids]"),
            vec![
                ("object".to_string(), vec!["line_ids".to_string()]),
                ("object".to_string(), vec!["line_ids".to_string(), "tax_ids".to_string()]),
                ("object".to_string(), vec!["line_ids".to_string(), "name".to_string()]),
            ]
        );
        // a comprehension over something else binds nothing
        assert_eq!(paths("[i for i in range(3) if object.state]"), vec![("object".to_string(), vec!["state".to_string()])]);
        // f-strings and calls
        assert_eq!(
            paths("f'{object.ref or \"x\"}'"),
            vec![("object".to_string(), vec!["ref".to_string()])]
        );
    }

    #[test]
    fn test_expression_record_paths_exec() {
        let code = parser::parse(
            "if object.state == 'draft':\n    result = object.ref\nelse:\n    result = {'a': object.partner_id.name}\n",
            "<test>",
            EvalMode::Exec,
        )
        .unwrap();
        assert_eq!(
            expression_record_paths(&code, &["object"]),
            vec![
                ("object".to_string(), vec!["state".to_string()]),
                ("object".to_string(), vec!["ref".to_string()]),
                ("object".to_string(), vec!["partner_id".to_string(), "name".to_string()]),
            ]
        );
    }

    /// `res.partner(id, name, company_id)` and `res.company(id, name)` with
    /// cached values: partner 7 → "Bob", company 3; company 3 → "Acme".
    async fn fixture() -> Records {
        let mut registry = Registry::init("snapshot_db", Vec::new());
        let mut company = ModelClass::new("res.company", ModelMeta::new("res.company"));
        company.fields.insert("id".into(), FieldDef::id());
        let mut name = FieldDef::char("name");
        name.setup_attrs("res.company", "name");
        company.fields.insert("name".into(), name);
        registry.set_model("res.company", Arc::new(company));

        let mut partner = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        partner.fields.insert("id".into(), FieldDef::id());
        let mut name = FieldDef::char("name");
        name.setup_attrs("res.partner", "name");
        partner.fields.insert("name".into(), name);
        let mut company_id = FieldDef::many2one("company_id", "res.company");
        company_id.setup_attrs("res.partner", "company_id");
        partner.fields.insert("company_id".into(), company_id);
        registry.set_model("res.partner", Arc::new(partner));

        let env = Environment::detached(Arc::new(registry));
        let company = env.model("res.company").browse(vec![3_i64]);
        let name = company.class().get_field("name").unwrap().clone();
        env.cache().set(&company, &name, v!("Acme"), false).await.unwrap();
        let partner = env.model("res.partner").browse(vec![7_i64]);
        let name = partner.class().get_field("name").unwrap().clone();
        env.cache().set(&partner, &name, v!("Bob"), false).await.unwrap();
        let company_id = partner.class().get_field("company_id").unwrap().clone();
        env.cache().set(&partner, &company_id, v!(3), false).await.unwrap();
        partner
    }

    #[tokio::test]
    async fn test_record_snapshots() {
        let partner = fixture().await;
        // only the attributes the expression reads are resolved, nested
        let context = record_snapshots("'%(name)s works at %(company)s' % {'name': object.name, 'company': object.company_id.name}", &[("object", partner.clone())])
            .await
            .unwrap();
        assert_eq!(
            Value::Object(context),
            v!({
                "object": v!({
                    "name": "Bob",
                    "company_id": v!({"name": "Acme"}),
                }),
            })
        );
        // an empty recordset has empty attributes
        let context = record_snapshots("object.name", &[("object", partner.browse(()))]).await.unwrap();
        assert_eq!(Value::Object(context), v!({"object": v!({})}));
        // an attribute that is not a field is left out
        let context = record_snapshots("object.nope", &[("object", partner.clone())]).await.unwrap();
        assert_eq!(Value::Object(context), v!({"object": v!({})}));
    }

    #[tokio::test]
    async fn test_eval_with_records() {
        let partner = fixture().await;
        // the report-name expression of account.move (account_move.py:8860)
        let name = eval_with_records(
            "'Invoice - %s' % (object.name)",
            &[("object", partner.clone())],
            Object::new(),
        )
        .await
        .unwrap();
        assert_eq!(name, v!("Invoice - Bob"));
        // a nested attribute and an extra context entry
        let name = eval_with_records("object.company_id.name + ' / ' + suffix", &[("object", partner.clone())], vals! {"suffix": "x"})
            .await
            .unwrap();
        assert_eq!(name, v!("Acme / x"));
        // the read of an unknown attribute fails the evaluation, like Python
        let err = eval_with_records("object.nope", &[("object", partner.clone())], Object::new()).await.unwrap_err();
        assert!(err.to_string().contains("nope"), "{err}");
    }
}
