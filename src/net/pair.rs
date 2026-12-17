//! Pairing: the first time a Pogue sends to another, the one receiving shows a six-digit code and the sender types it in.
//! Both run SPAKE2 with the code over the encrypted connection, tied to both identity keys and the connection's
//! handshake, then prove to each other they got the same key. Someone in the middle (with keys of their own on
//! each side) gets different keys on each side and can't prove anything; and the exchange gives nothing to guess the
//! code from away from the connection: each wrong guess costs a try, and the receiver allows three.
use hmac::{Hmac, Mac};
use spake2::{Ed25519Group, Identity, Password, Spake2};

/// A new code: six digits.
pub fn new_code() -> String {
    let r = u32::from_le_bytes(super::identity::random::<4>());
    format!("{:06}", r % 1_000_000)
}

/// A code as typed: its digits only ("482 913", "482-913").
pub fn clean(code: &str) -> String {
    code.chars().filter(|c| c.is_ascii_digit()).collect()
}

/// A code as shown: "482 913".
pub fn show(code: &str) -> String {
    if code.len() == 6 { format!("{} {}", &code[..3], &code[3..]) } else { code.to_string() }
}

pub struct Pake {
    state: Spake2<Ed25519Group>,
    sender: bool,
}

/// Start: the first message to send. `sender_key` and `receiver_key` are the two identity keys as this side saw them in
/// the handshake.
pub fn start(code: &str, sender: bool, sender_key: &[u8], receiver_key: &[u8]) -> (Pake, Vec<u8>) {
    let pw = Password::new(clean(code).as_bytes());
    let (a, b) = (Identity::new(sender_key), Identity::new(receiver_key));
    let (state, msg) = if sender { Spake2::<Ed25519Group>::start_a(&pw, &a, &b) } else { Spake2::<Ed25519Group>::start_b(&pw, &a, &b) };
    (Pake { state, sender }, msg)
}

type HmacSha256 = Hmac<sha2::Sha256>;

fn mac(key: &[u8], who: &[u8], hash: &[u8]) -> Vec<u8> {
    let mut m = HmacSha256::new_from_slice(key).expect("any key length");
    m.update(b"pogue-pair/1 ");
    m.update(who);
    m.update(hash);
    m.finalize().into_bytes().to_vec()
}

pub struct Keys {
    key: Vec<u8>,
    sender: bool,
}

impl Pake {
    /// The other side's message: the shared key (still to be confirmed).
    pub fn finish(self, theirs: &[u8]) -> Result<Keys, String> {
        let key = self.state.finish(theirs).map_err(|_| "a pairing message that can't be used".to_string())?;
        Ok(Keys { key, sender: self.sender })
    }
}

impl Keys {
    /// What this side sends to prove it has the key, for the connection with this handshake hash.
    pub fn proof(&self, hash: &[u8]) -> Vec<u8> {
        mac(&self.key, if self.sender { b"sender" } else { b"receiver" }, hash)
    }
    /// Whether the other side's proof is right (compared in constant time).
    pub fn check(&self, hash: &[u8], theirs: &[u8]) -> bool {
        let mut m = HmacSha256::new_from_slice(&self.key).expect("any key length");
        m.update(b"pogue-pair/1 ");
        m.update(if self.sender { b"receiver" } else { b"sender" });
        m.update(hash);
        m.verify_slice(theirs).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(code_a: &str, code_b: &str, key_a_seen_by_b: &[u8]) -> bool {
        let (ka, kb) = ([1u8; 32], [2u8; 32]);
        let hash = [9u8; 32];
        let (pa, ma) = start(code_a, true, &ka, &kb);
        let (pb, mb) = start(code_b, false, key_a_seen_by_b, &kb);
        let (a, b) = (pa.finish(&mb).unwrap(), pb.finish(&ma).unwrap());
        b.check(&hash, &a.proof(&hash)) && a.check(&hash, &b.proof(&hash))
    }

    #[test]
    fn same_code_pairs() {
        assert!(run("482913", "482 913", &[1u8; 32]));
    }

    #[test]
    fn wrong_code_or_other_key_fails() {
        assert!(!run("482913", "482914", &[1u8; 32]));
        // someone in the middle: the receiver saw another sender key
        assert!(!run("482913", "482913", &[3u8; 32]));
    }

    #[test]
    fn codes() {
        for _ in 0..50 {
            let c = new_code();
            assert_eq!(c.len(), 6);
            assert!(c.chars().all(|c| c.is_ascii_digit()));
        }
        assert_eq!(show("482913"), "482 913");
        assert_eq!(clean(" 482-913 "), "482913");
    }
}
