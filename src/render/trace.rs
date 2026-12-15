//! `OPENMAPPER_FLICKER=1`: what of the scene the view can draw in a frame, logged each frame.
//! A reload, or a custom shape being moved, is seen to keep everything drawn (or not) frame
//! by frame, with no one at the screen.

use super::*;

/// How much of the scene a frame can draw: the map's object instances whose model and every
/// material are ready, those that are not, the splines drawn and not, and the instances of
/// what is drawn besides the map (ghosts, a shape being moved).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Drawable {
    pub objects: u32,
    pub objects_missing: u32,
    pub splines: u32,
    pub splines_missing: u32,
    pub extra: u32,
    pub extra_missing: u32,
    /// The first material not put up of what cannot be drawn.
    pub first_missing: Option<String>,
}

pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("OPENMAPPER_FLICKER").is_some())
}

impl Renderer {
    fn ready(&self, mesh: &GpuMesh, mats: &[Material]) -> bool {
        mesh.ranges.iter().all(|&(_, _, slot)| mats.get(slot as usize).is_none_or(|m| self.materials.contains_key(&mat_key_with(m, effective_alpha(m, &self.picture_alpha)))))
    }

    fn batch_ready(&self, b: &Batch) -> bool {
        if b.model == "\u{0}marker" {
            return true;
        }
        if let Some(p) = b.model.strip_prefix("tree:") {
            let m = Material { texture: Some(PathBuf::from(p)), color: [1.0; 4], alpha: Alpha::Test, glow: None };
            return self.materials.contains_key(&mat_key_with(&m, effective_alpha(&m, &self.picture_alpha)));
        }
        match self.models.get(&b.model) {
            Some(Some(m)) => m.parts.iter().all(|(mesh, mats)| self.ready(mesh, mats)),
            _ => false,
        }
    }

    /// What the last synced scene can draw (the whole scene, not only what is in view).
    pub fn drawable(&self) -> Drawable {
        let mut d = Drawable::default();
        for b in &self.batches {
            if self.batch_ready(b) {
                d.objects += b.count;
            } else {
                d.objects_missing += b.count;
            }
        }
        for b in self.ghost_batches.iter() {
            if self.batch_ready(b) {
                d.extra += b.count;
            } else {
                d.extra_missing += b.count;
            }
        }
        for c in self.chunks.values().filter(|c| c.mesh.is_some()) {
            if c.mesh.as_ref().is_some_and(|m| self.ready(m, &c.materials)) {
                d.splines += c.members.len() as u32;
            } else {
                d.splines_missing += c.members.len() as u32;
            }
        }
        for e in self.splines.values().filter(|e| !e.in_chunk && !e.hidden) {
            match &e.mesh {
                Some(m) if self.ready(m, &e.materials) => d.splines += 1,
                Some(_) => d.splines_missing += 1,
                None => {}
            }
        }
        if d.objects_missing + d.splines_missing + d.extra_missing > 0 {
            let mats = self.batches.iter().filter_map(|b| self.models.get(&b.model)).flatten().flat_map(|m| m.parts.iter().flat_map(|(_, ms)| ms.iter()));
            let mats = mats.chain(self.chunks.values().flat_map(|c| c.materials.iter()));
            d.first_missing = mats.into_iter().find(|m| !self.materials.contains_key(&mat_key_with(m, effective_alpha(m, &self.picture_alpha)))).map(|m| {
                let want = mat_key_with(m, effective_alpha(m, &self.picture_alpha));
                let near: Vec<String> = self.materials.keys().filter(|k| k.texture == want.texture).map(|k| format!("alpha {} color {:?}", k.alpha, k.color)).collect();
                format!("{:?} alpha {} color {:?}; {} materials, same picture: {near:?}, picture up {}", want.texture, want.alpha, want.color, self.materials.len(), m.texture.as_ref().is_some_and(|t| self.textures.contains_key(t)))
            });
        }
        d
    }
}
