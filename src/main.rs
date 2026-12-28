mod config;
mod crypto;
mod deps;
mod library;
mod metadata;
mod prefix;
mod sync;
mod trainer;
mod ui;
mod update;
mod wemod;

use anyhow::{Context, Result};
use std::path::PathBuf;

fn main() -> Result<()> {
    let root = config::AppRoot::detect()?;

    // 1. Commandes CLI : les opérations en lecture seule n'écrivent RIEN sur le disque
    //    (pas de création parasite de ~/.copy_launcher sur un simple --help ou --scan).
    if let Some(arg1) = std::env::args().nth(1) {
        return handle_cli(&arg1, &root);
    }

    // 2. Session graphique : préparation des dossiers + migration unique WeMod
    root.ensure_dirs()?;
    let _ = wemod::ensure_login_dir(&root);

    // 3. L'unicité d'instance et la remise au premier plan sont gérées nativement
    //    par `gtk4::Application` (`fr.julien68.CopyLauncher`) sur le bus D-Bus.
    if let Err(e) = ui::run(root) {
        eprintln!("Interface graphique : {e}");
    }
    Ok(())
}

fn handle_cli(arg1: &str, root: &config::AppRoot) -> Result<()> {
    match arg1 {
        "--help" | "-h" => {
            println!(
                "Copy Launcher {}\n\n\
Usage:\n  \
  copy_launcher                      ouvre l'interface GTK4\n  \
  copy_launcher --version            affiche la version actuelle\n  \
  copy_launcher --check-deps         vérifie les dépendances système et outils gaming\n  \
  copy_launcher --install-deps       installe les dépendances runtime manquantes\n  \
  copy_launcher --scan               liste les jeux trouvés (Steam/Heroic/Lutris/Bottles/Faugus)\n  \
  copy_launcher --sync-check <exe>   diagnostic synchro sauvegardes Steam ↔ lanceur\n  \
  copy_launcher --find-trainer <nom> liste les pages de trainers FLiNG d'un jeu\n  \
  copy_launcher --data-root          affiche le dossier de données courant\n  \
  copy_launcher --move-data-root <d> déplace les données vers un autre dossier\n  \
  copy_launcher --check-update       vérifie s'il existe une nouvelle version sur GitHub\n  \
  copy_launcher <jeu.exe>            lance directement un jeu avec son préfixe dédié\n\n\
Dossier de données par défaut : ~/.copy_launcher (modifiable via « 📁 Données » ou COPY_LAUNCHER_HOME).",
                config::VERSION
            );
        }
        "--version" | "-V" => {
            println!("Copy Launcher {}", config::VERSION);
        }
        "--data-root" => {
            println!("Dossier de données : {}", root.0.display());
            if let Some(p) = config::settings_file() {
                println!(
                    "Préférences        : {}{}",
                    p.display(),
                    if p.exists() {
                        " (fichier actif)"
                    } else {
                        " (aucune — détection auto)"
                    }
                );
            }
            println!(
                "COPY_LAUNCHER_HOME : {}",
                std::env::var("COPY_LAUNCHER_HOME").unwrap_or_else(|_| "(non définie)".into())
            );
        }
        "--move-data-root" => {
            let dest = std::env::args().nth(2).unwrap_or_default();
            if dest.trim().is_empty() {
                anyhow::bail!("Usage : copy_launcher --move-data-root <nouveau/dossier>");
            }
            let dest_path = expand_tilde(dest.trim());
            let moved = root.relocate(&dest_path, true)?;
            if moved.is_empty() {
                println!("Dossier de données enregistré : {}", dest_path.display());
            } else {
                println!(
                    "Déplacé vers {} : {}",
                    dest_path.display(),
                    moved.join(", ")
                );
            }
            println!("Redémarre Copy Launcher pour utiliser le nouveau dossier.");
        }
        "--check-update" => match update::check(config::VERSION) {
            Ok(Some(u)) => {
                println!(
                    "Nouvelle version disponible : {} (actuelle : {})\n{}",
                    u.latest, u.current, u.url
                );
            }
            Ok(None) => {
                println!("Copy Launcher {} est à jour.", config::VERSION);
            }
            Err(e) => {
                anyhow::bail!("Vérification de version impossible : {e:#}");
            }
        },
        "--check-deps" => {
            let report = deps::check_all();
            println!("{}", report.render());
        }
        "--scan" => {
            let found = library::scan_all();
            if found.is_empty() {
                println!("Aucun jeu trouvé dans Steam, Heroic, Lutris, Bottles ou Faugus.");
            }
            for g in &found {
                println!("[{}] {}\n    {}", g.source, g.name, g.exe.display());
            }
            println!("{} jeu(x) trouvé(s).", found.len());
        }
        "--sync-check" => {
            let exe = PathBuf::from(std::env::args().nth(2).unwrap_or_default());
            if exe.as_os_str().is_empty() {
                anyhow::bail!("Usage : copy_launcher --sync-check <chemin/du/jeu.exe>");
            }
            let sp = sync::resolve_steam_prefix(&exe);
            match &sp {
                Some(p) => println!("Préfixe Steam   : {}", p.display()),
                None => println!(
                    "Aucun préfixe Steam trouvé pour {} (jeu non-Steam ?)",
                    exe.display()
                ),
            }
            let lpfx = sync::effective_pfx(&root.game_prefix(&exe));
            println!("Préfixe lanceur : {}", lpfx.display());
            let folders = sync::effective_save_folders(&[], &lpfx, sp.as_deref());
            if folders.is_empty() {
                println!(
                    "Aucune sauvegarde détectée automatiquement (sélecteur manuel ou PCGamingWiki)."
                );
            } else {
                println!("Sauvegardes détectées :");
                for f in &folders {
                    println!("    {f}");
                }
            }
        }
        "--find-trainer" => {
            let title = std::env::args().nth(2).unwrap_or_default();
            if title.trim().is_empty() {
                anyhow::bail!("Usage : copy_launcher --find-trainer <nom du jeu>");
            }
            let pages = trainer::find_pages(title.trim());
            if pages.is_empty() {
                println!("Aucune page FLiNG trouvée.");
            }
            for p in &pages {
                println!("{}\n    {}", trainer::page_title(p), p);
            }
            println!("{} page(s) trouvée(s).", pages.len());
        }
        "--install-deps" => {
            let distro = deps::detect_distro()?;
            let missing = deps::missing_packages(&distro);
            if missing.is_empty() {
                println!("Toutes les dépendances runtime sont déjà présentes.");
                return Ok(());
            }
            deps::install_packages(&distro, &missing)?;
            println!(
                "Dépendances installées via {}.",
                distro.effective_package_manager().install_cmd()
            );
        }
        "--watch-session" => {
            // Sous-processus interne détaché garantissant l'enregistrement du temps de jeu,
            // le sync_push vers Steam et la fermeture WeMod même si la fenêtre GTK est fermée.
            let exe = PathBuf::from(std::env::args().nth(2).unwrap_or_default());
            let wpid_wrap: u32 = std::env::args()
                .nth(3)
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            let token = std::env::args().nth(4).unwrap_or_default();
            let wemod_pid: Option<u32> = std::env::args().nth(5).and_then(|s| s.parse().ok());
            if !exe.as_os_str().is_empty() && !token.is_empty() {
                prefix::run_session_watcher_blocking(root, &exe, wpid_wrap, &token, wemod_pid);
            }
        }
        other => {
            let exe = PathBuf::from(other);
            if !exe.exists() {
                anyhow::bail!("Fichier introuvable : {}", exe.display());
            }
            root.ensure_dirs()?;
            if prefix::is_steam_game(&exe) && !prefix::steam_client_running() {
                eprintln!(
                    "⚠ « {} » est un jeu Steam et le client Steam n'est pas lancé : \
le jeu peut se bloquer avant le menu principal.",
                    exe.display()
                );
            }
            let mut games = config::GameList::load(root)?;
            games.upsert(&exe, root)?;
            let game = games
                .games
                .iter()
                .find(|g| library::same_exe_path(&g.exe, &exe))
                .cloned()
                .unwrap_or_else(|| config::Game::new(exe));
            let pid = prefix::launch(root, &game).context("Lancement du jeu")?;
            println!("Jeu lancé (pid {pid})");
            if let Some(tpid) = trainer::spawn_trainer(root, &game, None) {
                println!("Trainer FLiNG lancé (pid {tpid})");
            }
        }
    }
    Ok(())
}

/// Développe un `~` initial (dossier personnel) dans un chemin saisi.
pub fn expand_tilde(s: &str) -> PathBuf {
    if s == "~" {
        return PathBuf::from(std::env::var("HOME").unwrap_or_default());
    }
    if let Some(rest) = s.strip_prefix("~/") {
        return PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(rest);
    }
    PathBuf::from(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expand_tilde_leaves_relative_and_other_users_intact() {
        assert_eq!(expand_tilde("/opt/games"), PathBuf::from("/opt/games"));
        assert_eq!(expand_tilde("~other/games"), PathBuf::from("~other/games"));
        if let Ok(home) = std::env::var("HOME")
            && !home.is_empty()
        {
            assert_eq!(expand_tilde("~"), PathBuf::from(&home));
            assert_eq!(
                expand_tilde("~/Jeux/cl"),
                PathBuf::from(&home).join("Jeux/cl")
            );
        }
    }

    #[test]
    fn readonly_cli_commands_never_create_data_root_on_disk() {
        let non_existent =
            std::env::temp_dir().join(format!("cl_cli_readonly_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&non_existent);
        let root = config::AppRoot(non_existent.clone());

        handle_cli("--version", &root).expect("--version");
        handle_cli("--help", &root).expect("--help");
        handle_cli("--data-root", &root).expect("--data-root");

        assert!(
            !non_existent.exists(),
            "Les commandes CLI en lecture seule ne doivent pas créer le dossier de données"
        );
    }
}
