//! Geometry math for motion guide curves (cubic beziers + tick spacing).

use crate::project::{GuideLine, SpacingFn};
use serde::{Deserialize, Serialize};

/// A tick mark on a guide curve: position and tangent direction (degrees).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Tick {
    pub point: [f32; 2],
    /// Tangent angle in degrees (direction of motion at this point).
    pub angle_deg: f32,
}

/// Evaluate the bezier at parameter `t` (0.0..=1.0).
///
/// Uses the cubic Bernstein form:
/// B(t) = (1-t)^3 p0 + 3(1-t)^2 t c0 + 3(1-t) t^2 c1 + t^3 p1.
pub fn bezier_point(guide: &GuideLine, t: f32) -> [f32; 2] {
    let u = 1.0 - t;
    let b0 = u * u * u;
    let b1 = 3.0 * u * u * t;
    let b2 = 3.0 * u * t * t;
    let b3 = t * t * t;
    [
        b0 * guide.p0[0] + b1 * guide.c0[0] + b2 * guide.c1[0] + b3 * guide.p1[0],
        b0 * guide.p0[1] + b1 * guide.c0[1] + b2 * guide.c1[1] + b3 * guide.p1[1],
    ]
}

/// Tangent (first derivative) of the bezier at `t`.
///
/// B'(t) = 3(1-t)^2 (c0-p0) + 6(1-t) t (c1-c0) + 3 t^2 (p1-c1).
pub fn bezier_tangent(guide: &GuideLine, t: f32) -> [f32; 2] {
    let u = 1.0 - t;
    let a = 3.0 * u * u;
    let b = 6.0 * u * t;
    let c = 3.0 * t * t;
    [
        a * (guide.c0[0] - guide.p0[0])
            + b * (guide.c1[0] - guide.c0[0])
            + c * (guide.p1[0] - guide.c1[0]),
        a * (guide.c0[1] - guide.p0[1])
            + b * (guide.c1[1] - guide.c0[1])
            + c * (guide.p1[1] - guide.c1[1]),
    ]
}

/// Map uniform samples `u_i = i/(n-1)` to curve parameters `t_i` according to
/// the speed profile:
/// - `Linear`   => t = u (evenly spaced parameters)
/// - `Quadratic`=> ease-in:  t = u^2
/// - `Cubic`    => ease-in-out: t = u^2 * (3 - 2u)
/// - `Power(k)` => t = u^k
///
/// TODO(worker): implement with guards for n == 0 / n == 1.
pub fn spacing_ts(spacing: &SpacingFn, n: usize) -> Vec<f32> {
    if n == 0 {
        return Vec::new();
    }
    if n == 1 {
        return vec![0.0];
    }
    (0..n)
        .map(|i| {
            let u = i as f32 / (n - 1) as f32;
            match spacing {
                SpacingFn::Linear => u,
                SpacingFn::Quadratic => u * u,
                SpacingFn::Cubic => u * u * (3.0 - 2.0 * u),
                SpacingFn::Power(k) => u.powf(*k),
            }
        })
        .collect()
}

/// Compute the tick marks for a guide: positions along the curve at
/// `spacing_ts(spacing, tick_count)` parameters, with tangent angles.
pub fn guide_ticks(guide: &GuideLine) -> Vec<Tick> {
    spacing_ts(&guide.spacing, guide.tick_count)
        .into_iter()
        .map(|t| {
            let tangent = bezier_tangent(guide, t);
            let angle_deg = if tangent == [0.0; 2] {
                0.0
            } else {
                tangent[1].atan2(tangent[0]).to_degrees()
            };
            Tick {
                point: bezier_point(guide, t),
                angle_deg,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{GuideLine, SpacingFn};

    fn approx_eq(a: f32, b: f32, eps: f32) -> bool {
        (a - b).abs() <= eps
    }

    fn point_approx_eq(a: [f32; 2], b: [f32; 2], eps: f32) -> bool {
        approx_eq(a[0], b[0], eps) && approx_eq(a[1], b[1], eps)
    }

    /// Straight horizontal bezier from (0,0) to (100,0) with colinear handles.
    fn straight_guide(spacing: SpacingFn, tick_count: usize) -> GuideLine {
        GuideLine {
            p0: [0.0, 0.0],
            c0: [100.0 / 3.0, 0.0],
            c1: [200.0 / 3.0, 0.0],
            p1: [100.0, 0.0],
            spacing,
            tick_count,
        }
    }

    #[test]
    fn bezier_point_endpoints() {
        let g = straight_guide(SpacingFn::Linear, 5);
        assert!(point_approx_eq(bezier_point(&g, 0.0), [0.0, 0.0], 1e-4));
        assert!(point_approx_eq(bezier_point(&g, 1.0), [100.0, 0.0], 1e-4));
    }

    #[test]
    fn bezier_point_midpoint_straight() {
        let g = straight_guide(SpacingFn::Linear, 5);
        let mid = bezier_point(&g, 0.5);
        assert!(approx_eq(mid[0], 50.0, 1e-3), "x was {}", mid[0]);
        assert!(approx_eq(mid[1], 0.0, 1e-3), "y was {}", mid[1]);
    }

    #[test]
    fn bezier_point_interior_of_curved_bezier() {
        // Quarter-circle-ish: handles perpendicular to the axis.
        let g = GuideLine {
            p0: [0.0, 0.0],
            c0: [100.0, 0.0],
            c1: [100.0, 100.0],
            p1: [0.0, 100.0],
            spacing: SpacingFn::Linear,
            tick_count: 3,
        };
        // At t=0.5: B = (1/8)(0,0) + (3/8)(100,0) + (3/8)(100,100) + (1/8)(0,100)
        let p = bezier_point(&g, 0.5);
        assert!(approx_eq(p[0], 75.0, 1e-3), "x was {}", p[0]);
        assert!(approx_eq(p[1], 50.0, 1e-3), "y was {}", p[1]);
    }

    #[test]
    fn bezier_tangent_endpoints_straight() {
        let g = straight_guide(SpacingFn::Linear, 5);
        let t0 = bezier_tangent(&g, 0.0);
        let t1 = bezier_tangent(&g, 1.0);
        assert!(approx_eq(t0[0], 100.0, 1e-3), "t0 was {:?}", t0);
        assert!(approx_eq(t0[1], 0.0, 1e-3));
        assert!(approx_eq(t1[0], 100.0, 1e-3), "t1 was {:?}", t1);
        assert!(approx_eq(t1[1], 0.0, 1e-3));
    }

    #[test]
    fn bezier_tangent_direction_degrees() {
        // Vertical tangent => 90 degrees.
        let g = GuideLine {
            p0: [0.0, 0.0],
            c0: [0.0, 1.0],
            c1: [0.0, 2.0],
            p1: [0.0, 3.0],
            spacing: SpacingFn::Linear,
            tick_count: 2,
        };
        let mid = bezier_tangent(&g, 0.5);
        let angle = mid[1].atan2(mid[0]).to_degrees();
        assert!(approx_eq(angle, 90.0, 1e-3), "angle was {}", angle);
        // Midpoint of the straight guide points along +x => 0 degrees.
        let g2 = straight_guide(SpacingFn::Linear, 5);
        let t = bezier_tangent(&g2, 0.5);
        assert!(approx_eq(t[1].atan2(t[0]).to_degrees(), 0.0, 1e-3));
    }

    #[test]
    fn spacing_ts_empty_and_single() {
        assert!(spacing_ts(&SpacingFn::Linear, 0).is_empty());
        assert!(spacing_ts(&SpacingFn::Quadratic, 0).is_empty());
        assert_eq!(spacing_ts(&SpacingFn::Linear, 1), vec![0.0]);
        assert_eq!(spacing_ts(&SpacingFn::Cubic, 1), vec![0.0]);
        assert_eq!(spacing_ts(&SpacingFn::Power(2.0), 1), vec![0.0]);
    }

    #[test]
    fn spacing_ts_linear_is_uniform() {
        let ts = spacing_ts(&SpacingFn::Linear, 5);
        assert_eq!(ts.len(), 5);
        let expected = [0.0, 0.25, 0.5, 0.75, 1.0];
        for (got, want) in ts.iter().zip(expected) {
            assert!(approx_eq(*got, want, 1e-6), "got {} want {}", got, want);
        }
    }

    #[test]
    fn spacing_ts_variants_are_monotonic_and_endpoints_pinned() {
        let variants = [
            SpacingFn::Linear,
            SpacingFn::Quadratic,
            SpacingFn::Cubic,
            SpacingFn::Power(0.5),
            SpacingFn::Power(1.0),
            SpacingFn::Power(2.0),
            SpacingFn::Power(4.0),
        ];
        for spacing in variants {
            let ts = spacing_ts(&spacing, 11);
            assert_eq!(ts.len(), 11, "{:?}", spacing);
            assert!(approx_eq(ts[0], 0.0, 1e-6), "first of {:?}", spacing);
            assert!(approx_eq(ts[10], 1.0, 1e-6), "last of {:?}", spacing);
            for pair in ts.windows(2) {
                assert!(
                    pair[1] >= pair[0],
                    "not monotonic for {:?}: {:?}",
                    spacing,
                    ts
                );
            }
        }
    }

    #[test]
    fn spacing_ts_quadratic_is_ease_in() {
        let ts = spacing_ts(&SpacingFn::Quadratic, 3);
        // u = 0, 0.5, 1 => t = 0, 0.25, 1
        assert!(approx_eq(ts[1], 0.25, 1e-6), "{:?}", ts);
    }

    #[test]
    fn spacing_ts_cubic_smoothstep() {
        let ts = spacing_ts(&SpacingFn::Cubic, 3);
        // u = 0.5 => t = 0.25 * 2 = 0.5
        assert!(approx_eq(ts[1], 0.5, 1e-6), "{:?}", ts);
    }

    #[test]
    fn spacing_ts_power_extremes() {
        // k > 1: slow start — interior values below uniform.
        let ts = spacing_ts(&SpacingFn::Power(4.0), 5);
        assert!(approx_eq(ts[2], 0.5_f32.powf(4.0), 1e-6), "{:?}", ts);
        assert!(ts[1] < 0.25, "{:?}", ts);
        // k < 1: fast start — interior values above uniform.
        let ts = spacing_ts(&SpacingFn::Power(0.5), 5);
        assert!(approx_eq(ts[2], 0.5_f32.powf(0.5), 1e-6), "{:?}", ts);
        assert!(ts[1] > 0.25, "{:?}", ts);
        // k = 1 matches Linear.
        let p1 = spacing_ts(&SpacingFn::Power(1.0), 5);
        let lin = spacing_ts(&SpacingFn::Linear, 5);
        assert_eq!(p1, lin);
    }

    #[test]
    fn guide_ticks_counts_and_positions() {
        let g = straight_guide(SpacingFn::Linear, 5);
        let ticks = guide_ticks(&g);
        assert_eq!(ticks.len(), 5);
        assert!(point_approx_eq(ticks[0].point, [0.0, 0.0], 1e-3));
        assert!(point_approx_eq(ticks[4].point, [100.0, 0.0], 1e-3));
        assert!(point_approx_eq(ticks[2].point, [50.0, 0.0], 1e-3));
        for tick in &ticks {
            assert!(approx_eq(tick.angle_deg, 0.0, 1e-3), "{:?}", tick);
        }

        let empty = GuideLine {
            tick_count: 0,
            ..straight_guide(SpacingFn::Linear, 0)
        };
        assert!(guide_ticks(&empty).is_empty());

        let single = GuideLine {
            tick_count: 1,
            ..straight_guide(SpacingFn::Linear, 1)
        };
        let ticks = guide_ticks(&single);
        assert_eq!(ticks.len(), 1);
        assert!(point_approx_eq(ticks[0].point, [0.0, 0.0], 1e-3));
    }

    #[test]
    fn guide_ticks_zero_tangent_falls_back_to_zero_degrees() {
        // Degenerate guide: all control points identical => zero tangents.
        let g = GuideLine {
            p0: [1.0, 2.0],
            c0: [1.0, 2.0],
            c1: [1.0, 2.0],
            p1: [1.0, 2.0],
            spacing: SpacingFn::Linear,
            tick_count: 3,
        };
        let ticks = guide_ticks(&g);
        assert_eq!(ticks.len(), 3);
        for tick in &ticks {
            assert!(point_approx_eq(tick.point, [1.0, 2.0], 1e-6));
            assert_eq!(tick.angle_deg, 0.0, "{:?}", tick);
        }
    }

    #[test]
    fn guide_ticks_spacing_affects_positions() {
        // Quadratic (ease-in) should place later ticks closer to the end than Linear.
        let linear = straight_guide(SpacingFn::Linear, 5);
        let quad = straight_guide(SpacingFn::Quadratic, 5);
        let tl = guide_ticks(&linear);
        let tq = guide_ticks(&quad);
        assert!(
            tq[1].point[0] < tl[1].point[0],
            "quad {:?} vs linear {:?}",
            tq[1],
            tl[1]
        );
    }
}