//! Pogue's icon beside the clock, with a menu, and notifications with buttons: both over D-Bus
//! (StatusNotifierItem with its com.canonical.dbusmenu, and org.freedesktop.Notifications). Desktops without a place for
//! such icons (GNOME without its extension) have the notifications only.
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use zbus::blocking::connection::Builder;
use zbus::blocking::{Connection, MessageIterator, Proxy};
use zbus::zvariant::{OwnedValue, Structure, Value};

const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const ITEM_PATH: &str = "/StatusNotifierItem";
const MENU_PATH: &str = "/MenuBar";
const NOTIFICATIONS: &str = "org.freedesktop.Notifications";

/// What the player did there.
#[derive(Debug, Clone, PartialEq)]
pub enum Did {
    Open,
    /// The window with the invites.
    Invites,
    ToggleVisible,
    ToggleDisturb,
    Quit,
    /// A notification's button, or the notification itself: which one it was sent as, and the button.
    Pressed(String, String),
}

/// What the menu shows.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Shown {
    pub visible: bool,
    pub do_not_disturb: bool,
    /// Invites waiting, and an update.
    pub invites: usize,
    pub update: bool,
}

struct State {
    shown: Shown,
    /// Counts up whenever the menu changes.
    revision: u32,
}

type Shared = Arc<Mutex<State>>;

struct Item(Sender<Did>, Shared);
struct Menu(Sender<Did>, Shared);

const OPEN: i32 = 1;
const INVITES: i32 = 2;
const UPDATE: i32 = 3;
const VISIBLE: i32 = 5;
const DISTURB: i32 = 6;
const QUIT: i32 = 8;

/// The icon at some sizes: width, height, and its points as alpha, red, green, blue.
fn icons() -> Vec<(i32, i32, Vec<u8>)> {
    let Some(whole) = image::RgbaImage::from_raw(crate::icon::SIZE, crate::icon::SIZE, crate::icon::rgba()) else { return Vec::new() };
    [22, 32, 48].into_iter().map(|n| {
        let small = image::imageops::resize(&whole, n, n, image::imageops::FilterType::Triangle);
        (n as i32, n as i32, small.pixels().flat_map(|p| [p[3], p[0], p[1], p[2]]).collect())
    }).collect()
}

#[zbus::interface(name = "org.kde.StatusNotifierItem")]
impl Item {
    #[zbus(property)]
    fn category(&self) -> &str { "Communications" }
    #[zbus(property)]
    fn id(&self) -> &str { crate::paths::ID }
    #[zbus(property)]
    fn title(&self) -> &str { crate::paths::NAME }
    #[zbus(property)]
    fn status(&self) -> &str {
        if self.1.lock().unwrap().shown.invites > 0 { "NeedsAttention" } else { "Active" }
    }
    #[zbus(property)]
    fn window_id(&self) -> i32 { 0 }
    #[zbus(property)]
    fn icon_name(&self) -> &str { "" }
    #[zbus(property)]
    fn icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> { icons() }
    #[zbus(property)]
    fn attention_icon_name(&self) -> &str { "" }
    #[zbus(property)]
    fn attention_icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> { icons() }
    #[zbus(property)]
    fn overlay_icon_name(&self) -> &str { "" }
    #[zbus(property)]
    fn tool_tip(&self) -> (String, Vec<(i32, i32, Vec<u8>)>, String, String) {
        (String::new(), Vec::new(), crate::paths::NAME.into(), String::new())
    }
    #[zbus(property)]
    fn item_is_menu(&self) -> bool { false }
    #[zbus(property)]
    fn menu(&self) -> zbus::zvariant::OwnedObjectPath { zbus::zvariant::ObjectPath::from_static_str_unchecked(MENU_PATH).into() }

    fn activate(&self, _x: i32, _y: i32) {
        let _ = self.0.send(Did::Open);
    }
    fn secondary_activate(&self, _x: i32, _y: i32) {
        let _ = self.0.send(Did::Open);
    }
    fn context_menu(&self, _x: i32, _y: i32) {}
    fn scroll(&self, _delta: i32, _orientation: &str) {}
}

type Props = HashMap<String, OwnedValue>;

fn value(v: impl Into<Value<'static>>) -> OwnedValue {
    v.into().try_to_owned().expect("no file descriptors")
}

impl Shown {
    /// The menu's lines in order, with what each looks like.
    fn lines(&self) -> Vec<(i32, Props)> {
        let line = |id: i32, text: &str| (id, Props::from([("label".to_string(), value(text.replace('_', "__")))]));
        let tick = |id: i32, text: &str, on: bool| {
            let (id, mut p) = line(id, text);
            p.insert("toggle-type".into(), value("checkmark"));
            p.insert("toggle-state".into(), value(i32::from(on)));
            (id, p)
        };
        let separator = |id: i32| (id, Props::from([("type".to_string(), value("separator"))]));
        let mut all = vec![line(OPEN, t!("Open Pogue"))];
        if self.invites > 0 {
            all.push(line(INVITES, &tn!(self.invites, "{n} invite is waiting", "{n} invites are waiting")));
        }
        if self.update {
            all.push(line(UPDATE, t!("An update is ready")));
        }
        all.push(separator(4));
        all.push(tick(VISIBLE, t!("Visible to other players"), self.visible));
        all.push(tick(DISTURB, t!("Do not disturb"), self.do_not_disturb));
        all.push(separator(7));
        all.push(line(QUIT, t!("Quit")));
        all
    }
}

#[zbus::interface(name = "com.canonical.dbusmenu")]
impl Menu {
    #[zbus(property)]
    fn version(&self) -> u32 { 3 }
    #[zbus(property)]
    fn status(&self) -> &str { "normal" }
    #[zbus(property)]
    fn text_direction(&self) -> &str { if crate::i18n::current().right_to_left() { "rtl" } else { "ltr" } }
    #[zbus(property)]
    fn icon_theme_path(&self) -> Vec<String> { Vec::new() }

    fn get_layout(&self, parent: i32, _depth: i32, _names: Vec<String>) -> (u32, (i32, Props, Vec<OwnedValue>)) {
        let s = self.1.lock().unwrap();
        let children = if parent != 0 { Vec::new() } else {
            s.shown.lines().into_iter().map(|(id, p)| value(Structure::from((id, p, Vec::<OwnedValue>::new())))).collect()
        };
        (s.revision, (parent, Props::from([("children-display".to_string(), value("submenu"))]), children))
    }
    fn get_group_properties(&self, ids: Vec<i32>, _names: Vec<String>) -> Vec<(i32, Props)> {
        self.1.lock().unwrap().shown.lines().into_iter().filter(|(id, _)| ids.is_empty() || ids.contains(id)).collect()
    }
    fn get_property(&self, id: i32, name: String) -> OwnedValue {
        let all = self.1.lock().unwrap().shown.lines();
        all.into_iter().find(|(i, _)| *i == id).and_then(|(_, mut p)| p.remove(&name)).unwrap_or_else(|| value(""))
    }
    fn event(&self, id: i32, what: &str, _data: Value<'_>, _time: u32) {
        if what != "clicked" {
            return;
        }
        let did = match id {
            OPEN | UPDATE => Did::Open,
            INVITES => Did::Invites,
            VISIBLE => Did::ToggleVisible,
            DISTURB => Did::ToggleDisturb,
            QUIT => Did::Quit,
            _ => return,
        };
        let _ = self.0.send(did);
    }
    fn event_group(&self, events: Vec<(i32, String, OwnedValue, u32)>) -> Vec<i32> {
        for (id, what, _, time) in events {
            self.event(id, &what, Value::from(0i32), time);
        }
        Vec::new()
    }
    fn about_to_show(&self, _id: i32) -> bool { false }
    fn about_to_show_group(&self, _ids: Vec<i32>) -> (Vec<i32>, Vec<i32>) { (Vec::new(), Vec::new()) }
}

/// The icon, for as long as this lives.
pub struct Tray {
    conn: Connection,
    state: Shared,
}

impl Tray {
    /// Put it there. `did` hears what the player does. Err: there is no session bus.
    pub fn new(shown: Shown, did: Sender<Did>) -> Result<Tray, String> {
        let state = Arc::new(Mutex::new(State { shown, revision: 1 }));
        let e = |e: zbus::Error| e.to_string();
        // (the window and what is left without it are one process: GNOME would take the new one's icon away with the old one's, were
        // they called the same)
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |t| t.as_secs());
        let name = format!("org.kde.StatusNotifierItem-{}-{now}", std::process::id());
        let conn = Builder::session().map_err(e)?.serve_at(ITEM_PATH, Item(did.clone(), state.clone())).map_err(e)?
            .serve_at(MENU_PATH, Menu(did, state.clone())).map_err(e)?.name(name.clone()).map_err(e)?.build().map_err(e)?;
        // (again when the panel comes back, or comes later)
        let c = conn.clone();
        std::thread::Builder::new().name("tray".into()).spawn(move || {
            register(&c, &name);
            let rule = zbus::MatchRule::builder().msg_type(zbus::message::Type::Signal).interface("org.freedesktop.DBus")
                .and_then(|r| r.member("NameOwnerChanged")).and_then(|r| r.add_arg(WATCHER)).map(|r| r.build());
            let Ok(all) = rule.and_then(|r| MessageIterator::for_match_rule(r, &c, None)) else { return };
            for m in all.flatten() {
                if m.body().deserialize::<(String, String, String)>().is_ok_and(|(_, _, new)| !new.is_empty()) {
                    register(&c, &name);
                }
            }
        }).map_err(|e| e.to_string())?;
        Ok(Tray { conn, state })
    }

    pub fn show(&self, shown: Shown) {
        let revision = {
            let mut s = self.state.lock().unwrap();
            if s.shown == shown {
                return;
            }
            s.shown = shown;
            s.revision += 1;
            s.revision
        };
        let status = if self.state.lock().unwrap().shown.invites > 0 { "NeedsAttention" } else { "Active" };
        let _ = self.conn.emit_signal(None::<zbus::names::BusName>, MENU_PATH, "com.canonical.dbusmenu", "LayoutUpdated", &(revision, 0i32));
        let _ = self.conn.emit_signal(None::<zbus::names::BusName>, ITEM_PATH, "org.kde.StatusNotifierItem", "NewStatus", &(status,));
    }
}

impl Drop for Tray {
    /// (its thread holds the connection too, and the icon is there as long as that is)
    fn drop(&mut self) {
        let _ = self.conn.clone().close();
    }
}

fn register(conn: &Connection, name: &str) {
    if let Ok(p) = Proxy::new(conn, WATCHER, "/StatusNotifierWatcher", WATCHER) {
        if let Err(e) = p.call_method("RegisterStatusNotifierItem", &(name,)) {
            eprintln!("pogue: no place for the icon: {e}");
        }
    }
}

fn is_shown(conn: &Connection) -> bool {
    Proxy::new(conn, WATCHER, "/StatusNotifierWatcher", WATCHER).and_then(|p| p.get_property::<bool>("IsStatusNotifierHostRegistered")).unwrap_or(false)
}

/// Whether this desktop has a place for the icon.
pub fn has_place() -> bool {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(Connection::session().is_ok_and(|c| is_shown(&c))));
    rx.recv_timeout(std::time::Duration::from_secs(1)).unwrap_or(false)
}

/// Notifications with buttons.
pub struct Notifier {
    todo: Sender<Todo>,
    /// Those asked for that nobody took back yet.
    said: Mutex<HashSet<String>>,
}

enum Todo {
    Say { which: String, title: String, text: String, actions: Vec<String> },
    TakeBack(String),
    /// All that was asked for before is done.
    Told(Sender<()>),
}

impl Notifier {
    pub fn new(did: Sender<Did>) -> Result<Notifier, String> {
        Notifier::on(Connection::session().map_err(|e| e.to_string())?, did)
    }

    fn on(conn: Connection, did: Sender<Did>) -> Result<Notifier, String> {
        let sent: Arc<Mutex<HashMap<u32, String>>> = Default::default();
        let rule = zbus::MatchRule::builder().msg_type(zbus::message::Type::Signal).interface(NOTIFICATIONS).map_err(|e| e.to_string())?.build();
        let all = MessageIterator::for_match_rule(rule, &conn, None).map_err(|e| e.to_string())?;
        let known = sent.clone();
        std::thread::Builder::new().name("notifications".into()).spawn(move || {
            for m in all.flatten() {
                let (header, body) = (m.header(), m.body());
                match header.member().map(|m| m.as_str()) {
                    Some("ActionInvoked") => {
                        let Ok((id, button)) = body.deserialize::<(u32, String)>() else { continue };
                        if let Some(which) = known.lock().unwrap().get(&id).cloned() {
                            let _ = did.send(Did::Pressed(which, button));
                        }
                    }
                    Some("NotificationClosed") => {
                        if let Ok((id, _)) = body.deserialize::<(u32, u32)>() {
                            known.lock().unwrap().remove(&id);
                        }
                    }
                    _ => {}
                }
            }
        }).map_err(|e| e.to_string())?;
        let (todo, all) = std::sync::mpsc::channel();
        // (on a thread of its own: a desktop that doesn't answer holds nothing up)
        std::thread::Builder::new().name("notify".into()).spawn(move || for t in all {
            tell(&conn, &sent, t);
        }).map_err(|e| e.to_string())?;
        Ok(Notifier { todo, said: Default::default() })
    }

    /// Say something, as `which`, with buttons (what comes back, and its text). Clicking it anywhere else is "default". It
    /// takes the place of what was said as `which` before.
    pub fn say(&self, which: &str, title: &str, text: &str, buttons: &[(&str, &str)]) {
        let mut actions = vec!["default".to_string(), t!("Open").to_string()];
        actions.extend(buttons.iter().flat_map(|(key, text)| [key.to_string(), text.to_string()]));
        // (some desktops read the text as HTML)
        let text = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        self.said.lock().unwrap().insert(which.to_string());
        let _ = self.todo.send(Todo::Say { which: which.to_string(), title: title.to_string(), text, actions });
    }

    /// What isn't true any more goes from the screen: all that was said but what `keep` names.
    pub fn keep(&self, keep: impl Fn(&str) -> bool) {
        self.said.lock().unwrap().retain(|which| {
            let stays = keep(which);
            if !stays {
                let _ = self.todo.send(Todo::TakeBack(which.clone()));
            }
            stays
        });
    }

    /// Nothing answers the notifications any more: they go, before this program does.
    pub fn end(&self) {
        self.keep(|_| false);
        let (tx, rx) = std::sync::mpsc::channel();
        if self.todo.send(Todo::Told(tx)).is_ok() {
            let _ = rx.recv_timeout(std::time::Duration::from_millis(500));
        }
    }
}

/// The number the desktop gave what was said as `which`, while it shows.
fn number(sent: &HashMap<u32, String>, which: &str) -> Option<u32> {
    sent.iter().find(|(_, w)| *w == which).map(|(id, _)| *id)
}

fn tell(conn: &Connection, sent: &Mutex<HashMap<u32, String>>, todo: Todo) {
    let desktop = Proxy::new(conn, NOTIFICATIONS, "/org/freedesktop/Notifications", NOTIFICATIONS);
    match todo {
        Todo::Say { which, title, text, actions } => {
            let before = number(&sent.lock().unwrap(), &which).unwrap_or(0);
            let hints: HashMap<&str, Value> = [("desktop-entry", Value::from(crate::selfinstall::APP_ID)), ("urgency", Value::from(1u8))].into();
            let icon = crate::selfinstall::APP_ID;
            let id = desktop.and_then(|p| p.call::<_, _, u32>("Notify", &("Pogue", before, icon, title, text, actions, hints, -1i32))); // not translated: product name
            match id {
                Ok(id) => {
                    let mut sent = sent.lock().unwrap();
                    sent.remove(&before);
                    sent.insert(id, which);
                }
                Err(e) => eprintln!("pogue: no notification: {e}"),
            }
        }
        Todo::Told(tx) => {
            let _ = tx.send(());
        }
        Todo::TakeBack(which) => {
            let id = number(&sent.lock().unwrap(), &which);
            if let (Some(id), Ok(p)) = (id, desktop) {
                sent.lock().unwrap().remove(&id);
                let _ = p.call::<_, _, ()>("CloseNotification", &(id,));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A desktop's notifications: what shows, by number.
    #[derive(Default, Clone)]
    struct Desktop(Arc<Mutex<(u32, Vec<(u32, String)>)>>);

    #[zbus::interface(name = "org.freedesktop.Notifications")]
    impl Desktop {
        #[allow(clippy::too_many_arguments)]
        fn notify(&self, _app: String, replaces: u32, _icon: String, title: String, _text: String, _actions: Vec<String>, _hints: HashMap<String, OwnedValue>, _ms: i32) -> u32 {
            let mut s = self.0.lock().unwrap();
            if let Some(n) = s.1.iter_mut().find(|n| n.0 == replaces) {
                n.1 = title;
                return replaces;
            }
            s.0 += 1;
            let id = s.0;
            s.1.push((id, title));
            id
        }

        fn close_notification(&self, id: u32) {
            self.0.lock().unwrap().1.retain(|n| n.0 != id);
        }
    }

    #[test]
    fn a_newer_notification_replaces_the_older_and_what_is_over_goes() {
        use std::io::BufRead;
        // (a bus of its own: nothing shows on this desktop)
        let Ok(mut bus) = std::process::Command::new("dbus-daemon").args(["--session", "--nofork", "--print-address"]).stdout(std::process::Stdio::piped()).spawn() else {
            eprintln!("left out: no dbus-daemon");
            return;
        };
        let mut address = String::new();
        std::io::BufReader::new(bus.stdout.take().unwrap()).read_line(&mut address).unwrap();
        let desktop = Desktop::default();
        let _shown = Builder::address(address.trim()).unwrap().name(NOTIFICATIONS).unwrap().serve_at("/org/freedesktop/Notifications", desktop.clone()).unwrap().build().unwrap();
        let (tx, _rx) = std::sync::mpsc::channel();
        let n = Notifier::on(Builder::address(address.trim()).unwrap().build().unwrap(), tx).unwrap();
        let titles = || {
            let (tx, rx) = std::sync::mpsc::channel();
            n.todo.send(Todo::Told(tx)).unwrap();
            rx.recv_timeout(std::time::Duration::from_secs(20)).unwrap();
            desktop.0.lock().unwrap().1.iter().map(|n| n.1.clone()).collect::<Vec<_>>()
        };
        n.say("room 1", "Ana invites you", "", &[]);
        n.say("room 2", "Ben invites you", "", &[("no", "Not now")]);
        n.say("room 1", "Ana invites you again", "", &[]);
        assert_eq!(titles(), ["Ana invites you again", "Ben invites you"]);
        n.keep(|which| which == "room 2");
        assert_eq!(titles(), ["Ben invites you"]);
        n.say("room 1", "Ana once more", "", &[]);
        assert_eq!(titles(), ["Ben invites you", "Ana once more"]);
        n.end();
        assert!(desktop.0.lock().unwrap().1.is_empty());
        let _ = bus.kill();
        let _ = bus.wait();
    }
}
