// ============================================================================
// cheats/ct_parser.rs — interpréteur sémantique pur-Rust de tables de cheats :
//   - `.ct` (Cheat Engine XML : hiérarchie parent/enfant, réduction algébrique
//     des pointeurs relatifs `+HEX`/`-HEX`, détection stricte des symboles
//     dynamiques `registersymbol` éliminant les faux modules, `<DropDownList>`
//     & `<DropDownListLink>`, booléens 0/1, `2 Bytes` sûrs, scripts AOB/define) ;
//   - `.pct` (PINCE Linux JSON `address_tree`) ;
//   - `.gct` (GameConqueror / scanmem JSON `cheat_list`) ;
//   - `.json` (format ouvert Copy Launcher).
// ============================================================================

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::config::slug;

/// Type numérique exact en mémoire (inclut `I16` 2 octets pour éviter tout débordement).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CheatValueType {
    U8,
    I16,
    I32,
    I64,
    F32,
    F64,
}

impl CheatValueType {
    pub const ALL: [CheatValueType; 6] = [
        CheatValueType::I32,
        CheatValueType::F32,
        CheatValueType::I64,
        CheatValueType::F64,
        CheatValueType::I16,
        CheatValueType::U8,
    ];

    pub const LABELS: [&'static str; 6] = [
        "Entier 32-bit (4 octets)",
        "Flottant 32-bit (Float)",
        "Entier 64-bit (8 octets)",
        "Flottant 64-bit (Double)",
        "Entier 16-bit (2 octets)",
        "Octet 8-bit (Byte)",
    ];

    pub fn from_index(idx: u32) -> Self {
        Self::ALL.get(idx as usize).copied().unwrap_or(Self::I32)
    }

    pub fn short_label(self) -> &'static str {
        match self {
            CheatValueType::U8 => "u8",
            CheatValueType::I16 => "i16",
            CheatValueType::I32 => "i32",
            CheatValueType::I64 => "i64",
            CheatValueType::F32 => "f32",
            CheatValueType::F64 => "f64",
        }
    }

    pub fn byte_len(self) -> usize {
        match self {
            CheatValueType::U8 => 1,
            CheatValueType::I16 => 2,
            CheatValueType::I32 | CheatValueType::F32 => 4,
            CheatValueType::I64 | CheatValueType::F64 => 8,
        }
    }

    pub fn default_freeze_value(self) -> &'static str {
        match self {
            CheatValueType::F32 | CheatValueType::F64 => "100.0",
            CheatValueType::U8 => "99",
            CheatValueType::I16 | CheatValueType::I32 | CheatValueType::I64 => "999",
        }
    }

    pub fn parse_to_le_bytes(self, text: &str) -> Result<Vec<u8>> {
        let s = text.trim().replace(',', ".");
        let hex_tail = s
            .strip_prefix("0x")
            .or_else(|| s.strip_prefix("0X"))
            .or_else(|| s.strip_prefix('$'));

        match self {
            CheatValueType::U8 => {
                let v: u8 = if let Some(h) = hex_tail {
                    u8::from_str_radix(h, 16).context("octet hexadécimal attendu")?
                } else if let Ok(uv) = s.parse::<u8>() {
                    uv
                } else {
                    let sv: i8 = s.parse().context("octet 8-bit attendu")?;
                    sv as u8
                };
                Ok(vec![v])
            }
            CheatValueType::I16 => {
                if let Some(h) = hex_tail {
                    let v = u16::from_str_radix(h, 16).context("16-bit hexadécimal attendu")?;
                    return Ok(v.to_le_bytes().to_vec());
                }
                let v: i32 = s.parse().context("entier 16-bit attendu")?;
                if let Ok(sv) = i16::try_from(v) {
                    Ok(sv.to_le_bytes().to_vec())
                } else if let Ok(uv) = u16::try_from(v) {
                    Ok(uv.to_le_bytes().to_vec())
                } else {
                    anyhow::bail!("valeur hors plage 16-bit")
                }
            }
            CheatValueType::I32 => {
                if let Some(h) = hex_tail {
                    let v = u32::from_str_radix(h, 16).context("32-bit hexadécimal attendu")?;
                    return Ok(v.to_le_bytes().to_vec());
                }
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
                if let Some(h) = hex_tail {
                    let v = u64::from_str_radix(h, 16).context("64-bit hexadécimal attendu")?;
                    return Ok(v.to_le_bytes().to_vec());
                }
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
        self.format_le_bytes_ext(bytes, false)
    }

    pub fn format_le_bytes_ext(self, bytes: &[u8], as_hex: bool) -> Option<String> {
        match self {
            CheatValueType::U8 => {
                let b = *bytes.first()?;
                Some(if as_hex {
                    format!("0x{b:02X}")
                } else {
                    b.to_string()
                })
            }
            CheatValueType::I16 => {
                let arr: [u8; 2] = bytes.get(..2)?.try_into().ok()?;
                Some(if as_hex {
                    format!("0x{:04X}", u16::from_le_bytes(arr))
                } else {
                    i16::from_le_bytes(arr).to_string()
                })
            }
            CheatValueType::I32 => {
                let arr: [u8; 4] = bytes.get(..4)?.try_into().ok()?;
                Some(if as_hex {
                    format!("0x{:08X}", u32::from_le_bytes(arr))
                } else {
                    i32::from_le_bytes(arr).to_string()
                })
            }
            CheatValueType::I64 => {
                let arr: [u8; 8] = bytes.get(..8)?.try_into().ok()?;
                Some(if as_hex {
                    format!("0x{:016X}", u64::from_le_bytes(arr))
                } else {
                    i64::from_le_bytes(arr).to_string()
                })
            }
            CheatValueType::F32 => {
                let arr: [u8; 4] = bytes.get(..4)?.try_into().ok()?;
                let v = f32::from_le_bytes(arr);
                (!v.is_nan() && !v.is_infinite()).then(|| format!("{v:.2}"))
            }
            CheatValueType::F64 => {
                let arr: [u8; 8] = bytes.get(..8)?.try_into().ok()?;
                let v = f64::from_le_bytes(arr);
                (!v.is_nan() && !v.is_infinite()).then(|| format!("{v:.2}"))
            }
        }
    }
}

/// Option d'une liste déroulante `<DropDownList>` Cheat Engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DropDownOption {
    pub value: String,
    pub label: String,
}

/// Contrôle d'interface optimal déduit de la sémantique de l'entrée `.CT`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "ui", rename_all = "snake_case")]
pub enum CheatUiControl {
    #[default]
    TextEntry,
    BooleanToggle {
        off_value: String,
        on_value: String,
    },
    DropDown {
        options: Vec<DropDownOption>,
        read_only: bool,
    },
}

/// Cible mémoire d'une entrée de cheat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum CheatTarget {
    PointerChain {
        module: String,
        base_offset: u64,
        offsets: Vec<i64>,
        value_type: CheatValueType,
        default_value: String,
    },
    AbsoluteAddr {
        addr: u64,
        #[serde(default)]
        offsets: Vec<i64>,
        value_type: CheatValueType,
        default_value: String,
    },
    ModuleOffsetPatch {
        module: String,
        offset: u64,
        #[serde(default)]
        assert_bytes: Option<Vec<Option<u8>>>,
        enable_bytes: Vec<u8>,
    },
    AobPatch {
        module: Option<String>,
        pattern: Vec<Option<u8>>,
        patch_offset: usize,
        enable_bytes: Vec<u8>,
    },
    EngineBuiltin {
        value_type: Option<CheatValueType>,
        default_value: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheatEntry {
    pub id: String,
    pub description: String,
    #[serde(default)]
    pub short_label: String,
    #[serde(default)]
    pub group_path: Vec<String>,
    #[serde(default)]
    pub comment: Option<String>,
    #[serde(default)]
    pub show_as_hex: bool,
    #[serde(default)]
    pub control: CheatUiControl,
    pub target: CheatTarget,
}

impl CheatEntry {
    pub fn simple(
        id: impl Into<String>,
        description: impl Into<String>,
        target: CheatTarget,
    ) -> Self {
        let desc = description.into();
        Self {
            id: id.into(),
            short_label: desc.clone(),
            description: desc,
            group_path: Vec::new(),
            comment: None,
            show_as_hex: false,
            control: CheatUiControl::TextEntry,
            target,
        }
    }

    pub fn kind_badge(&self) -> &'static str {
        match &self.target {
            CheatTarget::PointerChain { .. } => "Pointeur",
            CheatTarget::AbsoluteAddr { .. } => "Adresse",
            CheatTarget::ModuleOffsetPatch { .. } | CheatTarget::AobPatch { .. } => "Patch Code",
            CheatTarget::EngineBuiltin { .. } => "Moteur",
        }
    }

    pub fn value_type(&self) -> Option<CheatValueType> {
        match &self.target {
            CheatTarget::PointerChain { value_type, .. }
            | CheatTarget::AbsoluteAddr { value_type, .. } => Some(*value_type),
            CheatTarget::EngineBuiltin { value_type, .. } => *value_type,
            CheatTarget::ModuleOffsetPatch { .. } | CheatTarget::AobPatch { .. } => None,
        }
    }

    pub fn default_value(&self) -> Option<&str> {
        match &self.target {
            CheatTarget::PointerChain { default_value, .. }
            | CheatTarget::AbsoluteAddr { default_value, .. } => Some(default_value.as_str()),
            CheatTarget::EngineBuiltin { default_value, .. } => default_value.as_deref(),
            CheatTarget::ModuleOffsetPatch { .. } | CheatTarget::AobPatch { .. } => None,
        }
    }

    /// Résumé technique lisible de la chaîne mémoire (`[Game.exe+0x1A2B] → +0x20 → +0x14 • f32`).
    pub fn target_summary(&self) -> Option<String> {
        match &self.target {
            CheatTarget::PointerChain {
                module,
                base_offset,
                offsets,
                value_type,
                ..
            } => {
                if offsets.is_empty() {
                    Some(format!(
                        "{module}+0x{base_offset:X}  •  {}",
                        value_type.short_label()
                    ))
                } else {
                    let chain = offsets
                        .iter()
                        .map(|o| {
                            if *o < 0 {
                                format!("-0x{:X}", o.unsigned_abs())
                            } else {
                                format!("+0x{o:X}")
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(" → ");
                    Some(format!(
                        "[{module}+0x{base_offset:X}] → {chain}  •  {}",
                        value_type.short_label()
                    ))
                }
            }
            CheatTarget::AbsoluteAddr {
                addr,
                offsets,
                value_type,
                ..
            } => {
                if offsets.is_empty() {
                    Some(format!("0x{addr:012X}  •  {}", value_type.short_label()))
                } else {
                    let chain = offsets
                        .iter()
                        .map(|o| format!("+0x{o:X}"))
                        .collect::<Vec<_>>()
                        .join(" → ");
                    Some(format!(
                        "[0x{addr:012X}] → {chain}  •  {}",
                        value_type.short_label()
                    ))
                }
            }
            CheatTarget::ModuleOffsetPatch {
                module,
                offset,
                enable_bytes,
                ..
            } => Some(format!(
                "{module}+0x{offset:X}  •  patch {} o",
                enable_bytes.len()
            )),
            CheatTarget::AobPatch {
                module,
                enable_bytes,
                ..
            } => Some(format!(
                "{}  •  signature AOB ({} o)",
                module.as_deref().unwrap_or("Exécutable principal"),
                enable_bytes.len()
            )),
            CheatTarget::EngineBuiltin { .. } => None,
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
    #[serde(default)]
    pub symbolic_entries_skipped: usize,
}

/// Charge un fichier `.ct` (Cheat Engine XML), `.pct` (PINCE), `.gct` (GameConqueror) ou `.json`.
pub fn parse_cheat_file(path: &Path) -> Result<CheatTable> {
    let raw_bytes =
        std::fs::read(path).with_context(|| format!("lecture de la table {}", path.display()))?;
    if raw_bytes.starts_with(b"CHEATENGINE") {
        anyhow::bail!(
            "Cette table .CT utilise l'ancien format binaire Cheat Engine (pré-CE 6.0, non-XML) non pris en charge."
        );
    }
    let raw_cow = String::from_utf8_lossy(&raw_bytes);
    let raw = raw_cow.trim_start_matches('\u{FEFF}');
    let fname = path
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_else(|| "table".to_string());
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();

    let trimmed = raw.trim_start();
    if ext == "pct"
        || ext == "gct"
        || ext == "json"
        || trimmed.starts_with('{')
        || trimmed.starts_with('[')
    {
        parse_json_or_linux_table(raw, &fname)
    } else {
        parse_ct_xml(raw, &fname)
    }
}

// ============================================================================
// Formats JSON natifs Linux : PINCE (`.pct`), GameConqueror (`.gct`) & Copy Launcher
// ============================================================================

pub fn parse_json_or_linux_table(raw: &str, fname: &str) -> Result<CheatTable> {
    let val: serde_json::Value =
        serde_json::from_str(raw).with_context(|| format!("JSON invalide dans {fname}"))?;

    if val.get("address_tree").is_some() || val.is_array() {
        return parse_pince_pct(&val, fname);
    }
    if val.get("cheat_list").is_some() {
        return parse_gameconqueror_gct(&val, fname);
    }

    let mut tbl: CheatTable =
        serde_json::from_value(val).with_context(|| format!("schéma JSON inconnu dans {fname}"))?;
    if tbl.source.is_empty() {
        tbl.source = fname.to_string();
    }
    Ok(tbl)
}

fn parse_pince_pct(val: &serde_json::Value, fname: &str) -> Result<CheatTable> {
    let tree = val
        .get("address_tree")
        .and_then(|v| v.as_array())
        .or_else(|| val.as_array())
        .context("arbre PINCE address_tree absent")?;
    let mut entries = Vec::new();
    let mut idx = 0usize;
    let empty_ctx = CtParseContext::default();
    walk_pince_nodes(tree, fname, &[], &empty_ctx, &mut idx, &mut entries);
    Ok(CheatTable {
        title: strip_table_ext(fname),
        source: fname.to_string(),
        entries,
        advanced_scripts_skipped: 0,
        symbolic_entries_skipped: 0,
    })
}

fn walk_pince_nodes(
    nodes: &[serde_json::Value],
    fname: &str,
    ancestors: &[String],
    ctx: &CtParseContext,
    counter: &mut usize,
    out: &mut Vec<CheatEntry>,
) {
    for node in nodes {
        let Some(arr) = node.as_array() else {
            continue;
        };
        if arr.len() < 4 {
            continue;
        }
        let desc = arr[0].as_str().unwrap_or("").trim().to_string();
        let children_opt = arr.last().and_then(|v| v.as_array());

        let mut next_anc = ancestors.to_vec();
        if !desc.is_empty() && !is_noise_banner(&desc) {
            next_anc.push(desc.clone());
        }

        let type_id = arr[2]
            .as_array()
            .and_then(|t| t.first())
            .and_then(|v| v.as_u64());
        let vtype_opt = match type_id {
            Some(0) => Some(CheatValueType::U8),
            Some(1) => Some(CheatValueType::I16),
            Some(2) => Some(CheatValueType::I32),
            Some(3) => Some(CheatValueType::I64),
            Some(4) => Some(CheatValueType::F32),
            Some(5) => Some(CheatValueType::F64),
            _ => None,
        };

        if let Some(vtype) = vtype_opt
            && !desc.is_empty()
        {
            // PINCE stocke [ "Module+0xHEX", [off1, off2] ] DÉJÀ dans l'ordre naturel base -> cible !
            let resolved = if let Some(ptr_pair) = arr[1].as_array()
                && ptr_pair.len() == 2
            {
                let base_str = ptr_pair[0].as_str().unwrap_or("");
                let offs: Option<Vec<i64>> = ptr_pair[1]
                    .as_array()
                    .and_then(|oa| oa.iter().map(|x| x.as_i64()).collect());
                if let Some(offs) = offs {
                    resolve_address_expr(base_str, &offs, None, ctx)
                } else {
                    None
                }
            } else if let Some(addr_str) = arr[1].as_str() {
                resolve_address_expr(addr_str, &[], None, ctx)
            } else {
                arr[1].as_u64().map(|abs_u| ResolvedBase::AbsoluteChain {
                    addr: abs_u,
                    offsets: Vec::new(),
                })
            };

            if let Some(rb) = resolved
                && !matches!(rb, ResolvedBase::SymbolicUnresolvable)
            {
                let (control, def_val) = infer_control_and_default(&desc, vtype, None, false, None);
                if let Some(target) = resolved_to_target(rb, vtype, def_val) {
                    let id = format!(
                        "{}__pct_{}_{}",
                        slug(&strip_table_ext(fname)),
                        *counter,
                        slug(&desc)
                    );
                    *counter += 1;
                    let full_desc = compose_human_title(ancestors, &desc);
                    out.push(CheatEntry {
                        id,
                        description: full_desc,
                        short_label: desc,
                        group_path: ancestors.to_vec(),
                        comment: None,
                        show_as_hex: false,
                        control,
                        target,
                    });
                }
            }
        }

        if let Some(ch) = children_opt {
            walk_pince_nodes(ch, fname, &next_anc, ctx, counter, out);
        }
    }
}

fn parse_gameconqueror_gct(val: &serde_json::Value, fname: &str) -> Result<CheatTable> {
    let list = val
        .get("cheat_list")
        .and_then(|v| v.as_array())
        .context("cheat_list GameConqueror absent")?;
    let mut entries = Vec::new();
    for (idx, item) in list.iter().enumerate() {
        let Some(row) = item.as_array() else {
            continue;
        };
        if row.len() < 5 {
            continue;
        }
        let desc = row[1].as_str().unwrap_or("Cheat").trim();
        let addr_s = row[2]
            .as_str()
            .unwrap_or("")
            .trim()
            .trim_start_matches("0x");
        let Ok(addr) = u64::from_str_radix(addr_s, 16) else {
            continue;
        };
        let vtype = match row[3].as_str().unwrap_or("int32") {
            "int8" | "uint8" | "byte" => CheatValueType::U8,
            "int16" | "uint16" => CheatValueType::I16,
            "int64" | "uint64" => CheatValueType::I64,
            "float32" | "float" => CheatValueType::F32,
            "float64" | "double" => CheatValueType::F64,
            _ => CheatValueType::I32,
        };
        let def_val = row[4]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| vtype.default_freeze_value())
            .to_string();
        entries.push(CheatEntry::simple(
            format!(
                "{}__gct_{idx}_{}",
                slug(&strip_table_ext(fname)),
                slug(desc)
            ),
            desc,
            CheatTarget::AbsoluteAddr {
                addr,
                offsets: Vec::new(),
                value_type: vtype,
                default_value: def_val,
            },
        ));
    }
    Ok(CheatTable {
        title: strip_table_ext(fname),
        source: fname.to_string(),
        entries,
        advanced_scripts_skipped: 0,
        symbolic_entries_skipped: 0,
    })
}

// ============================================================================
// Interpréteur sémantique Cheat Engine `.CT` XML
// ============================================================================

#[derive(Default)]
struct CtParseContext {
    declared_symbols: HashSet<String>,
    dropdown_catalog: HashMap<String, (Vec<DropDownOption>, bool)>,
}

#[derive(Clone, Debug)]
enum ResolvedBase {
    ModuleChain {
        module: String,
        base_offset: u64,
        offsets: Vec<i64>,
    },
    AbsoluteChain {
        addr: u64,
        offsets: Vec<i64>,
    },
    SymbolicUnresolvable,
}

fn strip_table_ext(name: &str) -> String {
    let mut s = name;
    for ext in [
        ".CT", ".ct", ".PCT", ".pct", ".GCT", ".gct", ".JSON", ".json",
    ] {
        if let Some(stripped) = s.strip_suffix(ext) {
            s = stripped;
            break;
        }
    }
    s.to_string()
}

pub fn parse_ct_xml(xml: &str, source_name: &str) -> Result<CheatTable> {
    if !xml.contains("<CheatTable") && !xml.contains("<CheatEntry") {
        anyhow::bail!("Fichier .CT non reconnu (balise <CheatTable> absente)");
    }

    let ctx = build_ct_parse_context(xml);
    let mut state = CtWalkState {
        source_name,
        ctx: &ctx,
        counter: 0,
        skipped_scripts: 0,
        skipped_symbolic: 0,
        entries: Vec::new(),
    };

    if let Some(root_entries_pos) = xml.find("<CheatEntries>")
        && let Some(root_end) = find_matching_close(
            xml,
            root_entries_pos + "<CheatEntries>".len(),
            "<CheatEntries>",
            "</CheatEntries>",
        )
    {
        walk_ct_entries_block(
            &xml[root_entries_pos + "<CheatEntries>".len()..root_end],
            &[],
            None,
            None,
            &mut state,
        );
    } else {
        walk_ct_entries_block(xml, &[], None, None, &mut state);
    }

    // Dédoublonne/clarifie les short_labels identiques restants via leur fil d'Ariane complet
    disambiguate_duplicate_descriptions(&mut state.entries);

    Ok(CheatTable {
        title: strip_table_ext(source_name),
        source: source_name.to_string(),
        entries: state.entries,
        advanced_scripts_skipped: state.skipped_scripts,
        symbolic_entries_skipped: state.skipped_symbolic,
    })
}

struct CtWalkState<'a> {
    source_name: &'a str,
    ctx: &'a CtParseContext,
    counter: usize,
    skipped_scripts: usize,
    skipped_symbolic: usize,
    entries: Vec<CheatEntry>,
}

fn build_ct_parse_context(xml: &str) -> CtParseContext {
    let mut ctx = CtParseContext::default();

    // 1. Collecte tous les symboles déclarés dans les scripts AA/Lua et UserdefinedSymbols
    for line in xml.lines() {
        let clean = decode_xml_entities(line);
        let t = clean.trim();
        let low = t.to_ascii_lowercase();
        for prefix in [
            "registersymbol(",
            "alloc(",
            "globalalloc(",
            "label(",
            "aobscanmodule(",
            "aobscan(",
            "aobscanregion(",
            "define(",
        ] {
            if let Some(idx) = low.find(prefix) {
                let after = &t[idx + prefix.len()..];
                if let Some(sym) = after
                    .split([',', ')'])
                    .next()
                    .map(|s| s.trim().trim_matches(['"', '\'']))
                    .filter(|s| !s.is_empty())
                {
                    ctx.declared_symbols.insert(sym.to_ascii_lowercase());
                }
            }
        }
    }

    if let Some(uds) = xml_tag_value(xml, "UserdefinedSymbols") {
        let mut cur = 0usize;
        while let Some(rel) = uds[cur..].find("<Name>") {
            let s = cur + rel + "<Name>".len();
            let Some(e) = uds[s..].find("</Name>") else {
                break;
            };
            let sym = clean_ce_description(&uds[s..s + e]);
            if !sym.is_empty() {
                ctx.declared_symbols.insert(sym.to_ascii_lowercase());
            }
            cur = s + e + "</Name>".len();
        }
    }

    // 2. Indexe toutes les <DropDownList> par <Description> pour résoudre <DropDownListLink>
    collect_dropdown_catalog_recursive(xml, &mut ctx.dropdown_catalog);
    ctx
}

fn collect_dropdown_catalog_recursive(
    s: &str,
    catalog: &mut HashMap<String, (Vec<DropDownOption>, bool)>,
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
        let header = block
            .find("<CheatEntries>")
            .map(|i| &block[..i])
            .unwrap_or(block);

        if let Some(desc_raw) = xml_tag_value(header, "Description") {
            let desc = clean_ce_description(desc_raw);
            let show_hex = xml_tag_value(header, "ShowAsHex") == Some("1");
            if !desc.is_empty()
                && let Some((dd_attrs, dd_body)) = xml_tag_with_attrs(header, "DropDownList")
            {
                let read_only = dd_attrs.contains("ReadOnly=\"1\"");
                let opts = parse_dropdown_lines(dd_body, show_hex);
                if !opts.is_empty() {
                    catalog.insert(desc, (opts, read_only));
                }
            }
        }

        if let Some(sub_s) = block.find("<CheatEntries>")
            && let Some(sub_e) = find_matching_close(
                block,
                sub_s + "<CheatEntries>".len(),
                "<CheatEntries>",
                "</CheatEntries>",
            )
        {
            collect_dropdown_catalog_recursive(
                &block[sub_s + "<CheatEntries>".len()..sub_e],
                catalog,
            );
        }
        pos = block_end + close_tag.len();
    }
}

fn walk_ct_entries_block(
    s: &str,
    ancestors: &[String],
    parent_base: Option<&ResolvedBase>,
    inherited_note: Option<&str>,
    st: &mut CtWalkState<'_>,
) {
    let open_tag = "<CheatEntry>";
    let close_tag = "</CheatEntry>";
    let mut pos = 0usize;
    let mut sibling_note: Option<String> = inherited_note.map(String::from);

    while let Some(rel_start) = s[pos..].find(open_tag) {
        let block_start = pos + rel_start + open_tag.len();
        let Some(block_end) = find_matching_close(s, block_start, open_tag, close_tag) else {
            break;
        };
        let block = &s[block_start..block_end];
        let sub_range = block.find("<CheatEntries>").and_then(|sub_s| {
            let inner_s = sub_s + "<CheatEntries>".len();
            find_matching_close(block, inner_s, "<CheatEntries>", "</CheatEntries>")
                .map(|sub_e| (sub_s, inner_s, sub_e))
        });
        let header = match sub_range {
            Some((sub_s, _, _)) => &block[..sub_s],
            None => block,
        };

        let desc = xml_tag_value(header, "Description")
            .map(clean_ce_description)
            .unwrap_or_default();
        let is_group_hdr = xml_tag_value(header, "GroupHeader") == Some("1");
        let has_children = sub_range.is_some();

        // Capture les notes d'usage ("Usage: ...", "Note: ...", "WARNING: ...") en tant que commentaire
        if is_group_hdr && !has_children && is_usage_note(&desc) {
            sibling_note = Some(desc);
            pos = block_end + close_tag.len();
            continue;
        }

        // Ignore les branches explicitement marquées cassées / obsolètes par l'auteur
        if is_broken_or_deprecated_branch(&desc) {
            pos = block_end + close_tag.len();
            continue;
        }

        // Calcule l'adresse effective de ce nœud (pour lui-même ET pour ses enfants relatifs `+HEX`)
        let node_offsets = parse_ce_offsets_strict(header);
        let addr_raw = xml_tag_value(header, "Address");
        let node_base: Option<ResolvedBase> = match (&node_offsets, addr_raw) {
            (Err(()), _) => Some(ResolvedBase::SymbolicUnresolvable),
            (Ok(offs), Some(ar)) => resolve_address_expr(ar, offs, parent_base, st.ctx),
            (Ok(_), None) => parent_base.cloned(),
        };

        let var_type_raw = xml_tag_value(header, "VariableType").unwrap_or("").trim();
        let comment = xml_tag_value(header, "Comment")
            .map(clean_ce_description)
            .filter(|c| !c.is_empty())
            .or_else(|| sibling_note.clone());

        if var_type_raw.eq_ignore_ascii_case("Auto Assembler Script") {
            let script = xml_tag_value(header, "AssemblerScript")
                .map(decode_xml_entities)
                .unwrap_or_default();
            if !is_ce_ui_helper_script(&desc, &script) && !is_meaningless_leaf_name(&desc) {
                if let Some(target) = parse_safe_assembler_script(&script) {
                    let id = make_ct_entry_id(st.source_name, header, st.counter, &desc);
                    st.counter += 1;
                    let full_desc = compose_human_title(ancestors, &desc);
                    st.entries.push(CheatEntry {
                        id,
                        description: full_desc,
                        short_label: desc.clone(),
                        group_path: ancestors.to_vec(),
                        comment: comment.clone(),
                        show_as_hex: false,
                        control: CheatUiControl::BooleanToggle {
                            off_value: "0".into(),
                            on_value: "1".into(),
                        },
                        target,
                    });
                } else {
                    st.skipped_scripts += 1;
                }
            }
        } else if !is_group_hdr
            && !is_structural_pointer_node(&desc, var_type_raw, has_children)
            && let Some(vtype) = parse_ce_var_type(var_type_raw)
            && !is_meaningless_leaf_name(&desc)
        {
            match node_base.clone() {
                Some(ResolvedBase::SymbolicUnresolvable) | None => {
                    if addr_raw.is_some() {
                        st.skipped_symbolic += 1;
                    }
                }
                Some(rb) => {
                    let show_hex = xml_tag_value(header, "ShowAsHex") == Some("1");
                    let last_val = extract_last_state_value(header);
                    let dd_opt = extract_entry_dropdown(header, show_hex, st.ctx);
                    let (control, def_val) = infer_control_and_default(
                        &desc,
                        vtype,
                        dd_opt,
                        show_hex,
                        last_val.as_deref(),
                    );
                    if let Some(target) = resolved_to_target(rb, vtype, def_val) {
                        let id = make_ct_entry_id(st.source_name, header, st.counter, &desc);
                        st.counter += 1;
                        let full_desc = compose_human_title(ancestors, &desc);
                        st.entries.push(CheatEntry {
                            id,
                            description: full_desc,
                            short_label: desc.clone(),
                            group_path: ancestors.to_vec(),
                            comment: comment.clone(),
                            show_as_hex: show_hex,
                            control,
                            target,
                        });
                    }
                }
            }
        }

        if let Some((_, inner_s, sub_e)) = sub_range {
            let mut next_anc = ancestors.to_vec();
            if should_push_breadcrumb(&desc, st.source_name, ancestors.is_empty()) {
                next_anc.push(desc);
            }
            walk_ct_entries_block(
                &block[inner_s..sub_e],
                &next_anc,
                node_base.as_ref(),
                sibling_note.as_deref(),
                st,
            );
        }

        pos = block_end + close_tag.len();
    }
}

fn make_ct_entry_id(source_name: &str, header: &str, idx: usize, desc: &str) -> String {
    let raw_id = xml_tag_value(header, "ID").unwrap_or("");
    let src_slug = slug(&strip_table_ext(source_name));
    format!(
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
        slug(desc)
    )
}

fn resolved_to_target(
    rb: ResolvedBase,
    vtype: CheatValueType,
    default_value: String,
) -> Option<CheatTarget> {
    match rb {
        ResolvedBase::ModuleChain {
            module,
            base_offset,
            offsets,
        } => Some(CheatTarget::PointerChain {
            module,
            base_offset,
            offsets,
            value_type: vtype,
            default_value,
        }),
        ResolvedBase::AbsoluteChain { addr, offsets } => Some(CheatTarget::AbsoluteAddr {
            addr,
            offsets,
            value_type: vtype,
            default_value,
        }),
        ResolvedBase::SymbolicUnresolvable => None,
    }
}

/// Parse strictement tous les `<Offset>` d'un bloc `<CheatEntry>` et les inverse dans
/// l'ordre réel de déréférencement (base → cible). Si UN SEUL offset est une expression
/// symbolique dynamique (`[i_off]-18`), retourne `Err(())` pour ne jamais tronquer la chaîne.
fn parse_ce_offsets_strict(header: &str) -> std::result::Result<Vec<i64>, ()> {
    let Some(off_block) = xml_tag_value(header, "Offsets") else {
        return Ok(Vec::new());
    };
    let mut offsets = Vec::new();
    let mut cur = 0usize;
    while let Some(rel) = off_block[cur..].find("<Offset>") {
        let start = cur + rel + "<Offset>".len();
        let Some(end_rel) = off_block[start..].find("</Offset>") else {
            return Err(());
        };
        let raw_off = decode_xml_entities(&off_block[start..start + end_rel]);
        let val = eval_hex_offset_expr(raw_off.trim()).ok_or(())?;
        offsets.push(val);
        cur = start + end_rel + "</Offset>".len();
    }
    offsets.reverse();
    Ok(offsets)
}

/// Évalue une expression arithmétique hexadécimale signée Cheat Engine
/// (ex : `1A4`, `-18`, `+50`, `+A0+F8*2`). Rejette tout identifiant non hexadécimal (`[...]`).
fn eval_hex_offset_expr(expr: &str) -> Option<i64> {
    let s = expr.trim();
    if s.is_empty() || s.contains('[') || s.contains(']') {
        return None;
    }
    let mut total = 0i64;
    let mut sign = 1i64;
    let mut i = 0usize;
    let bytes = s.as_bytes();
    let mut saw_term = false;

    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        if bytes[i] == b'+' {
            sign = 1;
            i += 1;
            continue;
        } else if bytes[i] == b'-' {
            sign = -1;
            i += 1;
            continue;
        }

        let start = i;
        while i < bytes.len() && !matches!(bytes[i], b'+' | b'-') {
            i += 1;
        }
        let term_str = s[start..i].trim();
        if term_str.is_empty() {
            return None;
        }
        let mut prod = 1i64;
        for factor in term_str.split('*') {
            let f = factor
                .trim()
                .trim_start_matches("0x")
                .trim_start_matches("0X")
                .trim_start_matches('$');
            if f.is_empty() {
                return None;
            }
            let v = i64::from_str_radix(f, 16).ok()?;
            prod = prod.checked_mul(v)?;
        }
        total = total.checked_add(sign.checked_mul(prod)?)?;
        saw_term = true;
        sign = 1;
    }

    saw_term.then_some(total)
}

fn resolve_address_expr(
    addr_xml: &str,
    own_offsets: &[i64],
    parent_base: Option<&ResolvedBase>,
    ctx: &CtParseContext,
) -> Option<ResolvedBase> {
    let decoded = decode_xml_entities(addr_xml);
    let s = decoded.trim();
    if s.is_empty() {
        return None;
    }

    // Cas 1 : Adresse relative au parent (`+HEX` ou `-HEX`) -> réduction algébrique exacte !
    if s.starts_with('+') || s.starts_with('-') {
        let Some(rel) = eval_hex_offset_expr(s) else {
            return Some(ResolvedBase::SymbolicUnresolvable);
        };
        return match parent_base? {
            ResolvedBase::SymbolicUnresolvable => Some(ResolvedBase::SymbolicUnresolvable),
            ResolvedBase::ModuleChain {
                module,
                base_offset,
                offsets,
            } => {
                if offsets.is_empty() {
                    let nb = (*base_offset as i64)
                        .checked_add(rel)
                        .and_then(|v| u64::try_from(v).ok())?;
                    Some(ResolvedBase::ModuleChain {
                        module: module.clone(),
                        base_offset: nb,
                        offsets: own_offsets.to_vec(),
                    })
                } else {
                    let mut merged = offsets.clone();
                    if let Some(last) = merged.last_mut() {
                        *last = last.saturating_add(rel);
                    }
                    merged.extend_from_slice(own_offsets);
                    Some(ResolvedBase::ModuleChain {
                        module: module.clone(),
                        base_offset: *base_offset,
                        offsets: merged,
                    })
                }
            }
            ResolvedBase::AbsoluteChain { addr, offsets } => {
                if offsets.is_empty() {
                    let na = (*addr as i128)
                        .checked_add(i128::from(rel))
                        .and_then(|v| u64::try_from(v).ok())?;
                    Some(ResolvedBase::AbsoluteChain {
                        addr: na,
                        offsets: own_offsets.to_vec(),
                    })
                } else {
                    let mut merged = offsets.clone();
                    if let Some(last) = merged.last_mut() {
                        *last = last.saturating_add(rel);
                    }
                    merged.extend_from_slice(own_offsets);
                    Some(ResolvedBase::AbsoluteChain {
                        addr: *addr,
                        offsets: merged,
                    })
                }
            }
        };
    }

    // Cas 2 : Expression `Module+Offset` (ou `symbole+Offset` à rejeter si non-module !)
    if let Some((lhs_raw, rhs_raw)) = split_module_and_offset(s) {
        let trimmed_lhs = lhs_raw.trim();
        let was_quoted = trimmed_lhs.starts_with('"') && trimmed_lhs.ends_with('"');
        let mod_clean = trimmed_lhs.trim_matches('"').trim();
        if !is_valid_module_name(mod_clean, was_quoted, ctx) {
            return Some(ResolvedBase::SymbolicUnresolvable);
        }
        let Some(off_signed) = eval_hex_offset_expr(rhs_raw) else {
            return Some(ResolvedBase::SymbolicUnresolvable);
        };
        let Ok(base_offset) = u64::try_from(off_signed) else {
            return Some(ResolvedBase::SymbolicUnresolvable);
        };
        return Some(ResolvedBase::ModuleChain {
            module: mod_clean.to_string(),
            base_offset,
            offsets: own_offsets.to_vec(),
        });
    }

    // Cas 3 : Identifiant simple sans `+`
    let unquoted = s.trim_matches('"').trim();
    if ctx
        .declared_symbols
        .contains(&unquoted.to_ascii_lowercase())
    {
        return Some(ResolvedBase::SymbolicUnresolvable);
    }
    let hex_clean = unquoted
        .trim_start_matches("0x")
        .trim_start_matches("0X")
        .trim_start_matches('$');
    if let Ok(abs) = u64::from_str_radix(hex_clean, 16)
        && abs >= 0x1000
    {
        return Some(ResolvedBase::AbsoluteChain {
            addr: abs,
            offsets: own_offsets.to_vec(),
        });
    }
    Some(ResolvedBase::SymbolicUnresolvable)
}

fn split_module_and_offset(s: &str) -> Option<(&str, &str)> {
    let mut in_quotes = false;
    for (idx, ch) in s.char_indices() {
        if ch == '"' {
            in_quotes = !in_quotes;
        } else if !in_quotes && idx > 0 && (ch == '+' || ch == '-') {
            // Ignore un tiret à l'intérieur d'un nom de binaire non quoté `Game-Win64-Shipping.exe+123`
            if ch == '-' {
                let tail = &s[idx + 1..];
                if tail.contains(".exe") || tail.contains(".dll") || tail.contains('+') {
                    continue;
                }
            }
            return Some((&s[..idx], &s[idx..]));
        }
    }
    None
}

fn is_valid_module_name(name: &str, was_quoted: bool, ctx: &CtParseContext) -> bool {
    if name.is_empty() || name.contains('[') || name.contains(']') || name.contains('*') {
        return false;
    }
    let low = name.to_ascii_lowercase();
    if ctx.declared_symbols.contains(&low) {
        return false;
    }
    if low == "$process" || low == "process" {
        return true;
    }
    const BIN_EXTS: [&str; 7] = [".exe", ".dll", ".so", ".asi", ".bin", ".elf", ".drv"];
    if BIN_EXTS
        .iter()
        .any(|ext| low.ends_with(ext) || low.contains(&format!("{ext}.")))
    {
        return true;
    }
    was_quoted && name.contains('.')
}

// ============================================================================
// Filtrage du bruit, construction du fil d'Ariane & inférence des contrôles UI
// ============================================================================

fn clean_ce_description(raw: &str) -> String {
    let dec = decode_xml_entities(raw);
    let mut s = dec.trim();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s = &s[1..s.len() - 1];
    }
    // Retire les préfixes purement décoratifs de flèches CE ("→ ", "[X] ", "(X) ")
    let s = s
        .trim()
        .trim_start_matches("→")
        .trim_start_matches("->")
        .trim_start_matches("(X)")
        .trim_start_matches("[X]")
        .trim();
    s.to_string()
}

fn is_usage_note(desc: &str) -> bool {
    let low = desc.to_ascii_lowercase();
    low.starts_with("usage:")
        || low.starts_with("note:")
        || low.starts_with("warning:")
        || low.starts_with("suggestion:")
        || low.starts_with("re-enable ")
        || low.starts_with("only tested ")
}

fn is_broken_or_deprecated_branch(desc: &str) -> bool {
    let low = desc.to_ascii_lowercase();
    low.contains("(not working)")
        || low.contains("[not working]")
        || low.contains("deprecated")
        || low.contains("old table")
        || low == "_unknown"
}

fn is_noise_banner(desc: &str) -> bool {
    let low = desc.to_ascii_lowercase();
    desc.is_empty()
        || low.contains("http://")
        || low.contains("https://")
        || low.contains("opencheattables")
        || low.contains("fearlessrevolution")
        || low.starts_with("=====")
        || low.starts_with("-----")
        || low.starts_with("*****")
        || low.starts_with("thanks ")
        || low.starts_with("author:")
        || low.starts_with("by ")
        || is_usage_note(desc)
}

fn is_meaningless_leaf_name(desc: &str) -> bool {
    let t = desc.trim();
    if t.is_empty() {
        return true;
    }
    let low = t.to_ascii_lowercase();
    if matches!(
        low.as_str(),
        "no description" | "tmp" | "null" | "none" | "test"
    ) {
        return true;
    }
    t.chars()
        .all(|c| matches!(c, '?' | '-' | '=' | '*' | '_' | '~' | ' '))
}

fn is_structural_pointer_node(desc: &str, var_type_raw: &str, has_children: bool) -> bool {
    let vt_low = var_type_raw.to_ascii_lowercase();
    if matches!(
        vt_low.as_str(),
        "pointer" | "string" | "array of byte" | "unicode string"
    ) {
        return true;
    }
    let low = desc.to_ascii_lowercase();
    if low.contains("(no edit") || low.contains("do not touch") || low.contains("don't edit") {
        return true;
    }
    has_children
        && matches!(
            low.as_str(),
            "base address" | "base pointer" | "pointer" | "base" | "root"
        )
}

fn should_push_breadcrumb(desc: &str, source_name: &str, is_root: bool) -> bool {
    if is_noise_banner(desc) || is_meaningless_leaf_name(desc) {
        return false;
    }
    let low = desc.to_ascii_lowercase();
    if matches!(
        low.as_str(),
        "base address" | "base pointer" | "pointer" | "values" | ">> values" | "resolve"
    ) {
        return false;
    }
    if is_root {
        let src_stem = strip_table_ext(source_name).to_ascii_lowercase();
        if !src_stem.is_empty() && low == src_stem {
            return false;
        }
    }
    true
}

fn is_generic_short_label(label: &str) -> bool {
    let t = label.trim();
    let low = t.to_ascii_lowercase();
    if t.starts_with('#')
        || t.starts_with('[')
        || low.starts_with("slot ")
        || low.starts_with("item[")
    {
        return true;
    }
    if t.chars().count() <= 4
        && !matches!(
            low.as_str(),
            "hp" | "mp" | "xp" | "exp" | "ap" | "sp" | "gp" | "gold" | "mana" | "ammo" | "fov"
        )
    {
        return true;
    }
    matches!(
        low.as_str(),
        "value"
            | "val"
            | "amount"
            | "count"
            | "quantity"
            | "qty"
            | "multiplier"
            | "mult"
            | "min. value"
            | "max. value"
            | "min value"
            | "max value"
            | "current"
            | "max"
            | "min"
            | "id"
            | "base id"
            | "type"
            | "rank"
            | "level"
            | "damage"
            | "speed"
            | "range"
            | "time"
            | "timer"
            | "flag"
            | "enabled"
            | "enabled?"
            | "status"
            | "x?"
    )
}

fn compose_human_title(ancestors: &[String], leaf: &str) -> String {
    if ancestors.is_empty() {
        return leaf.to_string();
    }
    if is_generic_short_label(leaf) {
        let start = ancestors.len().saturating_sub(2);
        format!("{} › {leaf}", ancestors[start..].join(" › "))
    } else if ancestors.len() == 1 && ancestors[0].chars().count() <= 24 {
        format!("{} › {leaf}", ancestors[0])
    } else if let Some(parent) = ancestors.last() {
        if leaf
            .to_ascii_lowercase()
            .contains(&parent.to_ascii_lowercase())
        {
            leaf.to_string()
        } else {
            format!("{parent} › {leaf}")
        }
    } else {
        leaf.to_string()
    }
}

fn disambiguate_duplicate_descriptions(entries: &mut [CheatEntry]) {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for e in entries.iter() {
        *counts
            .entry(e.description.to_ascii_lowercase())
            .or_default() += 1;
    }
    for e in entries.iter_mut() {
        if counts
            .get(&e.description.to_ascii_lowercase())
            .copied()
            .unwrap_or(0)
            > 1
            && !e.group_path.is_empty()
        {
            e.description = format!("{} › {}", e.group_path.join(" › "), e.short_label);
        }
    }
}

fn extract_last_state_value(header: &str) -> Option<String> {
    let idx = header.find("<LastState")?;
    let end = header[idx..].find('>')? + idx;
    let tag = &header[idx..=end];
    let v_idx = tag.find("Value=\"")? + "Value=\"".len();
    let v_end = tag[v_idx..].find('"')? + v_idx;
    let raw = decode_xml_entities(&tag[v_idx..v_end]);
    let trimmed = raw.trim();
    (!trimmed.is_empty() && !trimmed.contains('?')).then(|| trimmed.to_string())
}

fn extract_entry_dropdown(
    header: &str,
    show_hex: bool,
    ctx: &CtParseContext,
) -> Option<(Vec<DropDownOption>, bool)> {
    if let Some((attrs, body)) = xml_tag_with_attrs(header, "DropDownList") {
        let read_only = attrs.contains("ReadOnly=\"1\"");
        let opts = parse_dropdown_lines(body, show_hex);
        if !opts.is_empty() {
            return Some((opts, read_only));
        }
    }
    if let Some(link_raw) = xml_tag_value(header, "DropDownListLink") {
        let target = clean_ce_description(link_raw);
        if let Some(found) = ctx.dropdown_catalog.get(&target) {
            return Some(found.clone());
        }
    }
    None
}

fn parse_dropdown_lines(raw_body: &str, show_hex: bool) -> Vec<DropDownOption> {
    let decoded = decode_xml_entities(raw_body);
    let mut out = Vec::new();
    let mut cur_cat: Option<String> = None;

    for line in decoded.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        let Some((raw_v, raw_l)) = t.split_once(':') else {
            continue;
        };
        let v = raw_v.trim();
        let l = raw_l.trim();
        if v.is_empty() {
            // En-tête de catégorie Cheat Engine (ex : `:Restorative Items`)
            if !l.is_empty() {
                cur_cat = Some(l.to_string());
            }
            continue;
        }
        let value = if show_hex && !v.starts_with("0x") && !v.starts_with('-') {
            format!("0x{v}")
        } else {
            v.to_string()
        };
        let label = match &cur_cat {
            Some(cat) => format!("[{cat}] {l}"),
            None => l.to_string(),
        };
        out.push(DropDownOption { value, label });
    }
    out
}

fn infer_control_and_default(
    desc: &str,
    vtype: CheatValueType,
    dropdown: Option<(Vec<DropDownOption>, bool)>,
    show_hex: bool,
    last_state: Option<&str>,
) -> (CheatUiControl, String) {
    // 1. Si une <DropDownList> est présente : détecte les paires booléennes 0/1 vs vraie liste d'items
    if let Some((opts, read_only)) = dropdown {
        if opts.len() == 2
            && let Some((off_v, on_v)) = detect_boolean_pair(&opts)
        {
            return (
                CheatUiControl::BooleanToggle {
                    off_value: off_v,
                    on_value: on_v.clone(),
                },
                on_v,
            );
        }
        let def = last_state
            .filter(|ls| opts.iter().any(|o| o.value == *ls))
            .map(String::from)
            .unwrap_or_else(|| opts[0].value.clone());
        return (
            CheatUiControl::DropDown {
                options: opts,
                read_only,
            },
            def,
        );
    }

    let low = desc.to_ascii_lowercase();

    // 2. Détection heuristique des flags booléens (évite d'écrire 99 dans `(dead flag?)`)
    if matches!(vtype, CheatValueType::U8 | CheatValueType::I32) {
        let is_neg_flag = [
            "dead",
            "exhausted",
            "fatigue",
            "overheat",
            "stunned",
            "poison",
        ]
        .iter()
        .any(|k| low.contains(k));
        if is_neg_flag {
            return (
                CheatUiControl::BooleanToggle {
                    off_value: "1".into(),
                    on_value: "0".into(),
                },
                "0".into(),
            );
        }
        let is_pos_flag = low.starts_with("is_")
            || low.starts_with("is ")
            || low.starts_with("has_")
            || low.starts_with("can_")
            || low.starts_with("enable")
            || low.starts_with("unlock")
            || low.ends_with("?")
            || (vtype == CheatValueType::U8
                && (low.contains("invincib")
                    || low.contains("invulnerab")
                    || low.contains("god")
                    || low.contains("flag")));
        if is_pos_flag {
            return (
                CheatUiControl::BooleanToggle {
                    off_value: "0".into(),
                    on_value: "1".into(),
                },
                "1".into(),
            );
        }
    }

    // 3. Valeur par défaut intelligente pour un TextEntry
    if show_hex {
        if let Some(ls) = last_state {
            let formatted = if ls.starts_with("0x") {
                ls.to_string()
            } else {
                format!("0x{ls}")
            };
            if vtype.parse_to_le_bytes(&formatted).is_ok() {
                return (CheatUiControl::TextEntry, formatted);
            }
        }
        return (CheatUiControl::TextEntry, "0x1".into());
    }

    // Multiplicateurs / vitesses / échelles -> 2.0 au lieu de 999.0 !
    if [
        "mult", "speed", "scale", "rate", "zoom", "gravity", "jump", "x?",
    ]
    .iter()
    .any(|k| low.contains(k))
    {
        let def = match vtype {
            CheatValueType::F32 | CheatValueType::F64 => "2.0",
            _ => "2",
        };
        return (CheatUiControl::TextEntry, def.into());
    }

    // Caméra / angles / coordonnées -> conserve LastState si valide, sinon 90 (FOV) ou 0
    if matches!(low.as_str(), "x" | "y" | "z" | "pitch" | "yaw" | "roll")
        || low.contains("coord")
        || low.contains("fov")
    {
        if let Some(ls) = last_state
            && vtype.parse_to_le_bytes(ls).is_ok()
        {
            return (CheatUiControl::TextEntry, ls.to_string());
        }
        let def = if low.contains("fov") {
            if matches!(vtype, CheatValueType::F32 | CheatValueType::F64) {
                "90.0"
            } else {
                "90"
            }
        } else if matches!(vtype, CheatValueType::F32 | CheatValueType::F64) {
            "0.0"
        } else {
            "0"
        };
        return (CheatUiControl::TextEntry, def.into());
    }

    if let Some(ls) = last_state
        && vtype.parse_to_le_bytes(ls).is_ok()
        && let Ok(num) = ls.parse::<f64>()
        && num >= 999.0
    {
        return (CheatUiControl::TextEntry, ls.to_string());
    }

    if low.contains("level") || low.contains("rank") {
        return (CheatUiControl::TextEntry, "50".into());
    }
    if low.contains("quantity") || low.contains("qty") || low.contains("count") {
        return (CheatUiControl::TextEntry, "99".into());
    }

    (
        CheatUiControl::TextEntry,
        vtype.default_freeze_value().to_string(),
    )
}

fn detect_boolean_pair(opts: &[DropDownOption]) -> Option<(String, String)> {
    if opts.len() != 2 {
        return None;
    }
    let is_false_lbl = |s: &str| {
        matches!(
            s.trim().to_ascii_lowercase().as_str(),
            "no" | "non" | "off" | "false" | "disabled" | "disable" | "inactive"
        )
    };
    let is_true_lbl = |s: &str| {
        matches!(
            s.trim().to_ascii_lowercase().as_str(),
            "yes" | "oui" | "on" | "true" | "enabled" | "enable" | "active"
        )
    };
    if is_false_lbl(&opts[0].label) && is_true_lbl(&opts[1].label) {
        Some((opts[0].value.clone(), opts[1].value.clone()))
    } else if is_true_lbl(&opts[0].label) && is_false_lbl(&opts[1].label) {
        Some((opts[1].value.clone(), opts[0].value.clone()))
    } else {
        None
    }
}

// ============================================================================
// Analyseur durci de scripts Auto-Assembler sans assembleur x86_64
// ============================================================================

fn is_ce_ui_helper_script(desc: &str, script: &str) -> bool {
    let low_d = desc.to_ascii_lowercase();
    let low_s = script.to_ascii_lowercase();
    low_d.contains("compact mode")
        || low_s.contains("getmainform()")
        || low_s.contains("createmenuitem(")
}

fn strip_aa_block_comments(script: &str) -> String {
    let mut out = String::with_capacity(script.len());
    let bytes = script.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            // Préserve `{$lua}` / `{$c}` pour les détecter et les rejeter proprement
            if bytes.get(i + 1) == Some(&b'$') {
                out.push('{');
                i += 1;
                continue;
            }
            while i < bytes.len() && bytes[i] != b'}' {
                if bytes[i] == b'\n' {
                    out.push('\n');
                }
                i += 1;
            }
            i += 1;
        } else if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                if bytes[i] == b'\n' {
                    out.push('\n');
                }
                i += 1;
            }
            i += 2;
        } else {
            let ch = script[i..].chars().next().unwrap_or(' ');
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn parse_safe_assembler_script(raw_script: &str) -> Option<CheatTarget> {
    let cleaned = strip_aa_block_comments(raw_script);
    let low_all = cleaned.to_ascii_lowercase();
    for forbidden in [
        "alloc(",
        "globalalloc(",
        "createthread(",
        "{$lua}",
        "{$c}",
        "{$ccode}",
        "readmem(",
        "reassemble(",
        "luacall(",
    ] {
        if low_all.contains(forbidden) {
            return None;
        }
    }

    // Collecte les `define(SYM, VAL)` hors `[ENABLE]` ou dans `[ENABLE]`
    let mut defines: HashMap<String, String> = HashMap::new();
    for raw_line in cleaned.lines() {
        let line = raw_line.split("//").next().unwrap_or("").trim();
        if line.to_ascii_lowercase().starts_with("define(")
            && let Some(inner) = line
                .get("define(".len()..)
                .and_then(|s| s.strip_suffix(')'))
            && let Some((k, v)) = inner.split_once(',')
        {
            defines.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    let enable_sec = if let Some(en_pos) = low_all.find("[enable]") {
        let after = &cleaned[en_pos + "[enable]".len()..];
        let after_low = &low_all[en_pos + "[enable]".len()..];
        let end = after_low.find("[disable]").unwrap_or(after.len());
        &after[..end]
    } else {
        cleaned.as_str()
    };

    // Mode 1 : `aobscanmodule(SYM, Module, PATTERN)` ou `aobscan(SYM, PATTERN)`
    let mut aob_sym = String::new();
    let mut aob_mod: Option<String> = None;
    let mut aob_pat: Vec<Option<u8>> = Vec::new();
    let mut assert_map: HashMap<String, Vec<Option<u8>>> = HashMap::new();

    for raw_line in enable_sec.lines() {
        let line = raw_line.split("//").next().unwrap_or("").trim();
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("aobscanmodule(") {
            let inner = line.get("aobscanmodule(".len()..)?.split(')').next()?;
            let parts: Vec<&str> = inner.splitn(3, ',').collect();
            if parts.len() == 3 {
                aob_sym = parts[0].trim().to_string();
                let m = parts[1].trim().trim_matches('"');
                aob_mod = (!m.eq_ignore_ascii_case("$process")
                    && !m.eq_ignore_ascii_case("process"))
                .then(|| m.to_string());
                aob_pat = parse_aob_pattern(parts[2])?;
            }
        } else if lower.starts_with("aobscan(") {
            let inner = line.get("aobscan(".len()..)?.split(')').next()?;
            let parts: Vec<&str> = inner.splitn(2, ',').collect();
            if parts.len() == 2 {
                aob_sym = parts[0].trim().to_string();
                aob_pat = parse_aob_pattern(parts[1])?;
            }
        } else if lower.starts_with("assert(")
            && let Some(inner) = line
                .get("assert(".len()..)
                .and_then(|s| s.split(')').next())
            && let Some((sym_k, bytes_k)) = inner.split_once(',')
        {
            let resolved_bytes = defines
                .get(&bytes_k.trim().to_ascii_lowercase())
                .map(String::as_str)
                .unwrap_or(bytes_k.trim());
            if let Some(pat) = parse_aob_pattern(resolved_bytes) {
                assert_map.insert(sym_k.trim().to_ascii_lowercase(), pat);
            }
        }
    }

    if !aob_sym.is_empty() && aob_pat.len() >= 4 {
        let (patch_offset, enable_bytes) = extract_strict_label_bytes(enable_sec, &aob_sym)?;
        return Some(CheatTarget::AobPatch {
            module: aob_mod,
            pattern: aob_pat,
            patch_offset,
            enable_bytes,
        });
    }

    // Mode 2 : `define(address, "Game.exe"+HEX)` ou label direct `"Game.exe"+HEX:`
    for (sym_low, target_expr) in &defines {
        if let Some((lhs, rhs)) = split_module_and_offset(target_expr) {
            let module = lhs.trim().trim_matches('"').to_string();
            if module.is_empty() {
                continue;
            }
            let off = u64::try_from(eval_hex_offset_expr(rhs)?).ok()?;
            if let Some((plus_off, enable_bytes)) = extract_strict_label_bytes(enable_sec, sym_low)
            {
                return Some(CheatTarget::ModuleOffsetPatch {
                    module,
                    offset: off + (plus_off as u64),
                    assert_bytes: assert_map.remove(sym_low),
                    enable_bytes,
                });
            }
        }
    }

    None
}

/// Extrait les octets d'un bloc de label `SYM:` / `SYM+HEX:`.
/// RÈGLE DE SÛRETÉ ABSOLUE : si une instruction assembleur non supportée (`jmp`, `mov`, `call`)
/// apparaît dans le bloc, retourne `None` (jamais de patch tronqué !).
fn extract_strict_label_bytes(enable_sec: &str, sym_name: &str) -> Option<(usize, Vec<u8>)> {
    let mut in_target = false;
    let mut patch_offset = 0usize;
    let mut enable_bytes = Vec::new();

    for raw_line in enable_sec.lines() {
        let line = raw_line.split("//").next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("aobscan")
            || lower.starts_with("define(")
            || lower.starts_with("assert(")
            || lower.starts_with("registersymbol(")
            || lower.starts_with("unregistersymbol(")
        {
            if in_target && lower.starts_with("registersymbol(") {
                break;
            }
            continue;
        }

        if let Some(lbl) = line.strip_suffix(':') {
            let lbl = lbl.trim();
            if lbl.eq_ignore_ascii_case(sym_name) {
                if !enable_bytes.is_empty() {
                    // Un second patch séparé dans le même script n'est pas fusionnable en un bloc contigu
                    return None;
                }
                in_target = true;
                patch_offset = 0;
                continue;
            } else if let Some((lhs, rhs)) = lbl.split_once('+')
                && lhs.trim().eq_ignore_ascii_case(sym_name)
            {
                if !enable_bytes.is_empty() {
                    return None;
                }
                in_target = true;
                patch_offset = usize::from_str_radix(rhs.trim().trim_start_matches("0x"), 16)
                    .ok()
                    .or_else(|| rhs.trim().parse().ok())?;
                continue;
            } else if in_target {
                break;
            }
        } else if in_target {
            append_data_directive_bytes(line, &mut enable_bytes)?;
        }
    }

    (!enable_bytes.is_empty()).then_some((patch_offset, enable_bytes))
}

fn append_data_directive_bytes(line: &str, out: &mut Vec<u8>) -> Option<()> {
    let t = line.trim();
    let low = t.to_ascii_lowercase();

    if low == "nop" {
        out.push(0x90);
        return Some(());
    }
    if let Some(cnt_s) = low.strip_prefix("nop ") {
        let c_clean = cnt_s
            .trim()
            .trim_start_matches("0x")
            .trim_start_matches('$');
        let n: usize = c_clean
            .parse::<usize>()
            .ok()
            .or_else(|| usize::from_str_radix(c_clean, 16).ok())?;
        if n == 0 || n > 256 {
            return None;
        }
        out.extend(std::iter::repeat_n(0x90, n));
        return Some(());
    }
    if let Some(rest) = t.get(3..).filter(|_| low.starts_with("db ")) {
        for tok in rest.split(|c: char| c.is_ascii_whitespace() || c == ',') {
            let tok = tok.trim().trim_start_matches("0x").trim_start_matches('$');
            if tok.is_empty() {
                continue;
            }
            out.push(u8::from_str_radix(tok, 16).ok()?);
        }
        return Some(());
    }
    if let Some(rest) = t.get(3..).filter(|_| low.starts_with("dw ")) {
        let clean = rest.trim().trim_start_matches("0x").trim_start_matches('$');
        let v = u16::from_str_radix(clean, 16).ok()?;
        out.extend_from_slice(&v.to_le_bytes());
        return Some(());
    }
    if let Some(rest) = t.get(3..).filter(|_| low.starts_with("dd ")) {
        let r = rest.trim();
        let r_low = r.to_ascii_lowercase();
        if let Some(f_str) = r_low.strip_prefix("(float)") {
            let fv: f32 = f_str.trim().parse().ok()?;
            out.extend_from_slice(&fv.to_le_bytes());
        } else if let Some(i_str) = r_low.strip_prefix("(int)") {
            let iv: i32 = i_str.trim().parse().ok()?;
            out.extend_from_slice(&iv.to_le_bytes());
        } else {
            let clean = r.trim_start_matches("0x").trim_start_matches('$');
            let uv = u32::from_str_radix(clean, 16).ok()?;
            out.extend_from_slice(&uv.to_le_bytes());
        }
        return Some(());
    }
    if let Some(rest) = t.get(3..).filter(|_| low.starts_with("dq ")) {
        let r = rest.trim();
        let r_low = r.to_ascii_lowercase();
        if let Some(d_str) = r_low.strip_prefix("(double)") {
            let dv: f64 = d_str.trim().parse().ok()?;
            out.extend_from_slice(&dv.to_le_bytes());
        } else {
            let clean = r.trim_start_matches("0x").trim_start_matches('$');
            let uv = u64::from_str_radix(clean, 16).ok()?;
            out.extend_from_slice(&uv.to_le_bytes());
        }
        return Some(());
    }

    // Toute autre instruction x86_64 (`jmp`, `mov`, `call`...) invalide le script entier !
    None
}

fn parse_aob_pattern(raw: &str) -> Option<Vec<Option<u8>>> {
    let mut out = Vec::new();
    for tok in raw.split(|c: char| c.is_ascii_whitespace() || c == ',') {
        let tok = tok.trim();
        if tok.is_empty() {
            continue;
        }
        if tok == "?" || tok == "??" || tok == "**" {
            out.push(None);
        } else {
            out.push(Some(
                u8::from_str_radix(tok.trim_start_matches("0x"), 16).ok()?,
            ));
        }
    }
    (!out.is_empty()).then_some(out)
}

// ============================================================================
// Utilitaires XML légers sans dépendance externe
// ============================================================================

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
    xml_tag_with_attrs(block, tag).map(|(_, body)| body)
}

fn xml_tag_with_attrs<'a>(block: &'a str, tag: &str) -> Option<(&'a str, &'a str)> {
    let open_prefix = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut search_from = 0usize;
    while let Some(rel) = block[search_from..].find(&open_prefix) {
        let tag_start = search_from + rel;
        let after_name = tag_start + open_prefix.len();
        let next_ch = block[after_name..].chars().next()?;
        if next_ch != '>' && !next_ch.is_ascii_whitespace() && next_ch != '/' {
            search_from = after_name;
            continue;
        }
        let gt = block[after_name..].find('>')? + after_name;
        if block[after_name..gt].ends_with('/') {
            return Some((&block[after_name..gt], ""));
        }
        let attrs = &block[after_name..gt];
        let content_start = gt + 1;
        let content_end = block[content_start..].find(&close)? + content_start;
        return Some((attrs, block[content_start..content_end].trim()));
    }
    None
}

fn decode_xml_entities(raw: &str) -> String {
    raw.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

fn parse_ce_var_type(raw: &str) -> Option<CheatValueType> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "byte" => Some(CheatValueType::U8),
        "2 bytes" => Some(CheatValueType::I16),
        "4 bytes" => Some(CheatValueType::I32),
        "8 bytes" => Some(CheatValueType::I64),
        "float" => Some(CheatValueType::F32),
        "double" => Some(CheatValueType::F64),
        _ => None,
    }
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
  nop 3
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
        assert_eq!(
            tbl.entries[0].description,
            "Player Stats › Vie Infinie & Endurance"
        );
        assert_eq!(
            tbl.entries[0].target,
            CheatTarget::PointerChain {
                module: "Hades.exe".into(),
                base_offset: 0x01A2_B3C0,
                offsets: vec![0x18, 0x54],
                value_type: CheatValueType::F32,
                default_value: "100.0".into(),
            }
        );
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
    fn rejects_orphan_registered_symbol_plus_offset_from_hogwarts_legacy() {
        let hogwarts_ct = r##"<?xml version="1.0" encoding="utf-8"?>
<CheatTable CheatEngineTableVersion="46">
  <CheatEntries>
    <CheatEntry>
      <ID>69</ID>
      <Description>"Get challenges progress"</Description>
      <VariableType>Auto Assembler Script</VariableType>
      <AssemblerScript>[ENABLE]
aobscanmodule(INJECT_GET_CHALLENGES,$process,0F B6 48 08)
alloc(newmem,$1000,INJECT_GET_CHALLENGES)
registersymbol(i_challenges_start_addr)
[DISABLE]
</AssemblerScript>
      <CheatEntries>
        <CheatEntry>
          <ID>82</ID>
          <Description>"1-10"</Description>
          <GroupHeader>1</GroupHeader>
          <CheatEntries>
            <CheatEntry>
              <ID>70</ID>
              <Description>"#1"</Description>
              <VariableType>4 Bytes</VariableType>
              <Address>i_challenges_start_addr</Address>
            </CheatEntry>
            <CheatEntry>
              <ID>71</ID>
              <Description>"#2"</Description>
              <VariableType>4 Bytes</VariableType>
              <Address>i_challenges_start_addr+8</Address>
              <Offsets><Offset>0</Offset></Offsets>
            </CheatEntry>
          </CheatEntries>
        </CheatEntry>
      </CheatEntries>
    </CheatEntry>
  </CheatEntries>
</CheatTable>"##;

        let tbl = parse_ct_xml(hogwarts_ct, "HogwartsLegacy.ct").unwrap();
        assert!(
            tbl.entries.is_empty(),
            "aucun faux pointeur #2 ne doit fuiter : {:?}",
            tbl.entries
        );
        assert_eq!(tbl.advanced_scripts_skipped, 1);
        assert_eq!(tbl.symbolic_entries_skipped, 2);
    }

    #[test]
    fn resolves_multi_level_relative_parent_child_pointer_chains_and_dropdowns() {
        let ct = r#"<?xml version="1.0" encoding="utf-8"?>
<CheatTable CheatEngineTableVersion="45">
  <CheatEntries>
    <CheatEntry>
      <ID>10</ID>
      <Description>"Player"</Description>
      <GroupHeader>1</GroupHeader>
      <Address>"GameAssembly.dll"+02400000</Address>
      <Offsets>
        <Offset>0</Offset>
        <Offset>B0</Offset>
      </Offsets>
      <CheatEntries>
        <CheatEntry>
          <ID>11</ID>
          <Description>"Weapon 1"</Description>
          <VariableType>Pointer</VariableType>
          <Address>+98</Address>
          <Offsets>
            <Offset>20</Offset>
            <Offset>10</Offset>
          </Offsets>
          <CheatEntries>
            <CheatEntry>
              <ID>12</ID>
              <Description>"damage"</Description>
              <VariableType>Float</VariableType>
              <Address>+64</Address>
            </CheatEntry>
            <CheatEntry>
              <ID>13</ID>
              <Description>"Rarity"</Description>
              <DropDownList ReadOnly="1">
:Tiers
0:Common
1:Rare
2:Legendary
              </DropDownList>
              <LastState Value="2" RealAddress="7FF00010"/>
              <VariableType>2 Bytes</VariableType>
              <Address>+68</Address>
            </CheatEntry>
            <CheatEntry>
              <ID>14</ID>
              <Description>"Keep Active?"</Description>
              <DropDownList>0:No
1:Yes</DropDownList>
              <VariableType>Byte</VariableType>
              <Address>+6A</Address>
            </CheatEntry>
          </CheatEntries>
        </CheatEntry>
      </CheatEntries>
    </CheatEntry>
  </CheatEntries>
</CheatTable>"#;

        let tbl = parse_ct_xml(ct, "DRG.CT").unwrap();
        assert_eq!(tbl.entries.len(), 3);

        assert_eq!(tbl.entries[0].description, "Player › Weapon 1 › damage");
        assert_eq!(
            tbl.entries[0].target,
            CheatTarget::PointerChain {
                module: "GameAssembly.dll".into(),
                base_offset: 0x0240_0000,
                // Parent [0xB0, 0x0] + (+0x98) -> [0xB0, 0x98], puis own [0x10, 0x20] + (+0x64) -> [0xB0, 0x98, 0x10, 0x84]
                offsets: vec![0xB0, 0x98, 0x10, 0x84],
                value_type: CheatValueType::F32,
                default_value: "100.0".into(),
            }
        );

        assert_eq!(tbl.entries[1].value_type(), Some(CheatValueType::I16));
        assert_eq!(tbl.entries[1].default_value(), Some("2"));
        assert!(matches!(
            tbl.entries[1].control,
            CheatUiControl::DropDown { ref options, read_only: true } if options.len() == 3
        ));

        assert!(matches!(
            tbl.entries[2].control,
            CheatUiControl::BooleanToggle { .. }
        ));
        assert_eq!(tbl.entries[2].default_value(), Some("1"));
    }

    #[test]
    fn aob_script_supports_dd_float_and_rejects_partial_assembly() {
        let ok_ct = r#"<CheatTable><CheatEntries><CheatEntry>
          <ID>1</ID><Description>"Durability"</Description>
          <VariableType>Auto Assembler Script</VariableType>
          <AssemblerScript>[ENABLE]
aobscanmodule(DUR, $process, C7 40 74 00 00 00 00)
DUR:
  db C7 40 74
  dd (float)200
  nop 2
[DISABLE]</AssemblerScript></CheatEntry></CheatEntries></CheatTable>"#;
        let tbl = parse_ct_xml(ok_ct, "W3.ct").unwrap();
        assert_eq!(tbl.entries.len(), 1);
        if let CheatTarget::AobPatch {
            module,
            enable_bytes,
            ..
        } = &tbl.entries[0].target
        {
            assert!(module.is_none());
            assert_eq!(enable_bytes.len(), 3 + 4 + 2);
        } else {
            panic!("expected AobPatch");
        }

        let bad_ct = r#"<CheatTable><CheatEntries><CheatEntry>
          <ID>2</ID><Description>"PartialJmp"</Description>
          <VariableType>Auto Assembler Script</VariableType>
          <AssemblerScript>[ENABLE]
aobscanmodule(BAD, Game.exe, 89 47 14 48 8B)
BAD:
  db 90
  jmp somewhere
[DISABLE]</AssemblerScript></CheatEntry></CheatEntries></CheatTable>"#;
        let tbl_bad = parse_ct_xml(bad_ct, "Bad.ct").unwrap();
        assert!(tbl_bad.entries.is_empty());
    }

    #[test]
    fn value_type_encoding_and_pince_pct_roundtrip() {
        let bytes16 = CheatValueType::I16.parse_to_le_bytes("0x01F4").unwrap();
        assert_eq!(bytes16.len(), 2);
        assert_eq!(
            CheatValueType::I16.format_le_bytes(&bytes16).as_deref(),
            Some("500")
        );

        let pct_json = r#"{
            "version": 3,
            "address_tree": [
                ["Gold", ["Game.exe+0x1020", [16, 48]], [2, 10, true, 0], []]
            ]
        }"#;
        let tbl = parse_json_or_linux_table(pct_json, "test.pct").unwrap();
        assert_eq!(tbl.entries.len(), 1);
        assert_eq!(
            tbl.entries[0].target,
            CheatTarget::PointerChain {
                module: "Game.exe".into(),
                base_offset: 0x1020,
                offsets: vec![16, 48],
                value_type: CheatValueType::I32,
                default_value: "999".into(),
            }
        );
    }
}
