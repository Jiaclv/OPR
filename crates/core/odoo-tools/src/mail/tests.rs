//! Tests ported from the doctests of `odoo/tools/mail.py` and from
//! `odoo/addons/test_base/tests/test_tools/test_mail.py` (the cases that do
//! not depend on libxml2 parser quirks; see the status file).

use super::*;

/// `misc.html_escape(text)` for building expected strings in the tests.
fn odoo_tools_escape(text: &str) -> String {
    crate::misc::html_escape(&Value::from(text))
}

// --------------------------------------------------------------------------
mod email_tests {
    use super::*;

    const SOURCES: [&str; 16] = [
        // single email
        "alfred.astaire@test.example.com",
        " alfred.astaire@test.example.com ",
        "Fredo The Great <alfred.astaire@test.example.com>",
        "\"Fredo The Great\" <alfred.astaire@test.example.com>",
        "Fredo \"The Great\" <alfred.astaire@test.example.com>",
        // multiple emails
        "alfred.astaire@test.example.com, evelyne.gargouillis@test.example.com",
        "Fredo The Great <alfred.astaire@test.example.com>, Evelyne The Goat <evelyne.gargouillis@test.example.com>",
        "\"Fredo The Great\" <alfred.astaire@test.example.com>, evelyne.gargouillis@test.example.com",
        "\"Fredo The Great\" <alfred.astaire@test.example.com>, <evelyne.gargouillis@test.example.com>",
        // text containing email
        "Hello alfred.astaire@test.example.com how are you ?",
        "<p>Hello alfred.astaire@test.example.com</p>",
        // text containing emails
        "Hello \"Fredo\" <alfred.astaire@test.example.com>, evelyne.gargouillis@test.example.com",
        "Hello \"Fredo\" <alfred.astaire@test.example.com> and evelyne.gargouillis@test.example.com",
        // falsy
        "<p>Hello Fredo</p>",
        "j'adore écrire des @gmail.com ou \"@gmail.com\" a bit randomly",
        "",
    ];

    #[test]
    fn test_email_re() {
        let expected: [&[&str]; 16] = [
            &["alfred.astaire@test.example.com"],
            &["alfred.astaire@test.example.com"],
            &["alfred.astaire@test.example.com"],
            &["alfred.astaire@test.example.com"],
            &["alfred.astaire@test.example.com"],
            // multiple emails
            &["alfred.astaire@test.example.com", "evelyne.gargouillis@test.example.com"],
            &["alfred.astaire@test.example.com", "evelyne.gargouillis@test.example.com"],
            &["alfred.astaire@test.example.com", "evelyne.gargouillis@test.example.com"],
            &["alfred.astaire@test.example.com", "evelyne.gargouillis@test.example.com"],
            // text containing email
            &["alfred.astaire@test.example.com"],
            &["alfred.astaire@test.example.com"],
            // text containing emails
            &["alfred.astaire@test.example.com", "evelyne.gargouillis@test.example.com"],
            &["alfred.astaire@test.example.com", "evelyne.gargouillis@test.example.com"],
            // falsy
            &[], &[], &[],
        ];
        for (src, exp) in SOURCES.iter().zip(expected.iter()) {
            assert_eq!(&email_re_findall(src), exp, "email_re is broken with {src}");
        }
    }

    #[test]
    fn test_single_email_re() {
        let expected: [bool; 16] = [
            // single email
            true, false, false, false, false, // formatting issue for single email re
            // multiple emails -> couic
            false, false, false, false,
            // text containing email -> couic
            false, false,
            // text containing emails -> couic
            false, false,
            // falsy
            false, false, false,
        ];
        for (src, exp) in SOURCES.iter().zip(expected.iter()) {
            assert_eq!(single_email_re_is_match(src), *exp, "single_email_re is broken with {src}");
        }
    }

    #[test]
    fn test_email_split() {
        let cases: [(&str, &[&str]); 20] = [
            ("John <12345@gmail.com>", &["12345@gmail.com"]), // regular form
            ("d@x; 1@2", &["d@x", "1@2"]),                    // semi-colon + extra space
            ("'(ss)' <123@gmail.com>, 'foo' <foo@bar>", &["123@gmail.com", "foo@bar"]), // comma + single-quoting
            ("\"john@gmail.com\"<johnny@gmail.com>", &["johnny@gmail.com"]), // double-quoting
            ("\"<jg>\" <johnny@gmail.com>", &["johnny@gmail.com"]), // double-quoting with brackets
            ("@gmail.com", &["@gmail.com"]),                  // no left-part
            // '@domain' corner cases
            ("fr@ncois.th@notgmail.com", &["fr@ncois.th"]),
            ("f@r@nc.gz,ois@notgmail.com", &["r@nc.gz", "ois@notgmail.com"]),
            ("@notgmail.com esteban_gnole@coldmail.com@notgmail.com", &["esteban_gnole@coldmail.com"]),
            ("Ivan@dezotos.com Cc iv.an@notgmail.com", &["Ivan@dezotos.com", "iv.an@notgmail.com"]),
            ("ivan-dredi@coldmail.com ivan.dredi@notgmail.com", &["ivan-dredi@coldmail.com", "ivan.dredi@notgmail.com"]),
            ("@notgmail.com ivan@coincoin.com.ar jeanine@coincoin.com.ar", &["ivan@coincoin.com.ar", "jeanine@coincoin.com.ar"]),
            ("@notgmail.com whoareyou@youhou.com.   ivan.dezotos@notgmail.com", &["whoareyou@youhou.com", "ivan.dezotos@notgmail.com"]),
            ("francois@nc.gz CC: ois@notgmail.com ivan@dezotos.com", &["francois@nc.gz", "ois@notgmail.com", "ivan@dezotos.com"]),
            ("francois@nc.gz CC: ois@notgmail.com,ivan@dezotos.com", &["francois@nc.gzCC", "ois@notgmail.com", "ivan@dezotos.com"]),
            ("ivan.plein@dezotos.com / ivan.plu@notgmail.com", &["ivan.plein@dezotos.com", "ivan.plu@notgmail.com"]),
            ("@notgmail.com ivan.parfois@notgmail.com/ ivan.souvent@notgmail.com", &["ivan.parfois@notgmail.com", "ivan.souvent@notgmail.com"]),
            ("ivan@dezotos.com - ivan.dezotos@notgmail.com", &["ivan@dezotos.com", "ivan.dezotos@notgmail.com"]),
            ("car.pool@notgmail.com - co (TAMBO) Registration car.warsh@notgmail.com", &["car.pool@notgmail.com", "car.warsh@notgmail.com"]),
            // multi formatted emails
            (
                "Fredo The Great <alfred.astaire@test.example.com>, Evelyne The Goat <evelyne.gargouillis@test.example.com>",
                &["alfred.astaire@test.example.com", "evelyne.gargouillis@test.example.com"],
            ),
        ];
        for (source, expected) in cases {
            assert_eq!(email_split(source), expected, "email_split is broken with {source}");
        }
    }

    #[test]
    fn test_email_split_tuples() {
        let expected: [Vec<(&str, &str)>; 16] = [
            // single email
            vec![("", "alfred.astaire@test.example.com")],
            vec![("", "alfred.astaire@test.example.com")],
            vec![("Fredo The Great", "alfred.astaire@test.example.com")],
            vec![("Fredo The Great", "alfred.astaire@test.example.com")],
            vec![("Fredo The Great", "alfred.astaire@test.example.com")],
            // multiple emails
            vec![("", "alfred.astaire@test.example.com"), ("", "evelyne.gargouillis@test.example.com")],
            vec![
                ("Fredo The Great", "alfred.astaire@test.example.com"),
                ("Evelyne The Goat", "evelyne.gargouillis@test.example.com"),
            ],
            vec![("Fredo The Great", "alfred.astaire@test.example.com"), ("", "evelyne.gargouillis@test.example.com")],
            vec![("Fredo The Great", "alfred.astaire@test.example.com"), ("", "evelyne.gargouillis@test.example.com")],
            // text containing email -> fallback on parsing to extract text from email
            vec![("Hello", "alfred.astaire@test.example.comhowareyou?")],
            vec![("Hello", "alfred.astaire@test.example.com")],
            vec![("Hello Fredo", "alfred.astaire@test.example.com"), ("", "evelyne.gargouillis@test.example.com")],
            vec![("Hello Fredo", "alfred.astaire@test.example.com"), ("and", "evelyne.gargouillis@test.example.com")],
            // falsy -> probably not designed for that
            vec![],
            vec![("j'adore écrire", "des@gmail.comou"), ("", "@gmail.com")],
            vec![],
        ];
        for (src, exp) in SOURCES.iter().zip(expected.iter()) {
            let got = email_split_tuples(src);
            let expected: Vec<(String, String)> =
                exp.iter().map(|(name, email)| (name.to_string(), email.to_string())).collect();
            assert_eq!(got, expected, "email_split_tuples is broken with {src}");
        }
    }

    #[test]
    fn test_email_split_and_format() {
        let sources = [
            "deboulonneur@example.com",
            "\"Super Déboulonneur\" <deboulonneur@example.com>",
            "Déboulonneur <deboulonneur@example.com",
            "Déboulonneur deboulonneur@example.com",
            "deboulonneur@example.com Déboulonneur",
            "Déboulonneur, deboulonneur@example.com",
            "deboulonneur@example.com, deboulonneur2@example.com",
            " Déboulonneur deboulonneur@example.com déboulonneur deboulonneur2@example.com",
            "\"Déboulonneur\" <\"Déboulonneur Encapsulated\" <deboulonneur@example.com>>",
            "\"Super Déboulonneur\" <deboulonneur@example.com>, \"Super Déboulonneur 2\" <deboulonneur2@example.com>",
            "\"Super Déboulonneur\" <deboulonneur@example.com>, wrong, ",
            "\"Déboulonneur 😊\" <deboulonneur@example.com>",
            "\"Déboulonneur 😊\" <deboulonneur.😊@example.com>",
            "\"Déboulonneur\" <déboulonneur@examplé.com>",
            "\"Déboulonneur\" <DEboulonneur@😊.example.com>",
            "\"Déboulonneur\" <DÉBoulonneur.😊@Éxamplé.com>",
        ];
        let expected_list: [&[&str]; 16] = [
            &["deboulonneur@example.com"],
            &["\"Super Déboulonneur\" <deboulonneur@example.com>"],
            &["\"Déboulonneur\" <deboulonneur@example.com>"],
            &["\"Déboulonneur\" <deboulonneur@example.com>"],
            &["deboulonneur@example.comDéboulonneur"],
            &["deboulonneur@example.com"],
            &["deboulonneur@example.com", "deboulonneur2@example.com"],
            &["deboulonneur@example.com", "deboulonneur2@example.com"],
            &["deboulonneur@example.com"],
            &[
                "\"Super Déboulonneur\" <deboulonneur@example.com>",
                "\"Super Déboulonneur 2\" <deboulonneur2@example.com>",
            ],
            &["\"Super Déboulonneur\" <deboulonneur@example.com>"],
            &["\"Déboulonneur 😊\" <deboulonneur@example.com>"],
            &["\"Déboulonneur 😊\" <deboulonneur.😊@example.com>"],
            &["\"Déboulonneur\" <déboulonneur@examplé.com>"],
            &["\"Déboulonneur\" <DEboulonneur@😊.example.com>"],
            &["\"Déboulonneur\" <DÉBoulonneur.😊@Éxamplé.com>"],
        ];
        // mostly the same except 3 cases so don't copy paste everything
        let normalized = [
            ("deboulonneur@example.com Déboulonneur", vec!["deboulonneur@example.comdéboulonneur"]),
            ("\"Déboulonneur\" <DEboulonneur@😊.example.com>", vec!["\"Déboulonneur\" <deboulonneur@😊.example.com>"]),
            ("\"Déboulonneur\" <DÉBoulonneur.😊@Éxamplé.com>", vec!["\"Déboulonneur\" <DÉBoulonneur.😊@éxamplé.com>"]),
        ];
        for (source, expected) in sources.iter().zip(expected_list.iter()) {
            let expected_vec: Vec<String> = expected.iter().map(|s| s.to_string()).collect();
            assert_eq!(&email_split_and_format(source), &expected_vec, "email_split_and_format is broken with {source}");
            let normalized_expected: Vec<String> = normalized
                .iter()
                .find(|(src, _)| src == source)
                .map(|(_, exp)| exp.iter().map(|s| s.to_string()).collect())
                .unwrap_or(expected_vec);
            assert_eq!(
                &email_split_and_format_normalize(source),
                &normalized_expected,
                "email_split_and_format_normalize is broken with {source}"
            );
        }
    }

    #[test]
    fn test_email_normalize() {
        let format_name = "My Super Prénom";
        let format_name_ascii = "=?utf-8?b?TXkgU3VwZXIgUHLDqW5vbQ==?=";
        let sources = [
            "\"Super Déboulonneur\" <deboulonneur@example.com>",
            "Déboulonneur deboulonneur@example.com",
            "deboulonneur@example.com Déboulonneur",
            "\"Super Déboulonneur\" <DEBOULONNEUR@example.com>, \"Super Déboulonneur 2\" <deboulonneur2@EXAMPLE.com>",
            " Déboulonneur deboulonneur@example.com déboulonneur deboulonneur2@example.com",
            "\"Déboulonneur 😊\" <deboulonneur.😊@example.com>",
            "\"Déboulonneur\" <déboulonneur@examplé.com>",
            "\"Déboulonneur\" <DéBoulonneur@Examplé.com>",
        ];
        let expected_list: [Option<&str>; 8] = [
            Some("deboulonneur@example.com"),
            Some("deboulonneur@example.com"),
            Some("deboulonneur@example.comdéboulonneur"),
            None,
            None, // need fix over 'getadresses'
            Some("deboulonneur.😊@example.com"),
            Some("déboulonneur@examplé.com"),
            Some("DéBoulonneur@examplé.com"),
        ];
        let expected_fmt_utf8_list = [
            format!("\"{format_name}\" <deboulonneur@example.com>"),
            format!("\"{format_name}\" <deboulonneur@example.com>"),
            format!("\"{format_name}\" <deboulonneur@example.comdéboulonneur>"),
            format!("\"{format_name}\" <@>"),
            format!("\"{format_name}\" <@>"),
            format!("\"{format_name}\" <deboulonneur.😊@example.com>"),
            format!("\"{format_name}\" <déboulonneur@examplé.com>"),
            format!("\"{format_name}\" <DéBoulonneur@examplé.com>"),
        ];
        let expected_fmt_ascii_list = [
            format!("{format_name_ascii} <deboulonneur@example.com>"),
            format!("{format_name_ascii} <deboulonneur@example.com>"),
            format!("{format_name_ascii} <deboulonneur@example.xn--comdboulonneur-ekb>"),
            format!("{format_name_ascii} <@>"),
            format!("{format_name_ascii} <@>"),
            format!("{format_name_ascii} <deboulonneur.😊@example.com>"),
            format!("{format_name_ascii} <déboulonneur@xn--exampl-gva.com>"),
            format!("{format_name_ascii} <DéBoulonneur@xn--exampl-gva.com>"),
        ];
        for (i, source) in sources.iter().enumerate() {
            let normalized = email_normalize(source, true);
            assert_eq!(normalized, expected_list[i].map(String::from), "email_normalize is broken with {source}");
            let address = normalized.unwrap_or_default();
            // standard usage of formataddr
            assert_eq!(
                formataddr((format_name, &address), "utf-8").unwrap(),
                expected_fmt_utf8_list[i],
                "formataddr utf-8 is broken with {source}"
            );
            // check using IDNA at format time, using ascii charset as done
            // when sending emails
            assert_eq!(
                formataddr((format_name, &address), "ascii").unwrap(),
                expected_fmt_ascii_list[i],
                "formataddr ascii is broken with {source}"
            );
        }
    }

    #[test]
    fn test_email_formataddr() {
        let email_base = "joe@example.com";
        let email_idna = "joe@examplé.com";
        let cases: [((&str, &str), &[&str], &str); 11] = [
            (("", email_base), &["ascii", "utf-8"], "joe@example.com"),
            (("joe", email_base), &["ascii", "utf-8"], "\"joe\" <joe@example.com>"),
            (("joe doe", email_base), &["ascii", "utf-8"], "\"joe doe\" <joe@example.com>"),
            (("joe\"doe", email_base), &["ascii", "utf-8"], "\"joe\\\"doe\" <joe@example.com>"),
            (("joé", email_base), &["ascii"], "=?utf-8?b?am/DqQ==?= <joe@example.com>"),
            (("joé", email_base), &["utf-8"], "\"joé\" <joe@example.com>"),
            (("", email_idna), &["ascii"], "joe@xn--exampl-gva.com"),
            (("", email_idna), &["utf-8"], "joe@examplé.com"),
            (("joé", email_idna), &["ascii"], "=?utf-8?b?am/DqQ==?= <joe@xn--exampl-gva.com>"),
            (("joé", email_idna), &["utf-8"], "\"joé\" <joe@examplé.com>"),
            (("", "joé@example.com"), &["ascii", "utf-8"], "joé@example.com"),
        ];
        for (pair, charsets, expected) in cases {
            for charset in charsets {
                assert_eq!(
                    formataddr(pair, charset).unwrap(),
                    expected,
                    "formataddr is broken with {pair:?} ({charset})"
                );
            }
        }
    }

    #[test]
    fn test_email_anonymize() {
        let cases: [(&str, &str, &str); 12] = [
            // examples
            ("admin@example.com", "a****@example.com", "a****@e******.com"), // short
            ("portal@example.com", "p***al@example.com", "p***al@e******.com"), // long
            // edge cases
            ("a@example.com", "a@example.com", "a@e******.com"),    // single letter
            ("joé@example.com", "j**@example.com", "j**@e******.com"), // hidden unicode
            ("élise@example.com", "é****@example.com", "é****@e******.com"), // visible unicode
            ("admin@[127.0.0.1]", "a****@[127.0.0.1]", "a****@[127.0.0.1]"), // IPv4
            ("admin@[IPv6:::1]", "a****@[IPv6:::1]", "a****@[IPv6:::1]"), // IPv6
            // bad cases, to show how the system behave
            ("", "", ""),                                            // empty string
            ("@example.com", "@example.com", "@e******.com"),        // missing local part
            ("john", "j***", "j***"),                                // missing domain
            ("Jo <j@example.com>", "J****@example.com>", "J****@e******.com>"), // non-normalized
            ("admin@com", "a****@com", "a****@com"),                 // dotless domain
        ];
        for (source, expected, expected_redacted_domain) in cases {
            assert_eq!(email_anonymize(source, false), expected, "email_anonymize is broken with {source}");
            assert_eq!(
                email_anonymize(source, true),
                expected_redacted_domain,
                "email_anonymize redact_domain is broken with {source}"
            );
        }
    }

    #[test]
    fn test_email_domain_normalize() {
        let cases: [(&str, Option<&str>); 3] = [
            ("Test.Com", Some("test.com")),
            ("email@test.com", None),
            ("", None),
        ];
        for (source, expected) in cases {
            assert_eq!(email_domain_normalize(source), expected.map(String::from), "email_domain_normalize is broken with {source}");
        }
    }

    #[test]
    fn test_email_domain_extract() {
        assert_eq!(email_domain_extract("info@proximus.be"), Some("proximus.be".to_string()));
        assert_eq!(email_domain_extract("Info@Proximus.BE"), Some("proximus.be".to_string()));
        assert_eq!(email_domain_extract("Raoul <raoul@grosbedon.fr>"), Some("grosbedon.fr".to_string()));
        assert_eq!(email_domain_extract("not an email"), None);
    }

    #[test]
    fn test_url_domain_extract() {
        assert_eq!(url_domain_extract("https://www.info.proximus.be/page"), Some("proximus.be".to_string()));
        assert_eq!(url_domain_extract("https://proximus.be"), Some("proximus.be".to_string()));
        // no scheme: urlparse gives no hostname, the url crate fails to parse
        assert_eq!(url_domain_extract("www.info.proximus.be"), None);
    }

    #[test]
    fn test_encapsulate_email() {
        assert_eq!(
            encapsulate_email("\"Admin\" <admin@gmail.com>", "notifications@odoo.com").unwrap(),
            "\"Admin\" <notifications@odoo.com>"
        );
        assert_eq!(
            encapsulate_email("admin@gmail.com", "notifications@odoo.com").unwrap(),
            "\"admin\" <notifications@odoo.com>"
        );
        assert_eq!(encapsulate_email("", "notifications@odoo.com").unwrap(), "");
    }

    #[test]
    fn test_parse_contact_from_email() {
        assert_eq!(
            parse_contact_from_email(Some("Raoul <raoul@grosbedon.fr>")),
            ("Raoul".to_string(), "raoul@grosbedon.fr".to_string())
        );
        assert_eq!(
            parse_contact_from_email(Some("\"Raoul le Grand\" <raoul@grosbedon.fr>")),
            ("Raoul le Grand".to_string(), "raoul@grosbedon.fr".to_string())
        );
        assert_eq!(
            parse_contact_from_email(Some("Raoul raoul@grosbedon.fr")),
            ("Raoul".to_string(), "raoul@grosbedon.fr".to_string())
        );
        assert_eq!(
            parse_contact_from_email(Some("Raoul")),
            ("Raoul".to_string(), String::new())
        );
        assert_eq!(parse_contact_from_email(Some("")), (String::new(), String::new()));
        assert_eq!(parse_contact_from_email(None), (String::new(), String::new()));
    }

    #[test]
    fn test_unfold_references() {
        assert_eq!(
            unfold_references("<a@b.c\n >\n\t <d@e.f>"),
            vec!["<a@b.c>".to_string(), "<d@e.f>".to_string()]
        );
        assert_eq!(unfold_references(""), Vec::<String>::new());
    }

    #[test]
    fn test_email_escape_char() {
        assert_eq!(email_escape_char("back\\slash"), "back\\\\slash");
        assert_eq!(email_escape_char("per%cent"), "per\\%cent");
        assert_eq!(email_escape_char("under_score"), "under\\_score");
        assert_eq!(email_escape_char("no specials"), "no specials");
    }

    #[test]
    fn test_text_url_replace() {
        assert_eq!(text_url_replace("http://a.com", "http://b.com", "see http://a.com and http://a.com."), "see http://b.com and http://b.com.");
        // sub-urls are not replaced
        assert_eq!(text_url_replace("http://a.com", "X", "http://a.com/sub"), "http://a.com/sub");
        // '.b' at the very end of the text does not count as a sub-url
        // continuation ([.,][^\s](?!$) fails at the end of the string)
        assert_eq!(text_url_replace("a.com", "X", "a.com.b"), "X.b");
        // end-of-text punctuation is not part of the url
        assert_eq!(text_url_replace("a.com", "X", "go a.com."), "go X.");
        assert_eq!(text_url_replace("", "X", "unchanged"), "unchanged");
    }

    #[test]
    fn test_getaddresses_direct() {
        assert_eq!(
            getaddresses(&["Me <me@example.com>"]),
            vec![("Me".to_string(), "me@example.com".to_string())]
        );
    }

    #[test]
    fn test_generate_tracking_message_id_format() {
        let message_id = generate_tracking_message_id(42);
        assert!(message_id.starts_with('<') && message_id.ends_with(">"), "{message_id}");
        assert!(message_id.contains("-openerp-42@"), "{message_id}");
    }
}

// --------------------------------------------------------------------------
// HTML helpers
// --------------------------------------------------------------------------

mod html_tools_tests {
    use super::*;

    #[test]
    fn test_plaintext2html() {
        let cases: [(&str, Option<&str>, bool, &str); 3] = [
            (
                "First \nSecond \nThird\n \nParagraph\n\r--\nSignature paragraph",
                Some("div"),
                true,
                "<div><p>First <br/>Second <br/>Third</p><p>Paragraph</p><p>--<br/>Signature paragraph</p></div>",
            ),
            (
                "First<p>It should be escaped</p>\nSignature",
                None,
                true,
                "<p>First&lt;p&gt;It should be escaped&lt;/p&gt;<br/>Signature</p>",
            ),
            ("First \nSecond \nThird", None, false, "First <br/>Second <br/>Third"),
        ];
        for (content, container_tag, with_paragraph, expected) in cases {
            assert_eq!(plaintext2html(content, container_tag, with_paragraph), expected, "plaintext2html is broken");
        }
    }

    #[test]
    fn test_append_to_html() {
        let test_samples: [(&str, &str, bool, bool, Option<&str>, &str); 4] = [
            (
                "<!DOCTYPE...><HTML encoding=\"blah\">some <b>content</b></HtMl>",
                "--\nYours truly",
                true,
                true,
                None,
                "<!DOCTYPE...><html encoding=\"blah\">some <b>content</b>\n<pre>--\nYours truly</pre>\n</html>",
            ),
            (
                "<!DOCTYPE...><HTML encoding=\"blah\">some <b>content</b></HtMl>",
                "--\nYours truly",
                true,
                false,
                None,
                "<!DOCTYPE...><html encoding=\"blah\">some <b>content</b>\n<p>--<br/>Yours truly</p>\n</html>",
            ),
            (
                "<html><body>some <b>content</b></body></html>",
                "--\nYours & <truly>",
                true,
                true,
                None,
                "<html><body>some <b>content</b>\n<pre>--\nYours &amp; &lt;truly&gt;</pre>\n</body></html>",
            ),
            (
                "<html><body>some <b>content</b></body></html>",
                "<!DOCTYPE...>\n<html><body>\n<p>--</p>\n<p>Yours truly</p>\n</body>\n</html>",
                false,
                false,
                None,
                "<html><body>some <b>content</b>\n\n\n<p>--</p>\n<p>Yours truly</p>\n\n\n</body></html>",
            ),
        ];
        for (html, content, plaintext_flag, preserve_flag, container_tag, expected) in test_samples {
            assert_eq!(
                append_content_to_html(html, content, plaintext_flag, preserve_flag, container_tag, true),
                expected,
                "append_content_to_html is broken"
            );
        }
    }

    #[test]
    fn test_is_html_empty() {
        for content in ["", " "] {
            assert!(is_html_empty(Some(content)), "should be empty: {content}");
        }
        assert!(is_html_empty(None));

        let void_html_samples = [
            "<section><br /> <b><i/></b></section>",
            "<section><br /> <b><i/ ></b></section>",
            "<section><br /> <b>< i/ ></b></section>",
            "<section><br /> <b>< i / ></b></section>",
            "<p><br></p>",
            "<p><br> </p>",
            "<p><br /></p >",
            "<p style=\"margin: 4px\"></p>",
            "<div style=\"margin: 4px\"></div>",
            "<p class=\"oe_testing\"><br></p>",
            "<p><span style=\"font-weight: bolder;\"><font style=\"color: rgb(255, 0, 0);\" class=\" \"></font></span><br></p>",
        ];
        for content in void_html_samples {
            assert!(is_html_empty(Some(content)), "Failed with {content}");
        }

        let valid_html_samples = [
            "<p><br>1</p>",
            "<p>1<br > </p>",
            "<p style=\"margin: 4px\">Hello World</p>",
            "<div style=\"margin: 4px\"><p>Hello World</p></div>",
            "<p><span style=\"font-weight: bolder;\"><font style=\"color: rgb(255, 0, 0);\" class=\" \">W</font></span><br></p>",
            "<span class=\"oi\" data-icon=\"favorite\"></span>",
            "<i class=\"fas fa-home\"></i>",
        ];
        for content in valid_html_samples {
            assert!(!is_html_empty(Some(content)), "Failed with {content}");
        }
    }

    #[test]
    fn test_html_html_to_inner_content() {
        let cases: [(&str, &str); 3] = [
            (
                "<div><p>First <br/>Second <br/>Third Paragraph</p><p>--<br/>Signature paragraph with a <a href=\"./link\">link</a></p></div>",
                "First Second Third Paragraph -- Signature paragraph with a link",
            ),
            (
                "<p>Now =&gt; processing&nbsp;entities&#8203;and extra whitespace too.  </p>",
                "Now => processing\u{a0}entities\u{200b}and extra whitespace too.",
            ),
            ("<div>Look what happens with <p>unmatched tags</div>", "Look what happens with unmatched tags"),
        ];
        for (content, expected) in cases {
            assert_eq!(html_to_inner_content(Some(content)), expected, "html_html_to_inner_content is broken");
        }
    }

    #[test]
    fn test_html_remove_links() {
        for (source, expected) in [
            ("<p><a href=\"https://odoo.com\">Odoo</a></p>", Some("<p>Odoo (https://odoo.com)</p>")),
            // label carries markup: url must go on the tail
            ("<p><a href=\"https://odoo.com\"><b>Odoo</b></a></p>", Some("<p><b>Odoo</b> (https://odoo.com)</p>")),
            // existing tail is preserved
            ("<p><a href=\"https://odoo.com\">Odoo</a> rocks</p>", Some("<p>Odoo (https://odoo.com) rocks</p>")),
            // parentheses in the url
            ("<p><a href=\"https://x.test/a_(b)\">l</a></p>", Some("<p>l (https://x.test/a_(b))</p>")),
            // no target to show: drop the tag, append nothing
            ("<p><a href=\"#installation\">see above</a></p>", Some("<p>see above</p>")),
            ("<p><a>dead</a></p>", Some("<p>dead</p>")),
            // dangerous schemes are flattened like any other
            ("<p><a href=\"javascript:alert(1)\">x</a></p>", Some("<p>x (javascript:alert(1))</p>")),
            ("<p>no link here</p>", Some("<p>no link here</p>")),
            // an image inside a link keeps rendering, the target becomes text
            (
                "<p><a href=\"https://x.test\"><img src=\"/web/image/1\"></a></p>",
                Some("<p><img src=\"/web/image/1\"> (https://x.test)</p>"),
            ),
            // several links in one node
            (
                "<p><a href=\"https://a.test\">a</a> and <a href=\"https://b.test\">b</a></p>",
                Some("<p>a (https://a.test) and b (https://b.test)</p>"),
            ),
            // falsy values
            ("", Some("")),
            ("   ", Some("   ")),
        ] {
            assert_eq!(html_remove_links(Some(source)), expected.map(String::from), "html_remove_links is broken with {source}");
        }
        assert_eq!(html_remove_links(None), None);
    }

    #[test]
    fn test_html_remove_xpath() {
        let cases: [(&str, &str, &str); 8] = [
            // base case with one element to remove
            ("<div>This is a <b>very</b> big deal.</div>", "//b", "<div>This is a \nbig deal.</div>"),
            // missing root
            ("This is a <b>very</b> big deal.", "//b", "<div>This is a \nbig deal.</div>"),
            // indented removal with complex xpath
            (
                "This is a <b>very <i>big</i>, important</b><span class=\"fa fa-money-bag delete\"> and lucrative</span> deal.",
                "//b | //i | //*[hasclass(\"delete\")]",
                "<div>This is a \ndeal.</div>",
            ),
            // removing the root
            ("<span>Remove root</span>", "//span", "<div></div>"),
            // removing the root that is automatically added
            ("Remove root", "//div", "<div>Remove root</div>"),
            // concatenation injection of nodes (should be safely escaped)
            (
                "<div><<span/>script<span/>><<span/>/script</span>></div>",
                "//span",
                "<div>&lt;\nscript\n&gt;&lt;\n/script&gt;</div>",
            ),
            // concatenation injection of strings
            ("<a>htt<span/>ps://www.example.com</a>", "//span", "<a>htt\nps://www.example.com</a>"),
            // attribute predicate (the tail merge always uses the \n separator)
            (
                "<div><span data-o-mail-quote=\"1\">quoted</span> keep</div>",
                "//*[@data-o-mail-quote=\"1\"]",
                "<div>\nkeep</div>",
            ),
        ];
        for (input_str, xpath, output_str) in cases {
            assert_eq!(html_remove_xpath(input_str, xpath), output_str, "html_remove_xpath is broken with {xpath}");
        }
    }

    #[test]
    fn test_prepend_html_content() {
        let body = "\n            <html>\n                <body>\n                    <div>test</div>\n                </body>\n            </html>\n        ";
        let content = "<span>content</span>";

        let result = prepend_html_content(body, content);
        let result = strip_spaces(&result);
        assert_eq!(result, "<html><body><span>content</span><div>test</div></body></html>");

        let result = prepend_html_content("<div>test</div>", content);
        let result = strip_spaces(&result);
        assert_eq!(result, "<span>content</span><div>test</div>");

        let body = "\n            <body>\n                <div>test</div>\n            </body>\n        ";
        let result = prepend_html_content(body, content);
        let result = strip_spaces(&result);
        assert_eq!(result, "<body><span>content</span><div>test</div></body>");

        let result = prepend_html_content(body, body);
        let result = strip_spaces(&result);
        assert_eq!(result, "<body><div>test</div><div>test</div></body>");
    }

    fn strip_spaces(s: &str) -> String {
        s.chars().filter(|c| !c.is_whitespace()).collect()
    }

    #[test]
    fn test_html2plaintext() {
        assert_eq!(html2plaintext(None, None, true), "");
        assert_eq!(html2plaintext(Some("\t"), None, true), "");
        assert_eq!(html2plaintext(Some("  "), None, true), "");
        assert_eq!(
            html2plaintext(
                Some(
                    "<h1>Title</h1>\n<h2>Sub title</h2>\n<br/>\n<h3>Sub sub title</h3>\n<h4>Sub sub sub title</h4>\n<p>Paragraph <em>with</em> <b>bold</b></p>\n<table><tr><td>table element 1</td></tr><tr><td>table element 2</td></tr></table>\n<p><special-chars>0 &lt; 10 &amp;  &nbsp; 10 &gt; 0</special-chars></p>"
                ),
                None,
                true
            ),
            "**Title**\n**Sub title**\n\n*Sub sub title*\nSub sub sub title\nParagraph /with/ *bold*\n\ntable element 1\ntable element 2\n0 < 10 & \u{a0} 10 > 0"
        );
        assert_eq!(
            html2plaintext(
                Some("<p><img src=\"/web/image/428-c064ab1b/test-image.jpg?access_token=f72b5ec5-a363-45fb-b9ad-81fc794d6d7b\" class=\"img img-fluid o_we_custom_image\"><br></p>"),
                None,
                true
            ),
            "test-image [1]\n\n\n[1] /web/image/428-c064ab1b/test-image.jpg?access_token=f72b5ec5-a363-45fb-b9ad-81fc794d6d7b"
        );
    }

    #[test]
    fn test_create_link() {
        assert_eq!(
            create_link("http://x.test", "link"),
            "<a href=\"http://x.test\" target=\"_blank\" rel=\"noreferrer noopener\">link</a>"
        );
    }

    #[test]
    fn test_html_keep_url() {
        assert_eq!(
            html_keep_url("See http://odoo.com for more"),
            "See <a href=\"http://odoo.com\" target=\"_blank\" rel=\"noreferrer noopener\">http://odoo.com</a> for more"
        );
        // urls inside quoted attribute values are not linked
        assert_eq!(html_keep_url("<p align=\"center\">http://odoo.com</p>"), "<p align=\"center\"><a href=\"http://odoo.com\" target=\"_blank\" rel=\"noreferrer noopener\">http://odoo.com</a></p>");
        assert_eq!(html_keep_url("href=\"http://odoo.com\""), "href=\"http://odoo.com\"");
    }

    #[test]
    fn test_validate_url() {
        assert_eq!(validate_url("www.odoo.com"), "http://www.odoo.com");
        assert_eq!(validate_url("odoo.com/contactus"), "http://odoo.com/contactus");
        assert_eq!(validate_url("http://odoo.com"), "http://odoo.com");
        assert_eq!(validate_url("https://odoo.com"), "https://odoo.com");
        assert_eq!(validate_url("ftp://odoo.com"), "ftp://odoo.com");
        assert_eq!(validate_url("ftps://odoo.com"), "ftps://odoo.com");
        assert_eq!(validate_url("mailto:info@odoo.com"), "http://mailto:info@odoo.com");
    }
}

// --------------------------------------------------------------------------
// Sanitizer
// --------------------------------------------------------------------------

mod sanitizer_tests {
    use super::*;

    fn sanitize(src: &str) -> String {
        html_sanitize(Some(src), true, true, false, false, true, true, false, false, "html")
            .expect("silent sanitize never fails")
            .unwrap_or_default()
    }

    #[test]
    fn test_abrupt_close() {
        let payload = "<!--> <script> alert(1) </script> -->";
        let html_result = sanitize(payload);
        assert!(!html_result.contains("alert(1)"), "{html_result}");

        let payload = "<!---> <script> alert(1) </script> -->";
        let html_result = sanitize(payload);
        assert!(!html_result.contains("alert(1)"), "{html_result}");
    }

    #[test]
    fn test_abrut_malformed() {
        let payload = "<!--!> <script> alert(1) </script> -->";
        let html_result = sanitize(payload);
        assert!(!html_result.contains("alert(1)"), "{html_result}");

        let payload = "<!---!> <script> alert(1) </script> -->";
        let html_result = sanitize(payload);
        assert!(!html_result.contains("alert(1)"), "{html_result}");
    }

    #[test]
    fn test_basic_sanitizer() {
        // the plain-text cases depend on libxml2 wrapping text in <p> (see the
        // status file) — only the structural cases are ported here.
        let cases: [(&str, &str); 4] = [
            ("<div>a<div>b</div></div>", "<div>a<div>b</div></div>"),
            ("<div><div>a</div></div>", "<div><div>a</div></div>"),
            ("<script> alert(1) </script>", ""),
            ("<head><title>Title of the document</title><head>", ""),
        ];
        for (content, expected) in cases {
            let html = sanitize(content);
            assert_eq!(html, expected, "html_sanitize is broken with {content}");
            // idempotent
            let html2 = sanitize(&html);
            assert_eq!(html2, expected, "html_sanitize is not idempotent on {content}");
        }
    }

    #[test]
    fn test_comment_malformed() {
        let html = "<!-- malformed-close --!> <img src='x' onerror='alert(1)'></img> --> comment <!-- normal comment --> --> out of context balise --!>";
        let html_result = sanitize(html);
        assert!(!html_result.contains("alert(1)"), "{html_result}");
    }

    #[test]
    fn test_comment_multiline() {
        let payload = "\n            <div> <!--\n                multi line comment\n                --!> </div> <script> alert(1) </script> -->\n        ";
        let html_result = sanitize(payload);
        assert!(!html_result.contains("alert(1)"), "{html_result}");
    }

    #[test]
    fn test_evil_malicious_code() {
        let cases = [
            "<IMG SRC=javascript:alert('XSS')>",
            "<IMG SRC=\"jav&#x0D;ascript:alert('XSS');\">",
            "<IMG SRC=\"jav&#x0A;ascript:alert('XSS');\">",
            "<IMG SRC=\"jav   ascript:alert('XSS');\">",
            "<IMG SRC=\"jav&#x09;ascript:alert('XSS');\">",
            "<IMG SRC=\"javascript:alert('XSS')\"",
            "<SCRIPT/SRC=\"http://ha.ckers.org/xss.js\"></SCRIPT>",
            "<INPUT TYPE=\"IMAGE\" SRC=\"javascript:alert('XSS');\">",
            "<BODY BACKGROUND=\"javascript:alert('XSS')\">",
            "<IMG DYNSRC=\"javascript:alert('XSS')\">",
            "<IMG LOWSRC=\"javascript:alert('XSS')\">",
            "<TABLE BACKGROUND=\"javascript:alert('XSS')\">",
            "<TABLE><TD BACKGROUND=\"javascript:alert('XSS')\">",
            "<DIV STYLE=\"background-image: url(javascript:alert('XSS'))\">",
            "<IMG SRC='vbscript:msgbox(\"XSS\")'>",
            "<BODY ONLOAD=alert('XSS')>",
            "<LINK REL=\"stylesheet\" HREF=\"javascript:alert('XSS');\">",
            "<LINK REL=\"stylesheet\" HREF=\"http://ha.ckers.org/xss.css\">",
            "<STYLE>@import'http://ha.ckers.org/xss.css';</STYLE>",
            "<META HTTP-EQUIV=\"Link\" Content=\"<http://ha.ckers.org/xss.css>; REL=stylesheet\">",
            "<STYLE>BODY{-moz-binding:url(\"http://ha.ckers.org/xssmoz.xml#xss\")}</STYLE>",
            "<IMG STYLE=\"xss:expr/*XSS*/ession(alert('XSS'))\">",
            "<SVG XMLNS:XLINK=\"http://www.w3.org/1999/xlink\"><A XLINK:HREF=\"javascript:alert('XSS')\">X</A></SVG>",
            "<a href=j\u{0000}avascript:alert(1)>Hello</a>",
            "<a href=j\u{0020}avascript:alert(1)>Hello</a>",
            "<a href=j\u{001b}avascript:alert(1)>Hello</a>",
        ];
        for content in cases {
            let html = sanitize(content);
            assert!(
                !html.contains("javascript"),
                "html_sanitize did not remove a malicious javascript in {content} ({html})"
            );
            assert!(
                !html.contains("ha.ckers.org") || html.contains("http://ha.ckers.org/xss.css"),
                "html_sanitize did not remove a malicious code in {content} ({html})"
            );
        }

        let content = "<!--[if gte IE 4]><SCRIPT>alert('XSS');</SCRIPT><![endif]-->";
        let sanitized = html_sanitize(Some(content), false, true, false, false, true, true, false, false, "html").unwrap();
        assert_eq!(sanitized, Some(String::new()), "down-level hidden block should be emptied");
    }

    #[test]
    fn test_outlook_mail_sanitize() {
        let case = "<div class=\"WordSection1\">\n<p class=\"MsoNormal\">Here is a test mail<o:p></o:p></p>\n<p class=\"MsoNormal\"><o:p>&nbsp;</o:p></p>\n<p class=\"MsoNormal\">With a break line<o:p></o:p></p>\n<p class=\"MsoNormal\"><o:p>&nbsp;</o:p></p>\n<p class=\"MsoNormal\"><o:p>&nbsp;</o:p></p>\n<p class=\"MsoNormal\">Then two<o:p></o:p></p>\n<p class=\"MsoNormal\"><o:p>&nbsp;</o:p></p>\n<div>\n<div style=\"border:none;border-top:solid #E1E1E1 1.0pt;padding:3.0pt 0in 0in 0in\">\n<p class=\"MsoNormal\"><b>From:</b> Mitchell Admin &lt;dummy@example.com&gt;\n<br>\n<b>Sent:</b> Monday, November 20, 2023 8:34 AM<br>\n<b>To:</b> test user &lt;dummy@example.com&gt;<br>\n<b>Subject:</b> test (#23)<o:p></o:p></p>\n</div>\n</div>";

        let expected = "<div class=\"WordSection1\">\n<p class=\"MsoNormal\">Here is a test mail</p>\n<p class=\"MsoNormal\">&nbsp;</p>\n<p class=\"MsoNormal\">With a break line</p>\n<p class=\"MsoNormal\">&nbsp;</p>\n<p class=\"MsoNormal\">&nbsp;</p>\n<p class=\"MsoNormal\">Then two</p>\n<p class=\"MsoNormal\">&nbsp;</p>\n<div>\n<div style=\"border:none;border-top:solid #E1E1E1 1.0pt;padding:3.0pt 0in 0in 0in\">\n<p class=\"MsoNormal\"><b>From:</b> Mitchell Admin &lt;dummy@example.com&gt;\n<br>\n<b>Sent:</b> Monday, November 20, 2023 8:34 AM<br>\n<b>To:</b> test user &lt;dummy@example.com&gt;<br>\n<b>Subject:</b> test (#23)</p>\n</div>\n</div></div>";

        let result = sanitize(case);
        assert_eq!(result, expected, "html_sanitize is broken on the outlook case");
    }

    #[test]
    fn test_sanitize_unescape_emails() {
        let not_emails = [
            "<blockquote cite=\"mid:CAEJSRZvWvud8c6Qp=wfNG6O1+wK3i_jb33qVrF7XyrgPNjnyUA@mail.gmail.com\" type=\"cite\">cat</blockquote>",
            "<img alt=\"@github-login\" class=\"avatar\" src=\"/web/image/pi\" height=\"36\" width=\"36\">",
        ];
        for not_email in not_emails {
            let sanitized = sanitize(not_email);
            let left_part = not_email.split('>').next().unwrap();
            assert!(
                !sanitized.contains(&odoo_tools_escape(not_email)),
                "html_sanitize stripped emails of original html: {sanitized}"
            );
            assert!(sanitized.contains(left_part), "html_sanitize lost the original tag: {sanitized}");
        }
    }

    #[test]
    fn test_style_parsing() {
        let test_data = [
            (
                "<span style=\"position: fixed; top: 0px; left: 50px; width: 40%; height: 50%; background-color: red;\">Coin coin </span>",
                vec!["background-color:red", "Coin coin"],
                vec!["position", "top", "left"],
            ),
            (
                "<div style='before: \"Email Address; coincoin cheval: lapin\";  \n   font-size: 30px; max-width: 100%; after: \"Not sure\n    \n          this; means: anything ?#ùµ\"\n    ; some-property: 2px; top: 3'>youplaboum</div>",
                vec!["font-size:30px", "youplaboum"],
                vec!["some-property", "top", "cheval"],
            ),
            ("<span style=\"width\">Coincoin</span>", Vec::<&str>::new(), vec!["width"]),
            (
                "<ol style=\"list-style: lower-alpha; position: fixed\"><li>Apple</li></ol>",
                vec!["list-style:lower-alpha", "Apple"],
                vec!["position"],
            ),
        ];

        for (test, in_lst, out_lst) in &test_data {
            let new_html = html_sanitize(Some(test), true, true, false, true, true, true, false, false, "html")
                .expect("silent sanitize never fails")
                .unwrap_or_default();
            for text in in_lst {
                assert!(new_html.contains(text), "'{text}' should be in '{new_html}'");
            }
            for text in out_lst {
                assert!(!new_html.contains(text), "'{text}' should not be in '{new_html}'");
            }
        }

        // style should not be sanitized if removed
        let new_html = html_sanitize(
            Some(test_data[0].0),
            true,
            true,
            false,
            false,
            true,
            true,
            true,
            false,
            "html",
        )
        .expect("silent sanitize never fails")
        .unwrap_or_default();
        assert_eq!(new_html, "<span>Coin coin </span>");
    }

    #[test]
    fn test_style_class_only() {
        // strip_classes removes the whole class attribute even when the other
        // attributes are kept (Python `_Cleaner.strip_class`).
        let source = "<div class=\"remove-me keep-me\" style=\"color: blue;\">test</div>";
        let html = html_sanitize(Some(source), true, true, false, true, true, true, false, true, "html")
            .expect("silent sanitize never fails")
            .unwrap_or_default();
        assert!(!html.contains("remove-me"), "{html}");
        assert!(!html.contains("keep-me"), "{html}");
        assert!(!html.contains("class="), "{html}");
        assert!(html.contains("color:blue"), "{html}");
    }

    #[test]
    fn test_edi_source() {
        let source = "<div><span style=\"font-family: 'Lucida Grande', Ubuntu, Arial, Verdana, sans-serif;\">ok</span><img src=\"https://www.paypal.com/en_US/i/btn/btn_paynowCC_LG.gif\"></div><body></html>";
        let html = sanitize(source);
        assert!(
            html.contains("font-family: 'Lucida Grande', Ubuntu, Arial, Verdana, sans-serif;"),
            "html_sanitize removed valid styling: {html}"
        );
        assert!(
            html.contains("src=\"https://www.paypal.com/en_US/i/btn/btn_paynowCC_LG.gif\""),
            "html_sanitize removed valid img: {html}"
        );
        assert!(!html.contains("</body></html>"), "html_sanitize did not remove extra closing tags: {html}");
    }

    #[test]
    fn test_quote_basic_text() {
        let test_data: [(&str, Vec<&str>, Vec<&str>); 3] = [
            (
                "This is Sparta!\n--\nAdministrator\n+9988776655",
                vec!["This is Sparta!"],
                vec!["\n--\nAdministrator\n+9988776655"],
            ),
            ("<p>This is Sparta!\n--\nAdministrator</p>", vec![], vec!["\n--\nAdministrator"]),
            (
                "This is Sparta!\n>Ah bon ?\nCertes\n> Chouette !\nClair",
                vec!["This is Sparta!", "Certes", "Clair"],
                vec!["\n>Ah bon ?", "\n> Chouette !"],
            ),
        ];
        for (test, in_lst, out_lst) in test_data {
            let new_html = sanitize(test);
            for text in in_lst {
                assert!(new_html.contains(text), "'{text}' should be in '{new_html}'");
            }
            for text in out_lst {
                assert!(
                    new_html.contains(&format!(
                        "<span data-o-mail-quote=\"1\">{}</span>",
                        odoo_tools_escape(text)
                    )),
                    "'<span data-o-mail-quote=\"1\">{text}</span>' should be in '{new_html}'"
                );
            }
        }
    }

    #[test]
    fn test_quote_signature() {
        let new_html = sanitize("<div>Hello<pre>--<br />Administrator</pre></div>");
        assert!(new_html.contains("<pre data-o-mail-quote=\"1\">--"), "{new_html}");
        assert!(new_html.contains("<br data-o-mail-quote=\"1\">"), "{new_html}");
    }

    #[test]
    fn test_quote_signature_container_propagation() {
        // Test that applying normalization twice doesn't quote more than wanted.
        let bare_signature_body = "<div><div><p>Hello</p><p>Here is your document</p></div><div>--<br>Mark Demo</div><div class=\"bg-300\"></div></div>";
        let expected_result = "<div data-o-mail-quote-container=\"1\"><div><p>Hello</p><p>Here is your document</p></div><div data-o-mail-quote=\"1\">--<br data-o-mail-quote=\"1\">Mark Demo</div><div class=\"bg-300\" data-o-mail-quote=\"1\"></div></div>";
        let sanitized_once = sanitize(bare_signature_body);
        let sanitized_twice = sanitize(&sanitized_once);
        assert_eq!(sanitized_once, expected_result, "first normalization differs");
        assert_eq!(sanitized_twice, expected_result, "second normalization differs (not idempotent)");
    }

    #[test]
    fn test_quote_blockquote() {
        let html = sanitize("<div>co<blockquote>cou</blockquote>cou</div>");
        assert!(html.contains("<blockquote data-o-mail-quote-node=\"1\" data-o-mail-quote=\"1\">"), "{html}");
    }

    #[test]
    fn test_misc() {
        // False / void should not crash
        assert_eq!(html_sanitize(Some(""), true, true, false, false, true, true, false, false, "html").unwrap(), Some(String::new()));
        assert_eq!(html_sanitize(None, true, true, false, false, true, true, false, false, "html").unwrap(), None);

        // Message with xml and doctype tags don't crash
        let html = sanitize(
            "<?xml version=\"1.0\" encoding=\"iso-8859-1\"?>\n<!DOCTYPE html PUBLIC \"-//W3C//DTD XHTML 1.0 Transitional//EN\"\n         \"http://www.w3.org/TR/xhtml1/DTD/xhtml1-transitional.dtd\">\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xml:lang=\"en\" lang=\"en\">\n <head>\n  <title>404 - Not Found</title>\n </head>\n <body>\n  <h1>404 - Not Found</h1>\n </body>\n</html>\n",
        );
        assert!(!html.contains("encoding"), "{html}");
        assert!(!html.contains("<title>404 - Not Found</title>"), "{html}");
        assert!(html.contains("<h1>404 - Not Found</h1>"), "{html}");
    }

    #[test]
    fn test_meta_charset_mismatch() {
        let metas = [
            "<meta content=\"text/html; charset=%s\" http-equiv=\"Content-Type\">",
            "<meta charset=\"%s\">",
        ];
        for meta in metas {
            for charset in ["unicode", "utf-16"] {
                let src = format!(
                    "<html><head>{}</head><body><p>Please find attached your invoice <b>INV/2024/0001</b>.</p></body></html>",
                    meta.replace("%s", charset)
                );
                let html = sanitize(&src);
                assert!(html.contains("Please find attached your invoice"), "{charset}: {html}");
                assert!(html.contains("<b>INV/2024/0001</b>"), "{charset}: {html}");
            }
        }
    }

    #[test]
    fn test_cid_with_at() {
        let img_tag = "<img src=\"@\">";
        let sanitized = html_sanitize(Some(img_tag), true, false, false, false, true, true, false, true, "html")
            .expect("silent sanitize never fails")
            .unwrap_or_default();
        assert_eq!(img_tag, sanitized, "img with cid containing @ shouldn't be escaped");
    }

    #[test]
    fn test_keep_zws_empty_inline_attribute() {
        // The editor needs this attribute to put the ZWS back in the empty inline on load.
        let html = "<span data-oe-zws-empty-inline=\"\"></span>";
        let sanitized = html_sanitize(Some(html), true, true, true, false, true, true, false, false, "html")
            .expect("silent sanitize never fails")
            .unwrap_or_default();
        assert_eq!(html, sanitized);
    }

    #[test]
    fn test_silent_sanitize_fallback() {
        // html_normalize never fails on empty documents (returns ''), so the
        // unknown-error fallback only triggers on unexpected internal errors;
        // the Python contract is checked via the public behavior:
        assert_eq!(
            html_sanitize(Some("<!-- just a comment -->"), true, true, false, false, true, true, false, false, "html").unwrap(),
            Some(String::new())
        );
    }
}

// --------------------------------------------------------------------------
// DOM / fromstring
// --------------------------------------------------------------------------

mod dom_tests {
    use super::*;

    #[test]
    fn test_serialize_escapes() {
        let dom = Dom::parse_html("<div title=\"a<b\">1 &lt; 2 &amp; 3 &gt; 2</div>", false);
        let root = dom.structure_children(dom.root())[0];
        assert_eq!(
            dom::serialize(&dom, root, "html"),
            "<div title=\"a&lt;b\">1 &lt; 2 &amp; 3 &gt; 2</div>"
        );
    }

    #[test]
    fn test_serialize_void_elements() {
        let dom = Dom::parse_html("<p>a<br>b<img src=\"x\"></p>", false);
        let root = dom.structure_children(dom.root())[0];
        assert_eq!(dom::serialize(&dom, root, "html"), "<p>a<br>b<img src=\"x\"></p>");
    }

    #[test]
    fn test_serialize_xml_method() {
        let dom = Dom::parse_html("<p>a<br>b</p>", false);
        let root = dom.structure_children(dom.root())[0];
        assert_eq!(dom::serialize(&dom, root, "xml"), "<p>a<br/>b</p>");
    }

    #[test]
    fn test_fromstring_single_element() {
        let (_dom, doc, single) = fromstring("<p>Hello</p>").unwrap();
        assert_eq!(_dom.tag(doc), Some("p"));
        assert!(single);
    }

    #[test]
    fn test_fromstring_multiple_elements() {
        let (_dom, doc, single) = fromstring("<p>a</p><p>b</p>").unwrap();
        assert_eq!(_dom.tag(doc), Some("div"));
        assert!(!single);
    }

    #[test]
    fn test_fromstring_full_html() {
        let (_dom, doc, single) = fromstring("<html><head><title>t</title></head><body><p>x</p></body></html>").unwrap();
        assert_eq!(_dom.tag(doc), Some("html"));
        assert!(!single);
    }

    #[test]
    fn test_fromstring_empty() {
        assert!(fromstring("<!-- just a comment -->").is_err());
        assert!(fromstring("   ").is_err());
    }

    #[test]
    fn test_lxml_remove_element_preserve_tail() {
        let mut dom = Dom::parse_html("<div>This is a <b>very</b> big deal.</div>", false);
        let b = dom.find_descendants_tagged(dom.root(), "b")[0];
        assert!(lxml_remove_element_preserve_tail(&mut dom, b, "\n"));
        let root = dom.structure_children(dom.root())[0];
        assert_eq!(dom::serialize(&dom, root, "html"), "<div>This is a \nbig deal.</div>");
        // no parent -> False
        let root = dom.root();
        assert!(!lxml_remove_element_preserve_tail(&mut dom, root, "\n"));
    }

    #[test]
    fn test_tag_quote_text_quotes() {
        // like the Python test_quote_basic_text, each "\n>" line gets its own
        // quoted span
        let mut dom = Dom::parse_html("<div><p>top</p><p>\n>Ah bon ?\nCertes</p></div>", false);
        for el in dom.iter_elements(dom.root()) {
            tag_quote(&mut dom, el);
        }
        let html = dom::serialize(&dom, dom.root(), "html");
        assert!(
            html.contains(&format!(
                "<span data-o-mail-quote=\"1\">{}</span>",
                odoo_tools_escape("\n>Ah bon ?")
            )),
            "{html}"
        );
        assert!(html.contains("Certes"), "{html}");
    }

    #[test]
    fn test_html_normalize_div_strip() {
        let result = html_normalize(Some("<p>a</p><p>b</p>"), None, "html").unwrap().unwrap();
        assert_eq!(result, "<p>a</p><p>b</p>");
    }

    #[test]
    fn test_html_normalize_comment_only() {
        assert_eq!(html_normalize(Some("<!-- -->"), None, "html").unwrap(), Some(String::new()));
        assert_eq!(html_normalize(Some(""), None, "html").unwrap(), Some(String::new()));
        assert_eq!(html_normalize(None, None, "html").unwrap(), None);
    }
}

// --------------------------------------------------------------------------
// decode_message_header
// --------------------------------------------------------------------------

mod message_header_tests {
    use super::*;

    #[test]
    fn test_decode_message_header() {
        let raw = b"References: <a@x>\r\n <b@y>\r\nReferences: \r\nMessage-ID: <mid@z>\r\n\r\nbody";
        let message = mail_parser::MessageParser::default().parse(raw).expect("parses");
        assert_eq!(decode_message_header(&message, "References", " "), "<a@x> <b@y>");
        assert_eq!(decode_message_header(&message, "message-id", " "), "<mid@z>");
        assert_eq!(decode_message_header(&message, "Missing", " "), "");
    }
}
