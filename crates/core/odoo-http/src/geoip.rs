//! Port of `odoo/http/geoip.py` (unit: http-session).
//!
//! The Python module reads MaxMind GeoLite2 databases through
//! `geoip2`; the port has no MaxMind reader crate in its dependencies, so
//! the branch that opens and reads a database file is a `todo!()`
//! boundary ([`open_geoip_db`]): without the configured files present the
//! module behaves exactly like the Python one without databases (the
//! `EmptyGeoDB` path) and every lookup resolves to the empty record.

use std::sync::OnceLock;

use odoo::prelude::*;

/// The geoip2 record the [`GeoIP`] exposes: the fields of
/// `geoip2.models.City` / `Country` the Odoo code reads, all `None` on the
/// empty records (`GEOIP_EMPTY_COUNTRY` / `GEOIP_EMPTY_CITY`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GeoIpRecord {
    /// `country.name`.
    pub country_name: Option<String>,
    /// `country.iso_code`.
    pub country_iso_code: Option<String>,
    /// `continent.name`.
    pub continent_name: Option<String>,
    /// `continent.code`.
    pub continent_code: Option<String>,
    /// `city.name`.
    pub city_name: Option<String>,
    /// `location.latitude`.
    pub latitude: Option<f64>,
    /// `location.longitude`.
    pub longitude: Option<f64>,
    /// `location.time_zone`.
    pub time_zone: Option<String>,
    /// `subdivisions[0].iso_code` (the `region` of the deprecated dict API).
    pub region_iso_code: Option<String>,
}

/// The two empty objects used when the geolocalization failed. They have
/// the same attributes as real countries/cities except that accessing them
/// evaluates to None (`GEOIP_EMPTY_COUNTRY` / `GEOIP_EMPTY_CITY`).
pub fn geoip_empty_record() -> GeoIpRecord {
    GeoIpRecord::default()
}

/// `geoip2.errors.AddressNotFoundError`: no data for the address (also what
/// `EmptyGeoDB` raises for every lookup).
#[derive(Clone, Debug)]
pub struct AddressNotFoundError(pub String);

/// The reader of one MaxMind database (`geoip2.database.Reader`), or
/// `EmptyGeoDB` when the file could not be loaded.
#[derive(Clone, Debug)]
pub enum GeoIpDb {
    /// A reader over the configured file. Reading it needs a MaxMind
    /// library (`maxminddb` crate is not in the dependencies) — the
    /// construction from an existing file is the `todo!()` boundary of
    /// [`open_geoip_db`].
    Reader { path: String, city: bool },
    /// `EmptyGeoDB`: every lookup raises `AddressNotFoundError`.
    Empty,
}

impl GeoIpDb {
    /// `db.country(ip)`.
    pub fn country(&self, ip: &str) -> Result<GeoIpRecord, AddressNotFoundError> {
        match self {
            GeoIpDb::Reader { .. } => {
                // TODO(port): geoip.py:99 needs a MaxMind reader (maxminddb crate)
                todo!("TODO(port): http/geoip.py:99 needs a MaxMind reader (maxminddb crate)")
            }
            GeoIpDb::Empty => Err(AddressNotFoundError(ip.to_string())),
        }
    }

    /// `db.city(ip)`.
    pub fn city(&self, ip: &str) -> Result<GeoIpRecord, AddressNotFoundError> {
        match self {
            GeoIpDb::Reader { .. } => {
                // TODO(port): geoip.py:88 needs a MaxMind reader (maxminddb crate)
                todo!("TODO(port): http/geoip.py:88 needs a MaxMind reader (maxminddb crate)")
            }
            GeoIpDb::Empty => Err(AddressNotFoundError(ip.to_string())),
        }
    }
}

/// `geoip2.database.Reader(config['geoip_city_db'])` guarded by the
/// `except (OSError, InvalidGeoipDatabase)` of the Python file: a file that
/// cannot be opened gives `Err(())` (the caller falls back on the empty
/// database). Opening a *readable* file needs the MaxMind reader.
fn open_geoip_db(path: &str, city: bool) -> Result<GeoIpDb, ()> {
    match std::fs::metadata(path) {
        Err(_) => Err(()),
        Ok(_) => {
            let _ = city;
            // TODO(port): geoip.py:37/48 needs a MaxMind reader (maxminddb crate)
            todo!("TODO(port): http/geoip.py:37 needs a MaxMind reader (maxminddb crate)")
        }
    }
}

/// `_geoip_city_db()`: the city database reader, loaded once
/// (`@functools.cache`).
pub fn _geoip_city_db() -> &'static GeoIpDb {
    static CITY_DB: OnceLock<GeoIpDb> = OnceLock::new();
    CITY_DB.get_or_init(|| {
        let path = odoo::config::config().geoip_database.clone();
        match open_geoip_db(&path, true) {
            Ok(db) => db,
            Err(()) => {
                log::debug!(target: "odoo.http", "Couldn't load Geoip City file at {path}. IP Resolver disabled.");
                GeoIpDb::Empty
            }
        }
    })
}

/// `_geoip_country_db()`: the country database reader, loaded once,
/// falling back on the empty database (the city file is not consulted
/// here, the fallback happens per lookup in [`GeoIP::country_record`]).
pub fn _geoip_country_db() -> &'static GeoIpDb {
    static COUNTRY_DB: OnceLock<GeoIpDb> = OnceLock::new();
    COUNTRY_DB.get_or_init(|| {
        let path = odoo::config::config().geoip_country_db.clone();
        match open_geoip_db(&path, false) {
            Ok(db) => db,
            Err(()) => {
                log::debug!(target: "odoo.http", "Couldn't load Geoip Country file ({path}). Fallbacks on Geoip City.");
                GeoIpDb::Empty
            }
        }
    })
}

/// Ip Geolocalization utility, determine information such as the
/// country or the timezone of the user based on their IP Address
/// (`GeoIP`).
///
/// When the IP couldn't be geolocalized (missing database, bad address)
/// then an empty object is returned. This empty object can be used like
/// a regular one with the exception that all info are set None.
///
/// :param ip: The IP Address to geo-localize
///
/// .. note::
///     The geoip info of the current request are available at
///     `request.geoip`.
#[derive(Debug)]
pub struct GeoIP {
    /// The IP address to geo-localize (`self.ip`).
    pub ip: String,
    /// `_city_record` (`functools.cached_property`).
    city_record: OnceLock<GeoIpRecord>,
    /// `_country_record` (`functools.cached_property`).
    country_record: OnceLock<GeoIpRecord>,
}

impl GeoIP {
    /// `GeoIP(ip)`.
    pub fn new(ip: impl Into<String>) -> GeoIP {
        GeoIP { ip: ip.into(), city_record: OnceLock::new(), country_record: OnceLock::new() }
    }

    /// `_city_record`: the record of the city database, or the empty
    /// record on `AddressNotFoundError`.
    pub fn city_record(&self) -> &GeoIpRecord {
        self.city_record.get_or_init(|| match _geoip_city_db().city(&self.ip) {
            Ok(record) => record,
            Err(_) => geoip_empty_record(),
        })
    }

    /// `_country_record`: the record of the country database, or the city
    /// record when the country lookup found nothing.
    pub fn country_record(&self) -> &GeoIpRecord {
        self.country_record.get_or_init(|| {
            if self.city_record.get().is_some() {
                // the City class inherits from the Country class and the
                // city record is in cache already, save a geolocalization
                return self.city_record().clone();
            }
            match _geoip_country_db().country(&self.ip) {
                Ok(record) => record,
                Err(_) => {
                    // just try the city record
                    self.city_record().clone()
                }
            }
        })
    }

    /// `country_name`: `country.name or continent.name`.
    pub fn country_name(&self) -> Option<String> {
        let record = self.country_record();
        record.country_name.clone().or_else(|| record.continent_name.clone())
    }

    /// `country_code`: `country.iso_code or continent.code`.
    pub fn country_code(&self) -> Option<String> {
        let record = self.country_record();
        record.country_iso_code.clone().or_else(|| record.continent_code.clone())
    }

    /// Whether the address was geolocalized (`__bool__`:
    /// `country_name is not None`).
    pub fn is_found(&self) -> bool {
        self.country_name().is_some()
    }

    /// The deprecated dictionary API (`__getitem__`): `country_name`,
    /// `country_code`, `city`, `latitude`, `longitude`, `region`,
    /// `time_zone`; `Err` where the Python raises `KeyError`.
    pub fn get(&self, item: &str) -> OdooResult<Option<Value>> {
        log::warn!(target: "odoo.http", "Since 20.0, dictionnary GeoIP API is deprecated.");
        let record = self.country_record();
        let city_record = self.city_record();
        let value = match item {
            "country_name" => self.country_name().map(Value::from),
            "country_code" => self.country_code().map(Value::from),
            "city" => city_record.city_name.clone().map(Value::from),
            "latitude" => city_record.latitude.map(Value::from),
            "longitude" => city_record.longitude.map(Value::from),
            "region" => record.region_iso_code.clone().map(Value::from),
            "time_zone" => city_record.time_zone.clone().map(Value::from),
            _ => return Err(OdooError::internal(format!("{self:?} has no attribute {item:?}"))),
        };
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Without a database configured, every lookup resolves to the empty
    /// record (`GEOIP_EMPTY_*`): all the attributes are None.
    #[test]
    fn test_empty_lookups() {
        let geoip = GeoIP::new("127.0.0.1");
        assert_eq!(geoip.ip, "127.0.0.1");
        assert_eq!(geoip.country_name(), None);
        assert_eq!(geoip.country_code(), None);
        assert!(!geoip.is_found());
        assert_eq!(geoip.city_record(), &geoip_empty_record());
        assert_eq!(geoip.country_record(), &geoip_empty_record());
    }

    /// The deprecated dict API: the known keys give None values, unknown
    /// keys raise (`KeyError`).
    #[test]
    fn test_deprecated_get() {
        let geoip = GeoIP::new("8.8.8.8");
        for key in ["country_name", "country_code", "city", "latitude", "longitude", "region", "time_zone"] {
            assert_eq!(geoip.get(key).unwrap(), None, "{key}");
        }
        assert!(geoip.get("nope").is_err());
    }

    /// The records are cached per instance (`functools.cached_property`):
    /// the same record is handed back, and instances do not share their
    /// cache.
    #[test]
    fn test_record_caching() {
        let geoip = GeoIP::new("1.2.3.4");
        let first = geoip.city_record();
        assert!(std::ptr::eq(first, geoip.city_record()));

        let other = GeoIP::new("1.2.3.4");
        assert!(!std::ptr::eq(first, other.city_record()));
    }

    /// `_country_record` reuses the city record when it is cached already
    /// (the save-a-geolocalization shortcut), without touching the country
    /// database again.
    #[test]
    fn test_country_record_reuses_city_record() {
        let geoip = GeoIP::new("5.6.7.8");
        // warm the city cache, then read the country record: without any
        // database both are the empty record
        assert_eq!(geoip.city_record(), &geoip_empty_record());
        assert_eq!(geoip.country_record(), &geoip_empty_record());
        assert_eq!(geoip.country_record(), geoip.city_record());
    }
}
