//! Port of `odoo/addons/html_editor/controllers/svg_utils.py` (unit
//! html_editor-ctl-main): `get_shape_svg`, `update_svg_colors` and
//! `make_shaped_image`, the shape helpers `main.py` builds its routes on.
//!
//! `lxml.etree` is the repository XML tree (`odoo_tools::xml_utils`, the
//! `etree` stand-in documented in `tree.rs`); PIL is `odoo_tools::image`.

use std::sync::LazyLock;

use odoo::prelude::*;
use odoo_orm::environments::Environment;
use regex::Regex;

use odoo_tools::xml_utils::xpath::xpath_elements;
use odoo_tools::xml_utils::{serialize, XmlTree};

/// The werkzeug `NotFound` description (`raise NotFound()` with no message).
const NOT_FOUND: &str = "404 Not Found: The requested URL was not found on the server. \
 If you entered the URL manually please check your spelling and try again.";

/// The werkzeug `BadRequest` description (`raise BadRequest()` with no
/// message). The port has no HTTP-400 error variant (the same gap as
/// `facade.abort`, unit http-core): the `UserError` (HTTP 422) carries it —
/// see the status file.
const BAD_REQUEST: &str =
    "400 Bad Request: The browser (or proxy) sent a request that this server could not understand.";

/// `regex_hex` (svg_utils.py:32).
const REGEX_HEX: &str = r"#[0-9A-F]{6,8}";

/// `regex_rgba` (svg_utils.py:33).
const REGEX_RGBA: &str = r"rgba?\(\d{1,3}, ?\d{1,3}, ?\d{1,3}(?:, ?[0-9.]{1,4})?\)";

static C_KEY_REGEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^c([1-5])$").unwrap());
static COLOR_VALUE_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"(?i)^{REGEX_HEX}$|^{REGEX_RGBA}$")).unwrap());
static O_COLOR_KEY_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^o-color-([1-5])$").unwrap());

/// `get_shape_svg(module, *segments)` (svg_utils.py:12): the shape SVG of an
/// addon's static directory.
pub fn get_shape_svg(module: &str, segments: &[&str]) -> OdooResult<String> {
    // Python: `opj(module, 'static', *segments)`
    let mut shape_path = std::path::PathBuf::from(module);
    shape_path.push("static");
    for segment in segments {
        shape_path.push(segment);
    }
    let shape_path = shape_path.to_string_lossy().to_string();
    match odoo_tools::misc::file_open(&shape_path, "r", &[".svg"], &[]) {
        Ok(mut file) => {
            use std::io::Read;
            let mut content = String::new();
            file.read_to_string(&mut content)
                .map_err(|e| OdooError::internal(format!("cannot read {shape_path}: {e}")))?;
            Ok(content)
        }
        // Python: `except FileNotFoundError: raise NotFound()` — the port
        // sniffs the messages of the FileNotFoundError stand-in: the
        // "File not found" of `file_path` and the OS "not found" errors of
        // the open itself (os error 2 = file, 3 = path on Windows) — see the
        // status file.
        Err(e)
            if e.to_string().contains("File not found")
                || e.to_string().contains("os error 2")
                || e.to_string().contains("os error 3") =>
        {
            Err(OdooError::missing(NOT_FOUND))
        }
        Err(e) => Err(e),
    }
}

/// The `bundle_css = asset.css().index_content` of svg_utils.py:42-44: the
/// compiled asset bundle of `web.assets_frontend` is an object graph of the
/// assets unit (an `AssetsBundle` does not cross a dynamic call except as a
/// token — bus-ctl-home's `bundle_js` carries the same seam).
async fn asset_css_index_content(_env: &Environment) -> OdooResult<String> {
    todo!(
        "TODO(port): svg_utils.py:43 uses env['ir.qweb']._get_asset_bundle('web.assets_frontend').css().index_content \
         — needs the assets bundle protocol (unit base-assets)"
    )
}

/// `update_svg_colors(env, options, svg)` (svg_utils.py:21): replace the
/// default palette colors of a shape SVG by the `c1`-`c5` options; returns
/// the new svg and the options left over (the caller reads `flip` and
/// `shapeAnimationSpeed` from them).
pub async fn update_svg_colors(env: &Environment, options: &Object, svg: &str) -> OdooResult<(String, Object)> {
    let mut user_colors: Vec<(String, String)> = Vec::new();
    let mut svg_options = Object::new();
    let default_palette: [(&str, &str); 5] = [
        ("1", "#3AADAA"),
        ("2", "#7C6576"),
        ("3", "#F6F6F6"),
        ("4", "#FFFFFF"),
        ("5", "#383E45"),
    ];
    let mut bundle_css: Option<String> = None;
    for (key, value) in options {
        let color_match = C_KEY_REGEX.captures(key);
        if let Some(color_match) = color_match {
            // Python: `css_color_value = value` — the regex below raises a
            // TypeError on a non-string; the port surfaces it as the
            // internal error of the port.
            let mut css_color_value = value
                .as_str()
                .ok_or_else(|| OdooError::internal(format!("expected str, got {}", value.type_name())))?
                .to_string();
            // Check that color is hex or rgb(a) to prevent arbitrary injection
            if !COLOR_VALUE_REGEX.is_match(&css_color_value.replace(' ', "")) {
                if O_COLOR_KEY_REGEX.is_match(&css_color_value) {
                    if bundle_css.is_none() {
                        // Python: `bundle = 'web.assets_frontend'; asset =
                        // env["ir.qweb"]._get_asset_bundle(bundle); bundle_css =
                        // asset.css().index_content`
                        bundle_css = Some(asset_css_index_content(env).await?);
                    }
                    let bundle_css = bundle_css.as_deref().expect("bundle_css set above");
                    let color_search = Regex::new(&format!(r"(?i)--{css_color_value}:\s+({REGEX_HEX}|{REGEX_RGBA})"))
                        .map_err(|e| OdooError::internal(format!("invalid color regex: {e}")))?
                        .captures(bundle_css);
                    let Some(color_search) = color_search else {
                        return Err(OdooError::user(BAD_REQUEST));
                    };
                    css_color_value = color_search[1].to_string();
                } else {
                    return Err(OdooError::user(BAD_REQUEST));
                }
            }
            user_colors.push((
                odoo_tools::misc::html_escape(&Value::from(css_color_value)),
                color_match[1].to_string(),
            ));
        } else {
            svg_options.insert(key.clone(), value.clone());
        }
    }

    // Python: `{default_palette[palette_number]: color for color,
    // palette_number in user_colors}` — the last user color of a palette
    // number wins, the first color of the svg determines the alternation
    // order.
    let mut color_mapping: Vec<(String, String)> = Vec::new();
    for (color, palette_number) in &user_colors {
        let palette_color = default_palette
            .iter()
            .find(|(number, _)| number == palette_number)
            .map(|(_, color)| *color)
            .expect("c([1-5]) always matches the palette");
        match color_mapping.iter_mut().find(|(key, _)| key == palette_color) {
            Some((_, value)) => *value = color.clone(),
            None => color_mapping.push((palette_color.to_string(), color.clone())),
        }
    }
    // create a case-insensitive regex to match all the colors to replace,
    // eg: '(?i)(#3AADAA)|(#7C6576)'
    let regex_src = format!(
        "(?i){}",
        color_mapping.iter().map(|(color, _)| format!("({color})")).collect::<Vec<_>>().join("|")
    );
    let regex = Regex::new(&regex_src).map_err(|e| OdooError::internal(format!("invalid color regex: {e}")))?;
    let svg = regex.replace_all(svg, |caps: &regex::Captures| {
        // Python: `key = match.group().upper(); color_mapping.get(key, key)`
        let key = caps[0].to_uppercase();
        color_mapping
            .iter()
            .find(|(from, _)| *from == key)
            .map(|(_, to)| to.clone())
            .unwrap_or(key)
    });
    Ok((svg.into_owned(), svg_options))
}

/// `make_shaped_image(env, svg, image, mimetype, options)` (svg_utils.py:65):
/// fill a shape SVG with the given image.
pub async fn make_shaped_image(
    env: &Environment,
    svg: &str,
    image: &[u8],
    mimetype: &str,
    options: &Object,
) -> OdooResult<String> {
    let (width, mut height) = if mimetype == "image/webp" {
        let (width, height) = odoo_tools::image::get_webp_size(image)?
            .ok_or_else(|| OdooError::internal("get_webp_size returned no size"))?;
        (width.to_string(), height.to_string())
    } else {
        let img = odoo_tools::image::binary_to_image(image)?;
        (img.width().to_string(), img.height().to_string())
    };
    // The XML nodes carry raw pointers (not `Send`), so the whole tree work
    // happens inside this block, before the next `await`.
    let svg = {
        let tree = XmlTree::parse_str(svg)?;
        let root = tree
            .root_element()
            .ok_or_else(|| OdooError::internal("etree.fromstring gave no root element"))?;

        // When data-aspect-ratio-crop is set in the shape SVG, it means that we
        // want to crop the image to fit the shape aspect ratio and fill the
        // entire shape.
        let aspect_ratio_crop = root.get("data-aspect-ratio-crop").is_some();
        if aspect_ratio_crop {
            // Python: `root.find('.//svg:image', {'svg': 'http://www.w3.org/2000/svg'})`
            let image_elem = xpath_elements(
                root,
                ".//svg:image",
                &[("svg".to_string(), "http://www.w3.org/2000/svg".to_string())],
            )?
            .into_iter()
            .next();
            if let Some(image_elem) = image_elem {
                // We set the image width and height to 100% to make it fill the
                // entire shape, and use preserveAspectRatio to crop it if needed.
                // Python: `image_elem.attrib.update({...})`
                image_elem.set("width", "100%");
                image_elem.set("height", "100%");
                image_elem.set("preserveAspectRatio", "xMidYMid slice");
            }
        }

        if root.get("data-forced-size").is_some() || aspect_ratio_crop {
            // Adjusts the SVG height to ensure the image fits properly within
            // the SVG (e.g. for "devices" shapes and shapes that need to keep
            // their aspect ratio).
            //
            // Python: `float(root.attrib.get("height"))` — a missing attribute is
            // the TypeError of `float(None)`; a non-number the ValueError.
            let attr_as_float = |name: &str| -> OdooResult<f64> {
                let raw = root.get(name).ok_or_else(|| {
                    OdooError::internal(
                        "float() argument must be a string or a real number, not 'NoneType'",
                    )
                })?;
                raw.parse().map_err(|_| {
                    OdooError::internal(format!("could not convert string to float: '{raw}'"))
                })
            };
            let svg_height = attr_as_float("height")?;
            let svg_width = attr_as_float("width")?;
            let svg_aspect_ratio = svg_width / svg_height;
            height = Value::from(width.parse::<f64>().map_err(|_| {
                OdooError::internal(format!("could not convert string to float: '{width}'"))
            })? / svg_aspect_ratio)
            .to_string();
        }

        root.set("width", &width);
        root.set("height", &height);
        // Update default color palette on shape SVG.
        // Python: `etree.tostring(root, pretty_print=True).decode('utf-8')`
        serialize::tostring_pretty(&root)?
    };
    let (svg, _) = update_svg_colors(env, options, &svg).await?;
    // Add image in base64 inside the shape.
    let uri = odoo_tools::image::image_data_uri(image);
    Ok(svg.replace(
        "<image xlink:href=\"",
        &format!("<image xlink:href=\"{uri}"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::Arc;

    use odoo_orm::registry::Registry;

    /// `update_svg_colors` with explicit colors: the palette colors of the
    /// svg are replaced by the option colors, the other options pass through
    /// (svg_utils.py:21-62). No bundle css is involved (no `o-color-*`
    /// option), so no environment is touched.
    #[tokio::test]
    async fn test_update_svg_colors_explicit() {
        let registry = Registry::init("test_db_he_ctl_svg", Vec::new());
        let env = Environment::null_cursor(Arc::new(registry));
        let options = vals! {
            "c1": "#FF0000",
            "c3": "rgb(1, 2, 3)",
            "flip": "x",
        };
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" fill="#3aadaa" stroke="#7c6576"><rect fill="#F6F6F6"/></svg>"##;
        let (svg, svg_options) = update_svg_colors(&env, &options, svg).await.unwrap();
        assert!(svg.contains("fill=\"#FF0000\""), "{svg}");
        // c1/c3 user colors replace their palette color; the palettes
        // without an option are not in the regex and stay untouched
        assert!(svg.contains("stroke=\"#7c6576\""), "{svg}");
        assert!(svg.contains("fill=\"rgb(1, 2, 3)\""), "{svg}");
        // the non-color options pass through
        assert_eq!(svg_options.get("flip"), Some(&v!("x")));
        assert!(svg_options.get("c1").is_none());
    }

    /// An invalid color value is the werkzeug BadRequest (svg_utils.py:50).
    #[tokio::test]
    async fn test_update_svg_colors_rejects_bad_color() {
        let registry = Registry::init("test_db_he_ctl_svg_bad", Vec::new());
        let env = Environment::null_cursor(Arc::new(registry));
        let options = vals! {"c1": "url(javascript:alert(1))"};
        let error = update_svg_colors(&env, &options, "<svg/>").await.unwrap_err();
        assert!(error.to_string().contains("400 Bad Request"), "{error}");
    }

    /// `get_shape_svg` raises the NotFound of the Python source for a shape
    /// no addon carries (svg_utils.py:12-18).
    #[test]
    fn test_get_shape_svg_not_found() {
        let error = get_shape_svg("html_editor", &["shapes", "no-such-shape.svg"]).unwrap_err();
        assert!(error.to_string().contains("404 Not Found"), "{error}");
    }
}
