//! Stand-ins for the `binascii`/`uuid` functions `odoo/tests/common.py` uses:
//! `binascii.a2b_base64` (the screencast frames and the screenshots),
//! `base64.b64encode` (`make_fetch_proxy_response`) and `str(uuid4())`
//! (`build_rpc_payload`).
//!
//! The crate carries no `base64`/`uuid` dependency (see the status file, and
//! the note for the integrator: replace these with the `base64`/`uuid`
//! crates when the crate's dependency list grows).

use std::sync::atomic::{AtomicU64, Ordering};

/// `base64.b64encode(content).decode()` — the standard alphabet with padding.
pub fn b64encode(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).map_or(0, |b| *b as u32);
        let b2 = chunk.get(2).map_or(0, |b| *b as u32);
        let group = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[(group >> 18) as usize & 0x3f] as char);
        out.push(ALPHABET[(group >> 12) as usize & 0x3f] as char);
        out.push(if chunk.len() > 1 { ALPHABET[(group >> 6) as usize & 0x3f] as char } else { '=' });
        out.push(if chunk.len() > 2 { ALPHABET[group as usize & 0x3f] as char } else { '=' });
    }
    out
}

/// `binascii.a2b_base64(data)`: the standard base64 decoding; characters
/// outside the alphabet are ignored (binascii's lenient behaviour).
pub fn a2b_base64(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let mut group = 0u32;
    let mut size = 0usize;
    for byte in s.bytes() {
        let value = match byte {
            b'A'..=b'Z' => (byte - b'A') as u32,
            b'a'..=b'z' => (byte - b'a') as u32 + 26,
            b'0'..=b'9' => (byte - b'0') as u32 + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        group = (group << 6) | value;
        size += 1;
        if size == 4 {
            out.push((group >> 16) as u8);
            out.push((group >> 8) as u8);
            out.push(group as u8);
            group = 0;
            size = 0;
        }
    }
    // the tail: 2 characters -> one byte, 3 -> two bytes (missing padding).
    match size {
        2 => out.push(((group >> 4) & 0xff) as u8),
        3 => {
            out.push(((group >> 10) & 0xff) as u8);
            out.push(((group >> 4) & 0xff) as u8);
        }
        _ => {}
    }
    out
}

/// The call counter mixed into the `uuid4` entropy (a uuid is only required
/// to be unique here — the payload ids of `build_rpc_payload`).
static UUID4_COUNTER: AtomicU64 = AtomicU64::new(0);

/// `str(uuid4())` — a version-4 (random) UUID in the canonical
/// `8-4-4-4-12` lowercase shape. The crate has no `uuid` dependency, so the
/// randomness comes from the clock, the process id and a call counter
/// stirred together; see the module docstring.
pub fn uuid4_str() -> String {
    let mut state = std::process::id() as u64;
    state ^= std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    state ^= UUID4_COUNTER.fetch_add(1, Ordering::SeqCst) << 32;
    state ^= &state as *const u64 as u64;
    // splitmix64 to spread the bits
    let mix = |mut z: u64| {
        z = z.wrapping_add(0x9e3779b97f4a7c15);
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    };
    let mut a = mix(state);
    let mut b = mix(state ^ 0xdead_beef_cafe_f00d);
    // version 4: the top bits of the third group are `0100`; the variant is
    // `10xx` (the two top bits of the fourth group).
    a = (a & 0xffff_ffff_ffff_0fff) | 0x0000_0000_0000_4000;
    b = (b & 0x3fff_ffff_ffff_ffff) | 0x8000_0000_0000_0000;
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        (a >> 32) as u32,
        (a >> 16) as u16,
        a as u16,
        (b >> 48) as u16,
        b & 0xffff_ffff_ffff,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_b64encode_round_trip() {
        assert_eq!(b64encode(b""), "");
        assert_eq!(b64encode(b"f"), "Zg==");
        assert_eq!(b64encode(b"fo"), "Zm8=");
        assert_eq!(b64encode(b"foo"), "Zm9v");
        assert_eq!(b64encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(a2b_base64(&b64encode(b"foobar")), b"foobar");
        // the PNG-ish binary data of the screenshots round-trip
        let data: Vec<u8> = (0..=255u8).cycle().take(1000).collect();
        assert_eq!(a2b_base64(&b64encode(&data)), data);
    }

    #[test]
    fn test_a2b_base64_ignores_non_alphabet() {
        // binascii ignores characters outside the alphabet (line breaks)
        assert_eq!(a2b_base64("Zm9v\nYmFy"), b"foobar");
        assert_eq!(a2b_base64("Zm9vYmFy"), b"foobar");
    }

    #[test]
    fn test_uuid4_str_shape_and_uniqueness() {
        let first = uuid4_str();
        let second = uuid4_str();
        let pattern = regex::Regex::new(r"^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$").unwrap();
        assert!(pattern.is_match(&first), "{first}");
        assert!(pattern.is_match(&second), "{second}");
        assert_ne!(first, second);
    }
}
