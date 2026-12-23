//! Shared plumbing of the `discuss_channel.py:1586-2181` port (unit
//! mail-mdl-discuss_discuss_channel_3): the `Value`-boundary shape
//! conversions used by the dynamic calls (contract §13) and the small helpers
//! standing for the Python-only pieces of the bodies (`Markup` formatting,
//! `tools.format_list`, `Markup.striptags`).
//!
//! The Python `Markup` type has no Rust port: a pre-rendered HTML body is
//! passed to `message_post` as a string together with `body_is_html=True`
//! (the Python escape hatch of the same meaning, see the status file). The
//! `Markup % (...)` formatting escapes its plain-`str` operands; the call
//! sites here escape them explicitly with `html_escape`.

use std::sync::LazyLock;

use odoo::prelude::*;
use odoo_orm::prelude::*;
use regex::Regex;

/// `int(id)`: the database id of a saved record (an unsaved record is an
/// internal error, like passing a `NewId` through the SQL/RPC layer).
pub(super) fn db_id(id: &Id) -> OdooResult<i64> {
    id.as_i64()
        .ok_or_else(|| OdooError::internal(format!("cannot use the new id {id:?} as an int")))
}

/// The `Value` a dynamic call returned, when it must carry one (`Ret::None`
/// reads as the falsy `False`).
pub(super) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The recordset a `Ret` is known to carry (`Ret::None` reads as the empty
/// recordset of ``model``, like a falsy Python recordset).
pub(super) fn ret_records(ret: Ret, model: &Records, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        Ret::None => Ok(model.browse(())),
        Ret::Value(_) => Err(OdooError::internal(format!("{what} did not return a recordset"))),
    }
}

/// The record ids a dynamic-call value stands for (an id, a list of ids or a
/// falsy value).
pub(super) fn ids_of_value(value: &Value) -> Vec<i64> {
    let mut ids = Vec::new();
    match value {
        Value::Int(id) => ids.push(*id),
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            if let Some(items) = items.as_slice() {
                ids.extend(items.iter().filter_map(Value::as_i64));
            }
        }
        _ => {}
    }
    ids
}

/// The recordset a dynamic-call argument stands for: browse the ids on the
/// model the receiver knows (a recordset crosses a dynamic call as its ids,
/// contract §13).
pub(super) fn recs_of_value(model: &Records, value: &Value) -> Records {
    model.browse(ids_of_value(value))
}

/// The ids of a recordset as the `Value` a dynamic call carries (an empty
/// recordset gives `False`, like a falsy Python recordset).
pub(super) fn rec_ids_value(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        ids.push(Value::Int(db_id(id)?));
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

/// The id of a many2one target as the `Value` a `set`/vals dict carries
/// (`False` for an empty recordset, like `record.id` in Python).
pub(super) fn id_or_false(recs: &Records) -> OdooResult<Value> {
    match recs.ids().first() {
        Some(id) => Ok(Value::Int(db_id(id)?)),
        None => Ok(Value::Bool(false)),
    }
}

/// The ids of a recordset as the list of int `Value`s a domain leaf or an SQL
/// parameter carries.
pub(super) fn ids_value_list(recs: &Records) -> OdooResult<Vec<Value>> {
    Ok(recs.int_ids()?.into_iter().map(Value::Int).collect())
}

/// The legacy domain value of a [`odoo_orm::domains::Domain`]: the shape a
/// search method takes through a dynamic call (`Domain.iter_legacy()`).
pub(super) fn domain_value(domain: &odoo_orm::domains::Domain) -> Value {
    Value::from_vec(domain.iter_legacy())
}

/// `Command.create(values)`: the legacy `(0, 0, values)` triple an x2many
/// command list carries.
pub(super) fn command_create(values: Object) -> Value {
    Value::from_vec(vec![
        Value::Int(odoo::value::Command::Create.code()),
        Value::Int(0),
        Value::Object(values),
    ])
}

/// `tools.format_list(self.env, items, style="standard")` (the Python helper
/// lives in `odoo_tools::i18n`, whose `env` argument is a `Value` placeholder
/// there; same wrapper as the mail_message_link_preview unit).
pub(super) fn format_list(items: &[Value]) -> OdooResult<String> {
    odoo_tools::i18n::format_list(&Value::Null, items, "standard", None)
}

/// `"%(...)s" % {f"member_{id}": link, ...}` — substitute the
/// `%(member_<id>)s` placeholders of a formatted list with the member links
/// (plain `str` formatting: the links are inserted verbatim).
pub(super) fn substitute_member_links(joined: &str, links: &[(i64, String)]) -> String {
    let mut result = joined.to_string();
    for (id, link) in links {
        result = result.replace(&format!("%(member_{id})s"), link);
    }
    result
}

/// `Markup.striptags()` (markupsafe): strip the comments and tags, decode the
/// HTML entities and collapse the whitespace runs to single spaces. The full
/// HTML5 named-entity table is not available in the port, so only the common
/// named entities and the numeric references are decoded (see the status
/// file).
pub(super) fn striptags(html: &str) -> String {
    static STRIP_COMMENTS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)<!--.*?-->").expect("static regex"));
    static STRIP_TAGS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)<.*?>").expect("static regex"));
    static ENTITY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"&(.+?);").expect("static regex"));
    let without_comments = STRIP_COMMENTS.replace_all(html, "");
    let without_tags = STRIP_TAGS.replace_all(&without_comments, "");
    let decoded = ENTITY.replace_all(&without_tags, |captures: &regex::Captures| {
        decode_entity(captures.get(1).map_or("", |m| m.as_str()))
    });
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `html.unescape("&name;")` for the matched entity body: the numeric
/// references and the common named entities.
fn decode_entity(body: &str) -> String {
    if let Some(rest) = body.strip_prefix('#') {
        // `#123` / `#x1F600`
        let code = if let Some(hex) = rest.strip_prefix(['x', 'X']) {
            u32::from_str_radix(hex, 16).ok()
        } else {
            rest.parse::<u32>().ok()
        };
        if let Some(code) = code.and_then(char::from_u32) {
            return code.to_string();
        }
        return format!("&{body};");
    }
    match body {
        "amp" => "&".to_string(),
        "lt" => "<".to_string(),
        "gt" => ">".to_string(),
        "quot" => "\"".to_string(),
        "apos" => "'".to_string(),
        "nbsp" => "\u{a0}".to_string(),
        _ => format!("&{body};"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_substitute_member_links_verbatim() {
        // plain str % dict: the links are inserted unescaped, unknown
        // placeholders stay
        let joined = "%(member_1)s and %(member_2)s and %(member_1)s";
        let links = vec![(1, "<a>x</a>".to_string())];
        assert_eq!(substitute_member_links(joined, &links), "<a>x</a> and %(member_2)s and <a>x</a>");
    }

    #[test]
    fn test_striptags_matches_markupsafe() {
        // tags, comments, entities and whitespace collapsing
        assert_eq!(striptags("<p>Hello &amp; <b>world</b></p>"), "Hello & world");
        assert_eq!(striptags("a<!-- hidden -->b"), "ab");
        assert_eq!(striptags("line1\n\tline2   line3"), "line1 line2 line3");
        assert_eq!(striptags("x &lt;y&gt; &#39;z&#39;"), "x <y> 'z'");
        assert_eq!(striptags(""), "");
        // an unknown entity is left as written
        assert_eq!(striptags("a &nope; b"), "a &nope; b");
    }

    #[test]
    fn test_command_create_triple() {
        let triple = command_create(vals! {"partner_id": 1});
        let items = triple.as_slice().unwrap();
        assert_eq!(items[0], v!(0)); // Command.CREATE
        assert_eq!(items[1], v!(0));
        assert_eq!(items[2].get("partner_id"), Some(&v!(1)));
    }
}
