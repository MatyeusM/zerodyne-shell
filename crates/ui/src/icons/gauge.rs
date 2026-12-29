//! A 210° load gauge. The muted track remains visible even at zero.
const SVG: &str = include_str!("../../../../assets/icons/performance.svg");
const ARC_LENGTH: f32 = 7.25 * 210_f32.to_radians();

pub(crate) fn name(pct: f32) -> String {
    // Limit the texture cache to 101 levels per display scale.
    format!("performance-{}", pct.clamp(0.0, 100.0).round() as u8)
}

pub(super) fn svg(name: &str) -> Option<String> {
    let level = name.strip_prefix("performance-")?.parse::<u8>().ok()?;
    if level > 100 {
        return None;
    }
    let length = ARC_LENGTH * f32::from(level) / 100.0;
    Some(SVG.replace("30 30", &format!("{length} 30")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_cache_keys() {
        assert_eq!(name(-5.0), name(0.0));
        assert_eq!(name(50.4), name(50.0));
        assert_eq!(name(102.0), name(100.0));
    }

    #[test]
    fn arc_fills_from_left_over_the_top() {
        for (pct, expected) in [
            (0., [false, false, false]),
            (25., [true, false, false]),
            (75., [true, true, false]),
            (100., [true, true, true]),
        ] {
            let tree = resvg::usvg::Tree::from_str(
                &svg(&name(pct)).unwrap(),
                &Default::default(),
                &Default::default(),
            )
            .unwrap();
            let mut image = resvg::tiny_skia::Pixmap::new(40, 40).unwrap();
            resvg::render(
                &tree,
                resvg::tiny_skia::Transform::from_scale(2., 2.),
                &mut image.as_mut(),
            );
            // The 4.5-unit stroke spans nine pixels at 2x, with clear edges.
            let thickness = (0..24)
                .filter(|&y| image.pixel(20, y).unwrap().alpha() > 40)
                .count();
            assert_eq!(thickness, 9);
            assert_eq!(image.pixel(0, 25).unwrap().alpha(), 0);
            let lit = [(4, 26), (20, 10), (36, 26)].map(|(x, y)| {
                let alpha = image.pixel(x, y).unwrap().alpha();
                assert!(alpha > 40);
                alpha > 180
            });
            assert_eq!(lit, expected);
            assert_eq!(image.pixel(20, 30).unwrap().alpha(), 0);
        }
    }
}
