# tools-h
- Crate: odoo-tools (unit crate `porting/tmp/units/tools-h`)
- Source: odoo/tools/pdf/__init__.py, constants.py, incremental_writer.py,
  incremental_pdf_merge.py, signature.py (the `_pypdf.py`/`_pypdf2_2.py`
  shims are dropped, see below)
- Status: partial

## Ported
- mod.rs: `PdfReader` (pages, get_fields, get_attachments incl. the
  `/Names`/`/EmbeddedFiles` tree walk), `BrandedFileWriter` (add_page /
  append_pages_from_reader via a deep-copying page clone, add_metadata,
  write_stream with the Odoo branding, set_need_appearances_writer,
  update_page_form_field_values /V matching, format_subtype, add_attachment /
  embed_odoo_attachment, clone_reader_document_root, _is_pdfa_document,
  _set_id, convert_to_pdfa structure, add_file_metadata,
  _create_attachment_object), `merge_pdf`, `fill_form_fields_pdf`,
  `rotate_pdf`, `to_pdf_stream`, `extract_page`, `add_banner` (merge +
  compress steps), `reshape_text` (bidi detection, digit-run restore, bracket
  mirroring), `PdfAttachment` trait (stand-in for ir.attachment), pypdf
  helpers (`unwrapping_get`, `text_string` ≈ create_string_object,
  `pdf_datetime_now` ≈ DEFAULT_PDF_DATETIME_FORMAT)
- constants.rs: TrailerKeys, PageAttributes, CatalogDictionary,
  InteractiveFormDictEntries
- incremental_writer.rs: `IncrementalWriter` (get_output_stream_value,
  get_next_object_id, write_incremental_update, _write_objects,
  _write_xref_stream with the `>BIH` packed entries, _write_xref_table,
  _write_trailer, _find_last_startxref), `PlaceholderTracker`; plus the
  object serializer (`serialize_object`/`write_increment_object`) lopdf does
  not export, with the signature-placeholder serialization
- incremental_pdf_merge.rs: `get_page_media_box` (with /Parent inheritance),
  `outer_bounds`, `clip_to_bounds`, `IndirectObjectsWrapper`,
  `IncrementalPdfMerge` (merge_pdf_regions_as_annotations,
  normalize_pages_annotations_to_indirect, _annotate_pdf_regions with locked
  stamp annotations + Form XObjects, _build_form_xobject,
  write_incremented_pdf, _traverse_incremented_objects,
  _resolve_indirect_object, _get_indirect_object_data)
- signature.rs (new data model over lopdf): placeholders
  (`_SignatureContentsPlaceholder`, `_ByteRangePlaceholder`,
  `PreparedSignature`, tracker-based offset recording), all the ETSI/CMS
  ASN.1 structures as plain structs (DigestAlgorithm, _OtherHashAlgAndValue,
  _SigPolicyQualifierInfo, _SignaturePolicyId, CommitmentTypeId,
  _CommitmentTypeQualifier, _CommitmentTypeIndication, CmsAttribute(s),
  CmsAlgorithmProtection, SigningCertificateV2, SignerInfo,
  IssuerAndSerialNumber, SignedData, CmsContentInfo), `X509Certificate`
  (mini DER parse of subject CN / issuer / serial / SPKI algorithm),
  `_signed_digest_algorithm`, `build_signed_attributes`,
  `certificate_common_name`, `visible_signature_rects`,
  `next_signature_appearance_origin`, `build_cms_signature`, `PdfSigner`
  (pdf_contains_signature, write_signature_placeholder,
  fill_signature_placeholder, _normalize_unsigned_pdf_annotations,
  _setup_form, _fill_byte_range_and_hash) — the full placeholder/incremental
  pipeline is tested end-to-end
- asn1.rs (NEW submodule, declared in pdf/mod.rs): minimal DER reader (TLV,
  OID decode, name strings) used to extract certificate data

## Not ported (todo!() in code)
- BrandedFileWriter::update_page_form_field_values — appearance-stream
  generation needs the reportlab-style text renderer (__init__.py:170)
- to_pdf_stream image branch — PIL image→PDF conversion (__init__.py:200)
- add_banner overlay drawing — reportlab canvas (banner path, right-aligned
  text, logo via tools.misc.file_open 'base/static/img/main_partner-image.png')
  (__init__.py:238; the merge/compress steps around it are implemented)
- reshape_text — calls odoo.tools.arabic_reshaper.reshape (unit porting
  tools/arabic_reshaper, outside tools-h) (__init__.py:317)
- convert_to_pdfa ICC /OutputIntent — needs tools/data/files/sRGB2014.icc via
  odoo.tools.misc.file_open (unit tools-a) (__init__.py:524)
- convert_to_pdfa glyph-width rewrite — needs a fontTools.ttLib equivalent
  (__init__.py:559)
- CmsAttributes::dump — needs a DER encoder (`cms`/`der` crates)
  (signature.py:373)
- CmsContentInfo::dump — same (signature.py:437)
- verify_signed_attributes — needs RSA PKCS#1 v1.5 / ECDSA verification
  (`rsa`/`p256`/`k256` crates) (signature.py:484)
- PdfSigner::_get_cms_object — PEM key/cert load + RSA signing
  (`rsa`/`pkcs8`/`x509-cert` crates) (signature.py:938)
- PdfSigner::_load_key_and_certificates — load_pem_private_key /
  load_pem_x509_certificate (signature.py:969)

## Dropped (no Rust equivalent needed)
- _pypdf.py / _pypdf2_2.py — compatibility shims between two pypdf
  generations; Rust has a single lopdf backend
- PdfReader `strict` argument — lopdf has no strict mode
- PyPDF2 zlib error -5 monkeypatch (decompressobj swap) — no such failure
  mode in lopdf's stream decoding
- NameObject.renumber_table update — lopdf's name writer already `#`-escapes
  the delimiters and non-printable bytes (verified by test)
- `_unwrapping_get` monkeypatch on DictionaryObject.get — plain helper
  `unwrapping_get(dict, doc, key)`
- PdfReader.getAttachments deprecated alias — use get_attachments
- PdfReader cache machinery / `update_cached_indirect_object` — lopdf has no
  per-object cache; resolution prefers the modified copy of an object
- `_resolve_indirect_object` stream.closed check — lopdf reads whole buffers,
  wrapper objects have no stream
- `reader.xref`/`xref_objStm` walk when trailer /Size is missing —
  approximated by the max id of lopdf's rebuilt reference table
- `decrypt('')` in get_attachments — lopdf decrypts empty-user-password
  documents during load
- `_VERIFICATION_HASHES` table — folded into `digest_by_name`
- `not load_pem_x509_certificate` guard in sign_pdf — the cryptography
  import guard has no equivalent
- PdfWriter Link/Fit re-exports and the pypdf deprecation shims

## Deviations from the Python behaviour
- pypdf subclasses collapsed: OdooPdfFileReader methods live on PdfReader,
  OdooPdfFileWriter methods on BrandedFileWriter (`PdfFileWriter` alias kept)
- object model: pypdf mutates the reader's objects in place; lopdf objects
  are owned, so the first modification clones a base object into
  `IncrementedObjects` (BTreeMap<ObjectId, Rc<RefCell<Object>>>) and that
  cell acts as the live object; new update objects are registered in an
  IndirectObjectsWrapper whose references use a reserved id range
  (>= 0x4000_0000, never written); the wrapper is passed explicitly where
  pypdf reaches it through IndirectObject.pdf back-pointers
- `_traverse_incremented_objects` runs two phases per frame (dispatch
  children, then write the child's final content back into its parent slot):
  same pointer-fixup/dedup semantics as pypdf's identity-based algorithm
- generators → eager Vec (get_attachments; same empty-on-error behaviour)
- to_pdf_stream/extract_page/embed_odoo_attachment take a `PdfAttachment`
  trait (raw, pdf_raw, mimetype, name) standing in for ir.attachment
  records; PdfSigner takes `CompanySigningCredentials` standing in for the
  ResCompany record — ORM glue lands with the addons layer
- get_fields returns /FT with a leading slash (pypdf parity); /FT and /V are
  read from the field then its kids (pypdf merges parent/kid attributes)
- names are stored without the leading '/' (lopdf convention); the writer
  escapes them like pypdf ("/text/xml" → "/text#2Fxml")
- a direct (non-indirect) /AcroForm found in the catalog is promoted to its
  own object in _setup_form so mutations go through one cell
- merge_page (add_banner helper): pypdf merges content operation-wise; here
  the overlay is appended q…Q-wrapped and /Resources merged with lopdf's
  Dictionary::extend
- SignaturePolicy::from_policy_data returns None on an invalid Base64 digest
  where Python raises binascii.Error
- lopdf Reals are f32 (pypdf keeps double precision)
- write spacing follows lopdf (/Producer(Odoo), no space before
  non-separator values); byte layout differs cosmetically from pypdf output
- add_attachment requires the /Names tree arrays to be reachable through
  object references when extending (fresh writers and lopdf-loaded files
  always are); a fully direct /Names tree would create a second tree instead
  of extending

## Dependencies added
- none beyond the unit crate list (lopdf, chrono, uuid, regex, once_cell,
  md-5, sha1, sha2, base64, log, indexmap were pre-declared)

## For the integrator
- add dependencies to unlock the todos: `cms`+`der` (CMS DER dumps),
  `x509-cert`+`spki` (certificate loading), `rsa`+`pkcs8` (private key load
  and RSA PKCS#1 v1.5 signing), `p256`/`k256` (ECDSA); a reportlab-style
  text-to-PDF renderer for the field appearance streams and add_banner; a
  PIL-equivalent image→PDF encoder for to_pdf_stream; the
  tools/arabic_reshaper port for reshape_text; tools/data/files/sRGB2014.icc
  must be reachable through odoo_tools::misc::file_open for convert_to_pdfa
- asn1.rs is a new file under crates/core/odoo-tools/src/pdf/ declared in
  pdf/mod.rs — nothing else outside the unit's files was touched
- `PlaceholderTracker::signature_object` identifies the signature dictionary
  by `Rc` identity: the wrapper cell must stay shared between _setup_form and
  the writer
- lopdf 0.36's `dictionary!` macro breaks with a trailing comma (its `,+`
  rule recurses through an unqualified `dictionary!` call) — avoid trailing
  commas in macro invocations
- verification: `u.cmd tools-h check` — zero errors, zero warnings;
  `u.cmd tools-h test` — 41 passed, 0 failed
