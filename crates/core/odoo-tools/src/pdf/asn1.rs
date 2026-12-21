//! Minimal DER (ASN.1) reader used by [`crate::pdf::signature`].
//!
//! `asn1crypto` has no Rust equivalent in this port; only the pieces the
//! signature code needs are decoded: the subject common name, the issuer name
//! (raw DER), the serial number and the public-key algorithm of an X.509
//! certificate (`certificate_common_name`, `_signed_digest_algorithm`).

use odoo::prelude::*;

/// One DER Tag-Length-Value.
#[derive(Debug, Clone, Copy)]
pub struct Tlv<'a> {
    /// The identifier octet (class in bits 7-8, constructed bit 6, tag number).
    pub tag: u8,
    /// The content octets.
    pub content: &'a [u8],
}

impl<'a> Tlv<'a> {
    /// Parse the first TLV of `input`; returns it and the remaining bytes.
    pub fn parse(input: &'a [u8]) -> OdooResult<(Tlv<'a>, &'a [u8])> {
        let (&tag, rest) = input.split_first().ok_or_else(|| OdooError::internal("DER: empty input"))?;
        let (&first_len, rest) = rest.split_first().ok_or_else(|| OdooError::internal("DER: truncated length"))?;
        let (length, rest) = if first_len & 0x80 == 0 {
            (usize::from(first_len), rest)
        } else {
            let length_octets = usize::from(first_len & 0x7F);
            if length_octets == 0 || length_octets > rest.len() {
                return Err(OdooError::internal("DER: invalid long-form length"));
            }
            let (bytes, rest) = rest.split_at(length_octets);
            let mut length = 0usize;
            for &byte in bytes {
                length = (length << 8) | usize::from(byte);
            }
            (length, rest)
        };
        if length > rest.len() {
            return Err(OdooError::internal("DER: content longer than input"));
        }
        let (content, rest) = rest.split_at(length);
        Ok((Tlv { tag, content }, rest))
    }

    /// The children of a constructed TLV (SEQUENCE/SET).
    pub fn children(&self) -> OdooResult<Vec<Tlv<'a>>> {
        if self.tag & 0x20 == 0 {
            return Err(OdooError::internal("DER: not a constructed value"));
        }
        let mut children = Vec::new();
        let mut rest = self.content;
        while !rest.is_empty() {
            let (child, remainder) = Tlv::parse(rest)?;
            children.push(child);
            rest = remainder;
        }
        Ok(children)
    }
}

/// Decode the content octets of an OBJECT IDENTIFIER into dotted form.
pub fn decode_oid(content: &[u8]) -> String {
    if content.is_empty() {
        return String::new();
    }
    let first = u32::from(content[0]);
    let mut parts = vec![first / 40, first % 40];
    let mut value: u64 = 0;
    for &byte in &content[1..] {
        value = (value << 7) | u64::from(byte & 0x7F);
        if byte & 0x80 == 0 {
            parts.push(value as u32);
            value = 0;
        }
    }
    parts.iter().map(u32::to_string).collect::<Vec<_>>().join(".")
}

/// Decode one of the DER string types an X.509 name may use.
pub fn read_string(tlv: &Tlv) -> Option<String> {
    match tlv.tag {
        // UTF8String, PrintableString, IA5String, TeletexString (latin-1)
        0x0C | 0x13 | 0x16 | 0x14 => Some(String::from_utf8_lossy(tlv.content).into_owned()),
        // BMPString: UCS-2 big endian
        0x1E => {
            let units: Vec<u16> = tlv.content.chunks_exact(2).map(|pair| u16::from_be_bytes([pair[0], pair[1]])).collect();
            Some(String::from_utf16_lossy(&units))
        }
        _ => None,
    }
}

/// The pieces of a certificate the signature code reads.
#[derive(Debug, Default)]
pub struct CertificateInfo {
    /// The first commonName (2.5.4.3) of the subject, if any.
    pub subject_common_name: Option<String>,
    /// The dotted OID of the SubjectPublicKeyInfo algorithm.
    pub public_key_algorithm: Option<String>,
    /// Full DER of the issuer Name (for the CMS IssuerAndSerialNumber).
    pub issuer_der: Vec<u8>,
    /// The serial number, in decimal (ASN.1 INTEGERs are arbitrary precision,
    /// like Python's `x509.Certificate.serial_number`).
    pub serial_number: String,
}

/// Walk `Certificate ::= SEQUENCE { tbsCertificate, signatureAlgorithm, signatureValue }`.
pub fn certificate_info(der: &[u8]) -> OdooResult<CertificateInfo> {
    let (certificate, _) = Tlv::parse(der)?;
    let certificate = certificate
        .children()
        .map_err(|_| OdooError::internal("DER: certificate is not a SEQUENCE"))?;
    let tbs = certificate
        .first()
        .ok_or_else(|| OdooError::internal("DER: certificate has no tbsCertificate"))?
        .children()
        .map_err(|_| OdooError::internal("DER: tbsCertificate is not a SEQUENCE"))?;

    // TBSCertificate ::= SEQUENCE { version [0] EXPLICIT OPTIONAL, serialNumber,
    // signature, issuer, validity, subject, subjectPublicKeyInfo, ... }
    let mut fields = tbs.iter();
    if let Some(&first) = tbs.first() {
        if first.tag == 0xA0 {
            fields.next();
        }
    }
    let serial = fields
        .next()
        .filter(|tlv| tlv.tag == 0x02)
        .ok_or_else(|| OdooError::internal("DER: tbsCertificate has no serialNumber"))?;
    let signature_algorithm = fields.next().ok_or_else(|| OdooError::internal("DER: tbsCertificate has no signature"))?;
    let issuer = fields.next().ok_or_else(|| OdooError::internal("DER: tbsCertificate has no issuer"))?;
    let _validity = fields.next().ok_or_else(|| OdooError::internal("DER: tbsCertificate has no validity"))?;
    let subject = fields.next().ok_or_else(|| OdooError::internal("DER: tbsCertificate has no subject"))?;
    let spki = fields
        .next()
        .ok_or_else(|| OdooError::internal("DER: tbsCertificate has no subjectPublicKeyInfo"))?;

    // The serial number as a decimal string (unsigned big-endian two's complement).
    let mut serial_number = String::new();
    if !serial.content.is_empty() {
        let mut value: u128 = 0;
        for &byte in serial.content {
            value = (value << 8) | u128::from(byte);
        }
        serial_number = value.to_string();
    }

    let mut info = CertificateInfo {
        issuer_der: encode_tlv(issuer.tag, issuer.content),
        serial_number,
        ..CertificateInfo::default()
    };

    // subject ::= Name ::= SEQUENCE OF SET OF SEQUENCE { type OID, value }
    if let Ok(rdns) = subject.children() {
        for rdn in rdns {
            let Ok(atvs) = rdn.children() else { continue };
            for atv in atvs {
                let Ok(pair) = atv.children() else { continue };
                if pair.len() != 2 {
                    continue;
                }
                let oid = decode_oid(pair[0].content);
                if oid == "2.5.4.3" {
                    info.subject_common_name = read_string(&pair[1]);
                }
            }
        }
    }

    // subjectPublicKeyInfo ::= SEQUENCE { algorithm AlgorithmIdentifier, ... }
    if let Ok(spki_children) = spki.children() {
        if let Some(algorithm) = spki_children.first() {
            if let Ok(algorithm) = algorithm.children() {
                if let Some(oid) = algorithm.first() {
                    if oid.tag == 0x06 {
                        info.public_key_algorithm = Some(decode_oid(oid.content));
                    }
                }
            }
        }
    } else if signature_algorithm.tag == 0x30 {
        // Fall back to the certificate signature algorithm (same family in
        // practice for the keys we support).
        if let Ok(algorithm) = signature_algorithm.children() {
            if let Some(oid) = algorithm.first() {
                if oid.tag == 0x06 {
                    info.public_key_algorithm = Some(decode_oid(oid.content));
                }
            }
        }
    }

    Ok(info)
}

/// Re-encode a TLV (used to keep the issuer Name bytes verbatim).
fn encode_tlv(tag: u8, content: &[u8]) -> Vec<u8> {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// DER helpers to build test certificates.
    fn tlv(tag: u8, content: &[u8]) -> Vec<u8> {
        encode_tlv(tag, content)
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

    /// A minimal but well-formed certificate.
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

    #[test]
    fn certificate_info_reads_common_name_and_key_algorithm() {
        let der = test_certificate_der("Odoo Signer");
        let info = certificate_info(&der).unwrap();
        assert_eq!(info.subject_common_name.as_deref(), Some("Odoo Signer"));
        assert_eq!(info.public_key_algorithm.as_deref(), Some(OID_RSA));
        assert_eq!(info.serial_number, "42");
        // The issuer bytes decode back to the issuer CN.
        let (issuer, _) = Tlv::parse(&info.issuer_der).unwrap();
        let rdns = issuer.children().unwrap();
        let atvs = rdns[0].children().unwrap();
        let pair = atvs[0].children().unwrap();
        assert_eq!(decode_oid(pair[0].content), OID_COMMON_NAME);
        assert_eq!(read_string(&pair[1]).as_deref(), Some("Test Issuer"));
    }

    #[test]
    fn decode_oid_known_values() {
        assert_eq!(decode_oid(&[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x01]), OID_RSA);
        assert_eq!(decode_oid(&[0x55, 0x04, 0x03]), OID_COMMON_NAME);
    }
}
