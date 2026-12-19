//! Drawing without a GPU: egui's shapes are rasterised on the CPU into a plain pixel buffer, which then goes to
//! whatever shows it (the firmware framebuffer, a desktop window, a PNG file).

use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};

pub struct Canvas {
    pub width: usize,
    pub height: usize,
    /// one [b, g, r, a] per pixel: the order of XRGB8888 framebuffers in memory
    pub pixels: Vec<[u8; 4]>,
    sw: EguiSoftwareRender,
}

impl Canvas {
    pub fn new(width: usize, height: usize) -> Canvas {
        Canvas { width, height, pixels: vec![[0, 0, 0, 255]; width * height], sw: EguiSoftwareRender::new(ColorFieldOrder::Bgra) }
    }

    /// Runs one frame of `ui` and draws it. Returns egui's output (repaint time, cursor, copied text).
    #[allow(deprecated)] // egui's replacement hands out a Ui; the app lays out from the Context
    pub fn frame(&mut self, ctx: &egui::Context, input: egui::RawInput, mut ui: impl FnMut(&egui::Context)) -> egui::FullOutput {
        let out = ctx.run(input, |ctx| ui(ctx));
        let prims = ctx.tessellate(out.shapes.clone(), out.pixels_per_point);
        let mut buf = BufferMutRef::new(&mut self.pixels, self.width, self.height);
        self.sw.render(&mut buf, &prims, &out.textures_delta, out.pixels_per_point);
        out
    }

    pub fn png(&self) -> Vec<u8> {
        encode_png(self.width, self.height, &self.pixels, &[])
    }
}

/// PNG of BGRA pixels. `masked` rectangles (x, y, w, h in pixels) are painted over first: the debug port never
/// shows what is typed into a password field.
pub fn encode_png(width: usize, height: usize, pixels: &[[u8; 4]], masked: &[(usize, usize, usize, usize)]) -> Vec<u8> {
    let mut rgb = Vec::with_capacity(width * height * 3);
    for p in pixels {
        rgb.extend_from_slice(&[p[2], p[1], p[0]]);
    }
    for &(x, y, w, h) in masked {
        for yy in y.min(height)..(y + h).min(height) {
            for xx in x.min(width)..(x + w).min(width) {
                let i = (yy * width + xx) * 3;
                // a flat band with a hatch, so it reads as "hidden on purpose" and not as an empty field
                let v = if (xx + yy) % 8 < 4 { 0x30 } else { 0x24 };
                rgb[i..i + 3].copy_from_slice(&[v, v, v + 4]);
            }
        }
    }
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, width as u32, height as u32);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        let mut w = enc.write_header().expect("png header");
        w.write_image_data(&rgb).expect("png data");
    }
    out
}
