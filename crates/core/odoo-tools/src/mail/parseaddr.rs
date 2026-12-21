//! Port of the CPython `email._parseaddr.AddrlistClass` used by
//! `email.utils.getaddresses` (copyright Python Software Foundation; lifted
//! from rfc822.py, see Lib/email/_parseaddr.py of CPython 3.13).
//!
//! `odoo/tools/mail.py` only ever calls `getaddresses(fieldvalues)` with the
//! non-strict behavior (`strict=False` in the CPython signature), which is
//! exactly `AddrlistClass(', '.join(fieldvalues)).getaddrlist()`. That is what
//! [`getaddresses`] implements here; `parseaddr` is not used by mail.py and is
//! not ported.
//!
//! The parser is a character-by-character port of the Python original so the
//! (sometimes odd) results of malformed inputs — which Odoo's tests rely on —
//! are preserved exactly.

const EMPTYSTRING: &str = "";

/// The specials of RFC 2822 as used by the Python parser.
const SPECIALS: &[char] = &['(', ')', '<', '>', '@', ',', ':', ';', '.', '"', '[', ']'];
/// `self.LWS`: linear white space.
const LWS: &[char] = &[' ', '\t'];
/// `self.CR`.
const CR: &[char] = &['\r', '\n'];
/// `self.atomends = specials + LWS + CR`.
fn atomends_chars() -> Vec<char> {
    let mut v = SPECIALS.to_vec();
    v.extend_from_slice(LWS);
    v.extend_from_slice(CR);
    v
}
/// `self.phraseends = atomends` without `'.'` (RFC 2822 allows dots in
/// obsolete phrases).
fn phraseends_chars() -> Vec<char> {
    atomends_chars().into_iter().filter(|&c| c != '.').collect()
}

fn in_chars(list: &[char], c: char) -> bool {
    list.contains(&c)
}

/// `class AddrlistClass` — address parser class by Ben Escoto.
struct AddrlistClass {
    field: Vec<char>,
    pos: usize,
    commentlist: Vec<String>,
    atomends: Vec<char>,
    phraseends: Vec<char>,
}

impl AddrlistClass {
    fn new(field: &str) -> AddrlistClass {
        AddrlistClass {
            field: field.chars().collect(),
            pos: 0,
            commentlist: Vec::new(),
            atomends: atomends_chars(),
            phraseends: phraseends_chars(),
        }
    }

    fn len(&self) -> usize {
        self.field.len()
    }

    fn char_at(&self, pos: usize) -> Option<char> {
        self.field.get(pos).copied()
    }

    /// `gotonext`: skip white space and extract comments; returns the skipped
    /// white space.
    fn gotonext(&mut self) -> String {
        let mut wslist = Vec::new();
        while self.pos < self.len() {
            let c = self.char_at(self.pos).unwrap();
            if c == ' ' || c == '\t' || c == '\n' || c == '\r' {
                if c != '\n' && c != '\r' {
                    wslist.push(c);
                }
                self.pos += 1;
            } else if c == '(' {
                let comment = self.getcomment();
                self.commentlist.push(comment);
            } else {
                break;
            }
        }
        wslist.iter().collect()
    }

    /// `getaddrlist`: parse all addresses.
    fn getaddrlist(&mut self) -> Vec<(String, String)> {
        let mut result = Vec::new();
        while self.pos < self.len() {
            let ad = self.getaddress();
            if ad.is_empty() {
                result.push((EMPTYSTRING.to_string(), EMPTYSTRING.to_string()));
            } else {
                result.extend(ad);
            }
        }
        result
    }

    /// `getaddress`: parse the next address.
    fn getaddress(&mut self) -> Vec<(String, String)> {
        self.commentlist.clear();
        self.gotonext();

        let oldpos = self.pos;
        let oldcl = self.commentlist.clone();
        let plist = self.getphraselist();

        self.gotonext();
        let mut returnlist: Vec<(String, String)> = Vec::new();

        if self.pos >= self.len() {
            // Bad email address technically, no domain.
            if !plist.is_empty() {
                let name = self.commentlist.join(" ");
                returnlist = vec![(name, plist[0].clone())];
            }
        } else {
            let c = self.char_at(self.pos).unwrap();
            if c == '.' || c == '@' {
                // email address is just an addrspec
                // this isn't very efficient since we start over
                self.pos = oldpos;
                self.commentlist = oldcl;
                let addrspec = self.getaddrspec();
                let name = self.commentlist.join(" ");
                returnlist = vec![(name, addrspec)];
            } else if c == ':' {
                // address is a group
                returnlist = Vec::new();
                let fieldlen = self.len();
                self.pos += 1;
                while self.pos < self.len() {
                    self.gotonext();
                    if self.pos < fieldlen && self.char_at(self.pos) == Some(';') {
                        self.pos += 1;
                        break;
                    }
                    returnlist.extend(self.getaddress());
                }
            } else if c == '<' {
                // Address is a phrase then a route addr
                let routeaddr = self.getrouteaddr();
                if !self.commentlist.is_empty() {
                    let name = format!("{} ({})", plist.join(" "), self.commentlist.join(" "));
                    returnlist = vec![(name, routeaddr)];
                } else {
                    let name = plist.join(" ");
                    returnlist = vec![(name, routeaddr)];
                }
            } else {
                if !plist.is_empty() {
                    let name = self.commentlist.join(" ");
                    returnlist = vec![(name, plist[0].clone())];
                } else if in_chars(SPECIALS, c) {
                    self.pos += 1;
                }
            }
        }

        self.gotonext();
        if self.pos < self.len() && self.char_at(self.pos) == Some(',') {
            self.pos += 1;
        }
        returnlist
    }

    /// `getrouteaddr`: parse a route address (Return-path value).
    ///
    /// This method just skips all the route stuff and returns the addrspec.
    fn getrouteaddr(&mut self) -> String {
        if self.char_at(self.pos) != Some('<') {
            return EMPTYSTRING.to_string();
        }

        let mut expectroute = false;
        self.pos += 1;
        self.gotonext();
        let mut adlist = EMPTYSTRING.to_string();
        while self.pos < self.len() {
            if expectroute {
                self.getdomain();
                expectroute = false;
            } else if self.char_at(self.pos) == Some('>') {
                self.pos += 1;
                break;
            } else if self.char_at(self.pos) == Some('@') {
                self.pos += 1;
                expectroute = true;
            } else if self.char_at(self.pos) == Some(':') {
                self.pos += 1;
            } else {
                adlist = self.getaddrspec();
                self.pos += 1;
                break;
            }
            self.gotonext();
        }
        adlist
    }

    /// `getaddrspec`: parse an RFC 2822 addr-spec.
    fn getaddrspec(&mut self) -> String {
        let mut aslist: Vec<String> = Vec::new();

        self.gotonext();
        while self.pos < self.len() {
            let mut preserve_ws = true;
            let c = self.char_at(self.pos).unwrap();
            if c == '.' {
                if !aslist.is_empty() && aslist.last().map(|s| s.trim().is_empty()).unwrap_or(false) {
                    aslist.pop();
                }
                aslist.push(".".to_string());
                self.pos += 1;
                preserve_ws = false;
            } else if c == '"' {
                aslist.push(format!("\"{}\"", quote(&self.getquote())));
            } else if in_chars(&self.atomends, c) {
                if !aslist.is_empty() && aslist.last().map(|s| s.trim().is_empty()).unwrap_or(false) {
                    aslist.pop();
                }
                break;
            } else {
                let ends = self.atomends.clone();
                aslist.push(self.getatom(&ends));
            }
            let ws = self.gotonext();
            if preserve_ws && !ws.is_empty() {
                aslist.push(ws);
            }
        }

        if self.pos >= self.len() || self.char_at(self.pos) != Some('@') {
            return aslist.join(EMPTYSTRING);
        }

        aslist.push("@".to_string());
        self.pos += 1;
        self.gotonext();
        let domain = self.getdomain();
        if domain.is_empty() {
            // Invalid domain, return an empty address instead of returning a
            // local part to denote failed parsing.
            return EMPTYSTRING.to_string();
        }
        format!("{}{}", aslist.join(EMPTYSTRING), domain)
    }

    /// `getdomain`: get the complete domain name from an address.
    fn getdomain(&mut self) -> String {
        let mut sdlist: Vec<String> = Vec::new();
        while self.pos < self.len() {
            let c = self.char_at(self.pos).unwrap();
            if in_chars(LWS, c) {
                self.pos += 1;
            } else if c == '(' {
                let comment = self.getcomment();
                self.commentlist.push(comment);
            } else if c == '[' {
                sdlist.push(self.getdomainliteral());
            } else if c == '.' {
                self.pos += 1;
                sdlist.push(".".to_string());
            } else if c == '@' {
                // bpo-34155: Don't parse domains with two `@` like
                // `a@malicious.org@important.com`.
                return EMPTYSTRING.to_string();
            } else if in_chars(&self.atomends, c) {
                break;
            } else {
                let ends = self.atomends.clone();
                sdlist.push(self.getatom(&ends));
            }
        }
        sdlist.join(EMPTYSTRING)
    }

    /// `getdelimited`: parse a header fragment delimited by special
    /// characters.
    fn getdelimited(&mut self, beginchar: char, endchars: &[char], allowcomments: bool) -> String {
        if self.char_at(self.pos) != Some(beginchar) {
            return EMPTYSTRING.to_string();
        }

        let mut slist: Vec<String> = vec![EMPTYSTRING.to_string()];
        let mut quote = false;
        self.pos += 1;
        while self.pos < self.len() {
            let c = self.char_at(self.pos).unwrap();
            if quote {
                slist.push(c.to_string());
                quote = false;
            } else if in_chars(endchars, c) {
                self.pos += 1;
                break;
            } else if allowcomments && c == '(' {
                slist.push(self.getcomment());
                continue; // have already advanced pos from getcomment
            } else if c == '\\' {
                quote = true;
            } else {
                slist.push(c.to_string());
            }
            self.pos += 1;
        }
        slist.join(EMPTYSTRING)
    }

    /// `getquote`: get a quote-delimited fragment from the field.
    fn getquote(&mut self) -> String {
        let endchars = ['"', '\r'];
        self.getdelimited('"', &endchars, false)
    }

    /// `getcomment`: get a parenthesis-delimited fragment from the field.
    fn getcomment(&mut self) -> String {
        let endchars = [')', '\r'];
        self.getdelimited('(', &endchars, true)
    }

    /// `getdomainliteral`: parse an RFC 2822 domain-literal.
    fn getdomainliteral(&mut self) -> String {
        let endchars = [']', '\r'];
        format!("[{}]", self.getdelimited('[', &endchars, false))
    }

    /// `getatom`: parse an RFC 2822 atom.
    fn getatom(&mut self, atomends: &[char]) -> String {
        let mut atomlist: Vec<String> = vec![EMPTYSTRING.to_string()];
        while self.pos < self.len() {
            let c = self.char_at(self.pos).unwrap();
            if in_chars(atomends, c) {
                break;
            } else {
                atomlist.push(c.to_string());
            }
            self.pos += 1;
        }
        atomlist.join(EMPTYSTRING)
    }

    /// `getphraselist`: parse a sequence of RFC 2822 phrases.
    ///
    /// A phrase is a sequence of words, which are in turn either RFC 2822
    /// atoms or quoted-strings. Phrases are canonicalized by squeezing all
    /// runs of continuous whitespace into one space.
    fn getphraselist(&mut self) -> Vec<String> {
        let mut plist: Vec<String> = Vec::new();

        while self.pos < self.len() {
            let c = self.char_at(self.pos).unwrap();
            if c == ' ' || c == '\t' || c == '\r' || c == '\n' {
                self.pos += 1;
            } else if c == '"' {
                plist.push(self.getquote());
            } else if c == '(' {
                let comment = self.getcomment();
                self.commentlist.push(comment);
            } else if in_chars(&self.phraseends, c) {
                break;
            } else {
                let ends = self.phraseends.clone();
                plist.push(self.getatom(&ends));
            }
        }

        plist
    }
}

/// `email._parseaddr.quote`: prepare a string to be used in a quoted string.
/// Turns backslash and double quote characters into quoted pairs.
fn quote(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// `email.utils.getaddresses(fieldvalues, strict=False)` — the non-strict
/// behavior mail.py relies on: the field values are joined with `', '` and
/// parsed as one address list.
pub(crate) fn getaddresses(fieldvalues: &[&str]) -> Vec<(String, String)> {
    let joined = fieldvalues.join(", ");
    let mut parser = AddrlistClass::new(&joined);
    parser.getaddrlist()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simple_addresses() {
        assert_eq!(
            getaddresses(&["Me <me@example.com>"]),
            vec![("Me".to_string(), "me@example.com".to_string())]
        );
        assert_eq!(
            getaddresses(&["\"Me, myself\" <me@example.com>"]),
            vec![("Me, myself".to_string(), "me@example.com".to_string())]
        );
        assert_eq!(
            getaddresses(&["a@x.com, b@y.com"]),
            vec![
                ("".to_string(), "a@x.com".to_string()),
                ("".to_string(), "b@y.com".to_string())
            ]
        );
        assert_eq!(getaddresses(&[""]), Vec::<(String, String)>::new());
    }

    #[test]
    fn odd_inputs_match_cpython() {
        // The domain parser swallows the following words (getdomain skips
        // whitespace); the phrase becomes the local part and the whole
        // address ends up in the email slot — mail.py's
        // `_parse_based_on_spaces` then splits it back.
        assert_eq!(
            getaddresses(&["Hello alfred.astaire@test.example.com how are you ?"]),
            vec![("".to_string(), "Hello alfred.astaire@test.example.comhowareyou?".to_string())]
        );
        // '@gmail.com'-style addresses come back verbatim.
        assert_eq!(
            getaddresses(&["@gmail.com"]),
            vec![("".to_string(), "@gmail.com".to_string())]
        );
    }
}
