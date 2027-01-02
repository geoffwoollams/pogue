//! What an AppxManifest.xml declares beyond the identity: the file types and protocols an app opens. Comments are
//! dropped first (a manifest may keep a commented-out `<PackageDependency>` or extension, which isn't declared).

/// An XML tag or end tag, with the text that follows it.
struct Tag<'a> {
    /// With its prefix: "rescap:Capability".
    name: &'a str,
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
            out.push(Tag { name, local: name.rsplit(':').next().unwrap_or(name), attrs: &inner[name_end..], text: after[..text_end].trim(), end });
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

/// What a manifest says the package is: its processor, the Windows it was made for, and its languages.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Declared {
    pub architecture: Option<String>,
    /// "Windows.Universal 10.0.10240.0", or for Windows 8.x the oldest version it runs on.
    pub made_for: Vec<String>,
    pub languages: Vec<String>,
}

pub fn declared(xml: &str) -> Declared {
    let xml = strip_comments(xml);
    let mut d = Declared::default();
    for t in tags(&xml) {
        match (t.local, t.end) {
            ("Identity", false) => d.architecture = attr(t.attrs, "ProcessorArchitecture"),
            ("TargetDeviceFamily", false) => {
                if let Some(name) = attr(t.attrs, "Name") {
                    d.made_for.push(match attr(t.attrs, "MinVersion") { Some(v) => format!("{name} {v}"), None => name });
                }
            }
            ("OSMinVersion", false) if !t.text.is_empty() => d.made_for.push(format!("Windows {}", t.text)),
            // (a build of several languages names "x-generate" until it is built)
            ("Resource", false) => d.languages.extend(attr(t.attrs, "Language").filter(|l| l != "x-generate")),
            _ => {}
        }
    }
    d.languages.dedup();
    d
}

/// Something an app's manifest says it may do: a capability or an extension, in words for people.
#[derive(Debug, Clone, PartialEq)]
pub struct Permission {
    /// The manifest's own name ("internetClient", "windows.backgroundTasks").
    pub name: String,
    pub what: String,
    /// A restricted capability (rescap:), which Windows only grants apps the Store has allowed.
    pub restricted: bool,
}

/// What a capability lets an app do, or None for a name not known here (shown as it is).
fn capability_words(name: &str) -> Option<&'static str> {
    Some(match name {
        "internetClient" => n!("Use the internet"),
        "internetClientServer" => n!("Use the internet, and accept connections from it"),
        "privateNetworkClientServer" => n!("Connect to and accept connections from your home or work network"),
        "codeGeneration" => n!("Generate code as it runs (a script engine or emulator)"),
        "allJoyn" => n!("Find and use AllJoyn devices on the network"),
        "picturesLibrary" => n!("Read and change your Pictures"),
        "videosLibrary" => n!("Read and change your Videos"),
        "musicLibrary" => n!("Read and change your Music"),
        "documentsLibrary" => n!("Read and change your Documents"),
        "removableStorage" => n!("Read and change files on USB drives and memory cards"),
        "objects3D" => n!("Read and change your 3D Objects"),
        "enterpriseAuthentication" => n!("Sign in to work networks with your Windows account"),
        "sharedUserCertificates" => n!("Use the certificates and smart cards on this PC"),
        "userAccountInformation" => n!("See your name and account picture"),
        "appointments" => n!("Read and change your calendar"),
        "contacts" => n!("Read and change your contacts"),
        "phoneCall" => n!("Make phone calls"),
        "phoneCallHistoryPublic" => n!("Read your call history"),
        "blockedChatMessages" => n!("Read blocked text messages"),
        "chat" => n!("Read and send text messages"),
        "voipCall" => n!("Make internet voice and video calls"),
        "recordedCallsFolder" => n!("Read recorded calls"),
        "remoteSystem" => n!("Find and use your other devices"),
        "spatialPerception" => n!("See the space around a mixed reality headset"),
        "backgroundMediaPlayback" => n!("Keep playing sound in the background"),
        "userNotificationListener" => n!("Read your notifications"),
        "graphicsCapture" => n!("Capture what is on the screen"),
        "gameList" => n!("See which games are installed"),
        "globalMediaControl" => n!("Control other apps' media playback"),
        "lowLevelDevices" => n!("Use low-level hardware (GPIO, I2C, SPI)"),
        "systemManagement" => n!("Manage the system (shut down, change the time)"),
        "inputInjectionBrokered" => n!("Send keyboard, mouse and touch input to other apps"),
        // devices
        "webcam" => n!("Use the camera"),
        "microphone" => n!("Use the microphone"),
        "location" => n!("Know where you are"),
        "proximity" => n!("Talk to nearby devices (NFC, Wi-Fi Direct)"),
        "bluetooth" => n!("Use Bluetooth devices"),
        "bluetooth.genericAttributeProfile" => n!("Use Bluetooth LE devices"),
        "bluetooth.rfcomm" => n!("Use Bluetooth serial devices"),
        "humaninterfacedevice" => n!("Use game controllers and other input devices directly (HID)"),
        "usb" => n!("Use USB devices directly"),
        "serialcommunication" => n!("Use serial ports"),
        "pointOfService" => n!("Use barcode scanners, receipt printers and card readers"),
        "gazeInput" => n!("Use eye tracking"),
        "wiFiControl" => n!("Control Wi-Fi"),
        "radios" => n!("Turn radios (Wi-Fi, Bluetooth) on and off"),
        "activity" => n!("Know how you are moving (walking, driving)"),
        "lowLevel" => n!("Use low-level hardware"),
        "sensors.custom" => n!("Use custom sensors"),
        "optical" | "Optical" => n!("Use CD, DVD and Blu-ray drives"),
        "appLicensing" => n!("Check its Store licence"),
        // restricted (rescap)
        "runFullTrust" => n!("Run as an ordinary desktop program, with everything your account can do"),
        "broadFileSystemAccess" => n!("Read and change all your files"),
        "allowElevation" => n!("Ask to run as administrator"),
        "unvirtualizedResources" => n!("Write outside its own folders and registry keys"),
        "packageManagement" => n!("Install and remove other apps"),
        "packageQuery" => n!("See which apps are installed"),
        "appDiagnostics" => n!("See other apps' processes and memory"),
        "confirmAppClose" => n!("Ask before it is closed"),
        "extendedExecutionUnconstrained" => n!("Keep running in the background without limits"),
        "extendedBackgroundTaskTime" => n!("Run long background tasks"),
        "expandedResources" => n!("Have more memory and processor time when in front (game mode)"),
        "xboxAccessoryManagement" => n!("Manage Xbox accessories"),
        "previewStore" => n!("Make purchases in the Store"),
        "previewUiComposition" => n!("Use preview window effects"),
        "inputForegroundObservation" => n!("See keyboard input while in front"),
        "inputObservation" => n!("See all keyboard and mouse input"),
        "inputSuppression" => n!("Keep keyboard and mouse input from reaching other apps"),
        "cortanaSpeechAccessory" => n!("Use Cortana speech"),
        "localSystemServices" => n!("Install services that run as the system"),
        "protectedApp" => n!("Protect its content from capture"),
        "customInstallActions" => n!("Run its own steps when installed"),
        "developmentModeNetwork" => n!("Use network shares in development mode"),
        "userDataSystem" => n!("Read every account's personal data"),
        "teamEditionExperience" => n!("Use Surface Hub features"),
        "screenDuplication" => n!("Copy the screen to another device"),
        "smbios" => n!("Read the PC's hardware details (SMBIOS)"),
        "cellularDeviceIdentity" => n!("Read the phone's identity"),
        "deviceUnlock" => n!("Unlock the device for development"),
        "liveIdService" => n!("Sign in to Microsoft accounts"),
        "xboxLiveAccounts" => n!("Sign in to Xbox Live accounts"),
        "gameBarServices" => n!("Use the Game Bar"),
        "accessoryManager" => n!("Manage accessories"),
        "packagedServices" => n!("Install background services"),
        "modifiableApp" => n!("Let its files be modded"),
        "allowElevationIfInstalledBy" => n!("Run as administrator when installed by an administrator"),
        _ => return None,
    })
}

/// What an extension category lets an app do; None for those not worth a line (file types and links are listed apart).
fn extension_words(category: &str) -> Option<&'static str> {
    Some(match category {
        "windows.fileTypeAssociation" | "windows.protocol" => return None,
        "windows.backgroundTasks" => n!("Run tasks in the background"),
        "windows.startupTask" => n!("Start when you sign in"),
        "windows.fullTrustProcess" => n!("Start an ordinary desktop program beside it"),
        "windows.appExecutionAlias" => n!("Be started by name from a command line"),
        "windows.appService" => n!("Offer services to other apps"),
        "windows.shareTarget" => n!("Receive things shared from other apps"),
        "windows.updateTask" => n!("Run a task when it is updated"),
        "windows.toastNotificationActivation" => n!("Show notifications you can act on"),
        "windows.comServer" | "windows.comInterface" => n!("Offer COM objects to other programs"),
        "windows.firewallRules" => n!("Open ports in the firewall"),
        "windows.loaderSearchPathOverride" => n!("Load DLLs from its own folders first"),
        "windows.mutablePackageDirectories" => n!("Keep a folder that can be modded"),
        "windows.service" => n!("Install a Windows service"),
        "windows.lockScreenCall" => n!("Show calls on the lock screen"),
        "windows.autoPlayContent" | "windows.autoPlayDevice" => n!("Offer itself when a drive or device is plugged in"),
        "windows.dialProtocol" => n!("Be started from another device (DIAL)"),
        "windows.gameExplorer" => n!("Register in the Games folder"),
        "windows.gameBarServices" => n!("Add to the Game Bar"),
        "windows.printTaskSettings" => n!("Show its own printer settings"),
        "windows.webAccountProvider" => n!("Provide web sign-in to other apps"),
        "windows.search" => n!("Answer Windows searches"),
        "windows.cameraSettings" => n!("Show its own camera settings"),
        "windows.fileOpenPicker" | "windows.fileSavePicker" => n!("Offer its files in other apps' open and save dialogs"),
        "windows.cachedFileUpdater" => n!("Keep other apps' copies of its files up to date"),
        "windows.contactPicker" => n!("Offer contacts to other apps"),
        "windows.lockScreen" => n!("Show on the lock screen"),
        "windows.appUriHandler" => n!("Open web links to its website"),
        "windows.publisherCacheFolders" => n!("Share a folder with its publisher's other apps"),
        "windows.desktopAppMigration" => n!("Replace a desktop program's shortcuts"),
        "windows.installedLocationVirtualization" => n!("Write over its own installed files (as copies)"),
        "windows.mediaPlayback" => n!("Play media in another process"),
        "windows.loopbackAccessRules" => n!("Talk to other apps over this PC's own network (loopback)"),
        "windows.appExtension" => n!("Add to other apps, or let other apps add to it"),
        _ => return None,
    })
}

/// Everything an app's manifest says it may do: its capabilities, the file types and links it opens, its extensions.
pub fn permissions(xml: &str) -> Vec<Permission> {
    let xml = strip_comments(xml);
    let mut out: Vec<Permission> = Vec::new();
    let mut push = |p: Permission| if !out.iter().any(|o| o.name == p.name) { out.push(p) };
    let mut in_caps = false;
    let mut extensions: Vec<(String, String)> = Vec::new();
    for t in tags(&xml) {
        match (t.local, t.end) {
            ("Capabilities", e) => in_caps = !e,
            ("Capability" | "DeviceCapability" | "CustomCapability", false) if in_caps => {
                let Some(name) = attr(t.attrs, "Name") else { continue };
                // the tag's prefix (rescap:Capability) marks a restricted one
                let restricted = t.name.starts_with("rescap:");
                // a device interface class by its GUID: a kind of device Windows names no capability for
                let guid = name.len() == 36 && name.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
                let what = match capability_words(&name) {
                    Some(w) => crate::i18n::tr(w).to_string(),
                    None if guid => t!("Use a particular kind of device").into(),
                    None => name.clone(),
                };
                push(Permission { name, what, restricted });
            }
            ("Extension", false) => {
                if let Some(c) = attr(t.attrs, "Category") {
                    if let Some(w) = extension_words(&c) {
                        extensions.push((c, crate::i18n::tr(w).to_string()));
                    }
                }
            }
            _ => {}
        }
    }
    let types: Vec<String> = file_associations(&xml).into_iter().flat_map(|f| f.extensions).collect();
    if !types.is_empty() {
        push(Permission { name: "windows.fileTypeAssociation".into(), what: t!("Open {types} files", types = types.join(", ")), restricted: false });
    }
    let links = protocols(&xml);
    if !links.is_empty() {
        let l: Vec<String> = links.iter().map(|p| format!("{p}:")).collect();
        push(Permission { name: "windows.protocol".into(), what: t!("Open {links} links", links = l.join(", ")), restricted: false });
    }
    for (name, what) in extensions {
        push(Permission { name, what, restricted: false });
    }
    out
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

    #[test]
    fn permission_list() {
        let m = M.replace("<Capabilities>", "<Capabilities><rescap:Capability Name=\"runFullTrust\"/><uap:Capability Name=\"oddOne\"/>")
            .replace("</Extensions>", "<desktop:Extension Category=\"windows.fullTrustProcess\"/></Extensions>");
        let p = permissions(&m);
        let names: Vec<&str> = p.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["runFullTrust", "oddOne", "internetClient", "bluetooth", "windows.fileTypeAssociation", "windows.protocol", "windows.fullTrustProcess"]);
        assert!(p[0].restricted && !p[1].restricted);
        assert_eq!(p[1].what, "oddOne");
        assert_eq!(p[4].what, "Open .mcpack, .mcp files");
        assert_eq!(p[5].what, "Open minecraft: links");
    }
}

#[cfg(test)]
mod declared_tests {
    use super::*;

    #[test]
    fn a_manifest_says_what_it_was_made_for() {
        let xml = r#"<Package><Identity Name="A" ProcessorArchitecture="x64"/><!-- <Resource Language="fr"/> -->
            <Dependencies><TargetDeviceFamily Name="Windows.Universal" MinVersion="10.0.10240.0"/></Dependencies>
            <Resources><Resource Language="en-us"/><Resource uap:Scale="200"/><Resource Language="de-de"/></Resources></Package>"#;
        assert_eq!(declared(xml), Declared { architecture: Some("x64".into()), made_for: vec!["Windows.Universal 10.0.10240.0".into()],
                                             languages: vec!["en-us".into(), "de-de".into()] });
        let old = "<Package><Prerequisites><OSMinVersion>6.3</OSMinVersion></Prerequisites></Package>";
        assert_eq!(declared(old).made_for, ["Windows 6.3"]);
    }
}
