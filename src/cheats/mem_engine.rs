// ============================================================================
// cheats/mem_engine.rs — moteur mémoire Linux natif (`/proc/<pid>/maps` +
//   `/proc/<pid>/mem` via `FileExt::{read_at, write_at}`) :
//   - 100 % Rust sûr (zéro `unsafe`, zéro crate externe) ;
//   - support automatique des exécutables Windows 32-bit (`PE32` WoW64) et
//     64-bit (`PE32+` / ELF64) ;
//   - résolution de `$process` et des binaires `-Win64-Shipping.exe` ;
//   - lecture temps réel non intrusive des valeurs courantes pour l'UI GTK4 ;
//   - patchs AOB & Module+Offset avec vérification `assert` et restauration ;
//   - scanner mémoire interactif (`1er Scan` / `Affiner` / `Modifier`).
// ============================================================================

use anyhow::{Context, Result};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::os::unix::fs::FileExt;
use std::path::Path;

use super::ct_parser::{CheatEntry, CheatTarget, CheatValueType};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerWidth {
    Bits32,
    Bits64,
}

#[derive(Debug, Clone)]
pub struct MemoryRegion {
    pub start: u64,
    pub end: u64,
    pub readable: bool,
    pub writable: bool,
    pub executable: bool,
    pub pathname: Option<String>,
}

impl MemoryRegion {
    pub fn size(&self) -> u64 {
        self.end.saturating_sub(self.start)
    }
}

/// Analyse le contenu de `/proc/<pid>/maps`.
pub fn parse_proc_maps(content: &str) -> Vec<MemoryRegion> {
    let mut out = Vec::new();
    for line in content.lines() {
        let mut cols = line.split_whitespace();
        let Some(range) = cols.next() else {
            continue;
        };
        let Some(perms) = cols.next() else {
            continue;
        };
        let _offset = cols.next();
        let _dev = cols.next();
        let _inode = cols.next();
        let rest: Vec<&str> = cols.collect();
        let pathname = (!rest.is_empty()).then(|| rest.join(" "));

        let Some((s_hex, e_hex)) = range.split_once('-') else {
            continue;
        };
        let (Ok(start), Ok(end)) = (
            u64::from_str_radix(s_hex, 16),
            u64::from_str_radix(e_hex, 16),
        ) else {
            continue;
        };
        let pb = perms.as_bytes();
        out.push(MemoryRegion {
            start,
            end,
            readable: pb.first() == Some(&b'r'),
            writable: pb.get(1) == Some(&b'w'),
            executable: pb.get(2) == Some(&b'x'),
            pathname,
        });
    }
    out
}

pub fn read_proc_maps(pid: u32) -> Result<Vec<MemoryRegion>> {
    let raw = std::fs::read_to_string(format!("/proc/{pid}/maps"))
        .with_context(|| format!("lecture de /proc/{pid}/maps impossible"))?;
    Ok(parse_proc_maps(&raw))
}

fn path_basename_lower(p: &str) -> String {
    p.trim_end_matches(" (deleted)")
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(p)
        .to_ascii_lowercase()
}

fn effective_module_query<'a>(module_name: &'a str, main_exe: Option<&'a str>) -> &'a str {
    let m = module_name.trim();
    if (m.is_empty() || m.eq_ignore_ascii_case("$process") || m.eq_ignore_ascii_case("process"))
        && let Some(exe) = main_exe
    {
        return exe;
    }
    m
}

fn module_names_match(mapped_basename_low: &str, target_low: &str) -> bool {
    if mapped_basename_low == target_low {
        return true;
    }
    // Tolérance Unreal Engine : table ciblant `HogwartsLegacy.exe` alors que le binaire
    // réel mappé est `HogwartsLegacy-Win64-Shipping.exe` (ou inversement).
    if let (Some(a_stem), Some(b_stem)) = (
        mapped_basename_low.strip_suffix(".exe"),
        target_low.strip_suffix(".exe"),
    ) {
        let a_core = a_stem
            .trim_end_matches("-win64-shipping")
            .trim_end_matches("-wingdk-shipping");
        let b_core = b_stem
            .trim_end_matches("-win64-shipping")
            .trim_end_matches("-wingdk-shipping");
        if a_core.len() >= 4 && a_core == b_core {
            return true;
        }
    }
    false
}

/// Trouve l'adresse de base d'un module chargé (`.exe`, `.dll` ou binaire ELF) dans
/// `/proc/<pid>/maps`, en résolvant aussi l'alias Cheat Engine `$process`.
pub fn find_module_base_ext(
    regions: &[MemoryRegion],
    module_name: &str,
    main_exe_name: Option<&str>,
) -> Option<u64> {
    let eff = effective_module_query(module_name, main_exe_name);
    let target = path_basename_lower(eff);
    if target.is_empty() {
        return None;
    }
    regions
        .iter()
        .filter(|r| {
            r.pathname
                .as_deref()
                .is_some_and(|p| module_names_match(&path_basename_lower(p), &target))
        })
        .map(|r| r.start)
        .min()
}

/// Poignée de lecture/écriture directe dans `/proc/<pid>/mem`.
pub struct ProcessMemory {
    pid: u32,
    file: File,
}

impl ProcessMemory {
    pub fn open_ro(pid: u32) -> Result<Self> {
        let path = format!("/proc/{pid}/mem");
        let file = OpenOptions::new()
            .read(true)
            .open(&path)
            .map_err(|e| explain_mem_open_error(pid, e))?;
        Ok(Self { pid, file })
    }

    pub fn open_rw(pid: u32) -> Result<Self> {
        let path = format!("/proc/{pid}/mem");
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .map_err(|e| explain_mem_open_error(pid, e))?;
        Ok(Self { pid, file })
    }

    pub fn read_exact_at(&self, addr: u64, buf: &mut [u8]) -> Result<()> {
        self.file
            .read_exact_at(buf, addr)
            .with_context(|| format!("lecture mémoire @ 0x{addr:X} (PID {})", self.pid))
    }

    pub fn write_all_at(&self, addr: u64, buf: &[u8]) -> Result<()> {
        self.file
            .write_all_at(buf, addr)
            .with_context(|| format!("écriture mémoire @ 0x{addr:X} (PID {})", self.pid))
    }

    /// Détecte automatiquement si le module chargé à `module_base` est un exécutable
    /// 32-bit (`PE32` `0x014C` / `ELF32`) ou 64-bit (`PE32+` `0x8664` / `ELF64`).
    pub fn detect_pointer_width(&self, module_base: u64) -> PointerWidth {
        let mut hdr = [0u8; 64];
        if self.read_exact_at(module_base, &mut hdr).is_err() {
            return PointerWidth::Bits64;
        }
        if &hdr[0..2] == b"MZ" {
            let lfanew = u32::from_le_bytes([hdr[0x3C], hdr[0x3D], hdr[0x3E], hdr[0x3F]]) as u64;
            if lfanew < 0x1000 {
                let mut pe = [0u8; 6];
                if self.read_exact_at(module_base + lfanew, &mut pe).is_ok()
                    && &pe[0..4] == b"PE\0\0"
                {
                    let machine = u16::from_le_bytes([pe[4], pe[5]]);
                    if machine == 0x014C {
                        return PointerWidth::Bits32;
                    }
                }
            }
        } else if &hdr[0..4] == b"\x7FELF" && hdr[4] == 1 {
            return PointerWidth::Bits32;
        }
        PointerWidth::Bits64
    }

    pub fn read_ptr(&self, addr: u64, width: PointerWidth) -> Result<u64> {
        match width {
            PointerWidth::Bits32 => {
                let mut buf = [0u8; 4];
                self.read_exact_at(addr, &mut buf)?;
                Ok(u64::from(u32::from_le_bytes(buf)))
            }
            PointerWidth::Bits64 => {
                let mut buf = [0u8; 8];
                self.read_exact_at(addr, &mut buf)?;
                Ok(u64::from_le_bytes(buf))
            }
        }
    }

    pub fn follow_offsets(
        &self,
        mut addr: u64,
        offsets: &[i64],
        width: PointerWidth,
    ) -> Result<u64> {
        for &off in offsets {
            let deref = self.read_ptr(addr, width)?;
            if deref < 0x1000 {
                anyhow::bail!("pointeur nul ou non initialisé @ 0x{addr:X}");
            }
            addr = if off >= 0 {
                deref.wrapping_add(off as u64)
            } else {
                deref.wrapping_sub(off.unsigned_abs())
            };
        }
        Ok(addr)
    }

    /// Résout une chaîne de pointeurs (32-bit ou 64-bit selon l'en-tête PE du module).
    pub fn resolve_pointer_chain(
        &self,
        regions: &[MemoryRegion],
        module: &str,
        main_exe_name: Option<&str>,
        base_offset: u64,
        offsets: &[i64],
    ) -> Result<u64> {
        let base = find_module_base_ext(regions, module, main_exe_name)
            .with_context(|| format!("module « {module} » non encore mappé"))?;
        let width = self.detect_pointer_width(base);
        self.follow_offsets(base.wrapping_add(base_offset), offsets, width)
    }

    /// Recherche une signature d'octets AOB (`None` = joker `??`).
    pub fn scan_aob(
        &self,
        regions: &[MemoryRegion],
        module: Option<&str>,
        main_exe_name: Option<&str>,
        pattern: &[Option<u8>],
    ) -> Option<u64> {
        if pattern.is_empty() {
            return None;
        }
        let target_mod = module
            .map(|m| effective_module_query(m, main_exe_name))
            .map(path_basename_lower)
            .filter(|s| !s.is_empty());
        let mut chunk = vec![0u8; 64 * 1024];

        for reg in regions {
            if !reg.readable || reg.size() == 0 || reg.size() > 512 * 1024 * 1024 {
                continue;
            }
            if let Some(ref tm) = target_mod {
                let matches_mod = reg
                    .pathname
                    .as_deref()
                    .is_some_and(|p| module_names_match(&path_basename_lower(p), tm));
                if !matches_mod && !reg.executable {
                    continue;
                }
                if reg.pathname.is_some() && !matches_mod {
                    continue;
                }
            } else if !reg.executable {
                continue;
            }

            let step = chunk.len().saturating_sub(pattern.len());
            if step == 0 {
                continue;
            }
            let mut cursor = reg.start;
            while cursor < reg.end {
                let to_read = ((reg.end - cursor) as usize).min(chunk.len());
                if to_read < pattern.len() {
                    break;
                }
                if self
                    .file
                    .read_exact_at(&mut chunk[..to_read], cursor)
                    .is_ok()
                    && let Some(pos) = find_pattern_in_slice(&chunk[..to_read], pattern)
                {
                    return Some(cursor + pos as u64);
                }
                cursor = cursor.saturating_add(step as u64);
            }
        }
        None
    }
}

fn explain_mem_open_error(pid: u32, err: std::io::Error) -> anyhow::Error {
    if err.kind() == std::io::ErrorKind::PermissionDenied {
        anyhow::anyhow!(
            "Accès refusé à /proc/{pid}/mem (Yama ptrace_scope). \
Lancez le jeu directement depuis Copy Launcher (processus parent autorisé), \
ou autorisez temporairement `sudo sysctl kernel.yama.ptrace_scope=0`."
        )
    } else {
        anyhow::anyhow!("Ouverture de /proc/{pid}/mem impossible : {err}")
    }
}

fn slice_matches_pattern(bytes: &[u8], pattern: &[Option<u8>]) -> bool {
    bytes.len() >= pattern.len()
        && pattern
            .iter()
            .enumerate()
            .all(|(i, p)| p.is_none_or(|b| bytes[i] == b))
}

fn find_pattern_in_slice(haystack: &[u8], pattern: &[Option<u8>]) -> Option<usize> {
    if haystack.len() < pattern.len() {
        return None;
    }
    (0..=(haystack.len() - pattern.len())).find(|&i| slice_matches_pattern(&haystack[i..], pattern))
}

/// Lit en lecture seule les valeurs actuelles en mémoire des pointeurs d'une table
/// lorsque le jeu est en cours d'exécution (aperçu live non intrusif dans l'UI GTK4).
pub fn read_entries_live_values(
    pid: u32,
    main_exe_name: Option<&str>,
    entries: &[CheatEntry],
) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let (Ok(mem), Ok(regions)) = (ProcessMemory::open_ro(pid), read_proc_maps(pid)) else {
        return out;
    };
    let mut buf = [0u8; 8];

    for entry in entries {
        match &entry.target {
            CheatTarget::PointerChain {
                module,
                base_offset,
                offsets,
                value_type,
                ..
            } => {
                let len = value_type.byte_len();
                if let Ok(addr) = mem.resolve_pointer_chain(
                    &regions,
                    module,
                    main_exe_name,
                    *base_offset,
                    offsets,
                ) && mem.read_exact_at(addr, &mut buf[..len]).is_ok()
                    && let Some(val_s) =
                        value_type.format_le_bytes_ext(&buf[..len], entry.show_as_hex)
                {
                    out.insert(entry.id.clone(), val_s);
                }
            }
            CheatTarget::AbsoluteAddr {
                addr,
                offsets,
                value_type,
                ..
            } => {
                let len = value_type.byte_len();
                if let Ok(final_addr) = mem.follow_offsets(*addr, offsets, PointerWidth::Bits64)
                    && mem.read_exact_at(final_addr, &mut buf[..len]).is_ok()
                    && let Some(val_s) =
                        value_type.format_le_bytes_ext(&buf[..len], entry.show_as_hex)
                {
                    out.insert(entry.id.clone(), val_s);
                }
            }
            _ => {}
        }
    }
    out
}

/// État des patchs d'instructions appliqués sur un PID en cours, afin de restaurer
/// exactement les octets originaux dès la désactivation d'un cheat.
#[derive(Default)]
pub struct ActivePatchTracker {
    pid: u32,
    applied: HashMap<String, (u64, Vec<u8>)>,
}

impl ActivePatchTracker {
    pub fn reset_if_pid_changed(&mut self, pid: u32) {
        if self.pid != pid {
            self.pid = pid;
            self.applied.clear();
        }
    }

    pub fn has_applied_patches(&self) -> bool {
        !self.applied.is_empty()
    }

    pub fn tick_apply(
        &mut self,
        pid: u32,
        main_exe_name: Option<&str>,
        entries: &[CheatEntry],
        enabled_ids: &[String],
        overrides: &HashMap<String, String>,
    ) -> Result<usize> {
        self.reset_if_pid_changed(pid);
        let mem = ProcessMemory::open_rw(pid)?;
        let regions = read_proc_maps(pid)?;

        // 1. Restaure immédiatement les patchs code désactivés
        let to_restore: Vec<String> = self
            .applied
            .keys()
            .filter(|id| !enabled_ids.iter().any(|e| e == *id))
            .cloned()
            .collect();
        for id in to_restore {
            if let Some((addr, orig_bytes)) = self.applied.remove(&id) {
                let _ = mem.write_all_at(addr, &orig_bytes);
            }
        }

        // 2. Applique/gèle chaque cheat actif
        let mut ok_count = 0usize;
        for entry in entries {
            if !enabled_ids.iter().any(|id| id == &entry.id) {
                continue;
            }
            match &entry.target {
                CheatTarget::PointerChain {
                    module,
                    base_offset,
                    offsets,
                    value_type,
                    default_value,
                } => {
                    let val_str = overrides
                        .get(&entry.id)
                        .map(String::as_str)
                        .unwrap_or(default_value.as_str());
                    if let (Ok(addr), Ok(bytes)) = (
                        mem.resolve_pointer_chain(
                            &regions,
                            module,
                            main_exe_name,
                            *base_offset,
                            offsets,
                        ),
                        value_type.parse_to_le_bytes(val_str),
                    ) && mem.write_all_at(addr, &bytes).is_ok()
                    {
                        ok_count += 1;
                    }
                }
                CheatTarget::AbsoluteAddr {
                    addr,
                    offsets,
                    value_type,
                    default_value,
                } => {
                    let val_str = overrides
                        .get(&entry.id)
                        .map(String::as_str)
                        .unwrap_or(default_value.as_str());
                    if let (Ok(final_addr), Ok(bytes)) = (
                        mem.follow_offsets(*addr, offsets, PointerWidth::Bits64),
                        value_type.parse_to_le_bytes(val_str),
                    ) && mem.write_all_at(final_addr, &bytes).is_ok()
                    {
                        ok_count += 1;
                    }
                }
                CheatTarget::ModuleOffsetPatch {
                    module,
                    offset,
                    assert_bytes,
                    enable_bytes,
                } => {
                    if self.applied.contains_key(&entry.id) {
                        ok_count += 1;
                        continue;
                    }
                    if let Some(base) = find_module_base_ext(&regions, module, main_exe_name) {
                        let patch_addr = base.wrapping_add(*offset);
                        if let Some(pat) = assert_bytes {
                            let mut check = vec![0u8; pat.len()];
                            if mem.read_exact_at(patch_addr, &mut check).is_err()
                                || !slice_matches_pattern(&check, pat)
                            {
                                continue;
                            }
                        }
                        let mut orig = vec![0u8; enable_bytes.len()];
                        if mem.read_exact_at(patch_addr, &mut orig).is_ok()
                            && mem.write_all_at(patch_addr, enable_bytes).is_ok()
                        {
                            self.applied.insert(entry.id.clone(), (patch_addr, orig));
                            ok_count += 1;
                        }
                    }
                }
                CheatTarget::AobPatch {
                    module,
                    pattern,
                    patch_offset,
                    enable_bytes,
                } => {
                    if self.applied.contains_key(&entry.id) {
                        ok_count += 1;
                        continue;
                    }
                    if let Some(base_hit) =
                        mem.scan_aob(&regions, module.as_deref(), main_exe_name, pattern)
                    {
                        let patch_addr = base_hit + (*patch_offset as u64);
                        let mut orig = vec![0u8; enable_bytes.len()];
                        if mem.read_exact_at(patch_addr, &mut orig).is_ok()
                            && mem.write_all_at(patch_addr, enable_bytes).is_ok()
                        {
                            self.applied.insert(entry.id.clone(), (patch_addr, orig));
                            ok_count += 1;
                        }
                    }
                }
                CheatTarget::EngineBuiltin { .. } => {}
            }
        }
        Ok(ok_count)
    }

    pub fn restore_all(&mut self, pid: u32) {
        if self.applied.is_empty() || !Path::new(&format!("/proc/{pid}/mem")).exists() {
            self.applied.clear();
            return;
        }
        if let Ok(mem) = ProcessMemory::open_rw(pid) {
            for (_, (addr, orig)) in self.applied.drain() {
                let _ = mem.write_all_at(addr, &orig);
            }
        } else {
            self.applied.clear();
        }
    }
}

// ============================================================================
// Scanner mémoire interactif temps réel (`1er Scan` -> `Affiner` -> `Modifier`)
// ============================================================================

#[derive(Debug, Clone)]
pub struct ScanHit {
    pub addr: u64,
    pub current: String,
}

pub struct LiveScanner;

impl LiveScanner {
    pub fn first_scan(
        pid: u32,
        vtype: CheatValueType,
        value_str: &str,
        max_hits: usize,
    ) -> Result<Vec<u64>> {
        let needle = vtype.parse_to_le_bytes(value_str)?;
        let step = needle.len();
        let mem = ProcessMemory::open_ro(pid)?;
        let regions = read_proc_maps(pid)?;

        let mut hits = Vec::new();
        let mut scanned_bytes = 0u64;
        const MAX_SCAN_BYTES: u64 = 2 * 1024 * 1024 * 1024;
        let mut chunk = vec![0u8; 64 * 1024];

        for reg in regions {
            if !reg.readable || !reg.writable || reg.size() == 0 || reg.size() > 256 * 1024 * 1024 {
                continue;
            }
            if let Some(ref p) = reg.pathname
                && (p.starts_with("/dev/")
                    || p.starts_with("/usr/lib")
                    || p.starts_with("[v")
                    || p.contains("libGL")
                    || p.contains("vulkan"))
            {
                continue;
            }

            let mut cursor = reg.start;
            while cursor < reg.end {
                if scanned_bytes >= MAX_SCAN_BYTES || hits.len() >= max_hits {
                    return Ok(hits);
                }
                let to_read = ((reg.end - cursor) as usize).min(chunk.len());
                if to_read < step {
                    break;
                }
                if mem
                    .file
                    .read_exact_at(&mut chunk[..to_read], cursor)
                    .is_ok()
                {
                    let mut off = 0usize;
                    while off + step <= to_read {
                        if chunk[off..off + step] == needle[..] {
                            hits.push(cursor + off as u64);
                            if hits.len() >= max_hits {
                                return Ok(hits);
                            }
                        }
                        off += step;
                    }
                }
                scanned_bytes += to_read as u64;
                cursor += to_read as u64;
            }
        }
        Ok(hits)
    }

    pub fn next_scan(
        pid: u32,
        candidates: &[u64],
        vtype: CheatValueType,
        value_str: &str,
    ) -> Result<Vec<u64>> {
        let needle = vtype.parse_to_le_bytes(value_str)?;
        let mem = ProcessMemory::open_ro(pid)?;
        let mut buf = vec![0u8; needle.len()];
        let mut kept = Vec::new();
        for &addr in candidates {
            if mem.read_exact_at(addr, &mut buf).is_ok() && buf == needle {
                kept.push(addr);
            }
        }
        Ok(kept)
    }

    pub fn read_preview(
        pid: u32,
        candidates: &[u64],
        vtype: CheatValueType,
        limit: usize,
    ) -> Vec<ScanHit> {
        let Ok(mem) = ProcessMemory::open_ro(pid) else {
            return Vec::new();
        };
        let mut buf = vec![0u8; vtype.byte_len()];
        let mut out = Vec::new();
        for &addr in candidates.iter().take(limit) {
            if mem.read_exact_at(addr, &mut buf).is_ok()
                && let Some(s) = vtype.format_le_bytes(&buf)
            {
                out.push(ScanHit { addr, current: s });
            }
        }
        out
    }

    pub fn write_single(pid: u32, addr: u64, vtype: CheatValueType, val_str: &str) -> Result<()> {
        let bytes = vtype.parse_to_le_bytes(val_str)?;
        let mem = ProcessMemory::open_rw(pid)?;
        mem.write_all_at(addr, &bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_proc_maps_resolves_dollar_process_and_shipping_exe() {
        let sample = "\
00400000-00401000 r--p 00000000 103:02 42 /games/Banishers/Banishers-Win64-Shipping.exe
00401000-01200000 r-xp 00001000 103:02 42 /games/Banishers/Banishers-Win64-Shipping.exe
7f1000000000-7f1000020000 rw-p 00000000 00:00 0 [heap]
";
        let regs = parse_proc_maps(sample);
        assert_eq!(regs.len(), 3);
        assert_eq!(
            find_module_base_ext(&regs, "$process", Some("Banishers-Win64-Shipping.exe")),
            Some(0x0040_0000)
        );
        assert_eq!(
            find_module_base_ext(&regs, "Banishers.exe", None),
            Some(0x0040_0000)
        );
        assert_eq!(find_module_base_ext(&regs, "Unknown.dll", None), None);
    }

    #[test]
    fn live_proc_mem_reads_writes_32bit_ptrs_and_live_values_on_self() {
        let pid = std::process::id();

        let mut target_box = Box::new([0x1337_4242_i32, 0x0055_AA11_i32, 0x1337_4242_i32]);
        let addr_0 = (&raw const target_box[0]) as usize as u64;
        let addr_1 = (&raw const target_box[1]) as usize as u64;

        LiveScanner::write_single(pid, addr_0, CheatValueType::I32, "999999").unwrap();
        let preview = LiveScanner::read_preview(pid, &[addr_0, addr_1], CheatValueType::I32, 10);
        assert_eq!(preview.len(), 2);
        assert_eq!(preview[0].current, "999999");

        target_box[1] = 777_888;
        let filtered =
            LiveScanner::next_scan(pid, &[addr_0, addr_1], CheatValueType::I32, "777888").unwrap();
        assert_eq!(filtered, vec![addr_1]);

        let entry = CheatEntry::simple(
            "gold_inf",
            "Or infini",
            CheatTarget::AbsoluteAddr {
                addr: addr_1,
                offsets: Vec::new(),
                value_type: CheatValueType::I32,
                default_value: "50000".into(),
            },
        );

        let live_before = read_entries_live_values(pid, None, std::slice::from_ref(&entry));
        assert_eq!(
            live_before.get("gold_inf").map(String::as_str),
            Some("777888")
        );

        let mut tracker = ActivePatchTracker::default();
        let mut overrides = HashMap::new();
        let applied = tracker
            .tick_apply(
                pid,
                None,
                std::slice::from_ref(&entry),
                &["gold_inf".into()],
                &overrides,
            )
            .unwrap();
        assert_eq!(applied, 1);

        overrides.insert("gold_inf".into(), "0x1E240".into()); // 123456 en hex !
        tracker
            .tick_apply(
                pid,
                None,
                std::slice::from_ref(&entry),
                &["gold_inf".into()],
                &overrides,
            )
            .unwrap();
        let live_after = read_entries_live_values(pid, None, std::slice::from_ref(&entry));
        assert_eq!(
            live_after.get("gold_inf").map(String::as_str),
            Some("123456")
        );
    }
}
