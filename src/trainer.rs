// ============================================================================
// trainer.rs — Trainer FLiNG (flingtrainer.us) : recherche, téléchargement,
//   extraction et lancement en même temps que le jeu.
//   Chaque jeu possède son dossier trainers/<slug>/ sous la racine du
//   programme (à côté de prefixes/).
// ============================================================================

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Racine des trainers : <projet>/trainers/
pub fn trainers_root(root: &crate::config::AppRoot) -> PathBuf {
    root.0.join("trainers")
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    for ch in s.chars() {
        if ch.is_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch);
        } else if ch.is_whitespace() {
            out.push('-');
        }
    }
    while out.contains("--") {
        out = out.replace("--", "-");
    }
    out.trim_matches('-').to_string()
}

/// Titre de recherche sur FLiNG depuis le nom du jeu.
/// « Onimusha.Way.of.the.Sword » → « Onimusha Way of the Sword » ;
/// « OnimushaWotS » (collé) → ré-espacement aux frontières camelCase.
pub fn search_query(title: &str) -> String {
    // d'abord : ponctuation remplacée par des espaces
    let cleaned = title.replace('.', " ");
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if !collapsed.is_empty() {
        return collapsed;
    }
    // nom collé sans espace : ré-espacer aux frontières camelCase
    tokenize_words(title).join(" ")
}

/// Variantes de recherche haute précision :
/// 1) titre complet normalisé (« Core Keeper »),
/// 2) variante ré-espacée aux frontières camelCase (« CoreKeeper » → « core keeper »),
/// 3) titre de base sans sous-titre / mention d'édition (« Control Ultimate Edition » → « Control »).
///
/// On ne cherche PAS chaque mot court séparément (« Core », « Keeper »), ce qui
/// ramenait des trainers d'autres jeux (« Armored Core VI », « Graveyard Keeper »).
fn query_variants(title: &str) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    let mut push_q = |q: String| {
        let t = q.trim().to_string();
        if !t.is_empty() && !v.iter().any(|s| s.eq_ignore_ascii_case(&t)) {
            v.push(t);
        }
    };

    let base_q = search_query(title);
    push_q(base_q);

    // variante ré-espacée aux frontières camelCase (« OnimushaWotS » → « onimusha wots »)
    let spaced = tokenize_words(title).join(" ");
    push_q(spaced);

    // titre avant ':' ou ' - ' (« The Witcher 3: Wild Hunt » → « The Witcher 3 »)
    for sep in [":", " - ", " – ", " — "] {
        if let Some((head, _)) = title.split_once(sep) {
            let h = search_query(head);
            if h.chars().count() >= 3 {
                push_q(h);
            }
        }
    }

    // titre nettoyé des suffixes d'édition (« Control Ultimate Edition » → « Control »)
    let stripped = strip_edition_words(title);
    if stripped.chars().count() >= 3 {
        push_q(stripped);
    }

    v
}

fn strip_edition_words(title: &str) -> String {
    const EDITION_NOISE: &[&str] = &[
        "ultimate",
        "definitive",
        "complete",
        "edition",
        "remastered",
        "remake",
        "goty",
        "deluxe",
        "enhanced",
        "director",
        "directors",
        "cut",
        "anniversary",
    ];
    let kept: Vec<String> = tokenize_words(title)
        .into_iter()
        .filter(|w| !EDITION_NOISE.contains(&w.as_str()))
        .collect();
    kept.join(" ")
}

/// Dossier du trainer d'un jeu donné (même nom que le préfixe).
pub fn game_trainers_dir(root: &crate::config::AppRoot, exe: &str) -> PathBuf {
    let name = slug(exe);
    trainers_root(root).join(name)
}

fn curl_stdout(url: &str) -> Result<String> {
    let out = Command::new("curl")
        .arg("-L")
        .arg("--max-time")
        .arg("60")
        .arg("-A")
        .arg("CopyLauncher/1.0")
        .arg(url)
        .output()
        .context("curl (recherche trainer)")?;
    if !out.status.success() {
        anyhow::bail!("curl a échoué sur {}", url);
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// Chemin sécurisé (propre à l'utilisateur) pour le cookie-jar Cloudflare de curl
/// (évite un chemin fixe prévisible dans /tmp sur système multi-utilisateur).
fn cookie_jar_path() -> PathBuf {
    if let Some(rt) = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from)
        && rt.is_dir()
    {
        return rt.join("copy_launcher_cf_cookies.txt");
    }
    if let Some(cfg) = crate::config::config_dir() {
        let _ = std::fs::create_dir_all(&cfg);
        return cfg.join("cf_cookies.txt");
    }
    std::env::temp_dir().join(format!(
        "copy_launcher_cf_cookies_{}.txt",
        std::process::id()
    ))
}

fn curl_download(url: &str, dest: &Path, referrer: &str) -> Result<()> {
    let jar = cookie_jar_path();
    let out = Command::new("curl")
        .arg("-L")
        .arg("--max-time")
        .arg("180")
        // le serveur FLiNG exige un Referer et des cookies Cloudflare ; sans,
        // il renvoie 403 (vérifié : -e de la page d'où vient le lien
        // + cookie jar partagés avec la requête de l'article).
        .arg("-A")
        .arg("Mozilla/5.0 (X11; Linux x86_64) Firefox/132.0")
        .arg("-b")
        .arg(&jar)
        .arg("-c")
        .arg(&jar)
        .arg("-e")
        .arg(referrer)
        .arg(url)
        .arg("-o")
        .arg(dest)
        .output()
        .context("curl (téléchargement trainer)")?;
    if !out.status.success() {
        anyhow::bail!("curl a échoué sur {}", url);
    }
    Ok(())
}

fn url_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

/// Extrait (nom, href) de tous les liens <a …href="…"> d'un HTML.
fn html_links(html: &str) -> Vec<(String, String)> {
    let mut v = Vec::new();
    // on découpe d'abord sur '</a>' : chaque tranche contient au plus un lien
    for segment in html.split("</a>") {
        // fin du tag ouvrant <a … (le dernier '>' avant href=)
        let href_pos = match segment.find("href=\"") {
            Some(i) => i,
            None => continue,
        };
        // position du '>' qui ferme le tag ouvrant <a … (avant href)
        let seg = &segment[..href_pos];
        let tag_end = match seg.rfind('>') {
            Some(g) => g,
            // pas de '>' avant href : le '<a' a été découpé par split("</a>")
            // → segment sans frontière fiable : on l'ignore (sinon
            //   &segment[tag_end+1..] déborde et panique)
            None => continue,
        };
        // nom : texte entre le '>' du tag et </a> (ou title="…" sinon)
        let name = {
            let tail = &segment[tag_end + 1..];
            match tail.find("</a") {
                Some(e) => {
                    let txt = tail[..e].trim().to_string();
                    if !txt.is_empty() {
                        txt
                    } else {
                        // sans texte : title="…" dans le tag ouvrant
                        match segment[..href_pos].find("title=\"") {
                            Some(t) => {
                                let ts = &segment[t + 8..];
                                match ts.find('\"') {
                                    Some(e2) => ts[..e2].to_string(),
                                    None => String::new(),
                                }
                            }
                            None => String::new(),
                        }
                    }
                }
                None => {
                    // pas de </a> : nom via title="…"
                    let t = segment.find("title=\"");
                    match t {
                        Some(k) => {
                            let ts = &segment[k + 8..];
                            match ts.find('\"') {
                                Some(e) => ts[..e].to_string(),
                                None => String::new(),
                            }
                        }
                        None => String::new(),
                    }
                }
            }
        };
        let rest = &segment[href_pos + 6..];
        let href = match rest.find('\"') {
            Some(j) => rest[..j].to_string(),
            None => continue,
        };
        if !href.is_empty() {
            v.push((name, href));
        }
    }
    v
}

/// Sites FLiNG : recherche sur flingtrainer.com (le seul qui répond à ?s=),
/// puis fallback sur flingtrainer.us.
const SITES: [&str; 2] = ["https://flingtrainer.com", "https://flingtrainer.us"];

/// Extrait uniquement le HTML des vrais résultats de recherche FLiNG (blocs
/// `<article ...>...</article>`), en excluant totalement la barre latérale
/// « Popular Trainers » / « Recent Posts », l'en-tête et le pied de page.
/// Renvoie une chaîne vide si la page indique « 0 Search results » ou « Nothing Found ».
fn extract_search_results_html(html: &str) -> String {
    if html.contains("0 Search results")
        || html.contains("Nothing Found")
        || html.contains("class=\"no-results")
    {
        return String::new();
    }

    let mut articles = String::new();
    let mut rest = html;
    while let Some(start) = rest.find("<article") {
        let after_start = &rest[start..];
        if let Some(end_rel) = after_start.find("</article>") {
            let end = end_rel + "</article>".len();
            articles.push_str(&after_start[..end]);
            articles.push('\n');
            rest = &after_start[end..];
        } else {
            articles.push_str(after_start);
            break;
        }
    }
    if !articles.is_empty() {
        return articles;
    }

    // Repli si un miroir n'utilise pas <article> : borner à id="content" avant la sidebar
    if let Some(c_idx) = html.find("id=\"content\"") {
        let sub = &html[c_idx..];
        let cut = sub
            .find("Popular Trainers")
            .or_else(|| sub.find("id=\"sidebar\""))
            .unwrap_or(sub.len());
        return sub[..cut].to_string();
    }
    String::new()
}

/// Normalise une URL d'article trainer FLiNG (supprime `#comments`, paramètres superflus).
fn normalize_trainer_page_url(raw_href: &str, site: &str) -> Option<String> {
    let no_frag = raw_href.split('#').next().unwrap_or("").trim();
    if no_frag.is_empty() || !no_frag.contains("-trainer") {
        return None;
    }
    // Exclure les liens de téléchargement/catégorie/tag qui ne sont pas des pages d'articles
    if no_frag.contains("/tag/")
        || no_frag.contains("/category/")
        || no_frag.contains("?replytocom=")
    {
        return None;
    }
    let abs = if no_frag.starts_with('/') {
        format!("{}{}", site, no_frag)
    } else {
        no_frag.to_string()
    };
    Some(abs)
}

/// Cherche les pages d'articles de trainers pour une requête sur FLiNG
/// (uniquement dans la zone des vrais résultats `<article>`, hors sidebar).
pub fn search_titles(query: &str) -> Result<Vec<String>> {
    let mut found: Vec<String> = Vec::new();
    for site in SITES {
        let url = format!("{}/?s={}", site, url_escape(query));
        let body = match curl_stdout(&url) {
            Ok(b) => b,
            Err(_) => continue,
        };
        for page in parse_search_result_pages(&body, site) {
            if !found.contains(&page) {
                found.push(page);
            }
        }
        if !found.is_empty() {
            // flingtrainer.com a répondu avec de vrais résultats : inutile de doubler avec .us
            break;
        }
    }
    Ok(found)
}

fn parse_search_result_pages(html: &str, site: &str) -> Vec<String> {
    let results_html = extract_search_results_html(html);
    if results_html.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<String> = Vec::new();
    for (_t, h) in html_links(&results_html) {
        if let Some(abs) = normalize_trainer_page_url(&h, site)
            && !found.contains(&abs)
        {
            found.push(abs);
        }
    }
    found
}

/// Mots significatifs normalisés d'un titre de jeu (hors articles / suffixes d'édition).
fn significant_title_words(title: &str) -> Vec<String> {
    const STOP: &[&str] = &[
        "the",
        "of",
        "a",
        "an",
        "and",
        "in",
        "on",
        "to",
        "for",
        "at",
        "by",
        "et",
        "de",
        "du",
        "des",
        "la",
        "le",
        "les",
        "edition",
        "ultimate",
        "definitive",
        "complete",
        "remastered",
        "goty",
        "deluxe",
        "enhanced",
        "director",
        "directors",
        "cut",
    ];
    let norm = |s: &str| {
        s.to_lowercase()
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
    };
    let all: Vec<String> = tokenize_words(title)
        .into_iter()
        .map(|w| norm(&w))
        .filter(|w| !w.is_empty())
        .collect();
    let filtered: Vec<String> = all
        .iter()
        .filter(|w| !STOP.contains(&w.as_str()))
        .cloned()
        .collect();
    if filtered.is_empty() { all } else { filtered }
}

/// Mots normalisés du slug d'une URL FLiNG, nettoyés du suffixe `-trainer` et
/// d'un éventuel identifiant numérique final (`...-trainer-16095388215`).
fn trainer_slug_words(page: &str) -> Vec<String> {
    let norm = |s: &str| {
        s.to_lowercase()
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
    };
    let tail = page.split('#').next().unwrap_or(page).trim_end_matches('/');
    let slug = tail.rsplit('/').next().unwrap_or("").to_lowercase();
    let mut parts: Vec<String> = slug
        .split('-')
        .map(norm)
        .filter(|w| !w.is_empty())
        .collect();
    // Retire un éventuel timestamp numérique final après "trainer" (> 5 chiffres)
    if parts
        .last()
        .is_some_and(|last| last.len() >= 6 && last.bytes().all(|b| b.is_ascii_digit()))
    {
        parts.pop();
    }
    if parts.last().is_some_and(|last| last == "trainer") {
        parts.pop();
    }
    parts
}

/// Vrai si au moins un mot significatif de `query` apparaît dans le slug de `page`
/// (filtre souple pour la recherche manuelle « 🔎 Trainer »).
fn has_any_query_word_match(query: &str, page: &str) -> bool {
    let qwords = significant_title_words(query);
    let swords = trainer_slug_words(page);
    if qwords.is_empty() || swords.is_empty() {
        return false;
    }
    qwords.iter().any(|qw| {
        swords
            .iter()
            .any(|sw| sw == qw || (qw.len() >= 4 && sw.starts_with(qw)))
    })
}

/// Validation stricte pour l'association AUTOMATIQUE d'un trainer à un jeu :
/// empêche totalement d'associer « Graveyard Keeper » ou « Armored Core VI » à
/// « Core Keeper », ou « Palworld » à « Chasm ».
pub fn is_confident_trainer_match(title: &str, page: &str) -> bool {
    let sig = significant_title_words(title);
    let slug_all = trainer_slug_words(page);
    if sig.is_empty() || slug_all.is_empty() {
        return false;
    }
    const SLUG_IGNORE: &[&str] = &[
        "the",
        "of",
        "a",
        "an",
        "and",
        "in",
        "on",
        "to",
        "for",
        "edition",
        "ultimate",
        "definitive",
        "complete",
        "remastered",
        "remake",
        "goty",
        "deluxe",
        "enhanced",
        "director",
        "directors",
        "cut",
        "anniversary",
        "early",
        "access",
        "hd",
        "redux",
    ];
    const SEQUEL_TOKENS: &[&str] = &["2", "3", "4", "5", "6", "ii", "iii", "iv", "v", "vi"];

    let slug_sig: Vec<&String> = slug_all
        .iter()
        .filter(|w| !SLUG_IGNORE.contains(&w.as_str()))
        .collect();

    let extra_words: Vec<&&String> = slug_sig.iter().filter(|w| !sig.contains(w)).collect();
    // Empêche d'associer une suite numérotée au premier opus (« Hades » ≠ « Hades II »)
    if extra_words
        .iter()
        .any(|w| SEQUEL_TOKENS.contains(&w.as_str()))
    {
        return false;
    }

    let matched = sig.iter().filter(|w| slug_all.contains(w)).count();
    let extra = extra_words.len();

    let ok = match sig.len() {
        1 => {
            // Titre à 1 mot (ex. « Chasm », « Control », « Hades ») : hors mots
            // d'édition déjà filtrés par SLUG_IGNORE, aucun mot étranger n'est
            // autorisé (« Chasm » ≠ « Chasm Crawl », « Doom » ≠ « Doom Eternal »).
            matched == 1 && extra == 0
        }
        2 => {
            // Titre à 2 mots significatifs (ex. « Core Keeper ») : les 2 mots
            // doivent être présents, avec au plus 1 qualificatif additionnel.
            matched == 2 && extra <= 1
        }
        n => {
            // Titre à 3+ mots : au moins ~70 % des mots significatifs + le 1er mot
            let required = (n * 2).div_ceil(3);
            let first_ok = slug_all.contains(&sig[0]);
            matched >= required && first_ok && extra <= 2
        }
    };
    ok && score_page(title, page) >= 5
}

/// Fusionne les pages trouvées pour plusieurs variantes de requête (recherche manuelle UI).
pub fn search_titles_multi(variants: &[String], title: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for query in variants {
        for page in search_titles(query).unwrap_or_default() {
            if !found.contains(&page) && has_any_query_word_match(title, &page) {
                found.push(page);
            }
        }
    }
    found.sort_by_key(|p| std::cmp::Reverse(score_page(title, p)));
    found.truncate(12);
    found
}

/// Découpe un titre en mots (frontières camelCase + ponctuation).
/// « OnimushaWotS » → ["onimusha", "wots"] ; « WOT-Sword » → […]. Un
/// fragment est conservé même court (les suffixes de jeu comme « wots »
/// comptent). La normalisation et la minuscule sont faites ensuite.
fn tokenize_words(title: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    let chars: Vec<char> = title.chars().collect();
    let mut frag = String::new();
    // frontière camelCase avant ce caractère :
    //  minuscule → majuscule (« aB ») ; série majuscules → minuscule (« WOTs »)
    for (i, &c) in chars.iter().enumerate() {
        if c.is_whitespace() || !c.is_alphanumeric() {
            if !frag.is_empty() {
                words.push(frag.to_lowercase());
                frag.clear();
            }
            continue;
        }
        let prev = i.checked_sub(1).map(|k| chars[k]);
        let new_word = if c.is_uppercase() {
            // majuscule après minuscule : « aB » → frontière avant le B
            match prev {
                Some(p) => p.is_lowercase(),
                None => false,
            }
        } else {
            false
        };
        if new_word && !frag.is_empty() {
            words.push(frag.to_lowercase());
            frag.clear();
        }
        frag.push(c);
    }
    if !frag.is_empty() {
        words.push(frag.to_lowercase());
    }
    words.into_iter().filter(|w| !w.is_empty()).collect()
}

/// Score de similarité entre un titre de jeu et un article FLiNG.
fn score_page(title: &str, page: &str) -> i32 {
    let norm = |s: &str| {
        s.to_lowercase()
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
    };
    // mots du titre : ré-espacement camelCase (« OnimushaWotS » → onimusha wot s),
    // seuil >= 2 pour inclure « way », « sword » courts
    let words: Vec<String> = tokenize_words(title)
        .into_iter()
        .map(|w| norm(&w))
        .filter(|w| !w.is_empty())
        .collect();
    // le slug de l'article : on enlève le '/' terminal puis on prend le
    // dernier segment (ex. « …-trainer/ » → « onimusha-way-of-the-sword-trainer »)
    let tail = page.trim_end_matches('/');
    let slug = tail.rsplit('/').next().unwrap_or("").to_lowercase();
    let sw: Vec<String> = slug.split('-').map(norm).collect();
    let mut score = 0i32;
    for w in &words {
        if sw.contains(w) {
            score += 3;
        }
    }
    // série consécutive ordonnée de mots du titre présents dans le slug
    let mut best_run = 0usize;
    let mut cur = 0usize;
    for w in &words {
        if sw.iter().position(|s| s == w).is_some() {
            cur += 1;
        } else {
            cur = 0;
        }
        if cur > best_run {
            best_run = cur;
        }
    }
    score += best_run as i32 * 4;
    // bonus : le slug contient TOUS les mots du titre (trainer du jeu exact)
    let all_match = !words.is_empty() && words.iter().all(|w| sw.contains(w));
    if all_match {
        score += 8;
    }
    // pénalité : mots du slug qui ne sont PAS des mots du titre ET ne sont pas
    // des mots « génériques » du jeu (the, of, way…). On exclut la ponctuation
    // et les articlescourants pour ne pas punir un article légitime.
    let generics = [
        "the", "of", "a", "an", "et", "de", "du", "des", "way", "sword", "trainer", "v", "plus",
    ];
    let mut extra = 0i32;
    for s in &sw {
        if !words.contains(s) && s.chars().count() > 1 && !generics.iter().any(|g| s == g) {
            extra += 1;
        }
    }
    score -= extra * 2;
    // bonus supplémentaire : le slug se termine par « trainer » ET un mot du
    // titre y figure en position proche du début (article principal du jeu)
    if sw.first().map(|f| words.contains(f)).unwrap_or(false) {
        score += 3;
    }
    score
}

/// Liens de téléchargement (zip/rar/7z/exe/msi) d'une page de trainer.
fn download_links(html: &str, site: &str) -> Vec<String> {
    let mut v = Vec::new();
    for (_t, h) in html_links(html) {
        let lower = h.to_lowercase();
        let good = ["zip", "rar", "7z", "exe", "msi"];
        if good.iter().any(|x| lower.ends_with(&format!(".{}", x))) {
            // absolu ou relatif : on normalise en absolu (même domaine que l'article)
            let abs = if h.starts_with('/') {
                format!("{site}{h}")
            } else {
                h.clone()
            };
            v.push(abs);
        }
    }
    v
}

/// Nom du fichier à partir de l'URL (le dernier segment, propre).
/// Garde les ,.,- et %20… ; on vérifie que le nom se termine par une
/// extension (.zip/.exe/…) pour ne pas stocker un challenge HTML sous un
/// nom sans extension (« uLyv3i8-Poddy9Wsn7BW5g,, »).
fn file_name(url: &str) -> String {
    let raw = url.rsplit('/').next().unwrap_or("trainer");
    let ext = raw.rsplit('.').next();
    let has_ext =
        ext.is_some() && ext.unwrap().chars().all(|c| c.is_alphanumeric()) && !raw.contains("//");
    // nom propre : on conserve les ,.- et le %20… (le zip FLiNG porte des espaces)
    let cleaned: String = raw
        .chars()
        .filter(|c| c.is_alphanumeric() || ",.-_".contains(*c) || *c == '%')
        .collect();
    if has_ext {
        // le nom se termine par une extension (.zip/.exe/…) : on le garde tel quel
        cleaned
    } else if cleaned.len() > 80 {
        "trainer.zip".to_string()
    } else {
        cleaned
    }
}

/// URL réelle derrière un lien « downloads/… » : le serveur FLiNG répond
/// 302 vers le fichier réel. La chaîne fait plusieurs sauts (d'abord
/// download-trainer.php?path=….zip puis …Trainer.exe) ; on doit suivre TOUTES
/// les redirections et renvoyer la DERNIÈRE en-tête Location (le .exe final).
fn resolve_download_url(url: &str, page: &str) -> Option<String> {
    // -L : on suit toute la chaîne ; on lit toutes les en-têtes Location et
    // on retient la DERNIÈRE (le fichier final, ex. …Trainer.exe).
    let jar = cookie_jar_path();
    let out = Command::new("curl")
        .arg("-sIL")
        .arg("--max-time")
        .arg("60")
        .arg("-A")
        .arg("Mozilla/5.0 (X11; Linux x86_64) Firefox/132.0")
        .arg("-b")
        .arg(&jar)
        .arg("-c")
        .arg(&jar)
        // le serveur FLiNG exige un Referer cohérent — -e <page> sinon 403
        .arg("-e")
        .arg(page)
        .arg(url)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let head = String::from_utf8_lossy(&out.stdout).to_string();
    let mut last: Option<String> = None;
    for line in head.lines() {
        let l = line.to_lowercase();
        if l.starts_with("location:") {
            let loc = line[9..].trim().to_string();
            // on ne garde que la dernière (le fichier final)
            last = Some(loc);
        }
    }
    last
}

/// Télécharge le meilleur trainer d'un jeu : le dossier cible est identifié
/// par `dir_key` (nom de l'exe du jeu, pour rester cohérent avec list_trainers)
/// tandis que la recherche FLiNG utilise `title` (nom d'affichage du jeu).
pub fn fetch_trainer_named(
    root: &crate::config::AppRoot,
    dir_key: &str,
    title: &str,
) -> Result<PathBuf> {
    let dir = game_trainers_dir(root, dir_key);

    // on repart propre : on vide le dossier du jeu (challenges HTML parasites
    // et anciens exés génériques des runs précédents) avant de télécharger.
    clear_dir_entries(&dir);
    std::fs::create_dir_all(&dir)?;

    // variantes de recherche haute précision ; seules les pages validées par
    // `is_confident_trainer_match` sont acceptées en téléchargement automatique.
    let variants = query_variants(title);
    let pages: Vec<String> = search_titles_multi(&variants, title)
        .into_iter()
        .filter(|p| is_confident_trainer_match(title, p))
        .collect();

    if pages.is_empty() {
        anyhow::bail!("aucun trainer FLiNG correspondant à « {} »", title);
    }

    for page in &pages {
        if let Ok(p) = download_from_page(&dir, page) {
            return Ok(p);
        }
    }
    anyhow::bail!(
        "Trainer trouvé mais aucun exécutable récupéré pour « {} »",
        title
    )
}

/// Télécharge un trainer depuis une page FLiNG précise (choix utilisateur via
/// le bouton « 🔎 Trainer »). Le dossier n'est PAS vidé : les trainers déjà
/// présents restent sélectionnables dans le menu déroulant.
pub fn fetch_trainer_from_page(
    root: &crate::config::AppRoot,
    dir_key: &str,
    page: &str,
) -> Result<PathBuf> {
    let dir = game_trainers_dir(root, dir_key);
    std::fs::create_dir_all(&dir)?;
    download_from_page(&dir, page)
}

/// Pages d'articles FLiNG pour un titre (recherche multi-variantes, triées
/// par pertinence) — utilisée par la fenêtre « rechercher le bon trainer ».
pub fn find_pages(title: &str) -> Vec<String> {
    // fragments (#comments…) retirés et dédoublonnés : la même page ne
    // doit apparaître qu'une fois dans le sélecteur
    let mut seen: Vec<String> = Vec::new();
    let mut out: Vec<String> = Vec::new();
    for p in search_titles_multi(&query_variants(title), title) {
        let clean = match p.find('#') {
            Some(i) => p[..i].to_string(),
            None => p.clone(),
        };
        if clean.is_empty() || seen.contains(&clean) {
            continue;
        }
        seen.push(clean.clone());
        out.push(clean);
    }
    out
}

/// Titre lisible d'une page FLiNG déduit de son URL :
/// « …/onimusha-way-of-the-sword-trainer » → « Onimusha Way Of The Sword ».
pub fn page_title(url: &str) -> String {
    let last = url.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    let s = last.trim_end_matches("-trainer").replace('-', " ");
    s.split_whitespace()
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Téléchargement depuis UN article FLiNG : liens, redirections,
/// téléchargement, extraction → chemin du trainer (premier exécutable gagné).
fn download_from_page(dir: &Path, page: &str) -> Result<PathBuf> {
    // domaine de l'article (https://flingtrainer.com, …) pour normaliser
    let site = page.split("/").take(3).collect::<Vec<_>>().join("/");
    let full_html = curl_stdout(page)?;
    // cibler en priorité le corps <article> de la page pour ignorer la sidebar
    let article_only = extract_search_results_html(&full_html);
    let html = if article_only.is_empty() {
        full_html.as_str()
    } else {
        article_only.as_str()
    };
    // liens zips/rars directs ET liens « downloads/… » (les redirections
    // du site donnent le fichier réel, ex. Onimusha….Trainer-FLiNG.zip)
    let mut links = download_links(html, &site);
    for (_t, h) in html_links(html) {
        if h.contains("downloads/") && !h.contains("/wp-content/") {
            let abs = if h.starts_with('/') {
                format!("{site}{h}")
            } else {
                h.clone()
            };
            links.push(abs);
        }
    }

    // liens « downloads/… » d'abord (redirection du site qui rend le
    // fichier réel), puis zips/rars directs ; on télécharge chacun en
    // gardant le premier .zip/.exe qui produit un exécutable.
    let mut ranked: Vec<String> = Vec::new();
    for l in &links {
        if l.contains("downloads/") && !l.contains("/wp-content/") {
            ranked.push(l.clone());
        }
    }
    for l in &links {
        if l.ends_with(".zip") || l.ends_with(".rar") || l.ends_with(".7z") {
            ranked.push(l.clone());
        }
    }

    for best in &ranked {
        // liens « downloads/… » : on résout la redirection pour connaître
        // le nom réel (ex. Onimusha…Trainer-FLiNG.zip) au lieu du hash
        let mut dest_url = best.clone();
        if best.contains("downloads/")
            && !best.contains("/wp-content/")
            && let Some(loc) = resolve_download_url(best, page)
        {
            let lower_loc = loc.to_lowercase();
            if lower_loc.ends_with(".zip")
                || lower_loc.ends_with(".rar")
                || lower_loc.ends_with(".7z")
                || lower_loc.ends_with(".exe")
            {
                dest_url = loc;
            }
        }
        let dest = dir.join(file_name(&dest_url));

        // téléchargement réel du fichier résolu (le zip FLiNG ou le
        // challenge HTML) AVANT vérification du contenu. Un lien qui échoue
        // ne casse pas le jeu : on passe au suivant.
        if curl_download(&dest_url, &dest, page).is_err() {
            continue;
        }

        // un challenge HTML (~5 Ko, « Just a moment… ») n'est pas une archive :
        // on vérifie les magic bytes (ZIP / 7z / RAR) avant extraction.
        let head: Vec<u8> = std::fs::read(&dest)
            .map(|v| v.into_iter().take(6).collect())
            .unwrap_or_default();
        let lower_dest = dest.to_string_lossy().to_lowercase();
        let is_html = head.starts_with(b"<!") || head.starts_with(b"<h") || head.starts_with(b"<H");
        if !is_html {
            extract_archive_safely(&dest, &head, &lower_dest, dir);
        } else {
            let _ = std::fs::remove_file(&dest);
            continue;
        }

        // dest est lui-même un .exe résolu (ex. …Trainer.exe) : c'est lui
        // le trainer. On ne garde QUE dest s'il est un PE ; sinon on
        // prend le premier exécutable présent dans le dossier (un zip
        // extrait peut laisser un .exe distinct).
        if is_pe(&dest) {
            if is_wemod_installer(&dest) {
                // FLiNG renvoie parfois l'installateur WeMod du jeu au lieu du
                // trainer : ce n'est pas un trainer, on l'ignore.
                let _ = std::fs::remove_file(&dest);
                continue;
            }
            return Ok(dest);
        }
        let exes = collect_exes(dir)?;
        if let Some(first) = exes.into_iter().next() {
            return Ok(first); // retour immédiat sur le premier exe trouvé
        }
    }
    anyhow::bail!("aucun exécutable récupéré depuis {}", page)
}

/// Vrai si un fichier commence par « MZ » (magic PE/Windows).
fn is_pe(path: &Path) -> bool {
    use std::io::Read;
    let mut buf = [0u8; 2];
    std::fs::File::open(path)
        .and_then(|mut f| f.read(&mut buf))
        .map(|_| &buf == b"MZ")
        .unwrap_or(false)
}

/// Vrai pour un installateur WeMod (ex. « WeMod Squirrel with a Gun Setup.exe »)
/// téléchargé par erreur dans le dossier des trainers : ce n'est pas un trainer
/// et il ne doit ni être lancé avec le jeu ni apparaître dans le menu déroulant.
fn is_wemod_installer(path: &Path) -> bool {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    name.contains("wemod") && (name.contains("setup") || name.contains("install"))
}

/// Collecte les exécutables (profondeur 2) sous un dossier.
/// Un fichier est un exécutable s'il porte l'extension .exe OU s'il commence
/// par le magic PE « MZ » (le vrai trainer FLiNG peut être enregistré sous un
/// nom sans extension ou …zip alors que son contenu est un PE).
fn collect_exes(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let rd = std::fs::read_dir(dir)?;
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if let Ok(rd2) = std::fs::read_dir(&p) {
                for e2 in rd2.flatten() {
                    let q = e2.path();
                    if is_wemod_installer(&q) {
                        continue;
                    }
                    let is_exe = q
                        .extension()
                        .map(|x| x.to_string_lossy().to_lowercase() == "exe")
                        .unwrap_or(false)
                        || is_pe(&q);
                    if is_exe {
                        out.push(q);
                    }
                }
            }
        } else {
            if is_wemod_installer(&p) {
                continue;
            }
            let is_exe = p
                .extension()
                .map(|x| x.to_string_lossy().to_lowercase() == "exe")
                .unwrap_or(false)
                || is_pe(&p);
            if is_exe {
                out.push(p);
            }
        }
    }
    Ok(out)
}

/// Trouve le meilleur .exe téléchargé pour un jeu (le trainer).
pub fn find_latest_trainer(root: &crate::config::AppRoot, exe: &Path) -> Option<PathBuf> {
    let key = root.resolve_game_key(exe);
    let dir = game_trainers_dir(root, &key);
    if !dir.exists() {
        return None;
    }
    // (score, mtime, chemin) — on privilégie les fichiers dont le nom contient
    // « trainer », puis le plus récent.
    let mut best: Option<(u64, u64, PathBuf)> = None;
    for p in collect_exes(&dir).unwrap_or_default().into_iter() {
        let m = std::fs::metadata(&p)
            .and_then(|m| m.modified())
            .map(|t| {
                t.duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs()
            })
            .unwrap_or(0);
        let is_trainer = p.to_string_lossy().to_lowercase().contains("trainer");
        let score: u64 = if is_trainer { 1 } else { 0 };
        let better = match &best {
            Some((bs, bm, _)) => score > *bs || (score == *bs && m >= *bm),
            None => true,
        };
        if better {
            best = Some((score, m, p));
        }
    }
    best.map(|(_, _, p)| p)
}

/// Lance le trainer du jeu dans le même préfixe que le jeu (Proton/Wine), en
/// parallèle : ainsi le préfixe n'est plus partagé par deux mécanismes distincts
/// et le GUI du trainer s'affiche (pas de conflit de lock pfx.lock).
/// Tous les exécutables trainer téléchargés pour un jeu (menu déroulant UI).
pub fn list_trainers(root: &crate::config::AppRoot, exe: &Path) -> Vec<PathBuf> {
    let key = root.resolve_game_key(exe);
    let dir = game_trainers_dir(root, &key);
    let mut v = collect_exes(&dir).unwrap_or_default();
    v.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
    v
}

/// Lance le trainer choisi (ou le meilleur disponible) dans le même préfixe
/// que le jeu, avec le même Proton forcé éventuel.
pub fn spawn_trainer(
    root: &crate::config::AppRoot,
    game: &crate::config::Game,
    trainer: Option<&Path>,
) -> Option<u32> {
    let t = trainer
        .map(|p| p.to_path_buf())
        .or_else(|| find_latest_trainer(root, &game.exe))?;
    let prefix_dir = root.game_prefix(&game.exe);
    crate::prefix::run_prefixed(&prefix_dir, &t, game.proton.as_deref().map(Path::new), &[]).ok()
}

/// Supprime fichiers, liens symboliques et sous-dossiers d'un répertoire
/// (`remove_dir_all` seul échoue avec ENOTDIR sur les fichiers ordinaires).
fn clear_dir_entries(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        match std::fs::symlink_metadata(&p) {
            Ok(md) if md.file_type().is_dir() => {
                let _ = std::fs::remove_dir_all(&p);
            }
            Ok(_) => {
                let _ = std::fs::remove_file(&p);
            }
            Err(_) => {}
        }
    }
}

/// Extrait une archive trainer (.zip, .7z, .rar) dans un sous-dossier d'isolation
/// temporaire, rejette tout lien symbolique ou chemin suspect (anti Zip-Slip),
/// puis rapatrie uniquement les fichiers réguliers valides dans `dir`.
fn extract_archive_safely(dest: &Path, head: &[u8], lower_dest: &str, dir: &Path) {
    let is_zip = head.starts_with(b"PK") || lower_dest.ends_with(".zip");
    let is_7z = head.starts_with(b"7z\xBC\xAF\x27\x1C") || lower_dest.ends_with(".7z");
    let is_rar = head.starts_with(b"Rar!") || lower_dest.ends_with(".rar");
    if !(is_zip || is_7z || is_rar) {
        return;
    }

    let stage = dir.join(format!(".extract_stage_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&stage);
    if std::fs::create_dir_all(&stage).is_err() {
        return;
    }
    unpack_raw_archive(dest, is_zip, is_7z, is_rar, &stage);
    promote_safe_extracted_files(&stage, dir);
    let _ = std::fs::remove_dir_all(&stage);
}

fn unpack_raw_archive(dest: &Path, is_zip: bool, is_7z: bool, is_rar: bool, stage: &Path) {
    let out_arg = format!("-o{}", stage.display());
    if is_zip
        && Command::new("unzip")
            .args(["-o", "-q"])
            .arg(dest)
            .arg("-d")
            .arg(stage)
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    {
        return;
    }
    if is_zip || is_7z || is_rar {
        for bin in ["7z", "7za", "7zr"] {
            if Command::new(bin)
                .args(["x", "-y", &out_arg])
                .arg(dest)
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
            {
                return;
            }
        }
        if is_rar {
            let mut dir_slash = stage.as_os_str().to_os_string();
            dir_slash.push("/");
            if Command::new("unrar")
                .args(["x", "-o+", "-inul"])
                .arg(dest)
                .arg(&dir_slash)
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
            {
                return;
            }
            if Command::new("unar")
                .args(["-f", "-q", "-o"])
                .arg(stage)
                .arg(dest)
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
            {
                return;
            }
        }
        let _ = Command::new("bsdtar")
            .arg("--no-same-owner")
            .arg("-xf")
            .arg(dest)
            .arg("-C")
            .arg(stage)
            .output();
    }
}

fn promote_safe_extracted_files(stage: &Path, dir: &Path) {
    let Ok(canon_stage) = stage.canonicalize() else {
        return;
    };
    fn walk_copy(cur: &Path, canon_stage: &Path, dst_root: &Path, depth: u32) {
        if depth > 3 {
            return;
        }
        let Ok(rd) = std::fs::read_dir(cur) else {
            return;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            let Ok(md) = std::fs::symlink_metadata(&p) else {
                continue;
            };
            if md.file_type().is_symlink() {
                continue;
            }
            if md.file_type().is_dir() {
                walk_copy(&p, canon_stage, dst_root, depth + 1);
            } else if md.file_type().is_file() {
                let Ok(canon_file) = p.canonicalize() else {
                    continue;
                };
                if !canon_file.starts_with(canon_stage) || is_wemod_installer(&p) {
                    continue;
                }
                let Some(safe_name) = p.file_name() else {
                    continue;
                };
                let target = dst_root.join(safe_name);
                if target != p {
                    let _ = std::fs::copy(&p, &target);
                }
            }
        }
    }
    walk_copy(stage, &canon_stage, dir, 0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_escape_encodes_percent_and_unicode_properly() {
        assert_eq!(url_escape("100% Orange Juice"), "100%25+Orange+Juice");
        assert_eq!(url_escape("Pokémon & Co"), "Pok%C3%A9mon+%26+Co");
    }

    #[test]
    fn clear_dir_entries_removes_files_and_subdirs() {
        let dir = std::env::temp_dir().join(format!("cl_trainer_clean_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("old_trainer.exe"), b"MZ").unwrap();
        std::fs::write(dir.join("challenge.html"), b"<html>").unwrap();
        std::fs::write(dir.join("sub/nested.txt"), b"x").unwrap();

        clear_dir_entries(&dir);

        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn search_html_ignores_zero_results_and_sidebar_popular_trainers() {
        let zero_results_html = r#"
            <div id="content">
              <h1>0 Search results</h1>
              <div class="notebox">For the term "<span>Chasm</span>".</div>
            </div>
            <div class="sidebar">
              <h3>Popular Trainers</h3>
              <ul>
                <li><a href="https://flingtrainer.com/trainer/palworld-trainer/">Palworld Trainer</a></li>
                <li><a href="https://flingtrainer.com/trainer/cyberpunk-2077-trainer-16095388215/">Cyberpunk 2077 Trainer</a></li>
              </ul>
            </div>
        "#;
        assert!(
            parse_search_result_pages(zero_results_html, "https://flingtrainer.com").is_empty()
        );

        let real_results_html = r#"
            <div id="content">
              <h1>85 Search results</h1>
              <article class="post">
                <h2><a href="https://flingtrainer.com/trainer/core-keeper-trainer/">Core Keeper Trainer</a></h2>
                <a href="https://flingtrainer.com/trainer/core-keeper-trainer/#comments">12</a>
              </article>
              <article class="post">
                <h2><a href="https://flingtrainer.com/trainer/graveyard-keeper-trainer/">Graveyard Keeper Trainer</a></h2>
              </article>
            </div>
            <div class="sidebar">
              <h3>Popular Trainers</h3>
              <a href="https://flingtrainer.com/trainer/palworld-trainer/">Palworld Trainer</a>
            </div>
        "#;
        let pages = parse_search_result_pages(real_results_html, "https://flingtrainer.com");
        assert_eq!(
            pages,
            vec![
                "https://flingtrainer.com/trainer/core-keeper-trainer/",
                "https://flingtrainer.com/trainer/graveyard-keeper-trainer/",
            ]
        );
    }

    #[test]
    fn confident_match_accepts_exact_games_and_rejects_unrelated_or_partial() {
        assert!(!is_confident_trainer_match(
            "Chasm",
            "https://flingtrainer.com/trainer/palworld-trainer/"
        ));
        assert!(!is_confident_trainer_match(
            "Chasm",
            "https://flingtrainer.us/chasm-crawl-trainer/"
        ));
        assert!(!is_confident_trainer_match(
            "Hades",
            "https://flingtrainer.com/trainer/hades-ii-trainer/"
        ));
        assert!(is_confident_trainer_match(
            "Control",
            "https://flingtrainer.com/trainer/control-ultimate-edition-trainer/"
        ));
        assert!(is_confident_trainer_match(
            "Core Keeper",
            "https://flingtrainer.com/trainer/core-keeper-trainer/"
        ));
        assert!(!is_confident_trainer_match(
            "Core Keeper",
            "https://flingtrainer.com/trainer/graveyard-keeper-trainer/"
        ));
        assert!(!is_confident_trainer_match(
            "Core Keeper",
            "https://flingtrainer.com/trainer/armored-core-vi-fires-of-rubicon-trainer/"
        ));
        assert!(is_confident_trainer_match(
            "Control Ultimate Edition",
            "https://flingtrainer.com/trainer/control-trainer/"
        ));
        assert!(is_confident_trainer_match(
            "Children of Morta",
            "https://flingtrainer.com/trainer/children-of-morta-trainer/"
        ));
    }

    #[test]
    fn promote_safe_extracted_files_rejects_symlinks_and_wemod_installers() {
        let base = std::env::temp_dir().join(format!("cl_zipslip_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let stage = base.join("stage");
        let dst = base.join("dst");
        let outside = base.join("secret.exe");
        std::fs::create_dir_all(stage.join("nested")).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::write(&outside, b"MZsecret").unwrap();
        std::fs::write(stage.join("nested/GoodTrainer.exe"), b"MZtrainer").unwrap();
        std::fs::write(stage.join("WeMod Setup.exe"), b"MZwemod").unwrap();
        std::os::unix::fs::symlink(&outside, stage.join("escape_link.exe")).unwrap();

        promote_safe_extracted_files(&stage, &dst);

        assert!(dst.join("GoodTrainer.exe").is_file());
        assert!(!dst.join("escape_link.exe").exists());
        assert!(!dst.join("WeMod Setup.exe").exists());
        let _ = std::fs::remove_dir_all(&base);
    }
}
