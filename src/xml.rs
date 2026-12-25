//! A small XML reader for tile and badge XML and wine-pogue's tiles.xml: elements, attributes, text (entities and
//! CDATA), skipping the declaration, comments, processing instructions and a DOCTYPE. Not validating: what can't be
//! read gives an error, and the caller shows nothing.

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Element {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Element(Element),
    Text(String),
}

impl Element {
    /// An attribute's value, by its name without regard to case (tile XML is written either way: hint-crop,
    /// hint-Crop).
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    pub fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|n| match n {
            Node::Element(e) => Some(e),
            Node::Text(_) => None,
        })
    }
    pub fn named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Element> + 'a {
        self.elements().filter(move |e| e.name.eq_ignore_ascii_case(name))
    }
    pub fn first(&self, name: &str) -> Option<&Element> {
        self.elements().find(|e| e.name.eq_ignore_ascii_case(name))
    }
    /// The text inside, all of it.
    pub fn text(&self) -> String {
        let mut s = String::new();
        for c in &self.children {
            match c {
                Node::Text(t) => s.push_str(t),
                Node::Element(e) => s.push_str(&e.text()),
            }
        }
        s
    }
}

pub fn parse(xml: &str) -> Result<Element, String> {
    let mut p = Parser { s: xml.trim_start_matches('\u{feff}').as_bytes(), i: 0, src: xml.trim_start_matches('\u{feff}') };
    p.misc();
    let root = p.element(0)?;
    Ok(root)
}

struct Parser<'a> {
    s: &'a [u8],
    src: &'a str,
    i: usize,
}

impl Parser<'_> {
    fn starts(&self, t: &str) -> bool {
        self.s[self.i..].starts_with(t.as_bytes())
    }
    fn skip_ws(&mut self) {
        while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }
    fn skip_past(&mut self, t: &str) {
        match self.src[self.i..].find(t) {
            Some(n) => self.i += n + t.len(),
            None => self.i = self.s.len(),
        }
    }
    /// What may come before and after the root: the declaration, comments, processing instructions, a DOCTYPE.
    fn misc(&mut self) {
        loop {
            self.skip_ws();
            if self.starts("<?") {
                self.skip_past("?>");
            } else if self.starts("<!--") {
                self.skip_past("-->");
            } else if self.starts("<!") {
                self.skip_past(">");
            } else {
                break;
            }
        }
    }
    fn name(&mut self) -> String {
        let start = self.i;
        while self.i < self.s.len() {
            let c = self.s[self.i];
            if c.is_ascii_whitespace() || c == b'/' || c == b'>' || c == b'=' {
                break;
            }
            self.i += 1;
        }
        // a namespace prefix isn't wanted: tile XML has none of its own
        let n = &self.src[start..self.i];
        n.rsplit(':').next().unwrap_or(n).to_string()
    }
    fn element(&mut self, depth: usize) -> Result<Element, String> {
        if depth > 64 {
            return Err("nested too deeply".into()); // not translated: tiles.xml parse errors are never shown
        }
        if !self.starts("<") {
            return Err(format!("expected an element at {}", self.i)); // not translated: tiles.xml parse errors are never shown
        }
        self.i += 1;
        let mut e = Element { name: self.name(), ..Default::default() };
        if e.name.is_empty() {
            return Err(format!("an element without a name at {}", self.i)); // not translated: tiles.xml parse errors are never shown
        }
        loop {
            self.skip_ws();
            if self.i >= self.s.len() {
                return Err("unfinished element".into()); // not translated: tiles.xml parse errors are never shown
            }
            if self.starts("/>") {
                self.i += 2;
                return Ok(e);
            }
            if self.starts(">") {
                self.i += 1;
                break;
            }
            let k = self.name();
            if k.is_empty() {
                return Err(format!("unexpected character at {}", self.i)); // not translated: tiles.xml parse errors are never shown
            }
            self.skip_ws();
            let mut v = String::new();
            if self.starts("=") {
                self.i += 1;
                self.skip_ws();
                let q = *self.s.get(self.i).ok_or("unfinished attribute")?; // not translated: tiles.xml parse errors are never shown
                if q != b'"' && q != b'\'' {
                    return Err(format!("unquoted attribute at {}", self.i)); // not translated: tiles.xml parse errors are never shown
                }
                self.i += 1;
                let start = self.i;
                while self.i < self.s.len() && self.s[self.i] != q {
                    self.i += 1;
                }
                v = unescape(&self.src[start..self.i.min(self.s.len())]);
                self.i += 1;
            }
            e.attrs.push((k, v));
        }
        // its content
        loop {
            if self.i >= self.s.len() {
                return Err(format!("<{}> isn't closed", e.name)); // not translated: tiles.xml parse errors are never shown
            }
            if self.starts("</") {
                self.skip_past(">");
                return Ok(e);
            } else if self.starts("<!--") {
                self.skip_past("-->");
            } else if self.starts("<![CDATA[") {
                let start = self.i + 9;
                let end = start + self.src[start..].find("]]>").ok_or("a CDATA section without an end")?;
                self.i = end + 3;
                push_text(&mut e, self.src[start..end].to_string());
            } else if self.starts("<?") || self.starts("<!") {
                self.skip_past(">");
            } else if self.starts("<") {
                let child = self.element(depth + 1)?;
                e.children.push(Node::Element(child));
            } else {
                let start = self.i;
                while self.i < self.s.len() && self.s[self.i] != b'<' {
                    self.i += 1;
                }
                push_text(&mut e, unescape(&self.src[start..self.i]));
            }
        }
    }
}

fn push_text(e: &mut Element, t: String) {
    if let Some(Node::Text(last)) = e.children.last_mut() {
        last.push_str(&t);
    } else {
        e.children.push(Node::Text(t));
    }
}

pub fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(p) = rest.find('&') {
        out.push_str(&rest[..p]);
        rest = &rest[p..];
        let Some(end) = rest.bytes().take(13).position(|b| b == b';') else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let ent = &rest[1..end];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ if ent.starts_with("#x") || ent.starts_with("#X") => u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32),
            _ if ent.starts_with('#') => ent[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_text_is_no_trouble() {
        assert!(parse("<a><![CDATA[éab").is_err());
        assert!(parse("<a><![CDATA[é]]").is_err());
        assert_eq!(parse("<a><![CDATA[]]></a>").unwrap().text(), "");
        let many = "&".repeat(300_000);
        assert_eq!(unescape(&many), many);
        assert_eq!(unescape("&é;&eacute;&#233;&amp;"), "&é;&eacute;é&");
    }

    #[test]
    fn reads_tile_xml() {
        let x = parse(r#"<?xml version="1.0"?><!-- c --><tile><visual branding='name'><binding template="TileMedium">
            <text hint-style="subtitle">Rain &amp; wind &#x263A;</text><text><![CDATA[a <b>]]></text><image src="x.png"/></binding></visual></tile>"#).unwrap();
        assert_eq!(x.name, "tile");
        let b = x.first("visual").unwrap().first("binding").unwrap();
        assert_eq!(b.attr("Template"), Some("TileMedium"));
        let texts: Vec<String> = b.named("text").map(|t| t.text()).collect();
        assert_eq!(texts, vec!["Rain & wind \u{263a}".to_string(), "a <b>".to_string()]);
        assert_eq!(b.first("image").unwrap().attr("src"), Some("x.png"));
        assert_eq!(x.first("visual").unwrap().attr("branding"), Some("name"));
    }

    #[test]
    fn bad_xml_is_an_error() {
        assert!(parse("<tile><visual>").is_err());
        assert!(parse("just text").is_err());
    }
}
