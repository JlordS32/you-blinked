use windows::Win32::Graphics::Gdi::{
    SetDIBitsToDevice, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HDC,
};

const WHITE: u32 = 0xFFFFFF;
const BLACK: u32 = 0x111111;
const SAMPLES: i32 = 4;

pub fn draw(dc: HDC, x: i32, y: i32, size: i32, openness: f32, background: u32) {
    let pixels = pixels(size, openness, background);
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

fn pixels(size: i32, openness: f32, background: u32) -> Vec<u32> {
    let mut out = Vec::with_capacity((size * size) as usize);
    for y in 0..size {
        for x in 0..size {
            let mut sum = [0u32; 3];
            for s in 0..SAMPLES * SAMPLES {
                let at = |p: i32, s: i32| {
                    (p as f32 + (s as f32 + 0.5) / SAMPLES as f32) / size as f32 * 2.0 - 1.0
                };
                let color = colour_at(at(x, s % SAMPLES), at(y, s / SAMPLES), openness).unwrap_or(background);
                for (i, part) in sum.iter_mut().enumerate() {
                    *part += (color >> (i * 8)) & 0xFF;
                }
            }
            let n = (SAMPLES * SAMPLES) as u32;
            out.push(sum[0] / n | (sum[1] / n) << 8 | (sum[2] / n) << 16);
        }
    }
    out
}

fn colour_at(x: f32, y: f32, openness: f32) -> Option<u32> {
    const OUTLINE: f32 = 0.09;
    let lid = |width: f32, height: f32| height * (1.0 - (x / width).powi(2));
    let height = 0.58 * openness;
    if x.abs() > 0.98 || y.abs() > lid(0.98, height + OUTLINE).max(0.0) {
        return None;
    }
    if y.abs() > lid(0.98 - OUTLINE, height) {
        return Some(BLACK);
    }
    let from = |cx: f32, cy: f32| (x - cx).hypot(y - cy);
    if from(0.13, -0.15) < 0.1 {
        return Some(WHITE);
    }
    Some(if from(0.0, 0.0) < 0.37 { BLACK } else { WHITE })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_and_shuts() {
        assert_eq!(colour_at(0.0, 0.0, 1.0), Some(BLACK));
        assert_eq!(colour_at(0.6, 0.0, 1.0), Some(WHITE));
        assert_eq!(colour_at(0.0, 0.9, 1.0), None);
        assert_eq!(colour_at(0.0, 0.3, 0.0), None);
    }
}
