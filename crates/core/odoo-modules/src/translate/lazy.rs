//! Port of `odoo/tools/translate.py` lines 993-1248 (unit: modules-translate):
//! `get_translation`, `get_translated_module`, the `_get_*` helpers,
//! `get_text_alias` (the `_()` of the Python) and the lazy translated strings
//! (`LazyGettext`, `LazyTranslate`).
//!
//! The Python resolves module, cursor, uid and language off the *calling
//! frame* (`_get_frame` / `inspect`); Rust has no stack introspection, so the
//! values the Python pulled off the frame are explicit arguments of the
//! ported helpers (documented on each function and in the unit status file).
//! `_get_frame` itself has no equivalent and is not ported.

use std::fmt;
use std::ops::Add;

use odoo::prelude::*;
use odoo::sql_db::Cursor;
use odoo_orm::environments::Environment;
use odoo_orm::method::Ret;

/// `get_translated_module(arg)`: get the addons name.
///
/// * `arg` can be any of the following (Python): str ("name_of_module")
///   returns itself; str (`__name__`) used to resolve module name; int is
///   number of frames to go back to the caller; frame of the caller function.
///   The `int`/frame forms rely on call-stack introspection — the port takes
///   the module name (`__name__`) explicitly.
pub fn get_translated_module(arg: &str) -> String {
    if let Some(rest) = arg.strip_prefix("odoo.addons.") {
        // get the name of the module
        return rest.split('.').next().unwrap_or("").to_string();
    }
    if arg.contains('.') || arg.is_empty() {
        // module name is not in odoo.addons.
        "base".to_string()
    } else {
        arg.to_string()
    }
}

/// `get_translation(module, lang, source, args)`: translate and format using a
/// module, language, source text and args.
///
/// `args` is `None` (no argument), a dict (keyword arguments) or a
/// tuple/list (positional arguments), like the Python. The Python checks the
/// args for `Markup` values and lazy translations; the Rust port holds plain
/// `Value`s, so those two branches do not apply.
pub fn get_translation(module: &str, lang: &str, source: &str, args: &Value) -> OdooResult<String> {
    if lang.is_empty() {
        return Err(OdooError::internal("missing language for translation"));
    }
    let translation = if lang == "en_US" {
        source.to_string()
    } else {
        if module.is_empty() {
            return Err(OdooError::internal("missing module name for translation"));
        }
        // Python: code_translations.get_python_translations(module, lang).get(source, source)
        crate::translate_io::code::code_translations()
            .get_python_translations(module, lang)?
            .get(source)
            .cloned()
            .unwrap_or_else(|| source.to_string())
    };
    // skip formatting if we have no args
    let has_args = match args {
        Value::Null => false,
        Value::Object(o) => !o.is_empty(),
        Value::Array(a) | Value::Tuple(a) => !a.is_empty(),
        _ => true,
    };
    if !has_args {
        return Ok(translation);
    }
    let args_is_dict = matches!(args, Value::Object(_));
    let items: Vec<Value> = match args {
        Value::Object(o) => o.values().cloned().collect(),
        Value::Array(a) | Value::Tuple(a) => a.clone(),
        other => vec![other.clone()],
    };
    // automatically format list-like arguments in a localized way
    let mut localized = Vec::with_capacity(items.len());
    for v in &items {
        localized.push(process_translation_arg(v, lang)?);
    }
    let formatted_args = if args_is_dict {
        let Some(object) = args.as_object() else {
            return Err(OdooError::internal("get_translation: args is not a dict"));
        };
        Value::Object(
            object
                .keys()
                .cloned()
                .zip(localized)
                .collect::<indexmap::IndexMap<String, Value>>(),
        )
    } else {
        Value::Tuple(localized)
    };
    // format
    match py_percent_format(&translation, &formatted_args) {
        Ok(result) => Ok(result),
        Err(e) => {
            let bad = translation;
            // fallback: apply to source before logging exception (in case
            // source fails)
            let result = py_percent_format(source, &formatted_args)?;
            log::error!("Bad translation {bad:?} for string {source:?}: {e}");
            Ok(result)
        }
    }
}

/// The `process_translation_arg` helper of `get_translation`: format
/// list-like arguments in a localized way (`format_list`).
fn process_translation_arg(v: &Value, lang: &str) -> OdooResult<Value> {
    if matches!(v, Value::Array(_) | Value::Tuple(_)) {
        // Python: format_list(env=None, lst=v, lang_code=lang)
        let items = v.as_slice().unwrap_or(&[]).to_vec();
        let formatted =
            odoo_tools::i18n::format_list(&Value::Null, &items, "standard", Some(lang))?;
        Ok(Value::from(formatted))
    } else {
        Ok(v.clone())
    }
}

/// Python's `str % args` for the conversion types translation messages use:
/// `%s`, `%r`, `%d`, `%i`, `%f` (with optional flags/width/precision), `%%`
/// and `%(name)s` for dict arguments. A bare conversion with a mapping
/// argument formats the mapping itself (Python: `'%s' % {'a': 1}`).
/// Anything else raises, like Python's `TypeError`/`ValueError`.
fn py_percent_format(format: &str, args: &Value) -> OdooResult<String> {
    let mut out = String::new();
    let dict = args.as_object();
    let tuple = args.as_slice();
    let mut index = 0usize;
    let mut chars = format.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        // mapping key: %(name)s — everything up to the closing paren, like
        // CPython's formatter
        let key = if chars.peek() == Some(&'(') {
            chars.next(); // consume the '('
            let mut k = String::new();
            loop {
                match chars.next() {
                    Some(')') | None => break,
                    Some(c) => k.push(c),
                }
            }
            Some(k)
        } else {
            None
        };
        // flags
        let mut left_align = false;
        let mut zero_pad = false;
        let mut saw_flag = false;
        while let Some(&f) = chars.peek() {
            match f {
                '-' => {
                    left_align = true;
                    saw_flag = true;
                }
                '0' => {
                    zero_pad = true;
                    saw_flag = true;
                }
                '+' | '#' | ' ' => saw_flag = true,
                _ => break,
            }
            chars.next();
        }
        // width
        let mut width = String::new();
        while let Some(&w) = chars.peek() {
            if w.is_ascii_digit() {
                width.push(w);
                chars.next();
            } else {
                break;
            }
        }
        // precision
        let mut precision: Option<usize> = None;
        if chars.peek() == Some(&'.') {
            chars.next();
            let mut p = String::new();
            while let Some(&w) = chars.peek() {
                if w.is_ascii_digit() {
                    p.push(w);
                    chars.next();
                } else {
                    break;
                }
            }
            precision = Some(
                p.parse()
                    .map_err(|_| OdooError::internal("invalid precision in format string"))?,
            );
        }
        // length modifiers (h, l, L) are accepted and ignored, like Python
        while matches!(chars.peek(), Some('h') | Some('l') | Some('L')) {
            chars.next();
        }
        let Some(conv) = chars.next() else {
            return Err(OdooError::internal("incomplete format"));
        };
        if conv == '%' {
            if key.is_some() || saw_flag || !width.is_empty() || precision.is_some() {
                return Err(OdooError::internal("unsupported format character '%'"));
            }
            out.push('%');
            continue;
        }
        let value = if let Some(k) = &key {
            let Some(d) = dict else {
                return Err(OdooError::internal("format requires a mapping"));
            };
            d.get(k.as_str())
                .ok_or_else(|| OdooError::internal(format!("missing key '{k}'")))?
        } else if dict.is_some() {
            // a bare conversion with a mapping argument: the mapping itself
            if index != 0 {
                return Err(OdooError::internal("not enough arguments for format string"));
            }
            index += 1;
            args
        } else {
            let Some(t) = tuple else {
                return Err(OdooError::internal("not enough arguments for format string"));
            };
            let Some(v) = t.get(index) else {
                return Err(OdooError::internal("not enough arguments for format string"));
            };
            index += 1;
            v
        };
        let width: Option<usize> = if width.is_empty() {
            None
        } else {
            Some(
                width
                    .parse()
                    .map_err(|_| OdooError::internal("invalid width in format string"))?,
            )
        };
        let pad = |s: &mut String, fill: char| {
            let Some(w) = width else { return };
            let len = s.chars().count();
            if len >= w {
                return;
            }
            if left_align {
                s.push_str(&" ".repeat(w - len));
            } else {
                *s = format!("{}{s}", std::iter::repeat(fill).take(w - len).collect::<String>());
            }
        };
        match conv {
            's' => {
                let mut s = value.to_string();
                pad(&mut s, ' ');
                out.push_str(&s);
            }
            'r' => {
                let mut s = value.py_repr();
                pad(&mut s, ' ');
                out.push_str(&s);
            }
            'd' | 'i' => {
                let Some(n) = value.to_i64() else {
                    return Err(OdooError::internal(format!(
                        "%d format: a real number is required, not {}",
                        value.type_name()
                    )));
                };
                // Python formats bools as ints (True -> 1), like to_i64 does
                let mut s = n.to_string();
                if zero_pad && !left_align {
                    // the zeros go between the sign and the digits
                    let negative = s.starts_with('-');
                    if let Some(w) = width {
                        let len = s.chars().count();
                        if len < w {
                            let fill = "0".repeat(w - len);
                            s = if negative {
                                format!("-{fill}{}", &s[1..])
                            } else {
                                format!("{fill}{s}")
                            };
                        }
                    }
                } else {
                    pad(&mut s, ' ');
                }
                out.push_str(&s);
            }
            'f' => {
                let Some(x) = value.to_f64() else {
                    return Err(OdooError::internal(format!(
                        "%f format: a real number is required, not {}",
                        value.type_name()
                    )));
                };
                let mut s = match precision {
                    Some(p) => format!("{x:.p$}"),
                    None => format!("{x:.6}"),
                };
                pad(&mut s, if zero_pad { '0' } else { ' ' });
                out.push_str(&s);
            }
            other => {
                return Err(OdooError::internal(format!(
                    "unsupported format character '{other}'"
                )));
            }
        }
    }
    if dict.is_none() {
        if let Some(t) = tuple {
            if index < t.len() {
                return Err(OdooError::internal(
                    "not all arguments converted during string formatting",
                ));
            }
        }
    }
    Ok(out)
}

/// Python `_get_cr(frame)`: try, in order: `cr`, `cursor`, `self.env.cr`,
/// `self.cr`, `request.env.cr`. The port has no frame to introspect: the
/// candidates are passed explicitly (the HTTP request lives in a unit above
/// this crate; the Python falls through when there is no request).
pub fn _get_cr<'a>(
    frame_cr: Option<&'a Cursor>,
    frame_cursor: Option<&'a Cursor>,
    self_env_cr: Option<&'a Cursor>,
    self_cr: Option<&'a Cursor>,
) -> Option<&'a Cursor> {
    frame_cr
        .or(frame_cursor)
        .or(self_env_cr)
        .or(self_cr)
}

/// Python `_get_uid(frame)`: try, in order: `uid`, `user` (an integer or a
/// `res.users` record — the port receives the scalar), `self.env.uid`.
pub fn _get_uid(
    frame_uid: Option<i64>,
    frame_user: Option<&Value>,
    self_env_uid: Option<i64>,
) -> Option<i64> {
    if let Some(uid) = frame_uid {
        return Some(uid);
    }
    if let Some(user) = frame_user {
        // user may be a record: the port receives the integer value
        if let Some(uid) = user.as_i64() {
            return Some(uid);
        }
    }
    if let Some(uid) = self_env_uid.filter(|uid| *uid != 0) {
        return Some(uid);
    }
    None
}

/// Python `_get_lang(frame, default_lang='')`: get from
/// `context.get('lang')`, `kwargs['context'].get('lang')`, `self.env.lang`,
/// the HTTP request, then guess the language of the user from `cr` + `uid`.
///
/// The port has no frame: the locals the Python reads are explicit arguments
/// (`local_context`, `local_kwargs`, `local_env`, `cr`, `uid`). The request
/// branch has no equivalent in this crate (HTTP callers pass the language
/// explicitly). `env.lang` is an async ORM read in the port; Python
/// propagates the `UserError` of an invalid language, but that case can only
/// be reached when the context branches above did not return (no language in
/// the context at all), so treating the error as "no language" keeps the
/// observable behaviour.
pub async fn _get_lang(
    local_context: Option<&Object>,
    local_kwargs: Option<&Object>,
    local_env: Option<&Environment>,
    cr: Option<&Cursor>,
    uid: Option<i64>,
    default_lang: &str,
) -> String {
    // get from: context.get('lang'), kwargs['context'].get('lang'),
    if let Some(lang) = local_context
        .and_then(|c| c.get("lang"))
        .and_then(Value::as_str)
        .filter(|lang| !lang.is_empty())
    {
        return lang.to_string();
    }
    if let Some(lang) = local_kwargs
        .and_then(|kwargs| kwargs.get("context"))
        .and_then(Value::as_object)
        .and_then(|context| context.get("lang"))
        .and_then(Value::as_str)
        .filter(|lang| !lang.is_empty())
    {
        return lang.to_string();
    }
    // get from self.env
    let mut log_debug = false;
    if let Some(env) = local_env {
        if let Ok(Some(lang)) = env.lang().await {
            if !lang.is_empty() {
                return lang;
            }
        }
        // we found the env, in case we fail, just log in debug
        log_debug = true;
    }
    // get from request? (see the module doc — the callers pass it explicitly)
    // Last resort: attempt to guess the language of the user.
    // Pitfall: some operations are performed in sudo mode, and we
    //          don't know the original uid, so the language may
    //          be wrong when the admin language differs.
    if let (Some(cr), Some(uid)) = (cr, uid.filter(|uid| *uid != 0)) {
        // Python: api.Environment(cr, uid, {}) + env['res.users'].context_get()
        if let Some(lang) = guess_user_lang(cr, uid).await {
            return lang;
        }
    }
    // fallback
    if !default_lang.is_empty() {
        log::debug!("no translation language detected, fallback to {default_lang}");
        return default_lang.to_string();
    }
    // give up
    if log_debug {
        log::debug!("no translation language detected, skipping translation");
    } else {
        log::warn!("no translation language detected, skipping translation");
    }
    String::new()
}

/// The last resort of [`_get_lang`] (translate.py:1126): build the
/// environment of `uid` over the cursor's transaction and read the language
/// of its user preferences (`res.users.context_get().get('lang')`). `None`
/// when the cursor carries no transaction (Python would fail building the
/// environment) or the model call does not resolve.
async fn guess_user_lang(cr: &Cursor, uid: i64) -> Option<String> {
    let transaction = odoo_orm::environments::Transaction::current(cr)?;
    let env = Environment::new(cr.clone(), uid, Object::new(), false, transaction.registry()).ok()?;
    let context = match env.model("res.users").call("context_get", &[], &Object::new()).await.ok()? {
        Ret::Value(value) => value,
        _ => return None,
    };
    let lang = context.get("lang")?.as_str()?.to_string();
    (!lang.is_empty()).then_some(lang)
}

/// Python `_get_translation_source(stack_level, module='', lang='',
/// default_lang='')`: when `module` or `lang` is missing, the Python walks
/// the calling frame (`_get_frame` + `_get_lang`); the port takes them
/// explicitly and falls back to `default_lang` for the language. Returns
/// `(module, lang)`.
pub fn _get_translation_source(module: &str, lang: &str, default_lang: &str) -> (String, String) {
    let mut lang = lang.to_string();
    if lang.is_empty() && !default_lang.is_empty() {
        // Python: lang = lang or _get_lang(frame, default_lang)
        log::debug!("no translation language detected, fallback to {default_lang}");
        lang = default_lang.to_string();
    }
    if lang.is_empty() {
        todo!(
            "TODO(port): translate.py:1142 needs _get_lang(<frame>) (stack introspection); \
             pass the language explicitly"
        )
    }
    if lang != "en_US" {
        if module.is_empty() {
            // Python: get_translated_module(module or frame)
            todo!(
                "TODO(port): translate.py:1144 needs get_translated_module(<frame>) \
                 (stack introspection); pass the module explicitly"
            )
        }
        (get_translated_module(module), lang)
    } else {
        // we don't care about the module for 'en_US'
        (
            if module.is_empty() {
                "base".to_string()
            } else {
                module.to_string()
            },
            "en_US".to_string(),
        )
    }
}

/// `get_text_alias(source, /, *args, **kwargs)` — the `_()` of the Python:
/// translate and format `source` for the module/lang of the calling frame.
/// The port takes the module and language explicitly; `args` is `None` (no
/// argument), a dict (keyword arguments) or a tuple/list (positional).
pub fn get_text_alias(module: &str, lang: &str, source: &str, args: &Value) -> OdooResult<String> {
    let (module, lang) = _get_translation_source(module, lang, "");
    get_translation(&module, &lang, source, args)
}

/// `LazyGettext` (translate.py:1157): lazy code translated term.
///
/// Similar to get_text_alias but the translation lookup will be done only at
/// `__str__` execution. This eases the search for terms to translate as lazy
/// evaluated strings are declared early.
///
/// A code using translated global variables such as:
///
/// ```text
/// _lt = LazyTranslate(__name__)
/// LABEL = _lt("User")
///
/// def _compute_label(self):
///     env = self.with_env(lang=self.partner_id.lang).env
///     self.user_label = env._(LABEL)
/// ```
///
/// works as expected (unlike the classic get_text_alias implementation).
#[derive(Clone)]
pub struct LazyGettext {
    /// The source term (`_source`).
    source: String,
    /// The formatting arguments (`_args`): `None` (no argument), a dict
    /// (keyword arguments) or a tuple (positional arguments).
    args: Value,
    /// The translation module (`_module`).
    module: String,
    /// The language to fall back to on error (`_default_lang`).
    default_lang: String,
}

impl LazyGettext {
    /// `LazyGettext(source, /, *args, _module='', _default_lang='', **kwargs)`.
    ///
    /// The Python resolves an empty `_module` from the calling frame
    /// (`get_translated_module(_module or 2)`); the port requires the module
    /// name explicitly (used through [`LazyTranslate`], which always has it).
    pub fn new(source: &str, args: Value, module: &str, default_lang: &str) -> LazyGettext {
        if module.is_empty() {
            todo!(
                "TODO(port): translate.py:1187 needs get_translated_module(<stack level>) \
                 (stack introspection); pass the module name explicitly"
            )
        }
        LazyGettext {
            source: source.to_string(),
            args,
            module: get_translated_module(module),
            default_lang: default_lang.to_string(),
        }
    }

    /// `_translate(lang='')`.
    pub fn _translate(&self, lang: &str) -> OdooResult<String> {
        let (module, lang) = _get_translation_source(&self.module, lang, &self.default_lang);
        get_translation(&module, &lang, &self.source, &self.args)
    }
}

impl fmt::Debug for LazyGettext {
    /// `__repr__`: show for the debugger.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let args = Value::Object(vals! {
            "_module": self.module.clone(),
            "_default_lang": self.default_lang.clone(),
            "_args": self.args.clone(),
        });
        write!(
            f,
            "_lt({}, **{})",
            Value::from(self.source.as_str()).py_repr(),
            args.py_repr()
        )
    }
}

impl fmt::Display for LazyGettext {
    /// `__str__`: translate.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let translated = self
            ._translate("")
            .unwrap_or_else(|e| panic!("LazyGettext translation failed: {e}"));
        f.write_str(&translated)
    }
}

impl PartialEq for LazyGettext {
    /// `__eq__` (Python's `__hash__` and `__lt__` raise `NotImplementedError`:
    /// the type is not hashable nor ordered).
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
            && self.args.py_eq(&other.args)
            && self.module == other.module
            && self.default_lang == other.default_lang
    }
}

impl Eq for LazyGettext {}

impl Add<String> for LazyGettext {
    /// `__add__(self, other: str)`.
    type Output = String;
    fn add(self, other: String) -> String {
        self._translate("")
            .unwrap_or_else(|e| panic!("LazyGettext translation failed: {e}"))
            + other.as_str()
    }
}

impl Add<&str> for LazyGettext {
    /// `__add__(self, other: str)`.
    type Output = String;
    fn add(self, other: &str) -> String {
        self._translate("")
            .unwrap_or_else(|e| panic!("LazyGettext translation failed: {e}"))
            + other
    }
}

impl Add<LazyGettext> for LazyGettext {
    /// `__add__(self, other: LazyGettext)`.
    type Output = String;
    fn add(self, other: LazyGettext) -> String {
        self._translate("")
            .unwrap_or_else(|e| panic!("LazyGettext translation failed: {e}"))
            + other
                ._translate("")
                .unwrap_or_else(|e| panic!("LazyGettext translation failed: {e}"))
                .as_str()
    }
}

// Python's `__radd__` (`str + LazyGettext`) has no Rust equivalent that does
// not pollute `String`: an `impl Add<LazyGettext> for String` breaks every
// `String + &string` expression in the workspace (inference cannot pick
// between the two candidate `Add` impls). A `str`/`String` on the left must
// be spelled out, e.g. `format!("{prefix}{}", lazy._translate("").unwrap())`.

/// `LazyTranslate` (translate.py:1228): lazy translation template.
///
/// Usage:
///
/// ```text
/// _lt = LazyTranslate(__name__)
/// MYSTR = _lt('Translate X')
/// ```
///
/// You may specify a `default_lang` to fallback to a given language on error.
#[derive(Debug, Clone)]
pub struct LazyTranslate {
    /// The translation module, resolved (`module`).
    pub module: String,
    /// The language to fall back to on error (`default_lang`).
    pub default_lang: String,
}

impl LazyTranslate {
    /// `LazyTranslate(module, *, default_lang='')`.
    ///
    /// The Python resolves an empty `module` from the calling frame
    /// (`get_translated_module(module or 2)`); the port requires the module
    /// name explicitly.
    pub fn new(module: &str, default_lang: &str) -> LazyTranslate {
        if module.is_empty() {
            todo!(
                "TODO(port): translate.py:1243 needs get_translated_module(<stack level>) \
                 (stack introspection); pass the module name explicitly"
            )
        }
        let module = get_translated_module(module);
        // set the default lang to en_US for lazy translations in the base module
        let default_lang = if default_lang.is_empty() {
            if module == "base" {
                "en_US".to_string()
            } else {
                String::new()
            }
        } else {
            default_lang.to_string()
        };
        LazyTranslate { module, default_lang }
    }

    /// `__call__(self, source, *args, **kwargs)`: build the lazy term.
    pub fn call(&self, source: &str, args: Value) -> LazyGettext {
        LazyGettext::new(source, args, &self.module, &self.default_lang)
    }
}

/// The module-level alias right at the Python file boundary (`_lt =
/// LazyGettext`); the module/language come from the calling frame in Python
/// and must be passed explicitly here.
pub fn _lt(source: &str, args: Value, module: &str, default_lang: &str) -> LazyGettext {
    LazyGettext::new(source, args, module, default_lang)
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_get_translated_module() {
        assert_eq!(get_translated_module("sale"), "sale");
        assert_eq!(get_translated_module("odoo.addons.sale.models.order"), "sale");
        assert_eq!(get_translated_module("odoo.addons.sale"), "sale");
        assert_eq!(get_translated_module("odoo.addons."), "");
        assert_eq!(get_translated_module("base"), "base");
        assert_eq!(get_translated_module(""), "base");
        assert_eq!(get_translated_module("odoo.tools.translate"), "base");
    }

    #[test]
    fn test_get_translation_en_us() {
        // en_US: the source is returned as-is
        assert_eq!(
            get_translation("sale", "en_US", "Hello", &Value::Null).unwrap(),
            "Hello"
        );
        // no args: skip formatting
        assert_eq!(
            get_translation("sale", "en_US", "Hello %s", &Value::Null).unwrap(),
            "Hello %s"
        );
    }

    #[test]
    fn test_get_translation_args_checks() {
        // missing language / module
        assert!(get_translation("", "fr_FR", "Hello", &Value::Null).is_err());
        assert!(get_translation("sale", "", "Hello", &Value::Null).is_err());
    }

    #[test]
    fn test_py_percent_format_tuple() {
        assert_eq!(
            py_percent_format("Hello %s!", &Value::Tuple(vec![Value::from("World")])).unwrap(),
            "Hello World!"
        );
        assert_eq!(
            py_percent_format("%s and %s", &v!([1, 2])).unwrap(),
            "1 and 2"
        );
        assert_eq!(py_percent_format("100%% %s", &v!(["x"])).unwrap(), "100% x");
        assert_eq!(py_percent_format("%d items", &v!([3])).unwrap(), "3 items");
        assert_eq!(py_percent_format("%.2f", &v!([1.5])).unwrap(), "1.50");
        assert_eq!(py_percent_format("%10s|", &v!(["x"])).unwrap(), "         x|");
        assert_eq!(py_percent_format("%-10s|", &v!(["x"])).unwrap(), "x         |");
        assert_eq!(py_percent_format("%r", &v!(["x"])).unwrap(), "'x'");
        // errors
        assert!(py_percent_format("%s", &Value::Tuple(vec![])).is_err());
        assert!(py_percent_format("%d", &v!(["x"])).is_err());
        assert!(py_percent_format("%y", &v!([1])).is_err());
        assert!(py_percent_format("%s %s", &v!([1])).is_err());
        assert!(py_percent_format("%s", &v!([1, 2])).is_err());
    }

    #[test]
    fn test_py_percent_format_dict() {
        assert_eq!(
            py_percent_format("Hello %(name)s!", &v!({"name": "World"})).unwrap(),
            "Hello World!"
        );
        // a bare conversion with a mapping argument formats the mapping
        assert_eq!(py_percent_format("%s", &v!({"a": 1})).unwrap(), "{'a': 1}");
        assert!(py_percent_format("%(missing)s", &v!({"a": 1})).is_err());
        assert!(py_percent_format("%s", &Value::Null).is_err());
    }

    #[test]
    fn test_get_cr_and_uid() {
        // no candidates
        assert!(_get_cr(None, None, None, None).is_none());
        assert_eq!(_get_uid(None, None, None), None);
        // order matters
        let v = Value::Int(7);
        assert_eq!(_get_uid(Some(1), Some(&v), Some(2)), Some(1));
        assert_eq!(_get_uid(None, Some(&v), Some(2)), Some(7));
        assert_eq!(_get_uid(None, None, Some(2)), Some(2));
        assert_eq!(_get_uid(None, None, Some(0)), None);
        // a non-integer user is ignored
        assert_eq!(_get_uid(None, Some(&Value::from("user")), None), None);
    }

    #[test]
    fn test_get_lang_context() {
        let mut context = Object::new();
        context.insert("lang".to_string(), Value::from("fr_FR"));
        assert_eq!(
            futures::executor::block_on(_get_lang(Some(&context), None, None, None, None, "")),
            "fr_FR"
        );
        let kwargs = vals! {"context": context.clone()};
        assert_eq!(
            futures::executor::block_on(_get_lang(None, Some(&kwargs), None, None, None, "")),
            "fr_FR"
        );
        // falsy lang values fall through
        let mut context = Object::new();
        context.insert("lang".to_string(), Value::Null);
        assert_eq!(
            futures::executor::block_on(_get_lang(Some(&context), None, None, None, None, "en_US")),
            "en_US"
        );
        // give up
        assert_eq!(
            futures::executor::block_on(_get_lang(None, None, None, None, None, "")),
            ""
        );
    }

    #[test]
    fn test_get_translation_source() {
        // en_US short-circuits the module
        assert_eq!(
            _get_translation_source("sale", "en_US", ""),
            ("sale".to_string(), "en_US".to_string())
        );
        assert_eq!(
            _get_translation_source("", "en_US", ""),
            ("base".to_string(), "en_US".to_string())
        );
        // explicit module/lang pass through
        assert_eq!(
            _get_translation_source("odoo.addons.sale", "fr_FR", ""),
            ("sale".to_string(), "fr_FR".to_string())
        );
        // default_lang fills an empty lang
        assert_eq!(
            _get_translation_source("sale", "", "en_US"),
            ("sale".to_string(), "en_US".to_string())
        );
    }

    #[test]
    fn test_lazy_translate_and_gettext() {
        let lt = LazyTranslate::new("sale", "");
        assert_eq!(lt.default_lang, "");
        let base_lt = LazyTranslate::new("base", "");
        assert_eq!(base_lt.default_lang, "en_US");

        let lazy = lt.call("User", Value::Null);
        assert_eq!(
            format!("{lazy:?}"),
            "_lt('User', **{'_module': 'sale', '_default_lang': '', '_args': None})"
        );
        // en_US translation is the source itself
        assert_eq!(lazy._translate("en_US").unwrap(), "User");

        // equality
        let other = lt.call("User", Value::Null);
        assert_eq!(lazy, other);
        let different = lt.call("Group", Value::Null);
        assert_ne!(lazy, different);

        // __str__ and the concatenations resolve the language like the Python:
        // an explicit lang, or the default_lang — the base module defaults to
        // en_US (a sale-module term without lang would need the calling frame)
        let base_lazy = base_lt.call("User", Value::Null);
        assert_eq!(base_lazy.to_string(), "User");
        assert_eq!(base_lazy.clone() + "s", "Users");
        // `str + LazyGettext` (Python `__radd__`) has no `Add` impl on
        // `String` (it would break every `String + &str` in the workspace);
        // the explicit spelling
        let prefix = "Mr. ".to_string()
            + base_lazy
                .clone()
                ._translate("")
                .unwrap_or_else(|e| panic!("LazyGettext translation failed: {e}"))
                .as_str();
        assert_eq!(prefix, "Mr. User");
        assert_eq!(base_lazy.clone() + base_lt.call("X", Value::Null), "UserX");
    }

    #[test]
    fn test_lazy_gettext_with_args() {
        let lt = LazyTranslate::new("sale", "");
        let lazy = lt.call("Hello %s", Value::Tuple(vec![Value::from("World")]));
        assert_eq!(lazy._translate("en_US").unwrap(), "Hello World");
        let lazy = lt.call("Hello %(name)s", vals! {"name": "World"}.into());
        assert_eq!(lazy._translate("en_US").unwrap(), "Hello World");
    }
}
