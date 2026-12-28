// ============================================================================
// wemod/dotnet.rs — préparation idempotente du préfixe Proton pour WeMod :
//   .NET Framework 4.8 (ndp48 hors-ligne), matérialisation des liens Proton,
//   polices Windows (Tahoma/Marlett…), registre .NET et provisionnement
//   automatique de `mscoree.dll` natif Microsoft (x86 & x64, vérifié SHA-256).
// ============================================================================

use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::Duration;

use anyhow::{Context, Result};

use super::download::curl_to;
use super::wemod_root;
use crate::config::{AppRoot, Game};

const NDP48_URL: &str = "https://download.visualstudio.microsoft.com/download/pr/7afca223-55d2-470a-8edc-6a1739ae3252/abd170b4b0ec15ad0222a809b761a036/ndp48-x86-x64-allos-enu.exe";
const MAX_NDP48_TRIES: u32 = 3;

/// Redistribuable officiel Microsoft .NET Framework 4.0 contenant les binaires
/// `mscoree.dll` natifs (`_003_mscoree_dll_amd64` et `_003_mscoree_dll_x86`),
/// absents de l'installateur de mise à niveau `.NET 4.8` (`ndp48`).
const DOTNET40_URL: &str = "https://download.microsoft.com/download/9/5/A/95A9616B-7A37-4AF6-BC36-D6EA96C8DAAE/dotNetFx40_Full_x86_x64.exe";
const DOTNET40_SHA256: &str = "65e064258f2e418816b304f646ff9e87af101e4c9552ab064bb74d281c38659f";
const MSCOREE_X64_SHA256: &str = "93077039e6606decda91ea85e785227e0aeecf01356f257c35fce1446b0a0c91";
const MSCOREE_X86_SHA256: &str = "24d1919b63ed444f5c6629626c239ec78a5bb7a3f29b154feea03a6fb8f26148";

/// Diagnostic unifié de l'état .NET / Proton d'un préfixe (`compatdata/pfx`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PrefixHealth {
    fresh_prefix: bool,
    ndp48_installed: bool,
    mscoree_ready: bool,
}

impl PrefixHealth {
    fn inspect(pfx: &Path) -> Self {
        let fresh_prefix = !pfx.join("creation_sync_guard").is_file();
        let marker = pfx.join(".wemod_installer").is_file()
            || pfx.join(".copy_launcher_wemod_deps").is_file();
        let files = pfx
            .join("drive_c/windows/Microsoft.NET/Framework/v4.0.30319/mscorlib.dll")
            .is_file()
            && pfx
                .join("drive_c/windows/Microsoft.NET/Framework64/v4.0.30319/mscorlib.dll")
                .is_file();
        let mscoree_ready = is_native_mscoree(&pfx.join("drive_c/windows/system32/mscoree.dll"))
            && is_native_mscoree(&pfx.join("drive_c/windows/syswow64/mscoree.dll"));
        Self {
            fresh_prefix,
            ndp48_installed: marker && files,
            mscoree_ready,
        }
    }

    fn fully_ready(self) -> bool {
        !self.fresh_prefix && self.ndp48_installed && self.mscoree_ready
    }
}

/// Vrai si le lancement WeMod de ce jeu nécessitera une préparation du préfixe.
pub fn needs_first_setup(root: &AppRoot, game: &Game) -> bool {
    let pfx = root.game_prefix(&game.exe).join("compatdata/pfx");
    !PrefixHealth::inspect(&pfx).fully_ready()
}

/// Installe ou répare les prérequis .NET 4.8, polices et `mscoree.dll` du préfixe.
pub(super) fn ensure_prefix_deps(
    root: &AppRoot,
    game: &Game,
    prefix_dir: &Path,
    proton_choice: Option<&Path>,
) -> Result<()> {
    let pfx = prefix_dir.join("compatdata/pfx");
    std::fs::create_dir_all(&pfx).context("création du dossier du préfixe .NET")?;
    let proton = proton_choice
        .map(Path::to_path_buf)
        .or_else(crate::prefix::find_proton)
        .context("aucun Proton trouvé pour installer .NET (WeMod)")?;
    let bindir = proton
        .parent()
        .map(|d| d.join("files/bin"))
        .context("chemin Proton inattendu")?;
    let wine = bindir.join("wine");

    let health = PrefixHealth::inspect(&pfx);
    let tries_file = pfx.join(".copy_launcher_ndp48_tries");
    let tries: u32 = std::fs::read_to_string(&tries_file)
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0);

    if health.ndp48_installed {
        let _ = std::fs::remove_file(&tries_file);
    } else if tries < MAX_NDP48_TRIES {
        install_ndp48(root, prefix_dir, &pfx, &wine, &tries_file, tries)?;
    }

    ensure_mscoree(&pfx, root, game, &wine, prefix_dir)?;
    ensure_font_links(&proton, &pfx);
    ensure_netfx_registry(&wine, &pfx)?;
    ensure_system_fonts(&wine, &pfx);

    if health.fresh_prefix {
        finalize_fresh_proton_prefix(&proton, &bindir, &wine, prefix_dir, &pfx);
        // Re-vérifie mscoree et les clés registre après l'initialisation Proton
        ensure_mscoree(&pfx, root, game, &wine, prefix_dir)?;
        ensure_netfx_registry(&wine, &pfx)?;
    }
    Ok(())
}

fn is_valid_pe_installer(path: &Path, min_bytes: u64) -> bool {
    let Ok(md) = std::fs::metadata(path) else {
        return false;
    };
    if !md.is_file() || md.len() < min_bytes {
        return false;
    }
    let mut head = [0u8; 2];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok()
        && &head == b"MZ"
}

fn install_ndp48(
    root: &AppRoot,
    prefix_dir: &Path,
    pfx: &Path,
    wine: &Path,
    tries_file: &Path,
    tries: u32,
) -> Result<()> {
    let ndp = wemod_root(root).join("ndp48-x86-x64-allos-enu.exe");
    if !is_valid_pe_installer(&ndp, 50 * 1024 * 1024) {
        let _ = std::fs::remove_file(&ndp);
        std::fs::create_dir_all(wemod_root(root))?;
        let tmp_ndp = wemod_root(root).join(format!(".ndp48.tmp.{}", std::process::id()));
        curl_to(NDP48_URL, &tmp_ndp).context("téléchargement de .NET 4.8")?;
        if !is_valid_pe_installer(&tmp_ndp, 50 * 1024 * 1024) {
            let _ = std::fs::remove_file(&tmp_ndp);
            anyhow::bail!("archive .NET 4.8 téléchargée invalide ou tronquée");
        }
        std::fs::rename(&tmp_ndp, &ndp).context("enregistrement atomique de ndp48")?;
    }
    let step = |args: &[&str]| -> Result<ExitStatus> {
        let mut c = Command::new(wine);
        c.args(args)
            .env("WINEPREFIX", pfx)
            .env("WINEDLLOVERRIDES", "fusion=b");
        crate::prefix::redirect_to_log(&mut c, prefix_dir);
        c.status()
            .with_context(|| format!("lancement de wine {args:?}"))
    };

    materialize_dotnet_symlinks(pfx);
    let _ = step(&["winecfg", "-v", "win7"]);
    let ndp_s = ndp.to_string_lossy().into_owned();
    let st = step(&[&ndp_s, "/q", "/norestart"])?;
    let code = st.code().unwrap_or(-1);
    let _ = std::fs::write(tries_file, format!("{}\n", tries + 1));
    let _ = step(&["winecfg", "-v", "win10"]);

    if code != 0 && code != 194 && code != 3010 {
        anyhow::bail!("installation de .NET 4.8 échouée (code {code})");
    }
    let _ = std::fs::write(pfx.join(".copy_launcher_wemod_deps"), "ndp48\n");
    Ok(())
}

fn finalize_fresh_proton_prefix(
    proton: &Path,
    bindir: &Path,
    wine: &Path,
    prefix_dir: &Path,
    pfx: &Path,
) {
    let ws = bindir.join("wineserver");
    let flush = || {
        if ws.is_file() {
            let _ = Command::new(&ws)
                .arg("-k")
                .env("WINEPREFIX", pfx)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            std::thread::sleep(Duration::from_millis(1200));
        }
    };
    flush();
    if let Some(compat) = pfx.parent() {
        let dummy = pfx.join("drive_c/windows/system32/attrib.exe");
        let mut c = Command::new(proton);
        c.arg("run")
            .arg(&dummy)
            .env("STEAM_COMPAT_DATA_PATH", compat)
            .env("WINEPREFIX", pfx)
            .env(
                "STEAM_COMPAT_CLIENT_INSTALL_PATH",
                crate::prefix::steam_install_path(),
            )
            .env("MANGOHUD", "0");
        crate::prefix::redirect_to_log(&mut c, prefix_dir);
        let _ = c.status();
    }
    ensure_font_links(proton, pfx);
    ensure_system_fonts(wine, pfx);
    flush();
}

/// Convertit les liens symboliques `Microsoft.NET` créés par Proton en vrais fichiers
/// pour éviter l'erreur MSI `FDICopy failed` (code 67) lors de l'extraction de `ndp48`.
fn materialize_dotnet_symlinks(pfx: &Path) {
    fn walk(dir: &Path) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(md) = std::fs::symlink_metadata(&p) else {
                continue;
            };
            if md.file_type().is_symlink() {
                let Ok(target) = std::fs::read_link(&p) else {
                    continue;
                };
                let abs = if target.is_absolute() {
                    target
                } else {
                    p.parent().map(|d| d.join(&target)).unwrap_or(target)
                };
                if abs.is_file() {
                    let _ = std::fs::remove_file(&p);
                    let _ = std::fs::copy(&abs, &p);
                }
            } else if md.file_type().is_dir() {
                walk(&p);
            }
        }
    }
    let dir = pfx.join("drive_c/windows/Microsoft.NET");
    if dir.is_dir() {
        walk(&dir);
    }
}

fn ensure_font_links(proton: &Path, pfx: &Path) {
    let Some(files) = proton.parent().map(|tool| tool.join("files")) else {
        return;
    };
    let fonts = pfx.join("drive_c/windows/Fonts");
    if std::fs::create_dir_all(&fonts).is_err() {
        return;
    }
    for dir in [files.join("share/fonts"), files.join("share/wine/fonts")] {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            let is_font = p
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.eq_ignore_ascii_case("ttf") || s.eq_ignore_ascii_case("ttc"));
            if !is_font {
                continue;
            }
            let link = fonts.join(e.file_name());
            if std::fs::symlink_metadata(&link).is_err() {
                let _ = std::os::unix::fs::symlink(&p, &link);
            }
        }
    }
}

fn ensure_system_fonts(wine: &Path, pfx: &Path) {
    const FONTS: [(&str, &str); 7] = [
        ("Marlett (TrueType)", "marlett.ttf"),
        ("Microsoft Yahei (TrueType)", "msyh.ttf"),
        ("Symbol (TrueType)", "symbol.ttf"),
        ("Tahoma (TrueType)", "tahoma.ttf"),
        ("Tahoma Bold (TrueType)", "tahomabd.ttf"),
        ("Webdings (TrueType)", "webdings.ttf"),
        ("Wingdings (TrueType)", "wingding.ttf"),
    ];
    let reg_path = pfx.join(".copy_launcher_fonts.reg");
    let mut reg = String::from(
        "REGEDIT4\r\n\r\n[HKEY_LOCAL_MACHINE\\Software\\Microsoft\\Windows NT\\CurrentVersion\\Fonts]\r\n",
    );
    for (name, file) in FONTS {
        reg.push_str(&format!("\"{name}\"=\"{file}\"\r\n"));
    }
    if std::fs::write(&reg_path, reg).is_err() {
        return;
    }
    let win_path = format!("Z:{}", reg_path.display().to_string().replace('/', "\\"));
    let _ = Command::new(wine)
        .args(["reg", "import", &win_path])
        .env("WINEPREFIX", pfx)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = std::fs::remove_file(&reg_path);
}

fn ensure_netfx_registry(wine: &Path, pfx: &Path) -> Result<()> {
    let reg = |args: &[&str]| {
        let _ = Command::new(wine)
            .args(args)
            .env("WINEPREFIX", pfx)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    };
    reg(&[
        "reg",
        "add",
        r"HKLM\Software\Microsoft\.NETFramework",
        "/v",
        "InstallRoot",
        "/t",
        "REG_SZ",
        "/d",
        r"C:\windows\Microsoft.NET\Framework64\",
        "/f",
    ]);
    reg(&[
        "reg",
        "add",
        r"HKLM\Software\Microsoft\.NETFramework",
        "/v",
        "OnlyUseLatestCLR",
        "/t",
        "REG_DWORD",
        "/d",
        "1",
        "/f",
    ]);
    reg(&[
        "reg",
        "add",
        r"HKLM\Software\Wow6432Node\Microsoft\.NETFramework",
        "/v",
        "InstallRoot",
        "/t",
        "REG_SZ",
        "/d",
        r"C:\windows\Microsoft.NET\Framework\",
        "/f",
    ]);
    reg(&[
        "reg",
        "add",
        r"HKLM\Software\Wow6432Node\Microsoft\.NETFramework",
        "/v",
        "OnlyUseLatestCLR",
        "/t",
        "REG_DWORD",
        "/d",
        "1",
        "/f",
    ]);
    reg(&[
        "reg",
        "add",
        r"HKCU\Software\Wine\DllOverrides",
        "/v",
        "*mscoree",
        "/t",
        "REG_SZ",
        "/d",
        "native",
        "/f",
    ]);
    Ok(())
}

/// Détecte un `mscoree.dll` Microsoft natif (>= 200 Ko, sans signature `"Wine builtin DLL"`)
/// en utilisant un tampon sur la pile (zéro allocation sur le tas).
fn is_native_mscoree(p: &Path) -> bool {
    const SIG: &[u8; 16] = b"Wine builtin DLL";
    let Ok(md) = std::fs::symlink_metadata(p) else {
        return false;
    };
    if md.file_type().is_symlink() || md.len() < 200_000 {
        return false;
    }
    let Ok(mut file) = std::fs::File::open(p) else {
        return false;
    };
    let mut chunk = [0u8; 8192];
    let mut scanned = 0usize;
    let mut overlap = [0u8; 15];
    let mut overlap_len = 0usize;

    while scanned < 65_536 {
        let Ok(n) = file.read(&mut chunk) else { break };
        if n == 0 {
            break;
        }
        if overlap_len > 0 {
            let mut seam = [0u8; 30];
            seam[..overlap_len].copy_from_slice(&overlap[..overlap_len]);
            let take = n.min(15);
            seam[overlap_len..overlap_len + take].copy_from_slice(&chunk[..take]);
            if seam[..overlap_len + take].windows(16).any(|w| w == SIG) {
                return false;
            }
        }
        if chunk[..n].windows(16).any(|w| w == SIG) {
            return false;
        }
        if n >= 15 {
            overlap.copy_from_slice(&chunk[n - 15..n]);
            overlap_len = 15;
        } else {
            overlap_len = 0;
        }
        scanned += n;
    }
    true
}

/// Cache permanent de `mscoree.dll` natif dans `<root>/wemod/mscoree/{system32,syswow64}/mscoree.dll`.
fn cached_mscoree_path(root: &AppRoot, sub: &str) -> PathBuf {
    wemod_root(root)
        .join("mscoree")
        .join(sub)
        .join("mscoree.dll")
}

fn mscoree_sources(root: &AppRoot, game: &Game) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut push = |p: PathBuf| {
        if p.is_dir() && seen.insert(p.clone()) {
            out.push(p);
        }
    };
    if let Some(p) = crate::sync::resolve_steam_prefix(&game.exe) {
        push(p);
    }
    if let Ok(rd) = std::fs::read_dir(root.0.join("prefixes")) {
        for e in rd.flatten() {
            push(e.path().join("compatdata/pfx"));
        }
    }
    for lib in crate::prefix::steam_libraries() {
        if let Ok(rd) = std::fs::read_dir(lib.join("steamapps/compatdata")) {
            for e in rd.flatten() {
                push(e.path().join("pfx"));
            }
        }
    }
    out
}

fn copy_dll_replacing_symlink(src: &Path, target: &Path) -> Result<()> {
    if std::fs::symlink_metadata(target).is_ok() {
        let _ = std::fs::remove_file(target);
    }
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = target.with_extension(format!("dll.tmp.{}", std::process::id()));
    std::fs::copy(src, &tmp)
        .with_context(|| format!("copie de {} vers {}", src.display(), target.display()))?;
    std::fs::rename(&tmp, target)
        .with_context(|| format!("installation atomique de {}", target.display()))?;
    Ok(())
}

/// Télécharge `dotNetFx40_Full_x86_x64.exe` (vérifié par SHA-256), extrait les deux
/// `mscoree.dll` natifs (`amd64` et `x86`) via `7z`/`cabextract` ou via `wine` +
/// `extrac32.exe` (zéro dépendance Linux externe), vérifie leurs empreintes SHA-256
/// et les met en cache dans `<root>/wemod/mscoree/{system32,syswow64}/mscoree.dll`.
fn provision_native_mscoree_cache(
    root: &AppRoot,
    pfx: &Path,
    wine: &Path,
    prefix_dir: &Path,
) -> Result<()> {
    let cache_x64 = cached_mscoree_path(root, "system32");
    let cache_x86 = cached_mscoree_path(root, "syswow64");
    if is_native_mscoree(&cache_x64) && is_native_mscoree(&cache_x86) {
        return Ok(());
    }

    let wroot = wemod_root(root);
    std::fs::create_dir_all(&wroot)?;
    let fx40 = wroot.join("dotNetFx40_Full_x86_x64.exe");

    let fx40_valid = is_valid_pe_installer(&fx40, 40 * 1024 * 1024)
        && crate::crypto::sha256_file(&fx40).is_ok_and(|h| h.eq_ignore_ascii_case(DOTNET40_SHA256));

    if !fx40_valid {
        let _ = std::fs::remove_file(&fx40);
        crate::prefix::append_log(
            prefix_dir,
            "Téléchargement de mscoree.dll natif (redistribuable Microsoft .NET 4.0)…\n",
        );
        let tmp_fx = wroot.join(format!(".dotnet40.tmp.{}", std::process::id()));
        curl_to(DOTNET40_URL, &tmp_fx)
            .context("téléchargement du redistribuable Microsoft .NET 4.0 (mscoree.dll)")?;
        let actual_sha = crate::crypto::sha256_file(&tmp_fx)?;
        if !actual_sha.eq_ignore_ascii_case(DOTNET40_SHA256) {
            let _ = std::fs::remove_file(&tmp_fx);
            anyhow::bail!(
                "empreinte SHA-256 invalide pour dotNetFx40_Full_x86_x64.exe (obtenu : {actual_sha})"
            );
        }
        std::fs::rename(&tmp_fx, &fx40)?;
    }

    let stage = pfx
        .join("drive_c")
        .join(format!("cl_mscoree_stage_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&stage);
    std::fs::create_dir_all(&stage)?;

    let extracted_x64 = stage.join("_003_mscoree_dll_amd64");
    let extracted_x86 = stage.join("_003_mscoree_dll_x86");

    // 1) Chemin rapide Linux natif si `7z` / `7zz` / `7za` est présent (~0.2 s)
    let mut extracted = false;
    for seven_z in ["7z", "7zz", "7za"] {
        if !crate::deps::have(seven_z) {
            continue;
        }
        let o_arg = format!("-o{}", stage.display());
        let ok_mzz = Command::new(seven_z)
            .args(["e", "-y", &o_arg])
            .arg(&fx40)
            .arg("netfx_Core.mzz")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        let mzz = stage.join("netfx_Core.mzz");
        if ok_mzz && mzz.is_file() {
            let ok_dlls = Command::new(seven_z)
                .args(["e", "-y", &o_arg])
                .arg(&mzz)
                .args(["_003_mscoree_dll_amd64", "_003_mscoree_dll_x86"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            if ok_dlls && extracted_x64.is_file() && extracted_x86.is_file() {
                extracted = true;
                break;
            }
        }
    }

    // 2) Repli universel zéro-dépendance via l'extracteur SFX intégré + `extrac32.exe` de Wine
    if !extracted {
        let stage_name = stage
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let win_stage = format!(r"C:\{stage_name}");
        let x_arg = format!("/x:{win_stage}");
        let mut sfx = Command::new(wine);
        sfx.arg(&fx40)
            .args([&x_arg, "/q"])
            .env("WINEPREFIX", pfx)
            .env("WINEDEBUG", "-all");
        crate::prefix::redirect_to_log(&mut sfx, prefix_dir);
        let _ = sfx.status();

        if stage.join("netfx_Core.mzz").is_file() {
            let win_mzz = format!(r"{win_stage}\netfx_Core.mzz");
            if crate::deps::have("cabextract") {
                let _ = Command::new("cabextract")
                    .args(["-q", "-d"])
                    .arg(&stage)
                    .args(["-F", "_003_mscoree_dll_*"])
                    .arg(stage.join("netfx_Core.mzz"))
                    .status();
            } else {
                let mut cab = Command::new(wine);
                cab.args([
                    "extrac32",
                    "/Y",
                    "/E",
                    &win_mzz,
                    "/L",
                    &win_stage,
                    "_003_mscoree_dll_amd64",
                    "_003_mscoree_dll_x86",
                ])
                .env("WINEPREFIX", pfx)
                .env("WINEDEBUG", "-all");
                crate::prefix::redirect_to_log(&mut cab, prefix_dir);
                let _ = cab.status();
            }
        }
    }

    let valid_dlls = extracted_x64.is_file()
        && extracted_x86.is_file()
        && crate::crypto::sha256_file(&extracted_x64)
            .is_ok_and(|h| h.eq_ignore_ascii_case(MSCOREE_X64_SHA256))
        && crate::crypto::sha256_file(&extracted_x86)
            .is_ok_and(|h| h.eq_ignore_ascii_case(MSCOREE_X86_SHA256));

    if !valid_dlls {
        let _ = std::fs::remove_dir_all(&stage);
        anyhow::bail!("impossible d'extraire ou de vérifier mscoree.dll natif depuis .NET 4.0");
    }

    copy_dll_replacing_symlink(&extracted_x64, &cache_x64)?;
    copy_dll_replacing_symlink(&extracted_x86, &cache_x86)?;
    let _ = std::fs::remove_dir_all(&stage);
    // Libère les ~48 Mo de l'archive .NET 4.0 une fois les deux DLL (< 750 Ko) mises en cache
    let _ = std::fs::remove_file(&fx40);
    Ok(())
}

fn ensure_mscoree(
    pfx: &Path,
    root: &AppRoot,
    game: &Game,
    wine: &Path,
    prefix_dir: &Path,
) -> Result<()> {
    let targets = [
        (pfx.join("drive_c/windows/system32/mscoree.dll"), "system32"),
        (pfx.join("drive_c/windows/syswow64/mscoree.dll"), "syswow64"),
    ];
    if targets.iter().all(|(p, _)| is_native_mscoree(p)) {
        return Ok(());
    }

    // 1) Tente d'abord le cache local `<root>/wemod/mscoree/` ou un préfixe existant
    let sources = mscoree_sources(root, game);
    for (target, sub) in &targets {
        if is_native_mscoree(target) {
            continue;
        }
        let cached = cached_mscoree_path(root, sub);
        if is_native_mscoree(&cached) && copy_dll_replacing_symlink(&cached, target).is_ok() {
            continue;
        }
        for src_pfx in &sources {
            let src = src_pfx
                .join("drive_c/windows")
                .join(sub)
                .join("mscoree.dll");
            if is_native_mscoree(&src) {
                let _ = copy_dll_replacing_symlink(&src, &cached);
                if copy_dll_replacing_symlink(&src, target).is_ok() {
                    break;
                }
            }
        }
    }

    if targets.iter().all(|(p, _)| is_native_mscoree(p)) {
        return Ok(());
    }

    // 2) Aucun préfixe du poste ne possède encore `mscoree.dll` natif :
    //    provisionnement automatique depuis le redistribuable officiel Microsoft .NET 4.0
    provision_native_mscoree_cache(root, pfx, wine, prefix_dir)?;
    for (target, sub) in &targets {
        if !is_native_mscoree(target) {
            let cached = cached_mscoree_path(root, sub);
            copy_dll_replacing_symlink(&cached, target)?;
        }
    }

    for (target, _) in &targets {
        if !is_native_mscoree(target) {
            anyhow::bail!(
                "prérequis .NET de WeMod incomplet : mscoree.dll natif absent dans {} (préfixe {})",
                target.display(),
                pfx.display()
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{PrefixHealth, cached_mscoree_path, copy_dll_replacing_symlink, is_native_mscoree};
    use crate::config::AppRoot;

    #[test]
    fn rejects_small_or_wine_builtin_mscoree_and_accepts_native() {
        let dir = std::env::temp_dir().join(format!("cl_mscoree_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let small = dir.join("small.dll");
        std::fs::write(&small, vec![0x90u8; 4096]).unwrap();
        assert!(!is_native_mscoree(&small));

        let mut wine_stub = vec![0u8; 220_000];
        // Place la signature juste à cheval sur la frontière de bloc 8192 octets
        wine_stub[8184..8200].copy_from_slice(b"Wine builtin DLL");
        let builtin = dir.join("builtin.dll");
        std::fs::write(&builtin, &wine_stub).unwrap();
        assert!(!is_native_mscoree(&builtin));

        let native = dir.join("native.dll");
        std::fs::write(&native, vec![0x4Du8; 220_000]).unwrap();
        assert!(is_native_mscoree(&native));

        // Vérifie la distinction ndp48_installed vs mscoree_ready et le remplacement de symlink
        let root = AppRoot(dir.join("root"));
        let pfx = root.0.join("prefixes/Test/compatdata/pfx");
        std::fs::create_dir_all(pfx.join("drive_c/windows/Microsoft.NET/Framework/v4.0.30319"))
            .unwrap();
        std::fs::create_dir_all(pfx.join("drive_c/windows/Microsoft.NET/Framework64/v4.0.30319"))
            .unwrap();
        std::fs::create_dir_all(pfx.join("drive_c/windows/system32")).unwrap();
        std::fs::create_dir_all(pfx.join("drive_c/windows/syswow64")).unwrap();

        std::fs::write(pfx.join(".copy_launcher_wemod_deps"), "ndp48\n").unwrap();
        std::fs::write(
            pfx.join("drive_c/windows/Microsoft.NET/Framework/v4.0.30319/mscorlib.dll"),
            b"ok",
        )
        .unwrap();
        std::fs::write(
            pfx.join("drive_c/windows/Microsoft.NET/Framework64/v4.0.30319/mscorlib.dll"),
            b"ok",
        )
        .unwrap();
        std::os::unix::fs::symlink(&builtin, pfx.join("drive_c/windows/system32/mscoree.dll"))
            .unwrap();

        let h1 = PrefixHealth::inspect(&pfx);
        assert!(h1.ndp48_installed);
        assert!(!h1.mscoree_ready);
        assert!(!h1.fully_ready());

        let c64 = cached_mscoree_path(&root, "system32");
        let c32 = cached_mscoree_path(&root, "syswow64");
        copy_dll_replacing_symlink(&native, &c64).unwrap();
        copy_dll_replacing_symlink(&native, &c32).unwrap();
        copy_dll_replacing_symlink(&c64, &pfx.join("drive_c/windows/system32/mscoree.dll"))
            .unwrap();
        copy_dll_replacing_symlink(&c32, &pfx.join("drive_c/windows/syswow64/mscoree.dll"))
            .unwrap();
        std::fs::write(pfx.join("creation_sync_guard"), b"").unwrap();

        let h2 = PrefixHealth::inspect(&pfx);
        assert!(h2.fully_ready());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
