# Guide Agent & Architecture — Copy Launcher (`AGENT.md`)

Ce document constitue la référence technique pour tout développeur ou agent IA intervenant sur **Copy Launcher** (v1.3.0+). Il décrit l'architecture modulaire actuelle, les invariants de sécurité, ainsi que le protocole de vérification et de publication multi-canal (`Main` / `Testing`).

---

## 1. État actuel & vue d'ensemble du projet

### Objectif
**Copy Launcher** est un lanceur graphique Linux écrit en **Rust + GTK4 (`gtk-rs`)** dédié aux jeux Windows (`.exe`) exécutés via **Proton**, **UMU-Launcher** (`umu-run`) ou **Wine**, avec **un préfixe totalement isolé par jeu**.

Ses fonctionnalités principales couvrent :
- la création et la gestion d'un préfixe Proton (`compatdata/pfx`) ou Wine (`wine_prefix`) dédié par jeu, avec sélection fine du Proton, options par jeu (`umu-run`, `MangoHud`, `gamemoderun`, arguments CLI, variables d'environnement), calcul de la taille disque, réinitialisation propre avec sauvegarde préalable et journalisation complète (`logs/<clé>.log`) ;
- la détection automatique des bibliothèques **Steam** (multi-racines + `libraryfolders.vdf`), **Heroic Games Launcher**, **Lutris**, **Bottles** et **Faugus Launcher** ;
- la récupération en français des métadonnées et jaquettes 2:3 via **Steam Store API (`l=french`)** et **GOG Catalog API (`fr-FR`)**, précédée d'un pré-chargement hors-ligne instantané (**0 ms**) depuis `Steam/appcache/librarycache/<appid>/` ;
- un **moteur de cheats et modificateurs 100 % open-source natif Linux (`src/cheats/`)** activable dans les options du jeu **avant le lancement comme en direct pendant la partie** :
  1. débloqueurs moteur open-source **RE-UE4SS** (MIT, Unreal Engine 4/5) et **BepInEx** (LGPL, Unity Mono & IL2CPP) suivis par manifeste `.copy_launcher_unlocker.json` ;
  2. parseur pur-Rust de tables **`.CT` (Cheat Engine XML)** et **`.json`** + indexation/téléchargement depuis les dépôts communautaires GitHub ouverts ;
  3. moteur mémoire & scanner temps réel **`/proc/<pid>/maps` + `/proc/<pid>/mem`** (`pread64`/`pwrite64` via `FileExt::{read_at, write_at}`, 0 `unsafe`, restauration automatique des patchs AOB à la désactivation et garde anti-cheat) ;
- la synchronisation bidirectionnelle des sauvegardes (**pull** protégé par comparaison `mtime` + snapshot `backups/<clé>/pre_sync/` au lancement, **push** à la fermeture via `--watch-session`) avec le préfixe Steam officiel ;
- le switch de canal **`Main ↔ Testing`** avec popup comparative côte à côte (*Installée* vs *Main* vs *Testing*), barre de progression et **validation SHA-256 obligatoire** (`SHA256SUMS`) pour les 6 formats supportés (`.pkg.tar.xz` Arch/CachyOS, `.deb`, `.rpm`, `.eopkg`, `-dist.tar.gz`, binaire `-x86_64`).

### Prérequis techniques & compilation
- **Langage & Édition** : Rust `edition = "2024"` — nécessite une toolchain **Rust `stable` >= 1.89**.
- **Interface graphique** : `gtk4 = { version = "0.9", features = ["v4_10"] }`.
- **Dépendances Cargo strictement frugales** : uniquement `gtk4`, `serde`, `serde_json` et `anyhow`. Le hachage cryptographique FIPS 180-4 (`SHA-256` dans `src/crypto.rs`), le parseur `.CT` XML et le moteur `/proc/<pid>/mem` sont implémentés en Rust pur sûr (zéro `unsafe`, zéro crate externe).
- **Qualité statique stricte** : `cargo clippy --all-targets --locked -- -D warnings` doit passer avec **0 avertissement** et **aucun `#[allow(...)]` ni `#[expect(...)]`** dans `src/`.

### Gestion des données (`AppRoot` vs Configuration globale)
1. **La racine de données (`config::AppRoot`)** — contient `games.json`, `prefixes/`, `cheats/`, `logs/`, `metadata/` et `backups/` (ainsi que `bin/` et `LISEZMO.txt` en édition portable).
2. **Le dossier de configuration hors-racine (`$XDG_CONFIG_HOME/copy_launcher`, défaut `~/.config/copy_launcher/config.json`)** — mémorise `data_root`, `view_mode`, `grid_scale`, `sort_order` et `update_channel` (`Main` | `Testing`).

### Cartographie de l'architecture modulaire

| Fichier / Module | Rôle et responsabilités |
| :--- | :--- |
| `src/main.rs` | Point d'entrée, routeur CLI sans effet de bord disque (`--help`, `--version`, `--check-deps`, `--scan`, `--cheats-check`, `--data-root`, `--check-update`), `--watch-session` et session `gtk4::Application`. |
| `src/crypto.rs` | Implémentation Rust pur sans dépendance externe de **SHA-256** (FIPS 180-4). |
| `src/config.rs` | Modèles persistés (`AppRoot`, `Game`, `GameList`, `Settings`, `UpdateChannel`, `ViewMode`, `GridScale`, `SortOrder`) et écritures JSON atomiques. |
| `src/cheats/` | `mod.rs` (résumé compatibilité pastille `🎮 Cheats dispo` & gestionnaire de sessions temps réel), `engine_hooks.rs` (détection Unreal/Unity, garde anti-cheat, déploiement/retrait RE-UE4SS & BepInEx), `ct_parser.rs` (parseur `.CT` XML & `.json`), `catalog.rs` (tables locales & index GitHub `.CT` ouverts), `mem_engine.rs` (`/proc/<pid>/maps`, `/proc/<pid>/mem`, résolution de pointeurs, patchs AOB réversibles et scanner mémoire live). |
| `src/deps.rs` | Diagnostic distribution `/etc/os-release`, paquets runtime et outils gaming Linux (`umu-run`, `mangohud`, `gamemoderun`). |
| `src/library.rs` | Scan des jeux Windows `.exe` dans **Steam**, **Heroic**, **Lutris**, **Bottles** et **Faugus**. |
| `src/metadata.rs` | Cache local Steam 0 ms + **Steam Store API (`l=french`)** + **GOG Catalog API (`fr-FR`)**. |
| `src/sync.rs` | Synchronisation bidirectionnelle protégée des sauvegardes avec Steam + snapshots `backups/`. |
| `src/prefix/` | `mod.rs`, `discovery.rs`, `env.rs`, `proc.rs` (`find_game_pid` pour l'attachement mémoire `/proc/<pid>/mem`, lancement Proton/UMU/Wine et arrêt propre). |
| `src/update/` | `mod.rs` (comparaison SemVer 2.0.0 avec pré-versions `-testing.N`, `ChannelsOverview` Main/Testing), `archive.rs`, `installer.rs` (**vérification SHA-256 obligatoire** + support bascule `Testing → Main`). |
| `src/ui/` | `mod.rs` (barre d'outils avec switch `Main | Testing`, sous-barre, vue Grille/Liste), `style.css`, `tex_cache.rs`, `grid_card.rs`, `list_row.rs`, `actions.rs`, `metadata_win.rs`, `update_ui.rs` (popup comparative Main vs Testing). |
| `src/ui/dialogs/` | `mod.rs`, `cheats.rs` (activation des cheats avant ou pendant le jeu + scanner mémoire live), `search.rs`, `launch_opts.rs`, `sync.rs`, `edit.rs`, `deps_data.rs`. |

---

## 2. Protocole de vérification avant commit ou publication

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
! grep -rnE "#\[(allow|expect)\(" src/
cargo test --locked
CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}" \
  XDG_CONFIG_HOME=/nonexistent/.config XDG_RUNTIME_DIR= HOME=/nonexistent \
  cargo test --locked
cargo build --release --locked
python3 build_pkg.py
```

Pour publier sur le canal **Testing**, utiliser une version SemVer pré-version (ex : `1.3.0-testing.1`) sur la branche `testing` et pousser le tag `v1.3.0-testing.1` : `.github/workflows/release.yml` détecte automatiquement le suffixe `-*` et publie la GitHub Release avec `prerelease: true`.
