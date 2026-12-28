// ============================================================================
// update/mod.rs — gestion des canaux `Main` (stable) et `Testing` (pré-versions),
//   comparaison SemVer 2.0.0 complète et sélection d'artefacts multi-distros.
// ============================================================================

mod archive;
mod installer;

use anyhow::{Context, Result};
use serde::Deserialize;
use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::process::Command;

pub use archive::{TempUpdateDir, atomic_replace_binary, extract_binary_payload};
pub use installer::{perform_update, spawn_relaunch};

use crate::config::UpdateChannel;

pub const REPO: &str = "papycopy/copy_launcher";
const LATEST_API_URL: &str = "https://api.github.com/repos/papycopy/copy_launcher/releases/latest";
const LIST_API_URL: &str =
    "https://api.github.com/repos/papycopy/copy_launcher/releases?per_page=25";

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

/// Informations complètes sur une release publiée sur GitHub.
#[derive(Debug, Clone)]
pub struct Update {
    pub current: String,
    pub latest: String,
    pub url: String,
    pub notes: String,
    pub published_at: Option<String>,
    pub prerelease: bool,
    pub assets: Vec<ReleaseAsset>,
}

/// Vue comparative simultanée des deux canaux GitHub Releases (`Main` et `Testing`).
#[derive(Debug, Clone)]
pub struct ChannelsOverview {
    pub current: String,
    pub main_latest: Option<Update>,
    pub testing_latest: Option<Update>,
}

impl ChannelsOverview {
    /// Release cible correspondant au canal choisi.
    pub fn target_for_channel(&self, channel: UpdateChannel) -> Option<&Update> {
        match channel {
            UpdateChannel::Main => self.main_latest.as_ref(),
            UpdateChannel::Testing => match (&self.testing_latest, &self.main_latest) {
                (Some(t), Some(m)) => {
                    if compare_versions(&m.latest, &t.latest) == Ordering::Greater {
                        Some(m)
                    } else {
                        Some(t)
                    }
                }
                (Some(t), None) => Some(t),
                (None, _) => None,
            },
        }
    }

    /// Retourne `Some(Update)` si une action d'installation est pertinente :
    /// - une mise à niveau (`target > current`) est toujours proposée ;
    /// - un retour arrière (`target < current`) n'est proposé que lorsque l'utilisateur
    ///   bascule vers `Main (Stable)` depuis une pré-version `Testing` plus récente.
    pub fn candidate_for_channel(
        &self,
        channel: UpdateChannel,
        allow_channel_switch: bool,
    ) -> Option<Update> {
        let target = self.target_for_channel(channel)?;
        if target.latest.is_empty() {
            return None;
        }
        match compare_versions(&target.latest, &self.current) {
            Ordering::Greater => Some(target.clone()),
            Ordering::Less
                if channel == UpdateChannel::Main
                    && (allow_channel_switch || self.current.contains('-')) =>
            {
                Some(target.clone())
            }
            _ => None,
        }
    }

    /// Résumé comparatif lisible en français entre la version installée et le canal choisi.
    pub fn comparison_verdict(&self, channel: UpdateChannel) -> String {
        let Some(target) = self.target_for_channel(channel) else {
            return match channel {
                UpdateChannel::Main => {
                    "Aucune release stable (Main) n'est publiée sur GitHub.".to_string()
                }
                UpdateChannel::Testing => {
                    "Aucune pré-version (Testing) n'est encore publiée sur GitHub.".to_string()
                }
            };
        };
        match compare_versions(&target.latest, &self.current) {
            Ordering::Equal => format!(
                "✓ Vous utilisez déjà la dernière version du canal {} (v{}).",
                channel.label(),
                self.current
            ),
            Ordering::Greater => format!(
                "⬆ Nouvelle version disponible sur {} : v{} > installée v{}.",
                channel.label(),
                target.latest,
                self.current
            ),
            Ordering::Less if channel == UpdateChannel::Main => format!(
                "↩ Bascule vers {} : retour possible vers v{} (version installée : v{}).",
                channel.label(),
                target.latest,
                self.current
            ),
            Ordering::Less => format!(
                "✓ Votre version installée (v{}) est plus récente que la dernière pré-version GitHub (v{}).",
                self.current, target.latest
            ),
        }
    }
}

/// Mode d'installation détecté pour l'instance en cours d'exécution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallMode {
    SystemDeb,
    SystemRpm,
    SystemEopkg,
    SystemPacman,
    LocalBinary(PathBuf),
}

impl InstallMode {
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
    prerelease: bool,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<ReleaseAsset>,
}

fn github_release_to_update(rel: GithubRelease, current: &str) -> Update {
    let latest = rel
        .tag_name
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_string();
    let is_pre = rel.prerelease || latest.contains('-');
    let url = rel
        .html_url
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| format!("https://github.com/{}/releases", REPO));
    let notes = rel
        .body
        .unwrap_or_default()
        .replace("\r\n", "\n")
        .trim()
        .to_string();
    let published_at = rel.published_at.filter(|s| !s.trim().is_empty());
    Update {
        current: current.to_string(),
        latest,
        url,
        notes,
        published_at,
        prerelease: is_pre,
        assets: rel.assets,
    }
}

/// Analyse le JSON d'une release unique GitHub et construit un `Update`.
pub fn parse_release_json(raw: &[u8], current: &str) -> Result<Update> {
    let rel: GithubRelease = serde_json::from_slice(raw).context("réponse GitHub illisible")?;
    Ok(github_release_to_update(rel, current))
}

/// Analyse la liste JSON des releases GitHub (`/releases`) et extrait la meilleure
/// version stable (`Main`) ainsi que la meilleure pré-version (`Testing`).
pub fn parse_releases_list_json(raw: &[u8], current: &str) -> Result<ChannelsOverview> {
    let list: Vec<GithubRelease> =
        serde_json::from_slice(raw).context("liste des releases GitHub illisible")?;
    let mut main_latest: Option<Update> = None;
    let mut testing_latest: Option<Update> = None;

    for rel in list {
        if rel.draft {
            continue;
        }
        let u = github_release_to_update(rel, current);
        if u.latest.is_empty() {
            continue;
        }
        if u.prerelease {
            let replace = testing_latest
                .as_ref()
                .is_none_or(|prev| compare_versions(&u.latest, &prev.latest) == Ordering::Greater);
            if replace {
                testing_latest = Some(u);
            }
        } else {
            let replace = main_latest
                .as_ref()
                .is_none_or(|prev| compare_versions(&u.latest, &prev.latest) == Ordering::Greater);
            if replace {
                main_latest = Some(u);
            }
        }
    }

    Ok(ChannelsOverview {
        current: current.to_string(),
        main_latest,
        testing_latest,
    })
}

fn curl_github_json(url: &str) -> Result<Vec<u8>> {
    let out = Command::new("curl")
        .args([
            "-sfL",
            "--max-time",
            "12",
            "-H",
            "Accept: application/vnd.github+json",
            "-A",
            "copy_launcher",
            url,
        ])
        .output()
        .context("curl (vérification de version GitHub)")?;
    if !out.status.success() {
        anyhow::bail!(
            "GitHub injoignable (curl code {})",
            out.status.code().unwrap_or(-1)
        );
    }
    Ok(out.stdout)
}

/// Récupère simultanément l'état des canaux `Main` et `Testing` sur GitHub.
pub fn fetch_channels_overview(current: &str) -> Result<ChannelsOverview> {
    match curl_github_json(LIST_API_URL).and_then(|b| parse_releases_list_json(&b, current)) {
        Ok(ov) => Ok(ov),
        Err(list_err) => {
            // Repli sur `/releases/latest` si la liste paginée échoue
            let raw = curl_github_json(LATEST_API_URL).context(list_err)?;
            let u = parse_release_json(&raw, current)?;
            let (main_latest, testing_latest) = if u.prerelease {
                (None, Some(u))
            } else {
                (Some(u), None)
            };
            Ok(ChannelsOverview {
                current: current.to_string(),
                main_latest,
                testing_latest,
            })
        }
    }
}

/// Comparaison complète SemVer 2.0.0 (`1.2.0 < 1.3.0-testing.1 < 1.3.0-testing.2 < 1.3.0-testing.10 < 1.3.0`).
pub fn compare_versions(a: &str, b: &str) -> Ordering {
    fn split_ver(v: &str) -> (Vec<u64>, Option<&str>) {
        let s = v.trim().trim_start_matches(['v', 'V']);
        let without_build = s.split('+').next().unwrap_or("");
        let (core, pre) = match without_build.split_once('-') {
            Some((c, p)) if !p.is_empty() => (c, Some(p)),
            _ => (without_build.trim_end_matches('-'), None),
        };
        let nums = core
            .split('.')
            .map(|p| p.trim().parse::<u64>().unwrap_or(0))
            .collect();
        (nums, pre)
    }

    fn cmp_pre(pa: &str, pb: &str) -> Ordering {
        let mut ia = pa.split('.');
        let mut ib = pb.split('.');
        loop {
            match (ia.next(), ib.next()) {
                (None, None) => return Ordering::Equal,
                (None, Some(_)) => return Ordering::Less,
                (Some(_), None) => return Ordering::Greater,
                (Some(sa), Some(sb)) => {
                    let ord = match (sa.parse::<u64>(), sb.parse::<u64>()) {
                        (Ok(na), Ok(nb)) => na.cmp(&nb),
                        (Ok(_), Err(_)) => Ordering::Less,
                        (Err(_), Ok(_)) => Ordering::Greater,
                        (Err(_), Err(_)) => sa.cmp(sb),
                    };
                    if ord != Ordering::Equal {
                        return ord;
                    }
                }
            }
        }
    }

    let (na, pa) = split_ver(a);
    let (nb, pb) = split_ver(b);
    let len = na.len().max(nb.len());
    for i in 0..len {
        let x = na.get(i).copied().unwrap_or(0);
        let y = nb.get(i).copied().unwrap_or(0);
        if x != y {
            return x.cmp(&y);
        }
    }
    match (pa, pb) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(sa), Some(sb)) => cmp_pre(sa, sb),
    }
}

/// Vrai si `latest` est strictement plus récente que `current`.
#[cfg(test)]
pub fn is_newer(latest: &str, current: &str) -> bool {
    if latest.trim().is_empty() {
        return false;
    }
    compare_versions(latest, current) == Ordering::Greater
}

/// Résout le chemin réel de l'exécutable courant en nettoyant le suffixe Linux `" (deleted)"`.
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

/// Détecte automatiquement si Copy Launcher est installé via un paquet système ou en binaire local.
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

/// Sélectionne le `ReleaseAsset` approprié dans `update.assets` selon le mode d'installation.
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
                "curl -fsSL -O {}\nsudo apt install --allow-downgrades ./{}",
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
    fn test_is_newer_versions_prereleases_and_numeric_identifiers() {
        assert!(is_newer("1.2.0", "1.1.16"));
        assert!(is_newer("v1.3.0-testing.1", "1.2.0"));
        assert!(is_newer("1.3.0-testing.2", "1.3.0-testing.1"));
        assert!(is_newer("1.3.0-testing.10", "1.3.0-testing.2"));
        assert!(is_newer("1.3.0", "1.3.0-testing.10"));

        assert!(!is_newer("1.2.0", "1.3.0-testing.1"));
        assert!(!is_newer("1.3.0-testing.1", "1.3.0-testing.1"));
        assert!(!is_newer("", "1.2.0"));
        assert_eq!(compare_versions("v1.3.0+build9", "1.3.0"), Ordering::Equal);
    }

    #[test]
    fn test_parse_releases_list_splits_main_and_testing_channels() {
        let raw = br#"[
            {
                "tag_name": "v1.3.0-testing.2",
                "prerelease": true,
                "draft": false,
                "body": "Testing 2",
                "assets": []
            },
            {
                "tag_name": "v1.3.0-testing.1",
                "prerelease": true,
                "draft": false,
                "body": "Testing 1",
                "assets": []
            },
            {
                "tag_name": "v1.3.0-draft",
                "prerelease": false,
                "draft": true,
                "body": "Ignored draft",
                "assets": []
            },
            {
                "tag_name": "v1.2.0",
                "prerelease": false,
                "draft": false,
                "body": "Stable 1.2.0",
                "assets": []
            }
        ]"#;

        // Cas 1 : utilisateur actuellement sur 1.2.0 (Main)
        let ov_from_main = parse_releases_list_json(raw, "1.2.0").expect("overview");
        assert_eq!(
            ov_from_main.main_latest.as_ref().map(|u| u.latest.as_str()),
            Some("1.2.0")
        );
        assert_eq!(
            ov_from_main
                .testing_latest
                .as_ref()
                .map(|u| u.latest.as_str()),
            Some("1.3.0-testing.2")
        );
        assert!(
            ov_from_main
                .candidate_for_channel(UpdateChannel::Main, true)
                .is_none()
        );
        assert_eq!(
            ov_from_main
                .candidate_for_channel(UpdateChannel::Testing, true)
                .unwrap()
                .latest,
            "1.3.0-testing.2"
        );

        // Cas 2 : utilisateur sur 1.3.0-testing.2 qui bascule le switch vers Main -> propose 1.2.0
        let ov_from_testing = parse_releases_list_json(raw, "1.3.0-testing.2").expect("overview2");
        assert!(
            ov_from_testing
                .candidate_for_channel(UpdateChannel::Testing, true)
                .is_none()
        );
        assert_eq!(
            ov_from_testing
                .candidate_for_channel(UpdateChannel::Main, true)
                .unwrap()
                .latest,
            "1.2.0"
        );
    }

    #[test]
    fn test_select_asset_matches_all_five_modes_and_fallbacks() {
        let u = Update {
            current: "1.2.0".into(),
            latest: "1.3.0-testing.1".into(),
            url: "https://github.com/papycopy/copy_launcher/releases/tag/v1.3.0-testing.1".into(),
            notes: String::new(),
            published_at: None,
            prerelease: true,
            assets: Vec::new(),
        };
        assert_eq!(
            select_asset(&u, &InstallMode::SystemPacman).name,
            "copy_launcher-1.3.0-testing.1-1-x86_64.pkg.tar.xz"
        );
        assert_eq!(
            select_asset(&u, &InstallMode::SystemDeb).name,
            "copy_launcher_1.3.0-testing.1-1_amd64.deb"
        );
        assert_eq!(
            select_asset(&u, &InstallMode::SystemRpm).name,
            "copy_launcher-1.3.0-testing.1-1.x86_64.rpm"
        );
        assert_eq!(
            select_asset(&u, &InstallMode::SystemEopkg).name,
            "copy_launcher-1.3.0-testing.1-1-1-x86_64.eopkg"
        );
        assert_eq!(manual_commands(&u).len(), 4);
    }
}
