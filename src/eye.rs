use windows::Win32::Graphics::Gdi::{
    SetDIBitsToDevice, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HDC,
};

const WHITE: u32 = 0xFFFDF5;
const INK: u32 = 0x17130F;
const EMBER: u32 = 0xF2542D;
const AMBER: u32 = 0xD99400;
const SAMPLES: i32 = 4;
const BLINK_SECONDS: f32 = 0.32;
pub const SECONDS: f32 = 1.2;

#[derive(Clone, Copy, Debug)]
pub struct Pose {
    pub openness: f32,
    pub gaze: f32,
    pub heavy: bool,
}

pub const AWAKE: Pose = Pose { openness: 1.0, gaze: 0.0, heavy: false };
pub const SLEEPY: Pose = Pose { openness: 1.0, gaze: 1.0, heavy: true };

pub fn pose(seconds: f32) -> Pose {
    let wave = |from: f32, to: f32| {
        (((seconds - from) / (to - from)).clamp(0.0, 1.0) * std::f32::consts::PI).sin().max(0.0)
    };
    Pose { openness: 1.0 - wave(0.0, BLINK_SECONDS), gaze: wave(BLINK_SECONDS, SECONDS).sqrt(), heavy: false }
}

pub fn draw(dc: HDC, x: i32, y: i32, size: i32, pose: Pose, background: u32) {
    let pixels = pixels(size, pose, background);
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let (side, bits) = (size as u32, pixels.as_ptr().cast());
    unsafe { SetDIBitsToDevice(dc, x, y, side, side, 0, 0, 0, side, bits, &info, DIB_RGB_COLORS) };
}

fn pixels(size: i32, pose: Pose, background: u32) -> Vec<u32> {
    let mut out = Vec::with_capacity((size * size) as usize);
    for y in 0..size {
        for x in 0..size {
            let mut sum = [0u32; 3];
            for s in 0..SAMPLES * SAMPLES {
                let at =
                    |p: i32, s: i32| (p as f32 + (s as f32 + 0.5) / SAMPLES as f32) / size as f32 * 2.0 - 1.0;
                let color = colour_at(at(x, s % SAMPLES), at(y, s / SAMPLES), pose).unwrap_or(background);
                for (i, part) in sum.iter_mut().enumerate() {
                    *part += (color >> (i * 8)) & 0xFF;
                }
            }
            let n = (SAMPLES * SAMPLES) as u32;
            out.push((sum[0] / n) | ((sum[1] / n) << 8) | ((sum[2] / n) << 16));
        }
    }
    out
}

fn colour_at(x: f32, y: f32, pose: Pose) -> Option<u32> {
    const WIDE: f32 = 0.88;
    const LINE: f32 = 0.12;
    let y = y - 0.1;
    let between = |shut: f32, open: f32| shut + (open - shut) * pose.openness;
    let (top, bottom) = (between(0.2, -0.54), 0.2 + 0.34 * pose.openness.sqrt());
    let curve = |x: f32| (1.0 - (x / WIDE).powi(2)).max(0.0);
    let inside = x.abs() < WIDE && y > top * curve(x) && y < bottom * curve(x);
    if on_lid(x, y, top, curve) < LINE
        || on_lid(x, y, bottom, curve) < LINE
        || on_lash(x, y, top, pose.openness)
    {
        return Some(INK);
    }
    if !inside {
        return None;
    }
    if pose.heavy {
        if on_lid(x, y, 0.02, curve) < LINE * 0.7 {
            return Some(INK);
        }
        if y < 0.02 * curve(x) {
            return Some(AMBER);
        }
    }
    let from = |cx: f32, cy: f32| (x - cx).hypot(y - cy);
    let centre = 0.16 * pose.gaze;
    if from(-0.14, centre - 0.15) < 0.11 || from(0.12, centre + 0.13) < 0.05 {
        return Some(WHITE);
    }
    Some(match from(0.0, centre) {
        d if d < 0.23 => INK,
        d if d < 0.37 => EMBER,
        d if d < 0.45 => INK,
        _ => WHITE,
    })
}

fn on_lid(x: f32, y: f32, height: f32, curve: impl Fn(f32) -> f32) -> f32 {
    const STEPS: i32 = 16;
    let point = |i: i32| {
        let at = (i as f32 / STEPS as f32 * 2.0 - 1.0) * 0.88;
        (at, height * curve(at))
    };
    if x.abs() > 1.0 || (y - height * curve(x)).abs() > 0.5 {
        return f32::MAX;
    }
    (0..STEPS).map(|i| distance((x, y), point(i), point(i + 1))).fold(f32::MAX, f32::min)
}

fn on_lash(x: f32, y: f32, top: f32, openness: f32) -> bool {
    let out = if openness > 0.35 { -1.0 } else { 1.0 };
    [(-0.46, -0.13), (0.0, 0.0), (0.46, 0.13)].into_iter().any(|(at, lean)| {
        let root = top * (1.0 - (at / 0.88f32).powi(2));
        distance((x, y), (at, root), (at + lean, root + out * 0.3)) < 0.065
    })
}

fn distance((x, y): (f32, f32), (ax, ay): (f32, f32), (bx, by): (f32, f32)) -> f32 {
    let (dx, dy) = (bx - ax, by - ay);
    let t = (((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy).max(f32::EPSILON)).clamp(0.0, 1.0);
    (x - ax - t * dx).hypot(y - ay - t * dy)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_and_shuts() {
        let shut = Pose { openness: 0.0, ..AWAKE };
        assert_eq!(colour_at(0.0, 0.1, AWAKE), Some(INK));
        assert_eq!(colour_at(0.6, 0.1, AWAKE), Some(WHITE));
        assert_eq!(colour_at(0.3, 0.1, AWAKE), Some(EMBER));
        assert_eq!(colour_at(0.0, 0.95, AWAKE), None);
        assert_eq!(colour_at(0.2, -0.1, shut), None);
        assert_eq!(colour_at(0.2, -0.1, SLEEPY), Some(AMBER));
    }

    #[test]
    fn blinks_then_glances_then_rests() {
        assert!(pose(BLINK_SECONDS / 2.0).openness < 0.01);
        assert!(pose(0.8).gaze > 0.9);
        let done = pose(SECONDS);
        assert!(done.openness > 0.99 && done.gaze < 0.01);
    }
}
