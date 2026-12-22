//! Headless screenshots of the settings page, for layout review without a
//! display:
//!
//! ```text
//! DIRIGENT_SCREENSHOT_DIR=/some/dir cargo test --bin dirigent settings_screenshots -- --ignored
//! ```
//!
//! writes one PNG per category plus the narrow layout, the trusted state,
//! a dirty page with the "changed on disk" bar and the unsaved-changes
//! prompt. A tiny software rasterizer draws epaint's meshes (blending in
//! sRGB, no gamma correction), which is good enough to check layout and
//! text, not pixel-exact against the real renderer.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use eframe::egui;
use egui::epaint::{ClippedPrimitive, Primitive, Vertex};

use super::{SettingsCategory, SettingsPrompt};
use crate::app::DirigentApp;
use crate::settings::{SourceConfig, SourceKind, SshServer};

const PIXELS_PER_POINT: f32 = 2.0;

/// A texture as premultiplied RGBA floats in `0..=1`.
struct Texture {
    size: [usize; 2],
    pixels: Vec<[f32; 4]>,
}

impl Texture {
    fn from_image(image: &egui::ColorImage) -> Self {
        Self {
            size: image.size,
            pixels: image.pixels.iter().map(|c| rgba(*c)).collect(),
        }
    }

    /// Bilinear sample at normalized `uv`, clamped to the edge.
    fn sample(&self, uv: egui::Pos2) -> [f32; 4] {
        let [w, h] = self.size;
        if w == 0 || h == 0 {
            return [1.0; 4];
        }
        let x = (uv.x * w as f32 - 0.5).clamp(0.0, (w - 1) as f32);
        let y = (uv.y * h as f32 - 0.5).clamp(0.0, (h - 1) as f32);
        let (x0, y0) = (x.floor() as usize, y.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let p = |x: usize, y: usize| self.pixels[y * w + x];
        let mut out = [0.0; 4];
        for (i, o) in out.iter_mut().enumerate() {
            let top = p(x0, y0)[i] * (1.0 - fx) + p(x1, y0)[i] * fx;
            let bottom = p(x0, y1)[i] * (1.0 - fx) + p(x1, y1)[i] * fx;
            *o = top * (1.0 - fy) + bottom * fy;
        }
        out
    }
}

fn rgba(c: egui::Color32) -> [f32; 4] {
    let [r, g, b, a] = c.to_array();
    [
        r as f32 / 255.0,
        g as f32 / 255.0,
        b as f32 / 255.0,
        a as f32 / 255.0,
    ]
}

struct Raster {
    width: usize,
    height: usize,
    pixels: Vec<[f32; 4]>,
    textures: HashMap<egui::TextureId, Texture>,
}

impl Raster {
    fn new() -> Self {
        Self {
            width: 0,
            height: 0,
            pixels: Vec::new(),
            textures: HashMap::new(),
        }
    }

    /// Start a new frame of `width` × `height` pixels. Textures persist: the
    /// font atlas is uploaded once and patched afterwards.
    fn begin(&mut self, width: usize, height: usize) {
        self.width = width;
        self.height = height;
        self.pixels.clear();
        self.pixels.resize(width * height, [0.0, 0.0, 0.0, 1.0]);
    }

    fn apply_textures(&mut self, delta: &egui::TexturesDelta) {
        for (id, delta) in &delta.set {
            let egui::ImageData::Color(image) = &delta.image;
            let patch = Texture::from_image(image);
            match delta.pos {
                None => {
                    self.textures.insert(*id, patch);
                }
                Some([x0, y0]) => {
                    let Some(tex) = self.textures.get_mut(id) else {
                        continue;
                    };
                    let [pw, ph] = patch.size;
                    let [tw, th] = tex.size;
                    for y in 0..ph.min(th.saturating_sub(y0)) {
                        for x in 0..pw.min(tw.saturating_sub(x0)) {
                            tex.pixels[(y0 + y) * tw + x0 + x] = patch.pixels[y * pw + x];
                        }
                    }
                }
            }
        }
        for id in &delta.free {
            self.textures.remove(id);
        }
    }

    fn draw(&mut self, primitives: &[ClippedPrimitive]) {
        for prim in primitives {
            let Primitive::Mesh(mesh) = &prim.primitive else {
                continue;
            };
            let clip = egui::Rect::from_min_max(
                prim.clip_rect.min * PIXELS_PER_POINT,
                prim.clip_rect.max * PIXELS_PER_POINT,
            );
            let texture = self.textures.remove(&mesh.texture_id);
            for tri in mesh.indices.as_chunks::<3>().0 {
                self.triangle(
                    clip,
                    &mesh.vertices[tri[0] as usize],
                    &mesh.vertices[tri[1] as usize],
                    &mesh.vertices[tri[2] as usize],
                    texture.as_ref(),
                );
            }
            if let Some(texture) = texture {
                self.textures.insert(mesh.texture_id, texture);
            }
        }
    }

    fn triangle(
        &mut self,
        clip: egui::Rect,
        a: &Vertex,
        b: &Vertex,
        c: &Vertex,
        texture: Option<&Texture>,
    ) {
        let pa = a.pos * PIXELS_PER_POINT;
        let pb = b.pos * PIXELS_PER_POINT;
        let pc = c.pos * PIXELS_PER_POINT;
        let edge = |p: egui::Pos2, q: egui::Pos2, r: egui::Pos2| {
            (q.x - p.x) * (r.y - p.y) - (q.y - p.y) * (r.x - p.x)
        };
        let area = edge(pa, pb, pc);
        if area.abs() < 1e-6 {
            return;
        }
        let x0 = pa.x.min(pb.x).min(pc.x).max(clip.min.x).max(0.0).floor() as usize;
        let y0 = pa.y.min(pb.y).min(pc.y).max(clip.min.y).max(0.0).floor() as usize;
        let x1 = (pa.x.max(pb.x).max(pc.x).min(clip.max.x).ceil() as usize).min(self.width);
        let y1 = (pa.y.max(pb.y).max(pc.y).min(clip.max.y).ceil() as usize).min(self.height);
        let (ca, cb, cc) = (rgba(a.color), rgba(b.color), rgba(c.color));
        for y in y0..y1 {
            for x in x0..x1 {
                let p = egui::pos2(x as f32 + 0.5, y as f32 + 0.5);
                let w0 = edge(pb, pc, p) / area;
                let w1 = edge(pc, pa, p) / area;
                let w2 = edge(pa, pb, p) / area;
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                let mut src = [0.0; 4];
                for i in 0..4 {
                    src[i] = ca[i] * w0 + cb[i] * w1 + cc[i] * w2;
                }
                if let Some(tex) = texture {
                    let uv = egui::pos2(
                        a.uv.x * w0 + b.uv.x * w1 + c.uv.x * w2,
                        a.uv.y * w0 + b.uv.y * w1 + c.uv.y * w2,
                    );
                    let t = tex.sample(uv);
                    for i in 0..4 {
                        src[i] *= t[i];
                    }
                }
                let dst = &mut self.pixels[y * self.width + x];
                for i in 0..4 {
                    dst[i] = src[i] + dst[i] * (1.0 - src[3]);
                }
            }
        }
    }

    fn save_png(&self, path: &Path) {
        let bytes: Vec<u8> = self
            .pixels
            .iter()
            .flat_map(|p| p.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8))
            .collect();
        let image = image::RgbaImage::from_raw(self.width as u32, self.height as u32, bytes)
            .expect("pixel buffer size");
        image.save(path).expect("write png");
    }
}

/// Render one frame of the settings page at `size` points and return the
/// tessellated primitives; `extra` may paint on top (the prompt dialog).
fn frame(
    ctx: &egui::Context,
    app: &mut DirigentApp,
    raster: &mut Raster,
    size: egui::Vec2,
    extra: &dyn Fn(&mut DirigentApp, &egui::Context),
) -> Vec<ClippedPrimitive> {
    let mut raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
        ..Default::default()
    };
    raw.viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .native_pixels_per_point = Some(PIXELS_PER_POINT);
    let out = ctx.run_ui(raw, |ui| {
        app.render_settings_panel(ui);
        extra(app, &ui.ctx().clone());
    });
    raster.apply_textures(&out.textures_delta);
    ctx.tessellate(out.shapes, out.pixels_per_point)
}

/// Two frames (egui settles panel sizes on the second), screenshot the last.
fn shoot(
    ctx: &egui::Context,
    app: &mut DirigentApp,
    raster: &mut Raster,
    size: egui::Vec2,
    extra: &dyn Fn(&mut DirigentApp, &egui::Context),
    path: &Path,
) {
    let mut primitives = Vec::new();
    for _ in 0..2 {
        primitives = frame(ctx, app, raster, size, extra);
    }
    raster.begin(
        (size.x * PIXELS_PER_POINT) as usize,
        (size.y * PIXELS_PER_POINT) as usize,
    );
    raster.draw(&primitives);
    raster.save_png(path);
    println!("wrote {}", path.display());
}

fn no_extra(_: &mut DirigentApp, _: &egui::Context) {}

#[test]
#[ignore = "writes PNGs; run explicitly with --ignored"]
fn settings_screenshots() {
    let out_dir = std::env::var_os("DIRIGENT_SCREENSHOT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("dirigent-settings");
    std::fs::create_dir_all(&out_dir).unwrap();

    // A fresh repository whose settings file sets execution-capable fields,
    // so the trust banner and the Security page have something to show.
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    std::fs::create_dir_all(root.join(".Dirigent")).unwrap();
    std::fs::write(
        root.join(".Dirigent/settings.json"),
        r#"{"theme":"Dark","claude_extra_args":"--max-turns 10","agent_shell_init":"source $HOME/.zprofile","lsp_enabled":true}"#,
    )
    .unwrap();

    let mut app = DirigentApp::new(root, true);
    let ctx = egui::Context::default();
    let mut raster = Raster::new();
    app.apply_theme(&ctx);
    app.open_settings(SettingsCategory::Provider);
    app.settings.ssh_servers.push(SshServer {
        name: "build box".into(),
        host: "10.0.0.5".into(),
        username: "deploy".into(),
        ..SshServer::default()
    });
    app.settings.sources.push(SourceConfig {
        name: "Bugs".into(),
        kind: SourceKind::GitHubIssues,
        enabled: true,
        ..SourceConfig::default()
    });
    // The fixture data above is part of the baseline, not an edit.
    app.note_settings_persisted();

    let wide = egui::vec2(1200.0, 800.0);
    for (i, cat) in SettingsCategory::ALL.iter().enumerate() {
        app.settings_page.category = *cat;
        let name = cat.label().to_lowercase().replace([' ', '&'], "_");
        shoot(
            &ctx,
            &mut app,
            &mut raster,
            wide,
            &no_extra,
            &out_dir.join(format!("{i:02}_{name}.png")),
        );
    }

    app.settings_page.category = SettingsCategory::Provider;
    shoot(
        &ctx,
        &mut app,
        &mut raster,
        egui::vec2(480.0, 800.0),
        &no_extra,
        &out_dir.join("narrow_provider.png"),
    );

    app.settings.hooks_trusted = true;
    app.pending_trust = None;
    app.settings_page.category = SettingsCategory::Security;
    shoot(
        &ctx,
        &mut app,
        &mut raster,
        wide,
        &no_extra,
        &out_dir.join("trusted_security.png"),
    );

    app.settings.font_size += 1.0;
    app.settings_page.disk_changed = true;
    app.settings_page.category = SettingsCategory::Appearance;
    shoot(
        &ctx,
        &mut app,
        &mut raster,
        wide,
        &no_extra,
        &out_dir.join("dirty_appearance.png"),
    );

    app.settings_page.prompt = Some(SettingsPrompt::UnsavedChanges);
    shoot(
        &ctx,
        &mut app,
        &mut raster,
        wide,
        &|app, ctx| app.render_settings_prompt_dialog(ctx),
        &out_dir.join("prompt_unsaved.png"),
    );
}
