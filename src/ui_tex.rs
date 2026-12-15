//! Pictures of road textures for the editors' previews: read from their files once and kept
//! as egui textures that repeat.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The textures the previews have read (None: could not be read).
#[derive(Default)]
pub struct TexCache {
    map: HashMap<PathBuf, Option<egui::TextureHandle>>,
}

impl TexCache {
    pub fn get(&mut self, ctx: &egui::Context, path: &Path) -> Option<egui::TextureId> {
        if path.as_os_str().is_empty() {
            return None;
        }
        let entry = self.map.entry(path.to_path_buf()).or_insert_with(|| {
            let mut img = omsi_texture::decode_file(path).ok()?;
            while img.width > 256 || img.height > 256 {
                img = crate::assets::half(&img);
            }
            let ci = egui::ColorImage::from_rgba_unmultiplied([img.width as usize, img.height as usize], &img.rgba);
            Some(ctx.load_texture(format!("preview {}", path.display()), ci, egui::TextureOptions::LINEAR_REPEAT))
        });
        entry.as_ref().map(|t| t.id())
    }
}
