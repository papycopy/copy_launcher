// ============================================================================
// deps.rs — détection distribution + séparation stricte Runtime vs Build
//   Installation sécurisée via pkexec / sudo SANS invocation de shell `sh -c`.
// ============================================================================

use anyhow::{Context, Result};
use std::process::Command;

/// Distribution détectée depuis `/etc/os-release`.
#[derive(Debug, Clone, PartialEq)]
pub struct Distro {
    pub id: String,
    pub id_like: String,
    pub pretty: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageManager {
    Pacman, // Arch / CachyOS / Manjaro / EndeavourOS / SteamOS
    Apt,    // Debian / Ubuntu / Mint / Zorin / Pop!_OS
    Dnf,    // Fedora / RHEL / Bazzite / Nobara
    Zypper, // openSUSE
    Apk,    // Alpine
    Eopkg,  // Solus
}

impl PackageManager {
    pub fn name(&self) -> &'static str {
        match self {
            PackageManager::Pacman => "pacman",
            PackageManager::Apt => "apt",
            PackageManager::Dnf => "dnf",
            PackageManager::Zypper => "zypper",
            PackageManager::Apk => "apk",
            PackageManager::Eopkg => "eopkg",
        }
    }

    pub fn install_cmd(&self) -> &'static str {
        match self {
            PackageManager::Pacman => "pacman -S --needed",
            PackageManager::Apt => "apt-get install -y",
            PackageManager::Dnf => "dnf install -y",
            PackageManager::Zypper => "zypper --non-interactive install",
            PackageManager::Apk => "apk add",
            PackageManager::Eopkg => "eopkg -y install",
        }
    }

    /// Construit le couple `(exécutable, arguments)` sans aucun interpréteur shell.
    pub fn build_install_argv(&self, pkgs: &[String]) -> (&'static str, Vec<String>) {
        let mut args: Vec<String> = match self {
            PackageManager::Pacman => vec!["-S".into(), "--needed".into(), "--noconfirm".into()],
            PackageManager::Apt => vec!["install".into(), "-y".into()],
            PackageManager::Dnf => vec!["install".into(), "-y".into()],
            PackageManager::Zypper => vec!["--non-interactive".into(), "install".into()],
            PackageManager::Apk => vec!["add".into()],
            PackageManager::Eopkg => vec!["-y".into(), "install".into()],
        };
        args.extend(pkgs.iter().cloned());
        let bin = match self {
            PackageManager::Pacman => "pacman",
            PackageManager::Apt => "apt-get",
            PackageManager::Dnf => "dnf",
            PackageManager::Zypper => "zypper",
            PackageManager::Apk => "apk",
            PackageManager::Eopkg => "eopkg",
        };
        (bin, args)
    }
}

impl Distro {
    pub fn package_manager(&self) -> PackageManager {
        let match_token = |tok: &str| -> Option<PackageManager> {
            match tok {
                "arch" | "cachyos" | "manjaro" | "endeavouros" | "steamos" => {
                    Some(PackageManager::Pacman)
                }
                "debian" | "ubuntu" | "linuxmint" | "pop" | "kali" | "zorin" => {
                    Some(PackageManager::Apt)
                }
                "fedora" | "rhel" | "rocky" | "alma" | "bazzite" | "nobara" => {
                    Some(PackageManager::Dnf)
                }
                "opensuse" | "opensuse-tumbleweed" | "opensuse-leap" | "suse" | "sles" => {
                    Some(PackageManager::Zypper)
                }
                "alpine" => Some(PackageManager::Apk),
                "solus" => Some(PackageManager::Eopkg),
                _ => None,
            }
        };
        if let Some(pm) = match_token(self.id.as_str()) {
            return pm;
        }
        for like in self.id_like.split_whitespace() {
            if let Some(pm) = match_token(like) {
                return pm;
            }
        }
        PackageManager::Apt
    }

    /// Fallback sur le gestionnaire de paquets réellement installé sur l'hôte.
    pub fn effective_package_manager(&self) -> PackageManager {
        match self.package_manager() {
            PackageManager::Apt => {
                if have("dnf") {
                    PackageManager::Dnf
                } else if have("pacman") {
                    PackageManager::Pacman
                } else if have("zypper") {
                    PackageManager::Zypper
                } else if have("eopkg") {
                    PackageManager::Eopkg
                } else {
                    PackageManager::Apt
                }
            }
            pm => pm,
        }
    }
}

/// Paquets strictement requis pour l'UTILISATEUR FINAL (runtime jeux + téléchargements).
/// N'impose ni compilateur C (`gcc`/`base-devel`) ni en-têtes `-dev` ni Rust !
pub fn runtime_packages(pm: &PackageManager) -> Vec<&'static str> {
    match pm {
        PackageManager::Pacman => vec!["wine", "gtk4", "unzip", "curl", "7zip"],
        PackageManager::Apt => vec!["wine", "libgtk-4-1", "unzip", "curl", "ca-certificates"],
        PackageManager::Dnf => vec!["wine", "gtk4", "unzip", "curl"],
        PackageManager::Zypper => vec!["wine", "libgtk-4-1", "unzip", "curl"],
        PackageManager::Apk => vec!["wine", "gtk4.0", "unzip", "curl"],
        PackageManager::Eopkg => vec!["wine", "libgtk-4", "unzip", "curl"],
    }
}

/// Paquets destinés uniquement aux développeurs compilant Copy Launcher depuis les sources.
pub fn build_packages(pm: &PackageManager) -> Vec<&'static str> {
    match pm {
        PackageManager::Pacman => vec!["base-devel", "rust"],
        PackageManager::Apt => vec![
            "libgtk-4-dev",
            "build-essential",
            "pkg-config",
            "rustc",
            "cargo",
        ],
        PackageManager::Dnf => vec![
            "gtk4-devel",
            "gcc",
            "make",
            "pkgconf-pkg-config",
            "rust",
            "cargo",
        ],
        PackageManager::Zypper => vec!["gtk4-devel", "gcc", "make", "pkg-config", "rust", "cargo"],
        PackageManager::Apk => vec!["gtk4.0-dev", "build-base", "pkgconf", "rust", "cargo"],
        PackageManager::Eopkg => vec!["libgtk-4-devel", "gcc", "make", "pkg-config", "rust"],
    }
}

pub fn parse_os_release(os: &str) -> Distro {
    let mut id = String::new();
    let mut id_like = String::new();
    let mut pretty = String::new();
    for line in os.lines() {
        if let Some(v) = line.strip_prefix("ID=") {
            id = v.trim().trim_matches('"').to_lowercase();
        } else if let Some(v) = line.strip_prefix("ID_LIKE=") {
            id_like = v.trim().trim_matches('"').to_lowercase();
        } else if let Some(v) = line.strip_prefix("PRETTY_NAME=") {
            pretty = v.trim().trim_matches('"').to_string();
        }
    }
    Distro {
        id,
        id_like,
        pretty,
    }
}

pub fn detect_distro() -> Result<Distro> {
    let os = std::fs::read_to_string("/etc/os-release").context("lecture de /etc/os-release")?;
    Ok(parse_os_release(&os))
}

fn is_executable_file(p: &std::path::Path) -> bool {
    let Ok(md) = p.metadata() else { return false };
    if !md.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        md.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Vérifie la présence d'un exécutable dans le `PATH` (ou `~/.cargo/bin`) sans sous-shell.
pub fn have(cmd: &str) -> bool {
    if cmd.is_empty() {
        return false;
    }
    if cmd.contains('/') {
        return is_executable_file(std::path::Path::new(cmd));
    }
    if let Ok(path) = std::env::var("PATH") {
        for dir in path.split(':') {
            if !dir.is_empty() && is_executable_file(&std::path::Path::new(dir).join(cmd)) {
                return true;
            }
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let cargo_bin = std::path::Path::new(&home).join(".cargo/bin").join(cmd);
        if is_executable_file(&cargo_bin) {
            return true;
        }
    }
    false
}

/// Vérifie si un paquet système est déjà installé selon le gestionnaire de paquets.
fn is_package_installed(pm: &PackageManager, pkg: &str) -> bool {
    match pm {
        PackageManager::Apt => Command::new("dpkg-query")
            .args(["-W", "-f=${Status}", pkg])
            .output()
            .map(|o| {
                o.status.success()
                    && String::from_utf8_lossy(&o.stdout).contains("install ok installed")
            })
            .unwrap_or(false),
        PackageManager::Pacman => {
            Command::new("pacman")
                .args(["-Qi", pkg])
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
                || Command::new("pacman")
                    .args(["-Qg", pkg])
                    .output()
                    .map(|o| o.status.success())
                    .unwrap_or(false)
        }
        PackageManager::Dnf | PackageManager::Zypper => Command::new("rpm")
            .args(["-q", pkg])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false),
        PackageManager::Apk => Command::new("apk")
            .args(["info", "-e", pkg])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false),
        PackageManager::Eopkg => Command::new("eopkg")
            .args(["list-installed"])
            .output()
            .map(|o| {
                o.status.success()
                    && String::from_utf8_lossy(&o.stdout)
                        .lines()
                        .any(|l| l.split_whitespace().next() == Some(pkg))
            })
            .unwrap_or_else(|_| have(pkg)),
    }
}

/// Rapport complet des dépendances (runtime utilisateur + outils gaming optionnels + build dev).
#[derive(Debug, Default)]
pub struct DepReport {
    pub distro: Option<Distro>,
    pub pm: Option<PackageManager>,
    pub missing_runtime: Vec<String>,
    pub optional_gaming: Vec<(String, bool)>,
    pub missing_build: Vec<String>,
}

impl DepReport {
    pub fn render(&self) -> String {
        let mut s = String::new();
        if let Some(d) = &self.distro {
            s.push_str(&format!("Distribution : {} ({})\n", d.pretty, d.id));
        }
        if let Some(p) = self.pm {
            s.push_str(&format!("Gestionnaire : {}\n\n", p.name()));
        }
        s.push_str("--- Runtime (jeux & téléchargements) ---\n");
        if self.missing_runtime.is_empty() {
            s.push_str("  ✓ complet (Proton/Wine, curl, unzip)\n");
        } else {
            for m in &self.missing_runtime {
                s.push_str(&format!("  ✗ manquant : {}\n", m));
            }
        }
        s.push_str("--- Écosystème Gaming Linux (optionnel) ---\n");
        for (tool, ok) in &self.optional_gaming {
            s.push_str(&format!("  {} {}\n", if *ok { "✓" } else { "○" }, tool));
        }
        s.push_str("--- Compilation depuis les sources (développeur) ---\n");
        if self.missing_build.is_empty() {
            s.push_str("  ✓ complet (rustc, cargo, gcc)\n");
        } else {
            for m in &self.missing_build {
                s.push_str(&format!("  ○ non installé : {}\n", m));
            }
            if let Some(ref p) = self.pm {
                s.push_str(&format!(
                    "  astuce dev : sudo {} {}\n",
                    p.install_cmd(),
                    build_packages(p).join(" ")
                ));
            }
        }
        s
    }
}

pub fn check_all() -> DepReport {
    let distro = detect_distro().ok();
    let pm = distro.as_ref().map(|d| d.effective_package_manager());
    let mut missing_runtime = Vec::new();

    if crate::prefix::find_proton().is_none() && crate::prefix::find_wine().is_none() {
        if have("steam") {
            missing_runtime.push("proton (à activer dans Steam) ou wine".into());
        } else {
            missing_runtime.push("proton (Steam) ou wine".into());
        }
    }
    if !have("curl") {
        missing_runtime.push("curl".into());
    }
    if !have("unzip") {
        missing_runtime.push("unzip".into());
    }

    let optional_gaming = vec![
        (
            "umu-run (Steam Linux Runtime unifié)".into(),
            have("umu-run"),
        ),
        (
            "mangohud (overlay FPS / frametime)".into(),
            have("mangohud"),
        ),
        (
            "gamemoderun (optimisation gouverneur CPU)".into(),
            have("gamemoderun"),
        ),
        (
            "7z / bsdtar (archives de modules open-source)".into(),
            have("7z") || have("bsdtar"),
        ),
    ];

    let mut missing_build = Vec::new();
    if !have("rustc") {
        missing_build.push("rustc".into());
    }
    if !have("cargo") {
        missing_build.push("cargo".into());
    }
    if !have("gcc") {
        missing_build.push("gcc".into());
    }

    DepReport {
        distro,
        pm,
        missing_runtime,
        optional_gaming,
        missing_build,
    }
}

/// Paquets RUNTIME manquants pour exécuter les jeux et récupérer les métadonnées.
pub fn missing_packages(d: &Distro) -> Vec<String> {
    let pm = d.effective_package_manager();
    runtime_packages(&pm)
        .into_iter()
        .map(str::to_string)
        .filter(|p| {
            if p == "wine" && crate::prefix::find_proton().is_some() {
                return false;
            }
            if p == "7zip" && (have("7z") || have("7za") || have("bsdtar")) {
                return false;
            }
            !is_package_installed(&pm, p) && !have(p)
        })
        .collect()
}

fn is_valid_pkg_token(pkg: &str) -> bool {
    !pkg.is_empty()
        && !pkg.starts_with('-')
        && pkg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'+' | b'_' | b'-'))
}

/// Installation privilégiée (`pkexec` hors TTY, `sudo` en terminal) exécutant
/// directement le gestionnaire de paquets avec un tableau d'arguments typés (aucun `sh -c`).
pub fn install_packages(d: &Distro, pkgs: &[String]) -> Result<()> {
    use std::io::IsTerminal;
    if pkgs.is_empty() {
        return Ok(());
    }
    for p in pkgs {
        if !is_valid_pkg_token(p) {
            anyhow::bail!("nom de paquet système invalide refusé : « {p} »");
        }
    }

    let pm = d.effective_package_manager();
    let (pm_bin, pm_args) = pm.build_install_argv(pkgs);
    let interactive_tty = std::io::stdin().is_terminal();

    let tools: [&str; 2] = if interactive_tty {
        ["sudo", "pkexec"]
    } else {
        ["pkexec", "sudo"]
    };

    for tool in tools {
        if !have(tool) {
            continue;
        }
        if tool == "sudo" && !interactive_tty {
            let st = Command::new("sudo")
                .arg("-n")
                .arg(pm_bin)
                .args(&pm_args)
                .status()
                .context("installation sudo -n")?;
            if st.success() {
                return Ok(());
            }
            continue;
        }
        let st = Command::new(tool)
            .arg(pm_bin)
            .args(&pm_args)
            .status()
            .with_context(|| format!("installation via {tool} {pm_bin}"))?;
        if st.success() {
            return Ok(());
        }
        anyhow::bail!(
            "l'installation via {} {} a échoué (code {})",
            tool,
            pm_bin,
            st.code().unwrap_or(-1)
        );
    }
    anyhow::bail!(
        "ni pkexec ni sudo utilisable — exécutez dans un terminal : sudo {} {}",
        pm.install_cmd(),
        pkgs.join(" ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_various_os_release_distros_and_maps_package_managers() {
        let cachy =
            parse_os_release("ID=cachyos\nID_LIKE=\"arch\"\nPRETTY_NAME=\"CachyOS Linux\"\n");
        assert_eq!(cachy.package_manager(), PackageManager::Pacman);

        let bazzite = parse_os_release("ID=bazzite\nID_LIKE=\"fedora\"\nPRETTY_NAME=\"Bazzite\"\n");
        assert_eq!(bazzite.package_manager(), PackageManager::Dnf);

        let zorin =
            parse_os_release("ID=zorin\nID_LIKE=\"ubuntu debian\"\nPRETTY_NAME=\"Zorin OS 17\"\n");
        assert_eq!(zorin.package_manager(), PackageManager::Apt);

        let solus = parse_os_release("ID=solus\nPRETTY_NAME=\"Solus\"\n");
        assert_eq!(solus.package_manager(), PackageManager::Eopkg);
    }

    #[test]
    fn runtime_packages_exclude_compilers_and_validate_tokens() {
        for pm in [
            PackageManager::Pacman,
            PackageManager::Apt,
            PackageManager::Dnf,
            PackageManager::Zypper,
            PackageManager::Apk,
            PackageManager::Eopkg,
        ] {
            let rt = runtime_packages(&pm);
            assert!(!rt.contains(&"gcc") && !rt.contains(&"rustc") && !rt.contains(&"base-devel"));
            let (bin, argv) = pm.build_install_argv(&["curl".into(), "unzip".into()]);
            assert!(!bin.is_empty() && argv.contains(&"curl".to_string()));
        }
        assert!(is_valid_pkg_token("libgtk-4-1"));
        assert!(is_valid_pkg_token("gtk+4.0"));
        assert!(!is_valid_pkg_token("--evil-flag"));
        assert!(!is_valid_pkg_token("curl; rm -rf /"));
    }
}
