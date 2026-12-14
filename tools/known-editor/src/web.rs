//! Finding names and pictures on the web: SteamGridDB (covers, icons, banners; it needs a free API key, from
//! https://www.steamgriddb.com/profile/preferences/api), Wikipedia (names, and its articles' pictures, with no key),
//! and Google Images in the browser (Google has no API for it: copy a picture's address from there).
use serde_json::Value;

const UA: &str = "pogue-known-editor (https://github.com/geoffwoollams/pogue)";

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(15))
        .timeout_read(std::time::Duration::from_secs(60))
        .user_agent(UA)
        .try_proxy_from_env(true)
        .build()
}

fn enc(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn get_json(url: &str, key: Option<&str>) -> Result<Value, String> {
    let mut req = agent().get(url);
    if let Some(k) = key {
        req = req.set("Authorization", &format!("Bearer {}", k.trim()));
    }
    req.call().map_err(|e| match e {
        ureq::Error::Status(401, _) => "SteamGridDB refused the API key (Settings)".to_string(),
        e => e.to_string(),
    })?.into_json().map_err(|e| e.to_string())
}

/// A file from the web (a picture), up to 30 MB.
pub fn fetch(url: &str) -> Result<Vec<u8>, String> {
    let resp = agent().get(url).call().map_err(|e| format!("{url}: {e}"))?;
    let mut buf = Vec::new();
    std::io::Read::read_to_end(&mut std::io::Read::take(resp.into_reader(), 30 << 20), &mut buf).map_err(|e| e.to_string())?;
    Ok(buf)
}

/// A picture found: its thumbnail (shown to choose from), the full picture, and what it is.
#[derive(Clone, Debug)]
pub struct Found {
    pub thumb: String,
    pub full: String,
    pub label: String,
}

/// A game on SteamGridDB: its id, name and year.
#[derive(Clone, Debug)]
pub struct SgdbGame {
    pub id: u64,
    pub name: String,
    pub year: Option<i32>,
}

pub fn sgdb_search(key: &str, q: &str) -> Result<Vec<SgdbGame>, String> {
    let v = get_json(&format!("https://www.steamgriddb.com/api/v2/search/autocomplete/{}", enc(q)), Some(key))?;
    Ok(v["data"].as_array().into_iter().flatten().filter_map(|g| Some(SgdbGame {
        id: g["id"].as_u64()?,
        name: g["name"].as_str()?.to_string(),
        // the release date is a Unix time
        year: g["release_date"].as_i64().map(|t| 1970 + (t / 31_556_952) as i32),
    })).collect())
}

/// A SteamGridDB game's pictures for a slot: covers (grids, 2:3), icons, or banners (heroes).
/// Banners: Steam's header pictures (460×215, nearly the sidebar's 310:150) first, then its wide heroes.
pub fn sgdb_images(key: &str, game: u64, slot: &str) -> Result<Vec<Found>, String> {
    let api = "https://www.steamgriddb.com/api/v2";
    let urls = match slot {
        "icon" => vec![format!("{api}/icons/game/{game}")],
        "cover" => vec![format!("{api}/grids/game/{game}?dimensions=600x900,342x482,660x930")],
        _ => vec![format!("{api}/grids/game/{game}?dimensions=460x215,920x430"), format!("{api}/heroes/game/{game}")],
    };
    let mut out = Vec::new();
    for url in urls {
        out.extend(sgdb_list(&get_json(&url, Some(key))?));
    }
    Ok(out)
}

fn sgdb_list(v: &Value) -> Vec<Found> {
    v["data"].as_array().into_iter().flatten().filter_map(|i| Some(Found {
        thumb: i["thumb"].as_str().or(i["url"].as_str())?.to_string(),
        full: i["url"].as_str()?.to_string(),
        label: format!("{}×{} {}", i["width"].as_u64().unwrap_or(0), i["height"].as_u64().unwrap_or(0), i["style"].as_str().unwrap_or("")),
    })).collect()
}

/// Wikipedia articles whose titles match: names to choose from.
pub fn wiki_titles(q: &str) -> Result<Vec<String>, String> {
    let v = get_json(&format!("https://en.wikipedia.org/w/api.php?action=opensearch&namespace=0&limit=10&format=json&search={}", enc(q)), None)?;
    Ok(v[1].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(String::from)).collect())
}

/// The main picture of the Wikipedia articles a search finds (often the box or title screen).
pub fn wiki_images(q: &str) -> Result<Vec<Found>, String> {
    let url = format!("https://en.wikipedia.org/w/api.php?action=query&format=json&generator=search&gsrlimit=12&prop=pageimages&piprop=thumbnail%7Coriginal&pilicense=any&pithumbsize=300&gsrsearch={}", enc(&format!("{q} video game")));
    let v = get_json(&url, None)?;
    let mut pages: Vec<&Value> = v["query"]["pages"].as_object().map(|m| m.values().collect()).unwrap_or_default();
    pages.sort_by_key(|p| p["index"].as_i64().unwrap_or(0));
    Ok(pages.into_iter().filter_map(|p| Some(Found {
        thumb: p["thumbnail"]["source"].as_str()?.to_string(),
        full: p["original"]["source"].as_str()?.to_string(),
        label: p["title"].as_str().unwrap_or("").to_string(),
    })).collect())
}

/// Google Images for a search, in the browser.
pub fn open_google_images(q: &str) {
    open(&format!("https://www.google.com/search?tbm=isch&q={}", enc(q)));
}

pub fn open(url: &str) {
    let _ = std::process::Command::new("xdg-open").arg(url).stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
}

#[cfg(test)]
mod tests {
    #[test]
    fn encoding() {
        assert_eq!(super::enc("Gauntlet II: the game"), "Gauntlet%20II%3A%20the%20game");
    }

    /// On the web: build.sh test -- --ignored
    #[test]
    #[ignore]
    fn wikipedia() {
        assert!(super::wiki_titles("Gauntlet II").unwrap().iter().any(|t| t == "Gauntlet II"));
        let found = super::wiki_images("Gauntlet II").unwrap();
        assert!(found.iter().any(|f| f.label == "Gauntlet II"), "{found:?}");
        let pic = super::fetch(&found[0].thumb).unwrap();
        assert!(image::load_from_memory(&pic).is_ok());
    }
}
