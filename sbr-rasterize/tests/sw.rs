use std::path::PathBuf;

use log::RootLogger;
use sbr_rasterize::{
    color::{to_straight_rgba, Premultiplied, BGRA8},
    scene::{FixedS, Rect2S, Scene, SceneBuilder, SceneColor, SceneFilter, SubsceneKind},
    sw::{self, InstancedOutputBuilder, OutputPiece},
};
use util::{
    make_static_outline,
    math::{I16Dot16, I26Dot6, Point2, Rect2, Vec2},
};

struct DrawChecker {
    rasterizer: sw::Rasterizer,
    base_path: PathBuf,
    display_base_path: String,
    secondary_draw_index: u32,
    size: Vec2<u32>,
    /// Reference image rasterized using a full immediate-mode draw.
    /// This is the one that is actually saved as a snapshot,
    /// other draws are just checked to match this one.
    reference: Vec<Premultiplied<BGRA8>>,
    scene: Scene,
    /// Saved unculled pieces used for running subsequent instanced draws.
    pieces: Vec<OutputPiece>,
    scratch: Vec<Premultiplied<BGRA8>>,
}

impl DrawChecker {
    fn check_immediate(name: &str, size: Vec2<u32>, scene: Scene) -> Self {
        let mut buffer = vec![Premultiplied(BGRA8::ZERO); (size.x * size.y) as usize];
        let mut target = sw::RenderTarget::new(&mut buffer, size.x, size.y, size.x);

        let logger = RootLogger::new();
        let mut rasterizer = sw::Rasterizer::new();
        rasterizer
            .render_scene(&logger.new_ctx(), &mut target.reborrow(), &scene)
            .expect("failed to rasterize scene to framebuffer");

        let mut scratch = buffer.clone();
        let rgba = to_straight_rgba(&mut scratch);
        let snapshot_dir = test_util::project_dir().join("snapshots/sw");
        let base_path = snapshot_dir.join(name);
        let display_base_path = format!("snapshots/sw/{name}");
        test_util::check_png_snapshot(&base_path, &display_base_path, rgba, size.x, size.y);

        Self {
            base_path,
            display_base_path,
            secondary_draw_index: 0,
            size,
            scratch,
            reference: buffer,
            pieces: {
                let mut result = Vec::new();
                rasterizer
                    .render_scene_pieces(&logger.new_ctx(), &scene, Rect2S::MAX, &mut |piece| {
                        result.push(piece)
                    })
                    .unwrap();
                result
            },
            scene,
            rasterizer,
        }
    }

    fn check_defaults(name: &str, size: Vec2<u32>, scene: Scene) -> Self {
        let mut checker = Self::check_immediate(name, size, scene);
        checker.check_instanced(
            Rect2::from_min_size(Point2::ZERO, Vec2::new(size.x as i32, size.y as i32)),
            false,
        );
        checker
    }
}

struct InstanceCompositor<'t> {
    rasterizer: sw::Rasterizer,
    target: sw::RenderTarget<'t>,
    images: Vec<sw::Texture<'static>>,
}

impl<'i, 't> InstancedOutputBuilder<'i> for InstanceCompositor<'t> {
    type ImageHandle = usize;

    fn on_image(&mut self, size: Vec2<u32>, image: sw::OutputImage<'i>) -> Self::ImageHandle {
        let id = self.images.len();
        self.images
            .push(image.rasterize_to_texture(&mut self.rasterizer, size));
        id
    }

    fn on_instance(&mut self, handle: Self::ImageHandle, params: sw::OutputInstanceParameters) {
        let texture = &self.images[handle];
        let needs_scaling = params.src_size != params.dst_size || params.src_size != texture.size();
        let src_texture = if needs_scaling {
            &self.rasterizer.scale_texture(
                texture,
                params.dst_size,
                params.src_off,
                params.src_size,
            )
        } else {
            texture
        };

        self.rasterizer.blit(
            &mut self.target.reborrow(),
            params.dst_pos,
            src_texture,
            BGRA8::WHITE,
        );
    }
}

impl DrawChecker {
    fn check_instanced_culled(
        &mut self,
        clip_rect: Rect2<i32>,
        cull_rect: Rect2S,
        force_snapshot: bool,
    ) {
        assert!(!clip_rect.is_empty());

        self.secondary_draw_index += 1;
        self.scratch.clear();
        self.scratch.resize(
            (self.size.x * self.size.y) as usize,
            Premultiplied(BGRA8::ZERO),
        );
        let mut target =
            sw::RenderTarget::new(&mut self.scratch, self.size.x, self.size.y, self.size.x);

        let mut culled_pieces = Vec::new();
        let pieces = if cull_rect == Rect2S::MAX {
            &self.pieces
        } else {
            self.rasterizer
                .render_scene_pieces(
                    &RootLogger::new().new_ctx(),
                    &self.scene,
                    cull_rect,
                    &mut |piece| culled_pieces.push(piece),
                )
                .unwrap();
            &culled_pieces
        };

        sw::pieces_to_instanced_images(
            &mut InstanceCompositor {
                rasterizer: sw::Rasterizer::new(),
                target: target.reborrow(),
                images: Vec::new(),
            },
            pieces.iter(),
            clip_rect,
            &mut self.rasterizer,
        );

        let min_x = u32::try_from(clip_rect.min.x).unwrap_or(0).min(self.size.x);
        let min_y = u32::try_from(clip_rect.min.y).unwrap_or(0).min(self.size.y);
        let max_x = u32::try_from(clip_rect.max.x).unwrap_or(0).min(self.size.x);
        let max_y = u32::try_from(clip_rect.max.y).unwrap_or(0).min(self.size.y);
        let mismatch_position = 'cmp: {
            for y in min_y..max_y {
                for x in min_x..max_x {
                    let idx = y as usize * self.size.x as usize + x as usize;
                    if self.reference[idx].0 != self.scratch[idx].0 {
                        break 'cmp Some(Point2::new(x, y));
                    }
                }
            }

            None
        };

        let mut write_snapshot = || {
            let rgba_pixel_bytes = to_straight_rgba(&mut self.scratch);
            let display_path = format!(
                "{}.{}.png",
                self.display_base_path, self.secondary_draw_index
            );
            test_util::write_png(
                &self
                    .base_path
                    .with_extension(format!("{}.png", self.secondary_draw_index)),
                rgba_pixel_bytes,
                self.size.x,
                self.size.y,
            )
            .unwrap();
            eprintln!(
                "Draw {} snapshot written to {display_path}",
                self.secondary_draw_index
            );
            eprintln!("Clip rect: {clip_rect:?}");
            eprintln!("Cull rect: {cull_rect:?}");
        };

        if let Some(mismatch_position) = mismatch_position {
            eprintln!("Instanced draw output mismatch at {mismatch_position:?}!");

            write_snapshot();

            panic!()
        } else if force_snapshot {
            write_snapshot();
        }
    }

    fn check_instanced(&mut self, clip_rect: Rect2<i32>, force_snapshot: bool) {
        self.check_instanced_culled(clip_rect, Rect2S::MAX, force_snapshot);
        self.check_instanced_culled(
            clip_rect,
            Rect2::new(
                Point2::new(FixedS::new(clip_rect.min.x), FixedS::new(clip_rect.min.y)),
                Point2::new(FixedS::new(clip_rect.max.x), FixedS::new(clip_rect.max.y)),
            ),
            force_snapshot,
        );
    }
}

#[test]
fn simple_rectangles() {
    let mut builder = SceneBuilder::new();
    let scene = {
        let mut root = builder.root();
        root.filled_rect(
            Rect2 {
                min: Point2::new(FixedS::new(10), FixedS::new(10)),
                max: Point2::new(FixedS::new(90), FixedS::new(90)),
            },
            BGRA8::YELLOW,
        );
        root.filled_rect(
            Rect2 {
                min: Point2::new(FixedS::new(5), FixedS::new(5)),
                max: Point2::new(FixedS::new(50), FixedS::new(50)),
            },
            BGRA8::RED,
        );
        root.filled_rect(
            Rect2 {
                min: Point2::new(FixedS::new(50), FixedS::new(50)),
                max: Point2::new(FixedS::new(100), FixedS::new(100)),
            },
            BGRA8::BLUE,
        );
        root.filled_rect(
            Rect2 {
                min: Point2::new(FixedS::new(25), FixedS::new(25)),
                max: Point2::new(FixedS::new(75), FixedS::new(75)),
            },
            BGRA8::GREEN.mul_alpha(150),
        );
        builder.finish()
    };

    DrawChecker::check_defaults("simple_rectangles", Vec2::new(100, 100), scene);
}

#[test]
fn clipped_polyline() {
    let mut builder = SceneBuilder::new();
    builder.root().stroked_polyline(
        vec![
            Point2::new(I16Dot16::new(50), I16Dot16::new(120)),
            Point2::new(I16Dot16::new(120), I16Dot16::new(50)),
            Point2::new(I16Dot16::new(-20), I16Dot16::new(50)),
            Point2::new(I16Dot16::new(50), I16Dot16::new(-20)),
            Point2::new(I16Dot16::new(50), I16Dot16::new(120)),
        ],
        I16Dot16::new(8),
        BGRA8::RED,
    );
    let scene = builder.finish();

    let mut checker = DrawChecker::check_defaults("clipped_polyline", Vec2::new(100, 100), scene);
    checker.check_instanced(
        Rect2::new(Point2::new(20, -10), Point2::new(200, 80)),
        false,
    );
}

#[test]
fn translated_subscene_with_polyline() {
    let mut builder = SceneBuilder::new();
    let subscene = {
        let mut root = builder.root();
        root.stroked_polyline(
            vec![
                Point2::new(I16Dot16::new(4), I16Dot16::new(4)),
                Point2::new(I16Dot16::new(60), I16Dot16::new(4)),
                Point2::new(I16Dot16::new(60), I16Dot16::new(60)),
                Point2::new(I16Dot16::new(4), I16Dot16::new(60)),
                Point2::new(I16Dot16::new(4), I16Dot16::new(4)),
                // Needs an extra segment to properly close
                Point2::new(I16Dot16::new(60), I16Dot16::new(4)),
            ],
            I16Dot16::new(8),
            BGRA8::CYAN,
        );
        root.stroked_polyline(
            vec![
                Point2::new(I16Dot16::new(4), I16Dot16::new(4)),
                Point2::new(I16Dot16::new(60), I16Dot16::new(60)),
            ],
            I16Dot16::new(8),
            BGRA8::MAGENTA,
        );
        root.stroked_polyline(
            vec![
                Point2::new(I16Dot16::new(60), I16Dot16::new(4)),
                Point2::new(I16Dot16::new(4), I16Dot16::new(60)),
            ],
            I16Dot16::new(8),
            BGRA8::MAGENTA,
        );
        builder.finish()
    };
    let scene = {
        let mut root = builder.root();
        root.filled_rect(
            Rect2 {
                min: Point2::new(FixedS::new(10), FixedS::new(10)),
                max: Point2::new(FixedS::new(90), FixedS::new(90)),
            },
            BGRA8::YELLOW,
        );
        root.filled_rect(
            Rect2 {
                min: Point2::new(FixedS::new(25), FixedS::new(25)),
                max: Point2::new(FixedS::new(120), FixedS::new(120)),
            },
            BGRA8::BLUE,
        );
        root.with_translation(Vec2::new(FixedS::new(25), FixedS::new(25)))
            .subscene(None, BGRA8::MAGENTA, |_, _| SubsceneKind::Scene(subscene));
        builder.finish()
    };

    let mut checker = DrawChecker::check_immediate(
        "translated_subscene_with_polyline",
        Vec2::new(100, 100),
        scene,
    );
    checker.check_instanced(Rect2::new(Point2::new(20, 43), Point2::new(91, 76)), false);
    checker.check_instanced(Rect2::new(Point2::new(37, 37), Point2::new(75, 89)), false);
}

#[test]
fn antialiased_rectangle() {
    let mut builder = SceneBuilder::new();
    let scene = {
        builder.root().filled_rect(
            Rect2 {
                min: Point2::new(FixedS::from_f32(1.75), FixedS::from_f32(1.5)),
                max: Point2::new(FixedS::from_f32(7.5), FixedS::from_f32(7.3)),
            },
            BGRA8::YELLOW,
        );
        builder.finish()
    };

    let mut checker =
        DrawChecker::check_immediate("antialiased_rectangle", Vec2::new(10, 10), scene);
    checker.check_instanced(Rect2::new(Point2::new(2, 2), Point2::new(8, 8)), false);
    checker.check_instanced(Rect2::new(Point2::new(1, 3), Point2::new(5, 6)), false);
    checker.check_instanced(Rect2::new(Point2::new(0, 0), Point2::new(5, 10)), false);
}

#[test]
fn blurred_triangle() {
    let mut builder = SceneBuilder::new();
    let triangle = {
        let mut root = builder.root();
        root.stroked_polyline(
            vec![
                Point2::new(I16Dot16::new(9), I16Dot16::new(81)),
                Point2::new(I16Dot16::new(81), I16Dot16::new(81)),
                Point2::new(I16Dot16::new(45), I16Dot16::new(9)),
                Point2::new(I16Dot16::new(9), I16Dot16::new(81)),
                Point2::new(I16Dot16::new(81), I16Dot16::new(81)),
            ],
            I16Dot16::new(15),
            BGRA8::RED,
        );
        builder.finish()
    };

    let scene = {
        let mut root = builder.root();
        root.apply_translation(Vec2::new(FixedS::new(20), FixedS::new(20)));
        root.subscene(
            Some(SceneFilter::ExtractAlpha {
                blur_stddev: I26Dot6::from_quotient(5, 2),
            }),
            BGRA8::MAGENTA,
            |_, _| SubsceneKind::Scene(triangle.clone()),
        );
        root.subscene(
            Some(SceneFilter::ExtractAlpha {
                blur_stddev: I26Dot6::from_quotient(9, 10),
            }),
            BGRA8::YELLOW,
            |_, _| SubsceneKind::Scene(triangle.clone()),
        );
        root.subscene(
            Some(SceneFilter::ExtractAlpha {
                blur_stddev: I26Dot6::ZERO,
            }),
            BGRA8::BLACK,
            |_, _| SubsceneKind::Scene(triangle),
        );
        builder.finish()
    };

    DrawChecker::check_defaults("blurred_triangle", Vec2::new(130, 130), scene);
}

#[test]
fn bilinear_scaling() {
    #[rustfmt::skip]
    const RECTANGLE_TEXTURE_DATA: &[u8] = &[
        0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0xFF, 0xFF, 0xFF, 0x00,
        0x00, 0xFF, 0x00, 0xFF, 0x00,
        0x00, 0xFF, 0xFF, 0xFF, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00,
    ];

    let r = sw::Rasterizer::new();
    let t = sw::Texture::new_borrowed_mono(RECTANGLE_TEXTURE_DATA, 5, 5);

    let part_off = Vec2::new(2, 1);
    let part_to_16 = r.scale_texture(&t, Vec2::splat(16), part_off, t.size() - part_off);

    // This output has been painstakingly confirmed to match Gimp, ImageMagick and WebGL in shadertoy.
    // (WebGL only for `part_to_16` since I don't know if you can do this sort of operation with the others)
    let scene_size = Vec2::new(50, 20);
    let mut builder = SceneBuilder::new();
    let scene = {
        let mut root = builder.root();
        root.filled_rect(
            Rect2::new(
                Point2::ZERO,
                Point2::new(
                    FixedS::new(scene_size.x as i32),
                    FixedS::new(scene_size.y as i32),
                ),
            ),
            BGRA8::BLACK,
        );
        root.with_translation(Vec2::new(FixedS::new(2), FixedS::new(7)))
            .bitmap(t.clone().into(), t.size(), None, BGRA8::WHITE);
        root.with_translation(Vec2::new(FixedS::new(10), FixedS::new(2)))
            .bitmap(t.into(), Vec2::splat(16), None, BGRA8::WHITE);
        root.with_translation(Vec2::new(FixedS::new(30), FixedS::new(2)))
            .bitmap(part_to_16.into(), Vec2::splat(16), None, BGRA8::WHITE);
        builder.finish()
    };

    DrawChecker::check_defaults("bilinear_scaling", scene_size, scene);
}

#[test]
fn placeholder_subscene_with_filled_outline() {
    let mut builder = SceneBuilder::new();
    let subscene = {
        let mut root = builder.root();
        root.filled_outline(
            make_static_outline![
                #move_to (8, 8);
                line_to (30, 30);
                quad_to (10, 50), (50, 50);
                line_to (50, 10);
            ]
            .into(),
            SceneColor::ACTIVE,
        );
        root.stroked_polyline(
            vec![
                Point2::new(I16Dot16::new(4), I16Dot16::new(4)),
                Point2::new(I16Dot16::new(4), I16Dot16::new(60)),
                Point2::new(I16Dot16::new(60), I16Dot16::new(60)),
            ],
            I16Dot16::new(8),
            BGRA8::YELLOW,
        );
        builder.finish()
    };
    let scene = {
        let mut root = builder.root();
        root.subscene(None, BGRA8::MAGENTA, |_, _| {
            SubsceneKind::Scene(subscene.clone())
        });
        root.with_translation(Vec2::new(FixedS::ZERO, FixedS::new(60)))
            .subscene(None, BGRA8::ORANGERED, |_, _| SubsceneKind::Scene(subscene));
        builder.finish()
    };

    let mut checker = DrawChecker::check_immediate(
        "placeholder_subscene_with_filled_outline",
        Vec2::new(60, 124),
        scene,
    );
    checker.check_instanced(Rect2::new(Point2::new(0, 15), Point2::new(60, 76)), false);
    checker.check_instanced(Rect2::new(Point2::new(37, 37), Point2::new(75, 89)), false);
}
