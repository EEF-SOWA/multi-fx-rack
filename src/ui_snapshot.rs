//! Runs the real editor code without a window or a GPU: checks the layout from egui's shape list,
//! and draws it to a PNG with a small software rasterizer.
//!
//! `UPDATE_SCREENSHOT=1 cargo test --lib ui_snapshot` rewrites `docs/multi-fx-rack-ui.png`.

use super::*;
use egui::epaint::{ClippedShape, Primitive, Vertex};

const SIZE: egui::Vec2 = egui::vec2(1436.0, 700.0);

/// Drops every edit: a frame only reads the parameters it was given.
struct NoHost;

impl GuiContext for NoHost {
    fn plugin_api(&self) -> PluginApi {
        PluginApi::Standalone
    }
    fn request_resize(&self) -> bool {
        false
    }
    unsafe fn raw_begin_set_parameter(&self, _: ParamPtr) {}
    unsafe fn raw_set_parameter_normalized(&self, _: ParamPtr, _: f32) {}
    unsafe fn raw_end_set_parameter(&self, _: ParamPtr) {}
    fn get_state(&self) -> PluginState {
        unimplemented!()
    }
    fn set_state(&self, _: PluginState) {}
}

/// Rack with the given chain slots switched on.
fn rack(on: impl Fn(usize) -> bool) -> RackParams {
    let mut p = RackParams::default();
    let switches: [&mut BoolParam; OUTPUT_INDEX] = [
        &mut p.amp.on,
        &mut p.tube.on,
        &mut p.triode.on,
        &mut p.drive.on,
        &mut p.comp.on,
        &mut p.tape.on,
        &mut p.clipper.on,
        &mut p.filter.on,
        &mut p.grain.on,
        &mut p.repeat.on,
        &mut p.reverse.on,
        &mut p.doubler.on,
        &mut p.slap.on,
        &mut p.delay.on,
        &mut p.gated.on,
        &mut p.shimmer.on,
        &mut p.chorus.on,
        &mut p.flanger.on,
        &mut p.phaser.on,
        &mut p.crush.on,
        &mut p.widener.on,
        &mut p.tapestop.on,
    ];
    for (i, switch) in switches.into_iter().enumerate() {
        *switch = BoolParam::new("On", on(i));
    }
    p
}

struct Frame {
    scale: f32,
    ctx: egui::Context,
    shapes: Vec<ClippedShape>,
    font: egui::ColorImage,
}

fn run(p: &RackParams, pointer: Option<egui::Pos2>, scale: f32) -> Frame {
    let ctx = egui::Context::default();
    setup_style(&ctx);
    let mut font = egui::ColorImage::default();
    let mut shapes = vec![];
    // Hover state needs a second frame, once the widgets under the pointer are known
    for _ in 0..2 {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SIZE)),
            events: pointer.map(egui::Event::PointerMoved).into_iter().collect(),
            ..Default::default()
        };
        input
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .native_pixels_per_point = Some(scale);
        let out = ctx.run(input, |ctx| {
            draw_editor(ctx, &ParamSetter::new(&NoHost), p)
        });
        assert_eq!(out.pixels_per_point, scale);
        shapes = out.shapes;
        for (_, delta) in out.textures_delta.set {
            let egui::ImageData::Font(image) = delta.image else {
                panic!("the editor only uses the font texture");
            };
            let patch = egui::ColorImage {
                size: image.size,
                pixels: image.srgba_pixels(None).collect(),
            };
            match delta.pos {
                None => font = patch,
                Some([x0, y0]) => {
                    for y in 0..patch.size[1] {
                        for x in 0..patch.size[0] {
                            font[(x0 + x, y0 + y)] = patch[(x, y)];
                        }
                    }
                }
            }
        }
    }
    Frame {
        scale,
        ctx,
        shapes,
        font,
    }
}

/// egui blends premultiplied colors in gamma space, so plain 0..1 channel math matches the GPU.
fn rasterize(frame: Frame) -> egui::ColorImage {
    let scale = frame.scale;
    let [w, h] = [(SIZE.x * scale) as usize, (SIZE.y * scale) as usize];
    let mut out = vec![[0.0_f32; 4]; w * h];
    let font = &frame.font;
    let texel = |x: f32, y: f32| {
        let x = (x.max(0.0) as usize).min(font.size[0] - 1);
        let y = (y.max(0.0) as usize).min(font.size[1] - 1);
        font[(x, y)].to_array().map(f32::from)
    };
    let sample = |u: f32, v: f32| {
        let (x, y) = (
            u * font.size[0] as f32 - 0.5,
            v * font.size[1] as f32 - 0.5,
        );
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let (a, b) = (texel(x0, y0), texel(x0 + 1.0, y0));
        let (c, d) = (texel(x0, y0 + 1.0), texel(x0 + 1.0, y0 + 1.0));
        std::array::from_fn::<f32, 4, _>(|i| {
            (a[i] * (1.0 - fx) + b[i] * fx) * (1.0 - fy) + (c[i] * (1.0 - fx) + d[i] * fx) * fy
        })
    };

    for primitive in frame.ctx.tessellate(frame.shapes, scale) {
        let Primitive::Mesh(mesh) = primitive.primitive else {
            panic!("the editor uses no paint callbacks");
        };
        let clip = primitive.clip_rect;
        let bound = |v: f32, max: usize| (v * scale).round().clamp(0.0, max as f32) as usize;
        let (cx0, cx1) = (bound(clip.left(), w), bound(clip.right(), w));
        let (cy0, cy1) = (bound(clip.top(), h), bound(clip.bottom(), h));
        for t in mesh.indices.chunks(3) {
            let mut v: [Vertex; 3] = std::array::from_fn(|k| mesh.vertices[t[k] as usize]);
            let edge = |a: egui::Pos2, b: egui::Pos2, x: f32, y: f32| {
                (b.x - a.x) * (y - a.y) - (b.y - a.y) * (x - a.x)
            };
            if edge(v[0].pos, v[1].pos, v[2].pos.x, v[2].pos.y) < 0.0 {
                v.swap(1, 2);
            }
            let [a, b, c] = v.map(|v| v.pos * scale);
            let area = edge(a, b, c.x, c.y);
            if area <= 0.0 {
                continue;
            }
            // Pixels exactly on an edge two triangles share belong to one of them
            let owns = |a: egui::Pos2, b: egui::Pos2| b.y < a.y || (b.y == a.y && b.x > a.x);
            let (own_a, own_b, own_c) = (owns(b, c), owns(c, a), owns(a, b));
            let lo = |p: f32, q: f32, r: f32| p.min(q).min(r).floor().max(0.0) as usize;
            let hi = |p: f32, q: f32, r: f32| p.max(q).max(r).ceil().max(0.0) as usize;
            // Solid shapes all point at the font texture's one white texel
            let solid = v[0].uv == v[1].uv && v[1].uv == v[2].uv;
            for y in lo(a.y, b.y, c.y).max(cy0)..hi(a.y, b.y, c.y).min(cy1) {
                for x in lo(a.x, b.x, c.x).max(cx0)..hi(a.x, b.x, c.x).min(cx1) {
                    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                    let e = [edge(b, c, px, py), edge(c, a, px, py), edge(a, b, px, py)];
                    let inside = |e: f32, own: bool| e > 0.0 || (e == 0.0 && own);
                    if !(inside(e[0], own_a) && inside(e[1], own_b) && inside(e[2], own_c)) {
                        continue;
                    }
                    let k = e.map(|e| e / area);
                    let mix = |f: &dyn Fn(&Vertex) -> f32| {
                        k[0] * f(&v[0]) + k[1] * f(&v[1]) + k[2] * f(&v[2])
                    };
                    let tex = if solid {
                        [255.0; 4]
                    } else {
                        sample(mix(&|v| v.uv.x), mix(&|v| v.uv.y))
                    };
                    let src: [f32; 4] = std::array::from_fn(|i| {
                        mix(&|v| f32::from(v.color.to_array()[i])) * tex[i] / (255.0 * 255.0)
                    });
                    let dst = &mut out[y * w + x];
                    for (d, s) in dst.iter_mut().zip(src) {
                        *d = s + *d * (1.0 - src[3]);
                    }
                }
            }
        }
    }
    egui::ColorImage {
        size: [w, h],
        pixels: out
            .into_iter()
            .map(|c| {
                let [r, g, b, _] = c.map(|v| (v * 255.0).round() as u8);
                Color32::from_rgb(r, g, b)
            })
            .collect(),
    }
}

/// Every string on screen with the box its glyphs fill.
fn texts(shapes: &[ClippedShape]) -> Vec<(usize, String, egui::Rect)> {
    shapes
        .iter()
        .enumerate()
        .filter_map(|(i, s)| match &s.shape {
            egui::Shape::Text(t) => Some((
                i,
                t.galley.text().to_owned(),
                t.galley.mesh_bounds.translate(t.pos.to_vec2()),
            )),
            _ => None,
        })
        .collect()
}

fn check_layout(state: &str, frame: &Frame) {
    let texts = texts(&frame.shapes);
    assert!(texts.len() > 100, "{state}: only {} strings", texts.len());
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, SIZE);
    for (n, (i, text, rect)) in texts.iter().enumerate() {
        // Glyph boxes carry up to a pixel of antialiasing padding
        let ink = rect.shrink(1.0);
        let clip = frame.shapes[*i].clip_rect.intersect(screen);
        assert!(
            clip.contains_rect(ink),
            "{state}: {text:?} is cut off, {ink:?} in {clip:?}"
        );
        for (_, other, other_rect) in &texts[n + 1..] {
            assert!(
                !ink.intersects(other_rect.shrink(1.0)),
                "{state}: {text:?} overlaps {other:?} at {ink:?}"
            );
        }
        for later in &frame.shapes[i + 1..] {
            let cover = match &later.shape {
                egui::Shape::Rect(r) if r.fill.a() == 255 => r.rect,
                egui::Shape::Circle(c) if c.fill.a() == 255 => {
                    egui::Rect::from_center_size(c.center, egui::Vec2::splat(c.radius * 2.0))
                }
                _ => continue,
            };
            assert!(
                !cover.intersect(later.clip_rect).intersects(ink),
                "{state}: {text:?} is painted over at {ink:?}"
            );
        }
    }

    let (b, a) = shell_buttons(screen);
    let bezel = screen.shrink2(egui::vec2(BEZEL_X, BEZEL_Y));
    for button in [a, b] {
        assert!(!bezel.intersects(egui::Rect::from_center_size(
            button,
            egui::Vec2::splat(38.0)
        )));
    }
}

fn accent_share(image: &egui::ColorImage) -> f32 {
    let accents = [GRP_TONE, GRP_SAT, GRP_DYN, GRP_TIME, GRP_OUT, GRP_UTIL];
    let lit = image.pixels.iter().filter(|p| accents.contains(p)).count();
    lit as f32 / image.pixels.len() as f32
}

const SHOWCASE: [usize; 7] = [1, 4, 7, 9, 13, 15, 20];

#[test]
fn nothing_is_clipped_overlapping_or_covered() {
    let tube_card = egui::pos2(LCD_X + 8.0 + CARD_W + CARD_GAP + 200.0, 130.0);
    for (state, frame) in [
        ("all bypassed", run(&rack(|_| false), None, 2.0)),
        ("all on", run(&rack(|_| true), None, 2.0)),
        ("hovering a bypassed card", run(&rack(|_| false), Some(tube_card), 2.0)),
        ("showcase", run(&rack(|i| SHOWCASE.contains(&i)), None, 2.0)),
    ] {
        check_layout(state, &frame);
    }
}

#[test]
fn hovering_a_bypassed_card_shows_its_values() {
    let pointer = egui::pos2(LCD_X + 8.0 + CARD_W + CARD_GAP + 200.0, 130.0);
    let count = |pointer| texts(&run(&rack(|_| false), pointer, 2.0).shapes).len();
    // TUBE has three knobs
    assert_eq!(count(Some(pointer)), count(None) + 3);
}

#[test]
fn screenshot_keeps_accents_under_a_tenth_of_the_screen() {
    let update = std::env::var_os("UPDATE_SCREENSHOT").is_some();
    // 1x is enough to measure colors and four times quicker to draw
    let scale = if update { 2.0 } else { 1.0 };
    let image = rasterize(run(&rack(|i| SHOWCASE.contains(&i)), None, scale));
    for (state, share) in [
        ("showcase", accent_share(&image)),
        ("all on", accent_share(&rasterize(run(&rack(|_| true), None, 1.0)))),
    ] {
        println!("accent share, {state}: {:.1}%", share * 100.0);
        assert!((0.005..0.10).contains(&share), "{state}: {share}");
    }

    if update {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/docs/multi-fx-rack-ui.png");
        let file = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
        let mut encoder = png::Encoder::new(file, image.size[0] as u32, image.size[1] as u32);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_compression(png::Compression::High);
        let bytes: Vec<u8> = image
            .pixels
            .iter()
            .flat_map(|p| [p.r(), p.g(), p.b()])
            .collect();
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&bytes).unwrap();
        writer.finish().unwrap();
    }
}
