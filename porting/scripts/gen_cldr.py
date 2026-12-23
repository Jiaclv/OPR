"""Generate the CLDR tables odoo-tools embeds (crates/core/odoo-tools/src/i18n/cldr.rs)
from the locale data Babel ships.

    <venv python> -I gen_cldr.py <odoo addons root> <output .rs>

The venv needs babel (`pip install babel`): this script only *reads* its locale
data — the list patterns (UTS #35 `listPatterns`), the language / script /
territory display names, the month and day names and the day periods — for
every language code the addons ship (the `i18n/*.po` file names and the
`res.lang` codes), resolved the way Babel resolves a locale (fr_BE inherits fr
inherits root). Identical data sets are emitted once.

The data is the Unicode Consortium's CLDR (Unicode License v3) as packaged by
Babel (BSD); the output says so in its header.
"""
import csv
import os
import re
import sys

from babel import Locale
from babel.core import UnknownLocaleError

addons_root, out_path = sys.argv[1:3]

# ---- the language codes of the addons --------------------------------------
codes = set()
for addon in sorted(os.listdir(addons_root)):
    i18n = os.path.join(addons_root, addon, "i18n")
    if os.path.isdir(i18n):
        for fn in os.listdir(i18n):
            if fn.endswith(".po"):
                codes.add(fn[:-3])
base_data = os.path.join(addons_root, "base", "data")
lang_csv = os.path.join(base_data, "res.lang.csv")
if os.path.isfile(lang_csv):
    with open(lang_csv, encoding="utf-8") as f:
        for row in csv.DictReader(f):
            if row.get("code"):
                codes.add(row["code"])
lang_xml = os.path.join(base_data, "res_lang_data.xml")
if os.path.isfile(lang_xml):
    with open(lang_xml, encoding="utf-8") as f:
        codes.update(re.findall(r'<field name="code">([A-Za-z0-9_@.-]+)</field>', f.read()))

locales = {}
for code in sorted(codes):
    try:
        locales[code] = Locale.parse(code)
    except (UnknownLocaleError, ValueError, TypeError):
        try:
            locales[code] = Locale.parse(re.split(r"[_@]", code)[0])
        except (UnknownLocaleError, ValueError, TypeError):
            print("skip", repr(code), file=sys.stderr)
# the bare languages too: an unknown territory variant of a language (`fr_CH`)
# resolves to the language's own data in Babel, not to the data of `fr_FR`
for language in sorted({loc.language for loc in list(locales.values())}):
    try:
        locales.setdefault(language, Locale.parse(language))
    except (UnknownLocaleError, ValueError, TypeError):
        pass

import babel  # noqa: E402

languages = sorted({loc.language for loc in locales.values()})
scripts = sorted({loc.script for loc in locales.values() if loc.script})
territories = sorted({loc.territory for loc in locales.values() if loc.territory})

LIST_STYLES = ("standard", "standard-short", "standard-narrow", "or", "or-short", "or-narrow",
               "unit", "unit-short", "unit-narrow")


def raw(pattern):
    """The CLDR pattern of a Babel Pattern (the placeholders come back as written)."""
    return pattern.format("{0}", "{1}") if hasattr(pattern, "format") else pattern


def rs_str(text):
    return '"' + text.replace("\\", "\\\\").replace('"', '\\"') + '"'


def rs_part(text):
    """A `Option<&'static str>` list pattern part."""
    return "None" if text is None else "Some(" + rs_str(text) + ")"


lines = []
consts = {}  # value -> const name


def const(kind, key, render):
    """The name of the const holding `key` (emitted once per distinct value)."""
    if key not in consts:
        name = "%s_%d" % (kind, sum(1 for k in consts if consts[k].startswith(kind + "_")))
        consts[key] = name
        lines.append("static %s: %s = %s;" % (name, render[0], render[1]))
    return consts[key]


# ---- list patterns -----------------------------------------------------------
import babel.lists  # noqa: E402,F401

list_rows = []
for code, loc in locales.items():
    styles = loc.list_patterns
    items = []
    for style in LIST_STYLES:
        parts = styles.get(style)
        if not parts:
            continue
        items.append((style, (raw(parts.get("start")), raw(parts.get("middle")), raw(parts.get("end")),
                              raw(parts.get("2")) if parts.get("2") is not None else None)))
    key = tuple(items)
    body = ",\n    ".join(
        '("%s", ListPattern { start: %s, middle: %s, end: %s, two: %s })' % (
            style, rs_part(s), rs_part(m), rs_part(e), rs_part(t))
        for style, (s, m, e, t) in items)
    name = const("LP", key, ("ListStyles", "&[\n    " + body + ",\n]"))
    list_rows.append('("%s", %s)' % (code, name))

# ---- display names -----------------------------------------------------------
def name_table(kind, codes_, getter):
    rows = []
    for code, loc in locales.items():
        data = getter(loc)
        items = tuple((c, data.get(c)) for c in codes_ if data.get(c))
        key = (kind, items)
        body = "&[]" if not items else "&[\n    " + ",\n    ".join("(%s, %s)" % (rs_str(c), rs_str(n)) for c, n in items) + ",\n]"
        name = const(kind, key, ("NameTable", body))
        rows.append('("%s", %s)' % (code, name))
    return rows


language_rows = name_table("LANG", languages, lambda loc: loc.languages)
script_rows = name_table("SCRIPT", scripts, lambda loc: loc.scripts)
territory_rows = name_table("TERR", territories, lambda loc: loc.territories)

# ---- calendar names ----------------------------------------------------------
cal_rows = []
for code, loc in locales.items():
    wide = loc.months["format"]["wide"]
    abbr = loc.months["format"]["abbreviated"]
    d_wide = loc.days["format"]["wide"]
    d_abbr = loc.days["format"]["abbreviated"]
    # Babel 2.19: the day periods are keyed 'am' / 'pm' (the flexible ones are
    # not used here), and a locale may only define them in one width
    periods = [loc.day_periods["format"][width] for width in ("wide", "abbreviated")]
    am = next((table[key] for table in periods for key in ("AM", "am") if table.get(key)), None)
    pm = next((table[key] for table in periods for key in ("PM", "pm") if table.get(key)), None)
    # months 1..12, days 0..6 (Monday..Sunday)
    key = (tuple(wide.get(i) for i in range(1, 13)), tuple(abbr.get(i) for i in range(1, 13)),
           tuple(d_wide.get(i) for i in range(0, 7)), tuple(d_abbr.get(i) for i in range(0, 7)), am, pm)
    body = "CalendarNames { months_wide: [%s], months_abbreviated: [%s], days_wide: [%s], days_abbreviated: [%s], am: %s, pm: %s }" % (
        ", ".join(rs_str(m or "") for m in key[0]), ", ".join(rs_str(m or "") for m in key[1]),
        ", ".join(rs_str(d or "") for d in key[2]), ", ".join(rs_str(d or "") for d in key[3]),
        rs_str(am or ""), rs_str(pm or ""))
    name = const("CAL", key, ("CalendarNames", body))
    cal_rows.append('("%s", %s)' % (code, name))

header = """//! GENERATED by porting/scripts/gen_cldr.py from the locale data of Babel %s — do not edit.
//!
//! The Unicode Consortium's Common Locale Data Repository (CLDR,
//! https://cldr.unicode.org, Unicode License v3) as packaged by Babel (BSD
//! licence): the list patterns (UTS #35 `listPatterns`), the language / script
//! / territory display names, the month / day names and the day periods of
//! every language code the addons ship (`i18n/*.po`, `res.lang`), resolved the
//! way Babel resolves a locale (`fr_BE` inherits `fr` inherits `root`).
//! Identical data sets are emitted once.

/// One CLDR list pattern (UTS #35 `listPatterns`): the `{0}` / `{1}` templates
/// of a style (`None` where the locale defines no such part).
#[derive(Clone, Copy)]
pub struct ListPattern {
    pub start: Option<&'static str>,
    pub middle: Option<&'static str>,
    pub end: Option<&'static str>,
    pub two: Option<&'static str>,
}

/// The list patterns of a locale: `(style, pattern)` pairs.
pub type ListStyles = &'static [(&'static str, ListPattern)];

/// A `(code, display name)` table.
pub type NameTable = &'static [(&'static str, &'static str)];

/// The calendar names of a locale (`months` 1..12, `days` Monday..Sunday,
/// the `AM` / `PM` day periods, all in the "format" context).
#[derive(Clone, Copy)]
pub struct CalendarNames {
    pub months_wide: [&'static str; 12],
    pub months_abbreviated: [&'static str; 12],
    pub days_wide: [&'static str; 7],
    pub days_abbreviated: [&'static str; 7],
    pub am: &'static str,
    pub pm: &'static str,
}
""" % babel.__version__

out = [header, ""]
# the consts first, then the tables
tables = """

/// The list patterns by language code.
pub static LIST_PATTERNS: &[(&'static str, ListStyles)] = &[
    %s
];

/// The display names of the languages (`Locale.languages`) by display language code.
pub static LANGUAGE_NAMES: &[(&'static str, NameTable)] = &[
    %s
];

/// The display names of the scripts (`Locale.scripts`) by display language code.
pub static SCRIPT_NAMES: &[(&'static str, NameTable)] = &[
    %s
];

/// The display names of the territories (`Locale.territories`) by display language code.
pub static TERRITORY_NAMES: &[(&'static str, NameTable)] = &[
    %s
];

/// The calendar names by language code.
pub static CALENDAR_NAMES: &[(&'static str, CalendarNames)] = &[
    %s
];
""" % (",\n    ".join(list_rows), ",\n    ".join(language_rows), ",\n    ".join(script_rows),
       ",\n    ".join(territory_rows), ",\n    ".join(cal_rows))
with open(out_path, "w", encoding="utf-8", newline="\n") as f:
    f.write("\n".join(out))
    f.write("\n".join(lines))
    f.write(tables)
print("%s: %d codes, %d consts" % (os.path.basename(out_path), len(locales), len(consts)))
