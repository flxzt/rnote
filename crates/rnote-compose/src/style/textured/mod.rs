// Modules
mod textureddotsdistribution;
mod texturedoptions;

// Re-exports
pub use textureddotsdistribution::TexturedDotsDistribution;
pub use texturedoptions::TexturedOptions;

// Imports
use super::Composer;
use crate::PenPath;
use crate::ext::Vector2Ext;
use crate::penpath::Segment;
use crate::shapes::{Line, Shapeable};
use kurbo::Shape;
use p2d::bounding_volume::{Aabb, BoundingVolume};
use p2d::math::Vector2;
use rand_distr::{Distribution, Uniform};

impl Composer<TexturedOptions> for Line {
    fn composed_bounds(&self, options: &TexturedOptions) -> Aabb {
        self.bounds().loosened(options.stroke_width * 0.5)
    }

    fn draw_composed(&self, cx: &mut impl piet::RenderContext, options: &TexturedOptions) {
        let bez_path = compose_textured_line_path(self, options);

        if let Some(fill_color) = options.stroke_color {
            let fill_brush = cx.solid_brush(fill_color.into());
            cx.fill(bez_path, &fill_brush);
        }
    }
}

impl Composer<TexturedOptions> for PenPath {
    fn composed_bounds(&self, options: &TexturedOptions) -> Aabb {
        self.bounds().loosened(options.stroke_width)
    }

    fn draw_composed(&self, cx: &mut impl piet::RenderContext, options: &TexturedOptions) {
        let Some(color) = options.stroke_color else {
            return;
        };

        let mut full_path = kurbo::BezPath::new();
        let mut options = options.clone();
        let mut prev = self.start;

        for seg in self.segments.iter() {
            if seg.end().pos == prev.pos {
                prev = seg.end();
                options.advance_seed();
                continue;
            }

            let bez_path = match seg {
                Segment::LineTo { end } => {
                    let line = Line {
                        start: prev.pos,
                        end: end.pos,
                    };

                    let mut options = options.clone();

                    options.stroke_width = options
                        .pressure_curve
                        .apply(options.stroke_width, (prev.pressure + end.pressure) * 0.5);

                    let bez_path = compose_textured_line_path(&line, &options);
                    prev = *end;
                    bez_path
                }
                Segment::QuadBezTo { end, .. } => {
                    let line = Line {
                        start: prev.pos,
                        end: end.pos,
                    };

                    let mut options = options.clone();

                    options.stroke_width = options
                        .pressure_curve
                        .apply(options.stroke_width, (prev.pressure + end.pressure) * 0.5);

                    let bez_path = compose_textured_line_path(&line, &options);
                    prev = *end;
                    bez_path
                }
                Segment::CubBezTo { end, .. } => {
                    let line = Line {
                        start: prev.pos,
                        end: end.pos,
                    };

                    let mut options = options.clone();

                    options.stroke_width = options
                        .pressure_curve
                        .apply(options.stroke_width, (prev.pressure + end.pressure) * 0.5);

                    let bez_path = compose_textured_line_path(&line, &options);
                    prev = *end;
                    bez_path
                }
            };

            full_path.extend(bez_path);
            options.advance_seed();
        }

        cx.fill(full_path, &Into::<piet::Color>::into(color));
    }
}

fn compose_textured_line_path(line: &Line, options: &TexturedOptions) -> kurbo::BezPath {
    let line_vec = line.end - line.start;
    let line_len = line_vec.length();
    // Return early if line has no length or invalid options, else Uniform::try_from() will panic for range with low >= high
    if !line_len.is_finite()
        || line_len <= 0.0
        || !options.stroke_width.is_finite()
        || options.stroke_width <= 0.0
        || !options.density.is_finite()
        || options.density <= 0.0
    {
        return kurbo::BezPath::new();
    }

    let mut rng = crate::utils::new_rng_default_pcg64(options.seed);

    let line_rect = line.line_w_width_to_rect(options.stroke_width);
    if !line_rect.cuboid.half_extents[0].is_finite()
        || !line_rect.cuboid.half_extents[1].is_finite()
        || line_rect.cuboid.half_extents[0] <= 0.0
        || line_rect.cuboid.half_extents[1] <= 0.0
    {
        return kurbo::BezPath::new();
    }

    let area = 4.0 * line_rect.cuboid.half_extents[0] * line_rect.cuboid.half_extents[1];

    // Radii scale with the stroke width, with a weight.
    let dots_radii = (TexturedOptions::DOTS_RADII_DEFAULT
        * (1.0 + options.stroke_width * TexturedOptions::STROKE_WIDTH_RADII_WEIGHT))
        .max(Vector2::splat(0.1));

    // Ranges for randomization
    let range_x = -line_rect.cuboid.half_extents[0]..line_rect.cuboid.half_extents[0];
    let range_y = -line_rect.cuboid.half_extents[1]..line_rect.cuboid.half_extents[1];
    let range_dots_rot = -std::f64::consts::FRAC_PI_8..std::f64::consts::FRAC_PI_8;
    let range_dots_rx = dots_radii[0] * 0.8..dots_radii[0] * 1.25;
    let range_dots_ry = dots_radii[1] * 0.8..dots_radii[1] * 1.25;

    let Ok(distr_x) = Uniform::try_from(range_x) else {
        return kurbo::BezPath::new();
    };
    let Ok(distr_dots_rot) = Uniform::try_from(range_dots_rot) else {
        return kurbo::BezPath::new();
    };
    let Ok(distr_dots_rx) = Uniform::try_from(range_dots_rx) else {
        return kurbo::BezPath::new();
    };
    let Ok(distr_dots_ry) = Uniform::try_from(range_dots_ry) else {
        return kurbo::BezPath::new();
    };

    let n_dots = ((area * 0.1 * options.density).round() as i64).clamp(0, 10_000) as usize;
    let base_angle = Vector2::X.angle_to(line_vec);

    let mut bez_path = kurbo::BezPath::new();

    for _ in 0..n_dots {
        let x_pos = distr_x.sample(&mut rng);
        let y_pos = options
            .distribution
            .sample_for_range_symmetrical_clipped(&mut rng, range_y.clone());
        let pos = line_rect
            .affine
            .transform_point2(Vector2::new(x_pos, y_pos));
        let rotation_angle = base_angle + distr_dots_rot.sample(&mut rng);
        let radii = Vector2::new(
            distr_dots_rx.sample(&mut rng),
            distr_dots_ry.sample(&mut rng),
        );
        let ellipse = kurbo::Ellipse::new(
            kurbo::Point {
                x: pos[0],
                y: pos[1],
            },
            radii.to_kurbo_vec(),
            rotation_angle,
        );
        bez_path.extend(ellipse.to_path(0.1));
    }

    bez_path
}
