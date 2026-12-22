//! Port of `odoo/addons/base/models/ir_actions.py` lines 546-1398 (unit
//! base-ir-actions-server): `IrActionsServer` -- the `ir.actions.server`
//! model, its fields, its `_run_action_*` runners, `run`, the evaluation
//! context and the compute/constraint methods around `state`.
//!
//! The Python file is split here by topic:
//!
//! | Python                                            | Here              |
//! |---------------------------------------------------|-------------------|
//! | fields, default, `_compute_*`, warnings, names     | [`compute`]       |
//! | `_get_children_domain`, crud relations, path traversal | [`relations`] |
//! | `run`, `_run`, `_run_action_*`, `_get_eval_context`, `_eval_value` | [`run`] |
//! | `create`/`write`, bindings, checkers, onchange `_set_*` | [`actions`]  |
//!
//! The module-level symbols of the Python file (`LoggerProxy`,
//! `WEBHOOK_SAMPLE_VALUES`, `ServerActionWithWarningsError`) belong to lines
//! 29-543 -- unit base-ir-actions (`models::ir_actions`); the call sites that
//! use them carry `todo!("... (unit base-ir-actions)")` until integration.

// The submodule files live in the `ir_actions_server/` directory next to this
// file; the explicit paths make them resolve the same way when this file is
// included through a `#[path]` attribute (the porting unit crates do that).
#[path = "ir_actions_server/actions.rs"]
mod actions;
#[path = "ir_actions_server/compute.rs"]
mod compute;
#[path = "ir_actions_server/relations.rs"]
mod relations;
#[path = "ir_actions_server/run.rs"]
mod run;

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, MethodSpec, SelectionSpec};
use odoo_orm::method::Method;
use odoo_orm::prelude::*;

/// `_logger = logging.getLogger(__name__)` -- the port emits through
/// `odoo::logging::Logger`; the logger name is the Python one.
pub(crate) fn _logger() -> odoo::logging::Logger {
    odoo::logging::Logger::new("odoo.addons.base.models.ir_actions")
}

/// `_server_action_logger = _logger.getChild("server_action_safe_eval")` --
/// the logger the evaluation-context `_logger` proxy writes to
/// (the proxy itself is unit base-ir-actions).
pub(crate) fn _server_action_logger() -> odoo::logging::Logger {
    odoo::logging::Logger::new("odoo.addons.base.models.ir_actions.server_action_safe_eval")
}

/// The `Ret` of a dynamic call as a plain `Value` (`None` becomes `null`).
pub(crate) async fn call_value(recs: &Records, method: &str, args: &[Value], kwargs: &Object) -> OdooResult<Value> {
    match recs.call(method, args, kwargs).await? {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(null),
        Ret::Records(_) => Err(OdooError::internal(format!(
            "{}.{} returned a recordset where a value was expected",
            recs.model_name(),
            method,
        ))),
    }
}

/// Python `str(field.type)`: the type names the Python code compares against
/// (`"properties"`, `"many2one"`, ...).
pub(crate) fn py_type_name(ty: &odoo_orm::fields::FieldType) -> &'static str {
    use odoo_orm::fields::FieldType;
    match ty {
        FieldType::Json => "json",
        FieldType::Boolean => "boolean",
        FieldType::Integer => "integer",
        FieldType::Float => "float",
        FieldType::Monetary => "monetary",
        FieldType::Char => "char",
        FieldType::Text => "text",
        FieldType::Html => "html",
        FieldType::Selection => "selection",
        FieldType::Date => "date",
        FieldType::Datetime => "datetime",
        FieldType::Many2one => "many2one",
        FieldType::Many2many => "many2many",
        FieldType::One2many => "one2many",
        FieldType::Many2oneReference => "many2one_reference",
        FieldType::Reference => "reference",
        FieldType::Properties => "properties",
        FieldType::PropertiesDefinition => "properties_definition",
        FieldType::Binary => "binary",
        FieldType::Image => "image",
        FieldType::Id => "id",
    }
}

/// The dict key `_eval_value` results are stored under: the id, stringified
/// (Python keys the result dict by the record itself; a `Value::Object` needs
/// string keys -- see the status file).
pub(crate) fn id_key(id: &Id) -> String {
    id.to_value().to_string()
}

/// `str(value)` for a field read that Python sees as `False` when empty (an
/// unset many2one read is `False`, and `str(False)` is `"False"`).
pub(crate) fn py_field_str(value: &Value) -> String {
    if value.is_null() {
        "False".to_string()
    } else {
        value.to_string()
    }
}

/// `IrActionsServer` (a `models.Model`): Server actions work on a base model
/// and offer various types of actions that can be executed automatically.
pub struct IrActionsServer;

impl ModelDef for IrActionsServer {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            inherit: vec!["ir.actions.actions".to_string()],
            ..ModelMeta::new("ir.actions.server")
                .description("Server Action")
                .table("ir_act_server")
                .order("sequence,name,id")
                .allow_sudo_commands(false)
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").compute("_compute_name").store(true).readonly(false),
            FieldDef::char("automated_name").compute("_compute_name").store(true),
            FieldDef::char("type").default("ir.actions.server"),
            FieldDef::selection(
                "usage",
                SelectionSpec::Static(vec![
                    ("ir_actions_server".to_string(), "Server Action".to_string()),
                    ("ir_cron".to_string(), "Scheduled Action".to_string()),
                ]),
            )
            .string("Usage")
            .default("ir_actions_server")
            .required(true),
            FieldDef::selection(
                "state",
                SelectionSpec::Static(vec![
                    ("object_write".to_string(), "Update Record".to_string()),
                    ("object_create".to_string(), "Create Record".to_string()),
                    ("object_copy".to_string(), "Duplicate Record".to_string()),
                    ("code".to_string(), "Execute Code".to_string()),
                    ("webhook".to_string(), "Send Webhook Notification".to_string()),
                    ("multi".to_string(), "Multi Actions".to_string()),
                ]),
            )
            .string("Type")
            .required(true)
            .copy(true)
            .help("Type of server action. The following values are available:\n- 'Update a Record': update the values of a record\n- 'Create Activity': create an activity (Discuss)\n- 'Send Email': post a message, a note or send an email (Discuss)\n- 'Send SMS': send SMS, log them on documents (SMS)- 'Add/Remove Followers': add or remove followers to a record (Discuss)\n- 'Create Record': create a new record with new values\n- 'Execute Code': a block of Python code that will be executed\n- 'Send Webhook Notification': send a POST request to an external system, also known as a Webhook\n- 'Multi Actions': define an action that triggers several other server actions\n"),
            FieldDef::json("allowed_states").string("Allowed states").compute("_compute_allowed_states"),
            // Generic
            FieldDef::integer("sequence").default(Value::Int(5))
                .help("When dealing with multiple actions, the execution order is based on the sequence. Low number means high priority."),
            FieldDef::many2one("model_id", "ir.model").string("Model").required(true).ondelete("cascade").index(true)
                .help("Model on which the server action runs."),
            FieldDef::many2many("available_model_ids", "ir.model", "", "", "")
                .string("Available Models")
                .compute("_compute_available_model_ids")
                .store(false),
            FieldDef::char("model_name").related("model_id.model").string("Model Name"),
            FieldDef::text("warning").string("Warning").compute("_compute_warning").recursive(true),
            // Inverse relation of ir.cron.ir_actions_server_id (has delegate=True, so either 0 or 1 cron)
            FieldDef::one2many("ir_cron_ids", "ir.cron", "ir_actions_server_id")
                .string("Scheduled Action")
                .context(vals! {"active_test": false}),
            // Python code
            FieldDef::text("code").string("Python Code").groups("base.group_system")
                .help("Write Python code that the action will execute. Some variables are available for use; help about python expression is given in the help tab."),
            FieldDef::boolean("show_code_history").compute("_compute_show_code_history"),
            // Multi
            FieldDef::many2one("parent_id", "ir.actions.server").string("Parent Action").index(true).ondelete("cascade"),
            FieldDef::one2many("child_ids", "ir.actions.server", "parent_id").copy(true)
                // domain=lambda self: str(self._get_children_domain()) -- the
                // exact string the lambda produces (the polish-notation repr
                // of the AND of the three conditions, whose `unquote()`d
                // values keep their bare names)
                .domain("[('&', '&', ('model_id', '=', model_id), ('parent_id', '=', False), ('id', '!=', id))]")
                .string("Child Actions")
                .help("Child server actions that will be executed. Note that the last return returned action value will be used as global return value."),
            // Create
            FieldDef::many2one("crud_model_id", "ir.model").string("Record to Create")
                .compute("_compute_crud_relations")
                .inverse("_set_crud_model_id")
                .readonly(false)
                .store(true)
                .help("Specify which kind of record should be created. Set this field only to specify a different model than the base model."),
            FieldDef::char("crud_model_name").related("crud_model_id.model").string("Target Model Name").readonly(true),
            FieldDef::many2one("link_field_id", "ir.model.fields").string("Link Field")
                .help("Specify a field used to link the newly created record on the record used by the server action."),
            FieldDef::many2many("group_ids", "res.groups", "ir_act_server_group_rel", "act_id", "gid")
                .string("Allowed Groups")
                .help("Groups that can execute the server action. Leave empty to allow everybody."),
            FieldDef::many2one("update_field_id", "ir.model.fields").string("Field to Update").ondelete("cascade")
                .compute("_compute_crud_relations")
                .store(true)
                .readonly(false),
            FieldDef::char("update_field_name").related("update_field_id.name"),
            FieldDef::char("update_property").string("Property to Update").compute("_compute_crud_relations").store(true).readonly(false),
            FieldDef::char("update_path").string("Field to Update Path")
                .help("Path to the field to update, e.g. 'partner_id.name'")
                .default(MethodSpec::Name("_default_update_path")),
            FieldDef::many2one("update_related_model_id", "ir.model").compute("_compute_crud_relations").readonly(false).store(true),
            FieldDef::selection("update_field_type", SelectionSpec::Static(Vec::new())).related("update_field_id.ttype").readonly(true),
            FieldDef::selection(
                "update_m2m_operation",
                SelectionSpec::Static(vec![
                    ("add".to_string(), "Adding".to_string()),
                    ("remove".to_string(), "Removing".to_string()),
                    ("set".to_string(), "Setting it to".to_string()),
                    ("clear".to_string(), "Clearing it".to_string()),
                ]),
            )
            .string("Many2many Operations")
            .default("add"),
            FieldDef::selection(
                "update_boolean_value",
                SelectionSpec::Static(vec![
                    ("true".to_string(), "Yes (True)".to_string()),
                    ("false".to_string(), "No (False)".to_string()),
                ]),
            )
            .string("Boolean Value")
            .default("true"),
            FieldDef::text("value").help("For Python expressions, this field may hold a Python expression that can use the same values as for the code field on the server action,e.g. `env.user.name` to set the current user's name as the value or `record.id` to set the ID of the record on which the action is run.\n\nFor Static values, the value will be used directly without evaluation, e.g.`42` or `My custom name` or the selected record."),
            FieldDef::selection(
                "evaluation_type",
                SelectionSpec::Static(vec![
                    ("value".to_string(), "Update".to_string()),
                    ("sequence".to_string(), "Sequence".to_string()),
                    ("equation".to_string(), "Compute".to_string()),
                ]),
            )
            .string("Value Type")
            .default("value"), // change_default=True has no FieldDef parameter (status file)
            FieldDef::html("html_value"),
            FieldDef::many2one("sequence_id", "ir.sequence").string("Sequence to use"),
            FieldDef::reference("resource_ref", SelectionSpec::Method("_selection_target_model"))
                .string("Record")
                .inverse("_set_resource_ref"),
            FieldDef::many2one("selection_value", "ir.model.fields.selection").string("Custom Value").ondelete("cascade")
                .domain("[(\"field_id\", \"=\", update_field_id)]")
                .inverse("_set_selection_value"),
            FieldDef::char("property_selection"),
            FieldDef::selection(
                "value_field_to_show",
                SelectionSpec::Static(vec![
                    ("value".to_string(), "value".to_string()),
                    ("html_value".to_string(), "html_value".to_string()),
                    ("sequence_id".to_string(), "sequence_id".to_string()),
                    ("resource_ref".to_string(), "reference".to_string()),
                    ("update_boolean_value".to_string(), "update_boolean_value".to_string()),
                    ("selection_value".to_string(), "selection_value".to_string()),
                    ("property_selection".to_string(), "property_selection".to_string()),
                    ("x2many".to_string(), "x2many".to_string()),
                ]),
            )
            .compute("_compute_value_field_to_show"),
            // Webhook
            FieldDef::char("webhook_url").string("Webhook URL").help("URL to send the POST request to."),
            FieldDef::many2many("webhook_field_ids", "ir.model.fields", "ir_act_server_webhook_field_rel", "server_id", "field_id")
                .string("Webhook Fields")
                .help("Fields to send in the POST request. The id and model of the record are always sent as '_id' and '_model'. The name of the action that triggered the webhook is always sent as '_name'."),
            FieldDef::text("webhook_sample_payload").string("Sample Payload").compute("_compute_webhook_sample_payload"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        use actions::*;
        use compute::*;
        use relations::*;
        use run::*;
        // in the order of the Python `def`s
        vec![
            Method::new("_default_update_path", _default_update_path).model(),
            Method::new("create", create).create_multi(),
            Method::new("write", write),
            Method::new("_compute_show_code_history", _compute_show_code_history).depends(&["state", "code"]),
            Method::new("_warning_depends", _warning_depends).model(),
            Method::new("_get_warning_messages", _get_warning_messages),
            // `@api.depends(lambda self: self._warning_depends())`: the static
            // expansion of the list `_warning_depends()` returns (the port has
            // no dynamic depends, see the status file)
            Method::new("_compute_warning", _compute_warning).depends(&[
                "state",
                "model_id",
                "group_ids",
                "parent_id",
                "child_ids.warning",
                "child_ids.model_id",
                "child_ids.group_ids",
                "update_path",
                "update_field_type",
                "evaluation_type",
                "webhook_field_ids",
            ]),
            Method::new("_compute_allowed_states", _compute_allowed_states),
            Method::new("_get_children_domain", _get_children_domain).model(),
            Method::new("_generate_action_name", _generate_action_name),
            Method::new("_name_depends", _name_depends),
            Method::new("_compute_name", _compute_name).depends(&["state", "crud_model_id", "resource_ref"]),
            Method::new("_onchange_name", _onchange_name).onchange(&["name"]),
            Method::new("_compute_available_model_ids", _compute_available_model_ids).depends(&["state"]),
            Method::new("_compute_crud_relations", _compute_crud_relations).depends(&["model_id", "update_path", "state"]),
            Method::new("_traverse_path", _traverse_path),
            Method::new("_compute_webhook_sample_payload", _compute_webhook_sample_payload)
                .depends(&["state", "model_id", "webhook_field_ids", "name"]),
            Method::new("_check_python_code", _check_python_code).constrains(&["code"]),
            Method::new("_check_children", _check_children).constrains(&["parent_id", "child_ids"]),
            Method::new("_get_readable_fields", _get_readable_fields),
            // `_get_runner` (ir_actions.py:982) returns a method *object* --
            // the port keeps it as the private typed helper `get_runner` of
            // the `run` submodule (a `Value` cannot carry a function, see the
            // status file).
            Method::new("create_action", create_action),
            Method::new("unlink_action", unlink_action),
            Method::new("history_wizard_action", history_wizard_action),
            Method::new("_run_action_code_multi", _run_action_code_multi),
            Method::new("_run_action_multi", _run_action_multi),
            Method::new("_run_action_object_write", _run_action_object_write),
            Method::new("_run_action_webhook", _run_action_webhook),
            Method::new("_run_action_object_copy", _run_action_object_copy),
            Method::new("_run_action_object_create", _run_action_object_create),
            Method::new("_get_eval_context", _get_eval_context),
            Method::new("run", run),
            Method::new("_run", _run),
            Method::new("_can_execute_action_on_records", _can_execute_action_on_records),
            Method::new("_compute_value_field_to_show", _compute_value_field_to_show)
                .depends(&["evaluation_type", "update_field_id"]),
            Method::new("_selection_target_model", _selection_target_model).model(),
            Method::new("_set_crud_model_id", _set_crud_model_id).onchange(&["crud_model_id"]),
            Method::new("_set_resource_ref", _set_resource_ref).onchange(&["resource_ref"]),
            Method::new("_set_selection_value", _set_selection_value).onchange(&["selection_value"]),
            Method::new("_set_property_selection", _set_property_selection).onchange(&["property_selection"]),
            Method::new("_eval_value", _eval_value),
        ]
    }
}

/// The classes of this unit file, for `models::all()` (the order of the
/// Python file: `IrActionsServer` only -- `LoggerProxy` and
/// `ServerActionWithWarningsError` are not model classes).
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(IrActionsServer)]
}

#[cfg(test)]
#[path = "ir_actions_server/fixtures.rs"]
pub(crate) mod fixtures;
