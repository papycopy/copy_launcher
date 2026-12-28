# Copy Launcher

Lanceur graphique moderne de jeux Windows (`.exe`) pour Linux, écrit en **Rust + GTK4 (`gtk-rs`)**, avec **un préfixe Proton/Wine totalement isolé par jeu**.

![Aperçu Copy Launcher](Capture.png)

## Nouveautés majeures (v1.3.0-testing.1)

- **Switch de canal `Main | Testing` & comparateur de versions interactif** :
  - sélecteur direct **`Main ↔ Testing`** dans la barre supérieure ouvrant une popup comparative côte à côte (*Version installée* vs *Canal Main Stable* vs *Canal Testing Pré-version*) ;
  - vérification GitHub Releases en direct avec barre de progression, notes de version, vérification cryptographique **SHA-256 obligatoire** (`SHA256SUMS`), installation en 1 clic (`pacman -U`, `apt`, `dnf`/`zypper --oldpackage`, `eopkg`, archive portable ou binaire autonome) et bascule bidirectionnelle (`Main → Testing` comme `Testing → Main`).
- **Moteur de Cheats & Modificateurs 100 % Open-Source Natif Linux** (remplaçant intégralement les solutions propriétaires) :
  - pastille **`🎮 Cheats dispo`** (et **`🎮 N actif`**) automatique sur les jeux compatibles en modes Grille et Liste, avec garde de sécurité anti-cheat (désactivation automatique si `EasyAntiCheat`, `BattlEye`, etc. sont détectés) ;
  - **activation avant le lancement OU en direct pendant la partie** via le bouton `🎮` ou `⚙ Options → 🎮 Cheats & Modificateurs…` (ainsi que dans `🎛 Options & Environnement`) ;
  - **débloqueurs moteur open-source en 1 clic** : **RE-UE4SS** (MIT — console développeur & mods Lua Unreal Engine 4/5) et **BepInEx** (LGPL — plugins Unity Mono & IL2CPP) avec retrait propre suivi par manifeste ;
  - **chargeur pur-Rust de tables `.CT` (Cheat Engine XML) & `.json`**, recherche directe dans les dépôts communautaires GitHub ouverts et **scanner mémoire temps réel `/proc/<pid>/mem`** (*1er Scan*, *Affiner*, *Écrire*, *+ Figer en cheat*, restauration automatique des patchs AOB à la désactivation).
- **Double affichage Galerie 2:3 (`⊞ Grille`) & Vue Liste (`☰ Liste`)** :
  - affiches verticales `600×900` avec **fond ambiant flouté** automatique, cache mémoire `gdk::Texture`, 3 densités (`S`, `M`, `L`), recherche instantanée `Ctrl+F`, favoris `★` et 6 modes de tri ;
  - métadonnées et jaquettes françaises via **Steam Store API (`l=french`)** + **GOG Catalog API (`fr-FR`)** + amorçage local 0 ms depuis `Steam/appcache/librarycache/`.
- **Détection multi-lanceurs & écosystème Gaming Linux** :
  - scan asynchrone de **Steam**, **Heroic**, **Lutris**, **Bottles** et **Faugus** ;
  - intégration par jeu d'**`umu-run`**, **`gamemoderun`**, **`MangoHud`**, arguments CLI, variables `CLE=VALEUR` et synchronisation bidirectionnelle protégée des sauvegardes avec Steam.

## Dossier de données

Contient `games.json`, `prefixes/`, `cheats/`, `metadata/`, `backups/` et `logs/` (ainsi que `bin/` et `LISEZMO.txt` dans la distribution portable).

Ordre de détection au lancement :

1. `COPY_LAUNCHER_HOME=<chemin>` (variable d'environnement, prioritaire) ;
2. dossier choisi dans l'interface (**📁 Données**), enregistré dans `~/.config/copy_launcher/config.json` ;
3. dossier du programme ou son parent s'il contient `games.json` ou `prefixes/` (distribution portable `cl_dist_<version>/`) ;
4. `~/.copy_launcher` (défaut) — ou l'ancien emplacement `~/.local/share/copy_launcher` s'il contient déjà des données.

> **Note :** Les commandes CLI en lecture seule (`--help`, `--version`, `--scan`, `--check-deps`, `--cheats-check`, `--data-root`, `--check-update`) n'écrivent rien sur le disque et ne créent pas `~/.copy_launcher` tant qu'aucune session graphique ou aucun lancement de jeu n'a démarré.

## Installation

### Arch Linux / CachyOS / Manjaro / EndeavourOS

```sh
# Canal Stable (Main — v1.2.0) :
curl -fsSL -O https://github.com/papycopy/copy_launcher/releases/download/v1.2.0/copy_launcher-1.2.0-1-x86_64.pkg.tar.xz
sudo pacman -U ./copy_launcher-1.2.0-1-x86_64.pkg.tar.xz

# Canal Pré-version (Testing — v1.3.0-testing.1) :
curl -fsSL -O https://github.com/papycopy/copy_launcher/releases/download/v1.3.0-testing.1/copy_launcher-1.3.0-testing.1-1-x86_64.pkg.tar.xz
sudo pacman -U ./copy_launcher-1.3.0-testing.1-1-x86_64.pkg.tar.xz
```

### Debian / Ubuntu / Linux Mint / Zorin OS

```sh
curl -fsSL -O https://github.com/papycopy/copy_launcher/releases/download/v1.3.0-testing.1/copy_launcher_1.3.0-testing.1-1_amd64.deb
sudo apt install ./copy_launcher_1.3.0-testing.1-1_amd64.deb
```

### Fedora / RHEL / openSUSE / Bazzite

```sh
sudo dnf -y install https://github.com/papycopy/copy_launcher/releases/download/v1.3.0-testing.1/copy_launcher-1.3.0-testing.1-1.x86_64.rpm
```

### Solus

```sh
sudo eopkg -y install https://github.com/papycopy/copy_launcher/releases/download/v1.3.0-testing.1/copy_launcher-1.3.0-testing.1-1-1-x86_64.eopkg
```

Dépendances runtime : GTK4 (`gtk4` sur Arch/Fedora, `libgtk-4-1` sur Debian/Ubuntu, `libgtk-4` sur Solus), `curl` et `unzip`.

## Utilisation en ligne de commande

```sh
copy_launcher                          # ouvre l'interface GTK4
copy_launcher <jeu.exe>                # lance directement un jeu avec son préfixe dédié
copy_launcher --version                # affiche la version actuelle
copy_launcher --check-deps             # vérifie les dépendances runtime et outils gaming
copy_launcher --install-deps           # installe uniquement les dépendances runtime manquantes
copy_launcher --scan                   # liste les jeux détectés (Steam/Heroic/Lutris/Bottles/Faugus)
copy_launcher --sync-check <jeu.exe>   # diagnostique les dossiers de sauvegardes Steam ↔ lanceur
copy_launcher --cheats-check <jeu.exe> # diagnostique le moteur 3D & la compatibilité cheats open-source
copy_launcher --data-root              # affiche le dossier de données et le canal actifs
copy_launcher --move-data-root <dir>   # déplace les données vers un autre dossier
copy_launcher --check-update           # compare la version installée aux canaux Main et Testing sur GitHub
copy_launcher --help
```

## Compilation et génération des paquets

Prérequis de compilation : toolchain **Rust `stable` >= 1.89** (`edition = "2024"`), `pkg-config` et en-têtes **GTK4 >= 4.10**.

```sh
cargo test --locked
cargo clippy --all-targets --locked -- -D warnings
cargo build --release --locked
python3 build_pkg.py    # génère dist/*.deb, dist/*.eopkg, dist/*.rpm et dist/*.pkg.tar.xz
```

## Licence

GPL-3.0-or-later (voir `LICENSE`).

## Remerciements

Un grand merci à Linuxon (julien684) pour sa contribution et Qwen4 🤖
