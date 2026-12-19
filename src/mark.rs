//! Claude's mark while it works: the publisher's own shape, each of its rays drawing in
//! and stretching out in its own time. Nothing turns.

use std::f32::consts::TAU;
use std::fmt::Write;
use std::time::Duration;

/// The mark's middle, in its 24-unit box.
const CENTRE: f32 = 12.0;

/// How far from the middle the hub ends; only what lies past it moves.
const HUB: f32 = 3.0;

/// The share of its length a ray gives up at its shortest. Less than this moves a ray's
/// tip under a pixel on the notch, where the mark is some 14 px wide.
const DRAW: f32 = 0.45;

/// How long the rays take to draw in and stretch out again, in seconds. Neighbours take
/// turns through them, so no two beat together.
const PERIODS: [f32; 3] = [1.9, 2.5, 3.1];

/// Each ray's way out from the middle in degrees, clockwise from the right, and where its
/// points begin in [`OUTLINE`]. The last ray runs on over the outline's start.
const RAYS: [(f32, usize); 12] = [
    (181.0, 2),
    (213.0, 19),
    (244.0, 35),
    (280.0, 55),
    (311.0, 69),
    (350.0, 83),
    (12.0, 95),
    (40.0, 108),
    (57.0, 118),
    (92.0, 129),
    (121.0, 141),
    (147.0, 153),
];

/// The outline of Claude's mark from Simple Icons 16.36.0 (CC0), as in `ui/notch.slint`,
/// with its curves cut into short lines.
#[rustfmt::skip]
const OUTLINE: [(f32, f32); 161] = [
    (4.71, 15.96), (9.43, 13.31), (9.51, 13.08), (9.43, 12.95), (9.2, 12.95), (8.41, 12.9),
    (5.72, 12.83), (3.38, 12.73), (1.11, 12.61), (0.54, 12.49), (0.01, 11.78), (0.06, 11.43),
    (0.54, 11.11), (1.23, 11.17), (2.75, 11.27), (5.02, 11.43), (6.68, 11.53), (9.12, 11.78),
    (9.51, 11.78), (9.57, 11.63), (9.43, 11.53), (9.33, 11.43), (6.97, 9.84), (4.42, 8.15),
    (3.09, 7.18), (2.36, 6.68), (2.0, 6.22), (1.84, 5.22), (2.5, 4.49), (3.38, 4.55),
    (3.6, 4.61), (4.5, 5.3), (6.4, 6.78), (8.89, 8.61), (9.26, 8.91), (9.4, 8.81),
    (9.42, 8.74), (9.26, 8.46), (7.9, 6.02), (6.46, 3.53), (5.81, 2.5), (5.64, 1.88),
    (5.6, 1.69), (5.57, 1.51), (5.55, 1.34), (5.54, 1.15), (6.29, 0.13), (6.7, 0.0),
    (7.7, 0.13), (8.11, 0.5), (8.73, 1.91), (9.74, 4.14), (11.29, 7.17), (11.74, 8.07),
    (11.99, 8.9), (12.08, 9.16), (12.24, 9.16), (12.24, 9.01), (12.36, 7.3), (12.6, 5.21),
    (12.83, 2.51), (12.91, 1.75), (13.29, 0.84), (14.03, 0.35), (14.62, 0.63), (15.1, 1.32),
    (15.03, 1.76), (14.74, 3.61), (14.19, 6.51), (13.82, 8.46), (14.03, 8.46), (14.28, 8.21),
    (15.26, 6.91), (16.91, 4.84), (17.64, 4.03), (18.49, 3.12), (19.04, 2.69), (20.07, 2.69),
    (20.83, 3.82), (20.49, 4.98), (19.43, 6.33), (18.54, 7.47), (17.28, 9.17), (16.49, 10.53),
    (16.57, 10.64), (16.75, 10.62), (19.61, 10.02), (21.15, 9.74), (22.99, 9.42), (23.82, 9.81),
    (23.91, 10.21), (23.58, 11.01), (21.62, 11.5), (19.31, 11.96), (15.87, 12.77), (15.83, 12.8),
    (15.88, 12.87), (17.43, 13.01), (18.09, 13.05), (19.71, 13.05), (22.73, 13.27), (23.52, 13.79),
    (23.99, 14.43), (23.91, 14.92), (22.7, 15.54), (21.06, 15.15), (17.23, 14.24), (15.92, 13.91),
    (15.74, 13.91), (15.74, 14.02), (16.83, 15.09), (18.84, 16.9), (21.34, 19.23), (21.47, 19.8),
    (21.15, 20.26), (20.81, 20.21), (18.61, 18.55), (17.76, 17.81), (15.83, 16.19), (15.7, 16.19),
    (15.7, 16.36), (16.15, 17.01), (18.49, 20.53), (18.61, 21.61), (18.44, 21.96), (17.83, 22.17),
    (17.17, 22.05), (15.79, 20.13), (14.38, 17.96), (13.24, 16.02), (13.1, 16.1), (12.42, 23.35),
    (12.11, 23.72), (11.38, 24.0), (10.77, 23.54), (10.45, 22.79), (10.77, 21.32), (11.16, 19.39),
    (11.48, 17.86), (11.76, 15.96), (11.93, 15.33), (11.92, 15.29), (11.78, 15.31), (10.35, 17.27),
    (8.17, 20.22), (6.44, 22.06), (6.03, 22.23), (5.32, 21.86), (5.38, 21.2), (5.78, 20.61),
    (8.17, 17.57), (9.61, 15.69), (10.54, 14.6), (10.53, 14.44), (10.48, 14.44), (4.14, 18.56),
    (3.01, 18.71), (2.52, 18.25), (2.58, 17.5), (2.81, 17.26), (4.72, 15.95),
];

/// The mark `beat` into its motion, as SVG path commands in a 24-unit box. `burst`, from
/// 0 to 1, brings every ray out to its full length, for the beat before a request card.
pub fn twinkle(beat: Duration, burst: f32) -> String {
    let secs = beat.as_secs_f32();
    let moves: Vec<(f32, f32, f32)> = RAYS
        .iter()
        .enumerate()
        .map(|(ray, &(degrees, _))| {
            let (sin, cos) = degrees.to_radians().sin_cos();
            (cos, sin, drawn_in(ray, secs) * (1.0 - burst))
        })
        .collect();

    let mut path = String::with_capacity(OUTLINE.len() * 12);
    for (index, &(x, y)) in OUTLINE.iter().enumerate() {
        let ray = RAYS.iter().rposition(|&(_, first)| index >= first);
        let (cos, sin, drawn) = moves[ray.unwrap_or(RAYS.len() - 1)];
        // Each ray slides in along itself, so it keeps its thickness.
        let along = (x - CENTRE) * cos + (y - CENTRE) * sin;
        let back = (along - HUB).max(0.0) * drawn;
        let command = if index == 0 { 'M' } else { 'L' };
        write!(path, "{command}{:.2} {:.2}", x - cos * back, y - sin * back)
            .expect("writing to a string cannot fail");
    }
    path.push('Z');
    path
}

/// The share of its length `ray` gives up `secs` into the motion, from 0 to [`DRAW`].
fn drawn_in(ray: usize, secs: f32) -> f32 {
    let period = PERIODS[ray % PERIODS.len()];
    // Scatters where each ray starts.
    let offset = (ray * ray) as f32 * 0.37;
    DRAW * (0.5 - 0.5 * (TAU * (secs + offset) / period).cos())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn points(path: &str) -> Vec<(f32, f32)> {
        path.trim_matches(['M', 'Z'])
            .split('L')
            .map(|point| {
                let (x, y) = point.split_once(' ').expect("two numbers");
                (x.parse().expect("a number"), y.parse().expect("a number"))
            })
            .collect()
    }

    #[test]
    fn burst_is_the_publishers_mark() {
        let drawn = points(&twinkle(Duration::from_millis(1234), 1.0));
        assert_eq!(drawn.len(), OUTLINE.len());
        for (got, want) in drawn.iter().zip(OUTLINE) {
            assert!((got.0 - want.0).abs() < 0.01 && (got.1 - want.1).abs() < 0.01);
        }
    }

    #[test]
    fn rays_only_draw_in_and_the_hub_holds() {
        let reach = |(x, y): (f32, f32)| (x - CENTRE).hypot(y - CENTRE);
        for millis in (0..6000).step_by(250) {
            let drawn = points(&twinkle(Duration::from_millis(millis), 0.0));
            for (got, want) in drawn.into_iter().zip(OUTLINE) {
                assert!(
                    reach(got) <= reach(want) + 0.02,
                    "{want:?} grew at {millis} ms"
                );
                if reach(want) < HUB {
                    assert!((reach(got) - reach(want)).abs() < 0.02, "{want:?} moved");
                }
            }
        }
    }

    #[test]
    fn rays_move_apart_from_each_other() {
        let lengths: Vec<f32> = (0..RAYS.len()).map(|ray| drawn_in(ray, 1.0)).collect();
        let (low, high) = lengths
            .iter()
            .fold((DRAW, 0.0_f32), |(low, high), &l| (low.min(l), high.max(l)));
        assert!(high - low > DRAW / 2.0, "all rays alike: {lengths:?}");
    }
}
