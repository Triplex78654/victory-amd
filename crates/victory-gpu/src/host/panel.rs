//! Diagnostics: the run's numbers on the picture (`VICTORY_PANEL=1`; off by
//! default; F3 shows and hides it while our window has the focus): a sleek
//! dark HUD in the upper left corner with large coloured FPS, live frame-time
//! graph, GPU/VRAM/RAM stats and per-core CPU bars, so that a screenshot
//! carries them. Made again twice a second from the counters of the frame-rate
//! line, memory and textures; a frame itself only copies the box out of a
//! buffer in the card's memory onto the swap chain's buffer.

use std::collections::VecDeque;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_F3};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

use super::{Host, HostList, transition};

/// How often the overlay redraws its buffer.
const EVERY: Duration = Duration::from_millis(250);

/// Base 5x7 glyph bitmap size.
const GLYPH: (u32, u32) = (5, 7);

/// Logical canvas dimensions (1x at <=1600p, 2x at 4K).
const BASE_W: u32 = 330;
const BASE_H: u32 = 556;

/// Logical dimensions of the automatic shader-compilation banner.
const BANNER_W: u32 = 480;
const BANNER_H: u32 = 56;

/// How many recent frames the live frame-time graph keeps.
const HISTORY: usize = 172;

/// The texts are put into one of these in turn: the card reads the others,
/// at most a second old.
const UPLOADS: usize = 4;

// Palette (sRGB 0..255).
const BG: [u8; 3] = [14, 14, 16];
/// Monitoring-overlay text colours: names, values, FPS label.
const CYAN: [u8; 3] = [120, 220, 230];
const ORANGE_T: [u8; 3] = [245, 140, 50];
const PINK: [u8; 3] = [240, 90, 160];
const BAR_BG: [u8; 3] = [38, 38, 42];
const WHITE: [u8; 3] = [236, 236, 238];
const MUTED: [u8; 3] = [150, 150, 156];
/// Red marks what needs a look (good values are cyan); slower frames darker red.
const YELLOW: [u8; 3] = [196, 62, 66];
const ORANGE: [u8; 3] = [140, 46, 50];

fn asked() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("VICTORY_PANEL"))
}

/// Whether it is shown now.
fn shown() -> &'static AtomicBool {
    static SHOWN: OnceLock<AtomicBool> = OnceLock::new();
    SHOWN.get_or_init(|| AtomicBool::new(asked()))
}

/// F3 was pressed since the last call, with one of our windows in front.
fn pressed() -> bool {
    static DOWN: AtomicBool = AtomicBool::new(false);
    // SAFETY: a plain query.
    let down = unsafe { GetAsyncKeyState(i32::from(VK_F3)) } < 0;
    if DOWN.swap(down, Ordering::Relaxed) || !down {
        return false;
    }
    let mut process = 0;
    // SAFETY: plain queries; room for the answer.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut process) };
    process == std::process::id()
}

/// Seven rows of five dots, the leftmost the highest bit.
#[rustfmt::skip]
const fn glyph(c: u8) -> [u8; 7] {
    match c {
        b'0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        b'1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        b'2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
        b'3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        b'4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        b'5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        b'6' => [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
        b'7' => [0b11111, 0b00001, 0b00010, 0b00010, 0b00100, 0b00100, 0b00100],
        b'8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        b'9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
        b'A' => [0b00100, 0b01010, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001],
        b'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        b'C' => [0b01111, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b01111],
        b'D' => [0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110],
        b'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        b'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        b'G' => [0b01111, 0b10000, 0b10000, 0b10011, 0b10001, 0b10001, 0b01111],
        b'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        b'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        b'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b00010, 0b10010, 0b01100],
        b'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        b'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        b'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        b'N' => [0b10001, 0b11001, 0b11001, 0b10101, 0b10011, 0b10011, 0b10001],
        b'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        b'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        b'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        b'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        b'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        b'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        b'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        b'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        b'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001],
        b'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        b'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        b'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        b'.' => [0, 0, 0, 0, 0, 0b01100, 0b01100],
        b'/' => [0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000],
        b'-' => [0, 0, 0, 0b11111, 0, 0, 0],
        b'>' => [0b10000, 0b01000, 0b00100, 0b00010, 0b00100, 0b01000, 0b10000],
        b'|' => [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        b'%' => [0b11001, 0b11010, 0b00010, 0b00100, 0b01000, 0b01011, 0b10011],
        b':' => [0, 0b00100, 0b00100, 0, 0b00100, 0b00100, 0],
        b' ' => [0; 7],
        _ => [0b11111, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11111],
    }
}

/// Corner where the HUD box is copied (`VICTORY_PANEL_POS=top-right|top-left|bottom-right|bottom-left`).
/// Defaults to `top-right` so the overlay never obscures top-left quest objectives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Corner {
    TopRight,
    TopLeft,
    BottomRight,
    BottomLeft,
}

fn corner() -> Corner {
    static CORNER: OnceLock<Corner> = OnceLock::new();
    *CORNER.get_or_init(|| {
        let v = std::env::var("VICTORY_PANEL_POS").unwrap_or_default();
        match v.trim().to_ascii_lowercase().as_str() {
            "top-right" | "tr" | "right" => Corner::TopRight,
            "bottom-right" | "br" => Corner::BottomRight,
            "bottom-left" | "bl" => Corner::BottomLeft,
            _ => Corner::TopLeft,
        }
    })
}

fn panel_origin(corner: Corner, screen: (u32, u32), box_size: (u32, u32)) -> (u32, u32) {
    let w = box_size.0.min(screen.0);
    let h = box_size.1.min(screen.1);
    match corner {
        Corner::TopLeft => (0, 0),
        Corner::TopRight => (screen.0.saturating_sub(w), 0),
        Corner::BottomLeft => (0, screen.1.saturating_sub(h)),
        Corner::BottomRight => (screen.0.saturating_sub(w), screen.1.saturating_sub(h)),
    }
}

/// The box's size in pixels.
const fn size(scale: u32) -> (u32, u32) {
    (BASE_W * scale, BASE_H * scale)
}

/// Integer scale for the swap-chain height: 1x up to 1440p, 2x at 4K.
fn scale(height: u32) -> u32 {
    if height >= 1800 { 2 } else { 1 }
}

/// Bytes per pixel for a supported swap-chain format.
fn bpp(format: DXGI_FORMAT) -> Option<usize> {
    match format {
        DXGI_FORMAT_R8G8B8A8_UNORM | DXGI_FORMAT_B8G8R8A8_UNORM | DXGI_FORMAT_R10G10B10A2_UNORM => Some(4),
        DXGI_FORMAT_R16G16B16A16_FLOAT => Some(8),
        _ => None,
    }
}

/// IEEE 754 binary16 encoding for a non-negative float in `[0, 1]`.
fn f32_to_f16(v: f32) -> u16 {
    let bits = v.to_bits();
    let exp = ((bits >> 23) & 0xff) as i32 - 127;
    let mant = bits & 0x7f_ffff;
    if exp < -14 {
        return 0;
    }
    let h_exp = ((exp + 15).clamp(0, 31) as u16) << 10;
    let h_mant = (mant >> 13) as u16;
    h_exp | h_mant
}

/// Encodes an RGB colour into `dst` (length == `bpp(format)`).
fn encode(format: DXGI_FORMAT, [r, g, b]: [u8; 3], dst: &mut [u8]) {
    match format {
        DXGI_FORMAT_R8G8B8A8_UNORM => dst[..4].copy_from_slice(&[r, g, b, 0xFF]),
        DXGI_FORMAT_B8G8R8A8_UNORM => dst[..4].copy_from_slice(&[b, g, r, 0xFF]),
        DXGI_FORMAT_R10G10B10A2_UNORM => {
            let r10 = (u32::from(r) * 1023 / 255) & 0x3FF;
            let g10 = (u32::from(g) * 1023 / 255) & 0x3FF;
            let b10 = (u32::from(b) * 1023 / 255) & 0x3FF;
            let word = r10 | (g10 << 10) | (b10 << 20) | (0x3 << 30);
            dst[..4].copy_from_slice(&word.to_le_bytes());
        }
        DXGI_FORMAT_R16G16B16A16_FLOAT => {
            let to_h = |c: u8| {
                let s = f32::from(c) / 255.0;
                // Linearize roughly for HDR/scRGB swap chains.
                f32_to_f16(s * s)
            };
            dst[0..2].copy_from_slice(&to_h(r).to_le_bytes());
            dst[2..4].copy_from_slice(&to_h(g).to_le_bytes());
            dst[4..6].copy_from_slice(&to_h(b).to_le_bytes());
            dst[6..8].copy_from_slice(&0x3C00u16.to_le_bytes());
        }
        _ => {}
    }
}

/// A smooth font drawn once by Windows (antialiased grey, no ClearType
/// colour fringes): per printable ASCII character its advance and a
/// `cell` x `h` coverage picture; `cap_top` is the first row of a capital.
struct Font {
    cell: u32,
    h: u32,
    cap_top: u32,
    glyphs: Vec<(u32, Vec<u8>)>,
}

impl Font {
    fn glyph(&self, ch: u8) -> Option<(u32, &[u8])> {
        let (advance, cover) = self.glyphs.get(usize::from(ch.checked_sub(b' ')?))?;
        Some((*advance, cover))
    }

    fn width(&self, text: &str) -> u32 {
        text.bytes().filter_map(|ch| self.glyph(ch)).map(|(a, _)| a).sum()
    }

    /// `height` pixels from ascent to descent; `None` if Windows will not draw it.
    fn new(face: &str, height: i32, weight: i32) -> Option<Font> {
        use windows::Win32::Foundation::SIZE;
        use windows::Win32::Graphics::Gdi::*;
        use windows::core::PCWSTR;
        let face: Vec<u16> = face.encode_utf16().chain([0]).collect();
        let cell = height as u32 * 2;
        let h = height as u32 + 2;
        // SAFETY: plain GDI calls on objects made and freed here; the DIB's
        // bits are read only after GdiFlush, within its size.
        unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                return None;
            }
            let mut info = BITMAPINFO::default();
            info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = cell as i32;
            info.bmiHeader.biHeight = -(h as i32);
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            let mut bits = std::ptr::null_mut();
            let Ok(bitmap) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) else {
                let _ = DeleteDC(dc);
                return None;
            };
            let font = CreateFontW(
                -height, 0, 0, 0, weight, 0, 0, 0,
                DEFAULT_CHARSET, OUT_TT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY,
                0, PCWSTR(face.as_ptr()),
            );
            let old_bitmap = SelectObject(dc, bitmap.into());
            let old_font = SelectObject(dc, font.into());
            SetTextColor(dc, windows::Win32::Foundation::COLORREF(0x00FF_FFFF));
            SetBkMode(dc, TRANSPARENT);
            let pixels = std::slice::from_raw_parts_mut(bits.cast::<u32>(), (cell * h) as usize);
            let mut glyphs = Vec::with_capacity(95);
            for ch in b' '..=b'~' {
                pixels.fill(0);
                let text = [u16::from(ch)];
                let _ = TextOutW(dc, 0, 0, &text);
                let mut size = SIZE::default();
                let _ = GetTextExtentPoint32W(dc, &text, &mut size);
                let _ = GdiFlush();
                glyphs.push((size.cx.max(0) as u32, pixels.iter().map(|p| (p & 0xFF) as u8).collect::<Vec<u8>>()));
            }
            SelectObject(dc, old_font);
            SelectObject(dc, old_bitmap);
            let _ = DeleteObject(font.into());
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(dc);
            let (_, capital) = &glyphs[usize::from(b'H' - b' ')];
            let cap_top = (0..h).find(|&r| capital[(r * cell) as usize..((r + 1) * cell) as usize].iter().any(|&a| a > 64))?;
            Some(Font { cell, h, cap_top, glyphs })
        }
    }
}

/// The panel's smooth font for dot size `px` (2: the rows, 1: small type),
/// or `None` to keep the dot font.
fn smooth(px: u32) -> Option<&'static Font> {
    static FONTS: OnceLock<[Option<Font>; 2]> = OnceLock::new();
    // A rounded, slightly narrow sans every Windows 10 and 11 has.
    let fonts = FONTS.get_or_init(|| [Font::new("Bahnschrift", 12, 400), Font::new("Bahnschrift", 17, 600)]);
    fonts.get(usize::from(px >= 2))?.as_ref()
}

/// How wide `text` is drawn at dot size `px`.
fn text_width(px: u32, text: &str) -> u32 {
    smooth(px).map_or(text.len() as u32 * (GLYPH.0 + 1) * px, |f| f.width(text))
}

/// Simple RGB software canvas in logical coordinates (`BASE_W x BASE_H`).
struct Canvas {
    w: usize,
    h: usize,
    rgb: Vec<[u8; 3]>,
}

impl Canvas {
    fn new(w: u32, h: u32, fill: [u8; 3]) -> Canvas {
        Canvas { w: w as usize, h: h as usize, rgb: vec![fill; (w * h) as usize] }
    }

    fn rect(&mut self, x: u32, y: u32, w: u32, h: u32, color: [u8; 3]) {
        let x1 = (x + w).min(self.w as u32) as usize;
        let y1 = (y + h).min(self.h as u32) as usize;
        for yy in (y as usize).min(y1)..y1 {
            self.rgb[yy * self.w + (x as usize).min(x1)..yy * self.w + x1].fill(color);
        }
    }

    fn border(&mut self, x: u32, y: u32, w: u32, h: u32, color: [u8; 3]) {
        if w == 0 || h == 0 {
            return;
        }
        self.rect(x, y, w, 1, color);
        self.rect(x, y + h - 1, w, 1, color);
        self.rect(x, y, 1, h, color);
        self.rect(x + w - 1, y, 1, h, color);
    }

    /// Draws `text` with its top at `y`: `px` 2 the rows' size, 1 the small
    /// one. Returns the ending `x` coordinate.
    fn text(&mut self, x: u32, y: u32, px: u32, color: [u8; 3], text: &str) -> u32 {
        match smooth(px) {
            Some(font) => self.smooth_text(font, x, y, color, text),
            None => self.dot_text(x, y, px, color, text),
        }
    }

    fn smooth_text(&mut self, font: &Font, mut x: u32, y: u32, color: [u8; 3], text: &str) -> u32 {
        for ch in text.bytes() {
            let Some((advance, cover)) = font.glyph(ch) else { continue };
            for row in 0..font.h {
                let Some(yy) = (y + row).checked_sub(font.cap_top).filter(|&v| (v as usize) < self.h) else { continue };
                for col in 0..font.cell {
                    let a = u32::from(cover[(row * font.cell + col) as usize]);
                    let xx = (x + col) as usize;
                    if a == 0 || xx >= self.w {
                        continue;
                    }
                    let px = &mut self.rgb[yy as usize * self.w + xx];
                    for i in 0..3 {
                        px[i] = ((u32::from(px[i]) * (255 - a) + u32::from(color[i]) * a) / 255) as u8;
                    }
                }
            }
            x += advance;
        }
        x
    }

    /// The 5x7 dot font, `px` pixels to a dot (`2` => 10x14).
    fn dot_text(&mut self, mut x: u32, y: u32, px: u32, color: [u8; 3], text: &str) -> u32 {
        let step = (GLYPH.0 + 1) * px;
        for ch in text.bytes() {
            let bits = glyph(ch.to_ascii_uppercase());
            for (row, &mask) in bits.iter().enumerate() {
                if mask == 0 {
                    continue;
                }
                for col in 0..GLYPH.0 {
                    if (mask >> (GLYPH.0 - 1 - col)) & 1 != 0 {
                        self.rect(x + col * px, y + row as u32 * px, px, px, color);
                    }
                }
            }
            x += step;
        }
        x
    }

    /// Packs the logical canvas scaled by `scale` into swap-chain bytes.
    fn pack(&self, scale: u32, format: DXGI_FORMAT, pitch: usize) -> Vec<u8> {
        let bytes = bpp(format).unwrap_or(4);
        let s = scale as usize;
        let out_h = self.h * s;
        let mut out = vec![0u8; pitch * out_h];
        let mut enc = [0u8; 8];
        for y in 0..self.h {
            let top = (y * s) * pitch;
            for x in 0..self.w {
                encode(format, self.rgb[y * self.w + x], &mut enc[..bytes]);
                for i in 0..s {
                    let at = top + (x * s + i) * bytes;
                    out[at..at + bytes].copy_from_slice(&enc[..bytes]);
                }
            }
            for i in 1..s {
                out.copy_within(top..top + pitch, top + i * pitch);
            }
        }
        out
    }
}

/// Private committed bytes of the current process.
fn process_private_bytes() -> u64 {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut c = PROCESS_MEMORY_COUNTERS {
        cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    // SAFETY: our own process and a sized structure.
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
    c.PagefileUsage as u64
}

/// CPU brand name from CPUID (`0x80000002..=0x80000004`), trimmed.
fn cpu_name() -> &'static str {
    static NAME: OnceLock<String> = OnceLock::new();
    NAME.get_or_init(|| {
        #[cfg(target_arch = "x86_64")]
        {
            let mut raw = [0u8; 48];
            for (i, leaf) in (0x8000_0002u32..=0x8000_0004).enumerate() {
                let r = std::arch::x86_64::__cpuid(leaf);
                raw[i * 16..i * 16 + 4].copy_from_slice(&r.eax.to_le_bytes());
                raw[i * 16 + 4..i * 16 + 8].copy_from_slice(&r.ebx.to_le_bytes());
                raw[i * 16 + 8..i * 16 + 12].copy_from_slice(&r.ecx.to_le_bytes());
                raw[i * 16 + 12..i * 16 + 16].copy_from_slice(&r.edx.to_le_bytes());
            }
            let s = String::from_utf8_lossy(&raw);
            let clean = s
                .trim_matches(|c: char| c == '\0' || c.is_whitespace())
                .replace("8-Core Processor", "")
                .replace("16-Core Processor", "")
                .replace("12-Core Processor", "")
                .replace("6-Core Processor", "")
                .replace("Processor", "");
            clean.split_whitespace().collect::<Vec<_>>().join(" ")
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            "CPU".to_owned()
        }
    })
}

/// Name and dedicated capacity of the adapter used for this sample.
fn gpu_info(host: &Host) -> (String, Option<u64>) {
    let Some(adapter) = host.adapter.as_ref() else {
        return ("GPU".to_owned(), None);
    };
    // SAFETY: plain DXGI descriptor query.
    let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
        return ("GPU".to_owned(), None);
    };
    let end = desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len());
    let name = String::from_utf16_lossy(&desc.Description[..end]).trim().to_owned();
    (if name.is_empty() { "GPU".to_owned() } else { name }, Some(desc.DedicatedVideoMemory as u64))
}

/// System RAM: `(used_phys, total_phys, used_commit, total_commit)` in bytes.
fn system_memory() -> (u64, u64, u64, u64) {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: plain sized query.
    let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut m) } == 0 {
        return (0, 0, 0, 0);
    }
    (
        m.ullTotalPhys.saturating_sub(m.ullAvailPhys),
        m.ullTotalPhys,
        m.ullTotalPageFile.saturating_sub(m.ullAvailPageFile),
        m.ullTotalPageFile,
    )
}

/// The PC's memory as `32GB DDR5-6000`: installed size, the modules' type and
/// the speed they run at, as Task Manager shows it (SMBIOS memory devices: the
/// configured speed, else the rated one). What is not known is left out.
fn ram_name() -> &'static str {
    use windows_sys::Win32::System::SystemInformation::{GetPhysicallyInstalledSystemMemory, GetSystemFirmwareTable};
    static NAME: OnceLock<String> = OnceLock::new();
    NAME.get_or_init(|| {
        let mut kb = 0u64;
        // SAFETY: a plain query into our variable.
        let gb = if unsafe { GetPhysicallyInstalledSystemMemory(&mut kb) } != 0 { (kb as f64 / 1_048_576.0).round() as u64 } else { 0 };
        const RSMB: u32 = 0x5253_4D42;
        // SAFETY: a size query, then the table into a buffer of that size.
        let size = unsafe { GetSystemFirmwareTable(RSMB, 0, std::ptr::null_mut(), 0) };
        let mut raw = vec![0u8; size as usize];
        let got = if size > 8 { unsafe { GetSystemFirmwareTable(RSMB, 0, raw.as_mut_ptr(), size) } } else { 0 };
        // The table follows an 8-byte header (`RawSMBIOSData`).
        let (kind, speed) = if got > 8 { memory_from_smbios(&raw[8..got.min(size) as usize]) } else { (None, 0) };
        let size = if gb > 0 { format!("{gb}GB") } else { String::new() };
        let text = match (kind, speed) {
            (Some(k), 1..) => format!("{size} {k}-{speed}"),
            (Some(k), 0) => format!("{size} {k}"),
            (None, 1..) => format!("{size} RAM {speed}MT/S"),
            (None, 0) => format!("{size} RAM"),
        };
        text.trim().to_owned()
    })
}

/// The memory devices (SMBIOS type 17) of a raw SMBIOS table: their type's
/// name and the highest speed in MT/s (configured where given, else rated).
fn memory_from_smbios(table: &[u8]) -> (Option<&'static str>, u32) {
    let (mut kind, mut speed) = (None, 0u32);
    let mut at = 0usize;
    while at + 4 <= table.len() {
        let (ty, len) = (table[at], usize::from(table[at + 1]));
        if len < 4 || at + len > table.len() {
            break;
        }
        let f = &table[at..at + len];
        let word = |o: usize| f.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
        let dword = |o: usize| f.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        // Speed fields: 0 unknown, 0xFFFF the extended dword instead.
        let mts = |o: usize, ext: usize| match word(o) {
            Some(0xFFFF) => dword(ext).unwrap_or(0),
            Some(v) => u32::from(v),
            None => 0,
        };
        if ty == 17 && word(0x0C).is_some_and(|size| size != 0) {
            kind = kind.or(match f.get(0x12) {
                Some(0x18) => Some("DDR3"),
                Some(0x1A) => Some("DDR4"),
                Some(0x1D) => Some("LPDDR3"),
                Some(0x1E) => Some("LPDDR4"),
                Some(0x22) => Some("DDR5"),
                Some(0x23) => Some("LPDDR5"),
                _ => None,
            });
            let configured = mts(0x20, 0x58);
            speed = speed.max(if configured > 0 { configured } else { mts(0x15, 0x54) });
        }
        if ty == 127 {
            break;
        }
        // The structure's strings follow it, ended by two zero bytes.
        let mut end = at + len;
        while end + 1 < table.len() && (table[end], table[end + 1]) != (0, 0) {
            end += 1;
        }
        at = end + 2;
    }
    (kind, speed)
}

/// Per-logical-CPU utilization tracker via `NtQuerySystemInformation(8)`.
#[derive(Default)]
struct CpuMeter {
    prev: Vec<(i64, i64)>,
    total_pct: f32,
    cores_pct: Vec<f32>,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SysProcPerfInfo {
    idle: i64,
    kernel: i64,
    user: i64,
    dpc: i64,
    interrupt: i64,
    interrupt_count: u32,
    _pad: u32,
}

impl CpuMeter {
    fn sample(&mut self) {
        use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
        type NtQuery = unsafe extern "system" fn(u32, *mut u8, u32, *mut u32) -> i32;
        static FN: OnceLock<Option<NtQuery>> = OnceLock::new();
        let query = *FN.get_or_init(|| {
            // SAFETY: querying ntdll export by name.
            unsafe {
                let ntdll = GetModuleHandleA(c"ntdll.dll".as_ptr().cast());
                if ntdll.is_null() {
                    return None;
                }
                let p = GetProcAddress(ntdll, c"NtQuerySystemInformation".as_ptr().cast())?;
                Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, NtQuery>(p))
            }
        });
        let Some(query) = query else { return };
        let n = std::thread::available_parallelism().map_or(8, |n| n.get()).min(64);
        let mut buf = vec![SysProcPerfInfo::default(); n];
        let mut ret = 0u32;
        // SystemProcessorPerformanceInformation = 8.
        // SAFETY: querying SystemProcessorPerformanceInformation into sized buffer.
        let status = unsafe {
            query(8, buf.as_mut_ptr().cast(), (buf.len() * size_of::<SysProcPerfInfo>()) as u32, &mut ret)
        };
        if status < 0 {
            return;
        }
        let count = (ret as usize / size_of::<SysProcPerfInfo>()).min(buf.len());
        if count == 0 {
            return;
        }
        let now: Vec<(i64, i64)> = buf[..count].iter().map(|p| (p.idle, p.kernel + p.user)).collect();
        if self.prev.len() == count {
            self.cores_pct.clear();
            let mut sum = 0.0f32;
            for (&(pi, pt), &(ni, nt)) in self.prev.iter().zip(&now) {
                let busy = busy_pct((pi, pt), (ni, nt));
                self.cores_pct.push(busy);
                sum += busy;
            }
            self.total_pct = sum / count as f32;
        }
        self.prev = now;
    }
}

/// The counters read for it. They grow, and go back to 0 with the frame-rate
/// line (right behind a look of ours).
#[derive(Clone, Copy, Default)]
struct Counters([u64; COUNTERS]);

const COUNTERS: usize = 11;

impl Counters {
    fn now() -> Counters {
        use super::{CARD_CLOCK_US, COPY_BACK, PREPARING};
        let get = |a: &std::sync::atomic::AtomicU64| a.load(Ordering::Relaxed);
        #[cfg(feature = "diagnostics")]
        let record_ns = crate::copystat::peek(crate::copystat::C::RecordNs);
        #[cfg(not(feature = "diagnostics"))]
        let record_ns = 0;
        Counters([
            super::worked(),
            get(&CARD_CLOCK_US[0]),
            get(&CARD_CLOCK_US[1]),
            get(&CARD_CLOCK_US[2]),
            get(&PREPARING[3]),
            get(&COPY_BACK[0]),
            get(&COPY_BACK[1]),
            get(&crate::shadow::CARD_STATS[0]),
            crate::draw::dropped_now(),
            record_ns,
            crate::draw::drawn(),
        ])
    }

    /// What came since `before`, per frame.
    fn since(self, before: Counters, frames: f64) -> [f64; COUNTERS] {
        let mut out = [0.0; COUNTERS];
        for (i, out) in out.iter_mut().enumerate() {
            let (was, is) = (before.0[i], self.0[i]);
            *out = if is >= was { is - was } else { is } as f64 / frames;
        }
        out
    }
}

/// Snapshot of data rendered onto the HUD canvas.
// Not every field is drawn (the snapshot is the overlay's data, the paint picks).
#[allow(dead_code)]
struct Snapshot {
    fps: f64,
    fg_mode: u8,
    fg_enabled: bool,
    fg_out_fps: Option<f64>,
    /// Frame generation loaded (3, 4 ML), 0 none.
    fg_loaded: u8,
    /// The PC upscaler (FSR major version, 0 none) and its last upscale.
    fsr_version: u8,
    render_size: [u32; 2],
    output_size: [u32; 2],
    frame_ms: f64,
    gpu_ms: f64,
    gpu_pct: u32,
    submit_ms: f64,
    low1_fps: f64,
    max_ms: f64,
    draws: u64,
    dropped: u64,
    width: u32,
    height: u32,
    gpu_name: String,
    // Byte counts. A failed query is distinct from a measured zero.
    vram_local: Option<(u64, u64)>, // process usage, OS budget
    vram_dedicated: Option<u64>,    // adapter capacity
    vram_shared: Option<u64>,       // process non-local usage
    vram_rt_gb: f64,
    vram_tex_gb: f64,
    vram_buf_gb: f64,
    vram_bvh_gb: f64,
    vram_other: Option<u64>,
    cpu_name: String,
    ram_name: String,
    cpu_pct: f32,
    cores_pct: Vec<f32>,
    proc_ram_gb: f64,
    sys_ram_used_gb: f64,
    sys_ram_total_gb: f64,
    sys_commit_gb: f64,
    history_ms: Vec<f32>,
    /// Textures picked by index waiting for room on the card.
    tex_waiting: u64,
    /// The title patches asked for at start (`VICTORY_ENGINE_STATUS_*`): applied, asked.
    /// Recent fps/60, CPU, RAM and VRAM/budget shares, one per text, oldest first.
    trend: Vec<[f32; 4]>,
    engine: (u32, u32),
}

/// How many of the engine patches asked for were applied (`crate`
/// `victory_loader::engine` notes each as `VICTORY_ENGINE_STATUS_<name>=Done|Differs|Failed`
/// before the title runs, so this is read once).
fn engine_status() -> (u32, u32) {
    static STATUS: OnceLock<(u32, u32)> = OnceLock::new();
    *STATUS.get_or_init(|| {
        std::env::vars()
            .filter(|(k, _)| k.starts_with("VICTORY_ENGINE_STATUS_"))
            .fold((0, 0), |(done, all), (_, v)| (done + u32::from(v == "Done"), all + 1))
    })
}

fn gib(bytes: u64) -> f64 {
    bytes as f64 / (1u64 << 30) as f64
}

fn display_gib(bytes: Option<u64>) -> String {
    bytes.map_or_else(|| "N/A".to_owned(), |n| format!("{:.1}", gib(n)))
}





fn trunc(s: &str, max: usize) -> String {
    if s.len() <= max { s.to_owned() } else { s[..max].to_owned() }
}

/// A processor's or card's full model name without the decorations that only
/// take room: `(R)`, `(TM)`, `CPU @ 2.90GHz`, `8-Core Processor`, `w/ Radeon
/// Graphics`, extra spaces. `AMD Ryzen 7 9800X3D 8-Core Processor` ->
/// `AMD RYZEN 7 9800X3D`; `Intel(R) Core(TM) i5-10400F CPU @ 2.90GHz` ->
/// `INTEL CORE I5-10400F`.
fn short_name(name: &str) -> String {
    let mut n = name.replace("(R)", "").replace("(r)", "").replace("(TM)", "").replace("(tm)", "");
    for cut in [" CPU @", " @ ", " with Radeon", " w/ Radeon", " Processor"] {
        if let Some(i) = n.find(cut) {
            n.truncate(i);
        }
    }
    let words: Vec<&str> = n.split_whitespace().filter(|w| !(w.ends_with("-Core") || w.ends_with("-core"))).collect();
    words.join(" ").to_ascii_uppercase()
}

/// Frame generation for the overlay: `FG4 ML 60FPS` while it doubles frames,
/// `FG3 WAITING` when loaded but not running yet, `FG OFF` otherwise.
fn fg_label(s: &Snapshot) -> (String, [u8; 3]) {
    match (s.fg_mode, s.fg_loaded, s.fg_out_fps) {
        (mode @ 1.., _, Some(out)) => (format!("FG{mode}{} {:.0}FPS", if mode >= 4 { " ML" } else { "" }, out.round()), PINK),
        (_, loaded @ 1.., _) => (format!("FG{loaded} WAITING"), MUTED),
        _ => ("FG OFF".to_owned(), MUTED),
    }
}

/// Resolution and upscaler for the overlay: `1920X1080>3840X2160` and
/// `FSR4 PERF`, or the output size alone and `NATIVE`.
fn upscale_labels(s: &Snapshot) -> (String, String) {
    let (version, render, output) = (s.fsr_version, s.render_size, s.output_size);
    if version == 0 || render[0] == 0 || output[0] == 0 {
        return (format!("{}X{}", s.width, s.height), "NATIVE".to_owned());
    }
    let ratio = f64::from(output[0]) / f64::from(render[0].max(1));
    let mode = match ratio {
        r if r >= 2.9 => "ULTRA PERF",
        r if r >= 1.95 => "PERF",
        r if r >= 1.65 => "BALANCED",
        r if r >= 1.45 => "QUALITY",
        r if r >= 1.05 => "CUSTOM",
        _ => "NATIVE AA",
    };
    (format!("{}X{}>{}X{}", render[0], render[1], output[0], output[1]), format!("FSR{version} {mode}"))
}

/// Paints the HUD as a tall column: a gradient strip on top, label on the
/// left and value on the right in sections (frame, runtime, memory, machine),
/// the hardware in small type, then the recent trends and per-core bars.
fn paint_hud(s: &Snapshot) -> Canvas {
    let mut c = Canvas::new(BASE_W, BASE_H, BG);
    let (left, right) = (10u32, BASE_W - 10);
    let width = text_width;
    // Top strip: pink to cyan.
    for x in 0..BASE_W {
        let t = x as f32 / (BASE_W - 1) as f32;
        let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * t) as u8;
        c.rect(x, 0, 1, 3, [mix(PINK[0], CYAN[0]), mix(PINK[1], CYAN[1]), mix(PINK[2], CYAN[2])]);
    }
    let mut y = 10u32;
    let row = |c: &mut Canvas, y: &mut u32, label: &str, value: &str, color: [u8; 3]| {
        c.text(left, *y, 2, WHITE, label);
        c.text(right.saturating_sub(width(2, value)), *y, 2, color, value);
        *y += 18;
    };
    let rule = |c: &mut Canvas, y: &mut u32| {
        c.rect(left, *y, right - left, 1, BAR_BG);
        *y += 6;
    };
    let alert = |bad: bool| if bad { YELLOW } else { CYAN };

    let shown_fps = s.fg_out_fps.unwrap_or(s.fps);
    row(&mut c, &mut y, "FPS", &format!("{shown_fps:.1}"), CYAN);
    row(&mut c, &mut y, "FRAME", &format!("{:.1} MS", s.frame_ms), WHITE);
    row(&mut c, &mut y, "1% LOW", &format!("{:.0} FPS", s.low1_fps), WHITE);
    row(&mut c, &mut y, "LONGEST", &format!("{:.0} MS", s.max_ms), alert(s.max_ms > 100.0));
    rule(&mut c, &mut y);

    // Where the frame goes: the submitting thread (the limit when the CPU is)
    // and the card's queue (busy time from its idle clock, not shader time).
    let share = s.submit_ms / s.frame_ms.max(0.001);
    row(&mut c, &mut y, "SUBMIT", &format!("{:.1} MS", s.submit_ms), alert(share > 0.6));
    row(&mut c, &mut y, "GPU QUEUE", &format!("{:.1} MS", s.gpu_ms), WHITE);
    row(&mut c, &mut y, "DRAWS", &format!("{}", s.draws), WHITE);
    // White: with ray tracing off its builder's steps are dropped on purpose (~300 a frame).
    row(&mut c, &mut y, "DROPPED", &format!("{}", s.dropped), WHITE);
    let hitches = s.history_ms.iter().filter(|&&ms| ms > 100.0).count();
    row(&mut c, &mut y, "HITCHES", &format!("{hitches}"), alert(hitches > 0));
    rule(&mut c, &mut y);

    let (res_text, up_text) = upscale_labels(s);
    row(&mut c, &mut y, "OUTPUT", &res_text, WHITE);
    row(&mut c, &mut y, "UPSCALER", &up_text, CYAN);
    let (fg_text, fg_color) = fg_label(s);
    row(&mut c, &mut y, "FRAME GEN", &fg_text, fg_color);
    if s.engine.1 > 0 {
        row(&mut c, &mut y, "ENGINE", &format!("{}/{} OK", s.engine.0, s.engine.1), alert(s.engine.0 != s.engine.1));
    }
    rule(&mut c, &mut y);

    row(&mut c, &mut y, "GAME RAM", &format!("{:.1} GB", s.proc_ram_gb), WHITE);
    let over = s.vram_local.is_some_and(|(used, budget)| budget > 0 && used > budget);
    let vram = s.vram_local.map_or_else(|| "N/A".to_owned(), |(u, b)| format!("{:.1}/{:.1} GB", gib(u), gib(b)));
    row(&mut c, &mut y, "VRAM", &vram, alert(over));
    row(&mut c, &mut y, "SHARED", &format!("{} GB", display_gib(s.vram_shared)), alert(s.vram_shared.is_some_and(|n| n > 1 << 30)));
    // Textures ready to go up now (most of the queue waits for the title to stream their memory in:
    // that is the title's pace, not ours). Red when more are due than a pass takes (4096).
    row(&mut c, &mut y, "TEX DUE", &format!("{}", s.tex_waiting), alert(s.tex_waiting > 4096));
    rule(&mut c, &mut y);

    row(&mut c, &mut y, "CPU PC", &format!("{:.0}%", s.cpu_pct), alert(s.cpu_pct > 90.0));
    row(&mut c, &mut y, "GPU BUSY", &format!("{}%", s.gpu_pct), WHITE);
    let free = (s.sys_ram_total_gb - s.sys_ram_used_gb).max(0.0);
    row(&mut c, &mut y, "FREE RAM", &format!("{free:.1}/{:.0} GB", s.sys_ram_total_gb), alert(free < 2.0));
    row(&mut c, &mut y, "COMMIT", &format!("{:.1} GB", s.sys_commit_gb), alert(s.sys_commit_gb > s.sys_ram_total_gb));
    rule(&mut c, &mut y);

    for line in [
        format!("CPU {}", short_name(&s.cpu_name)),
        format!("RAM {}", s.ram_name),
        format!("GPU {}", short_name(&s.gpu_name)),
    ] {
        c.text(left, y, 1, MUTED, &trunc(&line, 50));
        y += 10;
    }
    y += 4;

    // Trends, newest on the right: each a filled strip over its own height.
    let gx = left + 44;
    let gw = right - gx;
    for (i, (name, color)) in [("FPS/60", CYAN), ("CPU", PINK), ("RAM", ORANGE_T), ("VRAM", YELLOW)].into_iter().enumerate() {
        c.text(left, y + 3, 1, MUTED, name);
        c.rect(gx, y, gw, 12, BAR_BG);
        let n = s.trend.len();
        for x in 0..gw {
            if n == 0 {
                break;
            }
            let v = s.trend[(x as usize * n / gw as usize).min(n - 1)][i].clamp(0.0, 1.0);
            let h = (v * 12.0).round() as u32;
            c.rect(gx + x, y + 12 - h, 1, h, color);
        }
        y += 15;
    }

    // One bar per logical core, red past 90 %.
    c.text(left, y + 3, 1, MUTED, "CORES");
    let step = (gw / s.cores_pct.len().max(1) as u32).max(3);
    for (i, &pct) in s.cores_pct.iter().enumerate() {
        let x = gx + i as u32 * step;
        let h = ((pct / 100.0) * 12.0).round().clamp(1.0, 12.0) as u32;
        c.rect(x, y, step - 1, 12, BAR_BG);
        c.rect(x, y + 12 - h, step - 1, h, if pct > 90.0 { YELLOW } else { CYAN });
    }
    y += 16;

    // Frame times, 66.7 ms at the top.
    c.text(left, y + 6, 1, MUTED, "FRAMES");
    let gh = 20u32;
    let n = s.history_ms.len();
    let mut last: Option<u32> = None;
    for x in 0..gw {
        let Some(&ms) = (n > 0).then(|| &s.history_ms[(x as usize * n / gw as usize).min(n - 1)]) else { break };
        let frac = (ms / 66.7).clamp(0.0, 1.0);
        let yy = y + gh - 1 - (frac * (gh - 1) as f32) as u32;
        let (top, bottom) = last.map_or((yy, yy), |l| (l.min(yy), l.max(yy)));
        c.rect(gx + x, top, 1, bottom - top + 1, if ms > 100.0 { YELLOW } else { WHITE });
        last = Some(yy);
    }
    c
}

/// Paints the automatic shader-compilation status banner shown while pipelines
/// are actively being compiled in the background (`crate::pipeline::making() > 0`).
fn paint_compile_banner(remaining: u64, peak: u64) -> Canvas {
    let mut c = Canvas::new(BANNER_W, BANNER_H, BG);
    c.border(0, 0, BANNER_W, BANNER_H, ORANGE);
    let title = format!("COMPILING SHADERS: {remaining} LEFT");
    c.text(14, 8, 2, YELLOW, &trunc(&title, 37));
    c.text(14, 27, 1, MUTED, "PLEASE WAIT - FPS AND LIGHTING SETTLE ONCE DONE");
    let (bx, by, bw, bh) = (14u32, 40u32, BANNER_W - 28, 8u32);
    c.rect(bx, by, bw, bh, BAR_BG);
    let total = peak.max(remaining).max(1);
    let done = total.saturating_sub(remaining);
    let fill = ((done as f64 / total as f64) * bw as f64).round() as u32;
    let fill = fill.clamp(8, bw);
    c.rect(bx, by, fill, bh, YELLOW);
    c
}

/// Top-center origin for the shader-compilation banner, shifting to bottom-center
/// if the F3 HUD is visible and would intersect it on a narrow screen.
fn banner_origin(
    screen: (u32, u32),
    banner: (u32, u32),
    scale: u32,
    hud_box: Option<(u32, u32, u32, u32)>,
) -> (u32, u32) {
    let bw = banner.0.min(screen.0);
    let bh = banner.1.min(screen.1);
    let pad = 12 * scale;
    let x = screen.0.saturating_sub(bw) / 2;
    let top_y = pad.min(screen.1.saturating_sub(bh));
    if let Some((hx, hy, hw, hh)) = hud_box {
        let overlaps = x < hx + hw && x + bw > hx && top_y < hy + hh && top_y + bh > hy;
        if overlaps {
            let bot_y = screen.1.saturating_sub(bh + pad);
            return (x, bot_y);
        }
    }
    (x, top_y)
}

/// The buffers of a box that size and format.
struct Buffers {
    format: DXGI_FORMAT,
    scale: u32,
    width: u32,
    height: u32,
    pitch: u32,
    uploads: Vec<(ID3D12Resource, *mut u8)>,
    card: ID3D12Resource,
    /// The upload written last.
    turn: usize,
    /// It is not in the card's buffer yet.
    fresh: bool,
    /// `card` has already been copied into once and now sits in `COPY_SOURCE`.
    uploaded: bool,
}

// SAFETY: free-threaded resources, and memory only written under the presenter's lock.
unsafe impl Send for Buffers {}

impl Buffers {
    fn new(host: &Host, format: DXGI_FORMAT, scale: u32, logical_w: u32, logical_h: u32) -> Option<Buffers> {
        let width = logical_w * scale;
        let height = logical_h * scale;
        let pitch = (width * bpp(format)? as u32).next_multiple_of(256);
        let bytes = u64::from(pitch) * u64::from(height);
        let uploads = (0..UPLOADS).map(|_| host.upload_buffer(bytes)).collect::<Option<Vec<_>>>()?;
        let heap = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_DEFAULT,
            ..Default::default()
        };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: bytes,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let mut card: Option<ID3D12Resource> = None;
        // SAFETY: plain creation of a buffer.
        unsafe {
            host.device
                .CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut card)
                .ok()?;
        }
        Some(Buffers {
            format,
            scale,
            width,
            height,
            pitch,
            uploads,
            card: card?,
            turn: 0,
            fresh: false,
            uploaded: false,
        })
    }

    fn write_canvas(&mut self, canvas: &Canvas) {
        let picture = canvas.pack(self.scale, self.format, self.pitch as usize);
        self.turn = (self.turn + 1) % UPLOADS;
        // SAFETY: a mapped upload buffer of the picture's size, which the card read a second or more ago.
        unsafe { std::ptr::copy_nonoverlapping(picture.as_ptr(), self.uploads[self.turn].1, picture.len()) };
        self.fresh = true;
    }

    fn copy_to(
        &mut self,
        list: &ID3D12GraphicsCommandList,
        back: &ID3D12Resource,
        (screen_w, screen_h): (u32, u32),
        (dst_x, dst_y): (u32, u32),
    ) {
        // SAFETY: an open list and live resources; the box lies within both.
        unsafe {
            if std::mem::take(&mut self.fresh) {
                if self.uploaded {
                    list.ResourceBarrier(&[transition(
                        &self.card,
                        D3D12_RESOURCE_STATE_COPY_SOURCE,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                    )]);
                }
                list.CopyResource(&self.card, &self.uploads[self.turn].0);
                list.ResourceBarrier(&[transition(
                    &self.card,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                )]);
                self.uploaded = true;
            }
            let from = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&self.card),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                        Offset: 0,
                        Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                            Format: self.format,
                            Width: self.width,
                            Height: self.height,
                            Depth: 1,
                            RowPitch: self.pitch,
                        },
                    },
                },
            };
            let to = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(back),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
            };
            let part = D3D12_BOX {
                left: 0,
                top: 0,
                front: 0,
                right: self.width.min(screen_w.saturating_sub(dst_x)),
                bottom: self.height.min(screen_h.saturating_sub(dst_y)),
                back: 1,
            };
            list.CopyTextureRegion(&to, dst_x, dst_y, 0, &from, Some(&part));
        }
    }
}

/// The panel of a presenter.
pub(super) struct Panel {
    since: Instant,
    frames: u32,
    last: Instant,
    worst: f64,
    /// What this took since the last text.
    cost: Duration,
    before: Counters,
    last_fg_generated: u64,
    history: VecDeque<f32>,
    trend: VecDeque<[f32; 4]>,
    cpu: CpuMeter,
    last_size: (u32, u32),
    snap: Option<Snapshot>,
    changed: bool,
    buffers: Option<Buffers>,
    failed: bool,
    /// Live shader-compilation banner state (shown automatically whenever `pipeline::making() > 0`).
    compile_making: u64,
    compile_peak: u64,
    compile_since: Instant,
    compile_zero_since: Option<Instant>,
    compile_changed: bool,
    banner: Option<Buffers>,
    banner_failed: bool,
}

impl Panel {
    pub(super) fn new() -> Panel {
        let now = Instant::now();
        Panel {
            since: now,
            frames: 0,
            last: now,
            worst: 0.0,
            cost: Duration::ZERO,
            before: Counters::default(),
            last_fg_generated: 0,
            history: VecDeque::with_capacity(HISTORY),
            trend: VecDeque::with_capacity(HISTORY),
            cpu: CpuMeter::default(),
            last_size: (0, 0),
            snap: None,
            changed: false,
            buffers: None,
            failed: false,
            compile_making: 0,
            compile_peak: 0,
            compile_since: now,
            compile_zero_since: None,
            compile_changed: false,
            banner: None,
            banner_failed: false,
        }
    }

    /// A frame was presented; `line`: the counters go back to 0 right behind
    /// this call. (Not shown it asks for the key's state and shader queue.)
    pub(super) fn frame(&mut self, line: bool) {
        if pressed() {
            shown().fetch_xor(true, Ordering::Relaxed);
        }
        let now = Instant::now();
        let making = crate::pipeline::making();
        if making > 0 {
            self.compile_zero_since = None;
            if making > self.compile_peak {
                self.compile_peak = making;
            }
            if self.compile_making == 0
                || (self.compile_making != making && now.duration_since(self.compile_since) >= EVERY)
            {
                self.compile_making = making;
                self.compile_since = now;
                self.compile_changed = true;
            }
        } else if self.compile_making != 0 {
            self.compile_making = 0;
            self.compile_zero_since = Some(now);
        } else if let Some(since) = self.compile_zero_since
            && now.duration_since(since) >= Duration::from_secs(2)
        {
            self.compile_peak = 0;
            self.compile_zero_since = None;
        }
        if !shown().load(Ordering::Relaxed) {
            self.frames = 0;
            return;
        }
        let dt_ms = (now - self.last).as_secs_f64() * 1e3;
        if self.frames == 0 && now - self.last > 2 * EVERY {
            (self.since, self.last, self.worst, self.before) = (now, now, 0.0, Counters::now());
            self.frames = 0;
            self.cpu.sample();
        } else {
            if self.history.len() == HISTORY {
                self.history.pop_front();
            }
            self.history.push_back(dt_ms as f32);
            self.worst = self.worst.max(dt_ms);
            self.last = now;
        }
        self.frames += 1;
        let elapsed = now - self.since;
        if elapsed < EVERY && !(line && elapsed * 2 >= EVERY) {
            return;
        }
        let Some(host) = super::host() else { return };
        self.cpu.sample();
        let frames = f64::from(self.frames);
        let counters = Counters::now();
        let c = counters.since(self.before, frames);
        self.before = counters;

        let ms = elapsed.as_secs_f64() * 1e3 / frames;
        let fps = 1e3 / ms.max(0.001);
        let idle = (c[1] / 1e3).min(ms);
        let gpu_ms = (ms - idle).max(0.0);
        let gpu_pct = ((gpu_ms / ms.max(0.001)) * 100.0).clamp(0.0, 100.0).round() as u32;
        let submit_ms = c[0] / 1e3;

        // 1% low FPS from recent history.
        let low1_fps = if !self.history.is_empty() {
            let mut sorted: Vec<f32> = self.history.iter().copied().collect();
            sorted.sort_by(|a, b| a.total_cmp(b));
            let idx = (sorted.len() * 99 / 100).min(sorted.len() - 1);
            1e3 / f64::from(sorted[idx]).max(0.001)
        } else {
            fps
        };

        let private = process_private_bytes();
        let [local, shared] = host.sample_video_memory();
        let all_tex = crate::resource::HOST_TEXTURES[1].load(Ordering::Relaxed);
        let filled_tex = crate::resource::KINDS[1].load(Ordering::Relaxed);
        let rt_bytes = all_tex.saturating_sub(filled_tex);
        let pool_bytes = crate::pool::memory()[0] << 20;
        let tex_bytes = filled_tex.max(pool_bytes) + crate::tiles::given_total();
        let [buf_bytes, bvh_bytes] = crate::shadow::vram_breakdown();
        let known = rt_bytes + tex_bytes + buf_bytes + bvh_bytes;
        let other = local.map(|s| s.CurrentUsage.saturating_sub(known));
        let (sys_used, sys_total, sys_commit, _) = system_memory();
        let (gpu_name, dedicated) = gpu_info(host);
        let (fg_mode, fg_total) = crate::framegen::hud_status();
        let upscaler = crate::external::upscaler_status();
        let fg_delta = fg_total.saturating_sub(self.last_fg_generated);
        self.last_fg_generated = fg_total;
        let fg_out_fps = (fg_mode != 0 && fg_delta > 0)
            .then(|| (frames + fg_delta as f64) / elapsed.as_secs_f64().max(0.001));

        self.snap = Some(Snapshot {
            fps,
            fg_mode,
            fg_enabled: crate::framegen::enabled(),
            fg_out_fps,
            fg_loaded: crate::framegen::loaded_version(),
            fsr_version: upscaler.0,
            render_size: upscaler.1,
            output_size: upscaler.2,
            frame_ms: ms,
            gpu_ms,
            gpu_pct,
            submit_ms,
            low1_fps,
            max_ms: self.worst,
            draws: c[10].round() as u64,
            dropped: c[8].round() as u64,
            width: self.last_size.0,
            height: self.last_size.1,
            gpu_name,
            vram_local: local.map(|s| (s.CurrentUsage, s.Budget)),
            vram_dedicated: dedicated,
            vram_shared: shared.map(|s| s.CurrentUsage),
            vram_rt_gb: gib(rt_bytes),
            vram_tex_gb: gib(tex_bytes),
            vram_buf_gb: gib(buf_bytes),
            vram_bvh_gb: gib(bvh_bytes),
            vram_other: other,
            cpu_name: cpu_name().to_owned(),
            ram_name: ram_name().to_owned(),
            cpu_pct: self.cpu.total_pct,
            cores_pct: self.cpu.cores_pct.clone(),
            proc_ram_gb: gib(private),
            sys_ram_used_gb: gib(sys_used),
            sys_ram_total_gb: gib(sys_total),
            sys_commit_gb: gib(sys_commit),
            history_ms: self.history.iter().copied().collect(),
            tex_waiting: crate::draw::HEAP_TEXTURES_QUEUE[1].load(Ordering::Relaxed),
            engine: engine_status(),
            trend: {
                if self.trend.len() == HISTORY {
                    self.trend.pop_front();
                }
                let vram = local.map_or(0.0, |v| v.CurrentUsage as f32 / v.Budget.max(1) as f32);
                self.trend.push_back([(fps / 60.0) as f32, self.cpu.total_pct / 100.0, (sys_used as f64 / sys_total.max(1) as f64) as f32, vram]);
                self.trend.iter().copied().collect()
            },
        });
        self.changed = true;
        (self.since, self.frames, self.worst) = (now, 0, 0.0);
        self.cost = now.elapsed();
    }

    /// Records the copy of the HUD box and/or shader-compilation banner onto
    /// `back`, a buffer of the swap chain of that size and format in the state
    /// to be copied into.
    pub(super) fn draw(
        &mut self,
        host: &Host,
        list: &HostList,
        back: &ID3D12Resource,
        (width, height): (u32, u32),
        format: DXGI_FORMAT,
    ) {
        self.last_size = (width, height);
        let draw_hud = shown().load(Ordering::Relaxed) && !self.failed && self.snap.is_some();
        let draw_banner = self.compile_making > 0 && !self.banner_failed;
        if !draw_hud && !draw_banner {
            return;
        }
        let began = Instant::now();
        // Not the title's: the frame recorder leaves it out.
        #[cfg(feature = "diagnostics")]
        let _ours = crate::replay::record::unrecorded();
        let scale = scale(height);
        let mut hud_box = None;

        if draw_hud && let Some(snap) = self.snap.as_ref() {
            if self.buffers.as_ref().is_none_or(|b| (b.format, b.scale) != (format, scale)) {
                // (What the card may still read stays: a picture's size changes once or twice in a run.)
                std::mem::forget(self.buffers.take());
                self.buffers = Buffers::new(host, format, scale, BASE_W, BASE_H);
                self.failed = self.buffers.is_none();
                self.changed = true;
            }
            if let Some(buffers) = &mut self.buffers {
                if std::mem::take(&mut self.changed) {
                    buffers.write_canvas(&paint_hud(snap));
                }
                let (w, h) = size(scale);
                let (dst_x, dst_y) = panel_origin(corner(), (width, height), (w, h));
                buffers.copy_to(&list.list, back, (width, height), (dst_x, dst_y));
                hud_box = Some((dst_x, dst_y, w.min(width), h.min(height)));
            }
        }

        if draw_banner {
            if self.banner.as_ref().is_none_or(|b| (b.format, b.scale) != (format, scale)) {
                std::mem::forget(self.banner.take());
                self.banner = Buffers::new(host, format, scale, BANNER_W, BANNER_H);
                self.banner_failed = self.banner.is_none();
                self.compile_changed = true;
            }
            if let Some(banner) = &mut self.banner {
                if std::mem::take(&mut self.compile_changed) {
                    banner.write_canvas(&paint_compile_banner(self.compile_making, self.compile_peak));
                }
                let bsize = (BANNER_W * scale, BANNER_H * scale);
                let origin = banner_origin((width, height), bsize, scale, hud_box);
                banner.copy_to(&list.list, back, (width, height), origin);
            }
        }

        self.cost += began.elapsed();
    }
}

/// How busy a core was between two reads of its (idle, kernel + user)
/// counters, in percent. A core's counters can step back between two
/// reads (seen on a Ryzen 7 7700): that reads as idle rather than making
/// `clamp(0, negative)` panic on the submitting thread.
fn busy_pct((pi, pt): (i64, i64), (ni, nt): (i64, i64)) -> f32 {
    let span = nt - pt;
    if span <= 0 {
        return 0.0;
    }
    let di = (ni - pi).clamp(0, span) as f32;
    ((1.0 - di / span as f32) * 100.0).clamp(0.0, 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every character the HUD uses has its own picture, and no two look alike.
    #[test]
    fn characters_differ() {
        let used: Vec<u8> = (b'0'..=b'9').chain(b'A'..=b'Z').chain(*b"./-|%: ").collect();
        for (i, a) in used.iter().enumerate() {
            assert_ne!(glyph(*a), glyph(b'#'), "{} has a picture", *a as char);
            assert!(glyph(*a).iter().all(|row| row >> GLYPH.0 == 0));
            for b in &used[i + 1..] {
                assert_ne!(glyph(*a), glyph(*b), "{} {}", *a as char, *b as char);
            }
        }
    }


    fn test_snapshot() -> Snapshot {
        Snapshot {
        fps: 32.0,
        fg_mode: 4,
        fg_enabled: true,
        fg_out_fps: Some(64.0),
        fg_loaded: 4,
        fsr_version: 4,
        render_size: [1920, 1080],
        output_size: [3840, 2160],
        frame_ms: 31.2,
        gpu_ms: 28.7,
        gpu_pct: 92,
        submit_ms: 19.8,
        low1_fps: 14.0,
        max_ms: 95.0,
        draws: 8903,
        dropped: 0,
        width: 2560,
        height: 1440,
        gpu_name: "AMD RADEON RX 9070 XT".into(),
        vram_local: Some((11 << 30, 13 << 30)),
        vram_dedicated: Some(16 << 30),
        vram_shared: Some(4 << 30),
        vram_rt_gb: 2.8,
        vram_tex_gb: 3.5,
        vram_buf_gb: 1.2,
        vram_bvh_gb: 0.8,
        vram_other: Some(3 << 30),
        cpu_name: "AMD RYZEN 7 9800X3D".into(),
        ram_name: "32GB DDR5-6000".into(),
        cpu_pct: 34.0,
        cores_pct: vec![60.0, 40.0, 90.0, 20.0],
        proc_ram_gb: 32.4,
        sys_ram_used_gb: 41.2,
        sys_ram_total_gb: 61.4,
        sys_commit_gb: 48.0,
        history_ms: vec![28.0, 31.0, 85.0, 32.0],
        tex_waiting: 42456,
        engine: (1, 2),
        trend: vec![[0.5, 0.8, 0.6, 1.1]; 8],
    }
    }

    #[test]
    fn a_box_is_painted() {
        let snap = test_snapshot();
        let canvas = paint_hud(&snap);
        for scale in [1u32, 2] {
            let (width, height) = size(scale);
            let pitch = (width * 4).next_multiple_of(256) as usize;
            let packed = canvas.pack(scale, DXGI_FORMAT_R10G10B10A2_UNORM, pitch);
            assert_eq!(packed.len(), pitch * height as usize);
            let mut border = [0u8; 4];
            encode(DXGI_FORMAT_R10G10B10A2_UNORM, BG, &mut border);
            // Below the gradient strip, at the left edge: the background.
            let at = pitch * 5 * scale as usize;
            assert_eq!(&packed[at..at + 4], &border);
        }
    }

    /// Windows draws the smooth font: capitals start near the top and the
    /// rows' size is wider than the small one.
    #[test]
    fn smooth_font_is_drawn() {
        let (big, small) = (smooth(2).expect("rows' font"), smooth(1).expect("small font"));
        assert!(big.cap_top < big.h / 2 && small.cap_top < small.h / 2);
        assert!(text_width(2, "FPS 60.0") > text_width(1, "FPS 60.0"));
        assert!(big.glyph(b'8').is_some_and(|(_, c)| c.iter().any(|&a| a > 200)));
    }

    #[test]
    fn memory_type_and_speed_come_from_smbios() {
        // A DDR5 module rated 4800 MT/s running at 6000, an empty slot, the end.
        let mut module = vec![0u8; 0x28];
        module[..4].copy_from_slice(&[17, 0x28, 0x11, 0]);
        module[0x0C..0x0E].copy_from_slice(&16384u16.to_le_bytes());
        module[0x12] = 0x22;
        module[0x15..0x17].copy_from_slice(&4800u16.to_le_bytes());
        module[0x20..0x22].copy_from_slice(&6000u16.to_le_bytes());
        let mut empty = vec![0u8; 0x28];
        empty[..4].copy_from_slice(&[17, 0x28, 0x12, 0]);
        let mut table = Vec::new();
        for s in [&module, &empty] {
            table.extend_from_slice(s);
            table.extend_from_slice(b"DIMM 0\0\0");
        }
        table.extend_from_slice(&[127, 4, 0xFF, 0xFF, 0, 0]);
        assert_eq!(memory_from_smbios(&table), (Some("DDR5"), 6000));
        // No configured speed: the rated one.
        module[0x20..0x22].copy_from_slice(&0u16.to_le_bytes());
        let mut table = module.clone();
        table.extend_from_slice(&[0, 0, 127, 4, 0, 0, 0, 0]);
        assert_eq!(memory_from_smbios(&table), (Some("DDR5"), 4800));
        assert_eq!(memory_from_smbios(&[]), (None, 0));
    }

    #[test]
    fn upscaler_and_frame_generation_labels() {
        let mut s = test_snapshot();
        assert_eq!(upscale_labels(&s), ("1920X1080>3840X2160".to_owned(), "FSR4 PERF".to_owned()));
        assert_eq!(fg_label(&s).0, "FG4 ML 64FPS");
        (s.render_size, s.fsr_version) = ([2560, 1440], 3);
        assert_eq!(upscale_labels(&s).1, "FSR3 QUALITY");
        s.fsr_version = 0;
        assert_eq!(upscale_labels(&s), ("2560X1440".to_owned(), "NATIVE".to_owned()));
        (s.fg_mode, s.fg_out_fps) = (0, None);
        assert_eq!(fg_label(&s).0, "FG4 WAITING");
        s.fg_loaded = 0;
        assert_eq!(fg_label(&s).0, "FG OFF");
    }

    #[test]
    fn names_are_full_models_without_decorations() {
        assert_eq!(short_name("AMD Ryzen 7 9800X3D 8-Core Processor"), "AMD RYZEN 7 9800X3D");
        assert_eq!(short_name("Intel(R) Core(TM) i5-10400F CPU @ 2.90GHz"), "INTEL CORE I5-10400F");
        assert_eq!(short_name("AMD Radeon RX 9070 XT"), "AMD RADEON RX 9070 XT");
        assert_eq!(short_name("Intel(R) Arc(TM) A770 Graphics"), "INTEL ARC A770 GRAPHICS");
    }

    #[test]
    fn counters_that_went_back_to_nothing_count_from_there() {
        let (mut a, mut b) = (Counters::default(), Counters::default());
        (a.0[0], b.0[0]) = (10, 30);
        (a.0[1], b.0[1]) = (50, 20);
        let c = b.since(a, 10.0);
        assert_eq!((c[0], c[1]), (2.0, 2.0));
    }

    #[test]
    fn panel_origin_places_in_requested_corner() {
        assert_eq!(panel_origin(Corner::TopLeft, (1920, 1080), (540, 354)), (0, 0));
        assert_eq!(panel_origin(Corner::TopRight, (1920, 1080), (540, 354)), (1380, 0));
        assert_eq!(panel_origin(Corner::BottomLeft, (1920, 1080), (540, 354)), (0, 726));
        assert_eq!(panel_origin(Corner::BottomRight, (1920, 1080), (540, 354)), (1380, 726));
        assert_eq!(panel_origin(Corner::TopRight, (300, 200), (540, 354)), (0, 0));
    }

    #[test]
    fn shader_compile_banner_paints_and_avoids_hud_overlap() {
        let canvas = paint_compile_banner(120, 400);
        let pitch = (BANNER_W * 4).next_multiple_of(256) as usize;
        let packed = canvas.pack(1, DXGI_FORMAT_R8G8B8A8_UNORM, pitch);
        assert_eq!(packed.len(), pitch * BANNER_H as usize);
        // On 1080p with top-right HUD (1380..1920), top-center (720..1200) does not overlap.
        assert_eq!(
            banner_origin((1920, 1080), (BANNER_W, BANNER_H), 1, Some((1380, 0, 540, 354))),
            (720, 12),
        );
        // On 720p with top-right HUD (740..1280), top-center (400..880) overlaps -> moves to bottom.
        assert_eq!(
            banner_origin((1280, 720), (BANNER_W, BANNER_H), 1, Some((740, 0, 540, 354))),
            (400, 720 - BANNER_H - 12),
        );
    }
}

#[cfg(test)]
mod busy_tests {
    use super::busy_pct;

    #[test]
    fn busy_is_the_share_of_time_not_idle() {
        assert_eq!(busy_pct((0, 0), (25, 100)), 75.0);
        assert_eq!(busy_pct((0, 0), (100, 100)), 0.0);
    }

    #[test]
    fn counters_that_step_back_do_not_panic() {
        assert_eq!(busy_pct((10, 156_250), (10, 0)), 0.0);
        assert_eq!(busy_pct((500, 1_000), (400, 900)), 0.0);
        assert_eq!(busy_pct((500, 1_000), (400, 1_100)), 100.0);
    }
}
