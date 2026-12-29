//! This Pogue's network identity (a Curve25519 key pair, made once and kept in ~/.config/pogue/network/identity.key,
//! readable by the player only), and the other Pogues it trusts: those paired once with "Always trust this computer"
//! ticked (trusted.json), which send without a pairing code from then on.
use crate::{paths, util};
use serde::{Deserialize, Serialize};
use sha2::Digest;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::PathBuf;

pub const KEY_LEN: usize = 32;

#[derive(Clone)]
pub struct Identity {
    pub private: [u8; KEY_LEN],
    pub public: [u8; KEY_LEN],
}

fn dir() -> PathBuf {
    paths::gui_config().join("network")
}

impl Identity {
    /// The key pair, made the first time.
    pub fn load() -> Result<Identity, String> {
        Self::load_from(&dir())
    }

    pub fn load_from(dir: &std::path::Path) -> Result<Identity, String> {
        let file = dir.join("identity.key");
        // (only when there is none: the computers that trust this one know it by its key)
        let there = std::fs::read(&file);
        if let Some(e) = there.as_ref().err().filter(|e| e.kind() != std::io::ErrorKind::NotFound) {
            return Err(format!("{}: {e}", file.display()));
        }
        if let Ok(b) = there {
            if b.len() == 2 * KEY_LEN {
                let mut id = Identity { private: [0; KEY_LEN], public: [0; KEY_LEN] };
                id.private.copy_from_slice(&b[..KEY_LEN]);
                id.public.copy_from_slice(&b[KEY_LEN..]);
                return Ok(id);
            }
        }
        let id = Self::for_now()?;
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        let tmp = file.with_extension("new");
        let _ = std::fs::remove_file(&tmp);
        {
            use std::io::Write;
            let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)
                .map_err(|e| format!("{}: {e}", tmp.display()))?;
            f.write_all(&id.private).and_then(|_| f.write_all(&id.public)).and_then(|_| f.sync_all())
                .map_err(|e| format!("{}: {e}", tmp.display()))?;
        }
        std::fs::rename(&tmp, &file).map_err(|e| format!("{}: {e}", file.display()))?;
        Ok(id)
    }

    /// A key pair that is kept nowhere: for what isn't about who this is.
    pub fn for_now() -> Result<Identity, String> {
        let kp = snow::Builder::new(super::wire::NOISE.parse().map_err(|e| format!("{e:?}"))?)
            .generate_keypair().map_err(|e| t!("Couldn't make this Pogue's key: {error}", error = e))?;
        let mut id = Identity { private: [0; KEY_LEN], public: [0; KEY_LEN] };
        id.private.copy_from_slice(&kp.private);
        id.public.copy_from_slice(&kp.public);
        Ok(id)
    }

    pub fn fingerprint(&self) -> String {
        fingerprint(&self.public)
    }
}

/// A key's fingerprint: the first 16 bytes of its SHA-256, in hex (what discovery announces and trust is kept by).
pub fn fingerprint(public: &[u8]) -> String {
    hex(&sha2::Sha256::digest(public)[..16])
}

/// A fingerprint as people read it: "3F2A-91C0-7B44".
pub fn short(fingerprint: &str) -> String {
    let up = fingerprint.to_uppercase();
    let s: Vec<&str> = [&up.get(0..4), &up.get(4..8), &up.get(8..12)].iter().filter_map(|x| **x).collect();
    s.join("-")
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 || s.len() > 2 * super::proto::ICON_BYTES {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

/// Another Pogue this one trusts.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Trusted {
    /// Its public key, in hex.
    pub key: String,
    /// Its computer name when it was paired.
    pub name: String,
    /// When (seconds since 1970).
    pub since: u64,
}

fn trusted_file() -> PathBuf {
    dir().join("trusted.json")
}

pub fn trusted() -> Vec<Trusted> {
    std::fs::read(trusted_file()).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
}

pub fn is_trusted(public: &[u8]) -> bool {
    let k = hex(public);
    trusted().iter().any(|t| t.key == k)
}

pub fn trust(public: &[u8], name: &str) {
    let k = hex(public);
    let mut list = trusted();
    list.retain(|t| t.key != k);
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    list.push(Trusted { key: k, name: super::clean_name(name), since });
    save(&list);
}

pub fn untrust(key: &str) {
    let mut list = trusted();
    list.retain(|t| t.key != key);
    save(&list);
}

fn save(list: &[Trusted]) {
    let _ = std::fs::create_dir_all(dir());
    if let Ok(d) = serde_json::to_vec_pretty(list) {
        let _ = util::write_atomic(&trusted_file(), &d);
        let _ = std::fs::set_permissions(trusted_file(), std::fs::Permissions::from_mode(0o600));
    }
}

/// Random bytes from the system.
pub fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).expect("the system's random numbers");
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_kept() {
        let tmp = std::env::temp_dir().join(format!("pogue-id-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let a = Identity::load_from(&tmp).unwrap();
        let b = Identity::load_from(&tmp).unwrap();
        assert_eq!(a.public, b.public);
        assert_eq!(std::fs::metadata(tmp.join("identity.key")).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(a.fingerprint().len(), 32);
        assert_eq!(short("3f2a91c07b44aaaa"), "3F2A-91C0-7B44");
        assert_eq!(unhex(&hex(&[1, 2, 255])).unwrap(), vec![1, 2, 255]);
        assert!(unhex("zz").is_none());
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
