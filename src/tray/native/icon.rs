use tray_icon::Icon;

pub(super) fn make_shield_icon(r: u8, g: u8, b: u8) -> Icon {
    let size: u32 = 32;
    let mut rgba = vec![0u8; (size * size * 4) as usize];

    // Simple 6-point shield polygon rasterization
    let poly: [(f32, f32); 6] = [
        (16.0, 2.0),
        (28.0, 7.0),
        (27.0, 17.0),
        (16.0, 30.0),
        (5.0, 17.0),
        (4.0, 7.0),
    ];

    for y in 0..size {
        for x in 0..size {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            if point_in_polygon(px, py, &poly) {
                let dist = min_edge_distance(px, py, &poly);
                let idx = ((y * size + x) * 4) as usize;
                if dist < 1.8 {
                    // White border
                    rgba[idx] = 255;
                    rgba[idx + 1] = 255;
                    rgba[idx + 2] = 255;
                    rgba[idx + 3] = 255;
                } else {
                    rgba[idx] = r;
                    rgba[idx + 1] = g;
                    rgba[idx + 2] = b;
                    rgba[idx + 3] = 255;
                }
            }
        }
    }

    Icon::from_rgba(rgba, size, size).expect("valid tray icon RGBA")
}

fn point_in_polygon(x: f32, y: f32, poly: &[(f32, f32)]) -> bool {
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let (xi, yi) = poly[i];
        let (xj, yj) = poly[j];
        let intersect = ((yi > y) != (yj > y))
            && (x < (xj - xi) * (y - yi) / (yj - yi + f32::EPSILON) + xi);
        if intersect {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn min_edge_distance(px: f32, py: f32, poly: &[(f32, f32)]) -> f32 {
    let mut best = f32::MAX;
    for i in 0..poly.len() {
        let (x1, y1) = poly[i];
        let (x2, y2) = poly[(i + 1) % poly.len()];
        let dx = x2 - x1;
        let dy = y2 - y1;
        let len_sq = dx * dx + dy * dy;
        let t = if len_sq > 0.0 {
            (((px - x1) * dx + (py - y1) * dy) / len_sq).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let cx = x1 + t * dx;
        let cy = y1 + t * dy;
        let d = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
        if d < best {
            best = d;
        }
    }
    best
}
