//! What wine-pogue needs on the host, and how to install what is missing on this distribution.
use crate::arch::Arch;
use crate::util;
use std::path::Path;

pub struct Missing {
    pub what: &'static str,
    pub why: &'static str,
    pub required: bool,
    /// Package names per package manager: apt, dnf, pacman, zypper.
    packages: [&'static str; 4],
}

impl Missing {
    /// Without it wine-pogue itself can't be installed: the rest is for games.
    pub fn for_runner(&self) -> bool {
        ["xz-utils", "tar coreutils"].contains(&self.packages[0])
    }

    #[cfg(test)]
    pub fn for_test(what: &'static str, why: &'static str) -> Missing {
        Missing { what, why, required: true, packages: [""; 4] }
    }
}

fn lib_present(name: &str) -> bool {
    let debian = format!("lib/{}-linux-gnu", Arch::HERE.name());
    [&format!("/usr/{debian}"), "/usr/lib64", "/usr/lib", &format!("/{debian}"), "/lib64", "/usr/local/lib"]
        .iter()
        .any(|d| Path::new(d).join(name).exists())
}

pub fn check() -> Vec<Missing> {
    let mut v = Vec::new();
    let mut need = |ok: bool, what, why, required, packages| {
        if !ok {
            v.push(Missing { what, why, required, packages });
        }
    };
    need(util::have("bash"), "bash", t!("reads games' settings files before they start"), true, ["bash", "bash", "bash", "bash"]);
    need(util::have("python3"), "Python 3", t!("wine-pogue's helper reads packages with it"), true, ["python3", "python3", "python", "python3"]);
    need(util::have("curl"), "curl", t!("downloads framework packages"), true, ["curl", "curl", "curl", "curl"]);
    need(util::have("xz"), "xz", t!("unpacks the wine-pogue runners"), true, ["xz-utils", "xz", "xz", "xz"]);
    need(util::have("tar") && util::have("sha256sum"), t!("tar and coreutils"), t!("unpack and check downloads"), true,
         ["tar coreutils", "tar coreutils", "tar coreutils", "tar coreutils"]);
    need(lib_present("libvulkan.so.1"), t!("the Vulkan loader"), t!("games draw with Vulkan (through DXVK and vkd3d-proton)"), true,
         ["libvulkan1", "vulkan-loader", "vulkan-icd-loader", "libvulkan1"]);
    need(util::have("udisksctl") || util::have("fuseiso"), "udisks2", t!("mounts ISO images rather than unpacking them first"), false,
         ["udisks2", "udisks2", "udisks2", "udisks2"]);
    v
}

/// What Android games need besides (android.rs): looked at only when one is added.
pub fn android() -> Vec<Missing> {
    let mut v = Vec::new();
    if !util::have("newuidmap") {
        v.push(Missing { what: "newuidmap", why: "", required: true, packages: ["uidmap", "shadow-utils", "shadow", "shadow"] });
    }
    v
}

/// The command that installs the missing packages here, if the package manager is known.
pub fn install_command(missing: &[Missing]) -> Option<String> {
    let os = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let field = |k: &str| os.lines().find_map(|l| l.strip_prefix(&format!("{k}="))).unwrap_or("").trim_matches('"').to_lowercase();
    let ids = format!("{} {}", field("ID"), field("ID_LIKE"));
    let (i, cmd) = if ids.contains("debian") || ids.contains("ubuntu") {
        (0, "sudo apt install")
    } else if ids.contains("fedora") || ids.contains("rhel") {
        (1, "sudo dnf install")
    } else if ids.contains("arch") {
        (2, "sudo pacman -S --needed")
    } else if ids.contains("suse") {
        (3, "sudo zypper install")
    } else {
        return None;
    };
    let pkgs: Vec<&str> = missing.iter().map(|m| m.packages[i]).collect();
    (!pkgs.is_empty()).then(|| format!("{cmd} {}", pkgs.join(" ")))
}
