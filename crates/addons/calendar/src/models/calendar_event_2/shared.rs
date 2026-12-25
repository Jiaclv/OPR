//! Shared plumbing of the `calendar_event.py:96-1597` port (unit
//! calendar-mdl-calendar_event_2): the `Value`-boundary conversions used by
//! the dynamic calls, the pure helpers the model methods share, and the local
//! stand-ins for the imports of the Python file that live in other units
//! (`get_weekday_occurence` / `TIME_REGEX` are unit calendar-mdl-calendar_event,
//! `interval_from_events` is unit calendar-mdl-calendar_event_type, `Intervals`
//! and `intervals_overlap` are `odoo/tools/intervals.py`, babel's `parse_time`
//! and werkzeug's url helpers have no ported counterpart yet).

use std::sync::LazyLock;

use chrono::{NaiveDateTime, NaiveTime};
use regex::Regex;

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::prelude::*;

// ---------------------------------------------------------------------------
// The Value-boundary conversions (the convention of the ported mail units:
// recordsets cross the dynamic calls as their ids)
// ---------------------------------------------------------------------------

/// The `DISCUSS_ROUTE` class attribute of `calendar.event`
/// (calendar_event.py:104, the class head — unit calendar-mdl-calendar_event);
/// this local copy goes away once the units merge.
pub(super) const DISCUSS_ROUTE: &str = "calendar/join_videocall";

/// `int(id)`: the database id of a saved record (an unsaved record is an
/// internal error, like passing a `NewId` through the SQL/RPC layer).
pub(super) fn db_id(id: &Id) -> OdooResult<i64> {
    id.as_i64()
        .ok_or_else(|| OdooError::internal(format!("cannot use the new id {id:?} as an int")))
}

/// The ids of a recordset as the `Value` a dynamic call carries (an empty
/// recordset gives `False`, like a falsy Python recordset).
pub(super) fn rec_ids_value(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        ids.push(Value::Int(db_id(id)?));
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

/// The ids a recordset-value stands for (an int, a list of ints or a falsy
/// value), as database ids.
pub(super) fn ids_of_value(value: &Value) -> Vec<i64> {
    let mut ids = Vec::new();
    match value {
        Value::Int(id) => ids.push(*id),
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            if let Some(items) = items.as_slice() {
                ids.extend(items.iter().filter_map(Value::as_i64));
            }
        }
        _ => {}
    }
    ids
}

/// A many2one-style `Value` as an optional database id (`False`/`None` => None).
pub(super) fn opt_id_of_value(value: &Value) -> Option<i64> {
    match value {
        Value::Int(id) => Some(*id),
        _ => None,
    }
}

/// The `Value` a dynamic call returned, when the caller needs one: `Ret::None`
/// reads as `False`, and a returned recordset crosses as its ids (contract
/// "recordsets travel as ids").
pub(super) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(recs) => rec_ids_value(&recs)
            .map_err(|_| OdooError::internal(format!("{what} returned unsaved records"))),
    }
}

/// The `Records` a dynamic call returned, browsed on ``carrier``'s
/// environment/model (a value crosses back as ids, like every recordset).
pub(super) fn ret_records(ret: Ret, carrier: &Records, _what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        Ret::None => Ok(carrier.browse(())),
        Ret::Value(value) => Ok(carrier.browse(ids_of_value(&value))),
    }
}

/// `event.update(values)`: write every value of the dict in the cache, like
/// the Python `Records.update` on a singleton.
pub(super) async fn update_values(recs: &Records, values: Object) -> OdooResult<()> {
    for (field, value) in &values {
        recs.set(field, value.clone()).await?;
    }
    Ok(())
}

/// The `Value` a `Domain` travels through a dynamic call as (its legacy
/// polish-notation list, contract "domains cross as values").
pub(super) fn domain_value(domain: &Domain) -> Value {
    Value::from_vec(domain.iter_legacy())
}

/// Python `round(x)` (half to even); Rust's `f64::round` is half away from
/// zero, which differs on exact halves (the minute rounding of
/// `_compute_stop`, the hour rounding of `_get_duration`).
pub(super) fn py_round(x: f64) -> f64 {
    let floor = x.floor();
    let diff = x - floor;
    if diff == 0.5 {
        // tie: round towards the even neighbour
        if floor % 2.0 == 0.0 {
            floor
        } else {
            floor + 1.0
        }
    } else {
        x.round()
    }
}

/// `partner._origin.id`: the database id behind the first record (a saved
/// record is its own origin; a new record uses the origin id of its `NewId`).
pub(super) fn origin_db_id(recs: &Records) -> Option<i64> {
    recs.ids().first().and_then(Id::origin).or_else(|| recs.ids().first().and_then(Id::as_i64))
}

// ---------------------------------------------------------------------------
// Timezones
// ---------------------------------------------------------------------------

/// The timezone *name* the title-time parsing works in: `self.env.context.get('tz')
/// or self.env.user.tz or 'UTC'` (calendar_event.py:791). The name is resolved
/// by the caller with `odoo_tools::_monkeypatches::zoneinfo::resolve_timezone`
/// (the `chrono_tz::Tz` type cannot be named here: the calendar crate carries
/// no chrono-tz dependency of its own).
pub(super) async fn context_or_user_tz_name(recs: &Records) -> String {
    if let Some(timezone) = recs.env().context().get("tz").and_then(Value::as_str) {
        return timezone.to_string();
    }
    if let Ok(user) = recs.env().user().get("tz").await {
        if let Some(timezone) = user.as_str() {
            return timezone.to_string();
        }
    }
    "UTC".to_string()
}

// ---------------------------------------------------------------------------
// The title-time regex (calendar_event.py:57-77) and babel's `parse_time`
// ---------------------------------------------------------------------------

const HOUR: &str = r"(?:[01]?\d|2[0-3])"; // 0-23
const MINUTES: &str = r"(?:[0-5]\d)"; // :00-:59
const SUFFIX: &str = r"(?:h|hr|am|pm|a\.m\.?|p\.m\.?)";
const RANGE_DELIM: &str = r"(?:-|–|to)";


/// The `TIME_REGEX` of calendar_event.py:69-77 (`re.IGNORECASE | re.VERBOSE`).
/// The Python pattern looks the end time up with a lookahead
/// (`HOUR(?=\s*{RANGE_DELIM}\s*{LOOSE_TIME})`); the `regex` crate has no
/// lookaround, so the range is matched here by an optional group and a
/// bare-hour match *without* an end group is discarded afterwards — the
/// lookahead is exactly "an end time follows", so this filter reproduces the
/// Python scanning order (see `search_time_in_title`). Local copy: the same
/// constant is declared by the `calendar_event.rs` unit (unit
/// calendar-mdl-calendar_event); this copy goes away once the units merge.
static TIME_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    // Python: `LOOSE_TIME = rf'(?:{HOUR_WITH_MINUTES}|{HOUR_WITH_SUFFIX}|{HOUR})'`
    let loose_time = format!(r"(?:{HOUR}:{MINUTES}\s*{SUFFIX}?|{HOUR}\s*{SUFFIX}|{HOUR})");
    Regex::new(&format!(
        r"(?i)(?:^|\s)({HOUR}:{MINUTES}\s*{SUFFIX}?|{HOUR}\s*{SUFFIX}|{HOUR})(?:\s*{RANGE_DELIM}\s*({loose_time}))?(?:$|\s)"
    ))
    .expect("TIME_REGEX is a valid regex")
});

/// A `TIME_REGEX` match: the raw start and end (when given) strings.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct TitleTimeMatch {
    pub start_raw: String,
    pub end_raw: Option<String>,
}

/// `TIME_REGEX.search(name)`: scan the string like Python's `re.search`,
/// rejecting the bare-hour matches that the Python lookahead excludes (a bare
/// hour only matches when an end time follows it).
pub(super) fn search_time_in_title(name: &str) -> Option<TitleTimeMatch> {
    // Python resumes scanning one character after a rejected position.
    let mut from = 0;
    while let Some(captures) = TIME_REGEX.captures_at(name, from) {
        let whole = captures.get(0)?;
        let start_raw = captures.get(1)?.as_str().to_string();
        let end_raw = captures.get(2).map(|m| m.as_str().to_string());
        let bare_start_without_end = end_raw.is_none() && is_bare_hour(&start_raw);
        if !bare_start_without_end {
            return Some(TitleTimeMatch { start_raw, end_raw });
        }
        from = whole.start() + 1;
    }
    None
}

/// `^\d{1,2}$`: whether a captured start is a bare hour (the shape the Python
/// lookahead guards).
fn is_bare_hour(raw: &str) -> bool {
    !raw.is_empty() && raw.chars().all(|c| c.is_ascii_digit())
}

/// The `LOOSE_TIME` / `HOUR_WITH_*` parse of babel (`parse_time(raw,
/// locale=locale)`): the regex only lets `H`, `H:MM` and `H:MM? am/pm`-shapes
/// through, so the parse reads the hour, the optional minutes and the
/// optional am/pm suffix. The babel locale patterns are not modelled: a bare
/// hour or an `h`/`hr` suffix reads as a 24h hour (what the `HH'h'mm` locales
/// make of it), `am`/`pm`/`a.m.`/`p.m.` switch to the 12h clock. A shape
/// babel would reject is an internal error (Python lets the `ValueError`
/// propagate).
pub(super) fn babel_parse_time(raw: &str) -> OdooResult<NaiveTime> {
    let raw = raw.trim();
    let bytes = raw.as_bytes();
    let mut index = 0;
    // the hour: one or two digits, 0-23 (the regex guarantees the shape)
    let mut hour_end = index;
    while hour_end < bytes.len() && bytes[hour_end].is_ascii_digit() && hour_end - index < 2 {
        hour_end += 1;
    }
    let hour: u32 = raw[index..hour_end]
        .parse()
        .map_err(|_| OdooError::internal(format!("invalid time {raw:?}")))?;
    index = hour_end;
    // the optional `:MM`
    let mut minute = 0;
    if bytes.get(index) == Some(&b':') {
        let minutes_start = index + 1;
        let minutes_end = minutes_start + 2;
        if minutes_end > bytes.len() || !bytes[minutes_start..minutes_end].iter().all(u8::is_ascii_digit) {
            return Err(OdooError::internal(format!("invalid time {raw:?}")));
        }
        minute = raw[minutes_start..minutes_end]
            .parse()
            .map_err(|_| OdooError::internal(format!("invalid time {raw:?}")))?;
        index = minutes_end;
    }
    // the optional suffix
    let rest = raw[index..].trim();
    let lowered = rest.to_lowercase();
    let hour = if lowered == "am" || lowered == "a.m" || lowered == "a.m." {
        if hour == 12 {
            0
        } else {
            hour
        }
    } else if lowered == "pm" || lowered == "p.m" || lowered == "p.m." {
        if hour == 12 {
            12
        } else {
            hour + 12
        }
    } else if lowered.is_empty() || lowered == "h" || lowered == "hr" {
        hour
    } else {
        return Err(OdooError::internal(format!("invalid time {raw:?}")));
    };
    NaiveTime::from_hms_opt(hour, minute, 0)
        .ok_or_else(|| OdooError::internal(format!("invalid time {raw:?}")))
}

// ---------------------------------------------------------------------------
// The tiny URL layer of the videocall methods (werkzeug.urls)
// ---------------------------------------------------------------------------

/// The `url_parse` result the videocall methods need: scheme, netloc, path,
/// query and fragment. A local stand-in for `werkzeug.urls.url_parse` (the
/// `urls.rs` port of `odoo/tools` keeps its splitter private).
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct ParsedUrl {
    pub scheme: String,
    pub netloc: String,
    pub path: String,
    pub query: String,
    pub fragment: String,
}

impl ParsedUrl {
    /// `url_parse(url)`: split off the `scheme://netloc` prefix, then the
    /// fragment and the query.
    pub(super) fn parse(url: &str) -> ParsedUrl {
        let mut scheme = String::new();
        let mut netloc = String::new();
        let mut rest = url;
        if let Some((before, after)) = url.split_once("://") {
            // a scheme has no '/' inside
            if !before.contains('/') {
                scheme = before.to_string();
                rest = after;
                let end = rest.find(|c| c == '/' || c == '?' || c == '#').unwrap_or(rest.len());
                netloc = rest[..end].to_string();
                rest = &rest[end..];
            }
        }
        let (rest, fragment) = match rest.split_once('#') {
            Some((before, after)) => (before, after.to_string()),
            None => (rest, String::new()),
        };
        let (path, query) = match rest.split_once('?') {
            Some((before, after)) => (before.to_string(), after.to_string()),
            None => (rest.to_string(), String::new()),
        };
        ParsedUrl { scheme, netloc, path, query, fragment }
    }

    /// `url.to_url()`: rebuild the URL string.
    pub(super) fn to_url(&self) -> String {
        let mut url = self.path.clone();
        if !self.netloc.is_empty() || self.path.starts_with("//") {
            if !self.path.is_empty() && !self.path.starts_with('/') {
                url = format!("/{url}");
            }
            url = format!("//{}{}", self.netloc, url);
        }
        if !self.scheme.is_empty() {
            url = format!("{}:{}", self.scheme, url);
        }
        if !self.query.is_empty() {
            url.push('?');
            url.push_str(&self.query);
        }
        if !self.fragment.is_empty() {
            url.push('#');
            url.push_str(&self.fragment);
        }
        url
    }

    /// `url.replace(scheme=..., netloc=...)`.
    pub(super) fn with_scheme_and_netloc(&self, scheme: &str, netloc: &str) -> ParsedUrl {
        ParsedUrl {
            scheme: scheme.to_string(),
            netloc: netloc.to_string(),
            path: self.path.clone(),
            query: self.query.clone(),
            fragment: self.fragment.clone(),
        }
    }
}

/// `werkzeug.urls.url_encode(params)` (the `_compute_google_calendar_url`
/// use): percent-encoded `key=value` pairs joined with `&`, sorted by key
/// like werkzeug's default, spaces as `+` (`quote_plus`).
pub(super) fn url_encode(params: &Object) -> String {
    let mut pairs: Vec<(&String, &Value)> = params.iter().collect();
    pairs.sort_by(|(a, _), (b, _)| a.cmp(b));
    let encoded = pairs
        .into_iter()
        .map(|(key, value)| format!("{}={}", quote_plus(&key.to_string()), quote_plus(&value.to_string())))
        .collect::<Vec<_>>()
        .join("&");
    encoded
}

/// `urllib.parse.quote_plus`: unreserved characters stay, the space becomes
/// `+`, everything else is `%XX`-escaped byte by byte.
fn quote_plus(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' => {
                out.push(byte as char)
            }
            b' ' => out.push('+'),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

// ---------------------------------------------------------------------------
// The time-interval helpers (odoo/tools/intervals.py and
// calendar/models/utils.py — other units own the ports; these local copies
// implement exactly what `_compute_unavailable_partner_ids` needs)
// ---------------------------------------------------------------------------

/// `intervals_overlap(interval_a, interval_b)` (tools/intervals.py:163): two
/// non-zero intervals overlap, touching ones do not.
pub(super) fn intervals_overlap(
    (start_a, stop_a): (NaiveDateTime, NaiveDateTime),
    (start_b, stop_b): (NaiveDateTime, NaiveDateTime),
) -> bool {
    start_a < stop_b && stop_a > start_b
}

/// `interval_from_events(events)` (calendar/models/utils.py): group events
/// with contiguous and/or overlapping time slots — the normalized `Intervals`
/// items `(start, stop, events)`. Local port of the `Intervals.__init__`
/// normalization (empty intervals discarded, overlapping/adjacent ones merged
/// with their records united).
pub(super) async fn intervals_from_events(
    events: &Records,
) -> OdooResult<Vec<(NaiveDateTime, NaiveDateTime, Records)>> {
    enum Bound {
        Start(NaiveDateTime, Records),
        Stop(NaiveDateTime),
    }
    let mut boundaries: Vec<Bound> = Vec::new();
    for event in events.iter() {
        let start = event.get("start").await?;
        let stop = event.get("stop").await?;
        // Python: `for event in event_ids if event.start and event.stop`
        if !(start.is_truthy() && stop.is_truthy()) {
            continue;
        }
        let (start, stop) = (start.as_datetime(), stop.as_datetime());
        let (Some(start), Some(stop)) = (start, stop) else {
            return Err(OdooError::internal("event start/stop is not a datetime"));
        };
        if start < stop {
            boundaries.push(Bound::Start(start, event.clone()));
            boundaries.push(Bound::Stop(stop));
        }
    }
    // sorted by (value, flag) — 'start' < 'stop', so adjacent intervals merge
    boundaries.sort_by(|a, b| match (a, b) {
        (Bound::Start(value_a, _), Bound::Start(value_b, _))
        | (Bound::Stop(value_a), Bound::Stop(value_b)) => value_a.cmp(value_b),
        (Bound::Start(value_a, _), Bound::Stop(value_b)) => {
            value_a.cmp(value_b).then(std::cmp::Ordering::Less)
        }
        (Bound::Stop(value_a), Bound::Start(value_b, _)) => {
            value_a.cmp(value_b).then(std::cmp::Ordering::Greater)
        }
    });
    // the sweep of `Intervals.__init__`: the union of the records of every
    // interval covering the stretch
    let mut starts: Vec<NaiveDateTime> = Vec::new();
    let mut items: Option<Records> = None;
    let mut result = Vec::new();
    for bound in boundaries {
        match bound {
            Bound::Start(value, records) => {
                starts.push(value);
                items = Some(match items {
                    None => records,
                    Some(existing) => existing.union_one(&records)?,
                });
            }
            Bound::Stop(value) => {
                let start = starts.pop().expect("a stop boundary closes a started interval");
                if starts.is_empty() {
                    result.push((start, value, items.expect("an open interval has records")));
                    items = None;
                }
            }
        }
    }
    Ok(result)
}

// ---------------------------------------------------------------------------
// Tests of the pure helpers
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn dt(y: i32, m: u32, d: u32, h: u32, mi: u32) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(&format!("{y:04}-{m:02}-{d:02} {h:02}:{mi:02}:00"), "%Y-%m-%d %H:%M:%S").unwrap()
    }

    #[test]
    fn test_py_round_is_half_to_even() {
        assert_eq!(py_round(0.5), 0.0);
        assert_eq!(py_round(1.5), 2.0);
        assert_eq!(py_round(2.5), 2.0);
        assert_eq!(py_round(-0.5), 0.0);
        assert_eq!(py_round(-1.5), -2.0);
        assert_eq!(py_round(1.4), 1.0);
        assert_eq!(py_round(1.6), 2.0);
    }

    #[test]
    fn test_search_time_in_title_matches_the_python_regex() {
        // bare hour alone: the Python lookahead excludes it
        assert_eq!(search_time_in_title("meeting 5"), None);
        // bare hour with an end time: matched (HOUR_RANGE)
        assert_eq!(
            search_time_in_title("meeting 5-7pm"),
            Some(TitleTimeMatch { start_raw: "5".into(), end_raw: Some("7pm".into()) })
        );
        assert_eq!(
            search_time_in_title("daily 9h"),
            Some(TitleTimeMatch { start_raw: "9h".into(), end_raw: None })
        );
        assert_eq!(
            search_time_in_title("sync 9:30-10:00"),
            Some(TitleTimeMatch { start_raw: "9:30".into(), end_raw: Some("10:00".into()) })
        );
        // 'to' is a range delimiter; '9 to 5' assumes 9am-5pm later on
        assert_eq!(
            search_time_in_title("shift 9 to 5"),
            Some(TitleTimeMatch { start_raw: "9".into(), end_raw: Some("5".into()) })
        );
        // no time at all
        assert_eq!(search_time_in_title("weekly sync"), None);
        // a range must follow a bare hour: the first candidate is skipped,
        // the scan continues like Python's re.search
        assert_eq!(
            search_time_in_title("5 9-10"),
            Some(TitleTimeMatch { start_raw: "9".into(), end_raw: Some("10".into()) })
        );
    }

    #[test]
    fn test_babel_parse_time_shapes() {
        assert_eq!(babel_parse_time("9").unwrap(), NaiveTime::from_hms_opt(9, 0, 0).unwrap());
        assert_eq!(babel_parse_time("09:30").unwrap(), NaiveTime::from_hms_opt(9, 30, 0).unwrap());
        assert_eq!(babel_parse_time("9h").unwrap(), NaiveTime::from_hms_opt(9, 0, 0).unwrap());
        assert_eq!(babel_parse_time("9 am").unwrap(), NaiveTime::from_hms_opt(9, 0, 0).unwrap());
        assert_eq!(babel_parse_time("9 pm").unwrap(), NaiveTime::from_hms_opt(21, 0, 0).unwrap());
        assert_eq!(babel_parse_time("12 am").unwrap(), NaiveTime::from_hms_opt(0, 0, 0).unwrap());
        assert_eq!(babel_parse_time("12 pm").unwrap(), NaiveTime::from_hms_opt(12, 0, 0).unwrap());
        assert_eq!(babel_parse_time("9:30 pm").unwrap(), NaiveTime::from_hms_opt(21, 30, 0).unwrap());
        assert_eq!(babel_parse_time("9 a.m.").unwrap(), NaiveTime::from_hms_opt(9, 0, 0).unwrap());
        assert!(babel_parse_time("nope").is_err());
    }

    #[test]
    fn test_url_encode_sorts_and_quotes_like_werkzeug() {
        let params = vals! {"text": "Daily standup", "dates": "20130904T150000Z/20130904T170000Z", "action": "TEMPLATE"};
        let encoded = url_encode(&params);
        let items: Vec<&str> = encoded.split('&').collect();
        // sorted by key
        assert_eq!(items, vec!["action=TEMPLATE", "dates=20130904T150000Z%2F20130904T170000Z", "text=Daily+standup"]);
    }

    #[test]
    fn test_parsed_url_roundtrip() {
        let url = ParsedUrl::parse("/calendar/join_videocall/abc123");
        assert_eq!(url.scheme, "");
        assert_eq!(url.netloc, "");
        assert_eq!(url.path, "/calendar/join_videocall/abc123");
        let base = ParsedUrl::parse("http://localhost:8069/web");
        let absolute = url.with_scheme_and_netloc(&base.scheme, &base.netloc);
        assert_eq!(absolute.to_url(), "http://localhost:8069/calendar/join_videocall/abc123");
        // a query and a fragment survive
        let rich = ParsedUrl::parse("https://meet.example.com/r/abc?q=1#top");
        assert_eq!(rich.query, "q=1");
        assert_eq!(rich.fragment, "top");
    }

    #[test]
    fn test_intervals_overlap_touching_do_not() {
        assert!(intervals_overlap((dt(2023, 1, 1, 8, 0), dt(2023, 1, 1, 9, 0)), (dt(2023, 1, 1, 8, 30), dt(2023, 1, 1, 10, 0))));
        assert!(!intervals_overlap((dt(2023, 1, 1, 8, 0), dt(2023, 1, 1, 9, 0)), (dt(2023, 1, 1, 9, 0), dt(2023, 1, 1, 10, 0))));
        assert!(!intervals_overlap((dt(2023, 1, 1, 8, 0), dt(2023, 1, 1, 9, 0)), (dt(2023, 1, 1, 10, 0), dt(2023, 1, 1, 11, 0))));
    }

    #[tokio::test]
    async fn test_intervals_from_events_merges_overlapping() {
        use odoo_orm::environments::Environment;
        use odoo_orm::model_class::{ModelClass, ModelMeta};
        use odoo_orm::registry::Registry;

        let mut class = ModelClass::new("calendar.event", ModelMeta::new("calendar.event"));
        class.fields.insert("id".into(), odoo_orm::fields::FieldDef::id());
        class.fields.insert("start".into(), odoo_orm::fields::FieldDef::datetime("start").string("Start"));
        class.fields.insert("stop".into(), odoo_orm::fields::FieldDef::datetime("stop").string("Stop"));
        for field in [
            odoo_orm::fields::FieldDef::many2one("create_uid", "res.users"),
            odoo_orm::fields::FieldDef::datetime("create_date"),
            odoo_orm::fields::FieldDef::many2one("write_uid", "res.users"),
            odoo_orm::fields::FieldDef::datetime("write_date"),
        ] {
            class.fields.insert(field.name.clone(), field);
        }
        let mut registry = Registry::init("calendar_event_2_shared_intervals", Vec::new());
        // `set` runs the access and field-access checks through the chain:
        // install the base implementations so the fixture behaves like a
        // composed registry
        class.methods.insert(
            "check_access".into(),
            std::sync::Arc::new(odoo_orm::model_class::MethodChain::from_methods(vec![odoo_orm::method::Method::new(
                "check_access",
                odoo_orm::models_access::check_access,
            )])),
        );
        class.methods.insert(
            "check_field_access".into(),
            std::sync::Arc::new(odoo_orm::model_class::MethodChain::from_methods(vec![odoo_orm::method::Method::new(
                "check_field_access",
                odoo_orm::models_fields_access::check_field_access,
            )])),
        );
        registry.set_model("calendar.event", std::sync::Arc::new(class));
        // the log-access columns are many2ones of res.users: the write
        // machinery resolves their comodel
        let users = ModelClass::new("res.users", ModelMeta::new("res.users"));
        registry.set_model("res.users", std::sync::Arc::new(users));
        let env = Environment::null_cursor(std::sync::Arc::new(registry));
        let recs = env.model("calendar.event");

        // two overlapping events (9-10, 9:30-11) merge into one interval
        // 9-11; an event without stop is dropped; a 12-13 event stands alone.
        // The events live in the cache only (browse + set): no database.
        let with_times = |rec: Records, start: NaiveDateTime, stop: Option<NaiveDateTime>| {
            async move {
                rec.set("start", Value::Datetime(start)).await?;
                match stop {
                    Some(stop) => rec.set("stop", Value::Datetime(stop)).await?,
                    None => rec.set("stop", Value::Bool(false)).await?,
                }
                Ok::<Records, OdooError>(rec)
            }
        };
        let e1 = with_times(recs.browse(1i64), dt(2023, 1, 1, 9, 0), Some(dt(2023, 1, 1, 10, 0))).await.unwrap();
        let e2 = with_times(recs.browse(2i64), dt(2023, 1, 1, 9, 30), Some(dt(2023, 1, 1, 11, 0))).await.unwrap();
        let e3 = with_times(recs.browse(3i64), dt(2023, 1, 1, 12, 0), Some(dt(2023, 1, 1, 13, 0))).await.unwrap();
        let e4 = with_times(recs.browse(4i64), dt(2023, 1, 1, 14, 0), None).await.unwrap();
        let all = e1.union_one(&e2).unwrap().union_one(&e3).unwrap().union_one(&e4).unwrap();
        let intervals = intervals_from_events(&all).await.unwrap();
        assert_eq!(intervals.len(), 2);
        assert_eq!(intervals[0].0, dt(2023, 1, 1, 9, 0));
        assert_eq!(intervals[0].1, dt(2023, 1, 1, 11, 0));
        assert_eq!(intervals[0].2.ids().len(), 2);
        assert_eq!(intervals[1].0, dt(2023, 1, 1, 12, 0));
        assert_eq!(intervals[1].1, dt(2023, 1, 1, 13, 0));
        assert_eq!(intervals[1].2.ids().len(), 1);
    }
}
