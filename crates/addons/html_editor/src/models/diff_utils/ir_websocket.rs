//! Port of `odoo/addons/html_editor/models/ir_websocket.py` (unit
//! html_editor-mdl-diff_utils): the `editor_collaboration` channels the bus
//! accepts for the html editor.

use std::sync::LazyLock;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::method::Method;
use odoo_orm::prelude::*;
use regex::Regex;

/// The channel pattern of `_build_bus_channel_list` (ir_websocket.py:17):
/// `editor_collaboration:<model.name>:<field>:<res_id>[:<peer_id>]`. Python
/// matches with `re.match` (anchored at the start of the string), the port
/// anchors with an explicit `^`.
static EDITOR_COLLABORATION_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:editor_collaboration:(\w+(?:\.\w+)*):(\w+):(\d+)(?::(\w+))?)$")
        .expect("editor_collaboration pattern")
});

/// `ir.websocket` extension (`models.AbstractModel`,
/// `_inherit = 'ir.websocket'`).
pub struct IrWebsocket;

impl ModelDef for IrWebsocket {
    fn module(&self) -> &'static str {
        "html_editor"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.websocket"]).abstract_()
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_build_bus_channel_list", _build_bus_channel_list)]
    }
}

odoo_orm::method! {
    /// `_build_bus_channel_list(self, channels)` (ir_websocket.py:11): verify
    /// the access to the `editor_collaboration` channels and expand them into
    /// the tuples the bus subscribes to.
    ///
    /// The channels travel as a list value; the expanded tuples are
    /// `Value::Tuple`s (the Python appends `(db_name, 'editor_collaboration',
    /// model_name, field_name, res_id[, peer_id])` tuples to the list).
    async fn _build_bus_channel_list(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let channels: Value = p.get("channels", v!([]))?;
        p.done()?;

        let mut result: Vec<Value> = channels.as_slice().unwrap_or_default().to_vec();
        if recs.env().uid() != 0 {
            // Do not alter original list.
            for channel in channels.as_slice().unwrap_or_default() {
                let Some(channel) = channel.as_str() else {
                    // isinstance(channel, str)
                    continue;
                };
                let Some(matches) = EDITOR_COLLABORATION_REGEX.captures(channel) else {
                    continue;
                };
                // model_name, field_name, res_id, peer_id = match[1..4]
                let model_name = matches.get(1).expect("group 1").as_str();
                let field_name = matches.get(2).expect("group 2").as_str();
                let res_id = matches.get(3).expect("group 3").as_str();
                let res_id = res_id.parse::<i64>().map_err(|_| {
                    OdooError::internal(format!("ValueError: invalid literal for int(): {res_id:?}"))
                })?;
                let peer_id = matches.get(4).map(|peer| peer.as_str().to_string());

                // Verify access to the edition channel.
                if recs
                    .env()
                    .user()
                    .call("_is_public", &[], &Object::new())
                    .await?
                    .into_ret_value()?
                    .is_truthy()
                {
                    continue;
                }

                // document = self.env[model_name].browse([res_id])
                let document = recs.env().model(model_name).browse(vec![Id::Db(res_id)]);
                if document.exists().await?.is_empty() {
                    continue;
                }

                // try: ... except AccessError: continue
                let access_result = (|| async {
                    document.check_access("read").await?;
                    document.check_access("write").await?;
                    // if field := document._fields.get(field_name): ...
                    let class = document.class();
                    if let Some(field) = class.fields.get(field_name) {
                        document.check_field_access(field, "read").await?;
                        document.check_field_access(field, "write").await?;
                    }
                    Ok(())
                })()
                .await;
                if let Err(error) = access_result {
                    if matches!(error, OdooError::AccessError(_)) {
                        continue;
                    }
                    return Err(error);
                }

                let db_name = recs.env().registry().db_name.clone();
                let mut tuple = vec![
                    Value::from(db_name),
                    v!("editor_collaboration"),
                    Value::from(model_name),
                    Value::from(field_name),
                    Value::from(res_id),
                ];
                if let Some(peer_id) = peer_id {
                    tuple.push(Value::from(peer_id));
                }
                result.push(Value::Tuple(tuple));
            }
        }
        // return super()._build_bus_channel_list(channels)
        cx.call_super(recs, &[Value::from(result)], kwargs).await
    }
}

/// A helper trait alias: pull the `Value` out of a `Ret`.
trait RetExt {
    fn into_ret_value(self) -> OdooResult<Value>;
}

impl RetExt for Ret {
    fn into_ret_value(self) -> OdooResult<Value> {
        match self {
            Ret::Value(value) => Ok(value),
            Ret::None => Ok(null),
            Ret::Records(records) => Ok(Value::from(records.int_ids()?)),
        }
    }
}

/// The classes of this Python file, for `models::all()`.
pub fn defs() -> Vec<std::sync::Arc<dyn ModelDef>> {
    vec![std::sync::Arc::new(IrWebsocket)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The channel regex: the shapes Python's `re.match` accepts (and the one
    /// it rejects because of the `^` anchoring).
    #[test]
    fn test_channel_regex() {
        let match_of = |text: &str| {
            EDITOR_COLLABORATION_REGEX
                .captures(text)
                .map(|caps| {
                    (
                        caps.get(1).map(|m| m.as_str().to_string()),
                        caps.get(2).map(|m| m.as_str().to_string()),
                        caps.get(3).map(|m| m.as_str().to_string()),
                        caps.get(4).map(|m| m.as_str().to_string()),
                    )
                })
        };
        // editor_collaboration:model.field:field:1:peer
        let matched = match_of("editor_collaboration:res.partner:body:42:peer1").unwrap();
        assert_eq!(matched.0.as_deref(), Some("res.partner"));
        assert_eq!(matched.1.as_deref(), Some("body"));
        assert_eq!(matched.2.as_deref(), Some("42"));
        assert_eq!(matched.3.as_deref(), Some("peer1"));
        // without a peer
        let matched = match_of("editor_collaboration:res.partner:body:42").unwrap();
        assert_eq!(matched.0.as_deref(), Some("res.partner"));
        assert_eq!(matched.1.as_deref(), Some("body"));
        assert_eq!(matched.2.as_deref(), Some("42"));
        assert_eq!(matched.3, None);
        // dotted model names
        let matched = match_of("editor_collaboration:html_editor.converter.test.sub:x:1").unwrap();
        assert_eq!(matched.0.as_deref(), Some("html_editor.converter.test.sub"));
        // not a channel: no match, or no capture
        assert!(match_of("editor_collaboration:res.partner:body:notanint").is_none());
        assert!(match_of("somethingelse:res.partner:body:1").is_none());
        // `re.match` anchors at the start of the string only
        assert!(match_of("xx editor_collaboration:res.partner:body:1").is_none());
    }

    /// The registration: one method on a pure `_inherit` abstract extension.
    #[test]
    fn test_registration() {
        let defs = defs();
        assert_eq!(defs.len(), 1);
        let meta = defs[0].meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["ir.websocket".to_string()]);
        assert!(meta.abstract_);
        let methods = IrWebsocket.methods();
        assert_eq!(methods.len(), 1);
        assert_eq!(methods[0].name, "_build_bus_channel_list");
        assert!(!methods[0].flags.model);
    }
}
