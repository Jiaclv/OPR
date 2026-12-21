//! Port of `odoo/tools/pdf/signature.py` (unit: tools-h).
//!
//! Python builds the CMS/PAdES signature with `asn1crypto` + `cryptography`.
//! There is no signature-verification crate in the dependency list, so the
//! ASN.1 structures are ported as plain data structs (fields, constructors and
//! checks) and the pure logic is complete; the steps that actually hash, sign
//! or verify are `todo!()` and need the `cms`/`x509-cert`/`rsa`/`p256` crates
//! (see the status file).
//!
//! The PDF-side machinery (signature placeholders, `/ByteRange` handling,
//! incremental update) runs on lopdf exactly like the Python version runs on
//! pypdf.

use std::cmp::Ordering;

use base64::Engine;
use chrono::{DateTime, Utc};
use lopdf::{Dictionary as PdfDictionary, Object as PdfObject, Stream as PdfStream};
use lopdf::ObjectId;
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha384, Sha512};

use odoo::prelude::*;
use odoo::Value;

use crate::pdf::asn1;
use crate::pdf::constants::{CatalogDictionary as CD, InteractiveFormDictEntries as IF, PageAttributes as PG, TrailerKeys as TK};
use crate::pdf::incremental_pdf_merge::{
    get_page_media_box, live_slot, update_slot, IncrementalPdfMerge, IncrementedObjects,
    IndirectObjectsWrapper, Rect, SharedObject,
};
use crate::pdf::incremental_writer::PlaceholderTracker;
use crate::pdf::{as_array_mut, as_dict_mut, doc_dict, text_string, PdfReader};

fn lopdf_err(context: impl std::fmt::Display, e: lopdf::Error) -> OdooError {
    OdooError::internal(format!("{context}: {e}"))
}

// ----------------------------------------------------------
// Signature placeholders
// ----------------------------------------------------------

/// A placeholder for the `/Contents` field in a PDF signature.
///
/// We handle the serialization of the object rather than relying on the PDF
/// library. This prevents the library from changing the format (like
/// encrypting it, or changing how the hex is formatted).
///
/// It also records the exact byte location of this placeholder in the file
/// (through [`PlaceholderTracker`], during the incremental write). This way,
/// the signing tool knows exactly where to inject the final signature later
/// without having to search the entire file to find the right spot.
///
/// In Python this is a `ByteStringObject` subclass owning its
/// `write_to_stream`; lopdf values cannot carry state, so the placeholder is
/// the sentinel object built by [`_SignatureContentsPlaceholder::new`] and the
/// serialization lives in `incremental_writer::write_signature_dict`.
pub struct _SignatureContentsPlaceholder;

impl _SignatureContentsPlaceholder {
    /// 16 KiB raw - leaves headroom for LTV / timestamped CMS payloads
    pub const RAW_LEN: usize = 16 * 1024;

    /// The `/Contents` sentinel: a hexadecimal string of `RAW_LEN` NUL bytes,
    /// written as `<` + `0` * `RAW_LEN` * 2 + `>`.
    pub fn new() -> PdfObject {
        PdfObject::String(vec![0u8; Self::RAW_LEN], lopdf::StringFormat::Hexadecimal)
    }
}

/// Convenient alias used by the incremental writer.
pub const CONTENTS_PLACEHOLDER_LEN: usize = _SignatureContentsPlaceholder::RAW_LEN;

/// `/ByteRange` placeholder for the PDF signature dictionary.
///
/// Reserves a fixed-width slot (`[` followed by spaces and `]`) and records its
/// absolute offsets in the output stream, so while signing we can fill it
/// directly without searching for the bracket.
pub struct _ByteRangePlaceholder;

impl _ByteRangePlaceholder {
    /// total bytes including '[' and ']' (room for four 10-digit ints + spaces)
    pub const SLOT_LEN: usize = 60;

    /// The `/ByteRange` sentinel: an array of four `-1` values, written as a
    /// `[` + spaces + `]` slot of exactly [`SLOT_LEN`] bytes.
    pub fn new() -> PdfObject {
        PdfObject::Array(vec![
            PdfObject::Integer(-1),
            PdfObject::Integer(-1),
            PdfObject::Integer(-1),
            PdfObject::Integer(-1),
        ])
    }
}

/// Convenient alias used by the incremental writer.
pub const BYTE_RANGE_SLOT_LEN: usize = _ByteRangePlaceholder::SLOT_LEN;

/// A PDF whose signature increment is written and whose `/ByteRange` is
/// computed, awaiting only the CMS payload.
#[derive(Debug, Clone)]
pub struct PreparedSignature {
    /// The full PDF bytes, with the signature hole still empty.
    pub pdf_data: Vec<u8>,
    /// SHA-256 of the signed byte ranges (the CMS `message_digest` value).
    pub digest: Vec<u8>,
    /// Absolute offset of the `/Contents` hex window.
    pub hex_start: usize,
    /// Absolute offset just past the hex window.
    pub hex_end: usize,
}

// ----------------------------------------------------------
// -- ETSI EN 319 122-1 signature-policy-identifier --
// ----------------------------------------------------------

/// id-aa-ets-sigPolicyId
pub const _SIG_POLICY_ID_OID: &str = "1.2.840.113549.1.9.16.2.15";
/// id-spq-ets-uri
pub const _SPURI_OID: &str = "1.2.840.113549.1.9.16.5.1";

/// asn1crypto `algos.DigestAlgorithm` (parameters are always absent here).
#[derive(Debug, Clone, PartialEq)]
pub struct DigestAlgorithm {
    /// The algorithm name, as asn1crypto identifies hashes ("sha256", ...).
    pub algorithm: String,
}

impl DigestAlgorithm {
    pub fn new(algorithm: &str) -> DigestAlgorithm {
        DigestAlgorithm {
            algorithm: algorithm.to_string(),
        }
    }
}

/// asn1crypto `_OtherHashAlgAndValue`.
#[derive(Debug, Clone, PartialEq)]
pub struct _OtherHashAlgAndValue {
    pub hash_algorithm: DigestAlgorithm,
    pub hash_value: Vec<u8>,
}

/// asn1crypto `_SigPolicyQualifierInfo` (the `_oid_specs` map only knows the
/// `spuri` qualifier, an IA5String URI).
#[derive(Debug, Clone, PartialEq)]
pub struct _SigPolicyQualifierInfo {
    /// `_SigPolicyQualifierId`, `"spuri"` for the URIs we write.
    pub sig_policy_qualifier_id: String,
    pub qualifier: Option<String>,
}

pub type _SigPolicyQualifiers = Vec<_SigPolicyQualifierInfo>;

/// asn1crypto `_SignaturePolicyId`.
#[derive(Debug, Clone, PartialEq)]
pub struct _SignaturePolicyId {
    pub sig_policy_id: String,
    pub sig_policy_hash: _OtherHashAlgAndValue,
    pub sig_policy_qualifiers: Option<_SigPolicyQualifiers>,
}

pub type _SetOfSignaturePolicyId = Vec<_SignaturePolicyId>;

// ----------------------------------------------------------
// -- ETSI EN 319 122-1 commitment-type-indication --
// ----------------------------------------------------------

/// id-aa-ets-commitmentType
pub const _COMMITMENT_TYPE_OID: &str = "1.2.840.113549.1.9.16.2.16";

/// The standard commitment types a signer can make (RFC 5126 / ETSI EN 319
/// 122-1, id-cti arc): what signing the data means. Pass one to
/// [`CommitmentType`].
pub struct CommitmentTypeId;

impl CommitmentTypeId {
    pub const PROOF_OF_ORIGIN: &'static str = "1.2.840.113549.1.9.16.6.1";
    pub const PROOF_OF_RECEIPT: &'static str = "1.2.840.113549.1.9.16.6.2";
    pub const PROOF_OF_DELIVERY: &'static str = "1.2.840.113549.1.9.16.6.3";
    pub const PROOF_OF_SENDER: &'static str = "1.2.840.113549.1.9.16.6.4";
    pub const PROOF_OF_APPROVAL: &'static str = "1.2.840.113549.1.9.16.6.5";
    pub const PROOF_OF_CREATION: &'static str = "1.2.840.113549.1.9.16.6.6";
}

#[derive(Debug, Clone, PartialEq)]
pub struct _CommitmentTypeQualifier {
    pub commitment_qualifier_id: String,
    /// Raw DER, as the expected ASN.1 structure varies by OID.
    pub qualifier: Option<Vec<u8>>,
}

pub type _CommitmentTypeQualifiers = Vec<_CommitmentTypeQualifier>;

#[derive(Debug, Clone, PartialEq)]
pub struct _CommitmentTypeIndication {
    pub commitment_type_id: String,
    pub commitment_type_qualifiers: Option<_CommitmentTypeQualifiers>,
}

pub type _SetOfCommitmentTypeIndication = Vec<_CommitmentTypeIndication>;

// ----------------------------------------------------------
// CMS value model (asn1crypto `cms` stand-in)
// ----------------------------------------------------------

/// asn1crypto `tsp.ESSCertIDv2`.
#[derive(Debug, Clone, PartialEq)]
pub struct EssCertIDv2 {
    pub hash_algorithm: DigestAlgorithm,
    pub cert_hash: Vec<u8>,
}

/// asn1crypto `tsp.SigningCertificateV2`.
#[derive(Debug, Clone, PartialEq)]
pub struct SigningCertificateV2 {
    pub certs: Vec<EssCertIDv2>,
}

/// asn1crypto `cms.CMSAlgorithmProtection`.
#[derive(Debug, Clone, PartialEq)]
pub struct CmsAlgorithmProtection {
    /// `mac_algorithm` is always None here.
    pub digest_algorithm: DigestAlgorithm,
    /// The `SignedDigestAlgorithm` name (e.g. "sha256_rsa").
    pub signature_algorithm: String,
}

/// One value of a [`CmsAttribute`].
#[derive(Debug, Clone, PartialEq)]
pub enum CmsAttributeValue {
    /// `content_type: 'data'`
    Data,
    AlgorithmProtection(CmsAlgorithmProtection),
    MessageDigest(Vec<u8>),
    SigningCertificateV2(SigningCertificateV2),
    SignaturePolicyIdentifier(_SetOfSignaturePolicyId),
    CommitmentTypeIndication(_SetOfCommitmentTypeIndication),
}

/// asn1crypto `cms.CMSAttribute`.
#[derive(Debug, Clone, PartialEq)]
pub struct CmsAttribute {
    /// The attribute type name, as asn1crypto names it.
    pub attr_type: String,
    pub values: Vec<CmsAttributeValue>,
}

/// asn1crypto `cms.CMSAttributes` (a SET OF CMSAttribute).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CmsAttributes(pub Vec<CmsAttribute>);

impl CmsAttributes {
    /// The DER encoding the CMS signature value is computed over; an external
    /// signer must sign `hashlib.new(hash_algo, attrs.dump())`.
    pub fn dump(&self) -> OdooResult<Vec<u8>> {
        let _ = self;
        todo!(
            "TODO(port): signature.py:373 CmsAttributes::dump needs a DER encoder \
             (the `cms`/`der` crates are not in the dependency list)"
        );
    }
}

/// asn1crypto `cms.SignerInfo`.
#[derive(Debug, Clone)]
pub struct SignerInfo {
    pub version: String,
    pub digest_algorithm: DigestAlgorithm,
    /// The `SignedDigestAlgorithm` name (e.g. "sha256_rsa").
    pub signature_algorithm: String,
    pub signature: Vec<u8>,
    pub sid: IssuerAndSerialNumber,
    pub signed_attrs: CmsAttributes,
}

/// asn1crypto `cms.IssuerAndSerialNumber`.
#[derive(Debug, Clone)]
pub struct IssuerAndSerialNumber {
    /// Full DER of the issuer Name.
    pub issuer: Vec<u8>,
    /// The serial number in decimal (ASN.1 INTEGERs are arbitrary precision).
    pub serial_number: String,
}

/// asn1crypto `cms.SignedData`.
#[derive(Debug, Clone)]
pub struct SignedData {
    pub version: String,
    pub digest_algorithms: Vec<DigestAlgorithm>,
    /// `encap_content_info.content_type` (the content itself is absent: the
    /// signature is detached).
    pub encap_content_type: String,
    pub certificates: Vec<X509Certificate>,
    pub signer_infos: Vec<SignerInfo>,
}

/// asn1crypto `cms.ContentInfo`.
#[derive(Debug, Clone)]
pub struct CmsContentInfo {
    pub content_type: String,
    pub content: SignedData,
}

impl CmsContentInfo {
    /// The DER encoding injected into the `/Contents` hex window.
    pub fn dump(&self) -> OdooResult<Vec<u8>> {
        let _ = self;
        todo!(
            "TODO(port): signature.py:437 CmsContentInfo::dump needs a DER encoder \
             (the `cms`/`der` crates are not in the dependency list)"
        );
    }
}

// ----------------------------------------------------------
// Certificate stand-in (asn1crypto `x509.Certificate`)
// ----------------------------------------------------------

/// The parsed pieces of an X.509 certificate the signature code needs.
///
/// `asn1crypto`/`cryptography` are not available; a mini DER reader
/// ([`crate::pdf::asn1`]) extracts the subject common name, the issuer name,
/// the serial number and the public-key algorithm.
#[derive(Debug, Clone)]
pub struct X509Certificate {
    /// The full DER encoding (`certificate.dump()`).
    der: Vec<u8>,
    /// The SubjectPublicKeyInfo algorithm family, e.g. "rsa" / "ec" (the
    /// values asn1crypto's `public_key.algorithm` returns).
    public_key_algorithm: Option<String>,
    /// Full DER of the issuer Name.
    issuer: Vec<u8>,
    /// The serial number, in decimal.
    serial_number: String,
}

impl X509Certificate {
    /// `x509.Certificate.load(der)`.
    pub fn from_der(der: &[u8]) -> OdooResult<X509Certificate> {
        let info = asn1::certificate_info(der)?;
        Ok(X509Certificate {
            der: der.to_vec(),
            public_key_algorithm: info.public_key_algorithm.as_deref().and_then(key_family_from_oid),
            issuer: info.issuer_der,
            serial_number: info.serial_number,
        })
    }

    /// `certificate.dump()`: the DER encoding.
    pub fn dump(&self) -> &[u8] {
        &self.der
    }

    /// `certificate.public_key.algorithm`; fails like Python when the key
    /// could not be read.
    pub fn public_key_algorithm(&self) -> OdooResult<&str> {
        self.public_key_algorithm.as_deref().ok_or_else(|| {
            OdooError::internal("Failed to read certificate key: unknown public key algorithm")
        })
    }

    /// Full DER of the issuer Name.
    pub fn issuer(&self) -> &[u8] {
        &self.issuer
    }

    /// `certificate.serial_number`, in decimal.
    pub fn serial_number(&self) -> &str {
        &self.serial_number
    }
}

// ----------------------------------------------------------
// Signature policy and commitment type
// ----------------------------------------------------------

/// The signature policy a signature is created under, referenced by the CMS
/// `signature-policy-identifier` signed attribute (ETSI EN 319 122-1).
#[derive(Debug, Clone, PartialEq)]
pub struct SignaturePolicy {
    /// The policy identifier published by the policy authority.
    pub oid: String,
    /// Where the policy document is published (the SPURI qualifier), if any.
    pub uri: Option<String>,
    /// Hash of the policy document, empty when the authority publishes no
    /// machine-processable form to hash against.
    pub digest: Vec<u8>,
    /// The algorithm of `digest`.
    pub digest_algorithm: String,
}

impl SignaturePolicy {
    /// The policy a signing service declares, or None when it declares none.
    ///
    /// * `policy_data`: `{'oid', 'uri', 'digest' (standard Base64), 'digest_algorithm'}`
    ///
    /// A `digest` that is not valid Base64 yields None here, while Python
    /// raises `binascii.Error` out of `b64decode`.
    pub fn from_policy_data(policy_data: Option<&Value>) -> Option<SignaturePolicy> {
        let policy_data = policy_data?;
        if !policy_data.is_truthy() {
            return None;
        }
        let oid = policy_data.str("oid").ok()?.to_string();
        let uri = policy_data.opt_str("uri").ok().flatten().map(str::to_string);
        let digest = match policy_data.opt_str("digest").ok().flatten() {
            Some(digest) if !digest.is_empty() => base64::engine::general_purpose::STANDARD.decode(digest).ok()?,
            _ => Vec::new(),
        };
        let digest_algorithm = policy_data
            .opt_str("digest_algorithm")
            .ok()
            .flatten()
            .map(str::to_string)
            .unwrap_or_else(|| "sha256".to_string());
        Some(SignaturePolicy {
            oid,
            uri,
            digest,
            digest_algorithm,
        })
    }

    /// The `signature_policy_identifier` CMS attribute.
    pub(crate) fn _to_attribute(&self) -> CmsAttribute {
        let mut policy_id = _SignaturePolicyId {
            sig_policy_id: self.oid.clone(),
            sig_policy_hash: _OtherHashAlgAndValue {
                hash_algorithm: DigestAlgorithm::new(&self.digest_algorithm),
                hash_value: self.digest.clone(),
            },
            sig_policy_qualifiers: None,
        };
        if let Some(uri) = &self.uri {
            policy_id.sig_policy_qualifiers = Some(vec![_SigPolicyQualifierInfo {
                sig_policy_qualifier_id: "spuri".to_string(),
                qualifier: Some(uri.clone()),
            }]);
        }
        CmsAttribute {
            attr_type: "signature_policy_identifier".to_string(),
            values: vec![CmsAttributeValue::SignaturePolicyIdentifier(vec![policy_id])],
        }
    }
}

/// The commitment a signer makes by signing (ETSI EN 319 122-1
/// commitment-type-indication): what the signature means (approval, origin,
/// receipt, ...).
#[derive(Debug, Clone, PartialEq)]
pub struct CommitmentType {
    /// The commitment type identifier (e.g. [`CommitmentTypeId::PROOF_OF_APPROVAL`]).
    pub oid: String,
    /// Optional pairs of `(qualifier_oid_string, raw_der_bytes)` to attach
    /// extra context to the commitment. The value must be raw DER, as the
    /// expected ASN.1 structure varies by OID.
    pub qualifiers: Vec<(String, Vec<u8>)>,
}

impl CommitmentType {
    /// The `commitment_type_indication` CMS attribute.
    pub(crate) fn _to_attribute(&self) -> CmsAttribute {
        let indication = _CommitmentTypeIndication {
            commitment_type_id: self.oid.clone(),
            commitment_type_qualifiers: if self.qualifiers.is_empty() {
                None
            } else {
                Some(self
                    .qualifiers
                    .iter()
                    .map(|(qualifier_oid, der_value)| _CommitmentTypeQualifier {
                        commitment_qualifier_id: qualifier_oid.clone(),
                        qualifier: Some(der_value.clone()),
                    })
                    .collect())
            },
        };
        CmsAttribute {
            attr_type: "commitment_type_indication".to_string(),
            values: vec![CmsAttributeValue::CommitmentTypeIndication(vec![indication])],
        }
    }
}

pub const DEFAULT_DIGEST_ALGORITHM: &str = "sha256";

/// asn1crypto identifies a hash by name; map the names we support to a Rust
/// implementation (the `_VERIFICATION_HASHES` table of the Python module).
fn digest_by_name(hash_algo: &str, data: &[u8]) -> OdooResult<Vec<u8>> {
    match hash_algo {
        "sha1" => Ok(Sha1::digest(data).to_vec()),
        "sha256" => Ok(Sha256::digest(data).to_vec()),
        "sha384" => Ok(Sha384::digest(data).to_vec()),
        "sha512" => Ok(Sha512::digest(data).to_vec()),
        other => Err(OdooError::internal(format!(
            "unsupported digest algorithm: {other}"
        ))),
    }
}

/// The `public_key.algorithm` names asn1crypto returns, by SubjectPublicKeyInfo
/// algorithm OID. Unknown OIDs stay unparsed, like a certificate asn1crypto
/// cannot classify.
fn key_family_from_oid(oid: &str) -> Option<String> {
    match oid {
        "1.2.840.113549.1.1.1" => Some("rsa".to_string()), // rsaEncryption
        "1.2.840.10045.2.1" => Some("ec".to_string()),     // id-ecPublicKey
        "1.3.101.112" => Some("ed25519".to_string()),      // id-Ed25519
        "1.2.840.10040.4.1" => Some("dsa".to_string()),    // id-dsa
        _ => None,
    }
}

/// `_SIGNATURE_ALGORITHM_FAMILIES`: a certificate's public-key type fixes the
/// signature family.
const _SIGNATURE_ALGORITHM_FAMILIES: [(&str, &str); 2] = [("rsa", "rsa"), ("ec", "ecdsa")];

/// The CMS signed-digest algorithm name pairing `hash_algo` with the
/// certificate's signature family (e.g. `sha256_ecdsa`).
///
/// A certificate's public-key type fixes the family (an EC key can only
/// produce ECDSA signatures, an RSA key only RSA ones). Unsupported key types
/// fail and raises an error.
pub fn _signed_digest_algorithm(signer_cert: &X509Certificate, hash_algo: &str) -> OdooResult<String> {
    let key_type = signer_cert.public_key_algorithm().map_err(|e| {
        OdooError::internal(format!("Failed to read certificate key: {e}"))
    })?;

    let key_family = _SIGNATURE_ALGORITHM_FAMILIES
        .iter()
        .find(|(name, _)| *name == key_type)
        .map(|(_, family)| *family)
        .ok_or_else(|| OdooError::internal(format!("Unsupported signing key type: {key_type}")))?;

    Ok(format!("{hash_algo}_{key_family}"))
}

/// Builds the CMS signed attributes (RFC 5652, Section 5.3) covering the
/// document digest.
///
/// The CMS signature value is computed over the DER encoding of these
/// attributes, so an external signer must sign
/// `hashlib.new(hash_algo, attrs.dump())`.
///
/// * `digest`: the `hash_algo` hash of the signed PDF byte ranges.
/// * `signer_cert`: the signer's certificate, bound to the signature through
///   the ESS signing-certificate-v2 attribute (RFC 5035).
/// * `signature_policy`: the policy the signature commits to, when the signer
///   must reference one explicitly (e.g. a qualified signature).
/// * `commitment_type`: the commitment the signer makes, encoded as a
///   commitment-type-indication.
/// * `hash_algo`: the digest algorithm (asn1crypto name) used throughout the
///   signature. It must match `digest` and the algorithm the signer applies.
pub fn build_signed_attributes(
    digest: &[u8],
    signer_cert: &X509Certificate,
    signature_policy: Option<&SignaturePolicy>,
    commitment_type: Option<&CommitmentType>,
    hash_algo: &str,
) -> OdooResult<CmsAttributes> {
    // For a PAdES baseline signature (ETSI EN 319 142-1) the signing time is
    // carried by the signature dictionary's `/M` entry, and the `signing-time`
    // attribute must not also be present when `/M` conveys the time.
    let mut attributes = vec![
        CmsAttribute {
            attr_type: "content_type".to_string(),
            values: vec![CmsAttributeValue::Data],
        },
        CmsAttribute {
            attr_type: "cms_algorithm_protection".to_string(),
            values: vec![CmsAttributeValue::AlgorithmProtection(CmsAlgorithmProtection {
                digest_algorithm: DigestAlgorithm::new(hash_algo),
                signature_algorithm: _signed_digest_algorithm(signer_cert, hash_algo)?,
            })],
        },
        CmsAttribute {
            attr_type: "message_digest".to_string(),
            values: vec![CmsAttributeValue::MessageDigest(digest.to_vec())],
        },
        // The ESS signing-certificate-v2 structures live in asn1crypto's tsp module
        CmsAttribute {
            attr_type: "signing_certificate_v2".to_string(),
            values: vec![CmsAttributeValue::SigningCertificateV2(SigningCertificateV2 {
                certs: vec![EssCertIDv2 {
                    hash_algorithm: DigestAlgorithm::new(hash_algo),
                    cert_hash: digest_by_name(hash_algo, signer_cert.dump())?,
                }],
            })],
        },
    ];
    if let Some(signature_policy) = signature_policy {
        attributes.push(signature_policy._to_attribute());
    }
    if let Some(commitment_type) = commitment_type {
        attributes.push(commitment_type._to_attribute());
    }
    Ok(CmsAttributes(attributes))
}

/// The subject common name of the leaf certificate of a PEM chain, or None.
///
/// * `certificate_pem`: PEM bytes of a certificate chain, leaf first.
pub fn certificate_common_name(certificate_pem: &[u8]) -> Option<String> {
    // pem.unarmor(certificate_pem, multiple=True): first BEGIN/END block.
    let begin_marker = "-----BEGIN CERTIFICATE-----";
    let end_marker = "-----END CERTIFICATE-----";
    let text = String::from_utf8_lossy(certificate_pem);
    let begin = text.find(begin_marker)? + begin_marker.len();
    let rest = &text[begin..];
    let end = rest.find(end_marker)?;
    let base64_body: String = rest[..end].chars().filter(|c| !c.is_whitespace()).collect();
    let der = base64::engine::general_purpose::STANDARD.decode(&base64_body).ok()?;
    let info = asn1::certificate_info(&der).ok()?;
    info.subject_common_name
}

/// The `(x0, y0, x1, y1)` of every signature widget showing an appearance on
/// `page`.
///
/// Python takes a pypdf page object; here the page is addressed through its
/// reader and object id.
pub fn visible_signature_rects(reader: &PdfReader, page_id: ObjectId) -> Vec<Rect> {
    let mut rects = Vec::new();
    let Ok(page) = doc_dict(&reader.document, page_id) else {
        return rects;
    };
    let annots = page
        .get_deref(b"Annots", &reader.document)
        .ok()
        .and_then(|annots| annots.as_array().ok())
        .map(|annots| annots.clone())
        .unwrap_or_default();
    for annotation in annots {
        let Some(annot_obj) = reader.dereference(&annotation) else {
            continue;
        };
        let Ok(annot_obj) = annot_obj.as_dict() else {
            continue;
        };
        let rect = match annot_obj.get(b"Rect").and_then(PdfObject::as_array) {
            Ok(rect) if rect.len() == 4 => rect,
            _ => continue,
        };
        let is_sig = annot_obj
            .get(b"FT")
            .and_then(PdfObject::as_name)
            .map(|field_type| field_type == b"Sig")
            .unwrap_or(false);
        if !is_sig {
            continue;
        }
        let (Some(y0), Some(y1)) = (rect[1].as_float().ok(), rect[3].as_float().ok()) else {
            continue;
        };
        if y1 - y0 > 0.0 {
            let coordinates: Option<Vec<f64>> = rect.iter().map(|c| c.as_float().ok().map(f64::from)).collect();
            if let Some([x0, y0, x1, y1]) = coordinates.map(|c| [c[0], c[1], c[2], c[3]]) {
                rects.push((x0, y0, x1, y1));
            }
        }
    }
    rects
}

/// Bottom-left `(x, y)` where the next signature appearance fits on page 1.
///
/// Appearances are laid out in rows from the bottom left of the page. Each one
/// goes to the right of the previous one, and a row that is full opens the
/// next one above it, so an appearance never covers another.
pub fn next_signature_appearance_origin(pdf_raw: &[u8], appearance_pdf: &PdfReader) -> OdooResult<(f64, f64)> {
    let margin = 20.0;
    let gap = 6.0;
    let appearance_page_id = *appearance_pdf
        .pages()
        .first()
        .ok_or_else(|| OdooError::internal("the appearance PDF has no page"))?;
    let appearance_box = get_page_media_box(appearance_pdf, appearance_page_id);
    let appearance_width = (appearance_box[2] - appearance_box[0]).abs();
    let appearance_height = (appearance_box[3] - appearance_box[1]).abs();

    let pdf_reader = PdfReader::new(pdf_raw)?;
    let page_id = *pdf_reader
        .pages()
        .first()
        .ok_or_else(|| OdooError::internal("the PDF has no page"))?;
    let page_box = get_page_media_box(&pdf_reader, page_id);
    let page_left = page_box[0] + margin;
    let page_right = page_box[2] - margin;
    let page_bottom = page_box[1] + margin;
    let page_top = page_box[3] - margin;
    let placed_rects = visible_signature_rects(&pdf_reader, page_id);

    let mut row_bottom = page_bottom;
    while row_bottom + appearance_height <= page_top {
        // the appearances this row runs into, ordered from left to right
        let row_top = row_bottom + appearance_height;
        let mut row_rects: Vec<Rect> = placed_rects
            .iter()
            .copied()
            .filter(|rect| rect.1 <= row_top && rect.3 >= row_bottom)
            .collect();
        row_rects.sort_by(|a, b| tuple_cmp(*a, *b));

        let mut x = page_left;
        for (rect_left, _rect_bottom, rect_right, _rect_top) in &row_rects {
            if *rect_left <= x + appearance_width && *rect_right >= x {
                x = *rect_right + gap; // taken, try again on the right of this one
            }
        }
        if x + appearance_width <= page_right {
            return Ok((x, row_bottom));
        }
        if row_rects.is_empty() {
            break; // wider than the page, no row can ever hold it
        }

        row_bottom = row_rects
            .iter()
            .map(|rect| rect.3)
            .fold(f64::NEG_INFINITY, f64::max)
            + gap; // the row is full, open the one above
    }

    Ok((page_left, page_bottom)) // the page is full, fall back to covering the first appearance
}

fn tuple_cmp(a: Rect, b: Rect) -> Ordering {
    for (left, right) in [(a.0, b.0), (a.1, b.1), (a.2, b.2), (a.3, b.3)] {
        match left.partial_cmp(&right) {
            Some(Ordering::Equal) => continue,
            other => return other.unwrap_or(Ordering::Equal),
        }
    }
    Ordering::Equal
}

/// Wraps a signature value and its signed attributes into a detached
/// PKCS#7/CMS structure (RFC 5652) ready to be injected into a PDF signature
/// field.
///
/// * `signed_attrs`: the attributes returned by [`build_signed_attributes`].
/// * `signature`: the raw signature over their DER encoding, computed with the
///   signer's key (ex: RSA PKCS#1 v1.5, ECDSA, etc...) over a `hash_algo`
///   digest.
/// * `signer_cert`: the signer's leaf certificate.
/// * `cert_chain`: optional intermediate certificates to embed.
/// * `hash_algo`: the digest algorithm (asn1crypto name) must match the one
///   used to build `signed_attrs`.
pub fn build_cms_signature(
    signed_attrs: &CmsAttributes,
    signature: &[u8],
    signer_cert: &X509Certificate,
    cert_chain: Option<&[X509Certificate]>,
    hash_algo: &str,
) -> OdooResult<CmsContentInfo> {
    let signer_info = SignerInfo {
        version: "v1".to_string(),
        digest_algorithm: DigestAlgorithm::new(hash_algo),
        signature_algorithm: _signed_digest_algorithm(signer_cert, hash_algo)?,
        signature: signature.to_vec(),
        sid: IssuerAndSerialNumber {
            issuer: signer_cert.issuer().to_vec(),
            serial_number: signer_cert.serial_number().to_string(),
        },
        signed_attrs: signed_attrs.clone(),
    };

    let mut certificates = vec![signer_cert.clone()];
    if let Some(cert_chain) = cert_chain {
        certificates.extend(cert_chain.iter().cloned());
    }

    Ok(CmsContentInfo {
        content_type: "signed_data".to_string(),
        content: SignedData {
            version: "v1".to_string(),
            digest_algorithms: vec![DigestAlgorithm::new(hash_algo)],
            encap_content_type: "data".to_string(),
            certificates,
            signer_infos: vec![signer_info],
        },
    })
}

/// Checks that `signature` is a valid signature over the DER encoding of the
/// signed attributes under the certificate's public key, using the algorithm
/// implied by the key type (RSA PKCS#1 v1.5 or ECDSA) and `hash_algo`.
///
/// Returns False on any mismatch or unsupported key type.
pub fn verify_signed_attributes(
    signed_attrs: &CmsAttributes,
    signature: &[u8],
    signer_cert: &X509Certificate,
    hash_algo: &str,
) -> OdooResult<bool> {
    let _ = (signed_attrs, signature, signer_cert, hash_algo);
    todo!(
        "TODO(port): signature.py:484 verify_signed_attributes needs the cryptography layer: \
         RSA PKCS#1 v1.5 verification (rsa crate) and ECDSA verification (p256/k256 crates); \
         no signature-verification crate is in the dependency list"
    );
}

// ----------------------------------------------------------
// PdfSigner
// ----------------------------------------------------------

/// Stand-in for the `ResCompany` record `PdfSigner` receives: the signing
/// certificate and key of `company.signing_certificate_id`. The ORM glue is
/// ported with the addons layer.
#[derive(Debug, Clone, Default)]
pub struct CompanySigningCredentials {
    /// `certificate.pem_certificate` (leaf, first) followed by the certificates
    /// of `certificate._get_certificate_chain()`, PEM bytes.
    pub certificate_chain_pem: Vec<Vec<u8>>,
    /// `certificate.private_key_id.content`, PEM bytes of the private key.
    pub private_key_pem: Option<Vec<u8>>,
}

/// Manages the cryptographic signing of PDF documents using incremental updates.
///
/// This class implements the **PAdES** (PDF Advanced Electronic Signatures)
/// standard basics. It performs the following operations:
///
/// 1.  **Modification:** modifies the document by adding a signature field via
///     a form (AcroForm) and optionally merges a visual overlay.
/// 2.  **Signing:** computes a cryptographic signature (PKCS#7/CMS).
/// 3.  **Injection:** inserts the signature into the file without invalidating
///     existing signatures (incremental update).
///
/// **References:**
/// This implementation adheres to the standards defined in:
///
/// * ISO 32000-1:2008
///   (https://opensource.adobe.com/dc-acrobat-sdk-docs/pdfstandards/PDF32000_2008.pdf)
///   (for the general structure of the PDF document).
/// * Digital Signatures in a PDF
///   (https://www.adobe.com/devnet-docs/acrobatetk/tools/DigSig/Acrobat_DigitalSignatures_in_PDF.pdf)
///   (for the specific structure of the signature dictionary).
pub struct PdfSigner {
    /// The raw bytes of the original PDF file.
    pub pdf_raw: Vec<u8>,
    /// The parsed reader of the current PDF state.
    pub pdf_reader: PdfReader,
    /// The Odoo company record containing the signing certificate/key.
    pub company: Option<CompanySigningCredentials>,
    /// The signing timestamp (defaults to now, UTC).
    pub signing_time: DateTime<Utc>,
}

impl PdfSigner {
    /// `PdfSigner(pdf_raw, company, signing_time)`.
    pub fn new(
        pdf_raw: &[u8],
        company: Option<CompanySigningCredentials>,
        signing_time: Option<DateTime<Utc>>,
    ) -> OdooResult<PdfSigner> {
        Ok(PdfSigner {
            pdf_raw: pdf_raw.to_vec(),
            pdf_reader: PdfReader::new(pdf_raw)?,
            company,
            signing_time: signing_time.unwrap_or_else(Utc::now),
        })
    }

    /// Checks if the PDF document contains at least one actively applied
    /// digital signature.
    pub fn pdf_contains_signature(&self) -> bool {
        // pypdf's get_fields returns an empty dict when there is no AcroForm.
        let form_fields = self.pdf_reader.get_fields().unwrap_or_default();
        for field in form_fields {
            if field.field_type.as_deref() == Some("/Sig") && field.has_value {
                return true;
            }
        }
        false
    }

    /// Inject a cryptographic digital signature into the PDF document.
    ///
    /// Computes the CMS payload locally using the company certificate and
    /// returns the completed signature.
    ///
    /// * `sig_overlay_pdf`: the parsed PDF widget to overlay as the signature
    ///   appearance.
    /// * `field_name`: the dictionary name for the signature field. If left as
    ///   `None`, a unique name of the form `"Odoo Signature <uuid>"` is
    ///   generated so re-signing the same document never collides with an
    ///   existing `/T` field.
    /// * `appearance_origin`: bottom-left `(x, y)` of the appearance on the
    ///   first page. Defaults to the top-right corner when omitted.
    ///
    /// Returns the signed PDF data, or None if cryptographic keys/dependencies
    /// are missing.
    pub fn sign_pdf(
        &mut self,
        sig_overlay_pdf: Option<&PdfReader>,
        field_name: Option<&str>,
        appearance_origin: Option<(f64, f64)>,
    ) -> OdooResult<Option<Vec<u8>>> {
        // `not load_pem_x509_certificate` (the cryptography import guard) has no
        // equivalent: the dependency is either present or the module does not exist.
        if self.company.is_none() {
            return Ok(None);
        }

        let Some(mut prepared) = self.write_signature_placeholder(sig_overlay_pdf, field_name, appearance_origin)?
        else {
            return Ok(None);
        };

        let cms_content_info = self._get_cms_object(&prepared.digest)?;
        let cms_der = cms_content_info.dump()?;

        Ok(Some(Self::fill_signature_placeholder(&mut prepared, &cms_der)?))
    }

    /// Write the signature increment and compute the digest to sign.
    ///
    /// Prepares the signature field, appends the incremental update, fills the
    /// `/ByteRange` and hashes the covered bytes.
    ///
    /// * `sig_overlay_pdf`: the parsed PDF widget to overlay as the signature
    ///   appearance.
    /// * `field_name`: the dictionary name for the signature field, see
    ///   [`PdfSigner::sign_pdf`].
    /// * `appearance_origin`: bottom-left `(x, y)` of the appearance, see
    ///   [`PdfSigner::sign_pdf`].
    ///
    /// Returns the prepared signature, or None if the PDF cannot host a
    /// signature.
    pub fn write_signature_placeholder(
        &mut self,
        sig_overlay_pdf: Option<&PdfReader>,
        field_name: Option<&str>,
        appearance_origin: Option<(f64, f64)>,
    ) -> OdooResult<Option<PreparedSignature>> {
        // Encrypted PDFs would end up corrupt: the new objects are written in
        // plaintext while the trailer still carries /Encrypt, so readers reject
        // the result.
        if self.pdf_reader.document.trailer.get(b"Encrypt").is_ok() {
            log::warn!("Skipping PDF signature: encrypted PDFs are not supported.");
            return Ok(None);
        }

        // Need at least one page to host the signature widget.
        if self.pdf_reader.pages().is_empty() {
            log::warn!("Skipping PDF signature: the PDF has no pages.");
            return Ok(None);
        }

        // Make the field name unique so re-signing the same document does not
        // produce duplicate /T entries (which break form validation in strict
        // viewers).
        let field_name = field_name
            .map(str::to_string)
            .unwrap_or_else(|| format!("Odoo Signature {}", uuid::Uuid::new_v4()));

        let mut incremented_objects: IncrementedObjects = Default::default();

        // 1. Normalize PDF annotations in case it wasn't signed before
        self._normalize_unsigned_pdf_annotations()?;

        // 2. Prepare the Signature Field Structure
        let mut wrapper = IndirectObjectsWrapper::new();
        let mut tracker = PlaceholderTracker::default();
        self._setup_form(
            &field_name,
            &mut incremented_objects,
            sig_overlay_pdf,
            appearance_origin,
            &mut wrapper,
            &mut tracker,
        )?;

        // 3. Write the Incremental Updated PDF, the placeholders record their own
        //    offsets while serializing
        let mut pdf_merger = IncrementalPdfMerge::new(&self.pdf_raw);
        pdf_merger.write_incremented_pdf(&self.pdf_reader, &mut incremented_objects, true, &wrapper, &mut tracker)?;

        // 4. Fill the /ByteRange and hash the covered bytes
        self._fill_byte_range_and_hash(pdf_merger.get_output_stream_value(), &tracker)
            .map(Some)
    }

    /// Inject a CMS payload into the reserved block of a prepared signature.
    ///
    /// * `prepared`: the prepared signature returned by
    ///   [`PdfSigner::write_signature_placeholder`].
    /// * `cms_der`: the DER encoding of the CMS signature object.
    ///
    /// Returns the final signed PDF bytes; fails if the CMS payload is too
    /// large for the reserved buffer.
    pub fn fill_signature_placeholder(prepared: &mut PreparedSignature, cms_der: &[u8]) -> OdooResult<Vec<u8>> {
        let signature_hex: Vec<u8> = cms_der
            .iter()
            .flat_map(|byte| format!("{byte:02X}").into_bytes())
            .collect();

        let max_hex_len = prepared.hex_end - prepared.hex_start;
        if signature_hex.len() > max_hex_len {
            return Err(OdooError::internal(format!(
                "CMS signature ({}) too large for hole ({})",
                signature_hex.len(),
                max_hex_len
            )));
        }

        prepared.pdf_data
            [prepared.hex_start..prepared.hex_start + signature_hex.len()]
            .copy_from_slice(&signature_hex);

        Ok(prepared.pdf_data.clone())
    }

    /// Prepares an unsigned PDF for sequential digital signing by normalizing
    /// annotations.
    ///
    /// If the document is already signed, this method safely exits to preserve
    /// the existing cryptographic hashes. For unsigned documents, it runs a
    /// discrete incremental update to force all page `/Annots` arrays into
    /// indirect objects.
    ///
    /// This structural normalization ensures that when subsequent signatures
    /// are applied, only the isolated annotation arrays are modified in the
    /// XRef table.
    fn _normalize_unsigned_pdf_annotations(&mut self) -> OdooResult<()> {
        if !self.pdf_contains_signature() {
            let mut pdf_merger = IncrementalPdfMerge::new(&self.pdf_raw);
            pdf_merger.normalize_pages_annotations_to_indirect()?;
            self.pdf_raw = pdf_merger.get_output_stream_value().to_vec();
            self.pdf_reader = PdfReader::new(&self.pdf_raw)?;
        }
        Ok(())
    }

    /// Configure the PDF `/AcroForm` and create the required Signature Field
    /// dictionaries.
    ///
    /// This method mutates the PDF object graph by injecting:
    /// 1. **AcroForm Dictionary:** enables forms and sets `SigFlags` to 3
    ///    (Signatures Exist | Append Only).
    /// 2. **Signature Field:** the core field definition (e.g., `/FT /Sig`).
    /// 3. **Visual Appearance:** if provided, embeds the `sig_overlay_pdf` as a
    ///    Form XObject widget.
    /// 4. **Signature Value:** a placeholder dictionary (`/Contents` and
    ///    `/ByteRange`) ready for cryptographic injection.
    ///
    /// Python returns the placeholder objects, which record their own offsets
    /// while serializing; here they are tracked through `tracker`.
    fn _setup_form(
        &self,
        field_name: &str,
        incremented_objects: &mut IncrementedObjects,
        sig_overlay_pdf: Option<&PdfReader>,
        appearance_origin: Option<(f64, f64)>,
        wrapper: &mut IndirectObjectsWrapper,
        tracker: &mut PlaceholderTracker,
    ) -> OdooResult<()> {
        let reader = &self.pdf_reader;
        let root_id = reader
            .document
            .trailer
            .get(b"Root")
            .and_then(PdfObject::as_reference)
            .map_err(|e| lopdf_err(format!("trailer has no {}", TK::ROOT), e))?;
        let catalog = live_slot(reader, incremented_objects, root_id);

        // 1. Setup the AcroForm
        let mut acro_form_originally_exist = false;
        let acro_form: SharedObject;
        let existing_acro_form = catalog
            .borrow()
            .as_dict()
            .ok()
            .and_then(|catalog| catalog.get(b"AcroForm").ok())
            .map(|acro_form| acro_form.clone());
        match existing_acro_form {
            None => {
                let mut acro_form_dict = PdfDictionary::new();
                acro_form_dict.set(IF::SIG_FLAGS.trim_start_matches('/'), 3i64);
                let reference = wrapper.add_object(PdfObject::Dictionary(acro_form_dict));
                let reference_id = reference.as_reference().map_err(|e| lopdf_err("bad reference", e))?;
                as_dict_mut(&mut catalog.borrow_mut())?
                    .set(CD::ACRO_FORM.trim_start_matches('/'), reference);
                acro_form = wrapper.get_object(reference_id)?;
            }
            Some(acro_ref) => {
                acro_form_originally_exist = true;
                acro_form = match &acro_ref {
                    PdfObject::Reference(id) => update_slot(reader, incremented_objects, *id),
                    PdfObject::Dictionary(dict) => {
                        // A direct /AcroForm is promoted to its own object so
                        // the mutations below go through one cell.
                        let reference = wrapper.add_object(PdfObject::Dictionary(dict.clone()));
                        let reference_id = reference.as_reference().map_err(|e| lopdf_err("bad reference", e))?;
                        as_dict_mut(&mut catalog.borrow_mut())?
                            .set(CD::ACRO_FORM.trim_start_matches('/'), reference);
                        wrapper.get_object(reference_id)?
                    }
                    _ => return Err(OdooError::internal("/AcroForm is not a dictionary")),
                };
                // Update flags: Allow Append Mode (Bit 2) | Signatures Exist (Bit 1) = 3
                let current_flags = acro_form
                    .borrow()
                    .as_dict()
                    .ok()
                    .and_then(|acro_form| acro_form.get(b"SigFlags").and_then(PdfObject::as_i64).ok());
                match current_flags {
                    None => {
                        as_dict_mut(&mut acro_form.borrow_mut())?.set(IF::SIG_FLAGS.trim_start_matches('/'), 3i64);
                    }
                    Some(current_flags) => {
                        as_dict_mut(&mut acro_form.borrow_mut())?
                            .set(IF::SIG_FLAGS.trim_start_matches('/'), current_flags | 3);
                    }
                }
            }
        }

        // 2. Define the signature annotation dictionary
        // We create a Widget Annotation that acts as the signature field.
        // Flags=132 (Print + Locked): Visible when printed, cannot be deleted by user.
        let page_id = *reader.pages().first().ok_or_else(|| OdooError::internal("the PDF has no page"))?;
        let mut signature_annotation = PdfDictionary::new();
        signature_annotation.set("FT", "Sig"); // Field Type: Signature
        signature_annotation.set("T", text_string(field_name));
        signature_annotation.set("Type", "Annot"); // Object Type: Annotation
        signature_annotation.set("Subtype", "Widget");
        signature_annotation.set("F", 132i64); // Flags: Print | Locked
        signature_annotation.set("P", PdfObject::Reference(page_id));

        // 3. Construct the visual appearance widget (optional)
        let signature_overlay_page = sig_overlay_pdf.and_then(|pdf| pdf.pages().first().copied());
        let content_stream = match (sig_overlay_pdf, signature_overlay_page) {
            (Some(overlay), Some(overlay_page_id)) => {
                if overlay.document.get_page_contents(overlay_page_id).is_empty() {
                    None
                } else {
                    overlay
                        .document
                        .get_page_content(overlay_page_id)
                        .map_err(|e| OdooError::internal(format!("could not read the overlay content: {e}")))
                        .ok()
                }
            }
            _ => None,
        };

        if let (Some(overlay), Some(overlay_page_id), Some(content)) =
            (sig_overlay_pdf, signature_overlay_page, content_stream)
        {
            // Extract the font dictionaries and formatting from the overlay
            let signature_resources = overlay
                .document
                .get_dictionary(overlay_page_id)
                .ok()
                .and_then(|page| page.get_deref(b"Resources", &overlay.document).ok())
                .and_then(|resources| resources.as_dict().ok())
                .map(|resources| resources.clone())
                .unwrap_or_default();

            // Determine the exact dimensions of the signature block
            let overlay_media_box = get_page_media_box(overlay, overlay_page_id);
            let calc_width = (overlay_media_box[2] - overlay_media_box[0]).abs();
            let calc_height = (overlay_media_box[3] - overlay_media_box[1]).abs();

            let rect: [f64; 4] = match appearance_origin {
                // Caller-driven placement from a bottom-left origin.
                Some((x1, y1)) => [x1, y1, x1 + calc_width, y1 + calc_height],
                None => {
                    // Calculate absolute coordinates on the first page (Top-Right
                    // placement)
                    let page_media_box = get_page_media_box(reader, page_id);
                    let (origin_x, origin_y) = (page_media_box[2], page_media_box[3]);
                    let margin = 20.0;

                    let x2 = (origin_x - margin) as i64;
                    let y2 = (origin_y - margin) as i64;
                    let x1 = (x2 as f64 - calc_width) as i64;
                    let y1 = (y2 as f64 - calc_height) as i64;
                    [x1 as f64, y1 as f64, x2 as f64, y2 as f64]
                }
            };

            // Build the Form XObject appearance stream dictionary
            // The /BBox uses local coordinates starting at (0,0) for the internal
            // drawing
            let mut appearance_dict = PdfDictionary::new();
            appearance_dict.set("Type", "XObject");
            appearance_dict.set("Subtype", "Form");
            appearance_dict.set(
                "BBox",
                vec![
                    0i64.into(),
                    0i64.into(),
                    PdfObject::from(calc_width),
                    PdfObject::from(calc_height),
                ],
            );
            appearance_dict.set("Resources", signature_resources);

            // Inject the raw drawing operations
            let signature_appearance_stream = PdfStream::new(appearance_dict, content);

            // Wrap the XObject in an Appearance Dictionary (/AP) under the Normal
            // (/N) state
            let mut signature_appearance = PdfDictionary::new();
            signature_appearance.set("N", signature_appearance_stream);

            // Bind the calculated position (/Rect) and the appearance (/AP) to the
            // Annotation
            signature_annotation.set(
                "Rect",
                vec![
                    PdfObject::from(rect[0]),
                    PdfObject::from(rect[1]),
                    PdfObject::from(rect[2]),
                    PdfObject::from(rect[3]),
                ],
            );
            signature_annotation.set("AP", signature_appearance);
        } else {
            // Invisible signature (Zero-width rect)
            signature_annotation.set(
                "Rect",
                vec![0i64.into(), 0i64.into(), 0i64.into(), 0i64.into()],
            );
        }

        // 4. Prepare the signature object placeholders.
        // The custom placeholder types own their serialization (so the
        // serialization form is independent of the PDF library) and record their
        // absolute byte offsets so we can fill them directly.
        let contents_placeholder = _SignatureContentsPlaceholder::new();
        let byte_range_placeholder = _ByteRangePlaceholder::new();

        let mut signature_object = PdfDictionary::new();
        signature_object.set("Type", "Sig");
        signature_object.set("Contents", contents_placeholder);
        signature_object.set("ByteRange", byte_range_placeholder);
        signature_object.set("Filter", "Adobe.PPKLite");
        signature_object.set("SubFilter", "ETSI.CAdES.detached");
        signature_object.set(
            "M",
            text_string(&self.signing_time.format("D:%Y%m%d%H%M%SZ").to_string()),
        );

        // Register objects with the temporary wrapper to get references
        let signature_annotation_ref = wrapper.add_object(PdfObject::Dictionary(signature_annotation));
        let signature_object_ref = wrapper.add_object(PdfObject::Dictionary(signature_object));

        // The signature dictionary is the object whose placeholders record their
        // offsets in the tracker during serialization.
        tracker.signature_object = Some(
            wrapper.get_object(signature_object_ref.as_reference().map_err(|e| lopdf_err("bad reference", e))?)?,
        );

        // Link signature value dict to the field dict
        let annotation_cell =
            wrapper.get_object(signature_annotation_ref.as_reference().map_err(|e| lopdf_err("bad reference", e))?)?;
        as_dict_mut(&mut annotation_cell.borrow_mut())?.set("V", signature_object_ref);

        // 5. Register the signature annotation in the AcroForm fields, and the
        //    page annotations

        // Add to /AcroForm /Fields
        let raw_fields = acro_form
            .borrow()
            .as_dict()
            .ok()
            .and_then(|acro_form| acro_form.get(b"Fields").ok())
            .map(|fields| fields.clone());
        match raw_fields {
            Some(PdfObject::Reference(raw_fields_id)) => {
                let fields_array = update_slot(reader, incremented_objects, raw_fields_id);
                as_array_mut(&mut fields_array.borrow_mut())?.push(signature_annotation_ref.clone());
            }
            raw_fields => {
                let mut raw_fields = raw_fields.unwrap_or(PdfObject::Array(Vec::new()));
                match &mut raw_fields {
                    PdfObject::Array(fields_array) => fields_array.push(signature_annotation_ref.clone()),
                    _ => return Err(OdooError::internal("/Fields is not an array")),
                }
                as_dict_mut(&mut acro_form.borrow_mut())?.set("Fields", raw_fields);
            }
        }

        // Add to Page /Annots
        let raw_annots = doc_dict(&reader.document, page_id)
            .ok()
            .and_then(|page| page.get(b"Annots").ok())
            .map(|annots| annots.clone());
        match raw_annots {
            Some(PdfObject::Reference(raw_annots_id)) => {
                let annots_array = update_slot(reader, incremented_objects, raw_annots_id);
                as_array_mut(&mut annots_array.borrow_mut())?.push(signature_annotation_ref);
            }
            raw_annots => {
                let mut raw_annots = raw_annots.unwrap_or(PdfObject::Array(Vec::new()));
                match &mut raw_annots {
                    PdfObject::Array(annots_array) => annots_array.push(signature_annotation_ref),
                    _ => return Err(OdooError::internal("page /Annots is neither an array nor a reference")),
                }
                let page = update_slot(reader, incremented_objects, page_id);
                as_dict_mut(&mut page.borrow_mut())?.set(PG::ANNOTS.trim_start_matches('/'), raw_annots);
            }
        }

        let root_entry = reader
            .document
            .trailer
            .get(b"Root")
            .and_then(PdfObject::as_reference)
            .map_err(|e| lopdf_err(format!("trailer has no {}", TK::ROOT), e))?;
        if !IndirectObjectsWrapper::is_wrapper_reference(root_entry) {
            // If Root is indirect, we must explicitly track it for the incremental
            // update (lopdf trailers always carry /Root as an indirect reference.)
            incremented_objects.insert(root_entry, catalog.clone());
        }

        if acro_form_originally_exist {
            let acro_ref = catalog
                .borrow()
                .as_dict()
                .ok()
                .and_then(|catalog| catalog.get(b"AcroForm").ok())
                .map(|acro_form| acro_form.clone());
            if let Some(PdfObject::Reference(acro_id)) = acro_ref {
                if !IndirectObjectsWrapper::is_wrapper_reference(acro_id) {
                    incremented_objects.insert(acro_id, acro_form);
                }
            }
        }

        Ok(())
    }

    /// Fills the `/ByteRange` placeholder in place and hashes the signed
    /// ranges.
    ///
    /// The offsets recorded by the placeholders during serialization locate the
    /// signature hole, which is excluded from the hash.
    ///
    /// * `pdf_data`: the complete PDF bytes containing the empty signature
    ///   fields.
    /// * `tracker`: the offsets the placeholders recorded while serializing.
    ///
    /// Returns the prepared signature awaiting its CMS payload; fails if the
    /// placeholders were not serialized.
    fn _fill_byte_range_and_hash(&self, pdf_data: &[u8], tracker: &PlaceholderTracker) -> OdooResult<PreparedSignature> {
        let (hex_start, hex_end) = match (tracker.hex_start, tracker.hex_end) {
            (Some(hex_start), Some(hex_end)) => (hex_start, hex_end),
            _ => {
                return Err(OdooError::internal(
                    "Signature placeholders were not serialized into the incremental update.",
                ))
            }
        };
        let (array_start, array_end) = match (tracker.byte_range_start, tracker.byte_range_end) {
            (Some(start), Some(end)) => (start, end),
            _ => {
                return Err(OdooError::internal(
                    "Signature placeholders were not serialized into the incremental update.",
                ))
            }
        };

        let mut pdf_buffer = pdf_data.to_vec();

        // Recover the placeholder slots from the offsets captured at write time
        let placeholder_len = array_end - array_start;

        // Calculate the signature byte-range values
        // val1: Start of file (always 0)
        // val2: Length of first chunk (up to the opening '<')
        // val3: Offset where second chunk starts (after the closing '>')
        // val4: Length of the second chunk (from val3 to EOF)
        let val1 = 0usize;
        let val2 = hex_start - 1; // The index of the '<'
        let val3 = hex_end + 1; // The index after the '>'
        let val4 = pdf_buffer.len() - val3;

        // Update the byte-range placeholder and space pad it by transforming
        // "[0 999...]" into "[0 123 456 789     ]",
        // This keeps the total length IDENTICAL and valid.
        let prefix = format!("[{val1} {val2} {val3} ").into_bytes();
        let suffix = b"]";

        // Calculate how much room is left for the last number
        // Total Available - Prefix length - Suffix length
        let available_len_for_val4 = placeholder_len - prefix.len() - suffix.len();
        let val4_digits = val4.to_string();

        if available_len_for_val4 < val4_digits.len() {
            return Err(OdooError::internal(format!(
                "Not enough space! Need {}, have {}",
                val4_digits.len(),
                available_len_for_val4
            )));
        }

        // Format val4 with trailing spaces
        let mut new_range_str = prefix;
        new_range_str.extend(format!("{val4:<width$}", width = available_len_for_val4).into_bytes());
        new_range_str.extend_from_slice(suffix);

        // Overwrite the buffer
        pdf_buffer.splice(array_start..array_end, new_range_str);

        // We take every byte except the actual signature hex between
        // hex_start-1 and hex_end+1
        let mut data_to_hash = Vec::with_capacity(val2 + val4);
        data_to_hash.extend_from_slice(&pdf_buffer[val1..val1 + val2]);
        data_to_hash.extend_from_slice(&pdf_buffer[val3..val3 + val4]);
        let digest = Sha256::digest(&data_to_hash).to_vec();

        Ok(PreparedSignature {
            pdf_data: pdf_buffer,
            digest,
            hex_start,
            hex_end,
        })
    }

    /// Computes the detached CMS signature payload from the company
    /// certificate.
    ///
    /// * `digest`: the SHA-256 hash of the relevant PDF byte ranges.
    ///
    /// Returns a CMS object populated with the signature data, or None if the
    /// company has no valid certificate configured.
    fn _get_cms_object(&self, digest: &[u8]) -> OdooResult<CmsContentInfo> {
        let _ = digest;
        todo!(
            "TODO(port): signature.py:938 PdfSigner._get_cms_object loads the company key and \
             certificate (load_pem_private_key/x509) and signs the signed attributes \
             (RSA PKCS#1 v1.5 over SHA-256); needs the rsa/x509 crates"
        );
    }

    /// Retrieves and deserializes the private key and certificate from the
    /// company record.
    ///
    /// Returns a tuple `(private_key, leaf_certificate, certificate_chain)`.
    /// Returns `(None, None, None)` if the company has no valid certificate
    /// configured.
    fn _load_key_and_certificates(
        &self,
    ) -> OdooResult<(Option<Vec<u8>>, Option<X509Certificate>, Option<Vec<X509Certificate>>)> {
        let _ = &self.company;
        todo!(
            "TODO(port): signature.py:969 PdfSigner._load_key_and_certificates decodes the PEM \
             private key (load_pem_private_key needs the rsa/pkcs8 crates) and the \
             certificate chain (load_pem_x509_certificate needs the x509-cert crate)"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- DER helpers to build a minimal certificate ----

    fn tlv(tag: u8, content: &[u8]) -> Vec<u8> {
        let mut out = vec![tag];
        let length = content.len();
        if length < 0x80 {
            out.push(length as u8);
        } else {
            let bytes = length.to_be_bytes();
            let start = bytes.iter().position(|&b| b != 0).unwrap_or(bytes.len() - 1);
            let significant = &bytes[start..];
            out.push(0x80 | significant.len() as u8);
            out.extend_from_slice(significant);
        }
        out.extend_from_slice(content);
        out
    }

    fn sequence(items: &[&[u8]]) -> Vec<u8> {
        let mut content = Vec::new();
        for item in items {
            content.extend_from_slice(item);
        }
        tlv(0x30, &content)
    }

    fn oid(dotted: &str) -> Vec<u8> {
        let parts: Vec<u32> = dotted.split('.').map(|p| p.parse().unwrap()).collect();
        let mut bytes = vec![(parts[0] * 40 + parts[1]) as u8];
        for &part in &parts[2..] {
            let mut value = part;
            let mut encoded = vec![(value % 128) as u8];
            value /= 128;
            while value > 0 {
                encoded.push(((value % 128) as u8) | 0x80);
                value /= 128;
            }
            encoded.reverse();
            bytes.extend(encoded);
        }
        tlv(0x06, &bytes)
    }

    const OID_COMMON_NAME: &str = "2.5.4.3";
    const OID_RSA: &str = "1.2.840.113549.1.1.1";
    const OID_EC: &str = "1.2.840.10045.2.1";

    /// A minimal but well-formed certificate with the given subject CN and
    /// RSA public-key algorithm.
    fn test_certificate_der(cn: &str) -> Vec<u8> {
        let version = tlv(0xA0, &tlv(0x02, &[0x02]));
        let serial = tlv(0x02, &[0x2A]); // 42
        let algorithm = sequence(&[&oid(OID_RSA)]);
        let name = |cn: &str| -> Vec<u8> {
            let atv = sequence(&[&oid(OID_COMMON_NAME), &tlv(0x0C, cn.as_bytes())]);
            let rdn = tlv(0x31, &atv);
            sequence(&[&rdn])
        };
        let issuer = name("Test Issuer");
        let validity = sequence(&[&tlv(0x17, b"240101000000Z"), &tlv(0x17, b"250101000000Z")]);
        let subject = name(cn);
        let spki = sequence(&[&algorithm]);
        let tbs = sequence(&[&version, &serial, &algorithm, &issuer, &validity, &subject, &spki]);
        sequence(&[&tbs, &algorithm, &tlv(0x03, &[0x00])])
    }

    fn pem_wrap(der: &[u8]) -> Vec<u8> {
        use base64::Engine;
        let encoded = base64::engine::general_purpose::STANDARD.encode(der);
        let mut pem = String::from("-----BEGIN CERTIFICATE-----\n");
        pem.push_str(&encoded);
        pem.push_str("\n-----END CERTIFICATE-----\n");
        pem.into_bytes()
    }

    // ---- tests ----

    #[test]
    fn signed_digest_algorithm_names_the_family() {
        let cert = X509Certificate::from_der(&test_certificate_der("Odoo")).unwrap();
        assert_eq!(cert.public_key_algorithm(), Ok("rsa"));
        assert_eq!(_signed_digest_algorithm(&cert, "sha256"), Ok("sha256_rsa".to_string()));
        assert_eq!(cert.serial_number(), "42");
    }

    #[test]
    fn signed_digest_algorithm_rejects_unknown_keys() {
        let ec_algorithm = sequence(&[&oid(OID_EC)]);
        let algorithm = ec_algorithm;
        let name = |cn: &str| -> Vec<u8> {
            let atv = sequence(&[&oid(OID_COMMON_NAME), &tlv(0x0C, cn.as_bytes())]);
            sequence(&[&tlv(0x31, &atv)])
        };
        let tbs = sequence(&[
            &tlv(0x02, &[0x01, 0x01]),
            &algorithm,
            &name("Ec Signer"),
            &sequence(&[&tlv(0x17, b"240101000000Z"), &tlv(0x17, b"250101000000Z")]),
            &name("Ec Signer"),
            &sequence(&[&algorithm]),
        ]);
        let der = sequence(&[&tbs, &algorithm, &tlv(0x03, &[0x00])]);
        let cert = X509Certificate::from_der(&der).unwrap();
        assert_eq!(cert.public_key_algorithm(), Ok("ec"));
        assert_eq!(
            _signed_digest_algorithm(&cert, "sha256"),
            Ok("sha256_ecdsa".to_string())
        );
    }

    #[test]
    fn certificate_common_name_reads_the_pem_leaf() {
        let pem = pem_wrap(&test_certificate_der("Odoo Signer"));
        assert_eq!(certificate_common_name(&pem), Some("Odoo Signer".to_string()));
        assert_eq!(certificate_common_name(b"not a certificate"), None);
        assert_eq!(certificate_common_name(b""), None);
    }

    #[test]
    fn build_signed_attributes_shape() {
        let cert = X509Certificate::from_der(&test_certificate_der("Odoo")).unwrap();
        let attrs = build_signed_attributes(&[0x42; 32], &cert, None, None, "sha256").unwrap();
        let types: Vec<&str> = attrs.0.iter().map(|a| a.attr_type.as_str()).collect();
        assert_eq!(
            types,
            vec!["content_type", "cms_algorithm_protection", "message_digest", "signing_certificate_v2"]
        );
        // the message digest attribute carries the document digest
        match &attrs.0[2].values[0] {
            CmsAttributeValue::MessageDigest(digest) => assert_eq!(digest, &[0x42; 32]),
            other => panic!("unexpected attribute value: {other:?}"),
        }
        // the cert hash is the sha256 of the certificate DER
        match &attrs.0[3].values[0] {
            CmsAttributeValue::SigningCertificateV2(v2) => {
                assert_eq!(v2.certs[0].cert_hash, Sha256::digest(cert.dump()).to_vec());
            }
            other => panic!("unexpected attribute value: {other:?}"),
        }

        // policy and commitment type extend the attribute set
        let policy = SignaturePolicy {
            oid: _SIG_POLICY_ID_OID.to_string(),
            uri: Some("https://policy.example/uri".to_string()),
            digest: vec![0x11; 4],
            digest_algorithm: "sha256".to_string(),
        };
        let commitment = CommitmentType {
            oid: CommitmentTypeId::PROOF_OF_APPROVAL.to_string(),
            qualifiers: Vec::new(),
        };
        let attrs = build_signed_attributes(&[0x42; 32], &cert, Some(&policy), Some(&commitment), "sha256").unwrap();
        let types: Vec<&str> = attrs.0.iter().map(|a| a.attr_type.as_str()).collect();
        assert_eq!(
            types,
            vec![
                "content_type",
                "cms_algorithm_protection",
                "message_digest",
                "signing_certificate_v2",
                "signature_policy_identifier",
                "commitment_type_indication",
            ]
        );
        match &attrs.0[4].values[0] {
            CmsAttributeValue::SignaturePolicyIdentifier(policies) => {
                assert_eq!(policies[0].sig_policy_id, _SIG_POLICY_ID_OID);
                assert_eq!(
                    policies[0].sig_policy_qualifiers.as_ref().unwrap()[0].sig_policy_qualifier_id,
                    "spuri"
                );
            }
            other => panic!("unexpected attribute value: {other:?}"),
        }
    }

    #[test]
    fn signature_policy_from_policy_data() {
        assert!(SignaturePolicy::from_policy_data(None).is_none());
        assert!(SignaturePolicy::from_policy_data(Some(&v!({}))).is_none());
        let policy = SignaturePolicy::from_policy_data(Some(&v!({
            "oid": "1.2.840.113549.1.9.16.2.15",
            "uri": "https://example/contract.pdf",
            "digest": "QUJD", // "ABC"
            "digest_algorithm": "sha384",
        })))
        .unwrap();
        assert_eq!(policy.oid, _SIG_POLICY_ID_OID);
        assert_eq!(policy.uri.as_deref(), Some("https://example/contract.pdf"));
        assert_eq!(policy.digest, b"ABC");
        assert_eq!(policy.digest_algorithm, "sha384");

        // digest_algorithm defaults to sha256, digest to empty
        let policy = SignaturePolicy::from_policy_data(Some(&v!({"oid": "1.2"}))).unwrap();
        assert_eq!(policy.digest_algorithm, "sha256");
        assert!(policy.digest.is_empty());
        assert!(policy.uri.is_none());
    }

    #[test]
    fn cms_attributes_dump_is_not_ported_yet() {
        let attrs = CmsAttributes(vec![CmsAttribute {
            attr_type: "content_type".to_string(),
            values: vec![CmsAttributeValue::Data],
        }]);
        // dump() is a documented todo!() until a DER encoder is available.
        let result = std::panic::catch_unwind(move || {
            let _ = attrs.dump();
        });
        assert!(result.is_err());
    }

    #[test]
    fn build_cms_signature_structures() {
        let cert = X509Certificate::from_der(&test_certificate_der("Odoo")).unwrap();
        let signed_attrs = build_signed_attributes(&[0x42; 32], &cert, None, None, "sha256").unwrap();
        let info = build_cms_signature(&signed_attrs, &[0xAA; 8], &cert, None, "sha256").unwrap();
        assert_eq!(info.content_type, "signed_data");
        assert_eq!(info.content.version, "v1");
        assert_eq!(info.content.encap_content_type, "data");
        assert_eq!(info.content.certificates.len(), 1);
        let signer = &info.content.signer_infos[0];
        assert_eq!(signer.version, "v1");
        assert_eq!(signer.signature_algorithm, "sha256_rsa");
        assert_eq!(signer.signature, vec![0xAA; 8]);
        assert_eq!(signer.sid.serial_number, "42");
        assert_eq!(signer.signed_attrs, signed_attrs);

        // with a chain, every certificate is embedded
        let chain = vec![X509Certificate::from_der(&test_certificate_der("Intermediate")).unwrap()];
        let info = build_cms_signature(&signed_attrs, &[0xAA; 8], &cert, Some(&chain), "sha256").unwrap();
        assert_eq!(info.content.certificates.len(), 2);
    }

    /// A document whose page carries one visible signature widget.
    fn signed_widget_pdf(rect: Option<[f64; 4]>) -> Vec<u8> {
        let mut doc = lopdf::Document::with_version("1.4");
        doc.reference_table.cross_reference_type = lopdf::xref::XrefType::CrossReferenceTable;
        let pages_id = doc.add_object(lopdf::dictionary! {
            "Type" => "Pages",
            "Kids" => Vec::<PdfObject>::new(),
            "Count" => 0i64
        });
        let mut widget = PdfDictionary::new();
        widget.set("Type", "Annot");
        widget.set("Subtype", "Widget");
        widget.set("FT", "Sig");
        widget.set("V", "placeholder");
        if let Some(rect) = rect {
            widget.set("Rect", vec![rect[0].into(), rect[1].into(), rect[2].into(), rect[3].into()]);
        }
        let widget_id = doc.add_object(widget);
        let page_id = doc.add_object(lopdf::dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "Annots" => vec![PdfObject::Reference(widget_id)],
            "MediaBox" => vec![0i64.into(), 0i64.into(), 612i64.into(), 792i64.into()]
        });
        let kids = crate::pdf::as_array_mut(
            doc.get_object_mut(pages_id)
                .and_then(|object| object.as_dict_mut())
                .and_then(|dict| dict.get_mut(b"Kids"))
                .unwrap(),
        )
        .unwrap();
        kids.push(PdfObject::Reference(page_id));
        // The field must also be reachable through the AcroForm for
        // get_fields() (what pdf_contains_signature reads).
        let acro_form_id = doc.add_object(lopdf::dictionary! {
            "Fields" => vec![PdfObject::Reference(widget_id)]
        });
        let catalog_id = doc.add_object(lopdf::dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
            "AcroForm" => acro_form_id
        });
        doc.trailer.set("Root", PdfObject::Reference(catalog_id));
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        out
    }

    fn simple_pdf(page_count: usize) -> Vec<u8> {
        let mut doc = lopdf::Document::with_version("1.4");
        doc.reference_table.cross_reference_type = lopdf::xref::XrefType::CrossReferenceTable;
        let pages_id = doc.add_object(lopdf::dictionary! {
            "Type" => "Pages",
            "Kids" => Vec::<PdfObject>::new(),
            "Count" => 0i64
        });
        for index in 0..page_count {
            let content = PdfStream::new(
                PdfDictionary::new(),
                format!("BT /F1 12 Tf 72 720 Td (Page {index}) Tj ET").into_bytes(),
            );
            let content_id = doc.add_object(content);
            let page_id = doc.add_object(lopdf::dictionary! {
                "Type" => "Page",
                "Parent" => pages_id,
                "Contents" => content_id,
                "MediaBox" => vec![0i64.into(), 0i64.into(), 612i64.into(), 792i64.into()]
            });
            let kids = crate::pdf::as_array_mut(
                doc.get_object_mut(pages_id)
                    .and_then(|object| object.as_dict_mut())
                    .and_then(|dict| dict.get_mut(b"Kids"))
                    .unwrap(),
            )
            .unwrap();
            kids.push(PdfObject::Reference(page_id));
        }
        let catalog_id = doc.add_object(lopdf::dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id
        });
        doc.trailer.set("Root", PdfObject::Reference(catalog_id));
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        out
    }

    #[test]
    fn visible_signature_rects_filters_by_height_and_field_type() {
        let pdf = signed_widget_pdf(Some([10.0, 20.0, 110.0, 60.0]));
        let reader = PdfReader::new(&pdf).unwrap();
        let rects = visible_signature_rects(&reader, reader.pages()[0]);
        assert_eq!(rects, vec![(10.0, 20.0, 110.0, 60.0)]);

        // zero height: excluded
        let pdf = signed_widget_pdf(Some([10.0, 20.0, 110.0, 20.0]));
        let reader = PdfReader::new(&pdf).unwrap();
        assert!(visible_signature_rects(&reader, reader.pages()[0]).is_empty());
    }

    /// An appearance-sized page (100x50) for the layout test.
    fn small_appearance_pdf() -> Vec<u8> {
        let mut doc = lopdf::Document::with_version("1.4");
        doc.reference_table.cross_reference_type = lopdf::xref::XrefType::CrossReferenceTable;
        let pages_id = doc.add_object(lopdf::dictionary! {
            "Type" => "Pages", "Kids" => Vec::<PdfObject>::new(), "Count" => 0i64
        });
        let page_id = doc.add_object(lopdf::dictionary! {
            "Type" => "Page", "Parent" => pages_id,
            "MediaBox" => vec![0i64.into(), 0i64.into(), 100i64.into(), 50i64.into()]
        });
        let kids = crate::pdf::as_array_mut(
            doc.get_object_mut(pages_id)
                .and_then(|object| object.as_dict_mut())
                .and_then(|dict| dict.get_mut(b"Kids"))
                .unwrap(),
        )
        .unwrap();
        kids.push(PdfObject::Reference(page_id));
        let catalog_id = doc.add_object(lopdf::dictionary! {
            "Type" => "Catalog", "Pages" => pages_id
        });
        doc.trailer.set("Root", PdfObject::Reference(catalog_id));
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        out
    }

    #[test]
    fn next_signature_appearance_origin_lays_rows() {
        // empty page: bottom-left of the usable area
        let base = simple_pdf(1);
        let appearance = PdfReader::new(&small_appearance_pdf()).unwrap();
        let origin = next_signature_appearance_origin(&base, &appearance).unwrap();
        assert_eq!(origin, (20.0, 20.0));

        // an existing appearance pushes the next one to its right
        let base = signed_widget_pdf(Some([20.0, 20.0, 180.0, 70.0]));
        let origin = next_signature_appearance_origin(&base, &appearance).unwrap();
        // the widget is 100 wide + the 6pt gap after its right edge
        assert_eq!(origin, (186.0, 20.0));
    }

    #[test]
    fn pdf_contains_signature_needs_an_applied_value() {
        let signer = PdfSigner::new(&signed_widget_pdf(Some([10.0, 20.0, 110.0, 60.0])), None, None).unwrap();
        assert!(signer.pdf_contains_signature());

        // a /Sig field without /V does not count
        let mut doc = lopdf::Document::with_version("1.4");
        let pages_id = doc.add_object(lopdf::dictionary! {
            "Type" => "Pages", "Kids" => Vec::<PdfObject>::new(), "Count" => 0i64
        });
        let mut widget = PdfDictionary::new();
        widget.set("FT", "Sig");
        let widget_id = doc.add_object(widget);
        doc.add_object(lopdf::dictionary! {
            "Type" => "Page", "Parent" => pages_id,
            "Annots" => vec![PdfObject::Reference(widget_id)]
        });
        let catalog_id = doc.add_object(lopdf::dictionary! {
            "Type" => "Catalog", "Pages" => pages_id
        });
        doc.trailer.set("Root", PdfObject::Reference(catalog_id));
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        let signer = PdfSigner::new(&out, None, None).unwrap();
        assert!(!signer.pdf_contains_signature());
    }

    #[test]
    fn write_signature_placeholder_and_fill_round_trip() {
        let base = simple_pdf(1);
        let mut signer = PdfSigner::new(&base, None, None).unwrap();
        let mut prepared = signer
            .write_signature_placeholder(None, Some("Odoo Signature test"), None)
            .unwrap()
            .expect("a signature place must be prepared");

        // The hole is exactly 2 * RAW_LEN hex chars, all zeroes.
        assert_eq!(prepared.hex_end - prepared.hex_start, _SignatureContentsPlaceholder::RAW_LEN * 2);
        assert!(prepared.pdf_data[prepared.hex_start..prepared.hex_end].iter().all(|&b| b == b'0'));

        // Filling the hole keeps the byte length identical and writes the CMS hex.
        let cms_der: Vec<u8> = (0..64u8).collect();
        let signed = PdfSigner::fill_signature_placeholder(&mut prepared, &cms_der).unwrap();
        assert_eq!(signed.len(), prepared.pdf_data.len());
        let hex_window = &signed[prepared.hex_start..prepared.hex_start + cms_der.len() * 2];
        let hexed = std::str::from_utf8(hex_window).unwrap();
        assert!(hexed.starts_with("00010203"));
        // The /ByteRange slot was patched with the real values.
        let expected_prefix = format!("[0 {} {} ", prepared.hex_start - 1, prepared.hex_end + 1);
        assert!(find_subslice(&signed, expected_prefix.as_bytes()).is_some());

        // The digest is the SHA-256 of everything but the hex window (including
        // the '<' and '>' delimiters).
        let mut data_to_hash = Vec::new();
        data_to_hash.extend_from_slice(&signed[..prepared.hex_start - 1]);
        data_to_hash.extend_from_slice(&signed[prepared.hex_end + 1..]);
        assert_eq!(prepared.digest, Sha256::digest(&data_to_hash).to_vec());

        // The signed document reloads and carries the signature field.
        let reader = PdfReader::new(&signed).unwrap();
        let fields = reader.get_fields().unwrap();
        assert!(fields.iter().any(|field| field.field_type.as_deref() == Some("/Sig")));
    }

    #[test]
    fn fill_signature_placeholder_rejects_oversized_payloads() {
        let base = simple_pdf(1);
        let mut signer = PdfSigner::new(&base, None, None).unwrap();
        let mut prepared = signer.write_signature_placeholder(None, None, None).unwrap().unwrap();
        let cms_der = vec![0u8; _SignatureContentsPlaceholder::RAW_LEN + 1]; // one byte too many
        assert!(PdfSigner::fill_signature_placeholder(&mut prepared, &cms_der).is_err());
    }

    #[test]
    fn write_signature_placeholder_skips_encrypted_pdfs() {
        // A trailer with /Encrypt makes the signer bail out.
        let base = simple_pdf(1);
        let mut signer = PdfSigner::new(&base, None, None).unwrap();
        signer.pdf_reader.document.trailer.set("Encrypt", PdfObject::Reference((999, 0)));
        assert!(signer.write_signature_placeholder(None, None, None).unwrap().is_none());
    }

    fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        haystack.windows(needle.len()).position(|window| window == needle)
    }
}
