//! Port of `odoo/addons/base/models/avatar_mixin.py` (unit base-mixins).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::model_class::ModelMeta;

use odoo_tools::binary::{BinaryBytes, BinaryValue};

use super::ir_binary::database_secret;

/// `AvatarMixin._avatar_name_field`: the field the initials and the color seed
/// come from.
pub const AVATAR_NAME_FIELD: &str = "name";

/// The background colors (`COLOR_XL[]` in core/colors/colors.js).
pub static AVATAR_BG_COLORS: [&str; 32] = [
    "#4EA7F2", "#3188E6", "#056BD9", "#155193", "#A76DBC", "#7F4295", "#6D2387", "#4F1565",
    "#EA6175", "#CE4257", "#982738", "#791B29", "#43C5B1", "#00A78D", "#0E8270", "#105F53",
    "#F4A261", "#F48935", "#BE5D10", "#7D380D", "#8481DD", "#5752D1", "#3A3580", "#26235F",
    "#A4A8B6", "#7E8290", "#545B70", "#3F4250", "#FFD86D", "#FFBC2C", "#C08A16", "#936A12",
];

/// `int(hashed_seed, 16) % len(AVATAR_BG_COLORS)`: Python's sha512 digest is
/// 128 hexadecimal digits (512 bits, a big integer). The value modulo 32 is
/// computed by folding the digits -- `(a * 16 + d) % m` -- which is exact and
/// needs no big integers.
pub fn color_index_from_digest(digest_hex: &str) -> usize {
    let mut rem: u64 = 0;
    for c in digest_hex.chars() {
        let digit =
            c.to_digit(16).unwrap_or_else(|| panic!("invalid hex digit {c:?} in digest")) as u64;
        rem = (rem * 16 + digit) % AVATAR_BG_COLORS.len() as u64;
    }
    rem as usize
}

/// `get_random_ui_color_from_seed(seed)`: the seed-stable UI color of an
/// avatar background.
pub fn get_random_ui_color_from_seed(seed: &str) -> &'static str {
    // Python: `hashed_seed = sha512(seed.encode()).hexdigest()`
    let _ = seed;
    todo!("TODO(port): avatar_mixin.py:10 needs hashlib.sha512 (add the sha2 crate to the base crate dependencies); the selection itself is `color_index_from_digest`")
}

/// `generate_text_avatar_svg(text, seed)`: build an SVG avatar showing ``text``
/// over a ``seed``-stable UI color.
///
/// :param text: the short text (initials or number) drawn on the avatar.
/// :param seed: value the background color is derived from.
/// :returns: the SVG avatar bytes.
pub fn generate_text_avatar_svg(text: &str, seed: &str) -> BinaryBytes {
    let bgcolor = get_random_ui_color_from_seed(seed);
    let font_size = if text.chars().count() <= 1 { 104 } else { 86 };
    let text_escaped = odoo_tools::misc::html_escape(&Value::from(text));
    let svg = format!(
        concat!(
            "<?xml version='1.0' encoding='UTF-8' ?>",
            "<svg height='180' width='180' xmlns='http://www.w3.org/2000/svg'>",
            "<rect fill='{bgcolor}' height='180' width='180'/>",
            "<text fill='#ffffff' font-size='{font_size}' font-weight='bold' text-anchor='middle' x='90' y='124' font-family='sans-serif'>{text_escaped}</text>",
            "</svg>",
        ),
        bgcolor = bgcolor,
        font_size = font_size,
        text_escaped = text_escaped,
    );
    BinaryBytes::new(svg.into_bytes(), "")
}

/// `avatar.mixin` (a `models.AbstractModel`): an image mixin whose images fall
/// back on a generated SVG avatar.
pub struct AvatarMixin;

impl ModelDef for AvatarMixin {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        // `_name = 'avatar.mixin'`, `_inherit = ['image.mixin']`
        ModelMeta {
            inherit: vec!["image.mixin".to_string()],
            ..ModelMeta::new("avatar.mixin").abstract_().description("Avatar Mixin")
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // all image fields are PIL-supported
            FieldDef::image("avatar_1920").string("Avatar").compute("_compute_avatar_1920"),
            FieldDef::image("avatar_1024").string("Avatar 1024").compute("_compute_avatar_1024"),
            FieldDef::image("avatar_512").string("Avatar 512").compute("_compute_avatar_512"),
            FieldDef::image("avatar_256").string("Avatar 256").compute("_compute_avatar_256"),
            FieldDef::image("avatar_128").string("Avatar 128").compute("_compute_avatar_128"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_avatar", _compute_avatar),
            // `@api.depends(lambda self: [self._avatar_name_field, 'image_...'])`
            // -- the lambda is resolved for the class default
            // `_avatar_name_field = "name"`.
            Method::new("_compute_avatar_1920", _compute_avatar_1920).depends(&["name", "image_1920"]),
            Method::new("_compute_avatar_1024", _compute_avatar_1024).depends(&["name", "image_1024"]),
            Method::new("_compute_avatar_512", _compute_avatar_512).depends(&["name", "image_512"]),
            Method::new("_compute_avatar_256", _compute_avatar_256).depends(&["name", "image_256"]),
            Method::new("_compute_avatar_128", _compute_avatar_128).depends(&["name", "image_128"]),
            Method::new("_avatar_generate_svg", _avatar_generate_svg).private(),
            Method::new("_avatar_get_placeholder_path", _avatar_get_placeholder_path).private(),
            Method::new("_avatar_get_placeholder", _avatar_get_placeholder).private(),
            Method::new("_get_avatar_128_access_token", _get_avatar_128_access_token),
        ]
    }
}

odoo_orm::method! {
    /// `_compute_avatar(self, avatar_field, image_field)`: the avatar of each
    /// record -- its image, or a generated SVG, or the placeholder.
    async fn _compute_avatar(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let avatar_field: String = p.opt("avatar_field")?
            .ok_or_else(|| OdooError::internal("_compute_avatar: missing required argument 'avatar_field'"))?;
        let image_field: String = p.opt("image_field")?
            .ok_or_else(|| OdooError::internal("_compute_avatar: missing required argument 'image_field'"))?;
        p.done()?;
        for record in recs.iter() {
            let mut avatar = record.get(&image_field).await?;
            if !avatar.is_truthy() {
                // Python: `if record.id and record[record._avatar_name_field]`
                let has_id = record.ids().first().map(Id::is_truthy).unwrap_or(false);
                let has_name = record.get(AVATAR_NAME_FIELD).await?.is_truthy();
                avatar = if has_id && has_name {
                    match record.call("_avatar_generate_svg", &[], &Object::new()).await? {
                        Ret::Value(value) => value,
                        _ => null,
                    }
                } else {
                    match record.call("_avatar_get_placeholder", &[], &Object::new()).await? {
                        Ret::Value(value) => value,
                        _ => null,
                    }
                };
            }
            record.set(&avatar_field, avatar).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_avatar_1920(self)` (avatar_mixin.py:60).
    async fn _compute_avatar_1920(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.call("_compute_avatar", &[v!("avatar_1920"), v!("image_1920")], &Object::new()).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_avatar_1024(self)` (avatar_mixin.py:64).
    async fn _compute_avatar_1024(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.call("_compute_avatar", &[v!("avatar_1024"), v!("image_1024")], &Object::new()).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_avatar_512(self)` (avatar_mixin.py:68).
    async fn _compute_avatar_512(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.call("_compute_avatar", &[v!("avatar_512"), v!("image_512")], &Object::new()).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_avatar_256(self)` (avatar_mixin.py:72).
    async fn _compute_avatar_256(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.call("_compute_avatar", &[v!("avatar_256"), v!("image_256")], &Object::new()).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_avatar_128(self)` (avatar_mixin.py:76).
    async fn _compute_avatar_128(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.call("_compute_avatar", &[v!("avatar_128"), v!("image_128")], &Object::new()).await?;
        Ok(Ret::None)
    }
}

/// `str(float)` in the seed: Python's `.timestamp()` yields a float, whose
/// `str()` keeps a decimal point (`1447286400.0`).
fn timestamp_str(dt: chrono::NaiveDateTime) -> String {
    // Python's `.timestamp()` of a naive datetime reads it as local time
    let local = dt.and_local_timezone(chrono::Local).earliest();
    match local {
        Some(local) => {
            let secs = local.timestamp();
            let micros = local.timestamp_subsec_micros();
            odoo::value::py_float_repr(secs as f64 + micros as f64 / 1e6)
        }
        // no local time for this instant (DST gap): fall back on UTC, the
        // nearest unambiguous reading of a naive datetime
        None => odoo::value::py_float_repr(dt.and_utc().timestamp() as f64),
    }
}

odoo_orm::method! {
    /// `_avatar_generate_svg(self)`: the SVG avatar of the record -- the first
    /// letter of its name over a color derived from the name and its creation
    /// date (avatar_mixin.py:79).
    async fn _avatar_generate_svg(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let name = recs.get(AVATAR_NAME_FIELD).await?;
        let name_str = name.as_str().unwrap_or_default();
        // Python: `html_escape(self[self._avatar_name_field][0].upper())`
        let first_char = name_str.chars().next().unwrap_or('\u{0}').to_uppercase().next().unwrap_or('\u{0}');
        let initial = odoo_tools::misc::html_escape(&Value::from(first_char.to_string()));
        // `self.create_date.timestamp() if self.create_date else ""`
        let create_date = recs.get("create_date").await?;
        let seed = match create_date.as_datetime() {
            Some(create_date) => format!("{}{}", name_str, timestamp_str(create_date)),
            None => name_str.to_string(),
        };
        let bgcolor = get_random_ui_color_from_seed(&seed);
        let svg = format!(
            concat!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\" ?>",
                "<svg height=\"180\" width=\"180\" xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\">",
                "<rect fill=\"{bgcolor}\" height=\"180\" width=\"180\"/>",
                "<text fill=\"#ffffff\" font-size=\"96\" text-anchor=\"middle\" x=\"90\" y=\"125\" font-family=\"sans-serif\">{initial}</text>",
                "</svg>",
            ),
            bgcolor = bgcolor,
            initial = initial,
        );
        let avatar = BinaryBytes::new(svg.into_bytes(), &format!("avatar_{initial}.svg"));
        // the port's `Value` carries the bytes only: the BinaryBytes filename
        // (`avatar_{initial}.svg`) is dropped on the conversion
        Ok(Ret::Value(Value::binary(avatar.to_bytes().to_vec())))
    }
}

odoo_orm::method! {
    /// `_avatar_get_placeholder_path(self)`: the resource path of the
    /// placeholder image (avatar_mixin.py:90).
    async fn _avatar_get_placeholder_path(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(v!("base/static/img/avatar_grey.png")))
    }
}

odoo_orm::method! {
    /// `_avatar_get_placeholder(self)`: the placeholder image bytes
    /// (avatar_mixin.py:93).
    async fn _avatar_get_placeholder(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let ret = recs.call("_avatar_get_placeholder_path", &[], &Object::new()).await?;
        let Ret::Value(path) = ret else {
            return Err(OdooError::internal("_avatar_get_placeholder_path did not return a value"));
        };
        let path = path.as_str().unwrap_or_default().to_string();
        let mut file = odoo_tools::misc::file_open(&path, "rb", &[], &[])?;
        let mut data = Vec::new();
        std::io::Read::read_to_end(&mut file, &mut data)
            .map_err(|e| OdooError::internal(format!("could not read {path}: {e}")))?;
        // the BinaryBytes filename (`avatar.svg`) is dropped on the conversion
        let placeholder = BinaryBytes::new(data, "avatar.svg");
        Ok(Ret::Value(Value::binary(placeholder.to_bytes().to_vec())))
    }
}

odoo_orm::method! {
    /// `_get_avatar_128_access_token(self)`: return a scoped access token for
    /// the `avatar_128` field. The token can be used with
    /// `ir_binary._find_record` to bypass access rights (avatar_mixin.py:97).
    async fn _get_avatar_128_access_token(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let record_id = recs.int_ids()?[0];
        let secret = database_secret(recs).await?;
        let token = odoo_tools::misc::limited_field_access_token(
            recs.model_name(),
            record_id,
            "avatar_128",
            None,
            "binary",
            secret.as_bytes(),
        )?;
        Ok(Ret::Value(Value::from(token)))
    }
}

/// The classes of this Python file, for `mixins::defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(AvatarMixin)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `color_index_from_digest` against Python's `sha512(seed).hexdigest()`
    /// values (`int(hashed_seed, 16) % 32`), including the golden vector of
    /// `base/tests/test_avatar_mixin.py::test_content_of_generated_partner_avatar`
    /// (name "Marc Demo", create_date 2015-11-12 00:00:00 UTC → seed
    /// "Marc Demo1447286400.0", expected color #4EA7F2 = index 0).
    #[test]
    fn test_color_index_from_digest() {
        // sha512('Mitchel Admin')
        assert_eq!(color_index_from_digest(
            "1df3278dd778145f3ca0af1a3cf1c7f58c0fb78a73e019cf8b7c0fe261d82f9bfde0e4d103d37c4309569f7875fd97b5893ce2cc38c6b230d0cd377768ee72f5"), 21);
        // sha512('admin')
        assert_eq!(color_index_from_digest(
            "c7ad44cbad762a5da0a452f9e854fdc1e0e7a52a38015f23f3eab1d80b931dd472634dfac71cd34ebc35d16ab7fb8a90c81f975113d6c7538dc69dd8de9077ec"), 12);
        // sha512('x')
        assert_eq!(color_index_from_digest(
            "a4abd4448c49562d828115d13a1fccea927f52b4d5459297f8b43e42da89238bc13626e43dcb38ddb082488927ec904fb42057443983e88585179d50551afe62"), 2);
        // sha512('') -- the empty digest
        assert_eq!(color_index_from_digest(
            "cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e"), 30);
        // sha512('Marc Demo1447286400.0') -- the golden vector
        assert_eq!(color_index_from_digest(
            "82015a7b50e867a4077c8b4f54add2efd52b2e236149d55ca3d075c3c04248f83e88d0812b0532f2ca0906d37e0b47fee10819d45e53f707bad43fc032e427c0"), 0);
    }

    /// The color table: `COLOR_XL[]` in core/colors/colors.js, 32 entries.
    #[test]
    fn test_avatar_bg_colors() {
        assert_eq!(AVATAR_BG_COLORS.len(), 32);
        assert_eq!(AVATAR_BG_COLORS[0], "#4EA7F2");
        assert_eq!(AVATAR_BG_COLORS[9], "#CE4257");
        assert_eq!(AVATAR_BG_COLORS[31], "#936A12");
    }

    /// The registered field and method metadata: the avatar images are
    /// computed, and the compute methods depend on the name field and the
    /// matching image field (`@api.depends(lambda self: [...])` resolved for
    /// `_avatar_name_field = "name"`).
    #[test]
    fn test_avatar_fields_and_depends() {
        let mixin = AvatarMixin;
        let fields = mixin.fields();
        let by_name: Vec<(&str, &FieldDef)> = fields.iter().map(|f| (f.name.as_str(), f)).collect();
        assert_eq!(by_name.len(), 5);
        for (name, image) in [
            ("avatar_1920", "image_1920"),
            ("avatar_1024", "image_1024"),
            ("avatar_512", "image_512"),
            ("avatar_256", "image_256"),
            ("avatar_128", "image_128"),
        ] {
            let expected_compute = format!("_compute_{name}");
            let field = by_name.iter().find(|(n, _)| *n == name).expect("avatar field").1;
            assert_eq!(
                field.compute.as_ref().and_then(|c| c.as_name()),
                Some(expected_compute.as_str()),
                "field {name}"
            );
            let methods = mixin.methods();
            let method = methods
                .iter()
                .find(|m| m.name == expected_compute.as_str())
                .expect("compute method registered");
            assert_eq!(method.flags.depends, vec![AVATAR_NAME_FIELD.to_string(), image.to_string()]);
        }
        // the mixin defines avatar.mixin and inherits image.mixin
        let meta = mixin.meta();
        assert_eq!(meta.name.as_deref(), Some("avatar.mixin"));
        assert_eq!(meta.inherit, vec!["image.mixin".to_string()]);
        assert!(meta.abstract_);
    }

    /// The seed timestamp shape: Python's `str(datetime.timestamp())` keeps a
    /// decimal point (`1447286400.0`), which matters because the seed is
    /// hashed. (The integer part depends on the local timezone, like Python's
    /// naive `.timestamp()`.)
    #[test]
    fn test_timestamp_str() {
        let dt = chrono::NaiveDateTime::parse_from_str("2015-11-12 00:00:00", "%Y-%m-%d %H:%M:%S").unwrap();
        let s = timestamp_str(dt);
        assert!(s.ends_with(".0"), "float-shaped timestamp: {s}");
        // an instant inside a DST gap still formats as a float
        let gap = chrono::NaiveDateTime::parse_from_str("2026-03-29 02:30:00", "%Y-%m-%d %H:%M:%S").unwrap();
        assert!(timestamp_str(gap).contains('.'), "float-shaped timestamp in DST gap");
    }
}
