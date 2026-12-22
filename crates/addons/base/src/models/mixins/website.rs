//! Port of `odoo/addons/base/models/website.py` (unit base-mixins).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_orm::model_classes::{magic_base_fields, magic_log_access_fields};
use odoo_orm::models_cached::{set_cached_spec, CachedSpec};

/// `website` (a `models.CachedModel`): the websites of the database.
///
/// `ir.http:_match` is called by `ir.http:_serve_db` at a time when the
/// environment hasn't been completely initialized (i.e. before the method
/// `ir.http:_authenticate` is called by `ir.http:_serve_ir_http`), and its
/// context language hasn't been checked against activated languages yet.
///
/// Inside `ir.http:_match`, the http_routing module is trying to retrieve the
/// default language via `_get_default_lang`, which is overridden by the
/// website module and accesses `website.default_lang_id`.
///
/// Here, we cache the needed fields only to avoid prefetching any
/// translatable field, such as `contact_us_link_url` by website_sale, as
/// translating to an invalid language would result in an error.
pub struct Website;

impl ModelDef for Website {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        // `_clear_cache_name = 'default'` -- the port's cached-model machinery
        // only carries the base `'stable'` name (see the status file)
        ModelMeta::new("website")
            .description("Website")
            .order("sequence, id")
            // `models.Constraint` derives its name from the attribute name
            .sql_constraint(SqlConstraint::new(
                "domain_unique",
                "unique(domain)",
                "Website Domain should be unique.",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Website Name").required(true),
            FieldDef::integer("sequence").default(v!(10)),
            // TODO to rename user_id into public_user_id
            FieldDef::many2one("user_id", "res.users").string("Public User").required(true),
            FieldDef::many2one("company_id", "res.company")
                .string("Company")
                .default("_default_company_id")
                .required(true),
            FieldDef::char("domain").string("Website Domain").help("E.g. https://www.mydomain.com"),
            FieldDef::char("domain_punycode")
                .string("Punycode Domain")
                .compute("_compute_domain_punycode")
                .store(true)
                .readonly(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        let mut methods = vec![
            // the derived implementations first: the website `_cached_data`
            // overrides the CachedModel one and falls back on it with super()
            Method::new("_cached_data", _cached_data)
                // @api.ormcache(cache='default') -- overridden to use cache
                // 'default' instead of 'stable'
                .ormcache("default", &[]),
            Method::new("_cached_data_fields", _cached_data_fields),
        ];
        // the methods `models.CachedModel` adds (models_cached.py:49-108)
        methods.extend(odoo_orm::models_cached::cached_model_methods());
        methods.push(Method::new("_compute_domain_punycode", _compute_domain_punycode).depends(&["domain"]));
        methods.push(Method::new("_default_company_id", _default_company_id).model());
        methods
    }
}

/// The `_cached_data_fields` rule (website.py:25-32): every prefetchable
/// field without groups, except `id`.
pub fn cached_data_fields_of<'a>(fields: impl ExactSizeIterator<Item = &'a FieldDef>) -> Vec<String> {
    fields
        .filter(|f| f.name != "id" && f.prefetch != Some(false) && f.groups.is_none())
        .map(|f| f.name.clone())
        .collect()
}

/// The parameter defaults the registry composition applies to a field before
/// `setup_attrs` (the store default of plain vs computed/related fields); the
/// `prefetch` derivation needs them.
fn apply_field_defaults(field: &mut FieldDef) {
    if field.store.is_none() {
        field.store = Some(field.compute.is_none() && field.related.is_none());
    }
}

/// The fields of the composed model: the base magic fields, the log-access
/// fields and the website fields, with the composition defaults applied.
fn website_composed_fields() -> Vec<FieldDef> {
    let mut fields = magic_base_fields();
    fields.extend(magic_log_access_fields());
    fields.extend(Website.fields());
    for field in &mut fields {
        apply_field_defaults(field);
        field.setup_attrs("website", &field.name.clone());
    }
    fields
}

/// The `CachedSpec` of the model: Python computes `_cached_data_fields` as a
/// property of the composed class (every prefetchable field without groups);
/// the port computes the same list over the base + log + website fields.
fn website_cached_spec() -> CachedSpec {
    CachedSpec {
        cached_data_domain: v!([]),
        cached_data_fields: cached_data_fields_of(website_composed_fields().iter()),
    }
}

odoo_orm::method! {
    /// `_cached_data(self)` (`@api.ormcache(cache='default')`): method is
    /// overridden to use cache 'default' instead of 'stable'; hack: retrieve
    /// the original method to skip the ormcache wrapper (website.py:35) --
    /// calling `super()` runs the base implementation without its own
    /// ormcache wrapper, exactly like Python's `.__cache__.method(self)`.
    async fn _cached_data(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        cx.call_super(recs, args, kwargs).await
    }
}

odoo_orm::method! {
    /// `_cached_data_fields` (a `@property` in Python, website.py:25): the
    /// names of the fields `_cached_data` caches.
    async fn _cached_data_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(Value::from_vec(
            cached_data_fields_of(recs.class().fields.values()).iter().map(|name| Value::from(name.as_str())),
        )))
    }
}

odoo_orm::method! {
    /// `_default_company_id(self)` (`default=lambda self: self.env.company`).
    async fn _default_company_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let company = recs.env().company().await?;
        let id = match company.id() {
            Ok(id) => id.to_value(),
            // an empty recordset reads as False in Python
            Err(_) => null,
        };
        Ok(Ret::Value(id))
    }
}

/// `urlparse(website_domain).hostname or ''` -- a small port of
/// `urllib.parse.urlsplit().hostname`: the scheme must be followed by `//`
/// for an authority to exist; the host is lowercased, and userinfo and port
/// are stripped. `''` when there is no hostname (Python's `None`).
pub fn urlparse_hostname(url: &str) -> String {
    let (scheme, rest) = split_scheme(url);
    if scheme.is_empty() {
        return String::new();
    }
    let Some(rest) = rest.strip_prefix("//") else {
        return String::new();
    };
    let netloc = match rest.find(['/', '?', '#']) {
        Some(pos) => &rest[..pos],
        None => rest,
    };
    if netloc.is_empty() {
        return String::new();
    }
    // strip the userinfo
    let host_port = match netloc.rfind('@') {
        Some(pos) => &netloc[pos + 1..],
        None => netloc,
    };
    // strip the IPv6 brackets or the port
    let host = if let Some(stripped) = host_port.strip_prefix('[') {
        match stripped.find(']') {
            Some(pos) => &stripped[..pos],
            None => host_port,
        }
    } else {
        match host_port.rfind(':') {
            Some(pos) if pos > 0 && host_port[pos + 1..].chars().all(|c| c.is_ascii_digit()) => &host_port[..pos],
            _ => host_port,
        }
    };
    host.to_lowercase()
}

/// The `scheme:` prefix of an URL (the RFC 3986 scheme charset, first letter
/// alphabetic); `(scheme, rest)`. Python's `urlsplit` reads
/// `'mydomain.com:8069'` as scheme `'mydomain.com'` with no authority.
pub(super) fn split_scheme(url: &str) -> (String, &str) {
    if let Some(pos) = url.find(':') {
        let scheme = &url[..pos];
        let mut chars = scheme.chars();
        let valid = match chars.next() {
            Some(first) => {
                first.is_ascii_alphabetic()
                    && chars.all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.')
            }
            None => false,
        };
        if valid {
            return (scheme.to_ascii_lowercase(), &url[pos + 1..]);
        }
    }
    (String::new(), url)
}

/// RFC 3492 punycode encoding (`encodings.punycode.punycode_encode`).
fn punycode_encode(input: &str) -> Option<String> {
    const BASE: u32 = 36;
    const TMIN: u32 = 1;
    const TMAX: u32 = 26;
    const SKEW: u32 = 38;
    const DAMP: u32 = 700;
    const INITIAL_BIAS: u32 = 72;
    const INITIAL_N: u32 = 0x80;

    fn digit(d: u32) -> char {
        let byte = if d < 26 { b'a' + d as u8 } else { b'0' + (d - 26) as u8 };
        byte as char
    }
    fn adapt(mut delta: u32, num_points: u32, first_time: bool) -> u32 {
        delta /= if first_time { DAMP } else { 2 };
        delta += delta / num_points;
        let mut k = 0;
        while delta > ((BASE - TMIN) * TMAX) / 2 {
            delta /= BASE - TMIN;
            k += BASE;
        }
        k + (((BASE - TMIN + 1) * delta) / (delta + SKEW))
    }

    let chars: Vec<char> = input.chars().collect();
    let mut output: String = chars.iter().filter(|c| c.is_ascii()).collect();
    let basic_count = output.chars().count() as u32;
    if basic_count > 0 {
        output.push('-');
    }
    let mut n = INITIAL_N;
    let mut delta: u32 = 0;
    let mut bias = INITIAL_BIAS;
    let mut handled = basic_count;
    while handled < chars.len() as u32 {
        // the smallest code point >= n not handled yet
        let m = chars.iter().map(|c| *c as u32).filter(|cp| *cp >= n).min()?;
        delta = delta.checked_add((m - n).checked_mul(handled + 1)?)?;
        n = m;
        for c in &chars {
            let cp = *c as u32;
            if cp < n {
                delta = delta.checked_add(1)?;
            }
            if cp == n {
                let mut q = delta;
                let mut k = BASE;
                loop {
                    let t = if k <= bias {
                        TMIN
                    } else if k >= bias + TMAX {
                        TMAX
                    } else {
                        k - bias
                    };
                    if q < t {
                        break;
                    }
                    output.push(digit(t + (q - t) % (BASE - t)));
                    q = (q - t) / (BASE - t);
                    k += BASE;
                }
                output.push(digit(q));
                bias = adapt(delta, handled + 1, handled == basic_count);
                delta = 0;
                handled += 1;
            }
        }
        delta += 1;
        n += 1;
    }
    Some(output)
}

/// `hostname.encode('idna')` (a port of `encodings.idna.encode`): each label
/// is kept as is when ASCII (length-checked), else lowercased (the nameprep
/// part that matters for domains) and punycoded with the `xn--` prefix. An
/// empty hostname encodes to an empty string. The Python `UnicodeError`s
/// (empty label, label too long) become internal errors.
pub fn idna_encode(hostname: &str) -> OdooResult<String> {
    if hostname.is_empty() {
        return Ok(String::new());
    }
    let mut labels = Vec::new();
    for label in hostname.split('.') {
        if label.is_empty() {
            // UnicodeError: label empty
            return Err(OdooError::internal("label empty or too long"));
        }
        if label.is_ascii() {
            // UnicodeError: label too long
            if label.len() > 63 {
                return Err(OdooError::internal("label empty or too long"));
            }
            labels.push(label.to_string());
        } else {
            let lowered = label.to_lowercase();
            let encoded = punycode_encode(&lowered)
                .ok_or_else(|| OdooError::internal(format!("could not punycode label {label:?}")))?;
            let encoded = format!("xn--{encoded}");
            if encoded.len() > 63 {
                return Err(OdooError::internal("label empty or too long"));
            }
            labels.push(encoded);
        }
    }
    Ok(labels.join("."))
}

odoo_orm::method! {
    /// `_compute_domain_punycode(self)`: compute the punycode (ASCII-safe)
    /// version of the domain (website.py:57).
    async fn _compute_domain_punycode(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for website in recs.iter() {
            let domain = website.get("domain").await?;
            let website_domain = domain.as_str().unwrap_or("").to_string();
            // Python: `urlparse(website_domain).hostname or ''`
            let hostname = urlparse_hostname(&website_domain);
            match idna_encode(&hostname) {
                Ok(punycode_hostname) => {
                    website.set("domain_punycode", website_domain.replace(&hostname, &punycode_hostname)).await?;
                }
                // Python catches UnicodeError and keeps the domain
                Err(_) => {
                    website.set("domain_punycode", website_domain).await?;
                }
            }
        }
        Ok(Ret::None)
    }
}

/// The classes of this Python file, for `mixins::defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    // The port's cached-model machinery reads the `_cached_data_domain` /
    // `_cached_data_fields` of a model from this registry (the stand-in for
    // the Python class attributes); register the website spec once, computed
    // like the Python property would.
    set_cached_spec("website", website_cached_spec());
    vec![Arc::new(Website)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `urlparse(...).hostname` ground truths checked against Python
    /// (`urllib.parse`): the host is lowercased; no `//` authority → no
    /// hostname.
    #[test]
    fn test_urlparse_hostname() {
        assert_eq!(urlparse_hostname("https://www.mydomain.com"), "www.mydomain.com");
        assert_eq!(urlparse_hostname("www.mydomain.com"), "");
        assert_eq!(urlparse_hostname(""), "");
        assert_eq!(urlparse_hostname("https://WWW.Example.COM/path"), "www.example.com");
        assert_eq!(urlparse_hostname("http://user:pw@Host.COM:8069/x"), "host.com");
        assert_eq!(urlparse_hostname("https://中国.icom.museum"), "中国.icom.museum");
        assert_eq!(urlparse_hostname("mydomain.com:8069"), "");
        assert_eq!(urlparse_hostname("https://xn--fiqs8s.icom.museum"), "xn--fiqs8s.icom.museum");
    }

    /// `hostname.encode('idna')` ground truths checked against Python:
    /// ASCII labels keep their case, non-ASCII labels are punycoded.
    #[test]
    fn test_idna_encode() {
        assert_eq!(idna_encode("www.example.com").unwrap(), "www.example.com");
        assert_eq!(idna_encode("WWW.Example.COM").unwrap(), "WWW.Example.COM");
        assert_eq!(idna_encode("a.b").unwrap(), "a.b");
        assert_eq!(idna_encode("abc").unwrap(), "abc");
        assert_eq!(idna_encode("").unwrap(), "");
        assert_eq!(idna_encode("中国.icom.museum").unwrap(), "xn--fiqs8s.icom.museum");
        assert_eq!(idna_encode("bücher.example").unwrap(), "xn--bcher-kva.example");
        assert_eq!(idna_encode("münchen.de").unwrap(), "xn--mnchen-3ya.de");
        // Python raises UnicodeError ("label empty") for empty labels
        assert!(idna_encode("a..b").is_err());
    }

    /// The punycode encoder against the RFC 3492 / Python vectors.
    #[test]
    fn test_punycode_encode() {
        assert_eq!(punycode_encode("中国").unwrap(), "fiqs8s");
        assert_eq!(punycode_encode("bücher").unwrap(), "bcher-kva");
        assert_eq!(punycode_encode("münchen").unwrap(), "mnchen-3ya");
    }

    /// The `_compute_domain_punycode` replacements, checked against the
    /// Python computation.
    #[test]
    fn test_punycode_domains() {
        for (domain, expected) in [
            ("https://www.mydomain.com", "https://www.mydomain.com"),
            ("https://中国.icom.museum", "https://xn--fiqs8s.icom.museum"),
            ("https://bücher.example", "https://xn--bcher-kva.example"),
        ] {
            let hostname = urlparse_hostname(domain);
            let punycode_hostname = idna_encode(&hostname).unwrap_or_else(|_| hostname.clone());
            assert_eq!(domain.replace(&hostname, &punycode_hostname), expected, "domain {domain}");
        }
    }

    /// The `_cached_data_fields` rule (website.py:25-32): prefetchable fields
    /// without groups, except `id` -- over composed fields (the store/prefetch
    /// derivations applied).
    #[test]
    fn test_cached_data_fields_rule() {
        let mut fields = vec![
            FieldDef::id(),
            FieldDef::char("display_name").compute("_compute_display_name"),
            FieldDef::char("name"),
            FieldDef::integer("sequence").prefetch(false),
            FieldDef::char("secret").groups("base.group_system"),
            FieldDef::many2one("user_id", "res.users"),
        ];
        for field in &mut fields {
            apply_field_defaults(field);
            field.setup_attrs("x", &field.name.clone());
        }
        let names = cached_data_fields_of(fields.iter());
        // `display_name` is excluded (non-stored computed field), `sequence`
        // (prefetch=False) and `secret` (groups) explicitly are
        assert_eq!(names, vec!["name".to_string(), "user_id".to_string()]);
    }

    /// The registered spec and the field declarations of the model.
    #[test]
    fn test_spec_and_fields() {
        let spec = website_cached_spec();
        // the id is not cached, the non-stored display_name is not either
        assert!(!spec.cached_data_fields.contains(&"id".to_string()));
        assert!(!spec.cached_data_fields.contains(&"display_name".to_string()));
        for name in [
            "name", "sequence", "user_id", "company_id", "domain", "domain_punycode", "create_uid", "create_date",
            "write_uid", "write_date",
        ] {
            assert!(spec.cached_data_fields.contains(&name.to_string()), "field {name} cached");
        }

        let meta = Website.meta();
        assert_eq!(meta.name.as_deref(), Some("website"));
        assert_eq!(meta.order.as_deref(), Some("sequence, id"));
        assert_eq!(meta.sql_constraints[0].name, "domain_unique");
        assert_eq!(meta.sql_constraints[0].definition, "unique(domain)");

        let fields = Website.fields();
        let company_id = fields.iter().find(|f| f.name == "company_id").unwrap();
        assert_eq!(company_id.default.as_ref().and_then(|d| d.as_name()), Some("_default_company_id"));
        let punycode = fields.iter().find(|f| f.name == "domain_punycode").unwrap();
        assert_eq!(punycode.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_domain_punycode"));
        assert_eq!(punycode.store, Some(true));

        // the CachedModel methods are registered (most derived first)
        let methods = Website.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names.first(), Some(&"_cached_data"));
        assert!(names.contains(&"get_all"));
        assert!(names.contains(&"exists"));
        let cached = methods.iter().find(|m| m.name == "_cached_data").unwrap();
        assert_eq!(cached.flags.ormcache.as_ref().map(|c| c.cache_name.as_str()), Some("default"));
    }
}
