//! 離線 IP 地理資訊（國家 + ISP / ASN），以及位址範圍（公網 / 私有 / loopback…）。
//! 讀 `GEOIP_DIR`（預設 `<DATA_DIR>/geoip`）裡的 DB-IP Lite（`telepy-server geoip` 下載）或 MaxMind GeoLite2 mmdb；
//! 沒有檔案就只回位址範圍。不打任何外部服務：裝置與使用者的 IP 不會送給第三方。
//! 裝置 IP 落在私有範圍，通常代表 SSH 埠前面有 proxy / LB / Docker 轉發把真實來源吃掉了。
//! Offline IP geolocation (country + network owner) from DB-IP Lite or MaxMind GeoLite2 files in
//! GEOIP_DIR, plus the address scope. Nothing is sent to an outside service. A private-scope device
//! address usually means a proxy / load balancer / Docker port forward hides the real source.

use std::net::IpAddr;
use std::path::Path;
use std::sync::RwLock;

use maxminddb::Reader;
use serde::Deserialize;
use serde_json::{json, Value};

/// (檔名, 來源) 依序找第一個存在的。City 版也含國家。/ First existing file wins; City databases include the country.
const COUNTRY_FILES: [(&str, &str); 4] = [
    ("dbip-country-lite.mmdb", "DB-IP"),
    ("dbip-city-lite.mmdb", "DB-IP"),
    ("GeoLite2-Country.mmdb", "MaxMind"),
    ("GeoLite2-City.mmdb", "MaxMind"),
];
const ASN_FILES: [(&str, &str); 2] = [("dbip-asn-lite.mmdb", "DB-IP"), ("GeoLite2-ASN.mmdb", "MaxMind")];
/// 後端會讀的每個檔名（看檔案有沒有換用）。/ Every file name the backend reads (to notice changes).
pub const FILES: [&str; 6] = [COUNTRY_FILES[0].0, COUNTRY_FILES[1].0, COUNTRY_FILES[2].0, COUNTRY_FILES[3].0, ASN_FILES[0].0, ASN_FILES[1].0];

/// 讀進記憶體的一個資料庫：reader、來源、檔名。/ One loaded database: the reader, its source and file name.
struct Loaded {
    reader: Reader<Vec<u8>>,
    source: &'static str,
    file: &'static str,
}

#[derive(Default)]
struct Readers {
    country: Option<Loaded>,
    asn: Option<Loaded>,
}

/// 兩個 reader 放在鎖裡：資料夾裡的檔案換了（自動更新、`telepy-server geoip`）就整組換掉，不必重啟。
/// The readers sit behind a lock, so new files (automatic update, `telepy-server geoip`) replace them without a restart.
#[derive(Default)]
pub struct GeoIp {
    inner: RwLock<Readers>,
    /// 測試用：指定某個位址查到什麼（不必做一個有紀錄的 mmdb）。/ For tests: what a given address looks up as.
    pinned: RwLock<std::collections::HashMap<IpAddr, Geo>>,
}

/// 現在用的是哪個檔、哪裡來的、什麼時候建的（mmdb 的 build_epoch）。/ Which file is in use, from whom, built when.
#[derive(Debug, Clone, PartialEq)]
pub struct InUse {
    pub file: &'static str,
    pub source: &'static str,
    pub built: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Geo {
    /// ISO 3166-1 alpha-2
    pub country: Option<String>,
    pub org: Option<String>,
    pub asn: Option<u32>,
    pub source: Option<&'static str>,
}

#[derive(Deserialize)]
struct CountryRecord {
    country: Option<IsoCode>,
    registered_country: Option<IsoCode>,
}

#[derive(Deserialize)]
struct IsoCode {
    iso_code: Option<String>,
}

#[derive(Deserialize)]
struct AsnRecord {
    autonomous_system_number: Option<u32>,
    autonomous_system_organization: Option<String>,
}

fn open(dir: &Path, files: &[(&'static str, &'static str)]) -> Option<Loaded> {
    for (name, source) in files {
        let path = dir.join(name);
        if !path.is_file() {
            continue;
        }
        match Reader::open_readfile(&path) {
            Ok(reader) => {
                tracing::info!(path = %path.display(), source, "geoip database loaded");
                return Some(Loaded { reader, source, file: name });
            }
            Err(e) => tracing::warn!(path = %path.display(), error = %e, "geoip database cannot be read"),
        }
    }
    None
}

fn in_use(l: &Loaded) -> InUse {
    let epoch = l.reader.metadata().build_epoch;
    InUse { file: l.file, source: l.source, built: i64::try_from(epoch).ok().and_then(|s| chrono::DateTime::from_timestamp(s, 0)) }
}

impl GeoIp {
    pub fn load(dir: &Path) -> Self {
        Self { inner: RwLock::new(Readers { country: open(dir, &COUNTRY_FILES), asn: open(dir, &ASN_FILES) }), pinned: Default::default() }
    }

    /// 重讀資料夾裡的檔案（沒有檔案 = 只剩位址範圍）。/ Read the folder again (no files = scope only).
    pub fn reload(&self, dir: &Path) {
        let fresh = Readers { country: open(dir, &COUNTRY_FILES), asn: open(dir, &ASN_FILES) };
        *self.inner.write().unwrap_or_else(|e| e.into_inner()) = fresh;
    }

    fn readers(&self) -> std::sync::RwLockReadGuard<'_, Readers> {
        self.inner.read().unwrap_or_else(|e| e.into_inner())
    }

    pub fn enabled(&self) -> bool {
        let r = self.readers();
        r.country.is_some() || r.asn.is_some()
    }

    /// 國家 / ASN 現在各用哪個檔。/ The files in use for the country and the ASN.
    pub fn in_use(&self) -> (Option<InUse>, Option<InUse>) {
        let r = self.readers();
        (r.country.as_ref().map(in_use), r.asn.as_ref().map(in_use))
    }

    /// 只查公網位址；查不到或沒有資料庫回 None。/ Public addresses only; None without data.
    pub fn lookup(&self, ip: IpAddr) -> Option<Geo> {
        if scope(ip) != Scope::Public {
            return None;
        }
        if let Some(g) = self.pinned.read().unwrap_or_else(|e| e.into_inner()).get(&ip) {
            return Some(g.clone());
        }
        let r = self.readers();
        if r.country.is_none() && r.asn.is_none() {
            return None;
        }
        let mut geo = Geo::default();
        if let Some(l) = &r.country {
            if let Ok(Some(rec)) = l.reader.lookup(ip).and_then(|x| x.decode::<CountryRecord>()) {
                geo.country = rec.country.or(rec.registered_country).and_then(|c| c.iso_code);
                geo.source = Some(l.source);
            }
        }
        if let Some(l) = &r.asn {
            if let Ok(Some(rec)) = l.reader.lookup(ip).and_then(|x| x.decode::<AsnRecord>()) {
                geo.asn = rec.autonomous_system_number;
                geo.org = rec.autonomous_system_organization;
                geo.source.get_or_insert(l.source);
            }
        }
        (geo.country.is_some() || geo.org.is_some()).then_some(geo)
    }

    /// 測試用：之後查 `ip` 就回 `geo`。/ For tests: `ip` looks up as `geo` from now on.
    pub fn pin(&self, ip: IpAddr, geo: Geo) {
        self.pinned.write().unwrap_or_else(|e| e.into_inner()).insert(ip, geo);
    }

    /// 裝置從 `previous` 換到 `now`：換到哪裡去了（兩邊各查一次）。/ Where a device's address moved to.
    pub fn moved(&self, previous: &str, now: &str) -> (Move, Option<Geo>, Option<Geo>) {
        let look = |s: &str| s.parse::<IpAddr>().ok().and_then(|ip| self.lookup(ip));
        let (before, after) = (look(previous), look(now));
        (compare(before.as_ref(), after.as_ref()), before, after)
    }

    /// API 用的 `geo` 物件：`{scope, country, org, asn, source}`；ip 無法解析回 null。
    /// The `geo` object attached next to an `ip` in API responses.
    pub fn json(&self, ip: Option<&str>) -> Value {
        let Some(addr) = ip.and_then(|s| s.parse::<IpAddr>().ok()) else { return Value::Null };
        let g = self.lookup(addr).unwrap_or_default();
        json!({ "scope": scope(addr).as_str(), "country": g.country, "org": g.org, "asn": g.asn, "source": g.source })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Public,
    /// RFC 1918 / IPv6 ULA
    Private,
    Loopback,
    LinkLocal,
    /// 100.64.0.0/10（電信商級 NAT）。/ Carrier-grade NAT.
    SharedNat,
    /// unspecified / multicast / broadcast / 保留段。/ Everything else that is not routable.
    Reserved,
}

impl Scope {
    pub fn as_str(self) -> &'static str {
        match self {
            Scope::Public => "public",
            Scope::Private => "private",
            Scope::Loopback => "loopback",
            Scope::LinkLocal => "link_local",
            Scope::SharedNat => "shared_nat",
            Scope::Reserved => "reserved",
        }
    }
}

pub fn scope(ip: IpAddr) -> Scope {
    match ip.to_canonical() {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            if v4.is_loopback() {
                Scope::Loopback
            } else if v4.is_private() {
                Scope::Private
            } else if v4.is_link_local() {
                Scope::LinkLocal
            } else if o[0] == 100 && (o[1] & 0xc0) == 64 {
                Scope::SharedNat
            } else if v4.is_unspecified() || v4.is_multicast() || v4.is_broadcast() || o[0] == 0 || o[0] >= 240 {
                Scope::Reserved
            } else {
                Scope::Public
            }
        }
        IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            if v6.is_loopback() {
                Scope::Loopback
            } else if (first & 0xfe00) == 0xfc00 {
                Scope::Private
            } else if (first & 0xffc0) == 0xfe80 {
                Scope::LinkLocal
            } else if v6.is_unspecified() || v6.is_multicast() {
                Scope::Reserved
            } else {
                Scope::Public
            }
        }
    }
}

/// 裝置換公網 IP 時，新舊位址差在哪：決定要不要提醒人。
/// How a device's new public address differs from the old one; decides whether people are told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    /// 同一個網路業者（ASN）、國家也沒變：多半是 ISP 換發的浮動 IP，只記進 Logs。
    /// Same network owner (ASN), country unchanged: most likely the ISP handing out a new address. Logged only.
    SameNetwork,
    /// 換了網路業者（同一個國家或國家不明）。/ Another network owner.
    Network,
    /// 換了國家。/ Another country.
    Country,
    /// 沒有 GeoIP 資料（或只有一邊查得到）：分不出來，照舊提醒。/ No data to tell: alert as before.
    Unknown,
}

impl Move {
    pub fn as_str(self) -> &'static str {
        match self {
            Move::SameNetwork => "same_network",
            Move::Network => "network",
            Move::Country => "country",
            Move::Unknown => "unknown",
        }
    }

    /// 例行的換發：不發通知、不發 webhook。/ A routine renewal: no notification, no webhook.
    pub fn routine(self) -> bool {
        self == Move::SameNetwork
    }
}

/// 純函式：國家兩邊都知道且不同 = 換國家；ASN 兩邊都知道，不同 = 換業者、相同 = 同一個網路；其餘 = 不明。
/// 只有國家資料庫（沒有 ASN）時，同國家也算不明——同一個國家裡的另一家業者分不出來。
/// Pure: both countries known and different = country; both ASNs known = network when they differ, same network
/// when equal; anything else = unknown. With the country database alone the same country stays unknown, since
/// another network in that country would look the same.
pub fn compare(previous: Option<&Geo>, now: Option<&Geo>) -> Move {
    let (Some(a), Some(b)) = (previous, now) else { return Move::Unknown };
    if let (Some(x), Some(y)) = (&a.country, &b.country) {
        if !x.eq_ignore_ascii_case(y) {
            return Move::Country;
        }
    }
    match (a.asn, b.asn) {
        (Some(x), Some(y)) if x == y => Move::SameNetwork,
        (Some(_), Some(_)) => Move::Network,
        _ => Move::Unknown,
    }
}

/// webhook / 通知用的精簡 `geo`：`{country, org, asn}`，沒有資料 = null。/ The short `geo` for webhooks and notifications.
pub fn brief(geo: Option<&Geo>) -> Value {
    geo.map_or(Value::Null, |g| json!({ "country": g.country, "org": g.org, "asn": g.asn }))
}

/// 一句話裡的地點：`AS3462 Example Net, TW`（有什麼寫什麼）；沒有資料 = None。/ A place for a sentence, from what is known.
pub fn place(geo: Option<&Geo>) -> Option<String> {
    let g = geo?;
    let network = match (g.asn, g.org.as_deref().filter(|o| !o.is_empty())) {
        (Some(n), Some(o)) => Some(format!("AS{n} {o}")),
        (Some(n), None) => Some(format!("AS{n}")),
        (None, Some(o)) => Some(o.to_string()),
        (None, None) => None,
    };
    let parts: Vec<String> = [network, g.country.clone()].into_iter().flatten().collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn geo(country: Option<&str>, asn: Option<u32>) -> Geo {
        Geo { country: country.map(str::to_string), org: asn.map(|n| format!("Net {n}")), asn, source: Some("test") }
    }

    #[test]
    fn a_new_address_is_graded_by_network_and_country() {
        let tw = geo(Some("TW"), Some(3462));
        assert_eq!(compare(Some(&tw), Some(&geo(Some("TW"), Some(3462)))), Move::SameNetwork);
        assert_eq!(compare(Some(&tw), Some(&geo(Some("tw"), Some(3462)))), Move::SameNetwork);
        assert_eq!(compare(Some(&tw), Some(&geo(Some("TW"), Some(9924)))), Move::Network);
        assert_eq!(compare(Some(&tw), Some(&geo(Some("JP"), Some(3462)))), Move::Country, "one network in two countries is still another country");
        assert_eq!(compare(Some(&tw), Some(&geo(Some("JP"), Some(2516)))), Move::Country);
        // 只有國家資料：同國家分不出業者。/ Country data alone cannot tell networks apart.
        assert_eq!(compare(Some(&geo(Some("TW"), None)), Some(&geo(Some("TW"), None))), Move::Unknown);
        assert_eq!(compare(Some(&geo(Some("TW"), None)), Some(&geo(Some("US"), None))), Move::Country);
        // 只有 ASN 資料。/ ASN data alone.
        assert_eq!(compare(Some(&geo(None, Some(1))), Some(&geo(None, Some(1)))), Move::SameNetwork);
        assert_eq!(compare(Some(&geo(None, Some(1))), Some(&geo(None, Some(2)))), Move::Network);
        // 查不到的一邊。/ One side unknown.
        assert_eq!(compare(None, Some(&tw)), Move::Unknown);
        assert_eq!(compare(Some(&tw), None), Move::Unknown);
        assert_eq!(compare(None, None), Move::Unknown);
        assert!(Move::SameNetwork.routine());
        assert!(![Move::Network, Move::Country, Move::Unknown].iter().any(|m| m.routine()), "only a known same network is quiet");
    }

    #[test]
    fn places_and_pinned_lookups() {
        assert_eq!(place(Some(&geo(Some("TW"), Some(3462)))).as_deref(), Some("AS3462 Net 3462, TW"));
        assert_eq!(place(Some(&geo(Some("TW"), None))).as_deref(), Some("TW"));
        assert_eq!(place(Some(&Geo::default())), None);
        assert_eq!(place(None), None);
        assert_eq!(brief(Some(&geo(Some("TW"), Some(3462)))), json!({"country": "TW", "org": "Net 3462", "asn": 3462}));
        assert_eq!(brief(None), Value::Null);
        let g = GeoIp::load(Path::new("/nonexistent"));
        assert_eq!(g.moved("198.51.100.1", "203.0.113.9").0, Move::Unknown, "no data");
        g.pin("198.51.100.1".parse().unwrap(), geo(Some("TW"), Some(3462)));
        g.pin("203.0.113.9".parse().unwrap(), geo(Some("TW"), Some(3462)));
        g.pin("10.0.0.1".parse().unwrap(), geo(Some("TW"), Some(3462)));
        assert_eq!(g.moved("198.51.100.1", "203.0.113.9").0, Move::SameNetwork);
        assert_eq!(g.moved("10.0.0.1", "203.0.113.9").0, Move::Unknown, "a non-public address is never looked up");
        assert_eq!(g.moved("junk", "203.0.113.9").0, Move::Unknown);
    }

    fn s(ip: &str) -> &'static str {
        scope(ip.parse().unwrap()).as_str()
    }

    #[test]
    fn classifies_address_scopes() {
        assert_eq!(s("127.0.0.1"), "loopback");
        assert_eq!(s("::1"), "loopback");
        assert_eq!(s("10.1.2.3"), "private");
        assert_eq!(s("172.18.0.1"), "private");
        assert_eq!(s("192.168.65.1"), "private");
        assert_eq!(s("fd12:3456::1"), "private");
        assert_eq!(s("169.254.1.1"), "link_local");
        assert_eq!(s("fe80::1"), "link_local");
        assert_eq!(s("100.64.0.1"), "shared_nat");
        assert_eq!(s("100.127.255.254"), "shared_nat");
        assert_eq!(s("100.128.0.1"), "public");
        assert_eq!(s("0.0.0.0"), "reserved");
        assert_eq!(s("224.0.0.1"), "reserved");
        assert_eq!(s("8.8.8.8"), "public");
        assert_eq!(s("2001:4860:4860::8888"), "public");
        assert_eq!(s("::ffff:10.0.0.1"), "private", "IPv4-mapped is unmapped first");
    }

    #[test]
    fn without_databases_only_the_scope_is_known() {
        let g = GeoIp::load(Path::new("/nonexistent"));
        assert!(!g.enabled());
        assert_eq!(g.lookup("8.8.8.8".parse().unwrap()), None);
        assert_eq!(g.json(Some("8.8.8.8")), json!({"scope": "public", "country": null, "org": null, "asn": null, "source": null}));
        assert_eq!(g.json(Some("172.18.0.1"))["scope"], "private");
        assert_eq!(g.json(Some("not-an-ip")), Value::Null);
        assert_eq!(g.json(None), Value::Null);
    }

    /// 有下載好的 DB-IP Lite 時（`GEOIP_TEST_DIR`）才跑。/ Runs only when GEOIP_TEST_DIR points at real databases.
    #[test]
    fn looks_up_real_databases_when_available() {
        let Ok(dir) = std::env::var("GEOIP_TEST_DIR") else { return };
        let g = GeoIp::load(Path::new(&dir));
        assert!(g.enabled());
        let google = g.lookup("8.8.8.8".parse().unwrap()).expect("8.8.8.8 is in every database");
        assert_eq!(google.country.as_deref(), Some("US"));
        assert_eq!(google.asn, Some(15169));
        assert!(google.source.is_some());
        assert_eq!(g.lookup("10.0.0.1".parse().unwrap()), None, "private addresses are never looked up");
    }
}
