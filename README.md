# Copy Launcher

Lanceur graphique moderne de jeux Windows (`.exe`) pour Linux, écrit en **Rust + GTK4 (`gtk-rs`)**, avec **un préfixe Proton/Wine totalement isolé par jeu**.

![Aperçu Copy Launcher 1.3.0](Capture.png)

## Nouveautés (v1.3.0)

- **Impulse remplace WeMod/Wand** (devenu payant) : installation en un clic depuis « Dépendances » ou la bannière d'accueil, avec vérification **SHA-256** du digest GitHub et bouton bleu **« I »** par jeu (Grille/Liste) pour lancer un jeu avec ses trainers Wand/WeMod et tables Cheat Engine ([tweak-for-me/impulse](https://github.com/tweak-for-me/impulse)) ;
- **Mise à jour d'Impulse avec vérification de version** : la dernière release GitHub est comparée au marqueur `.version` local — aucun téléchargement si déjà à jour ;
- **Désinstallation d'Impulse avec choix** : une confirmation propose de conserver les données partagées (connexion, cache WebView2, tables — réinstallation sans reconnexion) ou de **tout supprimer** (`impulse_data/` et ancien login WeMod `wemod_login/`) pour repartir de zéro ;
- **Purge complète étendue** : « 🧹 Purger toutes les données » supprime désormais aussi les données partagées d'Impulse et l'ancien login WeMod, en plus de la racine de données ;
- **Données Impulse partagées et robustes** : session, réglages et navigateurs WebView2 conservés entre tous les jeux et tous les dossiers de données (`~/.config/copy_launcher/impulse_data/`), préfixes Proton préparés automatiquement (liens AppData, polices, fenêtre non décorée).

> **Limitation connue (Impulse 0.16.0 sous Proton) :** voir la section « Dossier de données » ci-dessous (suivi upstream [tweak-for-me/impulse#149](https://github.com/tweak-for-me/impulse/issues/149) ; les tables Cheat Engine restent une alternative).

## Nouveautés majeures (v1.2.0)

- **Double affichage Galerie 2:3 (`⊞ Grille`) & Vue Liste (`☰ Liste`)** :
  - affiches verticales haute définition `600×900` avec **fond ambiant flouté** automatique (zéro bande noire sur les bannières horizontales `16:9` / GOG) et cache mémoire `gdk::Texture` ;
  - 3 densités de cartes (`Compact`, `Normal`, `Grand`), centrage symétrique, badges distincts **`🎯 FLiNG`** vs bouton bleu **`I` (Impulse)**, et vue Liste responsive sans troncature prématurée ;
  - filtre de recherche instantané (`Ctrl+F`), **épinglage en favoris (`★`)** et **6 modes de tri** (*Ajout*, *A → Z*, *Récents*, *Temps de jeu*, *En cours*, *Metacritic*).
- **Métadonnées & jaquettes automatiques en français (Steam + GOG + cache local 0 ms)** :
  - pré-chargement instantané hors-ligne depuis `Steam/appcache/librarycache/<appid>/` (y compris les sous-dossiers hashés Steam 2025+) ;
  - enrichissement complet via **Steam Store API (`l=french`)** et repli automatique **GOG Catalog API (`fr-FR`)** (affiche `2:3` + bannière horizontale, résumé, genres, studio, date de sortie, Metacritic, fiche détaillée `ℹ Infos`).
- **Détection étendue des bibliothèques Linux** :
  - scan automatique de **Steam** (natif, `.deb` Debian, Flatpak, Snap, disques externes `libraryfolders.vdf`), **Heroic Games Launcher**, **Lutris** (YAML natif + Flatpak), **Bottles** (`bottle.yml` natif + Flatpak) et **Faugus Launcher** ;
  - filtrage renforcé des exécutables parasites (EasyAntiCheat, BattlEye, CrashPad, stubs `*_protected.exe`) et pédagogie dédiée pour les jeux Steam téléchargés en binaire Linux ELF natif.
- **Écosystème gaming Linux intégré par jeu (`⚙ Options → 🎛 Options de lancement`)** :
  - support optionnel d'**`umu-run`** (exécution Proton dans le conteneur unifié *Steam Linux Runtime* hors Steam), **`gamemoderun`** (Feral GameMode) et **`MangoHud`** (`MANGOHUD=1`) activables individuellement par jeu ;
  - arguments CLI personnalisés et variables d'environnement `CLE=VALEUR` par jeu (ex. `PROTON_ENABLE_NVAPI=1 DXVK_ASYNC=1`) ;
  - suivi automatique du **temps de jeu cumulé**, de la date de dernière session (via un observateur détaché survivant à la fermeture de la fenêtre), de la **taille disque réelle du préfixe** et bouton de **réinitialisation propre du préfixe** avec sauvegarde préalable de la progression.
- **Synchronisation des sauvegardes protégée contre l'écrasement** :
  - comparaison automatique des horodatages (`mtime`) avant un `pull` depuis Steam : si les sauvegardes locales de Copy Launcher sont plus récentes, une alerte interactive propose de conserver la progression locale, d'importer Steam ou de lancer sans synchro ;
  - snapshot automatique de secours dans `<root>/backups/<clé>/pre_sync/` avant tout remplacement.
- **Mise à jour interactive GTK4 & sécurité renforcée** :
  - vérification cryptographique **SHA-256 obligatoire** (`SHA256SUMS` et digest API GitHub) avant toute élévation Polkit (`pkexec`), remplacement atomique du binaire ou installation de l'archive Impulse (`Impulse.zip`) ;
  - extraction confinée anti-*Zip-Slip* (rejet des liens symboliques) pour les archives de trainers FLiNG ;
  - prise en charge native d'**Arch Linux / CachyOS** (`.pkg.tar.xz` via `pacman -U`), **Debian / Ubuntu** (`.deb`), **Fedora / openSUSE** (`.rpm`), **Solus** (`.eopkg`), de l'archive portable et du binaire autonome.

## Dossier de données

Contient `games.json`, `prefixes/`, `trainers/`, `metadata/`, `backups/`, `impulse/` et `logs/` (ainsi que `bin/` et `LISEZMO.txt` dans la distribution portable).

Ordre de détection au lancement :

1. `COPY_LAUNCHER_HOME=<chemin>` (variable d'environnement, prioritaire) ;
2. dossier choisi dans l'interface (**📁 Données**), enregistré dans `~/.config/copy_launcher/config.json` ;
3. dossier du programme ou son parent s'il contient `games.json` ou `prefixes/` (distribution portable `cl_dist_<version>/`) ;
4. `~/.copy_launcher` (défaut) — ou l'ancien emplacement `~/.local/share/copy_launcher` s'il contient déjà des données.

> **Note :** Les commandes CLI en lecture seule (`--help`, `--version`, `--scan`, `--check-deps`, `--data-root`, `--check-update`) n'écrivent rien sur le disque et ne créent pas `~/.copy_launcher` tant qu'aucune session graphique ou aucun lancement de jeu n'a démarré.

Les **données Impulse** (session Wand, réglages, tables et navigateur WebView2) restent partagées entre tous les jeux et tous les dossiers de données dans `~/.config/copy_launcher/impulse_data/` (reliées à chaque préfixe via `AppData/Roaming/wemod`, `AppData/Local/Wand` et `AppData/Local/Impulse`). Impulse remplace l'ancien WeMod/Wand, devenu payant : il lance les trainers Wand/WeMod et les tables Cheat Engine via `https://github.com/tweak-for-me/impulse`.

> **Limitation connue (Impulse 0.16.0 sous Proton) :** le trainer s'attache et s'initialise bien dans le jeu, mais les options sont refusées par Impulse avec `trainer refused <option>: no verdict for <option> in 5s`, alors que le trainer confirme l'application 7 à 9 s plus tard (`set to 1 by client` → `set to 1 by trainer`). Cause : le délai de 5 s codé en dur dans Impulse (`COMMAND_WITHIN = Duration::from_secs(5)`, `crates/wand/src/tophat/session/mod.rs`) est plus court que le cycle de polling de trainerlib sous Wine. Non corrigeable côté Copy Launcher ; suivi upstream : [tweak-for-me/impulse#149](https://github.com/tweak-for-me/impulse/issues/149). En attendant, les tables Cheat Engine restent une alternative.

## Installation

### Arch Linux / CachyOS / Manjaro / EndeavourOS

```sh
curl -fsSL -O https://github.com/papycopy/copy_launcher/releases/download/v1.3.0/copy_launcher-1.3.0-1-x86_64.pkg.tar.xz
sudo pacman -U ./copy_launcher-1.3.0-1-x86_64.pkg.tar.xz
```

Un fichier `packaging/arch/PKGBUILD` est également fourni dans le dépôt pour compiler et installer localement via `makepkg -si`.

### Debian / Ubuntu / Linux Mint / Zorin OS

```sh
curl -fsSL -O https://github.com/papycopy/copy_launcher/releases/download/v1.3.0/copy_launcher_1.3.0-1_amd64.deb
sudo apt install ./copy_launcher_1.3.0-1_amd64.deb
```

### Fedora / RHEL / openSUSE / Bazzite

```sh
sudo dnf -y install https://github.com/papycopy/copy_launcher/releases/download/v1.3.0/copy_launcher-1.3.0-1.x86_64.rpm
```

### Solus

```sh
sudo eopkg -y install https://github.com/papycopy/copy_launcher/releases/download/v1.3.0/copy_launcher-1.3.0-1-1-x86_64.eopkg
```

Dépendances runtime : GTK4 (`gtk4` sur Arch/Fedora, `libgtk-4-1` sur Debian/Ubuntu, `libgtk-4` sur Solus), `curl` et `unzip`.

## Utilisation en ligne de commande

```sh
copy_launcher                         # ouvre l'interface GTK4 (ou remet la fenêtre existante au premier plan)
copy_launcher <jeu.exe>               # lance directement un jeu avec son préfixe dédié
copy_launcher --version               # affiche la version actuelle (1.3.0)
copy_launcher --check-deps            # vérifie les dépendances runtime et outils gaming (Proton, UMU, MangoHud…)
copy_launcher --install-deps          # installe uniquement les dépendances runtime manquantes
copy_launcher --scan                  # liste les jeux détectés (Steam/Heroic/Lutris/Bottles/Faugus)
copy_launcher --sync-check <jeu.exe>  # diagnostique les dossiers de sauvegardes Steam ↔ lanceur
copy_launcher --find-trainer <titre>  # recherche les trainers FLiNG correspondants
copy_launcher --data-root             # affiche le dossier de données actif
copy_launcher --move-data-root <dir>  # déplace les données vers un autre dossier
copy_launcher --check-update          # vérifie la disponibilité d'une mise à jour sur GitHub
copy_launcher --help
```

## Compilation et génération des paquets

Prérequis de compilation : toolchain **Rust `stable` >= 1.89** (`edition = "2024"`), `pkg-config` et en-têtes **GTK4 >= 4.10** (`gtk4` sur Arch/CachyOS, `libgtk-4-dev` sur Debian/Ubuntu, `gtk4-devel` sur Fedora, `libgtk-4-devel` sur Solus).

```sh
cargo test --locked
cargo clippy --all-targets --locked -- -D warnings
cargo build --release --locked
python3 build_pkg.py    # génère dist/*.deb, dist/*.eopkg, dist/*.rpm et dist/*.pkg.tar.xz
```

`build_pkg.py` fonctionne en **Python 3 pur** (zéro dépendance externe : ni `dpkg-deb`, ni `rpmbuild`, ni `makepkg` requis pour générer les 4 formats système).

## Licence

GPL-3.0-or-later (voir `LICENSE`).

## Remerciements

Un grand merci aux contributeurs et Qwen4 🤖
