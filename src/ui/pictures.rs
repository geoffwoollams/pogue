//! The games' pictures as textures. They are read and decoded away from the window's thread, by a few threads that end when
//! nothing is left to do. Only the texture is kept, and of those not seen for longest, no more than a certain amount.
use eframe::egui::{self, load, TextureHandle, TextureOptions};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

/// Textures are let go of from this many bytes on, down to three quarters of it.
const MOST: usize = 384 << 20;
/// How many pictures are read at once.
const THREADS: usize = 3;

type Key = (String, TextureOptions);

enum State {
    /// Being read, for the one who asked with this number.
    Loading(u64),
    Ready(TextureHandle),
    Failed(String),
}

struct Entry {
    state: State,
    /// The pass it was last asked for in.
    seen: u64,
}

struct Job {
    key: Key,
    number: u64,
    /// The widest and highest the graphics card takes.
    side: usize,
}

#[derive(Default)]
struct Inner {
    all: HashMap<Key, Entry>,
    /// The last one is read first: it was asked for last, so it is what is on the screen.
    todo: Vec<Job>,
    threads: usize,
    asked: u64,
}

#[derive(Default, Clone)]
pub struct Pictures(Arc<Mutex<Inner>>);

fn read(path: &str, side: usize) -> Result<egui::ColorImage, String> {
    let data = std::fs::read(path).map_err(|e| e.to_string())?;
    let mut img = image::load_from_memory(&data).map_err(|e| e.to_string())?;
    drop(data);
    if img.width() as usize > side || img.height() as usize > side {
        img = img.thumbnail(side as u32, side as u32);
    }
    let img = img.into_rgba8();
    Ok(egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw()))
}

impl Pictures {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn work(&self, ctx: &egui::Context) {
        loop {
            let job = {
                let mut all = self.lock();
                let Some(job) = all.todo.pop() else {
                    all.threads -= 1;
                    return;
                };
                let pass = ctx.cumulative_pass_nr();
                match all.all.get(&job.key) {
                    // forgotten, or asked for again since
                    Some(Entry { state: State::Loading(n), seen }) if *n == job.number => {
                        // scrolled past: read when it comes back
                        if seen + 2 < pass {
                            all.all.remove(&job.key);
                            continue;
                        }
                    }
                    _ => continue,
                }
                job
            };
            let path = job.key.0.strip_prefix("file://").unwrap_or(&job.key.0);
            // (a decoder that gives up on a damaged file must not take the thread with it)
            let got = std::panic::catch_unwind(|| read(path, job.side)).unwrap_or_else(|_| Err("damaged".into()));
            let state = match got {
                Ok(img) => State::Ready(ctx.load_texture(&job.key.0, img, job.key.1)),
                Err(e) => State::Failed(e),
            };
            if let Some(e) = self.lock().all.get_mut(&job.key).filter(|e| matches!(e.state, State::Loading(n) if n == job.number)) {
                e.state = state;
            }
            ctx.request_repaint();
        }
    }

    /// Lets go of what was seen longest ago once there is more than `most` bytes, never of what is on the screen.
    fn trim(&self, pass: u64, most: usize) {
        let mut all = self.lock();
        let size = |e: &Entry| if let State::Ready(t) = &e.state { t.byte_size() } else { 0 };
        let mut total: usize = all.all.values().map(size).sum();
        if total <= most {
            return;
        }
        let mut old: Vec<(u64, usize, Key)> = all.all.iter().filter(|(_, e)| e.seen + 2 < pass && size(e) > 0)
            .map(|(k, e)| (e.seen, size(e), k.clone())).collect();
        old.sort_by_key(|o| o.0);
        for (_, bytes, key) in old {
            if total <= most / 4 * 3 {
                break;
            }
            all.all.remove(&key);
            total -= bytes;
        }
    }

    /// After a pass.
    pub fn tidy(&self, ctx: &egui::Context) {
        self.trim(ctx.cumulative_pass_nr(), MOST);
    }
}

impl load::TextureLoader for Pictures {
    fn id(&self) -> &str {
        egui::generate_loader_id!(Pictures)
    }

    fn load(&self, ctx: &egui::Context, uri: &str, options: TextureOptions, _: load::SizeHint) -> load::TextureLoadResult {
        if !uri.starts_with("file://") {
            return Err(load::LoadError::NotSupported);
        }
        let (seen, side) = (ctx.cumulative_pass_nr(), ctx.input(|i| i.max_texture_side));
        let mut all = self.lock();
        let key = (uri.to_string(), options);
        if let Some(e) = all.all.get_mut(&key) {
            e.seen = seen;
            return match &e.state {
                State::Loading(_) => Ok(load::TexturePoll::Pending { size: None }),
                State::Ready(t) => Ok(load::TexturePoll::Ready { texture: load::SizedTexture::from_handle(t) }),
                State::Failed(e) => Err(load::LoadError::Loading(e.clone())),
            };
        }
        all.asked += 1;
        let number = all.asked;
        all.all.insert(key.clone(), Entry { state: State::Loading(number), seen });
        all.todo.push(Job { key, number, side });
        if all.threads < THREADS {
            all.threads += 1;
            drop(all);
            let (me, ctx) = (self.clone(), ctx.clone());
            std::thread::spawn(move || me.work(&ctx));
        }
        Ok(load::TexturePoll::Pending { size: None })
    }

    fn forget(&self, uri: &str) {
        self.lock().all.retain(|(u, _), _| u != uri);
    }

    fn forget_all(&self) {
        self.lock().all.clear();
    }

    fn byte_size(&self) -> usize {
        self.lock().all.values().map(|e| if let State::Ready(t) = &e.state { t.byte_size() } else { 0 }).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::load::{TextureLoader, TexturePoll};

    fn wait(p: &Pictures, ctx: &egui::Context, uri: &str) -> Result<egui::Vec2, String> {
        for _ in 0..500 {
            match p.load(ctx, uri, TextureOptions::LINEAR, Default::default()) {
                Ok(TexturePoll::Ready { texture }) => return Ok(texture.size),
                Ok(TexturePoll::Pending { .. }) => std::thread::sleep(std::time::Duration::from_millis(10)),
                Err(e) => return Err(e.to_string()),
            }
        }
        panic!("{uri} never came");
    }

    #[test]
    fn pictures_come_and_go() {
        let dir = std::env::temp_dir().join(format!("pogue-pictures-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let uri = |n: &str, w: u32, h: u32| {
            let f = dir.join(n);
            image::RgbaImage::new(w, h).save(&f).unwrap();
            super::super::file_uri(&f)
        };
        let (a, b, wide) = (uri("a.png", 64, 32), uri("b.png", 64, 32), uri("wide.png", 3072, 30));
        std::fs::write(dir.join("bad.png"), b"\x89PNG\r\n\x1a\nnothing").unwrap();
        let (p, ctx) = (Pictures::default(), egui::Context::default());
        let pass = |side| { let _ = ctx.run(egui::RawInput { max_texture_side: Some(side), ..Default::default() }, |_| {}); };
        pass(1024);
        assert_eq!(wait(&p, &ctx, &a).unwrap(), egui::vec2(64.0, 32.0));
        // more than the graphics card takes: smaller, not the end of Pogue
        assert_eq!(wait(&p, &ctx, &wide).unwrap(), egui::vec2(1024.0, 10.0));
        assert!(wait(&p, &ctx, &super::super::file_uri(&dir.join("bad.png"))).is_err());
        assert!(wait(&p, &ctx, &super::super::file_uri(&dir.join("none.png"))).is_err());
        assert!(matches!(p.load(&ctx, "bytes://x", TextureOptions::LINEAR, Default::default()), Err(load::LoadError::NotSupported)));
        for _ in 0..4 {
            pass(1024);
        }
        wait(&p, &ctx, &b).unwrap();
        // the one seen longest ago goes, what is on the screen stays
        let one = 64 * 32 * 4;
        assert_eq!(p.byte_size(), 2 * one + 1024 * 10 * 4);
        p.trim(ctx.cumulative_pass_nr(), one);
        assert_eq!(p.byte_size(), one);
        assert_eq!(p.lock().all.iter().filter(|(_, e)| matches!(e.state, State::Ready(_))).map(|(k, _)| k.0.clone()).collect::<Vec<_>>(), [b.clone()]);
        // replaced under the same name
        image::RgbaImage::new(16, 16).save(dir.join("b.png")).unwrap();
        p.forget(&b);
        assert_eq!(wait(&p, &ctx, &b).unwrap(), egui::vec2(16.0, 16.0));
        p.forget_all();
        assert_eq!(p.byte_size(), 0);
        let _ = std::fs::remove_dir_all(dir);
    }
}
