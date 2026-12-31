//! What a notice under the top bar is about. There is one for each subject: a newer one takes the older one's place, and one
//! whose text isn't true any more goes (`Gui::withdraw`).
use super::Banner;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum About {
    /// The job of this title: under way, done or failed.
    Job(String),
    /// A newer version of what games run on, by its name (`update`).
    Update(String),
    /// Starting and playing the game with this play key.
    Game(String),
    /// Saving a game's options, or a console's.
    Options(String),
    /// A file or folder that was opened, chosen or left behind.
    File(PathBuf),
    /// The invite to this lobby.
    Invite(String),
    /// Another computer or player, by name.
    Person(String),
    /// Something of one game or thing that isn't any of these.
    Of(&'static str, String),
    Topic(&'static str),
}

/// All that games run on: its updates have one notice.
pub(super) const GAMES_RUN_ON: &str = "what games run on";

impl About {
    /// `name`: as daily.rs names it, with a version or without.
    pub(super) fn update(name: &str) -> About {
        About::Update(match name {
            n if n.starts_with("wine-") => "wine-pogue".into(),
            n if n.starts_with("Pogue ") => "Pogue".into(),
            n => n.to_string(),
        })
    }
}

/// A new notice, in the place of the one there was about the same (of a job that still runs, that one stays too).
pub(super) fn put(all: &mut Vec<Banner>, new: Banner) {
    let old = |b: &Banner| b.about == new.about && b.job.is_none();
    match all.iter().position(old) {
        Some(at) => {
            let after = all.split_off(at + 1);
            all.extend(after.into_iter().filter(|b| !old(b)));
            all[at] = new;
        }
        None => all.push(new),
    }
}

/// What isn't true any more goes (a running job says so itself).
pub(super) fn withdraw(all: &mut Vec<Banner>, about: &About) {
    all.retain(|b| b.about != *about || b.job.is_some());
}

/// Of the jobs under way (`going`), the ones to have a notice: not those that are shown elsewhere (`shown`), whose
/// notices go, and what was said when the same ended the last time.
pub(super) fn hold_back(all: &mut Vec<Banner>, shown: &[usize], going: Vec<(usize, String)>) -> Vec<(usize, String)> {
    all.retain(|b| b.job.as_ref().is_none_or(|(id, _)| !shown.contains(id)));
    let (held, new): (Vec<_>, Vec<_>) = going.into_iter().partition(|(id, _)| shown.contains(id));
    held.into_iter().for_each(|(_, title)| withdraw(all, &About::Job(title)));
    new
}

/// An update that waits for the player, unless what there is to update is in sight.
pub(super) fn offer(all: &mut Vec<Banner>, in_sight: bool, new: Banner) {
    if !in_sight {
        put(all, new);
    }
}

/// The card shows the updates now (Pogue's own isn't on it).
pub(super) fn updates_shown(all: &mut Vec<Banner>) {
    all.retain(|b| !matches!(&b.about, About::Update(what) if what != "Pogue"));
}

/// Whether a job failed because nothing could be reached: as ureq says it, with the address and the system's own words.
pub(super) fn is_offline(why: &str) -> bool {
    ["Dns Failed", "Connection Failed", "Network Error"].iter().any(|w| why.contains(w))
}
pub(super) fn offline() -> &'static str {
    t!("Where it is downloaded from can't be reached. Is this computer connected to the internet?")
}

/// What a notice says of a job that failed. (All of it is in the job's output.)
pub(super) fn failed(title: &str, e: &str) -> String {
    t!("{title} failed: {e}", title, e = if is_offline(e) { offline() } else { e }).into()
}

#[cfg(test)]
mod tests {
    use super::super::Level;
    use super::*;

    fn note(about: About, text: &str) -> Banner {
        Banner::new(about, Level::Info, text.into(), Vec::new())
    }

    fn running(title: &str, id: usize) -> Banner {
        Banner { job: Some((id, String::new())), ..note(About::Job(title.into()), title) }
    }

    fn texts(all: &[Banner]) -> Vec<&str> {
        all.iter().map(|b| b.text.as_str()).collect()
    }

    #[test]
    fn a_newer_one_takes_the_place_of_the_older() {
        let mut all = Vec::new();
        put(&mut all, note(About::Game("a".into()), "A crashed"));
        put(&mut all, note(About::Topic("clipboard"), "copied one"));
        put(&mut all, note(About::Game("b".into()), "B crashed"));
        put(&mut all, note(About::Topic("clipboard"), "copied two"));
        assert_eq!(texts(&all), ["A crashed", "copied two", "B crashed"]);
        put(&mut all, note(About::Game("a".into()), "A didn't start"));
        assert_eq!(texts(&all), ["A didn't start", "copied two", "B crashed"]);
    }

    #[test]
    fn what_is_not_true_any_more_goes() {
        let mut all = vec![note(About::Game("a".into()), "A crashed"), note(About::Options("a".into()), "not saved")];
        withdraw(&mut all, &About::Game("a".into()));
        assert_eq!(texts(&all), ["not saved"]);
        withdraw(&mut all, &About::Game("a".into()));
        assert_eq!(all.len(), 1);
    }

    #[test]
    fn without_internet_it_is_said_plainly() {
        let said = failed("Getting ready", "couldn't download runtime: download failed: example.com: a.tar.xz: Dns Failed: resolve dns name 'example.com:443': failed to lookup address");
        assert!(said.starts_with("Getting ready failed: ") && said.contains("connected to the internet") && !said.contains("Dns"), "{said}");
        assert_eq!(failed("Getting ready", "the disk is full"), "Getting ready failed: the disk is full");
    }

    #[test]
    fn a_job_begun_again_replaces_how_it_ended() {
        let mut all = vec![note(About::Job("Installing A".into()), "Installing A failed")];
        put(&mut all, running("Installing A", 2));
        assert_eq!(texts(&all), ["Installing A"]);
        // two of the same name run: each has its own
        put(&mut all, running("Installing A", 3));
        assert_eq!(all.len(), 2);
        withdraw(&mut all, &About::Job("Installing A".into()));
        assert_eq!(all.len(), 2);
    }

    #[test]
    fn updates_are_the_same_whatever_their_version() {
        assert_eq!(About::update("wine-11.2-pogue3"), About::update("wine-pogue"));
        assert_eq!(About::update("Pogue 1.0.0"), About::update("Pogue 1.0.1"));
        assert_ne!(About::update("GE-Proton"), About::update("Wine"));
    }
}
