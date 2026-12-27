//! OpenRevo 0.7.4 resident/osd.rs artwork, sampling and premultiplied composition.
//! No window or device access here.
use super::{RECT, SIZE};
const ICON_SIDE: usize = 48;
type Icon = &'static [u8; ICON_SIDE * ICON_SIDE * 4];

macro_rules! icon {
    ($name:literal) => {
        include_bytes!(concat!("../../assets/osd-icons/", $name, ".rgba"))
    };
    ($name:literal, $on:expr) => {
        if $on {
            icon!($name)
        } else {
            include_bytes!(concat!("../../assets/osd-icons/", $name, "-off.rgba"))
        }
    };
}
pub const DISPLAY_ICON: Icon = icon!("display");

#[derive(Clone)]
pub struct Message {
    pub text: String,
    pub icon: Icon,
    pub accent: u32,
    pub dot: Option<u32>,
    pub steps: Option<i32>,
}
impl Message {
    pub fn feature(feature: &str, on: bool) -> Self {
        let blue = 0xF8BD38;
        let neutral = 0xB8A394;
        let red = 0x5E3FF4;
        let green = 0x81B910;
        let (label, accent, dot) = match feature {
            "fan_boost" => (
                format!("一键强冷 {}", if on { "开启" } else { "关闭" }),
                if on { 0xD4B606 } else { neutral },
                if on { green } else { neutral },
            ),
            "keep_awake" => (
                format!("防休眠 {}", if on { "开启" } else { "关闭" }),
                if on { blue } else { neutral },
                if on { green } else { neutral },
            ),
            "caps_lock" => (
                if on { "Caps已锁定" } else { "Caps已解锁" }.into(),
                if on { blue } else { neutral },
                if on { green } else { neutral },
            ),
            "camera" => (
                format!("相机 {}", if on { "开启" } else { "关闭" }),
                if on { green } else { neutral },
                if on { green } else { neutral },
            ),
            "mic" => (
                format!("麦克风 {}", if on { "开启" } else { "静音" }),
                if on { green } else { red },
                if on { green } else { red },
            ),
            "win_key" => (
                format!("Win键 {}", if on { "锁定" } else { "解锁" }),
                if on { 0xC5A6EF } else { neutral },
                if on { red } else { green },
            ),
            "wifi" | "bluetooth" | "touchpad" | "fn_lock" => {
                let name = match feature {
                    "wifi" => "Wi-Fi",
                    "bluetooth" => "蓝牙",
                    "touchpad" => "触控板",
                    _ => "Fn锁",
                };
                (
                    format!("{name} {}", if on { "开启" } else { "关闭" }),
                    if on { blue } else { neutral },
                    if on { green } else { neutral },
                )
            }
            _ => (feature.into(), blue, neutral),
        };
        Self {
            text: label,
            icon: match feature {
                "camera" => icon!("camera", on),
                "mic" => icon!("mic", on),
                "wifi" => icon!("wifi", on),
                "bluetooth" => icon!("bluetooth", on),
                "fan_boost" => icon!("fan", on),
                "keep_awake" => icon!("awake", on),
                "touchpad" => icon!("touchpad", on),
                "win_key" => icon!("win-lock", on),
                "fn_lock" => icon!("fn-lock", on),
                "caps_lock" => icon!("caps", on),
                _ => icon!("info"),
            },
            accent,
            dot: Some(dot),
            steps: None,
        }
    }
    pub fn mode(mode: u8) -> Self {
        let (text, accent) = match mode {
            1 => ("办公模式", 0x81B910),
            2 => ("均衡模式", 0xF6823B),
            3 => ("狂暴模式", 0x5E3FF4),
            4 => ("极客调校", 0xF16663),
            _ => ("性能模式待读取", 0xB8A394),
        };
        Self {
            text: text.into(),
            icon: match mode {
                1 => icon!("mode-office"),
                2 => icon!("mode-balanced"),
                3 => icon!("mode-performance"),
                4 => icon!("mode-custom"),
                _ => icon!("info"),
            },
            accent,
            dot: None,
            steps: None,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Style {
    Cinema,
    Fade,
    Pill,
}

impl Message {
    pub fn display(text: String) -> Self {
        Self {
            text,
            icon: DISPLAY_ICON,
            accent: 0xFFB992,
            dot: None,
            steps: None,
        }
    }
}
pub(super) struct Artwork {
    pub size: SIZE,
    pub text: RECT,
    pub padding: i32,
    pub badge: i32,
    pub style: Style,
    pub contrast: bool,
}
impl Artwork {
    pub fn compose(&self, raw: &mut [u32], message: &Message) {
        let Self {
            size,
            text: text_bounds,
            padding,
            badge,
            style,
            contrast,
        } = *self;
        let mask: Vec<u8> = raw.iter().map(|pixel| (pixel & 255) as u8).collect();
        let radius = match style {
            Style::Pill => size.cy / 2,
            Style::Fade => (badge / 5).max(3),
            Style::Cinema => (badge / 4).max(4),
        };
        let mid = size.cy / 2;
        let dot_x = size.cx - padding - badge / 3;
        let dot_radius = (badge / 6).max(2);
        let badge_center = padding + badge / 2;
        let icon_side = (badge - 2).max(1);
        let icon_left = badge_center - icon_side / 2;
        let icon_top = mid - icon_side / 2;
        let step_w = (badge / 2).max(4);
        let gap = (badge / 6).max(2);
        for y in 0..size.cy {
            for x in 0..size.cx {
                let i = y as usize * size.cx as usize + x as usize;
                let cx = x.clamp(radius, (size.cx - radius - 1).max(radius));
                let cy = y.clamp(radius, (size.cy - radius - 1).max(radius));
                let distance = f64::from((x - cx).pow(2) + (y - cy).pow(2)).sqrt();
                let edge = (f64::from(radius) + 0.5 - distance).clamp(0.0, 1.0);
                let mut pixel = 0;
                let fade = (1.0 - f64::from(x) / f64::from(size.cx)).clamp(0.0, 1.0);
                let background = match style {
                    _ if contrast => (0, 255.0),
                    Style::Cinema => (0x322218, 156.0),
                    Style::Fade => (0x462f1f, 210.0 * fade),
                    Style::Pill if y < mid => (0x63503c, 182.0),
                    Style::Pill => (0x463123, 169.0),
                };
                blend(
                    &mut pixel,
                    background.0,
                    (background.1 * edge).round() as u32,
                );
                if style == Style::Fade && x < (badge / 7).max(2) {
                    blend(&mut pixel, message.accent, (220.0 * edge).round() as u32);
                }
                if style == Style::Pill && !contrast {
                    if distance >= f64::from(radius - 1) {
                        blend(&mut pixel, 0xffffff, (60.0 * edge).round() as u32);
                    }
                    if (x - badge_center).pow(2) + (y - mid).pow(2) <= (badge / 2 + 2).pow(2) {
                        blend(&mut pixel, message.accent, 47);
                    }
                }
                if let Some(dot) = message.dot {
                    if (x - dot_x).pow(2) + (y - mid).pow(2) <= dot_radius.pow(2) {
                        blend(&mut pixel, dot, 240);
                    }
                }
                if let Some(steps) = message.steps {
                    if (y - mid).abs() <= gap / 2 {
                        for step in 0..4 {
                            let left =
                                size.cx - padding - 4 * step_w - 3 * gap + step * (step_w + gap);
                            if (left..left + step_w).contains(&x) {
                                blend(
                                    &mut pixel,
                                    if step < steps {
                                        message.accent
                                    } else {
                                        0xffffff
                                    },
                                    if step < steps { 235 } else { 65 },
                                );
                            }
                        }
                    }
                }
                if x >= text_bounds.left && y > 0 {
                    blend(&mut pixel, 0, u32::from(mask[i - size.cx as usize]) / 2);
                }
                blend(&mut pixel, 0xffffff, u32::from(mask[i]));
                if (icon_left..icon_left + icon_side).contains(&x)
                    && (icon_top..icon_top + icon_side).contains(&y)
                {
                    let rgba = sample_icon(
                        message.icon,
                        icon_side as usize,
                        (x - icon_left) as usize,
                        (y - icon_top) as usize,
                    );
                    let color =
                        u32::from(rgba[0]) | (u32::from(rgba[1]) << 8) | (u32::from(rgba[2]) << 16);
                    blend(&mut pixel, color, u32::from(rgba[3]));
                }
                raw[i] = pixel;
            }
        }
    }
}
fn sample_icon(rgba: &[u8; ICON_SIDE * ICON_SIDE * 4], side: usize, x: usize, y: usize) -> [u8; 4] {
    if side == 0 || x >= side || y >= side {
        return [0; 4];
    }
    let mut sums = [0.0f64; 4];
    let mut weight_sum = 0.0;
    let mut add = |sx: usize, sy: usize, weight: f64| {
        let offset = (sy * ICON_SIDE + sx) * 4;
        let alpha = f64::from(rgba[offset + 3]);
        for c in 0..3 {
            sums[c] += f64::from(rgba[offset + c]) * alpha * weight;
        }
        sums[3] += alpha * weight;
        weight_sum += weight;
    };
    if side <= ICON_SIDE {
        // Integrate the exact source-pixel overlap of each destination footprint.
        let scale = ICON_SIDE as f64 / side as f64;
        let (left, top) = (x as f64 * scale, y as f64 * scale);
        let (right, bottom) = (
            ((x + 1) as f64 * scale).min(ICON_SIDE as f64),
            ((y + 1) as f64 * scale).min(ICON_SIDE as f64),
        );
        for sy in top.floor() as usize..(bottom.ceil() as usize).min(ICON_SIDE) {
            let wy = (bottom.min((sy + 1) as f64) - top.max(sy as f64)).max(0.0);
            for sx in left.floor() as usize..(right.ceil() as usize).min(ICON_SIDE) {
                let wx = (right.min((sx + 1) as f64) - left.max(sx as f64)).max(0.0);
                add(sx, sy, wx * wy);
            }
        }
    } else {
        // Align pixel centers and extend the edge pixel, never transparent black.
        let scale = ICON_SIDE as f64 / side as f64;
        let sx = ((x as f64 + 0.5) * scale - 0.5).clamp(0.0, (ICON_SIDE - 1) as f64);
        let sy = ((y as f64 + 0.5) * scale - 0.5).clamp(0.0, (ICON_SIDE - 1) as f64);
        let (x0, y0) = (sx.floor() as usize, sy.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(ICON_SIDE - 1), (y0 + 1).min(ICON_SIDE - 1));
        let (fx, fy) = (sx - x0 as f64, sy - y0 as f64);
        add(x0, y0, (1.0 - fx) * (1.0 - fy));
        add(x1, y0, fx * (1.0 - fy));
        add(x0, y1, (1.0 - fx) * fy);
        add(x1, y1, fx * fy);
    }
    let alpha = (sums[3] / weight_sum).round().clamp(0.0, 255.0) as u8;
    if alpha == 0 {
        return [0; 4];
    }
    [
        (sums[0] / sums[3]).round().clamp(0.0, 255.0) as u8,
        (sums[1] / sums[3]).round().clamp(0.0, 255.0) as u8,
        (sums[2] / sums[3]).round().clamp(0.0, 255.0) as u8,
        alpha,
    ]
}

// The input colors are COLORREFs; the 32-bit DIB is BGRA with premultiplied channels.
fn blend(pixel: &mut u32, color: u32, alpha: u32) {
    if alpha == 0 {
        return;
    }
    let old = *pixel;
    let mix = |source_shift: u32, dest_shift: u32| -> u32 {
        (((color >> source_shift) & 255u32) * alpha
            + ((old >> dest_shift) & 255u32) * (255 - alpha)
            + 127)
            / 255
    };
    let out_alpha = alpha + ((old >> 24) * (255 - alpha) + 127) / 255;
    *pixel = out_alpha << 24 | mix(0, 16) << 16 | mix(8, 8) << 8 | mix(16, 0);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_embedded_icons_match_sha256_manifest() {
        use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
        let entries: [(&str, Icon); 26] = [
            ("awake-off.rgba", icon!("awake-off")),
            ("awake.rgba", icon!("awake")),
            ("bluetooth-off.rgba", icon!("bluetooth-off")),
            ("bluetooth.rgba", icon!("bluetooth")),
            ("camera-off.rgba", icon!("camera-off")),
            ("camera.rgba", icon!("camera")),
            ("caps-off.rgba", icon!("caps-off")),
            ("caps.rgba", icon!("caps")),
            ("display.rgba", icon!("display")),
            ("fan-off.rgba", icon!("fan-off")),
            ("fan.rgba", icon!("fan")),
            ("fn-lock-off.rgba", icon!("fn-lock-off")),
            ("fn-lock.rgba", icon!("fn-lock")),
            ("info.rgba", icon!("info")),
            ("mic-off.rgba", icon!("mic-off")),
            ("mic.rgba", icon!("mic")),
            ("mode-balanced.rgba", icon!("mode-balanced")),
            ("mode-custom.rgba", icon!("mode-custom")),
            ("mode-office.rgba", icon!("mode-office")),
            ("mode-performance.rgba", icon!("mode-performance")),
            ("touchpad-off.rgba", icon!("touchpad-off")),
            ("touchpad.rgba", icon!("touchpad")),
            ("wifi-off.rgba", icon!("wifi-off")),
            ("wifi.rgba", icon!("wifi")),
            ("win-lock-off.rgba", icon!("win-lock-off")),
            ("win-lock.rgba", icon!("win-lock")),
        ];
        let mut manifest = String::new();
        for (name, bytes) in entries {
            assert_eq!(bytes.len(), 9216);
            let mut hash = [0u8; 32];
            unsafe {
                BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, bytes, &mut hash)
                    .ok()
                    .unwrap();
            }
            let digest: String = hash.iter().map(|v| format!("{v:02x}")).collect();
            manifest.push_str(&format!("{digest}  {name}\n"));
        }
        assert_eq!(
            manifest,
            include_str!("../../assets/OSD.sha256").replace("\r\n", "\n")
        );
    }
    #[test]
    fn icon_area_and_bilinear_resampling_and_event_colors() {
        let source = icon!("caps");
        for i in [0, 5, 20, 47] {
            assert_eq!(
                sample_icon(source, 48, i, i),
                source[(i * 48 + i) * 4..(i * 48 + i) * 4 + 4]
            );
        }
        for side in [18, 76] {
            assert!((0..side).any(|y| (0..side).any(|x| sample_icon(source, side, x, y)[3] > 0)));
        }
        let caps = Message::feature("caps_lock", true);
        assert_eq!(caps.icon, source);
        assert_eq!(caps.dot, Some(0x81B910));
        assert_eq!(Message::feature("mic", false).dot, Some(0x5E3FF4));
        for (i, icon) in [
            icon!("mode-office"),
            icon!("mode-balanced"),
            icon!("mode-performance"),
            icon!("mode-custom"),
        ]
        .into_iter()
        .enumerate()
        {
            let v = Message::mode(i as u8 + 1);
            assert_eq!(v.icon, icon);
            assert_eq!(v.dot, None);
        }
    }
}
