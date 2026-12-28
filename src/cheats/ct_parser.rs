// ============================================================================
// cheats/ct_parser.rs — modèle et parseur pur-Rust de tables de cheats
//   open-source :
//   - `.ct` (Cheat Engine XML : chaînes de pointeurs, adresses, scripts AOB)
//   - `.json` (format ouvert Copy Launcher / cheats personnalisés du scanner)
// ============================================================================

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

use crate::config::slug;

/// Type numérique d'une valeur mémoire manipulée par un cheat ou par le scanner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CheatValueType {
    I32,
    I64,
    F32,
    F64,
    U8,
}

impl CheatValueType {
    pub const ALL: [CheatValueType; 5] = [
        CheatValueType::I32,
        CheatValueType::F32,
        CheatValueType::I64,
        CheatValueType::F64,
        CheatValueType::U8,
    ];

    pub const LABELS: [&'static str; 5] = [
        "Entier 32-bit (4 octets)",
        "Flottant 32-bit (Float)",
        "Entier 64-bit (8 octets)",
        "Flottant 64-bit (Double)",
        "Octet 8-bit (Byte)",
    ];

    pub fn from_index(idx: u32) -> Self {
        Self::ALL.get(idx as usize).copied().unwrap_or(Self::I32)
    }

    pub fn short_label(self) -> &'static str {
        match self {
            CheatValueType::I32 => "i32",
            CheatValueType::I64 => "i64",
            CheatValueType::F32 => "f32",
            CheatValueType::F64 => "f64",
            CheatValueType::U8 => "u8",
        }
    }

    pub fn byte_len(self) -> usize {
        match self {
            CheatValueType::U8 => 1,
            CheatValueType::I32 | CheatValueType::F32 => 4,
            CheatValueType::I64 | CheatValueType::F64 => 8,
        }
    }

    pub fn default_freeze_value(self) -> &'static str {
        match self {
            CheatValueType::F32 | CheatValueType::F64 => "999.0",
            CheatValueType::U8 => "99",
            CheatValueType::I32 | CheatValueType::I64 => "999",
        }
    }

    pub fn parse_to_le_bytes(self, text: &str) -> Result<Vec<u8>> {
        let s = text.trim().replace(',', ".");
        match self {
            CheatValueType::U8 => {
                let v: u8 = s.parse().context("octet u8 attendu (0..255)")?;
                Ok(vec![v])
            }
            CheatValueType::I32 => {
                let v: i64 = s.parse().context("entier 32-bit attendu")?;
                if let Ok(sv) = i32::try_from(v) {
                    Ok(sv.to_le_bytes().to_vec())
                } else if let Ok(uv) = u32::try_from(v) {
                    Ok(uv.to_le_bytes().to_vec())
                } else {
                    anyhow::bail!("valeur hors plage 32-bit")
                }
            }
            CheatValueType::I64 => {
                let v: i128 = s.parse().context("entier 64-bit attendu")?;
                if let Ok(sv) = i64::try_from(v) {
                    Ok(sv.to_le_bytes().to_vec())
                } else if let Ok(uv) = u64::try_from(v) {
                    Ok(uv.to_le_bytes().to_vec())
                } else {
                    anyhow::bail!("valeur hors plage 64-bit")
                }
            }
            CheatValueType::F32 => {
                let v: f32 = s.parse().context("nombre flottant (f32) attendu")?;
                Ok(v.to_le_bytes().to_vec())
            }
            CheatValueType::F64 => {
                let v: f64 = s.parse().context("nombre flottant (f64) attendu")?;
                Ok(v.to_le_bytes().to_vec())
            }
        }
    }

    pub fn format_le_bytes(self, bytes: &[u8]) -> Option<String> {
        match self {
            CheatValueType::U8 => bytes.first().map(|b| b.to_string()),
            CheatValueType::I32 => {
                let arr: [u8; 4] = bytes.get(..4)?.try_into().ok()?;
                Some(i32::from_le_bytes(arr).to_string())
            }
            CheatValueType::I64 => {
                let arr: [u8; 8] = bytes.get(..8)?.try_into().ok()?;
                Some(i64::from_le_bytes(arr).to_string())
            }
            CheatValueType::F32 => {
                let arr: [u8; 4] = bytes.get(..4)?.try_into().ok()?;
                let v = f32::from_le_bytes(arr);
                if v.is_nan() || v.is_infinite() {
                    return None;
                }
                Some(format!("{v:.2}"))
            }
            CheatValueType::F64 => {
                let arr: [u8; 8] = bytes.get(..8)?.try_into().ok()?;
                let v = f64::from_le_bytes(arr);
                if v.is_nan() || v.is_infinite() {
                    return None;
                }
                Some(format!("{v:.2}"))
            }
        }
    }
}

/// Cible mémoire d'une entrée de cheat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum CheatTarget {
    /// Chaîne de pointeurs relative à un module chargé (`"Game.exe"+01A2B3C` -> offsets).
    PointerChain {
        module: String,
        base_offset: u64,
        offsets: Vec<i64>,
        value_type: CheatValueType,
        default_value: String,
    },
    /// Adresse virtuelle directe en mémoire du processus (ex : issue du scanner live).
    AbsoluteAddr {
        addr: u64,
        value_type: CheatValueType,
        default_value: String,
    },
    /// Patch d'octets par signature AOB (`??` = joker), avec restauration automatique des
    /// instructions originales dès que l'utilisateur désactive le switch en plein jeu.
    AobPatch {
        module: Option<String>,
        pattern: Vec<Option<u8>>,
        patch_offset: usize,
        enable_bytes: Vec<u8>,
    },
    /// Cheat natif piloté par le mod open-source du moteur (RE-UE4SS Lua, UnityExplorer, Hades Lua).
    EngineBuiltin {
        value_type: Option<CheatValueType>,
        default_value: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheatEntry {
    pub id: String,
    pub description: String,
    pub target: CheatTarget,
}

impl CheatEntry {
    pub fn kind_badge(&self) -> &'static str {
        match &self.target {
            CheatTarget::PointerChain { .. } => "Pointeur",
            CheatTarget::AbsoluteAddr { .. } => "Adresse",
            CheatTarget::AobPatch { .. } => "Patch AOB",
            CheatTarget::EngineBuiltin { .. } => "Moteur",
        }
    }

    pub fn value_type(&self) -> Option<CheatValueType> {
        match &self.target {
            CheatTarget::PointerChain { value_type, .. }
            | CheatTarget::AbsoluteAddr { value_type, .. } => Some(*value_type),
            CheatTarget::EngineBuiltin { value_type, .. } => *value_type,
            CheatTarget::AobPatch { .. } => None,
        }
    }

    pub fn default_value(&self) -> Option<&str> {
        match &self.target {
            CheatTarget::PointerChain { default_value, .. }
            | CheatTarget::AbsoluteAddr { default_value, .. } => Some(default_value.as_str()),
            CheatTarget::EngineBuiltin { default_value, .. } => default_value.as_deref(),
            CheatTarget::AobPatch { .. } => None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CheatTable {
    pub title: String,
    pub source: String,
    pub entries: Vec<CheatEntry>,
    #[serde(default)]
    pub advanced_scripts_skipped: usize,
}

/// Charge un fichier `.ct` (Cheat Engine XML) ou `.json` (table ouverte Copy Launcher).
pub fn parse_cheat_file(path: &Path) -> Result<CheatTable> {
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("lecture de la table {}", path.display()))?;
    let fname = path
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_else(|| "table".to_string());
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();

    if ext == "json" || raw.trim_start().starts_with('{') {
        let mut tbl: CheatTable = serde_json::from_str(&raw)
            .with_context(|| format!("JSON invalide dans {}", path.display()))?;
        if tbl.source.is_empty() {
            tbl.source = fname;
        }
        Ok(tbl)
    } else {
        parse_ct_xml(&raw, &fname)
    }
}

/// Parseur XML `.CT` pur-Rust (zéro dépendance externe) supportant les entrées
/// imbriquées (`<CheatEntries>`), les chaînes `<Address>` + `<Offsets>` et les
/// scripts Auto-Assembler `aobscanmodule` / `aobscan` simples.
pub fn parse_ct_xml(xml: &str, source_name: &str) -> Result<CheatTable> {
    if !xml.contains("<CheatTable") && !xml.contains("<CheatEntry") {
        anyhow::bail!("Fichier .CT non reconnu (balise <CheatTable> absente)");
    }

    let mut entries = Vec::new();
    let mut idx = 0usize;
    let mut skipped = 0usize;
    extract_cheat_entries_recursive(xml, source_name, &mut idx, &mut skipped, &mut entries);

    Ok(CheatTable {
        title: source_name
            .trim_end_matches(".CT")
            .trim_end_matches(".ct")
            .to_string(),
        source: source_name.to_string(),
        entries,
        advanced_scripts_skipped: skipped,
    })
}

fn extract_cheat_entries_recursive(
    s: &str,
    source_name: &str,
    counter: &mut usize,
    skipped_scripts: &mut usize,
    out: &mut Vec<CheatEntry>,
) {
    let open_tag = "<CheatEntry>";
    let close_tag = "</CheatEntry>";
    let mut pos = 0usize;

    while let Some(rel_start) = s[pos..].find(open_tag) {
        let block_start = pos + rel_start + open_tag.len();
        let Some(block_end) = find_matching_close(s, block_start, open_tag, close_tag) else {
            break;
        };
        let block = &s[block_start..block_end];

        let header_part = if letces_pos(block) {
            let sub_idx = block.find("<CheatEntries>").unwrap_or(block.len());
            &block[..sub_idx]
        } else {
            block
        };

        if let Some(entry) = parse_single_ct_entry(header_part, source_name, *counter) {
            *counter += 1;
            out.push(entry);
        } else if xml_tag_value(header_part, "VariableType")
            .is_some_and(|vt| vt.eq_ignore_ascii_case("Auto Assembler Script"))
        {
            *skipped_scripts += 1;
        }

        if let Some(sub_start) = block.find("<CheatEntries>")
            && let Some(sub_end) = find_matching_close(
                block,
                sub_start + "<CheatEntries>".len(),
                "<CheatEntries>",
                "</CheatEntries>",
            )
        {
            extract_cheat_entries_recursive(
                &block[sub_start + "<CheatEntries>".len()..sub_end],
                source_name,
                counter,
                skipped_scripts,
                out,
            );
        }

        pos = block_end + close_tag.len();
    }
}

fn letces_pos(block: &str) -> bool {
    block.contains("<CheatEntries>")
}

fn find_matching_close(s: &str, from: usize, open_tag: &str, close_tag: &str) -> Option<usize> {
    let mut depth = 1usize;
    let mut cur = from;
    while cur < s.len() {
        let next_open = s[cur..].find(open_tag).map(|i| cur + i);
        let next_close = s[cur..].find(close_tag).map(|i| cur + i)?;
        if let Some(op) = next_open
            && op < next_close
        {
            depth += 1;
            cur = op + open_tag.len();
        } else {
            depth -= 1;
            if depth == 0 {
                return Some(next_close);
            }
            cur = next_close + close_tag.len();
        }
    }
    None
}

fn xml_tag_value<'a>(block: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let i = block.find(&open)? + open.len();
    let j = block[i..].find(&close)? + i;
    Some(block[i..j].trim())
}

fn unescape_xml(raw: &str) -> String {
    raw.trim()
        .trim_matches('"')
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

fn parse_ce_var_type(raw: &str) -> Option<CheatValueType> {
    match raw.trim().to_lowercase().as_str() {
        "byte" => Some(CheatValueType::U8),
        "4 bytes" | "2 bytes" => Some(CheatValueType::I32),
        "8 bytes" => Some(CheatValueType::I64),
        "float" => Some(CheatValueType::F32),
        "double" => Some(CheatValueType::F64),
        _ => None,
    }
}

fn parse_hex_or_signed(raw: &str) -> Option<i64> {
    let s = raw.trim();
    if let Some(neg) = s.strip_prefix('-') {
        let v = u64::from_str_radix(neg.trim_start_matches("0x"), 16).ok()?;
        Some(-(v as i64))
    } else {
        let v = u64::from_str_radix(s.trim_start_matches('+').trim_start_matches("0x"), 16).ok()?;
        Some(v as i64)
    }
}

fn parse_ce_address_expr(addr_raw: &str) -> Option<(Option<String>, u64)> {
    let s = unescape_xml(addr_raw);
    if s.is_empty() {
        return None;
    }
    if let Some((lhs, rhs)) = s.split_once('+') {
        let module = lhs.trim().trim_matches('"').to_string();
        let off_hex = rhs.trim().trim_start_matches("0x");
        let off = u64::from_str_radix(off_hex, 16).ok()?;
        if !module.is_empty() {
            return Some((Some(module), off));
        }
    }
    let clean = s.trim_start_matches("0x");
    let abs = u64::from_str_radix(clean, 16).ok()?;
    Some((None, abs))
}

fn parse_single_ct_entry(block: &str, source_name: &str, idx: usize) -> Option<CheatEntry> {
    let raw_desc = xml_tag_value(block, "Description").unwrap_or("Cheat");
    let desc = unescape_xml(raw_desc);
    if desc.is_empty()
        || desc
            .chars()
            .all(|c| c == '-' || c == '=' || c.is_whitespace())
    {
        return None;
    }

    let raw_id = xml_tag_value(block, "ID").unwrap_or("");
    let src_slug = slug(source_name.trim_end_matches(".ct").trim_end_matches(".CT"));
    let entry_id = format!(
        "{}__{}_{}",
        if src_slug.is_empty() {
            "ct".into()
        } else {
            src_slug
        },
        if raw_id.is_empty() {
            idx.to_string()
        } else {
            slug(raw_id)
        },
        slug(&desc)
    );

    let var_type_raw = xml_tag_value(block, "VariableType").unwrap_or("");
    if var_type_raw.eq_ignore_ascii_case("Auto Assembler Script") {
        let script = unescape_xml(xml_tag_value(block, "AssemblerScript")?);
        let target = parse_simple_aob_script(&script)?;
        return Some(CheatEntry {
            id: entry_id,
            description: desc,
            target,
        });
    }

    let vtype = parse_ce_var_type(var_type_raw)?;
    let addr_str = xml_tag_value(block, "Address")?;
    let (module_opt, base_or_abs) = parse_ce_address_expr(addr_str)?;

    // Dans le format XML Cheat Engine, les <Offset> sont stockés du DERNIER déréférencement
    // jusqu'au PREMIER : on inverse donc l'ordre pour parcourir la chaîne de la base vers la cible.
    let mut offsets = Vec::new();
    if let Some(off_block) = xml_tag_value(block, "Offsets") {
        let mut cur = 0usize;
        while let Some(rel) = off_block[cur..].find("<Offset>") {
            let start = cur + rel + "<Offset>".len();
            let Some(end_rel) = off_block[start..].find("</Offset>") else {
                break;
            };
            if let Some(off_val) = parse_hex_or_signed(&off_block[start..start + end_rel]) {
                offsets.push(off_val);
            }
            cur = start + end_rel + "</Offset>".len();
        }
        offsets.reverse();
    }

    let default_val = vtype.default_freeze_value().to_string();
    let target = match module_opt {
        Some(module) => CheatTarget::PointerChain {
            module,
            base_offset: base_or_abs,
            offsets,
            value_type: vtype,
            default_value: default_val,
        },
        None if !offsets.is_empty() => return None,
        None => CheatTarget::AbsoluteAddr {
            addr: base_or_abs,
            value_type: vtype,
            default_value: default_val,
        },
    };

    Some(CheatEntry {
        id: entry_id,
        description: desc,
        target,
    })
}

/// Extrait les patchs d'octets directs d'un script Auto-Assembler utilisant
/// `aobscanmodule(SYM, Module.exe, 89 47 ?? 48)` ou `aobscan(SYM, ...)` suivi de
/// `SYM:` / `SYM+2:` et `db 90 90 ...` dans la section `[ENABLE]`.
fn parse_simple_aob_script(script: &str) -> Option<CheatTarget> {
    let enable_sec = if let Some(en_pos) = script.to_uppercase().find("[ENABLE]") {
        let after = &script[en_pos + 8..];
        let end = after
            .to_uppercase()
            .find("[DISABLE]")
            .unwrap_or(after.len());
        &after[..end]
    } else {
        script
    };

    // Refuse les scripts complexes avec allocation de code (`alloc(`) qui nécessiteraient
    // un assembleur x86_64 complet ; accepte uniquement les patchs d'octets sûrs (`db` / `nop`).
    if enable_sec.to_lowercase().contains("alloc(") {
        return None;
    }

    let mut sym_name = String::new();
    let mut module_opt: Option<String> = None;
    let mut pattern: Vec<Option<u8>> = Vec::new();

    for raw_line in enable_sec.lines() {
        let line = raw_line.split("//").next().unwrap_or("").trim();
        let lower = line.to_lowercase();
        if let Some(rest) = lower.strip_prefix("aobscanmodule(") {
            let orig_inner = line.get("aobscanmodule(".len()..)?.split(')').next()?;
            let parts: Vec<&str> = orig_inner.splitn(3, ',').collect();
            if parts.len() == 3 {
                sym_name = parts[0].trim().to_string();
                module_opt = Some(parts[1].trim().trim_matches('"').to_string());
                pattern = parse_aob_pattern(parts[2])?;
                break;
            }
            let _ = rest;
        } else if lower.starts_with("aobscan(") {
            let orig_inner = line.get("aobscan(".len()..)?.split(')').next()?;
            let parts: Vec<&str> = orig_inner.splitn(2, ',').collect();
            if parts.len() == 2 {
                sym_name = parts[0].trim().to_string();
                pattern = parse_aob_pattern(parts[1])?;
                break;
            }
        }
    }

    if sym_name.is_empty() || pattern.len() < 4 {
        return None;
    }

    let mut at_label = false;
    let mut patch_offset = 0usize;
    let mut enable_bytes = Vec::new();

    for raw_line in enable_sec.lines() {
        let line = raw_line.split("//").next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if let Some(lbl) = line.strip_suffix(':') {
            let lbl = lbl.trim();
            if lbl.eq_ignore_ascii_case(&sym_name) {
                at_label = true;
                patch_offset = 0;
                continue;
            } else if let Some((lhs, rhs)) = lbl.split_once('+')
                && lhs.trim().eq_ignore_ascii_case(&sym_name)
            {
                at_label = true;
                patch_offset = usize::from_str_radix(rhs.trim().trim_start_matches("0x"), 16)
                    .ok()
                    .or_else(|| rhs.trim().parse().ok())
                    .unwrap_or(0);
                continue;
            } else {
                at_label = false;
            }
        } else if at_label {
            let lower = line.to_lowercase();
            if let Some(hex_tail) = lower.strip_prefix("db ") {
                for tok in hex_tail.split_whitespace() {
                    enable_bytes.push(u8::from_str_radix(tok.trim_start_matches("0x"), 16).ok()?);
                }
            } else if lower == "nop" {
                enable_bytes.push(0x90);
            } else {
                break;
            }
        }
    }

    if enable_bytes.is_empty() {
        return None;
    }

    Some(CheatTarget::AobPatch {
        module: module_opt,
        pattern,
        patch_offset,
        enable_bytes,
    })
}

fn parse_aob_pattern(raw: &str) -> Option<Vec<Option<u8>>> {
    let mut out = Vec::new();
    for tok in raw.split_whitespace() {
        if tok == "?" || tok == "??" || tok == "**" {
            out.push(None);
        } else {
            out.push(Some(u8::from_str_radix(tok, 16).ok()?));
        }
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nested_ct_xml_pointers_and_aob_scripts() {
        let sample_ct = r#"<?xml version="1.0" encoding="utf-8"?>
<CheatTable CheatEngineTableVersion="45">
  <CheatEntries>
    <CheatEntry>
      <ID>1</ID>
      <Description>"Player Stats"</Description>
      <GroupHeader>1</GroupHeader>
      <CheatEntries>
        <CheatEntry>
          <ID>2</ID>
          <Description>"Vie Infinie &amp; Endurance"</Description>
          <VariableType>Float</VariableType>
          <Address>"Hades.exe"+01A2B3C0</Address>
          <Offsets>
            <Offset>54</Offset>
            <Offset>18</Offset>
          </Offsets>
        </CheatEntry>
        <CheatEntry>
          <ID>3</ID>
          <Description>"Munitions Infinies (NOP)"</Description>
          <VariableType>Auto Assembler Script</VariableType>
          <AssemblerScript>[ENABLE]
aobscanmodule(AMMO_DEC, "Hades.exe", 89 47 ?? 48 8B 5C)
AMMO_DEC+0:
  db 90 90 90
[DISABLE]
AMMO_DEC+0:
  db 89 47 14
</AssemblerScript>
        </CheatEntry>
      </CheatEntries>
    </CheatEntry>
  </CheatEntries>
</CheatTable>"#;

        let tbl = parse_ct_xml(sample_ct, "Hades.CT").unwrap();
        assert_eq!(tbl.entries.len(), 2);

        assert_eq!(tbl.entries[0].description, "Vie Infinie & Endurance");
        assert_eq!(
            tbl.entries[0].target,
            CheatTarget::PointerChain {
                module: "Hades.exe".into(),
                base_offset: 0x01A2_B3C0,
                // Inversés depuis <Offset>54</Offset><Offset>18</Offset> -> [0x18, 0x54]
                offsets: vec![0x18, 0x54],
                value_type: CheatValueType::F32,
                default_value: "999.0".into(),
            }
        );

        assert_eq!(tbl.entries[1].description, "Munitions Infinies (NOP)");
        assert_eq!(
            tbl.entries[1].target,
            CheatTarget::AobPatch {
                module: Some("Hades.exe".into()),
                pattern: vec![
                    Some(0x89),
                    Some(0x47),
                    None,
                    Some(0x48),
                    Some(0x8B),
                    Some(0x5C),
                ],
                patch_offset: 0,
                enable_bytes: vec![0x90, 0x90, 0x90],
            }
        );
    }

    #[test]
    fn value_type_encoding_and_decoding_roundtrips() {
        let bytes = CheatValueType::I32.parse_to_le_bytes("1337").unwrap();
        assert_eq!(
            CheatValueType::I32.format_le_bytes(&bytes).as_deref(),
            Some("1337")
        );

        let fbytes = CheatValueType::F32.parse_to_le_bytes("250,5").unwrap();
        assert_eq!(
            CheatValueType::F32.format_le_bytes(&fbytes).as_deref(),
            Some("250.50")
        );
    }
}
