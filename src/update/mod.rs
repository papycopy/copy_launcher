// ============================================================================
// update/mod.rs — vérification des mises à jour GitHub Releases et sélection
//   d'artefacts (.deb, .rpm, .eopkg, .pkg.tar.xz, portable, binaire ELF).
// ============================================================================

mod archive;
mod installer;

use anyhow::{Context, Result};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::process::Command;

pub use archive::{TempUpdateDir, atomic_replace_binary, extract_binary_payload};
pub use installer::{perform_update, spawn_relaunch};

pub const REPO: &str = "papycopy/copy_launcher";
const API_URL: &str = "https://api.github.com/repos/papycopy/copy_launcher/releases/latest";

/// Asset téléchargeable rattaché à une release GitHub.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ReleaseAsset {
    pub name: String,
    pub browser_download_url: String,
    #[serde(default)]
    pub size: u64,
    /// Empreinte fournie par l'API GitHub Releases (ex. `"sha256:..."`).
    #[serde(default)]
    pub digest: Option<String>,
}

/// Informations complètes sur une mise à jour disponible.
#[derive(Debug, Clone)]
pub struct Update {
    pub current: String,
    pub latest: String,
    pub url: String,
    pub notes: String,
    pub published_at: Option<String>,
    pub assets: Vec<ReleaseAsset>,
}

/// Mode d'installation détecté pour l'instance en cours d'exécution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallMode {
    /// Paquet système Debian / Ubuntu / Mint / Zorin (`/usr/bin/copy_launcher`).
    SystemDeb,
    /// Paquet système Fedora / RHEL / openSUSE / Bazzite (`/usr/bin/copy_launcher`).
    SystemRpm,
    /// Paquet système Solus (`/usr/bin/copy_launcher`).
    SystemEopkg,
    /// Paquet système Arch / CachyOS / Manjaro / EndeavourOS (`/usr/bin/copy_launcher`).
    SystemPacman,
    /// Exécutable local ou portable (remplacement atomique sans privilèges root).
    LocalBinary(PathBuf),
}

impl InstallMode {
    /// Description lisible affichée dans la fenêtre de mise à jour.
    pub fn describe(&self) -> String {
        match self {
            InstallMode::SystemDeb => {
                "paquet système Debian / Ubuntu (.deb via authentification Polkit)".to_string()
            }
            InstallMode::SystemRpm => {
                "paquet système Fedora / RHEL / openSUSE (.rpm via authentification Polkit)"
                    .to_string()
            }
            InstallMode::SystemEopkg => {
                "paquet système Solus (.eopkg via authentification Polkit)".to_string()
            }
            InstallMode::SystemPacman => {
                "paquet système Arch / CachyOS (.pkg.tar.xz via authentification Polkit)"
                    .to_string()
            }
            InstallMode::LocalBinary(path) => {
                format!("mise à jour directe du binaire local ({})", path.display())
            }
        }
    }
}

/// Événements envoyés en continu à l'interface GTK pendant la mise à jour.
#[derive(Debug, Clone)]
pub enum UpdateEvent {
    Progress {
        stage: String,
        fraction: Option<f64>,
        detail: String,
    },
    Finished(Result<String, String>),
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    assets: Vec<ReleaseAsset>,
}

/// Analyse le JSON d'une release GitHub et construit un `Update`.
pub fn parse_release_json(raw: &[u8], current: &str) -> Result<Update> {
    let rel: GithubRelease = serde_json::from_slice(raw).context("réponse GitHub illisible")?;
    let latest = rel
        .tag_name
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_string();
    let url = rel
        .html_url
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| format!("https://github.com/{}/releases/latest", REPO));
    let notes = rel
        .body
        .unwrap_or_default()
        .replace("\r\n", "\n")
        .trim()
        .to_string();
    let published_at = rel.published_at.filter(|s| !s.trim().is_empty());
    Ok(Update {
        current: current.to_string(),
        latest,
        url,
        notes,
        published_at,
        assets: rel.assets,
    })
}

/// Récupère les métadonnées complètes de la dernière release publiée sur GitHub.
pub fn fetch_latest(current: &str) -> Result<Update> {
    let out = Command::new("curl")
        .args([
            "-sfL",
            "--max-time",
            "10",
            "-H",
            "Accept: application/vnd.github+json",
            "-A",
            "copy_launcher",
            API_URL,
        ])
        .output()
        .context("curl (vérification de version)")?;
    if !out.status.success() {
        anyhow::bail!(
            "GitHub injoignable (curl : {})",
            out.status.code().unwrap_or(-1)
        );
    }
    parse_release_json(&out.stdout, current)
}

/// Vérifie si une version plus récente que `current` est publiée sur GitHub.
pub fn check(current: &str) -> Result<Option<Update>> {
    let u = fetch_latest(current)?;
    if u.latest.is_empty() || !is_newer(&u.latest, current) {
        return Ok(None);
    }
    Ok(Some(u))
}

/// Compare deux versions « majeure.mineure.patch[-prérelease] » (préfixe « v »
/// toléré, métadonnées `+build` ignorées ; `1.2.0-beta < 1.2.0`).
pub fn is_newer(latest: &str, current: &str) -> bool {
    fn parse_ver(v: &str) -> (Vec<u64>, Option<&str>) {
        let s = v.trim().trim_start_matches(['v', 'V']);
        let without_build = s.split('+').next().unwrap_or("");
        let (core, pre) = match without_build.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (without_build, None),
        };
        let nums = core
            .split('.')
            .map(|p| p.trim().parse::<u64>().unwrap_or(0))
            .collect();
        (nums, pre)
    }

    if latest.trim().is_empty() {
        return false;
    }
    let (a, a_pre) = parse_ver(latest);
    let (b, b_pre) = parse_ver(current);
    let n = a.len().max(b.len());
    for i in 0..n {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return x > y;
        }
    }
    match (a_pre, b_pre) {
        (None, Some(_)) => true,
        (Some(_), None) => false,
        (Some(pa), Some(pb)) => pa > pb,
        (None, None) => false,
    }
}

/// Résout le chemin réel de l'exécutable courant en nettoyant le suffixe Linux
/// `" (deleted)"` que `/proc/self/exe` ajoute après un remplacement sur disque.
pub fn resolve_current_exe() -> Result<PathBuf> {
    let raw = std::env::current_exe().context("binaire courant introuvable")?;
    if raw.exists() {
        return Ok(raw);
    }
    let lossy = raw.to_string_lossy();
    if let Some(stripped) = lossy.strip_suffix(" (deleted)") {
        let clean = PathBuf::from(stripped);
        if clean.exists() {
            return Ok(clean);
        }
    }
    Ok(raw)
}

/// Détecte automatiquement si Copy Launcher est installé via un paquet système
/// (`/usr/bin/copy_launcher`) ou lancé depuis un binaire local / portable.
pub fn detect_install_mode() -> InstallMode {
    let exe = match resolve_current_exe() {
        Ok(p) => p.canonicalize().unwrap_or(p),
        Err(_) => return InstallMode::LocalBinary(PathBuf::from("copy_launcher")),
    };

    if exe == Path::new("/usr/bin/copy_launcher") || exe == Path::new("/bin/copy_launcher") {
        let pm = crate::deps::detect_distro()
            .ok()
            .map(|d| d.effective_package_manager());
        match pm {
            Some(crate::deps::PackageManager::Apt) => return InstallMode::SystemDeb,
            Some(crate::deps::PackageManager::Dnf | crate::deps::PackageManager::Zypper) => {
                return InstallMode::SystemRpm;
            }
            Some(crate::deps::PackageManager::Eopkg) => return InstallMode::SystemEopkg,
            Some(crate::deps::PackageManager::Pacman) => return InstallMode::SystemPacman,
            _ => {
                if crate::deps::have("pacman") {
                    return InstallMode::SystemPacman;
                } else if crate::deps::have("eopkg") {
                    return InstallMode::SystemEopkg;
                } else if crate::deps::have("dnf") || crate::deps::have("zypper") {
                    return InstallMode::SystemRpm;
                } else if crate::deps::have("apt-get") || crate::deps::have("dpkg") {
                    return InstallMode::SystemDeb;
                }
            }
        }
    }

    InstallMode::LocalBinary(exe)
}

/// Sélectionne le `ReleaseAsset` approprié dans `update.assets` selon le mode
/// d'installation, avec repli sur l'URL conventionnelle de `build_pkg.py`.
pub fn select_asset(update: &Update, mode: &InstallMode) -> ReleaseAsset {
    let v = &update.latest;
    let dl_base = format!("https://github.com/{}/releases/download/v{}", REPO, v);

    let find_deb = || -> Option<ReleaseAsset> {
        update
            .assets
            .iter()
            .find(|a| {
                let low = a.name.to_ascii_lowercase();
                low.ends_with(".deb") && (low.contains("amd64") || low.contains("x86_64"))
            })
            .or_else(|| {
                update
                    .assets
                    .iter()
                    .find(|a| a.name.to_ascii_lowercase().ends_with(".deb"))
            })
            .cloned()
    };

    let fallback_deb = || {
        let name = format!("copy_launcher_{v}-1_amd64.deb");
        ReleaseAsset {
            browser_download_url: format!("{dl_base}/{name}"),
            name,
            size: 0,
            digest: None,
        }
    };

    match mode {
        InstallMode::SystemDeb => find_deb().unwrap_or_else(fallback_deb),
        InstallMode::SystemRpm => update
            .assets
            .iter()
            .filter(|a| {
                let low = a.name.to_ascii_lowercase();
                low.ends_with(".rpm") && !low.ends_with(".src.rpm")
            })
            .find(|a| {
                let low = a.name.to_ascii_lowercase();
                low.contains("x86_64") || low.contains("amd64")
            })
            .or_else(|| {
                update.assets.iter().find(|a| {
                    let low = a.name.to_ascii_lowercase();
                    low.ends_with(".rpm") && !low.ends_with(".src.rpm")
                })
            })
            .cloned()
            .unwrap_or_else(|| {
                let name = format!("copy_launcher-{v}-1.x86_64.rpm");
                ReleaseAsset {
                    browser_download_url: format!("{dl_base}/{name}"),
                    name,
                    size: 0,
                    digest: None,
                }
            }),
        InstallMode::SystemEopkg => update
            .assets
            .iter()
            .find(|a| {
                let low = a.name.to_ascii_lowercase();
                low.ends_with(".eopkg") && low.contains("x86_64")
            })
            .or_else(|| {
                update
                    .assets
                    .iter()
                    .find(|a| a.name.to_ascii_lowercase().ends_with(".eopkg"))
            })
            .cloned()
            .unwrap_or_else(|| {
                let name = format!("copy_launcher-{v}-1-1-x86_64.eopkg");
                ReleaseAsset {
                    browser_download_url: format!("{dl_base}/{name}"),
                    name,
                    size: 0,
                    digest: None,
                }
            }),
        InstallMode::SystemPacman => update
            .assets
            .iter()
            .find(|a| {
                let low = a.name.to_ascii_lowercase();
                (low.ends_with(".pkg.tar.xz") || low.ends_with(".pkg.tar.zst"))
                    && low.contains("x86_64")
            })
            .or_else(|| {
                update.assets.iter().find(|a| {
                    let low = a.name.to_ascii_lowercase();
                    low.ends_with(".pkg.tar.xz") || low.ends_with(".pkg.tar.zst")
                })
            })
            .cloned()
            .unwrap_or_else(|| {
                let name = format!("copy_launcher-{v}-1-x86_64.pkg.tar.xz");
                ReleaseAsset {
                    browser_download_url: format!("{dl_base}/{name}"),
                    name,
                    size: 0,
                    digest: None,
                }
            }),
        InstallMode::LocalBinary(_) => update
            .assets
            .iter()
            .find(|a| a.name.to_ascii_lowercase().ends_with("-x86_64"))
            .cloned()
            .or_else(find_deb)
            .or_else(|| {
                update
                    .assets
                    .iter()
                    .find(|a| {
                        let low = a.name.to_ascii_lowercase();
                        low.ends_with(".tar.xz")
                            || low.ends_with(".tar.gz")
                            || low.ends_with(".tgz")
                    })
                    .cloned()
            })
            .unwrap_or_else(fallback_deb),
    }
}

/// Commandes manuelles de secours (affichées dans l'encadré repliable).
pub fn manual_commands(update: &Update) -> [(&'static str, String); 4] {
    let arch = select_asset(update, &InstallMode::SystemPacman);
    let deb = select_asset(update, &InstallMode::SystemDeb);
    let rpm = select_asset(update, &InstallMode::SystemRpm);
    let eopkg = select_asset(update, &InstallMode::SystemEopkg);
    [
        (
            "Arch / CachyOS (pacman)",
            format!(
                "curl -fsSL -O {}\nsudo pacman -U ./{}",
                arch.browser_download_url, arch.name
            ),
        ),
        (
            "Debian / Ubuntu (deb)",
            format!(
                "curl -fsSL -O {}\nsudo apt install ./{}",
                deb.browser_download_url, deb.name
            ),
        ),
        (
            "Fedora / RHEL (rpm)",
            format!("sudo dnf -y install {}", rpm.browser_download_url),
        ),
        (
            "Solus (eopkg)",
            format!("sudo eopkg -y install {}", eopkg.browser_download_url),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_newer_versions_and_prereleases() {
        assert!(is_newer("1.2.0", "1.1.16"));
        assert!(is_newer("v1.2.1", "1.2.0"));
        assert!(is_newer("2.0.0", "v1.99.99"));
        assert!(is_newer("1.1.16.1", "1.1.16"));

        assert!(!is_newer("1.2.0", "1.2.0"));
        assert!(!is_newer("v1.2.0", "1.2.0"));
        assert!(!is_newer("1.1.16", "1.2.0"));
        assert!(!is_newer("", "1.2.0"));

        assert!(is_newer("1.2.0", "1.2.0-beta.1"));
        assert!(!is_newer("1.2.0-beta.1", "1.2.0"));
        assert!(is_newer("1.2.0-beta.2", "1.2.0-beta.1"));
        assert!(is_newer("1.2.0-rc.1", "1.2.0-beta.9"));
        assert!(!is_newer("1.2.0+build42", "1.2.0"));
    }

    #[test]
    fn test_parse_github_release_json_and_null_body() {
        let json = br###"{
            "tag_name": "v1.2.0",
            "html_url": "https://github.com/papycopy/copy_launcher/releases/tag/v1.2.0",
            "published_at": "2026-12-28T10:30:00Z",
            "body": "## Nouveaut\u00e9s\r\n- Mise \u00e0 jour automatique\r\n",
            "assets": [
                {
                    "name": "copy_launcher_1.2.0-1_amd64.deb",
                    "browser_download_url": "https://example.invalid/bin.deb",
                    "size": 1548200
                }
            ]
        }"###;

        let u = parse_release_json(json, "1.1.16").expect("JSON GitHub valide");
        assert_eq!((u.current.as_str(), u.latest.as_str()), ("1.1.16", "1.2.0"));
        assert!(u.notes.contains("Mise à jour automatique") && !u.notes.contains('\r'));
        assert_eq!(u.assets.len(), 1);

        let null_json = br#"{"tag_name": "v1.2.1", "html_url": null, "body": null}"#;
        let u2 = parse_release_json(null_json, "1.2.0").expect("body null toléré");
        assert_eq!(u2.latest, "1.2.1");
        assert!(u2.notes.is_empty());
    }

    #[test]
    fn test_select_asset_matches_all_five_modes_and_fallbacks() {
        let u = Update {
            current: "1.1.16".into(),
            latest: "1.2.0".into(),
            url: "https://github.com/papycopy/copy_launcher/releases/tag/v1.2.0".into(),
            notes: String::new(),
            published_at: None,
            assets: vec![
                ReleaseAsset {
                    name: "copy_launcher-1.2.0-1.src.rpm".into(),
                    browser_download_url: "https://example.invalid/src.rpm".into(),
                    size: 500,
                    digest: None,
                },
                ReleaseAsset {
                    name: "copy_launcher-1.2.0-1.x86_64.rpm".into(),
                    browser_download_url: "https://example.invalid/bin.rpm".into(),
                    size: 1600,
                    digest: None,
                },
                ReleaseAsset {
                    name: "copy_launcher_1.2.0-1_amd64.deb".into(),
                    browser_download_url: "https://example.invalid/bin.deb".into(),
                    size: 1500,
                    digest: None,
                },
                ReleaseAsset {
                    name: "copy_launcher-1.2.0-1-1-x86_64.eopkg".into(),
                    browser_download_url: "https://example.invalid/bin.eopkg".into(),
                    size: 1550,
                    digest: None,
                },
                ReleaseAsset {
                    name: "copy_launcher-1.2.0-1-x86_64.pkg.tar.xz".into(),
                    browser_download_url: "https://example.invalid/bin.pkg.tar.xz".into(),
                    size: 1490,
                    digest: None,
                },
                ReleaseAsset {
                    name: "copy_launcher-1.2.0-x86_64".into(),
                    browser_download_url: "https://example.invalid/bin-elf".into(),
                    size: 1480,
                    digest: None,
                },
            ],
        };

        assert_eq!(
            select_asset(&u, &InstallMode::SystemDeb).name,
            "copy_launcher_1.2.0-1_amd64.deb"
        );
        assert_eq!(
            select_asset(&u, &InstallMode::SystemRpm).name,
            "copy_launcher-1.2.0-1.x86_64.rpm"
        );
        assert_eq!(
            select_asset(&u, &InstallMode::SystemEopkg).name,
            "copy_launcher-1.2.0-1-1-x86_64.eopkg"
        );
        assert_eq!(
            select_asset(&u, &InstallMode::SystemPacman).name,
            "copy_launcher-1.2.0-1-x86_64.pkg.tar.xz"
        );
        assert_eq!(
            select_asset(
                &u,
                &InstallMode::LocalBinary(PathBuf::from("/tmp/copy_launcher"))
            )
            .name,
            "copy_launcher-1.2.0-x86_64"
        );

        let empty = Update {
            assets: Vec::new(),
            ..u
        };
        assert_eq!(
            select_asset(&empty, &InstallMode::SystemPacman).name,
            "copy_launcher-1.2.0-1-x86_64.pkg.tar.xz"
        );
        assert_eq!(manual_commands(&empty).len(), 4);
    }
}
