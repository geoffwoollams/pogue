//! What an AppxManifest.xml declares beyond the identity: the file types and protocols an app opens. Comments are
//! dropped first (a manifest may keep a commented-out `<PackageDependency>` or extension, which isn't declared).

/// An XML tag or end tag, with the text that follows it.
struct Tag<'a> {
    local: &'a str,
    attrs: &'a str,
    text: &'a str,
    end: bool,
}

pub fn strip_comments(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(i) = rest.find("<!--") {
        out.push_str(&rest[..i]);
        match rest[i + 4..].find("-->") {
            Some(j) => rest = &rest[i + 4 + j + 3..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

fn tags(xml: &str) -> Vec<Tag<'_>> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(i) = rest.find('<') {
        rest = &rest[i + 1..];
        let Some(close) = rest.find('>') else { break };
        let inner = &rest[..close];
        let after = &rest[close + 1..];
        let text_end = after.find('<').unwrap_or(after.len());
        if !inner.starts_with(['?', '!']) {
            let (end, inner) = match inner.strip_prefix('/') {
                Some(s) => (true, s),
                None => (false, inner),
            };
            let name_end = inner.find(|c: char| c.is_whitespace() || c == '/').unwrap_or(inner.len());
            let name = &inner[..name_end];
            out.push(Tag { local: name.rsplit(':').next().unwrap_or(name), attrs: &inner[name_end..], text: after[..text_end].trim(), end });
        }
        rest = after;
    }
    out
}

fn attr(attrs: &str, name: &str) -> Option<String> {
    let mut rest = attrs;
    while let Some(i) = rest.find(name) {
        let before_ok = rest[..i].chars().last().map(|c| c.is_whitespace()).unwrap_or(true);
        let after = rest[i + name.len()..].trim_start();
        if before_ok {
            if let Some(v) = after.strip_prefix('=') {
                let v = v.trim_start();
                let q = v.chars().next().filter(|c| *c == '"' || *c == '\'')?;
                let body = &v[1..];
                return body.find(q).map(|j| crate::util::xml_unescape(&body[..j]));
            }
        }
        rest = &rest[i + name.len()..];
    }
    None
}

/// A file type association: `<uap:Extension Category="windows.fileTypeAssociation" EntryPoint="App2">`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FileAssoc {
    pub name: String,
    pub display_name: String,
    pub info_tip: String,
    /// Lowercase, with the dot: ".mcpack".
    pub extensions: Vec<String>,
    pub entry_point: Option<String>,
}

pub fn file_associations(xml: &str) -> Vec<FileAssoc> {
    let xml = strip_comments(xml);
    let mut out: Vec<FileAssoc> = Vec::new();
    let mut open = false;
    let mut cur: Option<FileAssoc> = None;
    for t in tags(&xml) {
        match (t.local, t.end) {
            ("Extension", false) => {
                open = attr(t.attrs, "Category").as_deref() == Some("windows.fileTypeAssociation");
                if open {
                    cur = Some(FileAssoc { entry_point: attr(t.attrs, "EntryPoint"), ..Default::default() });
                }
            }
            ("Extension", true) => {
                if let Some(c) = cur.take() {
                    if !c.extensions.is_empty() {
                        out.push(c);
                    }
                }
                open = false;
            }
            ("FileTypeAssociation", false) if open => {
                if let Some(c) = cur.as_mut() {
                    c.name = attr(t.attrs, "Name").unwrap_or_default();
                }
            }
            ("DisplayName", false) if open => {
                if let Some(c) = cur.as_mut() {
                    c.display_name = crate::util::xml_unescape(t.text);
                }
            }
            ("InfoTip", false) if open => {
                if let Some(c) = cur.as_mut() {
                    c.info_tip = crate::util::xml_unescape(t.text);
                }
            }
            ("FileType", false) if open => {
                let e = t.text.trim().to_lowercase();
                if let (Some(c), true) = (cur.as_mut(), e.starts_with('.') && e.len() > 1 && e != ".*") {
                    c.extensions.push(e);
                }
            }
            _ => {}
        }
    }
    out
}

/// The URI schemes an app handles (`<uap:Protocol Name="minecraft">`).
pub fn protocols(xml: &str) -> Vec<String> {
    let xml = strip_comments(xml);
    let mut v: Vec<String> = tags(&xml).into_iter().filter(|t| t.local == "Protocol" && !t.end)
        .filter_map(|t| attr(t.attrs, "Name")).map(|n| n.to_lowercase()).collect();
    v.sort();
    v.dedup();
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    const M: &str = r#"<Package xmlns:uap="x"><!-- <uap:Extension Category="windows.fileTypeAssociation"><uap:FileTypeAssociation Name="ghost"><uap:SupportedFileTypes><uap:FileType>.ghost</uap:FileType></uap:SupportedFileTypes></uap:FileTypeAssociation></uap:Extension> -->
      <Extensions>
        <uap:Extension Category="windows.fileTypeAssociation" EntryPoint="App2">
          <uap:FileTypeAssociation Name="mcpack"><uap:DisplayName>MC &amp; PACK</uap:DisplayName><uap:InfoTip>import</uap:InfoTip>
            <uap:SupportedFileTypes><uap:FileType>.MCPACK</uap:FileType><uap:FileType>.mcp</uap:FileType></uap:SupportedFileTypes>
          </uap:FileTypeAssociation>
        </uap:Extension>
        <uap:Extension Category="windows.protocol"><uap:Protocol Name="Minecraft"><uap:DisplayName>nope</uap:DisplayName></uap:Protocol></uap:Extension>
      </Extensions><Capabilities><Capability Name="internetClient"/><DeviceCapability Name="bluetooth"/></Capabilities></Package>"#;

    #[test]
    fn associations() {
        let a = file_associations(M);
        assert_eq!(a.len(), 1);
        assert_eq!((a[0].name.as_str(), a[0].display_name.as_str(), a[0].entry_point.as_deref()), ("mcpack", "MC & PACK", Some("App2")));
        assert_eq!(a[0].extensions, vec![".mcpack", ".mcp"]);
        assert_eq!(protocols(M), vec!["minecraft"]);
    }
}
