//! Port of `odoo/tools/barcode.py` (unit: tools-e).
//!
//! `createBarcodeDrawing` renders barcode images with `reportlab`, which has
//! no Rust equivalent; it stays a `todo!()`. `_init_barcode` (the lazy T1-font
//! cache warm-up + reportlab import) cannot detect the `NimbusMonoPS-Regular`
//! substitution without reportlab and returns the Python default `'Courier'`;
//! `get_barcode_font` builds on it. The pure check-digit and encoding checks
//! are fully ported.

use once_cell::sync::Lazy;
use std::sync::Mutex;

use odoo::prelude::*;

/// `_barcode_init_lock`: guards the lazy initialization of the barcode
/// backend (in Python it protects the not-thread-safe reportlab T1 font cache
/// warm-up).
static BARCODE_INIT_LOCK: Lazy<Mutex<()>> = Lazy::new(|| Mutex::new(()));

/// A lock occurs when the user wants to print a report having multiple
/// barcodes while the server is started in threaded-mode. The reason is that
/// reportlab has to build a cache of the T1 fonts before rendering a barcode
/// (done in a C extension) and this part is not thread safe. This cached
/// function allows to lazily initialize the T1 fonts cache needed for
/// rendering of barcodes in a thread-safe way.
///
/// The Python function returns `(barcode module, font name)`; only the font
/// name is meaningful in the Rust port (the barcode module part is reportlab
/// and is folded into [`createBarcodeDrawing`]'s `todo!()`). The
/// reportlab-dependent probing (`TypeFace('Courier').findT1File()` and the
/// `NimbusMonoPS-Regular` substitution) cannot be replicated, so the Python
/// default/fallback font name is returned.
fn _init_barcode() -> &'static str {
    let _guard = BARCODE_INIT_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    // TODO(port): barcode.py:16 the reportlab T1 font cache warm-up and the
    // reportlab.graphics.barcode module have no Rust equivalent; without
    // reportlab the substitution probing cannot run and the Python default
    // font is used.
    "Courier"
}

/// Render a barcode with reportlab (`barcode.createBarcodeDrawing`) and
/// return the drawing serialized in the requested format. No Rust equivalent
/// of reportlab exists.
///
/// The Python options are keyword arguments passed to reportlab (`value`,
/// `format`, `width`, `height`, `humanReadable`, `fontName`, ...); they are
/// kept as a dynamic mapping so the call sites can stay close to the Python.
#[allow(non_snake_case)]
pub fn createBarcodeDrawing(code_name: &str, options: &odoo::Value) -> odoo::Value {
    let _font = _init_barcode();
    let _ = (code_name, options);
    todo!("TODO(port): barcode.py:38 createBarcodeDrawing requires reportlab to render barcode images (no Rust equivalent)")
}

/// Get the barcode font for rendering.
pub fn get_barcode_font() -> &'static str {
    _init_barcode()
}

/// Computes and returns the barcode check digit. The used algorithm
/// follows the GTIN specifications and can be used by all compatible
/// barcode nomenclature, like as EAN-8, EAN-12 (UPC-A) or EAN-13.
/// https://www.gs1.org/sites/default/files/docs/barcodes/GS1_General_Specifications.pdf
/// https://www.gs1.org/services/how-calculate-check-digit-manually
///
/// :param numeric_barcode: the barcode to verify/recompute the check digit
/// :return: the number corresponding to the right check digit
///
/// ```text
/// get_barcode_check_digit("4006381333931") == 1
/// get_barcode_check_digit("5901234123457") == 7
/// get_barcode_check_digit("96385074")      == 4
/// ```
/// (asserted in the `tests` module; doctests cannot name the crate here).
pub fn get_barcode_check_digit(numeric_barcode: &str) -> u32 {
    // Multiply value of each position by
    // N1  N2  N3  N4  N5  N6  N7  N8  N9  N10 N11 N12 N13 N14 N15 N16 N17 N18
    // x3  X1  x3  x1  x3  x1  x3  x1  x3  x1  x3  x1  x3  x1  x3  x1  x3  CHECKSUM
    let mut oddsum = 0;
    let mut evensum = 0;
    // `code = numeric_barcode[-2::-1]`: remove the check digit and reverse
    // the barcode. The CHECKSUM digit is removed because it will be recomputed
    // and it must not interfere with the computation. Also, the barcode is
    // inverted, so the barcode length doesn't matter. Otherwise, the digits'
    // group (even or odd) could be different according to the barcode length.
    let chars: Vec<char> = numeric_barcode.chars().collect();
    let code = if chars.len() >= 2 { &chars[..chars.len() - 1] } else { &chars[..] };
    let code: Vec<char> = code.iter().rev().copied().collect();
    for (i, digit) in code.iter().enumerate() {
        if i % 2 == 0 {
            evensum += digit.to_digit(10).unwrap_or(0);
        } else {
            oddsum += digit.to_digit(10).unwrap_or(0);
        }
    }
    let total = evensum * 3 + oddsum;
    (10 - total % 10) % 10
}

/// Checks if the given barcode is correctly encoded.
///
/// :return: true if the barcode string is encoded with the provided encoding.
///
/// An unknown encoding raises a `KeyError` in Python; it maps to
/// `OdooError::internal` here.
pub fn check_barcode_encoding(barcode: &str, encoding: &str) -> OdooResult<bool> {
    let encoding = encoding.to_lowercase();
    if encoding == "any" {
        return Ok(true);
    }
    let barcode_sizes = [
        ("ean8", 8usize),
        ("ean13", 13),
        ("gtin14", 14),
        ("upca", 12),
        ("sscc", 18),
    ];
    let barcode_size = match barcode_sizes.iter().find(|(name, _)| *name == encoding) {
        Some((_, size)) => *size,
        None => {
            // Python raises KeyError; see docs/PORTING_GUIDE.md.
            return Err(odoo::OdooError::internal(format!("barcode size of encoding '{encoding}'")));
        }
    };
    static DIGITS_ONLY: Lazy<regex::Regex> = Lazy::new(|| regex::Regex::new(r"^\d+$").unwrap());
    Ok((encoding != "ean13" || !barcode.starts_with('0'))
        && barcode.chars().count() == barcode_size
        && DIGITS_ONLY.is_match(barcode)
        && get_barcode_check_digit(barcode) == barcode.chars().last().and_then(|c| c.to_digit(10)).unwrap_or(u32::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo::Value;

    #[test]
    fn test_get_barcode_check_digit() {
        // EAN-13
        assert_eq!(get_barcode_check_digit("4006381333931"), 1);
        assert_eq!(get_barcode_check_digit("5901234123457"), 7);
        // EAN-12 / UPC-A
        assert_eq!(get_barcode_check_digit("036000291452"), 2);
        // EAN-8
        assert_eq!(get_barcode_check_digit("96385074"), 4);
        // GTIN-14
        assert_eq!(get_barcode_check_digit("00012345678905"), 5);
        // SSCC ('12345678901234567' + check digit 5)
        assert_eq!(get_barcode_check_digit("123456789012345675"), 5);
    }

    #[test]
    fn test_check_barcode_encoding() {
        assert!(check_barcode_encoding("whatever", "any").unwrap());
        assert!(check_barcode_encoding("4006381333931", "ean13").unwrap());
        assert!(check_barcode_encoding("5901234123457", "EAN13").unwrap());
        // ean13 cannot start with 0
        assert!(!check_barcode_encoding("0006381333931", "ean13").unwrap());
        // wrong length for upca
        assert!(!check_barcode_encoding("0006381333931", "upca").unwrap());
        assert!(check_barcode_encoding("036000291452", "upca").unwrap());
        assert!(check_barcode_encoding("96385074", "ean8").unwrap());
        assert!(!check_barcode_encoding("400638133393", "ean13").unwrap());
        assert!(check_barcode_encoding("00012345678905", "gtin14").unwrap());
        assert!(check_barcode_encoding("123456789012345675", "sscc").unwrap());
        // wrong check digit
        assert!(!check_barcode_encoding("4006381333932", "ean13").unwrap());
        // not only digits
        assert!(!check_barcode_encoding("400638133393x", "ean13").unwrap());
        // wrong length
        assert!(!check_barcode_encoding("40063813339", "ean13").unwrap());
        // unknown encoding -> KeyError
        assert!(check_barcode_encoding("4006381333931", "code39").is_err());
    }

    #[test]
    fn test_get_barcode_font() {
        assert_eq!(get_barcode_font(), "Courier");
    }

    #[test]
    #[should_panic(expected = "TODO(port)")]
    fn test_create_barcode_drawing_todo() {
        let _ = createBarcodeDrawing("Code128", &Value::Null);
    }
}
