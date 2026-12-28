// ============================================================================
// ui/tex_cache.rs — cache mémoire de textures GDK (`gdk::Texture`), synthèse
//   d'arrière-plan flouté (*ambient backdrop*) pour les bannières horizontales
//   et mise en cache de la liste des binaires Proton disponibles.
// ============================================================================

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gtk4::gdk;
use gtk4::gdk_pixbuf::{Colorspace, InterpType, Pixbuf};

#[derive(Hash, PartialEq, Eq, Clone)]
struct TexKey {
    path: PathBuf,
    w: i32,
    h: i32,
}

thread_local! {
    static TEX_CACHE: RefCell<HashMap<TexKey, gdk::Texture>> = RefCell::new(HashMap::new());
    static PROTON_CACHE: RefCell<Option<Rc<Vec<PathBuf>>>> = const { RefCell::new(None) };
}

/// Vide le cache de textures pour un jeu donné (ou tout le cache si `None`),
/// par exemple après l'actualisation d'une jaquette en arrière-plan.
pub fn invalidate_textures(for_dir_or_file: Option<&Path>) {
    TEX_CACHE.with(|cache| {
        let mut map = cache.borrow_mut();
        match for_dir_or_file {
            None => map.clear(),
            Some(prefix) => map.retain(|k, _| !k.path.starts_with(prefix) && k.path != prefix),
        }
    });
}

/// Retourne la liste des installations Proton détectées, mise en cache en mémoire
/// pour éviter de relire le disque sur chaque carte lors du filtrage clavier.
pub fn cached_proton_list() -> Rc<Vec<PathBuf>> {
    PROTON_CACHE.with(|slot| {
        if let Some(existing) = slot.borrow().as_ref() {
            return existing.clone();
        }
        let detected = Rc::new(crate::prefix::list_proton());
        *slot.borrow_mut() = Some(detected.clone());
        detected
    })
}

/// Force le rafraîchissement de la liste Proton (ex. après installation de dépendances).
pub fn invalidate_proton_cache() {
    PROTON_CACHE.with(|slot| {
        *slot.borrow_mut() = None;
    });
}

/// Charge et met en cache une image remplissant exactement `(w, h)` sans aucune bande noire :
/// - si le ratio source est déjà proche de `w / h` (écart relatif <= 14 %), effectue une
///   découpe centrale légère puis un redimensionnement bilinéaire net bord à bord ;
/// - sinon, génère un fond ambiant flouté et assombri (*ambient blur backdrop*) sur `(w, h)`
///   et y centre l'image nette intacte.
pub fn load_cover_fill_texture(path: &Path, w: i32, h: i32) -> Option<gdk::Texture> {
    if !path.is_file() || w <= 0 || h <= 0 {
        return None;
    }
    let key = TexKey {
        path: path.to_path_buf(),
        w,
        h,
    };
    if let Some(hit) = TEX_CACHE.with(|c| c.borrow().get(&key).cloned()) {
        return Some(hit);
    }

    let src = Pixbuf::from_file(path).ok()?;
    let sw = src.width().max(1);
    let sh = src.height().max(1);
    let src_ratio = sw as f64 / sh as f64;
    let target_ratio = w as f64 / h as f64;
    let rel_diff = ((src_ratio - target_ratio) / target_ratio).abs();

    let final_pb = if rel_diff <= 0.14 {
        crop_and_scale_fill(&src, w, h)?
    } else {
        compose_ambient_poster(&src, w, h)?
    };

    let tex = gdk::Texture::for_pixbuf(&final_pb);
    TEX_CACHE.with(|c| {
        if c.borrow().len() > 512 {
            c.borrow_mut().clear();
        }
        c.borrow_mut().insert(key, tex.clone());
    });
    Some(tex)
}

/// Charge et met en cache une affiche `2:3` de dimensions exactes `(w, h)` :
/// - si l'image source a déjà un ratio proche de `2:3` (`600×900`), elle remplit `(w, h)` ;
/// - si l'image source est une bannière horizontale (`460×215`), génère un fond flouté
///   assombri (*ambient blur backdrop*) sur `(w, h)` et y centre la bannière nette sans
///   aucune bande noire disgracieuse ni déformation du logo.
pub fn load_poster_2x3_texture(path: &Path, w: i32, h: i32) -> Option<gdk::Texture> {
    load_cover_fill_texture(path, w, h)
}

fn crop_and_scale_fill(src: &Pixbuf, w: i32, h: i32) -> Option<Pixbuf> {
    let sw = src.width().max(1);
    let sh = src.height().max(1);
    let src_ratio = sw as f64 / sh as f64;
    let target_ratio = w as f64 / h.max(1) as f64;
    let cropped = if src_ratio >= target_ratio {
        let crop_w = ((sh as f64 * target_ratio).round() as i32).clamp(1, sw);
        let crop_x = (sw - crop_w) / 2;
        src.new_subpixbuf(crop_x, 0, crop_w, sh)
    } else {
        let crop_h = ((sw as f64 / target_ratio).round() as i32).clamp(1, sh);
        let crop_y = (sh - crop_h) / 2;
        src.new_subpixbuf(0, crop_y, sw, crop_h)
    };
    cropped.scale_simple(w, h, InterpType::Bilinear)
}

/// Synthétise un fond ambiant flouté et assombri (downscale basse résolution + upscale bilinéaire)
/// recouvert au centre par l'image source parfaitement nette (compatible portrait et paysage).
fn compose_ambient_poster(src: &Pixbuf, w: i32, h: i32) -> Option<Pixbuf> {
    // 1. Découpe centrale au ratio cible (horizontal ou vertical) pour remplir le fond sans étirement
    let sw = src.width().max(1);
    let sh = src.height().max(1);
    let src_ratio = sw as f64 / sh as f64;
    let target_ratio = w as f64 / h.max(1) as f64;
    let cropped = if src_ratio >= target_ratio {
        let crop_w = ((sh as f64 * target_ratio).round() as i32).clamp(1, sw);
        let crop_x = (sw - crop_w) / 2;
        src.new_subpixbuf(crop_x, 0, crop_w, sh)
    } else {
        let crop_h = ((sw as f64 / target_ratio).round() as i32).clamp(1, sh);
        let crop_y = (sh - crop_h) / 2;
        src.new_subpixbuf(0, crop_y, sw, crop_h)
    };

    let (blur_w, blur_h) = if w >= h { (22, 11) } else { (14, 21) };
    let tiny = cropped.scale_simple(blur_w, blur_h, InterpType::Tiles)?;
    darken_pixbuf_in_place(&tiny, 98); // ~38 % de luminosité (98 / 256)
    let bg = tiny.scale_simple(w, h, InterpType::Bilinear)?;

    let canvas = Pixbuf::new(Colorspace::Rgb, true, 8, w, h)?;
    bg.copy_area(0, 0, w, h, &canvas, 0, 0);

    // 2. Redimensionnement proportionnel de la bannière nette au premier plan
    let scale = (w as f64 / sw as f64).min(h as f64 / sh as f64);
    let fg_w = ((sw as f64 * scale).round() as i32).clamp(1, w);
    let fg_h = ((sh as f64 * scale).round() as i32).clamp(1, h);
    let fg_x = (w - fg_w) / 2;
    let fg_y = (h - fg_h) / 2;

    src.composite(
        &canvas,
        fg_x,
        fg_y,
        fg_w,
        fg_h,
        fg_x as f64,
        fg_y as f64,
        scale,
        scale,
        InterpType::Bilinear,
        255,
    );
    Some(canvas)
}

fn darken_pixbuf_in_place(pb: &Pixbuf, factor_256: u16) {
    let n_channels = pb.n_channels() as usize;
    if pb.bits_per_sample() != 8 || (n_channels != 3 && n_channels != 4) {
        return;
    }
    let width = pb.width().max(0) as usize;
    let height = pb.height().max(0) as usize;
    let stride = pb.rowstride().max(0) as usize;
    // SAFETY: `pixels()` fournit le tampon mutable interne de `tiny` que nous venons d'allouer.
    let bytes = unsafe { pb.pixels() };
    for y in 0..height {
        let row_start = y * stride;
        for x in 0..width {
            let idx = row_start + x * n_channels;
            if idx + 2 < bytes.len() {
                bytes[idx] = ((u16::from(bytes[idx]) * factor_256) >> 8) as u8;
                bytes[idx + 1] = ((u16::from(bytes[idx + 1]) * factor_256) >> 8) as u8;
                bytes[idx + 2] = ((u16::from(bytes[idx + 2]) * factor_256) >> 8) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ambient_poster_compositor_eliminates_black_bars_on_horizontal_covers() {
        // Crée une bannière horizontale unie lumineuse (460×215, bleu clair RGB 100, 160, 240)
        let src = Pixbuf::new(Colorspace::Rgb, true, 8, 460, 215).unwrap();
        src.fill(0x64A0_F0FF);

        let poster = compose_ambient_poster(&src, 168, 252).expect("ambient 2:3 poster");
        assert_eq!((poster.width(), poster.height()), (168, 252));

        let n_ch = poster.n_channels() as usize;
        let stride = poster.rowstride() as usize;
        let px = unsafe { poster.pixels() };

        // Bande supérieure (y = 10, x = 84) : fond ambiant assombri (non noir #000000, < premier plan)
        let top_off = 10 * stride + 84 * n_ch;
        let top_b = px[top_off + 2];
        assert!(
            top_b > 40 && top_b < 150,
            "attendu fond ambiant assombri non noir, obtenu B={top_b}"
        );

        // Centre exact (y = 126, x = 84) : bannière nette originale intacte (B ~= 240)
        let mid_off = 126 * stride + 84 * n_ch;
        let mid_b = px[mid_off + 2];
        assert!(mid_b >= 235, "attendu centre net intact, obtenu B={mid_b}");
    }

    #[test]
    fn ambient_compositor_eliminates_black_bars_on_vertical_posters_in_list_banner() {
        // Crée une affiche 2:3 verticale (600×900) rendue dans une vignette liste (124×58)
        let src = Pixbuf::new(Colorspace::Rgb, true, 8, 600, 900).unwrap();
        src.fill(0x50B4_DCFF);

        let banner = compose_ambient_poster(&src, 124, 58).expect("ambient 124x58 banner");
        assert_eq!((banner.width(), banner.height()), (124, 58));

        let n_ch = banner.n_channels() as usize;
        let stride = banner.rowstride() as usize;
        let px = unsafe { banner.pixels() };

        // Bord gauche (y = 29, x = 6) : fond ambiant assombri non noir
        let left_off = 29 * stride + 6 * n_ch;
        let left_b = px[left_off + 2];
        assert!(
            left_b > 35 && left_b < 140,
            "attendu bord ambiant non noir, obtenu B={left_b}"
        );

        // Centre exact (y = 29, x = 62) : affiche nette originale intacte (B ~= 220)
        let mid_off = 29 * stride + 62 * n_ch;
        let mid_b = px[mid_off + 2];
        assert!(mid_b >= 215, "attendu centre net intact, obtenu B={mid_b}");
    }
}
