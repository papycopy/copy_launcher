// ============================================================================
// cheats/mem_engine.rs — moteur mémoire Linux natif (`/proc/<pid>/maps` +
//   `/proc/<pid>/mem` via `FileExt::{read_at, write_at}`) :
//   - 100 % Rust sûr (zéro `unsafe`, zéro crate externe) ;
//   - résolution de bases PE Wine/Proton (`.exe` / `.dll`) et chaînes de pointeurs ;
//   - application et restauration temps réel des patchs d'octets AOB ;
//   - scanner mémoire interactif (`1er Scan` / `Affiner` / `Modifier`).
// ============================================================================

use anyhow::{Context, Result};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::os::unix::fs::FileExt;
use std::path::Path;

use super::ct_parser::{CheatEntry, CheatTarget, CheatValueType};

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
        .to_lowercase()
}

/// Trouve l'adresse de base d'un module chargé (`.exe`, `.dll` ou binaire ELF) dans
/// `/proc/<pid>/maps` en comparant le nom de fichier sans sensibilité à la casse.
pub fn find_module_base(regions: &[MemoryRegion], module_name: &str) -> Option<u64> {
    let target = path_basename_lower(module_name);
    if target.is_empty() {
        return None;
    }
    regions
        .iter()
        .filter(|r| {
            r.pathname
                .as_deref()
                .is_some_and(|p| path_basename_lower(p) == target)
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

    pub fn read_u64_ptr(&self, addr: u64) -> Result<u64> {
        let mut buf = [0u8; 8];
        self.read_exact_at(addr, &mut buf)?;
        Ok(u64::from_le_bytes(buf))
    }

    /// Résout une chaîne de pointeurs 64-bit :
    /// `ptr_0 = base(module) + base_offset`, puis pour chaque `off` : `addr = *addr + off`.
    pub fn resolve_pointer_chain(
        &self,
        regions: &[MemoryRegion],
        module: &str,
        base_offset: u64,
        offsets: &[i64],
    ) -> Result<u64> {
        let base = find_module_base(regions, module)
            .with_context(|| format!("module « {module} » non encore mappé dans le processus"))?;
        let mut addr = base.wrapping_add(base_offset);
        for &off in offsets {
            let deref = self.read_u64_ptr(addr)?;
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

    /// Recherche une signature d'octets AOB (`None` = joker `??`) dans les segments
    /// exécutables/lisibles d'un module donné (ou de tout le processus).
    pub fn scan_aob(
        &self,
        regions: &[MemoryRegion],
        module: Option<&str>,
        pattern: &[Option<u8>],
    ) -> Option<u64> {
        if pattern.is_empty() {
            return None;
        }
        let target_mod = module.map(path_basename_lower);
        let mut chunk = vec![0u8; 64 * 1024];

        for reg in regions {
            if !reg.readable || reg.size() == 0 || reg.size() > 512 * 1024 * 1024 {
                continue;
            }
            if let Some(ref tm) = target_mod {
                let matches_mod = reg
                    .pathname
                    .as_deref()
                    .is_some_and(|p| path_basename_lower(p) == *tm);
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
Lancez le jeu directement depuis Copy Launcher (qui est alors processus parent autorisé), \
ou autorisez temporairement `sudo sysctl kernel.yama.ptrace_scope=0`."
        )
    } else {
        anyhow::anyhow!("Ouverture de /proc/{pid}/mem impossible : {err}")
    }
}

fn find_pattern_in_slice(haystack: &[u8], pattern: &[Option<u8>]) -> Option<usize> {
    if haystack.len() < pattern.len() {
        return None;
    }
    'outer: for i in 0..=(haystack.len() - pattern.len()) {
        for (j, pat) in pattern.iter().enumerate() {
            if let Some(b) = pat
                && haystack[i + j] != *b
            {
                continue 'outer;
            }
        }
        return Some(i);
    }
    None
}

/// État des patchs d'instructions AOB appliqués sur un PID en cours, afin de
/// restaurer exactement les octets originaux dès la désactivation d'un cheat.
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

    /// Applique un cycle temps réel de tous les cheats actifs et restaure les
    /// patchs AOB qui viennent d'être décochés par l'utilisateur.
    pub fn tick_apply(
        &mut self,
        pid: u32,
        entries: &[CheatEntry],
        enabled_ids: &[String],
        overrides: &HashMap<String, String>,
    ) -> Result<usize> {
        self.reset_if_pid_changed(pid);
        let mem = ProcessMemory::open_rw(pid)?;
        let regions = read_proc_maps(pid)?;

        // 1. Restaure immédiatement les patchs AOB désactivés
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
                        mem.resolve_pointer_chain(&regions, module, *base_offset, offsets),
                        value_type.parse_to_le_bytes(val_str),
                    ) && mem.write_all_at(addr, &bytes).is_ok()
                    {
                        ok_count += 1;
                    }
                }
                CheatTarget::AbsoluteAddr {
                    addr,
                    value_type,
                    default_value,
                } => {
                    let val_str = overrides
                        .get(&entry.id)
                        .map(String::as_str)
                        .unwrap_or(default_value.as_str());
                    if let Ok(bytes) = value_type.parse_to_le_bytes(val_str)
                        && mem.write_all_at(*addr, &bytes).is_ok()
                    {
                        ok_count += 1;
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
                    if let Some(base_hit) = mem.scan_aob(&regions, module.as_deref(), pattern) {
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
    /// Premier scan : parcourt les régions `rw-` de données du jeu par blocs de 64 Ko
    /// (plafonné à `max_hits` résultats et 2 Go de mémoire scannée pour rester instantané).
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

    /// Scan suivant : filtre les adresses candidates précédentes ayant pris la nouvelle valeur.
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
    fn parses_proc_maps_and_locates_wine_pe_module_base() {
        let sample = "\
00400000-00401000 r--p 00000000 103:02 42 /games/Hades/x64/Hades.exe
00401000-01200000 r-xp 00001000 103:02 42 /games/Hades/x64/Hades.exe
7f1000000000-7f1000020000 rw-p 00000000 00:00 0 [heap]
";
        let regs = parse_proc_maps(sample);
        assert_eq!(regs.len(), 3);
        assert_eq!(find_module_base(&regs, "hades.exe"), Some(0x0040_0000));
        assert_eq!(find_module_base(&regs, "Unknown.dll"), None);
    }

    #[test]
    fn live_proc_mem_reads_writes_scans_and_restores_patches_on_self() {
        let pid = std::process::id();

        // Tampon mémoire dédié sur le tas de notre propre processus de test
        let mut target_box = Box::new([0x1337_4242_i32, 0x0055_AA11_i32, 0x1337_4242_i32]);
        let addr_0 = (&raw const target_box[0]) as usize as u64;
        let addr_1 = (&raw const target_box[1]) as usize as u64;

        // 1. Lecture & écriture directe via /proc/<self>/mem (FileExt::read_at / write_at)
        LiveScanner::write_single(pid, addr_0, CheatValueType::I32, "999999").unwrap();
        let preview = LiveScanner::read_preview(pid, &[addr_0, addr_1], CheatValueType::I32, 10);
        assert_eq!(preview.len(), 2);
        assert_eq!(preview[0].current, "999999");

        // 2. Filtrage next_scan sur candidats
        target_box[1] = 777_888;
        let filtered =
            LiveScanner::next_scan(pid, &[addr_0, addr_1], CheatValueType::I32, "777888").unwrap();
        assert_eq!(filtered, vec![addr_1]);

        // 3. Cycle ActivePatchTracker sur AbsoluteAddr
        let entry = CheatEntry {
            id: "gold_inf".into(),
            description: "Or infini".into(),
            target: CheatTarget::AbsoluteAddr {
                addr: addr_1,
                value_type: CheatValueType::I32,
                default_value: "50000".into(),
            },
        };
        let mut tracker = ActivePatchTracker::default();
        let mut overrides = HashMap::new();
        let applied = tracker
            .tick_apply(
                pid,
                std::slice::from_ref(&entry),
                &["gold_inf".into()],
                &overrides,
            )
            .unwrap();
        assert_eq!(applied, 1);
        assert_eq!(
            LiveScanner::read_preview(pid, &[addr_1], CheatValueType::I32, 1)[0].current,
            "50000"
        );

        overrides.insert("gold_inf".into(), "123456".into());
        tracker
            .tick_apply(pid, &[entry], &["gold_inf".into()], &overrides)
            .unwrap();
        assert_eq!(
            LiveScanner::read_preview(pid, &[addr_1], CheatValueType::I32, 1)[0].current,
            "123456"
        );
    }
}
