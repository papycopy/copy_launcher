# Guide Agent & Architecture — Copy Launcher (`AGENT.md`)

Ce document constitue la référence technique pour tout développeur ou agent IA intervenant sur **Copy Launcher** (v1.2.0+). Il décrit l'architecture modulaire actuelle, les invariants de sécurité, les pièges critiques identifiés sous Linux/GTK4/Proton, ainsi que le protocole de vérification et de publication.

---

## 1. État actuel & vue d'ensemble du projet

### Objectif
**Copy Launcher** est un lanceur graphique Linux écrit en **Rust + GTK4 (`gtk-rs`)** dédié aux jeux Windows (`.exe`) exécutés via **Proton**, **UMU-Launcher** (`umu-run`) ou **Wine**, avec **un préfixe totalement isolé par jeu**.

Ses fonctionnalités principales couvrent :
- la création et la gestion d'un préfixe Proton (`compatdata/pfx`) ou Wine (`wine_prefix`) dédié par jeu, avec sélection fine du Proton, options par jeu (`umu-run`, `MangoHud`, `gamemoderun`, arguments CLI, variables d'environnement), calcul de la taille disque, réinitialisation propre avec sauvegarde préalable et journalisation complète (`logs/<clé>.log`) ;
- la détection automatique des bibliothèques **Steam** (multi-racines + `libraryfolders.vdf`), **Heroic Games Launcher** (natif + Flatpak + `~/Games/Heroic`), **Lutris** (YAML natif + Flatpak), **Bottles** (`bottle.yml` natif + Flatpak) et **Faugus Launcher** (natif + Flatpak) ;
- la récupération en français des métadonnées et jaquettes 2:3 via **Steam Store API (`l=french`)** et **GOG Catalog API (`fr-FR`)**, précédée d'un pré-chargement hors-ligne instantané (**0 ms**) depuis `Steam/appcache/librarycache/<appid>/` ;
- la recherche, le téléchargement confiné (anti-*Zip-Slip*) et le lancement simultané de trainers **FLiNG** (`flingtrainer.com` / `flingtrainer.us`) dans le même préfixe que le jeu ;
- l'installation vérifiée par **SHA-256** (digest de l'API GitHub Releases) et l'exécution d'**Impulse** (`https://github.com/tweak-for-me/impulse`, lanceur de trainers Wand/WeMod et de tables Cheat Engine) en mode hôte `Impulse.exe --game <jeu.exe>` dans le préfixe Proton du jeu, avec liens AppData partagés (`Roaming/wemod`, `Local/Wand`, `Local/Impulse`) et fenêtre non décorée ;
- la synchronisation bidirectionnelle des sauvegardes (**pull** protégé par comparaison `mtime` + snapshot `backups/<clé>/pre_sync/` au lancement, **push** à la fermeture via un observateur détaché `--watch-session` survivant à la fermeture de l'UI) avec le préfixe Steam officiel ;
- la vérification et l'installation interactive des mises à jour GitHub (`papycopy/copy_launcher`) avec **validation SHA-256 obligatoire** (`SHA256SUMS`) pour les 6 formats supportés (`.pkg.tar.xz` Arch/CachyOS, `.deb`, `.rpm`, `.eopkg`, `-dist.tar.gz`, binaire `-x86_64`).

### Prérequis techniques & compilation
- **Langage & Édition** : Rust `edition = "2024"` — nécessite une toolchain **Rust `stable` >= 1.89**.
- **Interface graphique** : `gtk4 = { version = "0.9", features = ["v4_10"] }` (nécessite les en-têtes système `gtk4` / `libgtk-4-dev` / `gtk4-devel` / `libgtk-4-devel` >= 4.10 et `pkg-config`).
- **Dépendances Cargo strictement frugales** : uniquement `gtk4`, `serde`, `serde_json` et `anyhow`. Le hachage cryptographique FIPS 180-4 (`SHA-256` et `SHA-1` dans `src/crypto.rs`) est implémenté en Rust pur sans crate externe, tandis que les transferts HTTP et extractions d'archives utilisent `curl` et `unzip` / `7z` / `unrar` / `bsdtar`.
- **Qualité statique stricte** : `cargo clippy --all-targets --locked -- -D warnings` doit passer avec **0 avertissement** et **aucun `#[allow(...)]` ni `#[expect(...)]`** dans `src/`.
- **Identifiant d'application Freedesktop / D-Bus / Wayland** : `fr.julien68.CopyLauncher`.

### Gestion des données (`AppRoot` vs Configuration globale)
Le projet distingue strictement **deux emplacements** :

1. **La racine de données (`config::AppRoot`)** — contient `games.json`, `prefixes/`, `trainers/`, `impulse/`, `logs/`, `metadata/` et `backups/` (ainsi que `bin/` et `LISEZMO.txt` en édition portable). Détectée dans cet ordre de priorité :
   1. Variable d'environnement `COPY_LAUNCHER_HOME=<chemin>` ;
   2. Dossier personnalisé choisi via **📁 Données** (ou `--move-data-root`), lu depuis `~/.config/copy_launcher/config.json` ;
   3. Dossier de l'exécutable ou son parent s'il contient déjà `games.json` ou `prefixes/` (mode portable `cl_dist_<version>/`) ;
   4. `~/.copy_launcher` par défaut (avec reprise transparente de `~/.local/share/copy_launcher` s'il contient déjà des données).
   - **Invariant CLI lecture seule** : `AppRoot::detect()` ne crée aucun dossier ; `root.ensure_dirs()` n'est appelé que pour la session graphique ou un lancement effectif de jeu (`<jeu.exe>`).
2. **Le dossier de configuration hors-racine (`$XDG_CONFIG_HOME/copy_launcher`, défaut `~/.config/copy_launcher`)** — ne se déplace **pas** avec la racine de données :
   - `config.json` : mémorise `data_root`, `view_mode`, `grid_scale`, `sort_order` et `dismiss_impulse_banner` (alias rétroactif `dismiss_wemod_banner`) ;
   - `impulse_data/` : conserve les données Impulse partagées (`Roaming/wemod`, `Local/Wand`, `Local/Impulse` dont WebView2) entre tous les jeux et toutes les racines de données ; `wemod_login/` (ancienne session WeMod) est migré automatiquement au premier démarrage.

### Cartographie de l'architecture modulaire

Aucun fichier métier ou UI ne dépasse le seuil monolithique : chaque responsabilité est isolée dans un sous-module dédié.

| Fichier / Module | Rôle et responsabilités |
| :--- | :--- |
| `src/main.rs` | Point d'entrée, routeur CLI sans effet de bord disque pour les commandes en lecture seule (`--help`, `--version`, `--check-deps`, `--scan`, `--data-root`, `--check-update`), sous-commande détachée `--watch-session` et délégation de l'unicité d'instance à `gtk4::Application` sur D-Bus. |
| `src/crypto.rs` | Implémentations Rust pur sans dépendance externe de **SHA-256** et **SHA-1** (streaming sur fichier, vecteurs de test NIST FIPS 180-4 simple et multi-blocs). |
| `src/config.rs` | Modèles persistés (`AppRoot`, `Game`, `GameList`, `Settings`, `ViewMode`, `GridScale`, `SortOrder`), clés sans collision (`game_key`), favoris, temps de jeu, variables d'environnement par jeu, calcul de taille de préfixe hors symlinks, backup + reset de préfixe, suppression unitaire d'un jeu et écritures JSON atomiques. |
| `src/deps.rs` | Lecture de `/etc/os-release`, séparation stricte entre `runtime_packages` (aucun compilateur `gcc`/`base-devel` imposé aux joueurs) et `build_packages`, diagnostic des outils gaming optionnels (`umu-run`, `mangohud`, `gamemoderun`, `7z`), et installation `pkexec`/`sudo` par tableau d'arguments typés (**sans `sh -c`**). |
| `src/library.rs` | Scan des jeux Windows `.exe` dans **Steam**, **Heroic**, **Lutris** (YAML), **Bottles** (`bottle.yml`) et **Faugus**, traduction `/run/host/` Flatpak, heuristique `best_exe` durcie contre les anti-cheats/stubs et détection pédagogique des jeux Steam ELF natifs. |
| `src/metadata.rs` | Pré-chargement local 0 ms depuis `Steam/appcache/librarycache/<appid>/`, interrogation **Steam Store API (fr)** et **GOG Catalog API (fr-FR)** (affiche 2:3 `coverVertical` + bannière `coverHorizontal`), nettoyage HTML et cache atomique `<root>/metadata/<clé>.{json,jpg,_hero.jpg}`. |
| `src/sync.rs` | Résolution du préfixe Steam, détection auto des sauvegardes + API **PCGamingWiki**, adaptation `steamuser` ↔ utilisateur Wine, détection de conflit d'horodatage (`inspect_sync_freshness`), snapshot `backups/<clé>/pre_sync/` et `sync_pull` / `sync_push`. |
| `src/trainer.rs` | Recherche multi-variantes sur FLiNG, scoring de correspondance, extraction dans un dossier de staging isolé rejetant tout lien symbolique (anti-*Zip-Slip*) et tout installateur WeMod déguisé, et exécution dans le préfixe du jeu. |
| `src/prefix/` | `mod.rs` (orchestration du lancement Proton / `umu-run` / `gamemoderun` / Wine, jetons de génération `.launch_gen` et observateur détaché `--watch-session`), `discovery.rs` (racines Steam, bibliothèques VDF, validation `looks_like_proton` anti-Triton), `env.rs` (propagation Wayland/X11, MangoHud, env vars perso, détection PE `.NET 2.0`), `proc.rs` (suivi `/proc/<pid>/environ` & `maps`, arrêt propre `SIGTERM` → `SIGKILL`, `spawn_and_reap`). |
| `src/impulse/` | `mod.rs` (chemins, données partagées, migration `wemod_login`), `install.rs` (installation/désinstallation), `download.rs` (API GitHub Releases, vérification **SHA-256** du digest, extraction de `Impulse.exe`), `prefix.rs` (initialisation Proton, polices, liens AppData partagés, registre Wine) et `launch.rs` (mode hôte `--game` et politique de synchro). |
| `src/update/` | `mod.rs` (API GitHub Releases, comparaison SemVer `is_newer`, détection des 5 modes `SystemPacman`, `SystemDeb`, `SystemRpm`, `SystemEopkg`, `PortableTarball`, `StandaloneBinary`), `archive.rs` (`TempUpdateDir` `0700` multi-repli compatible sandbox, parseur `ar` + extraction `tar`, remplacement binaire atomique), `installer.rs` (**vérification SHA-256 obligatoire** + installation `pkexec` sans shell). |
| `src/ui/` | `mod.rs` (fenêtre principale, barre de contrôle compacte, pile `Grille` / `Liste` / état vide avec CTA, capture `COPY_LAUNCHER_SCREENSHOT`), `style.css`, `tex_cache.rs` (cache LRU `gdk::Texture` + compositeur de fond ambiant flouté + cache `list_proton`), `grid_card.rs`, `list_row.rs`, `actions.rs`, `metadata_win.rs`, `impulse_ui.rs` (bannière masquable `✕`), `update_ui.rs`. |
| `src/ui/dialogs/` | `mod.rs` (`BusyWin`, helpers), `search.rs` (scan multi-lanceurs), `launch_opts.rs` (options Proton/UMU/MangoHud/GameMode/CLI/ENV), `sync.rs` (config synchro + dialogue de conflit de fraîcheur), `edit.rs` (renommage + suppression unitaire jeu/préfixe), `trainer.rs` (catalogue FLiNG), `deps_data.rs` (dépendances, déplacement `AppRoot` et purge double confirmation). |
| `build_pkg.py` & `packaging/arch/PKGBUILD` | Empaqueteur **Python 3 pur** générant de manière déterministe (`FIXED_MTIME`) les 4 paquets système dans `dist/` (`.deb`, `.eopkg`, `.rpm`, `.pkg.tar.xz` Arch/CachyOS), complété par un `PKGBUILD` standard pour `makepkg`. |
| `.github/workflows/{ci,release}.yml` | CI stricte (`rustfmt`, `clippy -D warnings`, interdiction `#[allow]`/`#[expect]`, 44 tests en mode standard + sandbox `HOME=/nonexistent`, smoke-tests CLI, validation des 4 paquets) et Release publiant les **6 artefacts officiels + `SHA256SUMS`**. |

---

## 2. Invariants critiques à préserver impérativement

1. **Ne jamais bloquer le thread principal GTK4** : tout appel réseau (`curl`), extraction, scan disque ou installation tourne dans `std::thread::spawn` avec retour par `mpsc::channel` + `glib::timeout_add_local`. Ne jamais détruire la fenêtre parente d'un `gtk4::UriLauncher` avant son callback de fin.
2. **Séparation stricte Métier vs UI** : aucun module hors `src/ui/` ne doit importer `gtk4`. Toute la logique métier reste testable en CI headless.
3. **Zéro `sh -c` avec élévation de privilèges & vérifications cryptographiques** : toujours passer des tableaux d'arguments typés à `Command::new("pkexec")` / `sudo`, valider les noms de paquets, et vérifier l'empreinte `SHA-256` (`src/crypto.rs`) avant toute mise à jour ou avant d'extraire `Impulse.exe` de l'archive GitHub.
4. **Confinement des fichiers temporaires et extractions** : utiliser `TempUpdateDir` (`0700`, repli `$XDG_RUNTIME_DIR` → `config_dir()/tmp` → `temp_dir()`) — jamais de chemin prévisible fixe dans `/tmp`. Toujours inspecter `symlink_metadata` avant suppression ou promotion de fichiers extraits (anti-*Zip-Slip*).
5. **UTF-8 sûr & écritures atomiques** : ne jamais indexer une tranche `&text[idx..]` avec un offset issu de `.to_lowercase()` (utiliser `eq_ignore_ascii_case` + `is_char_boundary`). Toujours écrire via `.tmp.<pid>` dans le même dossier parent puis `fs::rename`.
6. **Découverte Steam multi-racines & filtrage Proton** : toujours passer par `prefix::steam_roots()` / `steam_libraries()` et valider tout binaire Proton avec `prefix::looks_like_proton()` (rejette le homonyme Python Triton). Ne jamais écrire de `steam_appid.txt` permanent dans `steamapps/common/`.

---

## 3. Protocole de vérification avant commit ou publication de release

```sh
# 1. Formatage et analyse statique stricte (0 warning, 0 #[allow])
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings

# 2. Tests unitaires et d'intégration (mode standard + environnement restreint)
cargo test --locked
CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}" \
  XDG_CONFIG_HOME=/nonexistent/.config XDG_RUNTIME_DIR= HOME=/nonexistent \
  cargo test --locked

# 3. Compilation release et construction des 4 paquets système
cargo build --release --locked
python3 build_pkg.py
```

Lors d'une montée de version (`X.Y.Z`) :
1. Mettre à jour `version = "X.Y.Z"` dans `Cargo.toml` et `pkgver=X.Y.Z` dans `packaging/arch/PKGBUILD`, puis régénérer `Cargo.lock` (`cargo build --release`) ;
2. Ajouter `<release version="X.Y.Z" date="YYYY-MM-DD"/>` en tête de `<releases>` dans `fr.julien68.CopyLauncher.metainfo.xml` ;
3. Mettre à jour les exemples d'installation dans `README.md` ;
4. Pousser le tag `vX.Y.Z` : `.github/workflows/release.yml` vérifie la cohérence tag ↔ `Cargo.toml`, exécute Clippy et les tests, génère les **6 artefacts** (`.pkg.tar.xz`, `.deb`, `.rpm`, `.eopkg`, `-dist.tar.gz`, `-x86_64`) + `SHA256SUMS` et publie la GitHub Release.
