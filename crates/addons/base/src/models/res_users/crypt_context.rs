//! Port of `odoo/addons/base/models/res_users.py` lines 43-95 — the module
//! level `CryptContext` wrapper (over passlib's `CryptContext`), the
//! `MIN_ROUNDS` constant and the hashing helpers the `ResUsers` session
//! token methods need (`str(tuple)` shaped keys, HMAC-SHA256 digests).
//!
//! passlib is a Python library with no Rust equivalent in this crate's
//! dependency list (`sha2`/`hmac`/`pbkdf2` are in `[workspace.dependencies]`
//! but not in `crates/addons/base/Cargo.toml`), so the primitives it needs
//! are implemented here directly: SHA-256 / SHA-512 (FIPS 180-4), HMAC
//! (RFC 2104) and PBKDF2-HMAC-SHA512 (RFC 2898), all validated by tests
//! against `hashlib` / `hmac` test vectors. The integrator may replace them
//! with the crates without touching the rest of the file.

use std::sync::atomic::{AtomicU64, Ordering};

use odoo::prelude::*;

/// `MIN_ROUNDS` (res_users.py:89): the minimum work factor of the default
/// KDF (`pbkdf2_sha512__rounds=max(MIN_ROUNDS, ...)`).
pub const MIN_ROUNDS: u32 = 600_000;

// ---------------------------------------------------------------------------
// SHA-256 (FIPS 180-4)
// ---------------------------------------------------------------------------

const K256: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// `hashlib.sha256(data).digest()`.
pub fn sha256_digest(data: &[u8]) -> [u8; 32] {
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in w.iter_mut().take(16).enumerate() {
            *word = u32::from_be_bytes([chunk[4 * i], chunk[4 * i + 1], chunk[4 * i + 2], chunk[4 * i + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K256[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[4 * i..4 * i + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

// ---------------------------------------------------------------------------
// SHA-512 (FIPS 180-4)
// ---------------------------------------------------------------------------

const K512: [u64; 80] = [
    0x428a2f98d728ae22, 0x7137449123ef65cd, 0xb5c0fbcfec4d3b2f, 0xe9b5dba58189dbbc,
    0x3956c25bf348b538, 0x59f111f1b605d019, 0x923f82a4af194f9b, 0xab1c5ed5da6d8118,
    0xd807aa98a3030242, 0x12835b0145706fbe, 0x243185be4ee4b28c, 0x550c7dc3d5ffb4e2,
    0x72be5d74f27b896f, 0x80deb1fe3b1696b1, 0x9bdc06a725c71235, 0xc19bf174cf692694,
    0xe49b69c19ef14ad2, 0xefbe4786384f25e3, 0x0fc19dc68b8cd5b5, 0x240ca1cc77ac9c65,
    0x2de92c6f592b0275, 0x4a7484aa6ea6e483, 0x5cb0a9dcbd41fbd4, 0x76f988da831153b5,
    0x983e5152ee66dfab, 0xa831c66d2db43210, 0xb00327c898fb213f, 0xbf597fc7beef0ee4,
    0xc6e00bf33da88fc2, 0xd5a79147930aa725, 0x06ca6351e003826f, 0x142929670a0e6e70,
    0x27b70a8546d22ffc, 0x2e1b21385c26c926, 0x4d2c6dfc5ac42aed, 0x53380d139d95b3df,
    0x650a73548baf63de, 0x766a0abb3c77b2a8, 0x81c2c92e47edaee6, 0x92722c851482353b,
    0xa2bfe8a14cf10364, 0xa81a664bbc423001, 0xc24b8b70d0f89791, 0xc76c51a30654be30,
    0xd192e819d6ef5218, 0xd69906245565a910, 0xf40e35855771202a, 0x106aa07032bbd1b8,
    0x19a4c116b8d2d0c8, 0x1e376c085141ab53, 0x2748774cdf8eeb99, 0x34b0bcb5e19b48a8,
    0x391c0cb3c5c95a63, 0x4ed8aa4ae3418acb, 0x5b9cca4f7763e373, 0x682e6ff3d6b2b8a3,
    0x748f82ee5defb2fc, 0x78a5636f43172f60, 0x84c87814a1f0ab72, 0x8cc702081a6439ec,
    0x90befffa23631e28, 0xa4506cebde82bde9, 0xbef9a3f7b2c67915, 0xc67178f2e372532b,
    0xca273eceea26619c, 0xd186b8c721c0c207, 0xeada7dd6cde0eb1e, 0xf57d4f7fee6ed178,
    0x06f067aa72176fba, 0x0a637dc5a2c898a6, 0x113f9804bef90dae, 0x1b710b35131c471b,
    0x28db77f523047d84, 0x32caab7b40c72493, 0x3c9ebe0a15c9bebc, 0x431d67c49c100d4c,
    0x4cc5d4becb3e42b6, 0x597f299cfc657e2a, 0x5fcb6fab3ad6faec, 0x6c44198c4a475817,
];

/// `hashlib.sha512(data).digest()`.
pub fn sha512_digest(data: &[u8]) -> [u8; 64] {
    let mut h: [u64; 8] = [
        0x6a09e667f3bcc908, 0xbb67ae8584caa73b, 0x3c6ef372fe94f82b, 0xa54ff53a5f1d36f1,
        0x510e527fade682d1, 0x9b05688c2b3e6c1f, 0x1f83d9abfb41bd6b, 0x5be0cd19137e2179,
    ];
    let bit_len = (data.len() as u128).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 128 != 112 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.chunks_exact(128) {
        let mut w = [0u64; 80];
        for (i, word) in w.iter_mut().take(16).enumerate() {
            let mut bytes = [0u8; 8];
            bytes.copy_from_slice(&chunk[8 * i..8 * i + 8]);
            *word = u64::from_be_bytes(bytes);
        }
        for i in 16..80 {
            let s0 = w[i - 15].rotate_right(1) ^ w[i - 15].rotate_right(8) ^ (w[i - 15] >> 7);
            let s1 = w[i - 2].rotate_right(19) ^ w[i - 2].rotate_right(61) ^ (w[i - 2] >> 6);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..80 {
            let s1 = e.rotate_right(14) ^ e.rotate_right(18) ^ e.rotate_right(41);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K512[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(28) ^ a.rotate_right(34) ^ a.rotate_right(39);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = [0u8; 64];
    for (i, word) in h.iter().enumerate() {
        out[8 * i..8 * i + 8].copy_from_slice(&word.to_be_bytes());
    }
    out
}

// ---------------------------------------------------------------------------
// HMAC (RFC 2104)
// ---------------------------------------------------------------------------

/// `hmac.new(key, data, hashlib.sha512).digest()`.
pub fn hmac_sha512(key: &[u8], data: &[u8]) -> [u8; 64] {
    hmac(&key.to_vec(), data, |block| sha512_digest(&block), 128, 64)
}

/// `hmac.new(key, data, hashlib.sha256).digest()`.
pub fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let out = hmac(&key.to_vec(), data, |block| {
        let digest = sha256_digest(&block);
        let mut out = [0u8; 64];
        out[..32].copy_from_slice(&digest);
        out
    }, 64, 32);
    let mut result = [0u8; 32];
    result.copy_from_slice(&out[..32]);
    result
}

/// The generic HMAC construction over a Merkle-Damgård hash with the given
/// block and output sizes.
fn hmac(key: &[u8], data: &[u8], digest: fn(&[u8]) -> [u8; 64], block_size: usize, out_size: usize) -> [u8; 64] {
    let mut padded = vec![0u8; block_size];
    if key.len() > block_size {
        padded[..out_size].copy_from_slice(&digest(key)[..out_size]);
    } else {
        padded[..key.len()].copy_from_slice(key);
    }
    let mut ipad = vec![0x36u8; block_size];
    let mut opad = vec![0x5cu8; block_size];
    for i in 0..block_size {
        ipad[i] ^= padded[i];
        opad[i] ^= padded[i];
    }
    ipad.extend_from_slice(data);
    let inner = digest(&ipad);
    opad.extend_from_slice(&inner[..out_size]);
    let mut out = [0u8; 64];
    out[..out_size].copy_from_slice(&digest(&opad)[..out_size]);
    out
}

// ---------------------------------------------------------------------------
// PBKDF2-HMAC-SHA512 (RFC 2898): passlib's `pbkdf2_sha512` scheme
// ---------------------------------------------------------------------------

/// `hashlib.pbkdf2_hmac('sha512', password, salt, rounds)` — passlib computes
/// a 64-byte digest for `pbkdf2_sha512`.
pub fn pbkdf2_sha512(password: &[u8], salt: &[u8], rounds: u32) -> [u8; 64] {
    let mut out = [0u8; 64];
    let mut u = hmac_sha512(password, &[salt, &1u32.to_be_bytes()].concat());
    out.copy_from_slice(&u);
    for _ in 1..rounds.max(1) {
        u = hmac_sha512(password, &u);
        for (ti, ui) in out.iter_mut().zip(&u) {
            *ti ^= *ui;
        }
    }
    out
}

// ---------------------------------------------------------------------------
// passlib's `ab64_encode` / `ab64_decode` (base64 without padding, `+` -> `.`)
// ---------------------------------------------------------------------------

const B64_ALPHABET_AB: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789./";

/// passlib `ab64_encode`: base64 without padding, `+` replaced by `.`.
fn ab64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64_ALPHABET_AB[((triple >> 18) & 0x3f) as usize] as char);
        out.push(B64_ALPHABET_AB[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(B64_ALPHABET_AB[((triple >> 6) & 0x3f) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(B64_ALPHABET_AB[(triple & 0x3f) as usize] as char);
        }
    }
    out
}

/// passlib `ab64_decode`.
fn ab64_decode(encoded: &str) -> OdooResult<Vec<u8>> {
    let mut acc: u32 = 0;
    let mut bits = 0u32;
    let mut out = Vec::with_capacity(encoded.len() * 3 / 4);
    for c in encoded.chars() {
        let index = match c {
            '.' => 62, // ab64 maps '+' to '.'
            '/' => 63,
            c if c.is_ascii_alphanumeric() => {
                let b = c as u8;
                if b.is_ascii_uppercase() {
                    (b - b'A') as u32
                } else if b.is_ascii_lowercase() {
                    (b - b'a' + 26) as u32
                } else {
                    (b - b'0' + 52) as u32
                }
            }
            _ => return Err(OdooError::internal(format!("invalid ab64 character {c:?}"))),
        };
        acc = (acc << 6) | index;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xff) as u8);
        }
    }
    Ok(out)
}

/// Passlib generates salts with `os.urandom`; the port has no `rand` crate in
/// its dependency list, so the salt mixes wall-clock time, the process id and
/// a per-process counter through SHA-512. A salt only needs *uniqueness* (not
/// secrecy or unpredictability), which this provides within a process; the
/// integrator may swap in `rand` (see the unit status file).
fn random_salt() -> [u8; 16] {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id() as u128;
    let mut seed = Vec::with_capacity(48);
    seed.extend_from_slice(&nanos.to_be_bytes());
    seed.extend_from_slice(&pid.to_be_bytes());
    seed.extend_from_slice(&counter.to_be_bytes());
    let digest = sha512_digest(&seed);
    let mut salt = [0u8; 16];
    salt.copy_from_slice(&digest[..16]);
    salt
}

// ---------------------------------------------------------------------------
// Python's repr of the session-token key tuples
// ---------------------------------------------------------------------------

/// Python `repr(value)` for the scalar column values of the session token:
/// strings get Python's quoting (with `\\`, `\n`, `\r`, `\t` and `'`
/// escaping), booleans `True`/`False`, `None`, numbers like Python prints
/// them. Other values fall back on [`Value::py_repr`].
fn py_scalar_repr(value: &Value) -> String {
    match value {
        Value::Str(s) => py_str_repr(s),
        Value::Bool(true) => "True".to_string(),
        Value::Bool(false) => "False".to_string(),
        Value::Null => "None".to_string(),
        Value::Int(i) => i.to_string(),
        Value::Float(x) => odoo::value::py_float_repr(*x),
        _ => value.py_repr(),
    }
}

/// Python's `repr()` of a string: quote choice and the `str.isprintable()`
/// escapes (`\\`, `\'`, `\n`, `\r`, `\t`, `\xNN`).
fn py_str_repr(s: &str) -> String {
    let has_single = s.contains('\'');
    let has_double = s.contains('"');
    let (quote, escape_quote) = if has_single && !has_double {
        ('"', '"')
    } else {
        ('\'', '\'')
    };
    let mut out = String::with_capacity(s.len() + 2);
    out.push(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == escape_quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || (c as u32) == 0x7f => {
                out.push_str(&format!("\\x{:02x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// Python `str(key_tuple)` for the tuples the session token hashes:
/// `tuple((column_name, value) for ...)`.
pub fn python_tuple_repr(field_values: &[(String, Value)]) -> String {
    let items: Vec<String> = field_values
        .iter()
        .map(|(name, value)| format!("({}, {})", py_str_repr(name), py_scalar_repr(value)))
        .collect();
    format!("({})", items.join(", "))
}

// ---------------------------------------------------------------------------
// The `CryptContext` wrapper (res_users.py:43)
// ---------------------------------------------------------------------------

/// The schemes the file's contexts use. The module only ever constructs
/// contexts over `pbkdf2_sha512` and `plaintext` (`_crypt_context`,
/// res_users.py:1338); other passlib schemes have no port (`md5_crypt` and
/// friends are not used by this file — see the unit status file).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CryptScheme {
    /// passlib `pbkdf2_sha512`.
    PbKdf2Sha512,
    /// passlib `plaintext`.
    PlainText,
}

impl CryptScheme {
    /// The passlib scheme name.
    pub fn name(self) -> &'static str {
        match self {
            CryptScheme::PbKdf2Sha512 => "pbkdf2_sha512",
            CryptScheme::PlainText => "plaintext",
        }
    }

    /// passlib's `Handler.identify(hash)`: whether the hash string belongs to
    /// the scheme (`$pbkdf2-sha512$...` for the KDF, anything for plaintext).
    fn identifies(self, hashed: &str) -> bool {
        match self {
            CryptScheme::PbKdf2Sha512 => hashed.starts_with("$pbkdf2-sha512$"),
            CryptScheme::PlainText => true,
        }
    }
}

/// The `CryptContext` wrapper of res_users.py:43: the passlib context used to
/// encrypt and verify passwords, with the parameters the file passes:
/// the scheme list, `deprecated=['auto']` (every scheme but the first is
/// deprecated) and `pbkdf2_sha512__rounds`.
#[derive(Clone, Debug)]
pub struct CryptContext {
    /// The schemes, in passlib order: the first one is the default (the one
    /// `hash()` encrypts with), the others are still verified.
    schemes: Vec<CryptScheme>,
    /// `deprecated=['auto']` of `_crypt_context` — the port only models that
    /// form (no explicit scheme list).
    deprecated_auto: bool,
    /// `pbkdf2_sha512__rounds`.
    pbkdf2_sha512_rounds: u32,
}

impl CryptContext {
    /// `CryptContext(schemes)` (res_users.py:44): a context over the given
    /// schemes, no deprecation. Python raises for an unknown scheme name; so
    /// does the port.
    pub fn new(schemes: &[&str]) -> OdooResult<CryptContext> {
        let mut context = CryptContext {
            schemes: Vec::new(),
            deprecated_auto: false,
            pbkdf2_sha512_rounds: MIN_ROUNDS,
        };
        context.update(Some(schemes), None)?;
        Ok(context)
    }

    /// The context of `_crypt_context` (res_users.py:1338):
    /// `CryptContext(['pbkdf2_sha512', 'plaintext'], deprecated=['auto'],
    /// pbkdf2_sha512__rounds=rounds)`.
    pub fn auto_deprecated(schemes: &[&str], pbkdf2_sha512_rounds: u32) -> OdooResult<CryptContext> {
        let mut context = CryptContext::new(schemes)?;
        context.deprecated_auto = true;
        context.pbkdf2_sha512_rounds = pbkdf2_sha512_rounds;
        Ok(context)
    }

    /// The wrapper's `copy()` (res_users.py:47): a new context with the same
    /// configuration (`other_wrapper.__obj__.load(self.__obj__)`). Part of the
    /// Python wrapper's API surface; this file only uses it in tests.
    #[allow(dead_code)]
    pub fn copy(&self) -> CryptContext {
        self.clone()
    }

    /// The wrapper's `schemes()` (res_users.py:80).
    pub fn schemes(&self) -> Vec<&'static str> {
        self.schemes.iter().map(|s| s.name()).collect()
    }

    /// The wrapper's `update(**kwargs)` (res_users.py:83) for the two
    /// keywords this module passes: `schemes` and `pbkdf2_sha512__rounds`.
    pub fn update(&mut self, schemes: Option<&[&str]>, pbkdf2_sha512_rounds: Option<u32>) -> OdooResult<()> {
        if let Some(schemes) = schemes {
            // res_users.py:85: assert every scheme is a string — the port takes
            // `&[&str]`, so only the unknown-name check remains
            let mut parsed = Vec::with_capacity(schemes.len());
            for scheme in schemes {
                parsed.push(match *scheme {
                    "pbkdf2_sha512" => CryptScheme::PbKdf2Sha512,
                    "plaintext" => CryptScheme::PlainText,
                    other => {
                        return Err(OdooError::internal(format!(
                            "unknown crypt scheme: {other:?} (passlib ValueError)"
                        )))
                    }
                });
            }
            self.schemes = parsed;
        }
        if let Some(rounds) = pbkdf2_sha512_rounds {
            self.pbkdf2_sha512_rounds = rounds;
        }
        Ok(())
    }

    /// The configured `pbkdf2_sha512__rounds`.
    pub fn pbkdf2_sha512_rounds(&self) -> u32 {
        self.pbkdf2_sha512_rounds
    }

    /// The `hash` property (res_users.py:65): encrypt with the first (default)
    /// scheme.
    pub fn hash(&self, secret: &str) -> OdooResult<String> {
        let scheme = self.default_scheme()?;
        Ok(match scheme {
            CryptScheme::PbKdf2Sha512 => {
                let salt = random_salt();
                let digest = pbkdf2_sha512(secret.as_bytes(), &salt, self.pbkdf2_sha512_rounds);
                format!(
                    "$pbkdf2-sha512${}${}${}",
                    self.pbkdf2_sha512_rounds,
                    ab64_encode(&salt),
                    ab64_encode(&digest)
                )
            }
            CryptScheme::PlainText => secret.to_string(),
        })
    }

    /// The `identify` property (res_users.py:69): the scheme of a hash string,
    /// tried in context order; `None` when no configured scheme recognizes it.
    pub fn identify(&self, hashed: &str) -> Option<&'static str> {
        self.schemes
            .iter()
            .find(|scheme| scheme.identifies(hashed))
            .map(|scheme| scheme.name())
    }

    /// The `verify` property (res_users.py:73). Python raises `ValueError`
    /// for a hash no configured scheme recognizes; the port raises an
    /// internal error. Part of the Python wrapper's API surface; the login
    /// paths of this file go through `verify_and_update`.
    #[allow(dead_code)]
    pub fn verify(&self, secret: &str, hashed: &str) -> OdooResult<bool> {
        match self.scheme_of(hashed)? {
            Some(scheme) => self.scheme_verify(scheme, secret, hashed),
            None => Err(OdooError::internal(format!(
                "hash could not be identified ({:?})",
                hashed.chars().take(32).collect::<String>(),
            ))),
        }
    }

    /// The `verify_and_update` property (res_users.py:77): `(valid, new_hash)`,
    /// with `new_hash` set when the stored hash verifies but should be
    /// migrated (`deprecated=['auto']` deprecates every scheme but the first).
    pub fn verify_and_update(&self, secret: &str, hashed: &str) -> OdooResult<(bool, Option<String>)> {
        let Some(scheme) = self.scheme_of(hashed)? else {
            // passlib returns (False, None) for a hash it cannot identify
            return Ok((false, None));
        };
        let valid = self.scheme_verify(scheme, secret, hashed)?;
        if !valid {
            return Ok((false, None));
        }
        let deprecated = self.deprecated_auto
            && self.schemes.first().map(|s| *s) != Some(scheme);
        if deprecated {
            Ok((true, Some(self.hash(secret)?)))
        } else {
            Ok((true, None))
        }
    }

    /// The first scheme of the context (the default encryption scheme).
    fn default_scheme(&self) -> OdooResult<CryptScheme> {
        self.schemes.first().copied().ok_or_else(|| {
            OdooError::internal("crypt context has no scheme (passlib ValueError)")
        })
    }

    /// The scheme of a hash string; `None` when no configured scheme
    /// recognizes it (Python: `identify` returning `None`).
    fn scheme_of(&self, hashed: &str) -> OdooResult<Option<CryptScheme>> {
        Ok(match self.identify(hashed) {
            Some("pbkdf2_sha512") => Some(CryptScheme::PbKdf2Sha512),
            Some("plaintext") => Some(CryptScheme::PlainText),
            _ => None,
        })
    }

    /// Verify `secret` against `hashed` under `scheme`. A malformed
    /// `$pbkdf2-sha512$` string refuses authentication (passlib raises; the
    /// port follows `odoo::config::crypt_verify_and_update`).
    fn scheme_verify(&self, scheme: CryptScheme, secret: &str, hashed: &str) -> OdooResult<bool> {
        match scheme {
            CryptScheme::PbKdf2Sha512 => {
                let rest = hashed.strip_prefix("$pbkdf2-sha512$").unwrap_or_default();
                let parts: Vec<&str> = rest.split('$').collect();
                if parts.len() != 3 {
                    return Ok(false);
                }
                let (Ok(rounds), Ok(salt), Ok(digest)) =
                    (parts[0].parse::<u32>(), ab64_decode(parts[1]), ab64_decode(parts[2]))
                else {
                    return Ok(false);
                };
                let computed = pbkdf2_sha512(secret.as_bytes(), &salt, rounds);
                Ok(consteq(&computed, &digest))
            }
            CryptScheme::PlainText => Ok(secret == hashed),
        }
    }
}

/// Constant-time byte equality (the comparison passlib performs).
fn consteq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    diff == 0
}

// ---------------------------------------------------------------------------
// The session-token HMACs of `ResUsers` (res_users.py:1014, 1029)
// ---------------------------------------------------------------------------

/// `_session_token_hash_compute(sid, field_values)` (res_users.py:1014):
/// HMAC-SHA256 of the session id, keyed with the Python `str()` of the
/// `(column, value)` tuples of the non-NULL fields.
pub fn session_token_hash_compute(sid: &str, field_values: &[(String, Value)]) -> Option<String> {
    if field_values.is_empty() {
        return None; // Python returns False for empty field values
    }
    let key_tuple: Vec<(String, Value)> = field_values
        .iter()
        .filter(|(_, value)| !value.is_null())
        .cloned()
        .collect();
    let key = python_tuple_repr(&key_tuple);
    let digest = hmac_sha256(key.as_bytes(), sid.as_bytes());
    Some(hex_encode(&digest))
}

/// `_legacy_session_token_hash_compute(sid)` (res_users.py:1029): the same
/// HMAC over the pre-20.0 key, the Python `str()` of the tuple of the values.
pub fn legacy_session_token_hash_compute(sid: &str, field_values: &[(String, Value)]) -> Option<String> {
    if field_values.is_empty() {
        return None;
    }
    let values: Vec<String> = field_values.iter().map(|(_, v)| py_scalar_repr(v)).collect();
    let key = format!("({})", values.join(", "));
    let digest = hmac_sha256(key.as_bytes(), sid.as_bytes());
    Some(hex_encode(&digest))
}

/// `digest.hex()`.
pub fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // Vectors computed with Python's hashlib / hmac (Python 3.13).

    #[test]
    fn test_sha256_matches_hashlib() {
        assert_eq!(
            hex_encode(&sha256_digest(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hex_encode(&sha256_digest(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hex_encode(&sha256_digest(b"hello")),
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
    }

    #[test]
    fn test_sha512_matches_hashlib() {
        assert_eq!(
            hex_encode(&sha512_digest(b"")),
            "cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e"
        );
        assert_eq!(
            hex_encode(&sha512_digest(b"abc")),
            "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
        );
        // > 1 block, exercises the padding lengths
        assert_eq!(
            hex_encode(&sha512_digest(&[b'x'; 200])),
            "ef978e23dc520404ae16fd17bde9ee5945610d671551d6863a5ffbc99433fc726726e51f989b886191be9325b8f8b03b1a63fe3e5eff23d126c2f41f07d2bf87"
        );
    }

    #[test]
    fn test_hmac_matches_hmac_module() {
        assert_eq!(
            hex_encode(&hmac_sha256(b"key-key", b"msg")),
            "e4ce396f062948547d10faace1f401902ba7689d8a0bf6d787a5f8aa60924cc0"
        );
        assert_eq!(
            hex_encode(&hmac_sha512(b"key-key", b"msg")),
            "d142644ac007d32c602b4003e532a2ac6ea7bd551ff9ec37f0ac945ba82a9fa7fdab0c4c1da89702cb4c4bb2eb5774e33530272f08500a929527dcf34e6f9f4d"
        );
        // key longer than the block size: hashed first
        assert_eq!(
            hex_encode(&hmac_sha512(&[b'k'; 200], b"msg")),
            "b5245971beb52a5a986812c4666a05c735bf5bb7aba32eae2192adad605df4112d6c285d1c46cf81ccb7ab8c2c3b7b3c6793216909b5add05223ed21f24cdb1e"
        );
    }

    #[test]
    fn test_pbkdf2_sha512_matches_hashlib() {
        // hashlib.pbkdf2_hmac('sha512', b'p@ss word', b'SaLtSaLt', 12345)
        let digest = pbkdf2_sha512(b"p@ss word", b"SaLtSaLt", 12345);
        let expected = ab64_decode("pBF14eUMMXbKyl49DCjbVbMwKRz8YerTLS4YNuljKju2vKjlzNqZVb/UgNLVc8GXDglu.N19pEkfcY1miqw7zg").unwrap();
        assert_eq!(digest[..], expected[..]);
    }

    #[test]
    fn test_hash_verify_roundtrip() {
        // small rounds keep the test fast; `_crypt_context` uses >= MIN_ROUNDS
        let mut ctx = CryptContext::new(&["pbkdf2_sha512", "plaintext"]).unwrap();
        ctx.update(None, Some(1000)).unwrap();
        let hashed = ctx.hash("s3cret").unwrap();
        assert!(hashed.starts_with("$pbkdf2-sha512$1000$"), "{hashed}");
        assert!(ctx.verify("s3cret", &hashed).unwrap());
        assert!(!ctx.verify("wrong", &hashed).unwrap());
        // two hashes of the same secret differ (random salts)
        assert_ne!(ctx.hash("s3cret").unwrap(), ctx.hash("s3cret").unwrap());
    }

    /// The exact passlib format, against a `hashlib.pbkdf2_hmac` vector.
    #[test]
    fn test_hash_format_matches_passlib() {
        let expected = "$pbkdf2-sha512$600000$MDEyMzQ1Njc4OWFiY2RlZg$HGSGjkDU67AP4d0e0cgsd3dJDhnvz66UogBqTUh0z3O4Z/ZJNnOZ2DwK249mAO1.SdMr1hyzLktIDZ3FF5qGlA";
        let parts: Vec<&str> = expected.split('$').collect();
        let salt = ab64_decode(parts[3]).unwrap();
        let expected_digest = ab64_decode(parts[4]).unwrap();
        assert_eq!(pbkdf2_sha512(b"s3cret", &salt, 600_000)[..], expected_digest[..]);
        // a hash built with the same salt and rounds IS the expected string
        let hashed = format!(
            "$pbkdf2-sha512$600000${}${}",
            ab64_encode(&salt),
            ab64_encode(&pbkdf2_sha512(b"s3cret", &salt, 600_000))
        );
        assert_eq!(hashed, expected);
    }

    #[test]
    fn test_hash_small_rounds_matches_hashlib_vector() {
        // hashlib.pbkdf2_hmac('sha512', b'admin', b'abcdefgh', 1000), ab64
        let expected_salt = ab64_decode("YWJjZGVmZ2g").unwrap();
        let expected_digest = ab64_decode("uS0VBBcqY/DBYjFhcP2ncftkwXv122bxH6n6ki3JijTmdzLr37xzYzX4mcXrYaMUib/t6BeyFkHapFZ2RBKTjA").unwrap();
        assert_eq!(pbkdf2_sha512(b"admin", &expected_salt, 1000)[..], expected_digest[..]);
    }

    #[test]
    fn test_identify_schemes() {
        let ctx = CryptContext::new(&["pbkdf2_sha512", "plaintext"]).unwrap();
        let hashed = "$pbkdf2-sha512$600000$abcdefgh$xyz";
        assert_eq!(ctx.identify(hashed), Some("pbkdf2_sha512"));
        assert_eq!(ctx.identify("admin"), Some("plaintext"));
        assert_eq!(ctx.identify(""), Some("plaintext"));
        // without the plaintext scheme, unknown strings do not identify
        let kdf_only = CryptContext::new(&["pbkdf2_sha512"]).unwrap();
        assert_eq!(kdf_only.identify("admin"), None);
        // an unknown scheme name is rejected like passlib's ValueError
        assert!(CryptContext::new(&["md5_crypt"]).is_err());
    }

    #[test]
    fn test_verify_and_update_migrates_deprecated_schemes() {
        // deprecated=['auto']: plaintext verifies but must be re-hashed
        let ctx = CryptContext::auto_deprecated(&["pbkdf2_sha512", "plaintext"], 1000).unwrap();
        let (valid, replacement) = ctx.verify_and_update("admin", "admin").unwrap();
        assert!(valid);
        let replacement = replacement.expect("plaintext is deprecated: a replacement hash is due");
        assert!(replacement.starts_with("$pbkdf2-sha512$"), "{replacement}");
        assert!(ctx.verify("admin", &replacement).unwrap());
        // a fresh pbkdf2 hash needs no update
        let hashed = ctx.hash("admin").unwrap();
        let (valid, replacement) = ctx.verify_and_update("admin", &hashed).unwrap();
        assert!(valid);
        assert_eq!(replacement, None);
        // a wrong password never produces a replacement
        let (valid, replacement) = ctx.verify_and_update("wrong", "admin").unwrap();
        assert!(!valid);
        assert_eq!(replacement, None);
    }

    #[test]
    fn test_verify_and_update_malformed_hash() {
        let ctx = CryptContext::auto_deprecated(&["pbkdf2_sha512", "plaintext"], 1000).unwrap();
        // malformed pbkdf2 strings refuse authentication like odoo::config does
        let (valid, replacement) = ctx.verify_and_update("x", "$pbkdf2-sha512$600000$not-base64!!$alsonot!!").unwrap();
        assert!(!valid);
        assert_eq!(replacement, None);
        let (valid, replacement) = ctx.verify_and_update("x", "$pbkdf2-sha512$only-two-parts").unwrap();
        assert!(!valid);
        assert_eq!(replacement, None);
        // a hash no scheme identifies
        let kdf_only = CryptContext::new(&["pbkdf2_sha512"]).unwrap();
        assert!(kdf_only.verify("x", "plaintext-stored").is_err());
    }

    #[test]
    fn test_copy_and_update() {
        let ctx = CryptContext::auto_deprecated(&["pbkdf2_sha512", "plaintext"], 12345).unwrap();
        let copied = ctx.copy();
        assert_eq!(copied.schemes(), vec!["pbkdf2_sha512", "plaintext"]);
        assert_eq!(copied.pbkdf2_sha512_rounds(), 12345);
        // update() re-configures in place, as the wrapper's `update(**kwargs)`
        let mut other = ctx.copy();
        other.update(Some(&["plaintext"]), Some(999)).unwrap();
        assert_eq!(other.schemes(), vec!["plaintext"]);
        assert_eq!(other.pbkdf2_sha512_rounds(), 999);
    }

    #[test]
    fn test_ab64_roundtrip() {
        let data: Vec<u8> = (0..=u8::MAX).collect();
        assert_eq!(ab64_decode(&ab64_encode(&data)).unwrap(), data);
        // passlib's alphabet: `+` becomes `.`, padding stripped
        // (base64.b64encode(bytes([251, 255])) == b'+_8')
        assert_eq!(ab64_encode(&[251, 255]), "./8");
        assert_eq!(ab64_encode(&[255, 255, 255]), "////");
    }

    /// Python `repr()`/`str()` shapes, checked against CPython 3.13 output.
    #[test]
    fn test_python_repr_shapes() {
        assert_eq!(py_str_repr("admin"), "'admin'");
        // a value containing a single quote is repr'd with double quotes
        assert_eq!(py_str_repr("bob'x\\n"), "\"bob'x\\\\n\"");
        assert_eq!(py_scalar_repr(&Value::from(true)), "True");
        assert_eq!(py_scalar_repr(&Value::from(42)), "42");
        assert_eq!(py_scalar_repr(&null), "None");
    }

    /// `_session_token_hash_compute` (res_users.py:1014): the key is the
    /// Python `str()` of the (column, value) tuples, NULL values dropped.
    #[test]
    fn test_session_token_hash_compute() {
        let fields = vec![
            ("active".to_string(), Value::from(true)),
            ("id".to_string(), Value::from(1)),
            ("login".to_string(), Value::from("admin")),
            ("password".to_string(), Value::from("$pbkdf2-sha512$600000$abcdefgh$xyz")),
        ];
        // hmac.new(str(tuple).encode(), b'session-id-123', sha256).hexdigest()
        assert_eq!(
            session_token_hash_compute("session-id-123", &fields).unwrap(),
            "024680b823f4387ffa18c1147a77c134cf52ecfac246dcc183515f56c9032cf9"
        );
        // NULL values are dropped from the key
        let with_null = vec![
            ("active".to_string(), Value::from(true)),
            ("password".to_string(), null),
            ("id".to_string(), Value::from(1)),
        ];
        let only_non_null = vec![("active".to_string(), Value::from(true)), ("id".to_string(), Value::from(1))];
        assert_eq!(
            session_token_hash_compute("sid", &with_null),
            session_token_hash_compute("sid", &only_non_null),
        );
        // no field values at all: Python returns False -> the port None
        assert_eq!(session_token_hash_compute("sid", &[]), None);
    }

    /// `_legacy_session_token_hash_compute` (res_users.py:1029): the key is
    /// `'%s' % (tuple(values),)`.
    #[test]
    fn test_legacy_session_token_hash_compute() {
        let fields = vec![
            ("active".to_string(), Value::from(true)),
            ("id".to_string(), Value::from(1)),
            ("login".to_string(), Value::from("admin")),
        ];
        assert_eq!(
            legacy_session_token_hash_compute("session-id-123", &fields).unwrap(),
            "c67131b7e9f32daa27546345ebcdeeadece4fd2d52696604a0d90994696072e1"
        );
    }

    /// Escaping in the key strings, against the CPython `str(tuple)` output.
    #[test]
    fn test_session_token_key_escaping() {
        let fields = vec![
            ("login".to_string(), Value::from("bob'x\\n")),
            ("id".to_string(), Value::from(42)),
        ];
        // Python: str((('login', "bob\'x\\n"), ('id', 42))).encode()
        let key = python_tuple_repr(&fields);
        assert_eq!(key, "(('login', \"bob'x\\\\n\"), ('id', 42))");
        assert_eq!(
            session_token_hash_compute("sid", &fields).unwrap(),
            "2c84ccbd095d30b6e6b481865e9ba7bf3dd73f06a998e33184666006a5106f7c"
        );
    }

    #[test]
    fn test_salt_is_unique() {
        assert_ne!(random_salt(), random_salt());
    }
}
