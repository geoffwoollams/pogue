//! The player's location, which games get as their Windows location (wine-pogue's WINE_UWP_LOCATION): found by the
//! desktop's location service (GeoClue), else from the Wi-Fi networks around (or the internet address) by beaconDB,
//! named, and searched for by place name, with OpenStreetMap's Nominatim.
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Location {
    /// The place, as people name it ("Wellington, New Zealand").
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    /// How far off it may be, in meters.
    pub accuracy: f64,
    /// Where it came from: "gps", "wifi", "ip" or "manual" (chosen by the player).
    pub source: String,
}

impl Location {
    /// wine-pogue's WINE_UWP_LOCATION: "latitude,longitude,accuracy,source".
    pub fn env(&self) -> String {
        let source = match self.source.as_str() {
            "gps" => "satellite",
            s @ ("wifi" | "ip") => s,
            _ => "manual",
        };
        format!("{:.6},{:.6},{:.0},{source}", self.lat, self.lon, self.accuracy.max(1.0))
    }

    /// How it was found, for the settings.
    pub fn how(&self) -> String {
        let near = |m: f64| if m >= 1000.0 { t!("{n} km", n = format!("{:.0}", m / 1000.0)) } else { t!("{n} m", n = format!("{m:.0}")) };
        match self.source.as_str() {
            "gps" => t!("from the location service, within {distance}", distance = near(self.accuracy)),
            "wifi" => t!("from the Wi-Fi networks around, within {distance}", distance = near(self.accuracy)),
            "ip" => t!("from your internet address, within {distance}", distance = near(self.accuracy)),
            _ => t!("chosen by you").to_string(),
        }
    }
}

const USER_AGENT: &str = concat!("Pogue/", env!("CARGO_PKG_VERSION"), " (+https://github.com/geoffwoollams/pogue)");

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout(Duration::from_secs(20))
        .user_agent(USER_AGENT)
        .try_proxy_from_env(true)
        .build()
}

/// Finds where this computer is: the desktop's location service first, then beaconDB. Slow (up to half a minute):
/// call it from a thread.
pub fn detect() -> Result<Location, String> {
    let (lat, lon, accuracy, source) = match geoclue() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("location: the location service gave none ({e}); asking beaconDB");
            beacondb()?
        }
    };
    let name = place_name(lat, lon).unwrap_or_else(|_| format!("{lat:.3}, {lon:.3}"));
    Ok(Location { name, lat, lon, accuracy, source: source.to_string() })
}

/// The desktop's location service (GeoClue), over the system bus.
fn geoclue() -> Result<(f64, f64, f64, &'static str), String> {
    use zbus::blocking::{Connection, Proxy};
    use zbus::zvariant::OwnedObjectPath;
    let e = |e: zbus::Error| e.to_string();
    let fe = |e: zbus::fdo::Error| e.to_string();
    let conn = Connection::system().map_err(e)?;
    let manager = Proxy::new(&conn, "org.freedesktop.GeoClue2", "/org/freedesktop/GeoClue2/Manager", "org.freedesktop.GeoClue2.Manager")
        .map_err(e)?;
    let path: OwnedObjectPath = manager.call("CreateClient", &()).map_err(e)?;
    let client = Proxy::new(&conn, "org.freedesktop.GeoClue2", path.as_str().to_string(), "org.freedesktop.GeoClue2.Client")
        .map_err(e)?;
    client.set_property("DesktopId", crate::paths::ID).map_err(fe)?;
    client.set_property("RequestedAccuracyLevel", 8u32).map_err(fe)?; // exact
    client.call::<_, _, ()>("Start", &()).map_err(e)?;
    let end = Instant::now() + Duration::from_secs(20);
    let found = loop {
        let at: OwnedObjectPath = client.get_property("Location").map_err(e)?;
        if at.as_str() != "/" {
            break Some(at);
        }
        if Instant::now() > end {
            break None;
        }
        std::thread::sleep(Duration::from_millis(500));
    };
    let result = found.ok_or_else(|| "no position in 20 seconds".to_string()).and_then(|at| { // not translated: logged
        let l = Proxy::new(&conn, "org.freedesktop.GeoClue2", at.as_str().to_string(), "org.freedesktop.GeoClue2.Location")
            .map_err(e)?;
        let get = |k: &str| l.get_property::<f64>(k).map_err(e);
        Ok((get("Latitude")?, get("Longitude")?, get("Accuracy")?, "gps"))
    });
    let _ = client.call::<_, _, ()>("Stop", &());
    let _ = manager.call::<_, _, ()>("DeleteClient", &(path,));
    result
}

/// The Wi-Fi networks NetworkManager sees: (BSSID, signal in dBm), without those whose owners asked not to be mapped
/// (an SSID ending in "_nomap").
fn wifi_networks() -> Vec<(String, i32)> {
    let Ok(out) = std::process::Command::new("nmcli").args(["-t", "-f", "SSID,BSSID,SIGNAL", "dev", "wifi", "list", "--rescan", "no"]).output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| {
        // fields are separated by ':', with the ':' inside them written "\:"
        let mut fields = Vec::new();
        let mut cur = String::new();
        let mut chars = l.chars();
        while let Some(c) = chars.next() {
            match c {
                '\\' => cur.extend(chars.next()),
                ':' => fields.push(std::mem::take(&mut cur)),
                c => cur.push(c),
            }
        }
        fields.push(cur);
        let [ssid, bssid, signal] = <[String; 3]>::try_from(fields).ok()?;
        if ssid.ends_with("_nomap") {
            return None;
        }
        let pct: i32 = signal.parse().ok()?;
        Some((bssid.to_ascii_lowercase(), pct / 2 - 100))
    }).collect()
}

/// beaconDB: from the Wi-Fi networks around, or else the internet address.
fn beacondb() -> Result<(f64, f64, f64, &'static str), String> {
    let aps: Vec<serde_json::Value> = wifi_networks().into_iter()
        .map(|(mac, dbm)| serde_json::json!({ "macAddress": mac, "signalStrength": dbm })).collect();
    let body = serde_json::json!({ "considerIp": true, "wifiAccessPoints": aps });
    let v: serde_json::Value = agent().post("https://api.beacondb.net/v1/geolocate").send_json(body)
        .map_err(|e| format!("beaconDB: {e}"))?.into_json().map_err(|e| format!("beaconDB: {e}"))?; // not translated: a name and the error
    let lat = v["location"]["lat"].as_f64().ok_or(t!("beaconDB gave no position"))?;
    let lon = v["location"]["lng"].as_f64().ok_or(t!("beaconDB gave no position"))?;
    let accuracy = v["accuracy"].as_f64().unwrap_or(25000.0);
    Ok((lat, lon, accuracy, if v["fallback"].is_string() { "ip" } else { "wifi" }))
}

/// The language place names are wanted in ("en" from LANG=en_NZ.UTF-8).
fn language() -> String {
    // Pogue's language (Settings), else the system's
    let shown = crate::i18n::current().code;
    if shown != "en" && shown != "en-x-pirate" {
        return shown.to_string();
    }
    std::env::var("LANGUAGE").ok().and_then(|l| l.split(':').next().map(str::to_string))
        .or_else(|| std::env::var("LC_ALL").ok()).or_else(|| std::env::var("LANG").ok())
        .map(|l| l.split(['.', '@']).next().unwrap_or("").replace('_', "-"))
        .filter(|l| !l.is_empty() && l != "C" && l != "POSIX").unwrap_or_else(|| "en".to_string())
}

/// "Wellington, New Zealand" from a Nominatim result's address.
fn short_name(v: &serde_json::Value) -> Option<String> {
    let a = &v["address"];
    let place = ["city", "town", "village", "hamlet", "suburb", "municipality", "county", "state"].iter()
        .find_map(|k| a[*k].as_str())
        .or_else(|| v["name"].as_str().filter(|n| !n.is_empty()))?;
    Some(match a["country"].as_str() {
        Some(c) if c != place => format!("{place}, {c}"),
        _ => place.to_string(),
    })
}

/// The town or city at a position, from OpenStreetMap.
pub fn place_name(lat: f64, lon: f64) -> Result<String, String> {
    let v: serde_json::Value = agent().get("https://nominatim.openstreetmap.org/reverse")
        .query("format", "jsonv2").query("lat", &format!("{lat:.5}")).query("lon", &format!("{lon:.5}"))
        .query("zoom", "10").query("addressdetails", "1").query("accept-language", &language())
        .call().map_err(|e| e.to_string())?.into_json().map_err(|e| e.to_string())?;
    short_name(&v).ok_or_else(|| "no place there".to_string()) // not translated: never shown (the position is, instead)
}

/// Places by name, from OpenStreetMap (as the player chooses one: at most a search a second, as it asks).
pub fn search(query: &str) -> Result<Vec<Location>, String> {
    let v: serde_json::Value = agent().get("https://nominatim.openstreetmap.org/search")
        .query("format", "jsonv2").query("q", query).query("limit", "8").query("addressdetails", "1")
        .query("accept-language", &language())
        .call().map_err(|e| e.to_string())?.into_json().map_err(|e| e.to_string())?;
    let found: Vec<(String, String, f64, f64)> = v.as_array().into_iter().flatten().filter_map(|r| {
        let lat = r["lat"].as_str()?.parse().ok()?;
        let lon = r["lon"].as_str()?.parse().ok()?;
        let short = short_name(r).unwrap_or_default();
        let full = r["display_name"].as_str().map(str::to_string).unwrap_or_else(|| short.clone());
        Some((short, full, lat, lon))
    }).collect();
    Ok(pick_names(found))
}

/// Search results' names: the short one ("Wellington, New Zealand"), or the full one where short ones repeat
/// ("Wellington, Sumner County, Kansas, 67152, United States"); places whose names are the same even so are left out.
fn pick_names(found: Vec<(String, String, f64, f64)>) -> Vec<Location> {
    let mut out: Vec<Location> = Vec::new();
    for (short, full, lat, lon) in &found {
        let repeats = found.iter().filter(|f| &f.0 == short).count() > 1;
        let name = if short.is_empty() || repeats { full.clone() } else { short.clone() };
        if !out.iter().any(|o| o.name == name) {
            out.push(Location { name, lat: *lat, lon: *lon, accuracy: 1000.0, source: "manual".into() });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_and_names() {
        let l = Location { name: "Wellington, New Zealand".into(), lat: -41.28664, lon: 174.77557, accuracy: 42.4, source: "wifi".into() };
        assert_eq!(l.env(), "-41.286640,174.775570,42,wifi");
        assert_eq!(Location { source: "manual".into(), ..l.clone() }.env(), "-41.286640,174.775570,42,manual");
        assert_eq!(Location { source: "gps".into(), ..l.clone() }.env(), "-41.286640,174.775570,42,satellite");
        let v = serde_json::json!({ "name": "Wellington", "address": { "city": "Wellington", "country": "New Zealand" } });
        assert_eq!(short_name(&v).as_deref(), Some("Wellington, New Zealand"));
        let f = |s: &str, full: &str| (s.to_string(), full.to_string(), 0.0, 0.0);
        let names: Vec<String> = pick_names(vec![f("Wellington, New Zealand", "Wellington, New Zealand"),
            f("Wellington, United States", "Wellington, Kansas, United States"), f("Wellington, New Zealand", "Wellington, New Zealand"),
            f("Wellington, United States", "Wellington, Florida, United States"), f("Wellington County, Canada", "Wellington County, Ontario, Canada")])
            .into_iter().map(|l| l.name).collect();
        assert_eq!(names, ["Wellington, New Zealand", "Wellington, Kansas, United States", "Wellington, Florida, United States", "Wellington County, Canada"]);
        let v = serde_json::json!({ "name": "Monaco", "address": { "city": "Monaco", "country": "Monaco" } });
        assert_eq!(short_name(&v).as_deref(), Some("Monaco"));
    }
}
