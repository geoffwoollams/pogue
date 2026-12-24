//! STAND-IN until the protocol crate has `events`.
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "what", rename_all = "snake_case")]
pub enum What {
    Launched { game: String, kind: String, with: Vec<String> },
    Ended { game: String, kind: String, secs: u64 },
    Crashed { game: String, kind: String },
    NotStarted { game: String, kind: String },
    Invited { to: Vec<String>, game: String },
    Accepted { from: String, game: String },
    Declined { from: String, game: String },
    Expired { from: String, game: String },
    Withdrawn { to: Vec<String>, game: String },
    LobbyOpened { game: String },
    LobbyClosed { game: String },
    Joined { host: String, game: String },
    Left { host: String, game: String },
    Removed { who: String, game: String },
    SendingGame { to: String, game: String },
    GameSent { to: String, game: String },
    GameNotSent { to: String, game: String },
    Renamed { from: String, to: String, by_desk: bool },
    Paused,
    Resumed,
    Started,
    Stopped,
    WrongCode,
    OwnerIn,
    OwnerOut,
}

pub fn keep(_: &Path, _: What) -> Result<(), String> {
    Ok(())
}
pub fn player(_: &Path, _: &str) -> Result<(), String> {
    Ok(())
}
