//! The kind of computer this Pogue was built for. There is a Pogue and a wine-pogue runner for each, never mixed: what is
//! in a release, in a runner's lib/wine and on another computer's Pogue is told apart by it. The DLLs games themselves
//! come with are another matter: the ARM64 runner plays x86 and x64 games too.
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Arch {
    X86_64,
    Aarch64,
}

impl Arch {
    pub const ALL: [Arch; 2] = [Arch::X86_64, Arch::Aarch64];
    /// This Pogue's.
    pub const HERE: Arch = if cfg!(target_arch = "aarch64") { Arch::Aarch64 } else { Arch::X86_64 };

    /// As `uname -m` says it, and Wine's folders and the releases' files are named.
    pub const fn name(self) -> &'static str {
        match self {
            Arch::X86_64 => "x86_64",
            Arch::Aarch64 => "aarch64",
        }
    }
    /// For the player.
    pub const fn label(self) -> &'static str {
        match self {
            Arch::X86_64 => "x86-64",
            Arch::Aarch64 => "ARM64",
        }
    }
    /// Another computer's, as its Pogue says it: one that says nothing is from before there was one for ARM64.
    pub fn of_peer(name: &str) -> Option<Arch> {
        if name.is_empty() { Some(Arch::X86_64) } else { Arch::ALL.into_iter().find(|a| a.name() == name) }
    }
    /// Which one a Linux program is for, by its ELF header.
    pub fn of_program(file: &Path) -> Option<Arch> {
        use std::io::Read;
        let mut head = [0u8; 20];
        std::fs::File::open(file).ok()?.read_exact(&mut head).ok()?;
        match (head.starts_with(b"\x7fELF\x02\x01"), u16::from_le_bytes([head[18], head[19]])) {
            (true, 62) => Some(Arch::X86_64),
            (true, 183) => Some(Arch::Aarch64),
            _ => None,
        }
    }
    /// The one a Wine (its bin/, lib/ and share/ in `tree`) is for, when it is for one only.
    pub fn of_wine(tree: &Path) -> Option<Arch> {
        let mut has = Arch::ALL.into_iter().filter(|a| tree.join("lib/wine").join(format!("{}-unix", a.name())).is_dir());
        has.next().filter(|_| has.next().is_none())
    }
    /// This Pogue can run that Wine (one that can't be told is taken to be right).
    pub fn runs_wine(self, tree: &Path) -> bool {
        Arch::of_wine(tree).is_none_or(|a| a == self)
    }
    /// The folder of lib/wine with its 64-bit Windows DLLs.
    pub fn windows_dir(self) -> String {
        format!("{}-windows", self.name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn told_apart() {
        assert_eq!(Arch::HERE.name(), std::env::consts::ARCH);
        assert_eq!(Arch::of_program(&std::env::current_exe().unwrap()), Some(Arch::HERE));
        assert_eq!((Arch::of_peer(""), Arch::of_peer("aarch64"), Arch::of_peer("riscv64")), (Some(Arch::X86_64), Some(Arch::Aarch64), None));
        let dir = std::env::temp_dir().join(format!("pogue-arch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("start.sh"), "#!/bin/bash\necho a script of more than twenty bytes\n").unwrap();
        assert_eq!((Arch::of_program(&dir.join("start.sh")), Arch::of_program(&dir.join("none"))), (None, None));
        assert!(Arch::ALL.into_iter().all(|a| a.runs_wine(&dir)));
        for a in Arch::ALL {
            let tree = dir.join(a.name());
            std::fs::create_dir_all(tree.join("lib/wine").join(format!("{}-unix", a.name()))).unwrap();
            assert_eq!(Arch::of_wine(&tree), Some(a));
            assert_eq!(Arch::ALL.map(|p| p.runs_wine(&tree)), Arch::ALL.map(|p| p == a));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
