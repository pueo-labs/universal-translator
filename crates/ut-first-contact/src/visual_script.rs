//! Pure-Rust Unknown-Script Visual Glyph Segmentation, Layout & Unsupervised Clustering.
//!
//! Designed for unknown visual writing systems (Issues #3, #5) with zero external image crates:
//! 1. `GrayImage` with bounded safe PGM (`P2` ASCII / `P5` raw binary) and JSON raster I/O.
//! 2. Deterministic multi-stroke geometric glyph renderer (`render_glyph_sheet`) with 24 distinct
//!    non-Latin geometric glyphs (`default_glyph_inventory`), configurable direction (`LeftToRight`,
//!    `RightToLeft`, `TopToBottom`), jitter, and salt-and-pepper noise.
//! 3. Pure-Rust visual analyzer (`analyze_visual_script`): auto-selected Otsu vs O(W*H) integral-image
//!    Sauvola adaptive thresholding with ink-polarity auto-detection, projection-profile deskew
//!    (`-12..+12` deg) with bilinear image rotation, giant-frame & closed-panel-border exclusion,
//!    2-pass 8-connected component labeling, diacritic/multi-part merging, noise & blank-canvas
//!    abstention guards, horizontal-vs-vertical layout detection, adaptive bimodal/IQR word
//!    boundary detection, shift- and scale-normalized `16x16` + 2x2x4 Sobel HOG + projection +
//!    topological Euler hole descriptors, deterministic UPGMA + medoid allograph clustering, and
//!    typological / information-theoretic script profiling.
//! 4. Ground-truth-free analyzer boundary + `evaluate_visual_clustering` / `evaluate_word_boundaries`.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::f64::consts::PI;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use ut_core::{UtError, UtResult};

use crate::decipher::{ScriptEntropyProfile, analyze_script_profile};

/// Maximum supported image width or height in pixels (`4096 x 4096` cap).
pub const MAX_IMAGE_DIM: u32 = 4096;
/// Maximum supported pixel count per image.
pub const MAX_IMAGE_PIXELS: usize = (MAX_IMAGE_DIM as usize) * (MAX_IMAGE_DIM as usize);
const MAX_PGM_INPUT_BYTES: usize = 64 * 1024 * 1024;
const MAX_JSON_INPUT_BYTES: usize = 96 * 1024 * 1024;
const MAX_GLYPHS_FOR_UPGMA: usize = 1024;
const MAX_GLYPHS_TOTAL: usize = 8192;

/// Portable Graymap (`PGM`) encoding variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PgmFormat {
    /// Plain ASCII PGM (`P2`).
    AsciiP2,
    /// Raw 8-bit binary PGM (`P5`).
    BinaryP5,
}

/// 8-bit grayscale raster image (`0 = black`, `255 = white` by convention; polarity is auto-detected).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrayImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl GrayImage {
    /// Construct a uniform grayscale image after checking dimension bounds.
    pub fn new(width: u32, height: u32, fill: u8) -> UtResult<Self> {
        let len = checked_pixel_count(width, height)?;
        Ok(Self {
            width,
            height,
            pixels: vec![fill; len],
        })
    }

    /// Construct from an existing pixel buffer, validating dimensions and buffer length.
    pub fn from_pixels(width: u32, height: u32, pixels: Vec<u8>) -> UtResult<Self> {
        let img = Self {
            width,
            height,
            pixels,
        };
        img.validate()?;
        Ok(img)
    }

    /// Verify non-zero bounded dimensions and `pixels.len() == width * height`.
    pub fn validate(&self) -> UtResult<()> {
        let expected = checked_pixel_count(self.width, self.height)?;
        if self.pixels.len() != expected {
            return Err(UtError::Usage(format!(
                "GrayImage pixel length mismatch: expected {expected} ({}x{}), got {}",
                self.width,
                self.height,
                self.pixels.len()
            )));
        }
        Ok(())
    }

    /// Parse a bounded `P2` (ASCII) or `P5` (binary) PGM byte slice into a `GrayImage`.
    pub fn from_pgm_bytes(bytes: &[u8]) -> UtResult<Self> {
        if bytes.len() > MAX_PGM_INPUT_BYTES {
            return Err(UtError::UnsupportedInput {
                code: "pgm_too_large".into(),
                message: format!("PGM payload exceeds {} byte cap.", MAX_PGM_INPUT_BYTES),
            });
        }
        let mut cursor = 0usize;
        let magic = read_pgm_token(bytes, &mut cursor)?;
        let format = match magic.as_str() {
            "P2" => PgmFormat::AsciiP2,
            "P5" => PgmFormat::BinaryP5,
            other => {
                return Err(UtError::UnsupportedInput {
                    code: "unsupported_pgm_magic".into(),
                    message: format!("Unsupported PGM magic `{other}`; expected `P2` or `P5`."),
                });
            }
        };

        let width_tok = read_pgm_token(bytes, &mut cursor)?;
        let height_tok = read_pgm_token(bytes, &mut cursor)?;
        let maxval_tok = read_pgm_token(bytes, &mut cursor)?;

        let width: u32 = width_tok
            .parse()
            .map_err(|_| UtError::Usage(format!("Invalid PGM width `{width_tok}`.")))?;
        let height: u32 = height_tok
            .parse()
            .map_err(|_| UtError::Usage(format!("Invalid PGM height `{height_tok}`.")))?;
        let maxval: u32 = maxval_tok
            .parse()
            .map_err(|_| UtError::Usage(format!("Invalid PGM maxval `{maxval_tok}`.")))?;

        if maxval == 0 || maxval > 255 {
            return Err(UtError::UnsupportedInput {
                code: "unsupported_pgm_maxval".into(),
                message: format!("PGM maxval must be in 1..=255, got {maxval}."),
            });
        }
        let expected_pixels = checked_pixel_count(width, height)?;

        let pixels = match format {
            PgmFormat::BinaryP5 => {
                let delim = bytes.get(cursor).copied().ok_or_else(|| {
                    UtError::Usage("Truncated P5 PGM header before pixel raster.".into())
                })?;
                if !delim.is_ascii_whitespace() {
                    return Err(UtError::Usage(
                        "Expected single whitespace delimiter after P5 maxval.".into(),
                    ));
                }
                cursor += 1;
                let raster = &bytes[cursor..];
                if raster.len() != expected_pixels {
                    return Err(UtError::Usage(format!(
                        "P5 PGM pixel count mismatch: expected {expected_pixels}, got {}.",
                        raster.len()
                    )));
                }
                let mut out = Vec::with_capacity(expected_pixels);
                for &raw in raster {
                    if u32::from(raw) > maxval {
                        return Err(UtError::Usage(format!(
                            "P5 pixel value {raw} exceeds header maxval {maxval}."
                        )));
                    }
                    out.push(scale_pgm_sample(u32::from(raw), maxval));
                }
                out
            }
            PgmFormat::AsciiP2 => {
                let mut out = Vec::with_capacity(expected_pixels);
                while out.len() < expected_pixels {
                    let tok = read_pgm_token(bytes, &mut cursor)?;
                    let val: u32 = tok
                        .parse()
                        .map_err(|_| UtError::Usage(format!("Invalid P2 pixel `{tok}`.")))?;
                    if val > maxval {
                        return Err(UtError::Usage(format!(
                            "P2 pixel value {val} exceeds header maxval {maxval}."
                        )));
                    }
                    out.push(scale_pgm_sample(val, maxval));
                }
                skip_pgm_ws_and_comments(bytes, &mut cursor);
                if cursor < bytes.len() {
                    return Err(UtError::Usage(
                        "P2 PGM contains unexpected trailing tokens beyond width*height.".into(),
                    ));
                }
                out
            }
        };

        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    /// Encode this image as raw binary `P5` PGM bytes.
    pub fn to_pgm_bytes(&self) -> UtResult<Vec<u8>> {
        self.to_pgm_bytes_with_format(PgmFormat::BinaryP5)
    }

    /// Encode this image as plain ASCII `P2` PGM bytes.
    pub fn to_pgm_p2_bytes(&self) -> UtResult<Vec<u8>> {
        self.to_pgm_bytes_with_format(PgmFormat::AsciiP2)
    }

    /// Encode this image as either `P2` ASCII or `P5` raw binary PGM bytes.
    pub fn to_pgm_bytes_with_format(&self, format: PgmFormat) -> UtResult<Vec<u8>> {
        self.validate()?;
        match format {
            PgmFormat::BinaryP5 => {
                let header = format!("P5\n{} {}\n255\n", self.width, self.height);
                let mut out = Vec::with_capacity(header.len() + self.pixels.len());
                out.extend_from_slice(header.as_bytes());
                out.extend_from_slice(&self.pixels);
                Ok(out)
            }
            PgmFormat::AsciiP2 => {
                let mut out = format!("P2\n{} {}\n255\n", self.width, self.height);
                let w = self.width as usize;
                for (row_idx, row) in self.pixels.chunks(w).enumerate() {
                    if row_idx > 0 {
                        out.push('\n');
                    }
                    for (col_idx, &px) in row.iter().enumerate() {
                        if col_idx > 0 {
                            out.push(' ');
                        }
                        let _ = write!(out, "{px}");
                    }
                }
                out.push('\n');
                Ok(out.into_bytes())
            }
        }
    }

    /// Parse a JSON-encoded `GrayImage` and validate dimension bounds and pixel count.
    pub fn from_json_str(json: &str) -> UtResult<Self> {
        if json.len() > MAX_JSON_INPUT_BYTES {
            return Err(UtError::UnsupportedInput {
                code: "json_raster_too_large".into(),
                message: format!("JSON raster exceeds {} byte cap.", MAX_JSON_INPUT_BYTES),
            });
        }
        let img: Self = serde_json::from_str(json)?;
        img.validate()?;
        Ok(img)
    }

    /// Serialize this `GrayImage` to JSON after validating bounds and buffer length.
    pub fn to_json_str(&self) -> UtResult<String> {
        self.validate()?;
        Ok(serde_json::to_string(self)?)
    }
}

fn checked_pixel_count(width: u32, height: u32) -> UtResult<usize> {
    if width == 0 || height == 0 {
        return Err(UtError::Usage(format!(
            "Image dimensions must be non-zero, got {width}x{height}."
        )));
    }
    if width > MAX_IMAGE_DIM || height > MAX_IMAGE_DIM {
        return Err(UtError::UnsupportedInput {
            code: "image_bounds_exceeded".into(),
            message: format!(
                "Image dimensions {width}x{height} exceed maximum {MAX_IMAGE_DIM}x{MAX_IMAGE_DIM}."
            ),
        });
    }
    let count = (width as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| UtError::Usage("Image dimensions overflow pixel count.".into()))?;
    if count > MAX_IMAGE_PIXELS {
        return Err(UtError::UnsupportedInput {
            code: "image_bounds_exceeded".into(),
            message: format!("Image pixel count {count} exceeds {MAX_IMAGE_PIXELS} cap."),
        });
    }
    Ok(count)
}

fn scale_pgm_sample(val: u32, maxval: u32) -> u8 {
    if maxval == 255 {
        val as u8
    } else {
        ((val * 255 + maxval / 2) / maxval).min(255) as u8
    }
}

fn skip_pgm_ws_and_comments(bytes: &[u8], cursor: &mut usize) {
    while *cursor < bytes.len() {
        let b = bytes[*cursor];
        if b.is_ascii_whitespace() {
            *cursor += 1;
        } else if b == b'#' {
            while *cursor < bytes.len() && bytes[*cursor] != b'\n' && bytes[*cursor] != b'\r' {
                *cursor += 1;
            }
        } else {
            break;
        }
    }
}

fn read_pgm_token(bytes: &[u8], cursor: &mut usize) -> UtResult<String> {
    skip_pgm_ws_and_comments(bytes, cursor);
    let start = *cursor;
    while *cursor < bytes.len() {
        let b = bytes[*cursor];
        if b.is_ascii_whitespace() || b == b'#' {
            break;
        }
        *cursor += 1;
    }
    if *cursor == start {
        return Err(UtError::Usage(
            "Unexpected end of PGM header or data.".into(),
        ));
    }
    let s = std::str::from_utf8(&bytes[start..*cursor])
        .map_err(|_| UtError::Usage("Non-UTF8 token in PGM header.".into()))?;
    Ok(s.to_owned())
}

// ============================================================================
// 2. Deterministic Multi-Stroke Geometric Glyph Inventory & Sheet Renderer
// ============================================================================

/// Writing direction of a rendered or detected visual script.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptDirection {
    /// Lines stack top-to-bottom; glyphs advance left-to-right within lines.
    LeftToRight,
    /// Lines stack top-to-bottom; glyphs advance right-to-left within lines.
    RightToLeft,
    /// Columns advance left-to-right; glyphs stack top-to-bottom within columns.
    TopToBottom,
}

/// Geometric vector stroke primitive inside normalized glyph coordinates `[0.0, 1.0]^2`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GlyphStroke {
    Line {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
    },
    Polyline {
        points: Vec<(f32, f32)>,
    },
    Loop {
        points: Vec<(f32, f32)>,
    },
    Circle {
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
    },
    Arc {
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        start_rad: f32,
        end_rad: f32,
    },
    Dot {
        cx: f32,
        cy: f32,
        radius: f32,
    },
}

/// Specification of a single invented geometric glyph.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GlyphSpec {
    pub id: String,
    pub strokes: Vec<GlyphStroke>,
    /// Nominal width-to-height ratio factor (e.g. `0.72`..=`1.14`).
    pub aspect_width: f32,
}

/// Invented 24-glyph non-Latin geometric script inventory (`S00`..=`S23`) spanning 0, 1, and 2
/// topological Euler holes, varied aspect ratios, loops, bars, diagonals, ticks, and dots.
pub fn default_glyph_inventory() -> Vec<GlyphSpec> {
    let pi = std::f32::consts::PI;
    vec![
        // S00: Solar ring (1 hole)
        GlyphSpec {
            id: "S00".into(),
            aspect_width: 1.0,
            strokes: vec![GlyphStroke::Circle {
                cx: 0.50,
                cy: 0.50,
                rx: 0.35,
                ry: 0.35,
            }],
        },
        // S01: Split ring with horizontal equator bar (2 holes)
        GlyphSpec {
            id: "S01".into(),
            aspect_width: 1.0,
            strokes: vec![
                GlyphStroke::Circle {
                    cx: 0.50,
                    cy: 0.50,
                    rx: 0.35,
                    ry: 0.35,
                },
                GlyphStroke::Line {
                    x0: 0.15,
                    y0: 0.50,
                    x1: 0.85,
                    y1: 0.50,
                },
            ],
        },
        // S02: Bisected ring with protruding vertical spine (2 holes)
        GlyphSpec {
            id: "S02".into(),
            aspect_width: 0.94,
            strokes: vec![
                GlyphStroke::Circle {
                    cx: 0.50,
                    cy: 0.50,
                    rx: 0.32,
                    ry: 0.30,
                },
                GlyphStroke::Line {
                    x0: 0.50,
                    y0: 0.10,
                    x1: 0.50,
                    y1: 0.90,
                },
            ],
        },
        // S03: Double stacked loops (2 holes, tall)
        GlyphSpec {
            id: "S03".into(),
            aspect_width: 0.78,
            strokes: vec![
                GlyphStroke::Circle {
                    cx: 0.50,
                    cy: 0.31,
                    rx: 0.24,
                    ry: 0.18,
                },
                GlyphStroke::Circle {
                    cx: 0.50,
                    cy: 0.69,
                    rx: 0.24,
                    ry: 0.18,
                },
            ],
        },
        // S04: Diamond loop + detached crown dot (1 hole + diacritic dot)
        GlyphSpec {
            id: "S04".into(),
            aspect_width: 0.96,
            strokes: vec![
                GlyphStroke::Loop {
                    points: vec![(0.50, 0.30), (0.84, 0.59), (0.50, 0.88), (0.16, 0.59)],
                },
                GlyphStroke::Dot {
                    cx: 0.50,
                    cy: 0.13,
                    radius: 0.08,
                },
            ],
        },
        // S05: Upward trident (0 holes)
        GlyphSpec {
            id: "S05".into(),
            aspect_width: 1.0,
            strokes: vec![
                GlyphStroke::Polyline {
                    points: vec![(0.18, 0.22), (0.18, 0.78), (0.82, 0.78), (0.82, 0.22)],
                },
                GlyphStroke::Line {
                    x0: 0.50,
                    y0: 0.12,
                    x1: 0.50,
                    y1: 0.78,
                },
            ],
        },
        // S06: Downward fork with central anchor (0 holes)
        GlyphSpec {
            id: "S06".into(),
            aspect_width: 1.0,
            strokes: vec![
                GlyphStroke::Polyline {
                    points: vec![(0.18, 0.66), (0.18, 0.20), (0.82, 0.20), (0.82, 0.66)],
                },
                GlyphStroke::Line {
                    x0: 0.50,
                    y0: 0.20,
                    x1: 0.50,
                    y1: 0.88,
                },
            ],
        },
        // S07: Chevron spire with inner crossbar (1 hole)
        GlyphSpec {
            id: "S07".into(),
            aspect_width: 0.92,
            strokes: vec![
                GlyphStroke::Polyline {
                    points: vec![(0.14, 0.86), (0.50, 0.14), (0.86, 0.86)],
                },
                GlyphStroke::Line {
                    x0: 0.27,
                    y0: 0.62,
                    x1: 0.73,
                    y1: 0.62,
                },
            ],
        },
        // S08: Right-facing open arch + diagonal tick (0 holes)
        GlyphSpec {
            id: "S08".into(),
            aspect_width: 0.95,
            strokes: vec![
                GlyphStroke::Arc {
                    cx: 0.54,
                    cy: 0.50,
                    rx: 0.34,
                    ry: 0.35,
                    start_rad: 0.45 * pi,
                    end_rad: 1.55 * pi,
                },
                GlyphStroke::Line {
                    x0: 0.52,
                    y0: 0.32,
                    x1: 0.86,
                    y1: 0.68,
                },
            ],
        },
        // S09: Left-facing crescent + grounded base bar (0 holes)
        GlyphSpec {
            id: "S09".into(),
            aspect_width: 0.96,
            strokes: vec![
                GlyphStroke::Arc {
                    cx: 0.38,
                    cy: 0.43,
                    rx: 0.34,
                    ry: 0.28,
                    start_rad: -0.50 * pi,
                    end_rad: 0.50 * pi,
                },
                GlyphStroke::Line {
                    x0: 0.14,
                    y0: 0.85,
                    x1: 0.86,
                    y1: 0.85,
                },
            ],
        },
        // S10: Stepped zig path (0 holes)
        GlyphSpec {
            id: "S10".into(),
            aspect_width: 0.92,
            strokes: vec![GlyphStroke::Polyline {
                points: vec![(0.16, 0.20), (0.80, 0.20), (0.20, 0.80), (0.84, 0.80)],
            }],
        },
        // S11: Tall left spine + twin right hooks (0 holes, narrow)
        GlyphSpec {
            id: "S11".into(),
            aspect_width: 0.74,
            strokes: vec![
                GlyphStroke::Line {
                    x0: 0.26,
                    y0: 0.12,
                    x1: 0.26,
                    y1: 0.88,
                },
                GlyphStroke::Line {
                    x0: 0.26,
                    y0: 0.22,
                    x1: 0.82,
                    y1: 0.22,
                },
                GlyphStroke::Line {
                    x0: 0.26,
                    y0: 0.56,
                    x1: 0.78,
                    y1: 0.38,
                },
            ],
        },
        // S12: Hourglass bow-tie (2 holes)
        GlyphSpec {
            id: "S12".into(),
            aspect_width: 0.96,
            strokes: vec![
                GlyphStroke::Line {
                    x0: 0.16,
                    y0: 0.16,
                    x1: 0.84,
                    y1: 0.16,
                },
                GlyphStroke::Line {
                    x0: 0.16,
                    y0: 0.84,
                    x1: 0.84,
                    y1: 0.84,
                },
                GlyphStroke::Line {
                    x0: 0.16,
                    y0: 0.16,
                    x1: 0.84,
                    y1: 0.84,
                },
                GlyphStroke::Line {
                    x0: 0.84,
                    y0: 0.16,
                    x1: 0.16,
                    y1: 0.84,
                },
            ],
        },
        // S13: Enclosed frame + single diagonal slash (2 holes)
        GlyphSpec {
            id: "S13".into(),
            aspect_width: 1.0,
            strokes: vec![
                GlyphStroke::Loop {
                    points: vec![(0.18, 0.18), (0.82, 0.18), (0.82, 0.82), (0.18, 0.82)],
                },
                GlyphStroke::Line {
                    x0: 0.18,
                    y0: 0.82,
                    x1: 0.82,
                    y1: 0.18,
                },
            ],
        },
        // S14: Twin gate pillars + crown dot (0 holes + dot)
        GlyphSpec {
            id: "S14".into(),
            aspect_width: 0.90,
            strokes: vec![
                GlyphStroke::Polyline {
                    points: vec![(0.22, 0.88), (0.22, 0.34), (0.78, 0.34), (0.78, 0.88)],
                },
                GlyphStroke::Dot {
                    cx: 0.50,
                    cy: 0.14,
                    radius: 0.08,
                },
            ],
        },
        // S15: Upper cross + lower wide trough (0 holes, wide)
        GlyphSpec {
            id: "S15".into(),
            aspect_width: 1.06,
            strokes: vec![
                GlyphStroke::Line {
                    x0: 0.20,
                    y0: 0.14,
                    x1: 0.80,
                    y1: 0.58,
                },
                GlyphStroke::Line {
                    x0: 0.80,
                    y0: 0.14,
                    x1: 0.20,
                    y1: 0.58,
                },
                GlyphStroke::Polyline {
                    points: vec![(0.14, 0.70), (0.14, 0.86), (0.86, 0.86), (0.86, 0.70)],
                },
            ],
        },
        // S16: Keyhole / L-foot ring (1 hole, tall)
        GlyphSpec {
            id: "S16".into(),
            aspect_width: 0.78,
            strokes: vec![
                GlyphStroke::Circle {
                    cx: 0.44,
                    cy: 0.30,
                    rx: 0.22,
                    ry: 0.18,
                },
                GlyphStroke::Polyline {
                    points: vec![(0.44, 0.48), (0.44, 0.86), (0.84, 0.86)],
                },
            ],
        },
        // S17: Spiral hook + lower spur (0 holes)
        GlyphSpec {
            id: "S17".into(),
            aspect_width: 0.96,
            strokes: vec![
                GlyphStroke::Arc {
                    cx: 0.50,
                    cy: 0.42,
                    rx: 0.32,
                    ry: 0.28,
                    start_rad: 0.0,
                    end_rad: 1.50 * pi,
                },
                GlyphStroke::Line {
                    x0: 0.50,
                    y0: 0.42,
                    x1: 0.84,
                    y1: 0.42,
                },
                GlyphStroke::Line {
                    x0: 0.50,
                    y0: 0.70,
                    x1: 0.20,
                    y1: 0.88,
                },
            ],
        },
        // S18: Triple horizontal stack + right tick (0 holes, wide)
        GlyphSpec {
            id: "S18".into(),
            aspect_width: 1.12,
            strokes: vec![
                GlyphStroke::Line {
                    x0: 0.12,
                    y0: 0.22,
                    x1: 0.88,
                    y1: 0.22,
                },
                GlyphStroke::Line {
                    x0: 0.20,
                    y0: 0.50,
                    x1: 0.82,
                    y1: 0.50,
                },
                GlyphStroke::Line {
                    x0: 0.12,
                    y0: 0.78,
                    x1: 0.88,
                    y1: 0.78,
                },
                GlyphStroke::Line {
                    x0: 0.82,
                    y0: 0.50,
                    x1: 0.88,
                    y1: 0.34,
                },
            ],
        },
        // S19: Double verticals + oblique rung (0 holes, narrow)
        GlyphSpec {
            id: "S19".into(),
            aspect_width: 0.74,
            strokes: vec![
                GlyphStroke::Line {
                    x0: 0.22,
                    y0: 0.14,
                    x1: 0.22,
                    y1: 0.86,
                },
                GlyphStroke::Line {
                    x0: 0.78,
                    y0: 0.14,
                    x1: 0.78,
                    y1: 0.86,
                },
                GlyphStroke::Line {
                    x0: 0.22,
                    y0: 0.70,
                    x1: 0.78,
                    y1: 0.30,
                },
            ],
        },
        // S20: Lower triangle + upper small ring (2 holes)
        GlyphSpec {
            id: "S20".into(),
            aspect_width: 0.90,
            strokes: vec![
                GlyphStroke::Circle {
                    cx: 0.50,
                    cy: 0.24,
                    rx: 0.15,
                    ry: 0.13,
                },
                GlyphStroke::Loop {
                    points: vec![(0.16, 0.86), (0.84, 0.86), (0.50, 0.45)],
                },
            ],
        },
        // S21: Right hook stem + diagonal tail + left dot (0 holes + dot)
        GlyphSpec {
            id: "S21".into(),
            aspect_width: 0.92,
            strokes: vec![
                GlyphStroke::Polyline {
                    points: vec![(0.22, 0.16), (0.74, 0.16), (0.74, 0.86)],
                },
                GlyphStroke::Line {
                    x0: 0.74,
                    y0: 0.62,
                    x1: 0.24,
                    y1: 0.84,
                },
                GlyphStroke::Dot {
                    cx: 0.28,
                    cy: 0.44,
                    radius: 0.08,
                },
            ],
        },
        // S22: Pentagon + vertical inner stub (1 hole)
        GlyphSpec {
            id: "S22".into(),
            aspect_width: 1.02,
            strokes: vec![
                GlyphStroke::Loop {
                    points: vec![
                        (0.50, 0.14),
                        (0.86, 0.40),
                        (0.72, 0.86),
                        (0.28, 0.86),
                        (0.14, 0.40),
                    ],
                },
                GlyphStroke::Line {
                    x0: 0.50,
                    y0: 0.48,
                    x1: 0.50,
                    y1: 0.86,
                },
            ],
        },
        // S23: Outer crescent + right satellite ring (1 hole)
        GlyphSpec {
            id: "S23".into(),
            aspect_width: 1.06,
            strokes: vec![
                GlyphStroke::Arc {
                    cx: 0.48,
                    cy: 0.50,
                    rx: 0.34,
                    ry: 0.36,
                    start_rad: 0.35 * pi,
                    end_rad: 1.65 * pi,
                },
                GlyphStroke::Circle {
                    cx: 0.68,
                    cy: 0.50,
                    rx: 0.17,
                    ry: 0.17,
                },
            ],
        },
    ]
}

/// Configuration for rendering a synthetic unknown-script glyph sheet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RenderSheetConfig {
    pub direction: ScriptDirection,
    pub glyph_size_px: f32,
    pub stroke_width_px: f32,
    pub padding_px: u32,
    pub glyph_gap_px: f32,
    pub word_gap_px: f32,
    pub line_gap_px: f32,
    pub jitter_px: f32,
    pub noise_rate: f64,
    pub seed: u64,
    pub invert_polarity: bool,
}

impl Default for RenderSheetConfig {
    fn default() -> Self {
        Self {
            direction: ScriptDirection::LeftToRight,
            glyph_size_px: 32.0,
            stroke_width_px: 2.4,
            padding_px: 24,
            glyph_gap_px: 9.0,
            word_gap_px: 28.0,
            line_gap_px: 18.0,
            jitter_px: 0.0,
            noise_rate: 0.0,
            seed: 42,
            invert_polarity: false,
        }
    }
}

/// Ground-truth metadata for a single rendered glyph (strictly for evaluation, never passed to analyzer).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenderedGlyphTruth {
    pub glyph_id: String,
    pub line_idx: usize,
    pub word_idx: usize,
    pub order_idx: usize,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// Rendered synthetic sheet plus ground-truth glyph boxes and line/word tokens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenderedSheet {
    pub image: GrayImage,
    pub truth_glyphs: Vec<RenderedGlyphTruth>,
    pub truth_lines: Vec<Vec<Vec<String>>>,
}

/// Render a multi-line or multi-column glyph sheet deterministically into a `GrayImage`.
pub fn render_glyph_sheet(
    lines: &[Vec<Vec<usize>>],
    inventory: &[GlyphSpec],
    cfg: &RenderSheetConfig,
) -> UtResult<RenderedSheet> {
    if inventory.is_empty() {
        return Err(UtError::Usage("Glyph inventory must not be empty.".into()));
    }
    if lines.is_empty() || lines.iter().all(|l| l.iter().all(Vec::is_empty)) {
        return Err(UtError::Usage(
            "Rendered sheet must contain at least one glyph.".into(),
        ));
    }
    if !cfg.glyph_size_px.is_finite() || cfg.glyph_size_px < 12.0 || cfg.glyph_size_px > 256.0 {
        return Err(UtError::Usage(
            "glyph_size_px must be finite and within 12.0..=256.0.".into(),
        ));
    }
    if !cfg.stroke_width_px.is_finite() || cfg.stroke_width_px < 0.8 || cfg.stroke_width_px > 32.0 {
        return Err(UtError::Usage(
            "stroke_width_px must be finite and within 0.8..=32.0.".into(),
        ));
    }
    if !cfg.noise_rate.is_finite() || cfg.noise_rate < 0.0 || cfg.noise_rate > 0.5 {
        return Err(UtError::Usage(
            "noise_rate must be finite and within 0.0..=0.5.".into(),
        ));
    }
    for line in lines {
        for word in line {
            for &idx in word {
                if idx >= inventory.len() {
                    return Err(UtError::Usage(format!(
                        "Glyph index {idx} out of bounds for inventory size {}.",
                        inventory.len()
                    )));
                }
            }
        }
    }

    let glyph_h = cfg.glyph_size_px;
    let pad = cfg.padding_px as f32;
    let glyph_gap = cfg.glyph_gap_px.max(2.0);
    let word_gap = cfg.word_gap_px.max(glyph_gap + 4.0);
    let line_gap = cfg.line_gap_px.max(4.0);

    // First pass: compute exact layout boxes in floating-point canvas coordinates.
    struct PlannedGlyph {
        glyph_idx: usize,
        line_idx: usize,
        word_idx: usize,
        order_idx: usize,
        x0: f32,
        y0: f32,
        w: f32,
        h: f32,
    }

    let mut planned: Vec<PlannedGlyph> = Vec::new();
    let mut truth_lines: Vec<Vec<Vec<String>>> = Vec::new();

    match cfg.direction {
        ScriptDirection::LeftToRight | ScriptDirection::RightToLeft => {
            let mut line_spans: Vec<f32> = Vec::with_capacity(lines.len());
            for line in lines {
                let mut span = 0.0f32;
                let non_empty_words: Vec<&Vec<usize>> =
                    line.iter().filter(|w| !w.is_empty()).collect();
                for (wi, word) in non_empty_words.iter().enumerate() {
                    if wi > 0 {
                        span += word_gap;
                    }
                    for (gi, &idx) in word.iter().enumerate() {
                        if gi > 0 {
                            span += glyph_gap;
                        }
                        span += glyph_h * inventory[idx].aspect_width.clamp(0.45, 1.8);
                    }
                }
                line_spans.push(span);
            }
            let max_span = line_spans.iter().copied().fold(0.0f32, f32::max);
            let mut order_idx = 0usize;

            for (li, line) in lines.iter().enumerate() {
                let y0 = pad + li as f32 * (glyph_h + line_gap);
                let mut cursor_x = if cfg.direction == ScriptDirection::LeftToRight {
                    pad
                } else {
                    pad + max_span
                };
                let mut line_truth = Vec::new();
                for (word_idx, word) in line.iter().filter(|w| !w.is_empty()).enumerate() {
                    if word_idx > 0 {
                        if cfg.direction == ScriptDirection::LeftToRight {
                            cursor_x += word_gap;
                        } else {
                            cursor_x -= word_gap;
                        }
                    }
                    let mut word_truth = Vec::new();
                    for (gi, &idx) in word.iter().enumerate() {
                        if gi > 0 {
                            if cfg.direction == ScriptDirection::LeftToRight {
                                cursor_x += glyph_gap;
                            } else {
                                cursor_x -= glyph_gap;
                            }
                        }
                        let gw = glyph_h * inventory[idx].aspect_width.clamp(0.45, 1.8);
                        let x0 = if cfg.direction == ScriptDirection::LeftToRight {
                            let x = cursor_x;
                            cursor_x += gw;
                            x
                        } else {
                            cursor_x -= gw;
                            cursor_x
                        };
                        planned.push(PlannedGlyph {
                            glyph_idx: idx,
                            line_idx: li,
                            word_idx,
                            order_idx,
                            x0,
                            y0,
                            w: gw,
                            h: glyph_h,
                        });
                        word_truth.push(inventory[idx].id.clone());
                        order_idx += 1;
                    }
                    line_truth.push(word_truth);
                }
                truth_lines.push(line_truth);
            }
        }
        ScriptDirection::TopToBottom => {
            let max_col_w = inventory
                .iter()
                .map(|g| glyph_h * g.aspect_width.clamp(0.45, 1.8))
                .fold(glyph_h, f32::max);
            let mut order_idx = 0usize;
            for (ci, col) in lines.iter().enumerate() {
                let col_x = pad + ci as f32 * (max_col_w + line_gap);
                let mut cursor_y = pad;
                let mut col_truth = Vec::new();
                for (word_idx, word) in col.iter().filter(|w| !w.is_empty()).enumerate() {
                    if word_idx > 0 {
                        cursor_y += word_gap;
                    }
                    let mut word_truth = Vec::new();
                    for (gi, &idx) in word.iter().enumerate() {
                        if gi > 0 {
                            cursor_y += glyph_gap;
                        }
                        let gw = glyph_h * inventory[idx].aspect_width.clamp(0.45, 1.8);
                        let x0 = col_x + (max_col_w - gw) * 0.5;
                        let y0 = cursor_y;
                        cursor_y += glyph_h;
                        planned.push(PlannedGlyph {
                            glyph_idx: idx,
                            line_idx: ci,
                            word_idx,
                            order_idx,
                            x0,
                            y0,
                            w: gw,
                            h: glyph_h,
                        });
                        word_truth.push(inventory[idx].id.clone());
                        order_idx += 1;
                    }
                    col_truth.push(word_truth);
                }
                truth_lines.push(col_truth);
            }
        }
    }

    let max_x = planned
        .iter()
        .map(|g| g.x0 + g.w)
        .fold(0.0f32, f32::max)
        .ceil() as u32;
    let max_y = planned
        .iter()
        .map(|g| g.y0 + g.h)
        .fold(0.0f32, f32::max)
        .ceil() as u32;
    let width = max_x.saturating_add(cfg.padding_px);
    let height = max_y.saturating_add(cfg.padding_px);
    let total_pixels = checked_pixel_count(width, height)?;

    let mut coverage = vec![0.0f32; total_pixels];
    let mut truth_glyphs = Vec::with_capacity(planned.len());
    let jitter_amp = cfg.jitter_px.clamp(0.0, glyph_h * 0.14);

    for item in &planned {
        let mut rng = splitmix64(
            cfg.seed
                ^ (item.order_idx as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
                ^ (item.glyph_idx as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9),
        );
        let spec = &inventory[item.glyph_idx];
        let bbox = rasterize_glyph_into_coverage(
            &mut coverage,
            width,
            height,
            spec,
            item.x0,
            item.y0,
            item.w,
            item.h,
            cfg.stroke_width_px,
            jitter_amp,
            &mut rng,
        );
        truth_glyphs.push(RenderedGlyphTruth {
            glyph_id: spec.id.clone(),
            line_idx: item.line_idx,
            word_idx: item.word_idx,
            order_idx: item.order_idx,
            x: bbox.0,
            y: bbox.1,
            w: bbox.2,
            h: bbox.3,
        });
    }

    let mut pixels = vec![0u8; total_pixels];
    let mut noise_rng = splitmix64(cfg.seed ^ 0xD1B5_4A32_D192_ED03);
    for (i, &cov) in coverage.iter().enumerate() {
        let base = if cfg.invert_polarity {
            (cov.clamp(0.0, 1.0) * 255.0).round() as u8
        } else {
            ((1.0 - cov.clamp(0.0, 1.0)) * 255.0).round() as u8
        };
        let px = if cfg.noise_rate > 0.0 && next_f64(&mut noise_rng) < cfg.noise_rate {
            if next_f64(&mut noise_rng) < 0.5 {
                (next_f64(&mut noise_rng) * 35.0) as u8
            } else {
                255 - (next_f64(&mut noise_rng) * 35.0) as u8
            }
        } else {
            base
        };
        pixels[i] = px;
    }

    Ok(RenderedSheet {
        image: GrayImage {
            width,
            height,
            pixels,
        },
        truth_glyphs,
        truth_lines,
    })
}

#[allow(clippy::too_many_arguments)]
fn rasterize_glyph_into_coverage(
    coverage: &mut [f32],
    img_w: u32,
    img_h: u32,
    spec: &GlyphSpec,
    x0: f32,
    y0: f32,
    w: f32,
    h: f32,
    stroke_w: f32,
    jitter_amp: f32,
    rng: &mut u64,
) -> (u32, u32, u32, u32) {
    let half_w = stroke_w * 0.5;
    let margin = (half_w + jitter_amp + 2.0).ceil() as i32;
    let min_px = ((x0.floor() as i32) - margin).max(0) as u32;
    let min_py = ((y0.floor() as i32) - margin).max(0) as u32;
    let max_px = (((x0 + w).ceil() as i32) + margin).min(img_w as i32 - 1) as u32;
    let max_py = (((y0 + h).ceil() as i32) + margin).min(img_h as i32 - 1) as u32;

    let jitter_pt = |nx: f32, ny: f32, r: &mut u64| -> (f32, f32) {
        let jx = if jitter_amp > 0.0 {
            (next_f64(r) as f32 * 2.0 - 1.0) * jitter_amp
        } else {
            0.0
        };
        let jy = if jitter_amp > 0.0 {
            (next_f64(r) as f32 * 2.0 - 1.0) * jitter_amp
        } else {
            0.0
        };
        let px = (x0 + nx * w + jx).clamp(x0 + 1.0, x0 + w - 1.0);
        let py = (y0 + ny * h + jy).clamp(y0 + 1.0, y0 + h - 1.0);
        (px, py)
    };

    // Expand strokes into concrete pixel-space segments, circles, arcs, and dots with shared
    // vertex jitter for watertight loops and polylines.
    let mut segments: Vec<((f32, f32), (f32, f32))> = Vec::new();
    let mut circles: Vec<(f32, f32, f32, f32)> = Vec::new();
    let mut arcs: Vec<(f32, f32, f32, f32, f32, f32)> = Vec::new();
    let mut dots: Vec<(f32, f32, f32)> = Vec::new();

    for stroke in &spec.strokes {
        match stroke {
            GlyphStroke::Line {
                x0: ax,
                y0: ay,
                x1: bx,
                y1: by,
            } => {
                let p0 = jitter_pt(*ax, *ay, rng);
                let p1 = jitter_pt(*bx, *by, rng);
                segments.push((p0, p1));
            }
            GlyphStroke::Polyline { points } => {
                let pts: Vec<(f32, f32)> = points
                    .iter()
                    .map(|&(px, py)| jitter_pt(px, py, rng))
                    .collect();
                for pair in pts.windows(2) {
                    segments.push((pair[0], pair[1]));
                }
            }
            GlyphStroke::Loop { points } => {
                let pts: Vec<(f32, f32)> = points
                    .iter()
                    .map(|&(px, py)| jitter_pt(px, py, rng))
                    .collect();
                for i in 0..pts.len() {
                    let next = pts[(i + 1) % pts.len()];
                    segments.push((pts[i], next));
                }
            }
            GlyphStroke::Circle { cx, cy, rx, ry } => {
                let (pcx, pcy) = jitter_pt(*cx, *cy, rng);
                circles.push((pcx, pcy, (*rx * w).max(2.0), (*ry * h).max(2.0)));
            }
            GlyphStroke::Arc {
                cx,
                cy,
                rx,
                ry,
                start_rad,
                end_rad,
            } => {
                let (pcx, pcy) = jitter_pt(*cx, *cy, rng);
                arcs.push((
                    pcx,
                    pcy,
                    (*rx * w).max(2.0),
                    (*ry * h).max(2.0),
                    *start_rad,
                    *end_rad,
                ));
            }
            GlyphStroke::Dot { cx, cy, radius } => {
                let (pcx, pcy) = jitter_pt(*cx, *cy, rng);
                dots.push((pcx, pcy, (*radius * w.min(h)).max(1.5)));
            }
        }
    }

    let mut box_min_x = img_w;
    let mut box_min_y = img_h;
    let mut box_max_x = 0u32;
    let mut box_max_y = 0u32;

    for py in min_py..=max_py {
        for px in min_px..=max_px {
            let cx = px as f32 + 0.5;
            let cy = py as f32 + 0.5;
            let mut local_cov = 0.0f32;

            for &(p0, p1) in &segments {
                let d = dist_point_to_segment(cx, cy, p0, p1);
                local_cov = local_cov.max(stroke_coverage(d, half_w));
            }
            for &(ecx, ecy, rx, ry) in &circles {
                let d = dist_point_to_ellipse(cx, cy, ecx, ecy, rx, ry);
                local_cov = local_cov.max(stroke_coverage(d, half_w));
            }
            for &(ecx, ecy, rx, ry, a0, a1) in &arcs {
                let d = dist_point_to_ellipse_arc(cx, cy, ecx, ecy, rx, ry, a0, a1);
                local_cov = local_cov.max(stroke_coverage(d, half_w));
            }
            for &(dcx, dcy, rad) in &dots {
                let d = ((cx - dcx).hypot(cy - dcy) - rad).max(0.0);
                local_cov = local_cov.max(stroke_coverage(d, 0.45));
            }

            if local_cov > 0.0 {
                let idx = (py as usize) * (img_w as usize) + (px as usize);
                if local_cov > coverage[idx] {
                    coverage[idx] = local_cov;
                }
                if local_cov >= 0.40 {
                    box_min_x = box_min_x.min(px);
                    box_min_y = box_min_y.min(py);
                    box_max_x = box_max_x.max(px);
                    box_max_y = box_max_y.max(py);
                }
            }
        }
    }

    if box_max_x >= box_min_x && box_max_y >= box_min_y {
        (
            box_min_x,
            box_min_y,
            box_max_x - box_min_x + 1,
            box_max_y - box_min_y + 1,
        )
    } else {
        (
            x0.round().max(0.0) as u32,
            y0.round().max(0.0) as u32,
            w.round().max(1.0) as u32,
            h.round().max(1.0) as u32,
        )
    }
}

fn stroke_coverage(dist: f32, half_w: f32) -> f32 {
    if dist <= half_w - 0.35 {
        1.0
    } else if dist < half_w + 0.75 {
        ((half_w + 0.75 - dist) / 1.1).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn dist_point_to_segment(px: f32, py: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    let len_sq = dx * dx + dy * dy;
    if len_sq <= 1e-6 {
        return (px - a.0).hypot(py - a.1);
    }
    let t = (((px - a.0) * dx + (py - a.1) * dy) / len_sq).clamp(0.0, 1.0);
    let proj_x = a.0 + t * dx;
    let proj_y = a.1 + t * dy;
    (px - proj_x).hypot(py - proj_y)
}

fn dist_point_to_ellipse(px: f32, py: f32, cx: f32, cy: f32, rx: f32, ry: f32) -> f32 {
    // Sample 32-segment closed polygonal approximation for exact Euclidean distance even for eccentric ellipses.
    let steps = 32usize;
    let mut best = f32::INFINITY;
    let mut prev = (cx + rx, cy);
    for s in 1..=steps {
        let ang = (s as f32 / steps as f32) * 2.0 * std::f32::consts::PI;
        let cur = (cx + rx * ang.cos(), cy + ry * ang.sin());
        best = best.min(dist_point_to_segment(px, py, prev, cur));
        prev = cur;
    }
    best
}

#[allow(clippy::too_many_arguments)]
fn dist_point_to_ellipse_arc(
    px: f32,
    py: f32,
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    start_rad: f32,
    end_rad: f32,
) -> f32 {
    let steps = 28usize;
    let mut best = f32::INFINITY;
    let mut prev = (cx + rx * start_rad.cos(), cy + ry * start_rad.sin());
    for s in 1..=steps {
        let frac = s as f32 / steps as f32;
        let ang = start_rad + (end_rad - start_rad) * frac;
        let cur = (cx + rx * ang.cos(), cy + ry * ang.sin());
        best = best.min(dist_point_to_segment(px, py, prev, cur));
        prev = cur;
    }
    best
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

fn next_f64(state: &mut u64) -> f64 {
    *state = splitmix64(*state);
    ((*state >> 11) as f64) / ((1u64 << 53) as f64)
}

// ============================================================================
// 3. Visual Script Segmentation, Layout & Unsupervised Clustering
// ============================================================================

/// Detected foreground/background polarity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InkPolarity {
    DarkOnLight,
    LightOnDark,
}

/// Detected primary line/column layout axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineMode {
    Horizontal,
    VerticalColumns,
}

/// Horizontal reading-order configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HorizontalReadingOrder {
    /// Default LeftToRight unless lines clearly share a tight right margin with ragged left edges.
    Auto,
    LeftToRight,
    RightToLeft,
}

/// Heuristic typological classification based on unsupervised allograph cluster count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptClassEstimate {
    Abstained,
    Abjad,
    Alphabet,
    Abugida,
    Syllabary,
    Logography,
}

/// Stateless typological script-class heuristic estimator from unsupervised sign inventory size.
pub struct ScriptClassEstimator;

impl ScriptClassEstimator {
    /// Classify script family roughly from unique allograph cluster count (`K`).
    pub fn classify_by_cluster_count(unique_clusters: usize) -> ScriptClassEstimate {
        match unique_clusters {
            0 => ScriptClassEstimate::Abstained,
            1..=20 => ScriptClassEstimate::Abjad,
            21..=42 => ScriptClassEstimate::Alphabet,
            43..=75 => ScriptClassEstimate::Abugida,
            76..=220 => ScriptClassEstimate::Syllabary,
            _ => ScriptClassEstimate::Logography,
        }
    }
}

/// Configuration for pure-Rust visual script segmentation and clustering.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VisualScriptConfig {
    /// Minimum pixel area to survive raw noise speckle filtering.
    pub min_speckle_area: u32,
    /// Maximum component bounding-box area fraction of the canvas before frame rejection.
    pub max_component_area_ratio: f64,
    /// Minimum surviving glyph components required before abstaining.
    pub min_glyph_count: usize,
    /// Normalized feature chord-distance threshold for UPGMA allograph clustering.
    pub cluster_distance_threshold: f64,
    /// Horizontal reading order override or `Auto`.
    pub horizontal_order: HorizontalReadingOrder,
    /// Tukey IQR multiplier used as fallback when gaps are unimodal.
    pub word_gap_iqr_multiplier: f64,
}

impl Default for VisualScriptConfig {
    fn default() -> Self {
        Self {
            min_speckle_area: 6,
            max_component_area_ratio: 0.25,
            min_glyph_count: 3,
            cluster_distance_threshold: 0.34,
            horizontal_order: HorizontalReadingOrder::Auto,
            word_gap_iqr_multiplier: 1.5,
        }
    }
}

/// Segmented & clustered glyph bounding box emitted in reading order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GlyphBox {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub line_idx: usize,
    pub word_idx: usize,
    pub order_idx: usize,
    pub cluster_id: String,
    pub area: u32,
    pub centroid_x: f64,
    pub centroid_y: f64,
    pub aspect_ratio: f64,
    pub euler_holes: usize,
}

/// Ordered word segment containing its bounding box and assigned cluster IDs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VisualWord {
    pub line_idx: usize,
    pub word_idx: usize,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub glyph_clusters: Vec<String>,
}

/// Ordered line (or vertical column) containing segmented words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VisualLine {
    pub line_idx: usize,
    pub words: Vec<VisualWord>,
}

/// Full visual script segmentation, layout, clustering, and distributional profile report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VisualScriptReport {
    pub abstained: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub abstention_reason: Option<String>,
    pub ink_polarity: InkPolarity,
    pub otsu_threshold: u8,
    #[serde(default)]
    pub estimated_skew_deg: f64,
    #[serde(default)]
    pub binarization_mode: String,
    pub line_mode: LineMode,
    pub detected_direction: ScriptDirection,
    pub word_gap_threshold_px: f64,
    pub unique_cluster_count: usize,
    pub glyphs: Vec<GlyphBox>,
    pub lines: Vec<VisualLine>,
    /// Unambiguous transcript: lines separated by `"\n"`, words by `" "`, intra-word glyphs by `"-"`.
    pub glyph_transcript: String,
    pub script_class: ScriptClassEstimate,
    pub unigram_entropy_bits: f64,
    pub conditional_bigram_entropy_bits: f64,
    pub zipf_slope: f64,
    pub entropy_profile: ScriptEntropyProfile,
}

#[derive(Debug, Clone)]
struct RawComponent {
    id: u32,
    min_x: u32,
    min_y: u32,
    max_x: u32,
    max_y: u32,
    area: u32,
    sum_x: u64,
    sum_y: u64,
    touches_border: bool,
    deg4_ge2: u32,
    deg4_ge3: u32,
}

impl RawComponent {
    fn width(&self) -> u32 {
        self.max_x - self.min_x + 1
    }

    fn height(&self) -> u32 {
        self.max_y - self.min_y + 1
    }
}

#[derive(Debug, Clone)]
struct MergedGlyph {
    component_ids: Vec<u32>,
    min_x: u32,
    min_y: u32,
    max_x: u32,
    max_y: u32,
    area: u32,
    sum_x: u64,
    sum_y: u64,
    line_idx: usize,
    word_idx: usize,
    order_idx: usize,
}

impl MergedGlyph {
    fn from_raw(c: &RawComponent) -> Self {
        Self {
            component_ids: vec![c.id],
            min_x: c.min_x,
            min_y: c.min_y,
            max_x: c.max_x,
            max_y: c.max_y,
            area: c.area,
            sum_x: c.sum_x,
            sum_y: c.sum_y,
            line_idx: 0,
            word_idx: 0,
            order_idx: 0,
        }
    }

    fn merge_with(&mut self, other: &Self) {
        self.component_ids.extend_from_slice(&other.component_ids);
        self.min_x = self.min_x.min(other.min_x);
        self.min_y = self.min_y.min(other.min_y);
        self.max_x = self.max_x.max(other.max_x);
        self.max_y = self.max_y.max(other.max_y);
        self.area += other.area;
        self.sum_x += other.sum_x;
        self.sum_y += other.sum_y;
    }

    fn width(&self) -> u32 {
        self.max_x - self.min_x + 1
    }

    fn height(&self) -> u32 {
        self.max_y - self.min_y + 1
    }

    fn centroid_x(&self) -> f64 {
        self.sum_x as f64 / self.area.max(1) as f64
    }

    fn centroid_y(&self) -> f64 {
        self.sum_y as f64 / self.area.max(1) as f64
    }
}

/// Segment an unknown-script grayscale raster into reading-order lines/columns, words, and
/// unsupervised glyph allograph clusters without using any ground-truth label information.
pub fn analyze_visual_script(
    image: &GrayImage,
    cfg: &VisualScriptConfig,
) -> UtResult<VisualScriptReport> {
    image.validate()?;

    let empty_report = |polarity: InkPolarity,
                        thr: u8,
                        skew_deg: f64,
                        bin_mode: &str,
                        reason: String|
     -> VisualScriptReport {
        let empty_seqs: Vec<&[String]> = Vec::new();
        VisualScriptReport {
            abstained: true,
            abstention_reason: Some(reason),
            ink_polarity: polarity,
            otsu_threshold: thr,
            estimated_skew_deg: skew_deg,
            binarization_mode: bin_mode.to_owned(),
            line_mode: LineMode::Horizontal,
            detected_direction: ScriptDirection::LeftToRight,
            word_gap_threshold_px: 0.0,
            unique_cluster_count: 0,
            glyphs: Vec::new(),
            lines: Vec::new(),
            glyph_transcript: String::new(),
            script_class: ScriptClassEstimate::Abstained,
            unigram_entropy_bits: 0.0,
            conditional_bigram_entropy_bits: 0.0,
            zipf_slope: 0.0,
            entropy_profile: analyze_script_profile(&empty_seqs),
        }
    };

    // Step 1: Contrast check.
    let (min_px, max_px) = image
        .pixels
        .iter()
        .fold((255u8, 0u8), |(lo, hi), &v| (lo.min(v), hi.max(v)));
    if max_px.saturating_sub(min_px) < 12 {
        return Ok(empty_report(
            InkPolarity::DarkOnLight,
            128,
            0.0,
            "none",
            "Uniform or blank canvas with insufficient grayscale contrast (<12 levels).".into(),
        ));
    }

    // Step 2: Preliminary adaptive binarization + frame exclusion + projection-profile deskew.
    let min_speckle = cfg.min_speckle_area.max(2);
    let mut active_bin = match select_binarization(image, cfg) {
        Ok(b) => b,
        Err(fail) => {
            return Ok(empty_report(
                fail.polarity,
                fail.otsu_threshold,
                0.0,
                fail.mode,
                fail.reason,
            ));
        }
    };

    let (estimated_skew_deg, apply_deskew) = estimate_skew_angle_deg(
        &active_bin.fg_mask,
        &active_bin.labels,
        &active_bin.is_frame,
        image.width,
        image.height,
        min_speckle,
    );

    let deskewed_storage: Option<GrayImage> = if apply_deskew {
        Some(rotate_gray_bilinear(image, -estimated_skew_deg))
    } else {
        None
    };
    let working_image = deskewed_storage.as_ref().unwrap_or(image);

    if deskewed_storage.is_some() {
        active_bin = match select_binarization(working_image, cfg) {
            Ok(b) => b,
            Err(fail) => {
                return Ok(empty_report(
                    fail.polarity,
                    fail.otsu_threshold,
                    estimated_skew_deg,
                    fail.mode,
                    fail.reason,
                ));
            }
        };
    }

    let ink_polarity = active_bin.polarity;
    let otsu_threshold = active_bin.otsu_threshold;
    let binarization_mode = active_bin.mode;
    let labels = active_bin.labels;
    let is_frame = active_bin.is_frame;

    let total_px = working_image.pixels.len();
    let img_area = total_px as f64;
    let max_comp_bbox_area = (img_area * cfg.max_component_area_ratio.clamp(0.05, 0.8)).max(64.0);

    let filtered: Vec<RawComponent> = active_bin
        .raw_components
        .into_iter()
        .enumerate()
        .filter(|(idx, c)| {
            if is_frame.get(*idx).copied().unwrap_or(false) {
                return false;
            }
            let bbox_area = (c.width() as f64) * (c.height() as f64);
            let not_spanning = c.width() < (working_image.width as f32 * 0.78) as u32
                || c.height() < (working_image.height as f32 * 0.78) as u32;
            c.area >= min_speckle
                && (c.width() >= 3 || c.height() >= 3)
                && bbox_area <= max_comp_bbox_area
                && not_spanning
        })
        .map(|(_, c)| c)
        .collect();

    if filtered.len() < cfg.min_glyph_count {
        return Ok(empty_report(
            ink_polarity,
            otsu_threshold,
            estimated_skew_deg,
            binarization_mode,
            format!(
                "Insufficient valid glyph-sized components after speckle rejection ({} < {}).",
                filtered.len(),
                cfg.min_glyph_count
            ),
        ));
    }

    // Step 3: Separate large anchor bodies vs small satellite parts/diacritics & noise blobs.
    let body_candidates: Vec<&RawComponent> = filtered
        .iter()
        .filter(|c| c.area >= 16 && c.width().max(c.height()) >= 7)
        .collect();
    if body_candidates.len() < cfg.min_glyph_count {
        return Ok(empty_report(
            ink_polarity,
            otsu_threshold,
            estimated_skew_deg,
            binarization_mode,
            "No coherent glyph bodies detected (only tiny speckle fragments).".into(),
        ));
    }

    let mut widths: Vec<f64> = body_candidates.iter().map(|c| c.width() as f64).collect();
    let mut heights: Vec<f64> = body_candidates.iter().map(|c| c.height() as f64).collect();
    let mut areas: Vec<f64> = body_candidates.iter().map(|c| c.area as f64).collect();
    let ref_w = percentile(&mut widths, 0.75).max(6.0);
    let ref_h = percentile(&mut heights, 0.75).max(6.0);
    let med_area = percentile(&mut areas, 0.50).max(16.0);

    // Check foreground energy capture using non-frame foreground pixels so giant container borders
    // do not trigger false speckle-soup abstentions.
    let non_frame_fg = active_bin.non_frame_fg;
    let body_ink: usize = body_candidates.iter().map(|c| c.area as usize).sum();
    let body_fg_share = body_ink as f64 / non_frame_fg.max(1) as f64;
    if non_frame_fg > 200 && body_fg_share < 0.28 {
        return Ok(empty_report(
            ink_polarity,
            otsu_threshold,
            estimated_skew_deg,
            binarization_mode,
            format!(
                "Pathological speckle soup: candidate bodies capture only {:.1}% of foreground pixels.",
                body_fg_share * 100.0
            ),
        ));
    }

    // Anchor threshold: components that are substantive parts (>= 22% median area and >= 45% ref span)
    // vs small diacritic dots/ticks that only survive if attached to a nearby anchor.
    let anchor_min_area = (med_area * 0.22).clamp(16.0, 40.0) as u32;
    let mut anchors: Vec<MergedGlyph> = Vec::new();
    let mut satellites: Vec<MergedGlyph> = Vec::new();
    for c in &filtered {
        if c.area >= anchor_min_area
            && (c.width().max(c.height()) as f64) >= 0.40 * ref_w.min(ref_h)
        {
            anchors.push(MergedGlyph::from_raw(c));
        } else {
            satellites.push(MergedGlyph::from_raw(c));
        }
    }

    if anchors.len() < cfg.min_glyph_count || anchors.len() > MAX_GLYPHS_TOTAL {
        return Ok(empty_report(
            ink_polarity,
            otsu_threshold,
            estimated_skew_deg,
            binarization_mode,
            format!(
                "Anchor component count ({}) outside valid script bounds ({}..={MAX_GLYPHS_TOTAL}).",
                anchors.len(),
                cfg.min_glyph_count
            ),
        ));
    }

    // Step 4: Infer Horizontal lines vs VerticalColumns from non-frame ink & anchor geometry.
    let clean_fg: Vec<bool> = labels
        .iter()
        .map(|&lbl| lbl != 0 && !is_frame.get((lbl - 1) as usize).copied().unwrap_or(false))
        .collect();
    let line_mode = infer_line_mode(
        &anchors,
        &clean_fg,
        working_image.width,
        working_image.height,
        ref_w,
        ref_h,
    );

    // Merge multi-part stacked/side components and small diacritic dots cleanly without crossing glyph boundaries.
    let mut glyphs = merge_multipart_glyphs(anchors, satellites, line_mode, ref_w, ref_h);

    // Re-evaluate post-merge reference dimensions & minimum count.
    if glyphs.len() < cfg.min_glyph_count {
        return Ok(empty_report(
            ink_polarity,
            otsu_threshold,
            estimated_skew_deg,
            binarization_mode,
            "Insufficient merged glyph components for script analysis.".into(),
        ));
    }
    let mut merged_w: Vec<f64> = glyphs.iter().map(|g| g.width() as f64).collect();
    let mut merged_h: Vec<f64> = glyphs.iter().map(|g| g.height() as f64).collect();
    let final_ref_w = percentile(&mut merged_w, 0.75).max(6.0);
    let final_ref_h = percentile(&mut merged_h, 0.75).max(6.0);

    // Step 5: Cluster into ordered lines/columns & validate spatial line coherence (reject 2D random soups!).
    let (ordered_lines, detected_direction, line_residual) = cluster_and_order_lines(
        &mut glyphs,
        line_mode,
        cfg.horizontal_order,
        final_ref_w,
        final_ref_h,
    );

    if ordered_lines.is_empty() || line_residual > 0.42 {
        return Ok(empty_report(
            ink_polarity,
            otsu_threshold,
            estimated_skew_deg,
            binarization_mode,
            format!(
                "No coherent line or column alignment detected (orthogonal residual={line_residual:.3})."
            ),
        ));
    }

    // Guard against random 2D Poisson clutter whose components have wildly erratic sizes/areas.
    let mut final_areas: Vec<f64> = glyphs.iter().map(|g| g.area as f64).collect();
    let area_q1 = percentile(&mut final_areas, 0.25);
    let area_q3 = percentile(&mut final_areas, 0.75);
    let area_med = percentile(&mut final_areas, 0.50).max(1.0);
    if (area_q3 - area_q1) / area_med > 2.2 && line_residual > 0.25 {
        return Ok(empty_report(
            ink_polarity,
            otsu_threshold,
            estimated_skew_deg,
            binarization_mode,
            "Incoherent component size variance and weak spatial alignment (noise guard).".into(),
        ));
    }

    // Step 6: Adaptive intra-word vs inter-word spacing threshold & word assignment.
    let typical_span = match line_mode {
        LineMode::Horizontal => final_ref_w,
        LineMode::VerticalColumns => final_ref_h,
    };
    let word_gap_threshold_px = segment_words_in_lines(
        &mut glyphs,
        &ordered_lines,
        line_mode,
        detected_direction,
        typical_span,
        cfg.word_gap_iqr_multiplier,
    );

    // Sort `glyphs` into canonical reading order (line_idx, word_idx, order_idx).
    glyphs.sort_by_key(|g| g.order_idx);

    // Step 7: Extract shift- & scale-normalized 16x16 + Sobel HOG + Euler descriptors, then cluster.
    let descriptors: Vec<GlyphDescriptor> = glyphs
        .iter()
        .map(|g| extract_glyph_descriptor(g, &labels, working_image.width))
        .collect();

    let raw_clusters = cluster_glyph_descriptors(
        &descriptors,
        cfg.cluster_distance_threshold.clamp(0.08, 0.90),
    );

    // Map raw cluster IDs deterministically to `G00`, `G01`, ... in first reading-order appearance.
    let mut remap: BTreeMap<usize, String> = BTreeMap::new();
    let mut cluster_ids: Vec<String> = Vec::with_capacity(glyphs.len());
    for &cid in &raw_clusters {
        let next_num = remap.len();
        let lbl = remap
            .entry(cid)
            .or_insert_with(|| format!("G{next_num:02}"))
            .clone();
        cluster_ids.push(lbl);
    }
    let unique_cluster_count = remap.len();

    // Step 8: Emit ordered GlyphBox, VisualLine/VisualWord, transcript string & distributional stats.
    let mut out_glyphs = Vec::with_capacity(glyphs.len());
    for (i, g) in glyphs.iter().enumerate() {
        let w = g.width();
        let h = g.height();
        out_glyphs.push(GlyphBox {
            x: g.min_x,
            y: g.min_y,
            w,
            h,
            line_idx: g.line_idx,
            word_idx: g.word_idx,
            order_idx: g.order_idx,
            cluster_id: cluster_ids[i].clone(),
            area: g.area,
            centroid_x: g.centroid_x(),
            centroid_y: g.centroid_y(),
            aspect_ratio: w as f64 / h.max(1) as f64,
            euler_holes: descriptors[i].euler_holes,
        });
    }

    let (lines, glyph_transcript, line_token_seqs) = build_lines_and_transcript(&out_glyphs);
    let seq_refs: Vec<&[String]> = line_token_seqs.iter().map(Vec::as_slice).collect();
    let entropy_profile = analyze_script_profile(&seq_refs);
    let (unigram_entropy_bits, conditional_bigram_entropy_bits, zipf_slope) =
        compute_direct_script_stats(&line_token_seqs);

    let script_class = ScriptClassEstimator::classify_by_cluster_count(unique_cluster_count);

    Ok(VisualScriptReport {
        abstained: false,
        abstention_reason: None,
        ink_polarity,
        otsu_threshold,
        estimated_skew_deg,
        binarization_mode: binarization_mode.to_owned(),
        line_mode,
        detected_direction,
        word_gap_threshold_px,
        unique_cluster_count,
        glyphs: out_glyphs,
        lines,
        glyph_transcript,
        script_class,
        unigram_entropy_bits,
        conditional_bigram_entropy_bits,
        zipf_slope,
        entropy_profile,
    })
}

struct SelectedBinarization {
    mode: &'static str,
    polarity: InkPolarity,
    otsu_threshold: u8,
    fg_mask: Vec<bool>,
    labels: Vec<u32>,
    raw_components: Vec<RawComponent>,
    is_frame: Vec<bool>,
    non_frame_fg: usize,
    score: f64,
}

struct BinarizationFailure {
    mode: &'static str,
    polarity: InkPolarity,
    otsu_threshold: u8,
    reason: String,
}

struct TileIllumStats {
    p15_range: f64,
    p15_std: f64,
    p85_range: f64,
    p85_std: f64,
}

fn select_binarization(
    image: &GrayImage,
    cfg: &VisualScriptConfig,
) -> Result<SelectedBinarization, BinarizationFailure> {
    let w = image.width as usize;
    let h = image.height as usize;
    let total_px = image.pixels.len();
    let (otsu_threshold, otsu_sep) = compute_otsu_threshold(&image.pixels);
    let dark_count = image
        .pixels
        .iter()
        .filter(|&&v| v <= otsu_threshold)
        .count();
    let otsu_polarity = if dark_count * 2 <= total_px {
        InkPolarity::DarkOnLight
    } else {
        InkPolarity::LightOnDark
    };
    let otsu_fg: Vec<bool> = image
        .pixels
        .iter()
        .map(|&v| match otsu_polarity {
            InkPolarity::DarkOnLight => v <= otsu_threshold,
            InkPolarity::LightOnDark => v > otsu_threshold,
        })
        .collect();
    let otsu_fg_frac = otsu_fg.iter().filter(|&&b| b).count() as f64 / total_px.max(1) as f64;

    let illum = compute_tile_illumination_stats(&image.pixels, w, h);
    let (bg_spread, bg_std) = match otsu_polarity {
        InkPolarity::DarkOnLight => (illum.p85_range, illum.p85_std),
        InkPolarity::LightOnDark => (illum.p15_range, illum.p15_std),
    };

    // Evaluate Otsu candidate first; on crisp uniform images without frames it returns immediately.
    let otsu_eval = evaluate_binarization_candidate(
        "otsu",
        otsu_polarity,
        otsu_threshold,
        otsu_fg,
        image,
        cfg,
        false,
    );

    let otsu_has_frame = match &otsu_eval {
        Ok(cand) => cand.is_frame.iter().any(|&f| f),
        Err(_) => true,
    };
    let uniform_illumination = bg_spread <= 28.0 && bg_std <= 9.0;

    if uniform_illumination
        && otsu_sep >= 0.65
        && otsu_fg_frac <= 0.42
        && !otsu_has_frame
        && let Ok(cand) = otsu_eval
    {
        return Ok(cand);
    }

    // Uneven illumination, framed screenshot, or low Otsu separability: evaluate Sauvola in O(W*H).
    let (ii, ii2) = compute_integral_images(&image.pixels, w, h);
    let minor_dim = w.min(h);
    let window = ((minor_dim / 11).clamp(15, 61)) | 1;
    let sauvola_k = 0.28;
    let sauvola_r = 128.0;

    let sau_dark_fg = binarize_sauvola(
        &image.pixels,
        &ii,
        &ii2,
        w,
        h,
        window,
        sauvola_k,
        sauvola_r,
        InkPolarity::DarkOnLight,
    );
    let sau_light_fg = binarize_sauvola(
        &image.pixels,
        &ii,
        &ii2,
        w,
        h,
        window,
        sauvola_k,
        sauvola_r,
        InkPolarity::LightOnDark,
    );

    let uneven_or_framed = !uniform_illumination || otsu_has_frame || otsu_sep < 0.55;
    let sau_dark_eval = evaluate_binarization_candidate(
        "sauvola_dark_on_light",
        InkPolarity::DarkOnLight,
        otsu_threshold,
        sau_dark_fg,
        image,
        cfg,
        uneven_or_framed,
    );
    let sau_light_eval = evaluate_binarization_candidate(
        "sauvola_light_on_dark",
        InkPolarity::LightOnDark,
        otsu_threshold,
        sau_light_fg,
        image,
        cfg,
        uneven_or_framed,
    );

    let mut best: Option<SelectedBinarization> = None;
    for cand in [otsu_eval, sau_dark_eval, sau_light_eval]
        .into_iter()
        .flatten()
    {
        let replace = match &best {
            None => true,
            Some(prev) => cand.score > prev.score,
        };
        if replace {
            best = Some(cand);
        }
    }

    if let Some(winner) = best {
        return Ok(winner);
    }

    // All candidates failed; re-run fast Otsu failure reason cleanly.
    let otsu_fg_retry: Vec<bool> = image
        .pixels
        .iter()
        .map(|&v| match otsu_polarity {
            InkPolarity::DarkOnLight => v <= otsu_threshold,
            InkPolarity::LightOnDark => v > otsu_threshold,
        })
        .collect();
    evaluate_binarization_candidate(
        "otsu",
        otsu_polarity,
        otsu_threshold,
        otsu_fg_retry,
        image,
        cfg,
        false,
    )
}

fn evaluate_binarization_candidate(
    mode: &'static str,
    polarity: InkPolarity,
    otsu_threshold: u8,
    fg_mask: Vec<bool>,
    image: &GrayImage,
    cfg: &VisualScriptConfig,
    uneven_or_framed: bool,
) -> Result<SelectedBinarization, BinarizationFailure> {
    let total_px = image.pixels.len();
    let fg_total = fg_mask.iter().filter(|&&b| b).count();
    let raw_fg_frac = fg_total as f64 / total_px.max(1) as f64;
    if fg_total < 12 {
        return Err(BinarizationFailure {
            mode,
            polarity,
            otsu_threshold,
            reason: "Foreground ink pixel count too small (<12 pixels).".into(),
        });
    }
    if raw_fg_frac > 0.65 {
        return Err(BinarizationFailure {
            mode,
            polarity,
            otsu_threshold,
            reason: format!(
                "Foreground density too high ({:.1}%), consistent with dense noise or solid fill.",
                raw_fg_frac * 100.0
            ),
        });
    }

    let (labels, raw_components) = connected_components_8(&fg_mask, image.width, image.height);
    let img_area = total_px as f64;
    let max_comp_bbox_area = (img_area * cfg.max_component_area_ratio.clamp(0.05, 0.8)).max(64.0);
    let (is_frame, frame_ink) = identify_frame_components(
        &raw_components,
        image.width,
        image.height,
        max_comp_bbox_area,
    );

    let non_frame_fg = fg_total.saturating_sub(frame_ink);
    let non_frame_frac = non_frame_fg as f64 / total_px.max(1) as f64;
    if non_frame_fg < 12 {
        return Err(BinarizationFailure {
            mode,
            polarity,
            otsu_threshold,
            reason: "Foreground ink pixel count too small (<12 pixels) after frame exclusion."
                .into(),
        });
    }
    if non_frame_frac > 0.45 {
        return Err(BinarizationFailure {
            mode,
            polarity,
            otsu_threshold,
            reason: format!(
                "Foreground density too high ({:.1}%), consistent with dense noise or solid fill.",
                non_frame_frac * 100.0
            ),
        });
    }

    let min_speckle = cfg.min_speckle_area.max(2);
    let mut body_indices = Vec::new();
    let mut body_ink = 0usize;
    let mut body_areas = Vec::new();
    for (idx, c) in raw_components.iter().enumerate() {
        if is_frame[idx] {
            continue;
        }
        let bbox_area = (c.width() as f64) * (c.height() as f64);
        let not_spanning = c.width() < (image.width as f32 * 0.78) as u32
            || c.height() < (image.height as f32 * 0.78) as u32;
        if c.area >= min_speckle
            && (c.width() >= 3 || c.height() >= 3)
            && bbox_area <= max_comp_bbox_area
            && not_spanning
            && c.area >= 16
            && c.width().max(c.height()) >= 7
        {
            body_indices.push(idx);
            body_ink += c.area as usize;
            body_areas.push(c.area as f64);
        }
    }

    if body_indices.len() < cfg.min_glyph_count {
        return Err(BinarizationFailure {
            mode,
            polarity,
            otsu_threshold,
            reason: "No coherent glyph bodies detected (only tiny speckle fragments).".into(),
        });
    }

    let body_fg_share = body_ink as f64 / non_frame_fg.max(1) as f64;
    if non_frame_fg > 200 && body_fg_share < 0.28 {
        return Err(BinarizationFailure {
            mode,
            polarity,
            otsu_threshold,
            reason: format!(
                "Pathological speckle soup: candidate bodies capture only {:.1}% of foreground pixels.",
                body_fg_share * 100.0
            ),
        });
    }

    // Verify local ink-vs-background contrast polarity to reject inverted halo artifacts.
    let local_contrast =
        measure_body_local_contrast(image, &labels, &raw_components, &body_indices, polarity);
    if local_contrast < 18.0 {
        return Err(BinarizationFailure {
            mode,
            polarity,
            otsu_threshold,
            reason: format!(
                "Insufficient local ink-to-background polarity contrast ({local_contrast:.1})."
            ),
        });
    }

    let area_q1 = percentile(&mut body_areas.clone(), 0.25);
    let area_q3 = percentile(&mut body_areas.clone(), 0.75);
    let area_med = percentile(&mut body_areas, 0.50).max(1.0);
    let iqr_ratio = ((area_q3 - area_q1) / area_med).max(0.0);

    let count_score = (body_indices.len() as f64).min(240.0).sqrt();
    let contrast_score = (local_contrast / 128.0).clamp(0.25, 1.5);
    let share_score = body_fg_share.clamp(0.1, 1.0);
    let area_pen = 1.0 / (1.0 + 0.20 * iqr_ratio);
    let sauvola_bonus = if uneven_or_framed && mode.starts_with("sauvola") {
        1.12
    } else {
        1.0
    };
    let score = count_score * contrast_score * share_score * area_pen * sauvola_bonus;

    Ok(SelectedBinarization {
        mode,
        polarity,
        otsu_threshold,
        fg_mask,
        labels,
        raw_components,
        is_frame,
        non_frame_fg,
        score,
    })
}

fn measure_body_local_contrast(
    image: &GrayImage,
    labels: &[u32],
    raw_components: &[RawComponent],
    body_indices: &[usize],
    polarity: InkPolarity,
) -> f64 {
    if body_indices.is_empty() {
        return 0.0;
    }
    let w = image.width as isize;
    let h = image.height as isize;
    let step = (body_indices.len() / 36).max(1);
    let mut contrasts = Vec::new();

    for &idx in body_indices.iter().step_by(step) {
        let c = &raw_components[idx];
        let x0 = (c.min_x as isize - 3).max(0);
        let y0 = (c.min_y as isize - 3).max(0);
        let x1 = (c.max_x as isize + 3).min(w - 1);
        let y1 = (c.max_y as isize + 3).min(h - 1);

        let mut fg_sum = 0u64;
        let mut fg_cnt = 0u64;
        let mut bg_sum = 0u64;
        let mut bg_cnt = 0u64;

        for py in y0..=y1 {
            let row = (py as usize) * (w as usize);
            for px in x0..=x1 {
                let off = row + (px as usize);
                let px_val = u64::from(image.pixels[off]);
                let lbl = labels[off];
                if lbl == c.id {
                    fg_sum += px_val;
                    fg_cnt += 1;
                } else if lbl == 0 {
                    bg_sum += px_val;
                    bg_cnt += 1;
                }
            }
        }
        if fg_cnt > 0 && bg_cnt > 0 {
            let fg_mean = fg_sum as f64 / fg_cnt as f64;
            let bg_mean = bg_sum as f64 / bg_cnt as f64;
            let signed = match polarity {
                InkPolarity::DarkOnLight => bg_mean - fg_mean,
                InkPolarity::LightOnDark => fg_mean - bg_mean,
            };
            contrasts.push(signed);
        }
    }

    if contrasts.is_empty() {
        0.0
    } else {
        percentile(&mut contrasts, 0.50)
    }
}

fn compute_tile_illumination_stats(pixels: &[u8], width: usize, height: usize) -> TileIllumStats {
    let gx = if width >= 64 {
        4
    } else if width >= 32 {
        2
    } else {
        1
    };
    let gy = if height >= 64 {
        4
    } else if height >= 32 {
        2
    } else {
        1
    };
    if gx == 1 && gy == 1 {
        return TileIllumStats {
            p15_range: 0.0,
            p15_std: 0.0,
            p85_range: 0.0,
            p85_std: 0.0,
        };
    }

    let mut p15s = Vec::with_capacity(gx * gy);
    let mut p85s = Vec::with_capacity(gx * gy);
    for ty in 0..gy {
        let y0 = (ty * height) / gy;
        let y1 = ((ty + 1) * height) / gy;
        for tx in 0..gx {
            let x0 = (tx * width) / gx;
            let x1 = ((tx + 1) * width) / gx;
            let mut hist = [0u32; 256];
            let mut cnt = 0usize;
            for y in y0..y1 {
                let row = y * width;
                for x in x0..x1 {
                    hist[pixels[row + x] as usize] += 1;
                    cnt += 1;
                }
            }
            if cnt > 0 {
                p15s.push(hist_percentile(&hist, cnt, 0.15));
                p85s.push(hist_percentile(&hist, cnt, 0.85));
            }
        }
    }

    let (p15_range, p15_std) = range_and_std(&p15s);
    let (p85_range, p85_std) = range_and_std(&p85s);
    TileIllumStats {
        p15_range,
        p15_std,
        p85_range,
        p85_std,
    }
}

fn hist_percentile(hist: &[u32; 256], total: usize, frac: f64) -> f64 {
    let target = ((total as f64) * frac.clamp(0.0, 1.0)).ceil().max(1.0) as usize;
    let mut acc = 0usize;
    for (val, &c) in hist.iter().enumerate() {
        acc += c as usize;
        if acc >= target {
            return val as f64;
        }
    }
    255.0
}

fn range_and_std(vals: &[f64]) -> (f64, f64) {
    if vals.is_empty() {
        return (0.0, 0.0);
    }
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    let mut sum = 0.0;
    for &v in vals {
        lo = lo.min(v);
        hi = hi.max(v);
        sum += v;
    }
    let mean = sum / vals.len() as f64;
    let var = vals.iter().map(|&v| (v - mean).powi(2)).sum::<f64>() / vals.len() as f64;
    (hi - lo, var.sqrt())
}

fn compute_integral_images(pixels: &[u8], width: usize, height: usize) -> (Vec<u64>, Vec<u64>) {
    let stride = width + 1;
    let mut ii = vec![0u64; stride * (height + 1)];
    let mut ii2 = vec![0u64; stride * (height + 1)];
    for y in 0..height {
        let mut row_sum = 0u64;
        let mut row_sq = 0u64;
        let src_row = y * width;
        let prev_row = y * stride;
        let cur_row = (y + 1) * stride;
        for x in 0..width {
            let v = u64::from(pixels[src_row + x]);
            row_sum += v;
            row_sq += v * v;
            ii[cur_row + x + 1] = ii[prev_row + x + 1] + row_sum;
            ii2[cur_row + x + 1] = ii2[prev_row + x + 1] + row_sq;
        }
    }
    (ii, ii2)
}

#[allow(clippy::too_many_arguments)]
fn binarize_sauvola(
    pixels: &[u8],
    ii: &[u64],
    ii2: &[u64],
    width: usize,
    height: usize,
    window: usize,
    k: f64,
    r_norm: f64,
    polarity: InkPolarity,
) -> Vec<bool> {
    let radius = window / 2;
    let stride = width + 1;
    let mut out = vec![false; width * height];

    for y in 0..height {
        let y0 = y.saturating_sub(radius);
        let y1 = (y + radius + 1).min(height);
        let row_off = y * width;
        let top_off = y0 * stride;
        let bot_off = y1 * stride;
        for x in 0..width {
            let x0 = x.saturating_sub(radius);
            let x1 = (x + radius + 1).min(width);
            let count = ((x1 - x0) * (y1 - y0)) as f64;
            let sum =
                (ii[bot_off + x1] + ii[top_off + x0] - ii[bot_off + x0] - ii[top_off + x1]) as f64;
            let sq = (ii2[bot_off + x1] + ii2[top_off + x0] - ii2[bot_off + x0] - ii2[top_off + x1])
                as f64;
            let mean = sum / count;
            let std = (sq / count - mean * mean).max(0.0).sqrt();
            let px = f64::from(pixels[row_off + x]);

            out[row_off + x] = match polarity {
                InkPolarity::DarkOnLight => {
                    let thr = mean * (1.0 + k * (std / r_norm - 1.0));
                    px < thr
                }
                InkPolarity::LightOnDark => {
                    let mean_inv = 255.0 - mean;
                    let thr = 255.0 - mean_inv * (1.0 + k * (std / r_norm - 1.0));
                    px > thr
                }
            };
        }
    }
    out
}

fn identify_frame_components(
    raw_components: &[RawComponent],
    width: u32,
    height: u32,
    max_comp_bbox_area: f64,
) -> (Vec<bool>, usize) {
    let mut is_frame = vec![false; raw_components.len()];
    let img_area = (width as f64) * (height as f64);

    for (idx, c) in raw_components.iter().enumerate() {
        let cw = c.width();
        let ch = c.height();
        let bbox_area = (cw as f64) * (ch as f64);
        let deg4_ge3_frac = c.deg4_ge3 as f64 / c.area.max(1) as f64;
        let deg4_ge2_frac = c.deg4_ge2 as f64 / c.area.max(1) as f64;
        let spanning = cw >= (width as f32 * 0.78) as u32 && ch >= (height as f32 * 0.78) as u32;
        let thin_rule = (cw >= (width as f32 * 0.85) as u32 && ch <= 8 && deg4_ge2_frac >= 0.72)
            || (ch >= (height as f32 * 0.85) as u32 && cw <= 8 && deg4_ge2_frac >= 0.72);
        let giant_border_frame = c.touches_border
            && (c.area as f64 > 0.12 * img_area || (spanning && bbox_area > 0.40 * img_area))
            && deg4_ge3_frac >= 0.45;
        let oversized_solid_frame =
            (bbox_area > max_comp_bbox_area || spanning) && deg4_ge3_frac >= 0.45;

        if giant_border_frame || oversized_solid_frame || thin_rule {
            is_frame[idx] = true;
        }
    }

    // Detect thin closed panel/card frame components wrapping multiple smaller interior text components.
    let interior_candidates: Vec<usize> = raw_components
        .iter()
        .enumerate()
        .filter_map(|(i, c)| (!is_frame[i] && c.area >= 10).then_some(i))
        .collect();

    for (idx, c) in raw_components.iter().enumerate() {
        if is_frame[idx] {
            continue;
        }
        let cw = c.width();
        let ch = c.height();
        let bbox_area = (cw as f64) * (ch as f64);
        let fill_ratio = c.area as f64 / bbox_area.max(1.0);
        let deg4_ge2_frac = c.deg4_ge2 as f64 / c.area.max(1) as f64;
        if cw < 20 || ch < 20 || bbox_area < 400.0 || fill_ratio > 0.55 || deg4_ge2_frac < 0.72 {
            continue;
        }

        let mut int_bboxes = Vec::new();
        let mut int_ws = Vec::new();
        let mut int_hs = Vec::new();
        for &o_idx in &interior_candidates {
            if o_idx == idx {
                continue;
            }
            let o = &raw_components[o_idx];
            if o.area * 2 < c.area
                && o.min_x > c.min_x
                && o.max_x < c.max_x
                && o.min_y > c.min_y
                && o.max_y < c.max_y
            {
                int_bboxes.push((o.width() as f64) * (o.height() as f64));
                int_ws.push(o.width() as f64);
                int_hs.push(o.height() as f64);
            }
        }
        if int_bboxes.len() >= 2 {
            let med_int_bbox = percentile(&mut int_bboxes, 0.50).max(1.0);
            let med_int_w = percentile(&mut int_ws, 0.50).max(1.0);
            let med_int_h = percentile(&mut int_hs, 0.50).max(1.0);
            if bbox_area >= 4.0 * med_int_bbox
                && (cw as f64 >= 2.0 * med_int_w || ch as f64 >= 2.0 * med_int_h)
            {
                is_frame[idx] = true;
            }
        }
    }

    let frame_ink: usize = raw_components
        .iter()
        .enumerate()
        .filter(|(i, _)| is_frame[*i])
        .map(|(_, c)| c.area as usize)
        .sum();
    (is_frame, frame_ink)
}

fn estimate_skew_angle_deg(
    fg_mask: &[bool],
    labels: &[u32],
    is_frame: &[bool],
    width: u32,
    height: u32,
    min_speckle: u32,
) -> (f64, bool) {
    let w = width as usize;
    let h = height as usize;
    if w < 32 || h < 32 {
        return (0.0, false);
    }

    // Build speckle- and frame-free downsampled ink map for fast projection profiling.
    let mut comp_area = vec![0u32; is_frame.len() + 1];
    for &lbl in labels {
        if lbl != 0 && (lbl as usize) < comp_area.len() {
            comp_area[lbl as usize] += 1;
        }
    }

    let ds = (w.max(h) / 240).max(1);
    let dw = (w / ds).max(1);
    let dh = (h / ds).max(1);
    let cell_norm = (ds * ds) as f64;
    let mut dfg = vec![0.0f64; dw * dh];
    let mut active_cells = 0usize;

    for dy in 0..dh {
        for dx in 0..dw {
            let mut hits = 0usize;
            for sy in 0..ds {
                let row = (dy * ds + sy) * w;
                for sx in 0..ds {
                    let off = row + dx * ds + sx;
                    if fg_mask[off] {
                        let lbl = labels[off] as usize;
                        if lbl > 0
                            && lbl <= is_frame.len()
                            && !is_frame[lbl - 1]
                            && comp_area[lbl] >= min_speckle
                        {
                            hits += 1;
                        }
                    }
                }
            }
            if hits > 0 {
                dfg[dy * dw + dx] = hits as f64 / cell_norm;
                active_cells += 1;
            }
        }
    }
    if active_cells < 12 {
        return (0.0, false);
    }

    let proj_vars = |deg: f64| -> (f64, f64) {
        let rad = deg.to_radians();
        let c = rad.cos();
        let s = rad.sin();
        let dcx = (dw - 1) as f64 * 0.5;
        let dcy = (dh - 1) as f64 * 0.5;
        let diag = ((dw as f64).hypot(dh as f64).ceil() as usize) + 6;
        let off = diag as f64 * 0.5;
        let mut bins_h = vec![0.0f64; diag];
        let mut sup_h = vec![0.0f64; diag];
        let mut bins_v = vec![0.0f64; diag];
        let mut sup_v = vec![0.0f64; diag];

        for y in 0..dh {
            let py = y as f64 - dcy;
            for x in 0..dw {
                let px = x as f64 - dcx;
                let val = dfg[y * dw + x];
                let u = c * px + s * py + off;
                let v = -s * px + c * py + off;

                let iv = v.floor() as isize;
                if iv >= 0 && (iv as usize + 1) < diag {
                    let fv = v - iv as f64;
                    let idx = iv as usize;
                    sup_h[idx] += 1.0 - fv;
                    sup_h[idx + 1] += fv;
                    if val > 0.0 {
                        bins_h[idx] += val * (1.0 - fv);
                        bins_h[idx + 1] += val * fv;
                    }
                }
                let iu = u.floor() as isize;
                if iu >= 0 && (iu as usize + 1) < diag {
                    let fu = u - iu as f64;
                    let idx = iu as usize;
                    sup_v[idx] += 1.0 - fu;
                    sup_v[idx + 1] += fu;
                    if val > 0.0 {
                        bins_v[idx] += val * (1.0 - fu);
                        bins_v[idx + 1] += val * fu;
                    }
                }
            }
        }

        let norm_var = |bins: &[f64], sup: &[f64]| -> f64 {
            let max_sup = sup.iter().copied().fold(0.0f64, f64::max);
            if max_sup <= 1e-6 {
                return 0.0;
            }
            let min_sup = 0.45 * max_sup;
            let mut vals = Vec::new();
            for (&b, &sp) in bins.iter().zip(sup.iter()) {
                if sp >= min_sup {
                    vals.push(b / sp);
                }
            }
            if vals.len() < 4 {
                return 0.0;
            }
            let mean = vals.iter().sum::<f64>() / vals.len() as f64;
            vals.iter().map(|&z| (z - mean).powi(2)).sum::<f64>() / vals.len() as f64
        };

        (norm_var(&bins_h, &sup_h), norm_var(&bins_v, &sup_v))
    };

    // Coarse 2-degree search across [-12, +12].
    let (z0_h, z0_v) = proj_vars(0.0);
    let mut best_coarse_deg = 0.0f64;
    let mut best_coarse_val = -1.0f64;
    let mut use_horizontal = true;
    for step in -6..=6 {
        let deg = (step * 2) as f64;
        let (vh, vv) = proj_vars(deg);
        if vh > best_coarse_val {
            best_coarse_val = vh;
            best_coarse_deg = deg;
            use_horizontal = true;
        }
        if vv > best_coarse_val {
            best_coarse_val = vv;
            best_coarse_deg = deg;
            use_horizontal = false;
        }
    }

    // Fine 0.5-degree refinement around best coarse angle on the winning axis.
    let mut best_deg = best_coarse_deg;
    let mut best_val = best_coarse_val;
    for half_step in -4..=4 {
        let deg = (best_coarse_deg + half_step as f64 * 0.5).clamp(-12.0, 12.0);
        let (vh, vv) = proj_vars(deg);
        let score = if use_horizontal { vh } else { vv };
        if score > best_val {
            best_val = score;
            best_deg = deg;
        }
    }

    let zero_score = if use_horizontal { z0_h } else { z0_v };
    if best_deg.abs() >= 1.5
        && zero_score > 1e-9
        && best_val >= 0.0010
        && (best_val - zero_score) / zero_score >= 0.12
    {
        (best_deg, true)
    } else {
        (0.0, false)
    }
}

/// Pure-Rust bilinear image rotation around image center (screen coords: +angle clockwise) with
/// local 5-pixel edge-strip median fill for out-of-bounds pixels.
fn rotate_gray_bilinear(image: &GrayImage, angle_deg: f64) -> GrayImage {
    let w = image.width as usize;
    let h = image.height as usize;
    let rad = angle_deg.to_radians();
    let c = rad.cos();
    let s = rad.sin();
    let cx = (w - 1) as f64 * 0.5;
    let cy = (h - 1) as f64 * 0.5;
    let max_x = (w - 1) as f64;
    let max_y = (h - 1) as f64;
    let mut out = vec![0u8; w * h];

    let edge_median = |sx: f64, sy: f64| -> u8 {
        let ex = sx.round().clamp(0.0, max_x) as isize;
        let ey = sy.round().clamp(0.0, max_y) as isize;
        let mut samples = [0u8; 5];
        let mut len = 0usize;
        if sx < 0.0 || sx > max_x {
            let ux = ex as usize;
            for dy in -2..=2 {
                let uy = (ey + dy).clamp(0, h as isize - 1) as usize;
                samples[len] = image.pixels[uy * w + ux];
                len += 1;
            }
        } else {
            let uy = ey as usize;
            for dx in -2..=2 {
                let ux = (ex + dx).clamp(0, w as isize - 1) as usize;
                samples[len] = image.pixels[uy * w + ux];
                len += 1;
            }
        }
        samples[..len].sort_unstable();
        samples[len / 2]
    };

    for oy in 0..h {
        let dy = oy as f64 - cy;
        let row_off = oy * w;
        for ox in 0..w {
            let dx = ox as f64 - cx;
            let sx = c * dx + s * dy + cx;
            let sy = -s * dx + c * dy + cy;
            if sx >= 0.0 && sx <= max_x && sy >= 0.0 && sy <= max_y {
                let x0 = sx.floor() as usize;
                let y0 = sy.floor() as usize;
                let x1 = (x0 + 1).min(w - 1);
                let y1 = (y0 + 1).min(h - 1);
                let fx = sx - x0 as f64;
                let fy = sy - y0 as f64;
                let p00 = f64::from(image.pixels[y0 * w + x0]);
                let p10 = f64::from(image.pixels[y0 * w + x1]);
                let p01 = f64::from(image.pixels[y1 * w + x0]);
                let p11 = f64::from(image.pixels[y1 * w + x1]);
                let val = p00 * (1.0 - fx) * (1.0 - fy)
                    + p10 * fx * (1.0 - fy)
                    + p01 * (1.0 - fx) * fy
                    + p11 * fx * fy;
                out[row_off + ox] = val.round().clamp(0.0, 255.0) as u8;
            } else {
                out[row_off + ox] = edge_median(sx, sy);
            }
        }
    }

    GrayImage {
        width: image.width,
        height: image.height,
        pixels: out,
    }
}

fn compute_otsu_threshold(pixels: &[u8]) -> (u8, f64) {
    let mut hist = [0u64; 256];
    for &p in pixels {
        hist[p as usize] += 1;
    }
    let total = pixels.len() as f64;
    let mut sum_all = 0.0f64;
    for (i, &c) in hist.iter().enumerate() {
        sum_all += (i as f64) * (c as f64);
    }

    let mut sum_bg = 0.0f64;
    let mut w_bg = 0.0f64;
    let mut best_var = -1.0f64;
    let mut best_t = 127u8;

    for (t, &c) in hist.iter().enumerate().take(255) {
        w_bg += c as f64;
        if w_bg <= 0.0 {
            continue;
        }
        let w_fg = total - w_bg;
        if w_fg <= 0.0 {
            break;
        }
        sum_bg += (t as f64) * (c as f64);
        let m_bg = sum_bg / w_bg;
        let m_fg = (sum_all - sum_bg) / w_fg;
        let between_var = w_bg * w_fg * (m_bg - m_fg) * (m_bg - m_fg);
        if between_var > best_var {
            best_var = between_var;
            best_t = t as u8;
        }
    }

    let mean = sum_all / total.max(1.0);
    let mut total_var = 0.0f64;
    for (i, &c) in hist.iter().enumerate() {
        let d = i as f64 - mean;
        total_var += (c as f64) * d * d;
    }
    let sep = if total_var > 1e-9 {
        (best_var / (total * total_var)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (best_t, sep)
}

fn connected_components_8(fg: &[bool], width: u32, height: u32) -> (Vec<u32>, Vec<RawComponent>) {
    let w = width as usize;
    let h = height as usize;
    let mut labels = vec![0u32; w * h];
    let mut parent: Vec<u32> = vec![0];

    let find = |p: &mut Vec<u32>, mut x: u32| -> u32 {
        while p[x as usize] != x {
            let grand = p[p[x as usize] as usize];
            p[x as usize] = grand;
            x = grand;
        }
        x
    };
    let union = |p: &mut Vec<u32>, a: u32, b: u32| -> u32 {
        let ra = find(p, a);
        let rb = find(p, b);
        if ra == rb {
            return ra;
        }
        let (lo, hi) = if ra < rb { (ra, rb) } else { (rb, ra) };
        p[hi as usize] = lo;
        lo
    };

    // Pass 1: provisional labels + 8-connected neighbor unioning.
    for y in 0..h {
        let row_off = y * w;
        for x in 0..w {
            let idx = row_off + x;
            if !fg[idx] {
                continue;
            }
            let mut root = 0u32;
            let neighbors = [
                (x > 0).then(|| idx - 1),
                (y > 0 && x > 0).then(|| idx - w - 1),
                (y > 0).then(|| idx - w),
                (y > 0 && x + 1 < w).then(|| idx - w + 1),
            ];
            for nb in neighbors.into_iter().flatten() {
                let lbl = labels[nb];
                if lbl != 0 {
                    root = if root == 0 {
                        lbl
                    } else {
                        union(&mut parent, root, lbl)
                    };
                }
            }
            if root == 0 {
                let next = parent.len() as u32;
                parent.push(next);
                labels[idx] = next;
            } else {
                labels[idx] = root;
            }
        }
    }

    // Pass 2: flatten roots to dense sequential IDs 1..=K and accumulate bounding boxes.
    let mut dense_map = vec![0u32; parent.len()];
    let mut components: Vec<RawComponent> = Vec::new();

    for y in 0..h {
        let row_off = y * w;
        for x in 0..w {
            let idx = row_off + x;
            let raw = labels[idx];
            if raw == 0 {
                continue;
            }
            let root = find(&mut parent, raw);
            let dense = if dense_map[root as usize] == 0 {
                let new_id = (components.len() as u32) + 1;
                dense_map[root as usize] = new_id;
                components.push(RawComponent {
                    id: new_id,
                    min_x: x as u32,
                    min_y: y as u32,
                    max_x: x as u32,
                    max_y: y as u32,
                    area: 0,
                    sum_x: 0,
                    sum_y: 0,
                    touches_border: false,
                    deg4_ge2: 0,
                    deg4_ge3: 0,
                });
                new_id
            } else {
                dense_map[root as usize]
            };
            labels[idx] = dense;
            let comp = &mut components[(dense - 1) as usize];
            comp.min_x = comp.min_x.min(x as u32);
            comp.min_y = comp.min_y.min(y as u32);
            comp.max_x = comp.max_x.max(x as u32);
            comp.max_y = comp.max_y.max(y as u32);
            comp.area += 1;
            comp.sum_x += x as u64;
            comp.sum_y += y as u64;
            if x == 0 || y == 0 || x + 1 == w || y + 1 == h {
                comp.touches_border = true;
            }
            let mut n4 = 0u8;
            if x > 0 && fg[idx - 1] {
                n4 += 1;
            }
            if x + 1 < w && fg[idx + 1] {
                n4 += 1;
            }
            if y > 0 && fg[idx - w] {
                n4 += 1;
            }
            if y + 1 < h && fg[idx + w] {
                n4 += 1;
            }
            if n4 >= 2 {
                comp.deg4_ge2 += 1;
            }
            if n4 >= 3 {
                comp.deg4_ge3 += 1;
            }
        }
    }

    (labels, components)
}

fn percentile(values: &mut [f64], p: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(f64::total_cmp);
    let pos = p.clamp(0.0, 1.0) * (values.len() - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let frac = pos - lo as f64;
    values[lo] * (1.0 - frac) + values[hi] * frac
}

fn infer_line_mode(
    anchors: &[MergedGlyph],
    fg: &[bool],
    img_w: u32,
    img_h: u32,
    ref_w: f64,
    ref_h: f64,
) -> LineMode {
    if anchors.len() <= 1 {
        return LineMode::Horizontal;
    }

    let cxs: Vec<f64> = anchors.iter().map(MergedGlyph::centroid_x).collect();
    let cys: Vec<f64> = anchors.iter().map(MergedGlyph::centroid_y).collect();
    let min_cx = cxs.iter().copied().fold(f64::INFINITY, f64::min);
    let max_cx = cxs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let min_cy = cys.iter().copied().fold(f64::INFINITY, f64::min);
    let max_cy = cys.iter().copied().fold(f64::NEG_INFINITY, f64::max);

    let (h_bands, h_spread) = band_clustering_1d(&cys, 0.55 * ref_h);
    let (v_bands, v_spread) = band_clustering_1d(&cxs, 0.55 * ref_w);

    if h_bands == 1 && v_bands >= 2 && (max_cx - min_cx) > 1.4 * (max_cy - min_cy) {
        return LineMode::Horizontal;
    }
    if v_bands == 1 && h_bands >= 2 && (max_cy - min_cy) > 1.4 * (max_cx - min_cx) {
        return LineMode::VerticalColumns;
    }

    // Nearest-neighbor alignment check along horizontal vs vertical direction.
    let mut h_nn = 0usize;
    let mut v_nn = 0usize;
    for i in 0..anchors.len() {
        let mut best_d2 = f64::INFINITY;
        let mut best_dx = 0.0;
        let mut best_dy = 0.0;
        for j in 0..anchors.len() {
            if i == j {
                continue;
            }
            let dx = (cxs[i] - cxs[j]).abs();
            let dy = (cys[i] - cys[j]).abs();
            let d2 = dx * dx + dy * dy;
            if d2 < best_d2 {
                best_d2 = d2;
                best_dx = dx;
                best_dy = dy;
            }
        }
        if best_dy <= 0.35 * ref_h && best_dx > best_dy {
            h_nn += 1;
        }
        if best_dx <= 0.35 * ref_w && best_dy > best_dx {
            v_nn += 1;
        }
    }

    let h_nn_frac = h_nn as f64 / anchors.len() as f64;
    let v_nn_frac = v_nn as f64 / anchors.len() as f64;

    // Projection profile valley separation along Y (horizontal gutters) vs X (vertical gutters).
    let w = img_w as usize;
    let h = img_h as usize;
    let mut row_proj = vec![0u32; h];
    let mut col_proj = vec![0u32; w];
    for (row_count, row) in row_proj.iter_mut().zip(fg.chunks_exact(w)).take(h) {
        for (col_count, &is_ink) in col_proj.iter_mut().zip(row.iter()) {
            if is_ink {
                *row_count += 1;
                *col_count += 1;
            }
        }
    }
    let row_valley = projection_gutter_score(&row_proj);
    let col_valley = projection_gutter_score(&col_proj);

    let h_score = h_nn_frac - (h_spread / ref_h) + 0.35 * row_valley;
    let v_score = v_nn_frac - (v_spread / ref_w) + 0.35 * col_valley;
    if v_score > h_score + 0.05 {
        LineMode::VerticalColumns
    } else {
        LineMode::Horizontal
    }
}

fn band_clustering_1d(coords: &[f64], gap_thr: f64) -> (usize, f64) {
    if coords.is_empty() {
        return (0, 0.0);
    }
    let mut sorted = coords.to_vec();
    sorted.sort_by(f64::total_cmp);

    let mut bands: Vec<Vec<f64>> = vec![vec![sorted[0]]];
    for &v in &sorted[1..] {
        if let Some(last_band) = bands.last_mut() {
            let prev = last_band.last().copied().unwrap_or(v);
            if v - prev > gap_thr {
                bands.push(vec![v]);
            } else {
                last_band.push(v);
            }
        }
    }
    let mut spread_sum = 0.0;
    for b in &bands {
        let mean = b.iter().sum::<f64>() / b.len() as f64;
        for &v in b {
            spread_sum += (v - mean).abs();
        }
    }
    (bands.len(), spread_sum / coords.len() as f64)
}

fn projection_gutter_score(proj: &[u32]) -> f64 {
    let first = proj.iter().position(|&c| c > 2);
    let last = proj.iter().rposition(|&c| c > 2);
    let (Some(lo), Some(hi)) = (first, last) else {
        return 0.0;
    };
    if hi <= lo + 2 {
        return 0.0;
    }
    let span = &proj[lo..=hi];
    let max_val = span.iter().copied().max().unwrap_or(1).max(1) as f64;
    let quiet_thr = (max_val * 0.08).max(1.0);
    let quiet_count = span.iter().filter(|&&c| (c as f64) <= quiet_thr).count();
    quiet_count as f64 / span.len() as f64
}

fn merge_multipart_glyphs(
    mut anchors: Vec<MergedGlyph>,
    satellites: Vec<MergedGlyph>,
    line_mode: LineMode,
    ref_w: f64,
    ref_h: f64,
) -> Vec<MergedGlyph> {
    // 1. Merge split multi-part anchor pieces belonging to the same glyph box (e.g. stacked ring + triangle)
    //    using the strict invariant that merged span along the reading axis <= 1.25 * ref_span.
    let mut merged = true;
    while merged {
        merged = false;
        let n = anchors.len();
        'outer: for i in 0..n {
            for j in (i + 1)..n {
                if should_merge_anchors(&anchors[i], &anchors[j], line_mode, ref_w, ref_h) {
                    let rhs = anchors.remove(j);
                    anchors[i].merge_with(&rhs);
                    merged = true;
                    break 'outer;
                }
            }
        }
    }

    // 2. Attach small diacritic dots/ticks to their closest bounding-box anchor if within tolerance;
    //    discard unattached stray speckles.
    let max_attach_dist = 0.45 * ref_w.max(ref_h);
    for sat in satellites {
        let mut best_idx = None;
        let mut best_dist = f64::INFINITY;
        for (i, anc) in anchors.iter().enumerate() {
            let d = bbox_gap_distance(anc, &sat);
            let combined_w = (anc.max_x.max(sat.max_x) - anc.min_x.min(sat.min_x) + 1) as f64;
            let combined_h = (anc.max_y.max(sat.max_y) - anc.min_y.min(sat.min_y) + 1) as f64;
            let fits_glyph = match line_mode {
                LineMode::Horizontal => combined_w <= 1.30 * ref_w && combined_h <= 1.35 * ref_h,
                LineMode::VerticalColumns => {
                    combined_h <= 1.30 * ref_h && combined_w <= 1.35 * ref_w
                }
            };
            if fits_glyph && d <= max_attach_dist && d < best_dist {
                best_dist = d;
                best_idx = Some(i);
            }
        }
        if let Some(idx) = best_idx {
            anchors[idx].merge_with(&sat);
        }
    }

    anchors
}

fn should_merge_anchors(
    a: &MergedGlyph,
    b: &MergedGlyph,
    line_mode: LineMode,
    ref_w: f64,
    ref_h: f64,
) -> bool {
    let comb_w = (a.max_x.max(b.max_x) - a.min_x.min(b.min_x) + 1) as f64;
    let comb_h = (a.max_y.max(b.max_y) - a.min_y.min(b.min_y) + 1) as f64;
    let ov_x = overlap_1d(a.min_x, a.max_x, b.min_x, b.max_x) as f64;
    let ov_y = overlap_1d(a.min_y, a.max_y, b.min_y, b.max_y) as f64;
    let min_w = a.width().min(b.width()) as f64;
    let min_h = a.height().min(b.height()) as f64;
    let gap_x = gap_1d(a.min_x, a.max_x, b.min_x, b.max_x) as f64;
    let gap_y = gap_1d(a.min_y, a.max_y, b.min_y, b.max_y) as f64;

    match line_mode {
        LineMode::Horizontal => {
            // Stacked diacritic / split top+bottom halves: strong horizontal overlap & bounded combined box.
            (ov_x >= 0.45 * min_w
                && gap_y <= 0.35 * ref_h
                && comb_h <= 1.25 * ref_h
                && comb_w <= 1.25 * ref_w)
                || (ov_y >= 0.45 * min_h
                    && gap_x <= 0.18 * ref_w
                    && comb_w <= 1.15 * ref_w
                    && comb_h <= 1.25 * ref_h)
        }
        LineMode::VerticalColumns => {
            // Stacked halves in column: bounded combined height <= 1.22 * ref_h prevents merging consecutive glyphs!
            (ov_x >= 0.40 * min_w
                && gap_y <= 0.25 * ref_h
                && comb_h <= 1.22 * ref_h
                && comb_w <= 1.25 * ref_w)
                || (ov_y >= 0.45 * min_h
                    && gap_x <= 0.35 * ref_w
                    && comb_w <= 1.25 * ref_w
                    && comb_h <= 1.25 * ref_h)
        }
    }
}

fn overlap_1d(a0: u32, a1: u32, b0: u32, b1: u32) -> u32 {
    let hi = a1.min(b1);
    let lo = a0.max(b0);
    if hi >= lo { hi - lo + 1 } else { 0 }
}

fn gap_1d(a0: u32, a1: u32, b0: u32, b1: u32) -> u32 {
    if a1 < b0 {
        b0 - a1 - 1
    } else if b1 < a0 {
        a0 - b1 - 1
    } else {
        0
    }
}

fn bbox_gap_distance(a: &MergedGlyph, b: &MergedGlyph) -> f64 {
    let gx = gap_1d(a.min_x, a.max_x, b.min_x, b.max_x) as f64;
    let gy = gap_1d(a.min_y, a.max_y, b.min_y, b.max_y) as f64;
    gx.hypot(gy)
}

fn cluster_and_order_lines(
    glyphs: &mut [MergedGlyph],
    line_mode: LineMode,
    horizontal_order: HorizontalReadingOrder,
    ref_w: f64,
    ref_h: f64,
) -> (Vec<Vec<usize>>, ScriptDirection, f64) {
    let (orth_gap_thr, orth_span) = match line_mode {
        LineMode::Horizontal => (0.55 * ref_h, ref_h),
        LineMode::VerticalColumns => (0.55 * ref_w, ref_w),
    };

    let mut indices: Vec<usize> = (0..glyphs.len()).collect();
    indices.sort_by(|&a, &b| {
        let ca = match line_mode {
            LineMode::Horizontal => glyphs[a].centroid_y(),
            LineMode::VerticalColumns => glyphs[a].centroid_x(),
        };
        let cb = match line_mode {
            LineMode::Horizontal => glyphs[b].centroid_y(),
            LineMode::VerticalColumns => glyphs[b].centroid_x(),
        };
        ca.total_cmp(&cb)
    });

    let mut lines: Vec<Vec<usize>> = Vec::new();
    let mut band_centers: Vec<f64> = Vec::new();

    for idx in indices {
        let c = match line_mode {
            LineMode::Horizontal => glyphs[idx].centroid_y(),
            LineMode::VerticalColumns => glyphs[idx].centroid_x(),
        };
        let assign_existing = if let Some(last_center) = band_centers.last().copied() {
            (c - last_center).abs() <= orth_gap_thr
        } else {
            false
        };
        if assign_existing {
            if let Some(band) = lines.last_mut() {
                band.push(idx);
                let n = band.len() as f64;
                if let Some(center) = band_centers.last_mut() {
                    *center = (*center * (n - 1.0) + c) / n;
                }
            }
        } else {
            lines.push(vec![idx]);
            band_centers.push(c);
        }
    }

    // Orthogonal alignment residual relative to typical glyph size.
    let mut resid_sum = 0.0;
    for (li, band) in lines.iter().enumerate() {
        let center = band_centers[li];
        for &idx in band {
            let c = match line_mode {
                LineMode::Horizontal => glyphs[idx].centroid_y(),
                LineMode::VerticalColumns => glyphs[idx].centroid_x(),
            };
            resid_sum += (c - center).abs() / orth_span.max(1.0);
        }
    }
    let residual = resid_sum / glyphs.len().max(1) as f64;

    let direction = match line_mode {
        LineMode::VerticalColumns => ScriptDirection::TopToBottom,
        LineMode::Horizontal => match horizontal_order {
            HorizontalReadingOrder::LeftToRight => ScriptDirection::LeftToRight,
            HorizontalReadingOrder::RightToLeft => ScriptDirection::RightToLeft,
            HorizontalReadingOrder::Auto => {
                if lines.len() >= 2 {
                    let mut min_left = u32::MAX;
                    let mut max_left = 0u32;
                    let mut min_right = u32::MAX;
                    let mut max_right = 0u32;
                    for band in &lines {
                        let line_l = band.iter().map(|&i| glyphs[i].min_x).min().unwrap_or(0);
                        let line_r = band.iter().map(|&i| glyphs[i].max_x).max().unwrap_or(0);
                        min_left = min_left.min(line_l);
                        max_left = max_left.max(line_l);
                        min_right = min_right.min(line_r);
                        max_right = max_right.max(line_r);
                    }
                    let left_spread = (max_left - min_left) as f64;
                    let right_spread = (max_right - min_right) as f64;
                    if right_spread <= 0.30 * ref_w && left_spread >= 1.40 * ref_w {
                        ScriptDirection::RightToLeft
                    } else {
                        ScriptDirection::LeftToRight
                    }
                } else {
                    ScriptDirection::LeftToRight
                }
            }
        },
    };

    // Sort glyphs inside each line/column along reading direction.
    for band in &mut lines {
        band.sort_by(|&a, &b| match direction {
            ScriptDirection::LeftToRight => {
                glyphs[a].centroid_x().total_cmp(&glyphs[b].centroid_x())
            }
            ScriptDirection::RightToLeft => {
                glyphs[b].centroid_x().total_cmp(&glyphs[a].centroid_x())
            }
            ScriptDirection::TopToBottom => {
                glyphs[a].centroid_y().total_cmp(&glyphs[b].centroid_y())
            }
        });
    }

    (lines, direction, residual)
}

fn segment_words_in_lines(
    glyphs: &mut [MergedGlyph],
    lines: &[Vec<usize>],
    line_mode: LineMode,
    direction: ScriptDirection,
    typical_span: f64,
    iqr_mult: f64,
) -> f64 {
    let mut all_gaps = Vec::new();
    for band in lines {
        for pair in band.windows(2) {
            all_gaps.push(reading_gap(&glyphs[pair[0]], &glyphs[pair[1]], direction));
        }
    }

    let threshold = estimate_word_gap_threshold(&all_gaps, typical_span, iqr_mult);

    let mut order_idx = 0usize;
    for (line_idx, band) in lines.iter().enumerate() {
        let mut word_idx = 0usize;
        for (pos, &g_idx) in band.iter().enumerate() {
            if pos > 0 {
                let prev = &glyphs[band[pos - 1]];
                let cur = &glyphs[g_idx];
                let gap = reading_gap(prev, cur, direction);
                let _ = line_mode;
                if gap > threshold {
                    word_idx += 1;
                }
            }
            glyphs[g_idx].line_idx = line_idx;
            glyphs[g_idx].word_idx = word_idx;
            glyphs[g_idx].order_idx = order_idx;
            order_idx += 1;
        }
    }

    threshold
}

fn reading_gap(prev: &MergedGlyph, cur: &MergedGlyph, direction: ScriptDirection) -> f64 {
    let raw = match direction {
        ScriptDirection::LeftToRight => cur.min_x as f64 - (prev.max_x as f64 + 1.0),
        ScriptDirection::RightToLeft => prev.min_x as f64 - (cur.max_x as f64 + 1.0),
        ScriptDirection::TopToBottom => cur.min_y as f64 - (prev.max_y as f64 + 1.0),
    };
    raw.max(0.0)
}

fn estimate_word_gap_threshold(gaps: &[f64], typical_span: f64, iqr_mult: f64) -> f64 {
    if gaps.is_empty() {
        return typical_span * 0.65;
    }
    // Exclude rare giant inter-panel gaps (> 2.2 * typical_span) from dominating squared-error
    // 2-means threshold selection when multiple intra-panel gaps exist.
    let panel_cap = (typical_span * 2.2).max(16.0);
    let non_panel: Vec<f64> = gaps.iter().copied().filter(|&g| g <= panel_cap).collect();
    let mut sorted = if non_panel.len() >= 2 && non_panel.len() * 2 >= gaps.len() {
        non_panel
    } else {
        gaps.to_vec()
    };
    sorted.sort_by(f64::total_cmp);

    if sorted.len() == 1 {
        return (typical_span * 0.55).max(3.0);
    }

    // Try exact 1D 2-means / Otsu split across sorted gaps for bimodal intra- vs inter-word gaps.
    let n = sorted.len() as f64;
    let total_sum: f64 = sorted.iter().sum();
    let total_mean = total_sum / n;
    let total_var: f64 = sorted.iter().map(|&g| (g - total_mean).powi(2)).sum();

    let mut best_between = -1.0f64;
    let mut best_split = 0usize;
    let mut left_sum = 0.0f64;

    for (k, &g) in sorted.iter().enumerate().take(sorted.len() - 1) {
        left_sum += g;
        let n_l = (k + 1) as f64;
        let n_r = n - n_l;
        let m_l = left_sum / n_l;
        let m_r = (total_sum - left_sum) / n_r;
        let between = n_l * n_r * (m_r - m_l).powi(2) / n;
        if between > best_between {
            best_between = between;
            best_split = k + 1;
        }
    }

    if best_split > 0 && best_split < sorted.len() && total_var > 1e-6 {
        let low = &sorted[..best_split];
        let high = &sorted[best_split..];
        let mu_low = low.iter().sum::<f64>() / low.len() as f64;
        let mu_high = high.iter().sum::<f64>() / high.len() as f64;
        let eta = best_between / total_var;
        let low_max = low[low.len() - 1];
        let high_min = high[0];
        if eta >= 0.58
            && mu_high >= 1.60 * mu_low.max(1.0)
            && (mu_high - mu_low) >= 0.25 * typical_span
        {
            return 0.5 * (low_max + high_min);
        }
    }

    // Unimodal fallback: either all gaps are inter-word single-glyph breaks, or all gaps are intra-word.
    let med = percentile(&mut sorted.clone(), 0.50);
    let q1 = percentile(&mut sorted.clone(), 0.25);
    let q3 = percentile(&mut sorted, 0.75);
    let iqr = q3 - q1;

    if med >= 0.60 * typical_span {
        med * 0.5
    } else {
        (q3 + iqr_mult.max(1.0) * iqr.max(typical_span * 0.08)).max(med + 0.35 * typical_span)
    }
}

// ============================================================================
// 4. Shift- & Scale-Normalized 16x16 Descriptors, Euler Holes & Clustering
// ============================================================================

#[derive(Debug, Clone)]
struct GlyphDescriptor {
    b16: [f64; 256],
    s8: [f64; 64],
    z4: [f64; 16],
    h_prof: [f64; 16],
    v_prof: [f64; 16],
    hog: [f64; 16],
    log_aspect: f64,
    euler_holes: usize,
}

fn extract_glyph_descriptor(glyph: &MergedGlyph, labels: &[u32], img_w: u32) -> GlyphDescriptor {
    let bw = glyph.width() as usize;
    let bh = glyph.height() as usize;
    let bx = glyph.min_x as usize;
    let by = glyph.min_y as usize;
    let iw = img_w as usize;

    let mut mask = vec![false; bw * bh];
    for ly in 0..bh {
        let row_off = (by + ly) * iw + bx;
        for lx in 0..bw {
            let lbl = labels[row_off + lx];
            if lbl != 0 && glyph.component_ids.contains(&lbl) {
                mask[ly * bw + lx] = true;
            }
        }
    }

    let euler_holes = count_euler_holes_4conn(&mask, bw, bh);

    // Aspect-preserving centered resample into 16x16 using 4x4 sub-pixel box sampling inside a 14x14 core.
    let side = bw.max(bh).max(1) as f64;
    let scale = 14.0 / side;
    let off_x = (16.0 - bw as f64 * scale) * 0.5;
    let off_y = (16.0 - bh as f64 * scale) * 0.5;

    let mut raw16 = [0.0f64; 256];
    for gy in 0..16 {
        for gx in 0..16 {
            let mut hits = 0u32;
            for sy in 0..4 {
                let uy = gy as f64 + (sy as f64 + 0.5) * 0.25;
                let src_y = ((uy - off_y) / scale).floor() as isize;
                for sx in 0..4 {
                    let ux = gx as f64 + (sx as f64 + 0.5) * 0.25;
                    let src_x = ((ux - off_x) / scale).floor() as isize;
                    if src_x >= 0
                        && src_y >= 0
                        && (src_x as usize) < bw
                        && (src_y as usize) < bh
                        && mask[(src_y as usize) * bw + (src_x as usize)]
                    {
                        hits += 1;
                    }
                }
            }
            raw16[gy * 16 + gx] = hits as f64 / 16.0;
        }
    }

    // Separable [0.25, 0.5, 0.25] smoothing over 16x16 canvas for jitter invariance.
    let smooth16 = smooth_16x16(&raw16);
    let mut b16 = smooth16;
    l2_normalize(&mut b16);

    let mut s8 = [0.0f64; 64];
    for by8 in 0..8 {
        for bx8 in 0..8 {
            let mut sum = 0.0;
            for dy in 0..2 {
                for dx in 0..2 {
                    sum += smooth16[(by8 * 2 + dy) * 16 + (bx8 * 2 + dx)];
                }
            }
            s8[by8 * 8 + bx8] = sum * 0.25;
        }
    }
    l2_normalize(&mut s8);

    let mut z4 = [0.0f64; 16];
    for by4 in 0..4 {
        for bx4 in 0..4 {
            let mut sum = 0.0;
            for dy in 0..4 {
                for dx in 0..4 {
                    sum += raw16[(by4 * 4 + dy) * 16 + (bx4 * 4 + dx)];
                }
            }
            z4[by4 * 4 + bx4] = sum / 16.0;
        }
    }
    l2_normalize(&mut z4);

    let mut h_prof = [0.0f64; 16];
    let mut v_prof = [0.0f64; 16];
    for y in 0..16 {
        for x in 0..16 {
            let val = smooth16[y * 16 + x];
            h_prof[y] += val;
            v_prof[x] += val;
        }
    }
    l2_normalize(&mut h_prof);
    l2_normalize(&mut v_prof);

    // 2x2-cell x 4-orientation Sobel HOG (0, 45, 90, 135 deg) with soft orientation binning.
    let at = |x: isize, y: isize| -> f64 {
        if (0..16).contains(&x) && (0..16).contains(&y) {
            smooth16[(y as usize) * 16 + (x as usize)]
        } else {
            0.0
        }
    };
    let mut hog = [0.0f64; 16];
    for y in 0..16isize {
        for x in 0..16isize {
            let gx = -at(x - 1, y - 1) - 2.0 * at(x - 1, y) - at(x - 1, y + 1)
                + at(x + 1, y - 1)
                + 2.0 * at(x + 1, y)
                + at(x + 1, y + 1);
            let gy = -at(x - 1, y - 1) - 2.0 * at(x, y - 1) - at(x + 1, y - 1)
                + at(x - 1, y + 1)
                + 2.0 * at(x, y + 1)
                + at(x + 1, y + 1);
            let mag = gx.hypot(gy);
            if mag <= 1e-6 {
                continue;
            }
            let mut ang = gy.atan2(gx);
            if ang < 0.0 {
                ang += PI;
            }
            let pos = (ang / PI) * 4.0;
            let b0 = (pos.floor() as usize) % 4;
            let b1 = (b0 + 1) % 4;
            let w1 = pos - pos.floor();
            let w0 = 1.0 - w1;
            let q = ((y as usize) / 8) * 2 + ((x as usize) / 8);
            hog[q * 4 + b0] += mag * w0;
            hog[q * 4 + b1] += mag * w1;
        }
    }
    l2_normalize(&mut hog);

    GlyphDescriptor {
        b16,
        s8,
        z4,
        h_prof,
        v_prof,
        hog,
        log_aspect: (bw as f64 / bh.max(1) as f64).ln(),
        euler_holes,
    }
}

fn smooth_16x16(src: &[f64; 256]) -> [f64; 256] {
    let mut tmp = [0.0f64; 256];
    for y in 0..16 {
        for x in 0..16 {
            let l = if x > 0 { src[y * 16 + x - 1] } else { 0.0 };
            let c = src[y * 16 + x];
            let r = if x + 1 < 16 { src[y * 16 + x + 1] } else { 0.0 };
            tmp[y * 16 + x] = 0.25 * l + 0.50 * c + 0.25 * r;
        }
    }
    let mut out = [0.0f64; 256];
    for y in 0..16 {
        for x in 0..16 {
            let u = if y > 0 { tmp[(y - 1) * 16 + x] } else { 0.0 };
            let c = tmp[y * 16 + x];
            let d = if y + 1 < 16 {
                tmp[(y + 1) * 16 + x]
            } else {
                0.0
            };
            out[y * 16 + x] = 0.25 * u + 0.50 * c + 0.25 * d;
        }
    }
    out
}

fn l2_normalize(vec: &mut [f64]) {
    let norm = vec.iter().map(|&v| v * v).sum::<f64>().sqrt();
    if norm > 1e-12 {
        for v in vec.iter_mut() {
            *v /= norm;
        }
    }
}

fn bfs_bg_region(
    mask: &[bool],
    w: usize,
    h: usize,
    visited: &mut [bool],
    start_x: usize,
    start_y: usize,
) -> usize {
    let pw = w + 2;
    let ph = h + 2;
    let is_fg = |px: usize, py: usize| -> bool {
        if px == 0 || py == 0 || px > w || py > h {
            false
        } else {
            mask[(py - 1) * w + (px - 1)]
        }
    };

    let mut queue = VecDeque::new();
    visited[start_y * pw + start_x] = true;
    queue.push_back((start_x, start_y));
    let mut size = 0usize;
    while let Some((cx, cy)) = queue.pop_front() {
        size += 1;
        let nbrs = [
            (cx > 0).then(|| (cx - 1, cy)),
            (cx + 1 < pw).then(|| (cx + 1, cy)),
            (cy > 0).then(|| (cx, cy - 1)),
            (cy + 1 < ph).then(|| (cx, cy + 1)),
        ];
        for (nx, ny) in nbrs.into_iter().flatten() {
            let idx = ny * pw + nx;
            if !visited[idx] && !is_fg(nx, ny) {
                visited[idx] = true;
                queue.push_back((nx, ny));
            }
        }
    }
    size
}

fn count_euler_holes_4conn(mask: &[bool], w: usize, h: usize) -> usize {
    // Embed inside a 1-pixel zero border so exterior background forms a single connected component.
    let pw = w + 2;
    let ph = h + 2;
    let mut visited = vec![false; pw * ph];

    // Flood exterior background from (0, 0).
    let _ = bfs_bg_region(mask, w, h, &mut visited, 0, 0);

    let min_hole_area = ((w * h) as f64 * 0.012).max(3.0) as usize;
    let mut holes = 0usize;
    for py in 1..=h {
        for px in 1..=w {
            let idx = py * pw + px;
            if !visited[idx] && !mask[(py - 1) * w + (px - 1)] {
                let area = bfs_bg_region(mask, w, h, &mut visited, px, py);
                if area >= min_hole_area {
                    holes += 1;
                }
            }
        }
    }
    holes
}

fn l2_unit_dist(a: &[f64], b: &[f64]) -> f64 {
    let sq: f64 = a.iter().zip(b).map(|(&x, &y)| (x - y) * (x - y)).sum();
    sq.sqrt()
}

fn glyph_distance(a: &GlyphDescriptor, b: &GlyphDescriptor) -> f64 {
    let d_b16 = l2_unit_dist(&a.b16, &b.b16);
    let d_s8 = l2_unit_dist(&a.s8, &b.s8);
    let d_z4 = l2_unit_dist(&a.z4, &b.z4);
    let d_prof = 0.5 * (l2_unit_dist(&a.h_prof, &b.h_prof) + l2_unit_dist(&a.v_prof, &b.v_prof));
    let d_hog = l2_unit_dist(&a.hog, &b.hog);
    let d_asp = ((a.log_aspect - b.log_aspect).abs() / 0.5).min(1.0);
    let d_hole = ((a.euler_holes as f64 - b.euler_holes as f64).abs() * 0.5).min(1.0);

    0.26 * d_b16
        + 0.18 * d_s8
        + 0.10 * d_z4
        + 0.14 * d_prof
        + 0.20 * d_hog
        + 0.06 * d_asp
        + 0.06 * d_hole
}

fn cluster_glyph_descriptors(descriptors: &[GlyphDescriptor], threshold: f64) -> Vec<usize> {
    let n = descriptors.len();
    if n == 0 {
        return Vec::new();
    }
    if n == 1 {
        return vec![0];
    }

    if n > MAX_GLYPHS_FOR_UPGMA {
        // Scalable deterministic leader-medoid fallback for giant multi-thousand-glyph scrolls.
        let mut medoids: Vec<usize> = Vec::new();
        let mut labels = vec![0usize; n];
        for (i, d) in descriptors.iter().enumerate() {
            let mut best = None;
            let mut best_dist = f64::INFINITY;
            for (c_idx, &m_idx) in medoids.iter().enumerate() {
                let dist = glyph_distance(d, &descriptors[m_idx]);
                if dist < best_dist {
                    best_dist = dist;
                    best = Some(c_idx);
                }
            }
            if let Some(c_idx) = best
                && best_dist <= threshold
            {
                labels[i] = c_idx;
            } else {
                labels[i] = medoids.len();
                medoids.push(i);
            }
        }
        return labels;
    }

    // Exact UPGMA with complete-linkage diameter safety cap to avoid chaining.
    let mut pair_dist = vec![vec![0.0f64; n]; n];
    for i in 0..n {
        for j in (i + 1)..n {
            let d = glyph_distance(&descriptors[i], &descriptors[j]);
            pair_dist[i][j] = d;
            pair_dist[j][i] = d;
        }
    }

    let mut clusters: Vec<Vec<usize>> = (0..n).map(|i| vec![i]).collect();
    let mut avg_dist = pair_dist.clone();
    let mut max_dist = pair_dist.clone();
    let mut alive = vec![true; n];
    let complete_cap = threshold * 1.48;

    loop {
        let mut best_pair = None;
        let mut best_d = f64::INFINITY;
        for i in 0..n {
            if !alive[i] {
                continue;
            }
            for j in (i + 1)..n {
                if !alive[j] {
                    continue;
                }
                let d = avg_dist[i][j];
                if d <= threshold && max_dist[i][j] <= complete_cap && d < best_d {
                    best_d = d;
                    best_pair = Some((i, j));
                }
            }
        }
        let Some((a, b)) = best_pair else {
            break;
        };

        let size_a = clusters[a].len() as f64;
        let size_b = clusters[b].len() as f64;
        let merged_members = std::mem::take(&mut clusters[b]);
        clusters[a].extend(merged_members);
        alive[b] = false;

        for k in 0..n {
            if !alive[k] || k == a {
                continue;
            }
            let new_avg = (size_a * avg_dist[a][k] + size_b * avg_dist[b][k]) / (size_a + size_b);
            let new_max = max_dist[a][k].max(max_dist[b][k]);
            avg_dist[a][k] = new_avg;
            avg_dist[k][a] = new_avg;
            max_dist[a][k] = new_max;
            max_dist[k][a] = new_max;
        }
    }

    // Two medoid reassignment passes among surviving clusters to tighten boundaries.
    let mut active_clusters: Vec<Vec<usize>> = clusters
        .into_iter()
        .enumerate()
        .filter_map(|(idx, members)| alive[idx].then_some(members))
        .collect();

    let mut assign = vec![0usize; n];
    for _pass in 0..2 {
        let medoids: Vec<usize> = active_clusters
            .iter()
            .map(|members| {
                let mut best_m = members[0];
                let mut best_sum = f64::INFINITY;
                for &m in members {
                    let s: f64 = members.iter().map(|&other| pair_dist[m][other]).sum();
                    if s < best_sum {
                        best_sum = s;
                        best_m = m;
                    }
                }
                best_m
            })
            .collect();

        let mut next_clusters = vec![Vec::new(); medoids.len()];
        for i in 0..n {
            let mut best_c = 0usize;
            let mut best_d = f64::INFINITY;
            for (c_idx, &m) in medoids.iter().enumerate() {
                if pair_dist[i][m] < best_d {
                    best_d = pair_dist[i][m];
                    best_c = c_idx;
                }
            }
            if best_d <= threshold * 1.15 {
                next_clusters[best_c].push(i);
                assign[i] = best_c;
            } else {
                assign[i] = next_clusters.len();
                next_clusters.push(vec![i]);
            }
        }
        next_clusters.retain(|c| !c.is_empty());
        active_clusters = next_clusters;
    }

    for (cid, members) in active_clusters.iter().enumerate() {
        for &m in members {
            assign[m] = cid;
        }
    }
    assign
}

fn build_lines_and_transcript(glyphs: &[GlyphBox]) -> (Vec<VisualLine>, String, Vec<Vec<String>>) {
    let max_line = glyphs.iter().map(|g| g.line_idx).max().unwrap_or(0);
    let mut lines: Vec<VisualLine> = Vec::new();
    let mut transcript_lines: Vec<String> = Vec::new();
    let mut token_seqs: Vec<Vec<String>> = Vec::new();

    for li in 0..=max_line {
        let line_glyphs: Vec<&GlyphBox> = glyphs.iter().filter(|g| g.line_idx == li).collect();
        if line_glyphs.is_empty() {
            continue;
        }
        let max_word = line_glyphs.iter().map(|g| g.word_idx).max().unwrap_or(0);
        let mut words = Vec::new();
        let mut line_tokens = Vec::new();
        let mut word_strs = Vec::new();

        for wi in 0..=max_word {
            let wg: Vec<&GlyphBox> = line_glyphs
                .iter()
                .copied()
                .filter(|g| g.word_idx == wi)
                .collect();
            if wg.is_empty() {
                continue;
            }
            let min_x = wg.iter().map(|g| g.x).min().unwrap_or(0);
            let min_y = wg.iter().map(|g| g.y).min().unwrap_or(0);
            let max_x = wg.iter().map(|g| g.x + g.w).max().unwrap_or(0);
            let max_y = wg.iter().map(|g| g.y + g.h).max().unwrap_or(0);
            let clusters: Vec<String> = wg.iter().map(|g| g.cluster_id.clone()).collect();
            word_strs.push(clusters.join("-"));
            line_tokens.extend(clusters.iter().cloned());
            words.push(VisualWord {
                line_idx: li,
                word_idx: wi,
                x: min_x,
                y: min_y,
                w: max_x.saturating_sub(min_x),
                h: max_y.saturating_sub(min_y),
                glyph_clusters: clusters,
            });
        }
        transcript_lines.push(word_strs.join(" "));
        token_seqs.push(line_tokens);
        lines.push(VisualLine {
            line_idx: li,
            words,
        });
    }

    (lines, transcript_lines.join("\n"), token_seqs)
}

fn compute_direct_script_stats(sequences: &[Vec<String>]) -> (f64, f64, f64) {
    let mut unigrams: BTreeMap<&str, usize> = BTreeMap::new();
    let mut bigrams: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    let mut prev_totals: BTreeMap<&str, usize> = BTreeMap::new();
    let mut total = 0usize;
    let mut total_bg = 0usize;

    for seq in sequences {
        for tok in seq {
            *unigrams.entry(tok.as_str()).or_insert(0) += 1;
            total += 1;
        }
        for pair in seq.windows(2) {
            *bigrams
                .entry((pair[0].as_str(), pair[1].as_str()))
                .or_insert(0) += 1;
            *prev_totals.entry(pair[0].as_str()).or_insert(0) += 1;
            total_bg += 1;
        }
    }

    let h1 = if total == 0 {
        0.0
    } else {
        unigrams
            .values()
            .map(|&c| {
                let p = c as f64 / total as f64;
                if p > 0.0 { -p * p.log2() } else { 0.0 }
            })
            .sum()
    };

    let h_cond = if total_bg == 0 {
        0.0
    } else {
        bigrams
            .iter()
            .map(|(&(prev, _), &c_xy)| {
                let c_x = prev_totals.get(prev).copied().unwrap_or(1) as f64;
                let p_xy = c_xy as f64 / total_bg as f64;
                let p_cond = c_xy as f64 / c_x;
                if p_xy > 0.0 && p_cond > 0.0 {
                    -p_xy * p_cond.log2()
                } else {
                    0.0
                }
            })
            .sum()
    };

    let mut freqs: Vec<usize> = unigrams.values().copied().collect();
    freqs.sort_by(|a, b| b.cmp(a));
    let zipf_slope = if freqs.len() < 2 {
        0.0
    } else {
        let xs: Vec<f64> = (1..=freqs.len()).map(|r| (r as f64).ln()).collect();
        let ys: Vec<f64> = freqs.iter().map(|&f| (f.max(1) as f64).ln()).collect();
        let n = xs.len() as f64;
        let mx = xs.iter().sum::<f64>() / n;
        let my = ys.iter().sum::<f64>() / n;
        let sxx: f64 = xs.iter().map(|&x| (x - mx).powi(2)).sum();
        let sxy: f64 = xs.iter().zip(&ys).map(|(&x, &y)| (x - mx) * (y - my)).sum();
        if sxx < 1e-12 {
            0.0
        } else {
            (-sxy / sxx).max(0.0)
        }
    };

    (h1, h_cond, zipf_slope)
}

// ============================================================================
// 5. Evaluation Helpers (Unit Tests & Wave M2 Solari Benchmark)
// ============================================================================

/// Clustering, detection, and reading-order accuracy summary against rendered truth.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VisualClusteringEval {
    pub truth_count: usize,
    pub predicted_count: usize,
    pub matched_count: usize,
    pub detection_precision: f64,
    pub detection_recall: f64,
    pub detection_f1: f64,
    pub truth_vocab_size: usize,
    pub predicted_cluster_count: usize,
    pub cluster_purity: f64,
    pub inverse_purity: f64,
    pub v_measure: f64,
    pub reading_order_accuracy: f64,
}

/// Word-boundary segmentation F1 evaluation against rendered truth.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WordBoundaryEval {
    pub truth_word_count: usize,
    pub predicted_word_count: usize,
    pub true_positives: usize,
    pub false_positives: usize,
    pub false_negatives: usize,
    pub precision: f64,
    pub recall: f64,
    pub f1: f64,
}

fn match_truth_to_predicted(
    truth: &[RenderedGlyphTruth],
    predicted: &[GlyphBox],
) -> Vec<(usize, usize)> {
    let mut candidates: Vec<(f64, usize, usize)> = Vec::new();
    for (ti, t) in truth.iter().enumerate() {
        for (pi, p) in predicted.iter().enumerate() {
            let iou = box_iou((t.x, t.y, t.w, t.h), (p.x, p.y, p.w, p.h));
            let cx = p.centroid_x;
            let cy = p.centroid_y;
            let center_inside = cx >= (t.x as f64 - 3.0)
                && cx <= (t.x + t.w) as f64 + 3.0
                && cy >= (t.y as f64 - 3.0)
                && cy <= (t.y + t.h) as f64 + 3.0;
            if iou >= 0.20 || (center_inside && iou >= 0.05) {
                candidates.push((iou, ti, pi));
            }
        }
    }
    candidates.sort_by(|a, b| b.0.total_cmp(&a.0));

    let mut used_t = vec![false; truth.len()];
    let mut used_p = vec![false; predicted.len()];
    let mut matches = Vec::new();
    for (_iou, ti, pi) in candidates {
        if !used_t[ti] && !used_p[pi] {
            used_t[ti] = true;
            used_p[pi] = true;
            matches.push((ti, pi));
        }
    }
    matches.sort_by_key(|&(ti, _)| truth[ti].order_idx);
    matches
}

fn box_iou(a: (u32, u32, u32, u32), b: (u32, u32, u32, u32)) -> f64 {
    let ax1 = a.0 + a.2;
    let ay1 = a.1 + a.3;
    let bx1 = b.0 + b.2;
    let by1 = b.1 + b.3;

    let ix0 = a.0.max(b.0);
    let iy0 = a.1.max(b.1);
    let ix1 = ax1.min(bx1);
    let iy1 = ay1.min(by1);

    if ix1 <= ix0 || iy1 <= iy0 {
        return 0.0;
    }
    let inter = (ix1 - ix0) as f64 * (iy1 - iy0) as f64;
    let union = (a.2 as f64 * a.3 as f64) + (b.2 as f64 * b.3 as f64) - inter;
    if union <= 0.0 { 0.0 } else { inter / union }
}

/// Evaluate unsupervised allograph cluster purity, completeness (V-measure), detection F1, and reading order.
pub fn evaluate_visual_clustering(
    truth: &[RenderedGlyphTruth],
    predicted: &[GlyphBox],
) -> VisualClusteringEval {
    let matches = match_truth_to_predicted(truth, predicted);
    let matched_count = matches.len();
    let truth_count = truth.len();
    let predicted_count = predicted.len();

    let detection_precision = if predicted_count == 0 {
        0.0
    } else {
        matched_count as f64 / predicted_count as f64
    };
    let detection_recall = if truth_count == 0 {
        0.0
    } else {
        matched_count as f64 / truth_count as f64
    };
    let detection_f1 = if detection_precision + detection_recall > 0.0 {
        2.0 * detection_precision * detection_recall / (detection_precision + detection_recall)
    } else {
        0.0
    };

    let truth_vocab: BTreeSet<&str> = truth.iter().map(|t| t.glyph_id.as_str()).collect();
    let pred_vocab: BTreeSet<&str> = predicted.iter().map(|p| p.cluster_id.as_str()).collect();

    if matched_count == 0 {
        return VisualClusteringEval {
            truth_count,
            predicted_count,
            matched_count: 0,
            detection_precision,
            detection_recall,
            detection_f1,
            truth_vocab_size: truth_vocab.len(),
            predicted_cluster_count: pred_vocab.len(),
            cluster_purity: 0.0,
            inverse_purity: 0.0,
            v_measure: 0.0,
            reading_order_accuracy: 0.0,
        };
    }

    let mut joint: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    let mut by_cluster: BTreeMap<&str, BTreeMap<&str, usize>> = BTreeMap::new();
    let mut by_truth: BTreeMap<&str, BTreeMap<&str, usize>> = BTreeMap::new();
    let mut truth_totals: BTreeMap<&str, usize> = BTreeMap::new();
    let mut cluster_totals: BTreeMap<&str, usize> = BTreeMap::new();

    for &(ti, pi) in &matches {
        let t_lbl = truth[ti].glyph_id.as_str();
        let p_lbl = predicted[pi].cluster_id.as_str();
        *joint.entry((t_lbl, p_lbl)).or_insert(0) += 1;
        *by_cluster
            .entry(p_lbl)
            .or_default()
            .entry(t_lbl)
            .or_insert(0) += 1;
        *by_truth.entry(t_lbl).or_default().entry(p_lbl).or_insert(0) += 1;
        *truth_totals.entry(t_lbl).or_insert(0) += 1;
        *cluster_totals.entry(p_lbl).or_insert(0) += 1;
    }

    let purity_hits: usize = by_cluster
        .values()
        .map(|m| m.values().copied().max().unwrap_or(0))
        .sum();
    let inv_purity_hits: usize = by_truth
        .values()
        .map(|m| m.values().copied().max().unwrap_or(0))
        .sum();
    let cluster_purity = purity_hits as f64 / matched_count as f64;
    let inverse_purity = inv_purity_hits as f64 / matched_count as f64;

    let n = matched_count as f64;
    let h_c: f64 = truth_totals
        .values()
        .map(|&c| {
            let p = c as f64 / n;
            -p * p.log2()
        })
        .sum();
    let h_k: f64 = cluster_totals
        .values()
        .map(|&c| {
            let p = c as f64 / n;
            -p * p.log2()
        })
        .sum();
    let mut h_c_given_k = 0.0;
    for (p_lbl, m) in &by_cluster {
        let k_tot = cluster_totals[p_lbl] as f64;
        for &c in m.values() {
            h_c_given_k -= (c as f64 / n) * ((c as f64 / k_tot).log2());
        }
    }
    let mut h_k_given_c = 0.0;
    for (t_lbl, m) in &by_truth {
        let c_tot = truth_totals[t_lbl] as f64;
        for &c in m.values() {
            h_k_given_c -= (c as f64 / n) * ((c as f64 / c_tot).log2());
        }
    }
    let homogeneity = if h_c <= 1e-12 {
        1.0
    } else {
        (1.0 - h_c_given_k / h_c).clamp(0.0, 1.0)
    };
    let completeness = if h_k <= 1e-12 {
        1.0
    } else {
        (1.0 - h_k_given_c / h_k).clamp(0.0, 1.0)
    };
    let v_measure = if homogeneity + completeness > 0.0 {
        2.0 * homogeneity * completeness / (homogeneity + completeness)
    } else {
        0.0
    };

    // Concordant reading-order pairs out of all matched glyph pairs.
    let reading_order_accuracy = if matched_count < 2 {
        1.0
    } else {
        let mut concordant = 0usize;
        let mut total_pairs = 0usize;
        for i in 0..matched_count {
            for j in (i + 1)..matched_count {
                total_pairs += 1;
                if predicted[matches[i].1].order_idx < predicted[matches[j].1].order_idx {
                    concordant += 1;
                }
            }
        }
        concordant as f64 / total_pairs as f64
    };

    VisualClusteringEval {
        truth_count,
        predicted_count,
        matched_count,
        detection_precision,
        detection_recall,
        detection_f1,
        truth_vocab_size: truth_vocab.len(),
        predicted_cluster_count: pred_vocab.len(),
        cluster_purity,
        inverse_purity,
        v_measure,
        reading_order_accuracy,
    }
}

/// Evaluate predicted word-boundary accuracy (precision, recall, F1) against rendered truth.
pub fn evaluate_word_boundaries(
    truth: &[RenderedGlyphTruth],
    predicted: &[GlyphBox],
) -> WordBoundaryEval {
    let truth_words: BTreeSet<(usize, usize)> =
        truth.iter().map(|t| (t.line_idx, t.word_idx)).collect();
    let pred_words: BTreeSet<(usize, usize)> =
        predicted.iter().map(|p| (p.line_idx, p.word_idx)).collect();

    let matches = match_truth_to_predicted(truth, predicted);
    if matches.len() < 2 {
        return WordBoundaryEval {
            truth_word_count: truth_words.len(),
            predicted_word_count: pred_words.len(),
            true_positives: 0,
            false_positives: 0,
            false_negatives: 0,
            precision: 0.0,
            recall: 0.0,
            f1: 0.0,
        };
    }

    let mut tp = 0usize;
    let mut fp = 0usize;
    let mut fn_ = 0usize;
    for pair in matches.windows(2) {
        let (t0, p0) = (&truth[pair[0].0], &predicted[pair[0].1]);
        let (t1, p1) = (&truth[pair[1].0], &predicted[pair[1].1]);
        let t_break = (t0.line_idx != t1.line_idx) || (t0.word_idx != t1.word_idx);
        let p_break = (p0.line_idx != p1.line_idx) || (p0.word_idx != p1.word_idx);
        match (t_break, p_break) {
            (true, true) => tp += 1,
            (false, true) => fp += 1,
            (true, false) => fn_ += 1,
            (false, false) => {}
        }
    }

    let precision = if tp + fp == 0 {
        1.0
    } else {
        tp as f64 / (tp + fp) as f64
    };
    let recall = if tp + fn_ == 0 {
        1.0
    } else {
        tp as f64 / (tp + fn_) as f64
    };
    let f1 = if precision + recall > 0.0 {
        2.0 * precision * recall / (precision + recall)
    } else {
        0.0
    };

    WordBoundaryEval {
        truth_word_count: truth_words.len(),
        predicted_word_count: pred_words.len(),
        true_positives: tp,
        false_positives: fp,
        false_negatives: fn_,
        precision,
        recall,
        f1,
    }
}

// ============================================================================
// 6. Unit Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_multiglyph_corpus() -> Vec<Vec<Vec<usize>>> {
        // 6 lines using 20 distinct glyphs across realistic word lengths (2..5) with Zipf-like frequency skew.
        vec![
            vec![vec![0, 1, 2], vec![3, 4, 5, 6], vec![0, 7, 8]],
            vec![vec![9, 10, 11], vec![0, 1, 12], vec![13, 14, 2]],
            vec![vec![15, 16, 0, 5], vec![17, 18], vec![19, 3, 4]],
            vec![vec![1, 6, 7], vec![8, 9, 0], vec![10, 11, 12, 13]],
            vec![vec![14, 15, 16], vec![17, 18, 19], vec![0, 2, 5]],
            vec![vec![3, 7, 9], vec![4, 6, 11], vec![1, 10, 13, 19]],
        ]
    }

    #[test]
    fn clean_20_glyph_ltr_sheet_clusters_and_segments_words_accurately() {
        let inventory = default_glyph_inventory();
        assert!(inventory.len() >= 20);
        let sheet_plan = sample_multiglyph_corpus();
        let cfg = RenderSheetConfig {
            direction: ScriptDirection::LeftToRight,
            glyph_size_px: 34.0,
            stroke_width_px: 2.5,
            padding_px: 24,
            glyph_gap_px: 9.0,
            word_gap_px: 30.0,
            line_gap_px: 20.0,
            jitter_px: 0.0,
            noise_rate: 0.0,
            seed: 101,
            invert_polarity: false,
        };
        let rendered = render_glyph_sheet(&sheet_plan, &inventory, &cfg).expect("render clean");
        let report = analyze_visual_script(&rendered.image, &VisualScriptConfig::default())
            .expect("analyze clean");

        assert!(
            !report.abstained,
            "clean sheet must not abstain: {:?}",
            report.abstention_reason
        );
        assert_eq!(report.line_mode, LineMode::Horizontal);
        assert_eq!(report.detected_direction, ScriptDirection::LeftToRight);
        assert_eq!(report.ink_polarity, InkPolarity::DarkOnLight);
        assert!(!report.glyph_transcript.is_empty());

        let cluster_eval = evaluate_visual_clustering(&rendered.truth_glyphs, &report.glyphs);
        let word_eval = evaluate_word_boundaries(&rendered.truth_glyphs, &report.glyphs);

        assert!(
            cluster_eval.detection_f1 >= 0.98,
            "expected near-perfect glyph detection on clean sheet, got {:?}",
            cluster_eval
        );
        assert!(
            cluster_eval.cluster_purity >= 0.90,
            "expected clean cluster purity >= 0.90, got {:?}",
            cluster_eval
        );
        assert!(
            cluster_eval.v_measure >= 0.90,
            "expected clean V-measure >= 0.90 (no over-splitting), got {:?}",
            cluster_eval
        );
        assert!(
            cluster_eval.reading_order_accuracy >= 0.99,
            "expected exact LTR reading order, got {:?}",
            cluster_eval
        );
        assert!(
            word_eval.f1 >= 0.90,
            "expected clean word boundary F1 >= 0.90, got {:?}",
            word_eval
        );
        assert!(report.unigram_entropy_bits > 2.5);
        assert!(report.conditional_bigram_entropy_bits >= 0.0);
        assert_eq!(report.lines.len(), 6);
    }

    #[test]
    fn noisy_and_stroke_jittered_sheet_retains_high_purity_and_word_f1() {
        let inventory = default_glyph_inventory();
        let sheet_plan = sample_multiglyph_corpus();
        let cfg = RenderSheetConfig {
            direction: ScriptDirection::LeftToRight,
            glyph_size_px: 34.0,
            stroke_width_px: 2.5,
            padding_px: 24,
            glyph_gap_px: 9.5,
            word_gap_px: 30.0,
            line_gap_px: 20.0,
            jitter_px: 1.1,
            noise_rate: 0.015,
            seed: 2026,
            invert_polarity: false,
        };
        let rendered = render_glyph_sheet(&sheet_plan, &inventory, &cfg).expect("render noisy");
        let report = analyze_visual_script(&rendered.image, &VisualScriptConfig::default())
            .expect("analyze noisy");

        assert!(
            !report.abstained,
            "noisy+jittered sheet should not abstain: {:?}",
            report.abstention_reason
        );
        let cluster_eval = evaluate_visual_clustering(&rendered.truth_glyphs, &report.glyphs);
        let word_eval = evaluate_word_boundaries(&rendered.truth_glyphs, &report.glyphs);

        assert!(
            cluster_eval.cluster_purity >= 0.85,
            "expected noisy cluster purity >= 0.85, got {:?}",
            cluster_eval
        );
        assert!(
            cluster_eval.v_measure >= 0.85,
            "expected noisy V-measure >= 0.85, got {:?}",
            cluster_eval
        );
        assert!(
            word_eval.f1 >= 0.85,
            "expected noisy word boundary F1 >= 0.85, got {:?}",
            word_eval
        );
    }

    #[test]
    fn vertical_column_layout_and_inverted_polarity_work_cleanly() {
        let inventory = default_glyph_inventory();
        let cols = vec![
            vec![vec![0, 1, 2], vec![3, 4, 5], vec![6, 7]],
            vec![vec![8, 9, 10], vec![11, 12, 13], vec![0, 1]],
            vec![vec![14, 15, 16], vec![17, 18, 19], vec![2, 3]],
            vec![vec![20, 21, 22], vec![23, 4, 5], vec![8, 14]],
        ];
        let cfg = RenderSheetConfig {
            direction: ScriptDirection::TopToBottom,
            glyph_size_px: 34.0,
            stroke_width_px: 2.6,
            padding_px: 24,
            glyph_gap_px: 10.0,
            word_gap_px: 30.0,
            line_gap_px: 24.0,
            jitter_px: 0.4,
            noise_rate: 0.0,
            seed: 77,
            invert_polarity: true,
        };
        let rendered = render_glyph_sheet(&cols, &inventory, &cfg).expect("render vertical");
        let report = analyze_visual_script(&rendered.image, &VisualScriptConfig::default())
            .expect("analyze vertical");

        assert!(!report.abstained, "{:?}", report.abstention_reason);
        assert_eq!(report.line_mode, LineMode::VerticalColumns);
        assert_eq!(report.detected_direction, ScriptDirection::TopToBottom);
        assert_eq!(report.ink_polarity, InkPolarity::LightOnDark);
        assert_eq!(report.lines.len(), 4);

        let cluster_eval = evaluate_visual_clustering(&rendered.truth_glyphs, &report.glyphs);
        let word_eval = evaluate_word_boundaries(&rendered.truth_glyphs, &report.glyphs);
        assert!(
            cluster_eval.reading_order_accuracy >= 0.99,
            "vertical reading order mismatch: {:?}",
            cluster_eval
        );
        assert!(cluster_eval.cluster_purity >= 0.90, "{:?}", cluster_eval);
        assert!(word_eval.f1 >= 0.90, "{:?}", word_eval);
    }

    #[test]
    fn pgm_p2_p5_and_json_roundtrip_and_bounds_rejection() {
        let mut raw_pixels = Vec::with_capacity(6 * 4);
        // Include 0x20 (space) and 0x23 ('#') early to verify P5 delimiter handling.
        for i in 0..24u8 {
            raw_pixels.push(match i {
                0 => 0x20,
                1 => 0x23,
                _ => i.saturating_mul(10),
            });
        }
        let img = GrayImage::from_pixels(6, 4, raw_pixels).expect("valid image");

        let p5 = img.to_pgm_bytes().expect("to p5");
        let p5_back = GrayImage::from_pgm_bytes(&p5).expect("from p5");
        assert_eq!(p5_back, img);

        let p2 = img.to_pgm_p2_bytes().expect("to p2");
        let p2_back = GrayImage::from_pgm_bytes(&p2).expect("from p2");
        assert_eq!(p2_back, img);

        // Parse P2 with comments and non-255 maxval (15).
        let commented_p2 = b"P2\n# header comment\n2 2\n# maxval comment\n15\n0 5 10 15\n";
        let scaled = GrayImage::from_pgm_bytes(commented_p2).expect("commented p2");
        assert_eq!(scaled.pixels, vec![0, 85, 170, 255]);

        let json = img.to_json_str().expect("to json");
        let json_back = GrayImage::from_json_str(&json).expect("from json");
        assert_eq!(json_back, img);

        // Bounds & validation rejections.
        assert!(GrayImage::from_pixels(4, 4, vec![0; 15]).is_err());
        assert!(GrayImage::new(0, 10, 255).is_err());
        assert!(GrayImage::new(MAX_IMAGE_DIM + 1, 10, 255).is_err());
        assert!(GrayImage::from_json_str(r#"{"width":3,"height":3,"pixels":[1,2,3]}"#).is_err());
        assert!(GrayImage::from_pgm_bytes(b"P6\n2 2\n255\n0123").is_err());
        assert!(GrayImage::from_pgm_bytes(b"P5\n99999 99999\n255\n0").is_err());
        assert!(GrayImage::from_pgm_bytes(b"P5\n2 2\n0\n0123").is_err());
        assert!(GrayImage::from_pgm_bytes(b"P5\n2 2\n255\n\x00\x01").is_err());
        assert!(GrayImage::from_pgm_bytes(b"P2\n2 2\n10\n0 5 11 10\n").is_err());
    }

    #[test]
    fn negative_controls_blank_and_random_noise_abstain_with_zero_false_clusters() {
        let cfg = VisualScriptConfig::default();

        // 1. Uniform blank white & uniform dark canvases.
        let blank_white = GrayImage::new(320, 240, 255).expect("blank white");
        let rep_white = analyze_visual_script(&blank_white, &cfg).expect("analyze blank white");
        assert!(rep_white.abstained);
        assert!(rep_white.glyphs.is_empty());
        assert!(rep_white.lines.is_empty());
        assert!(rep_white.glyph_transcript.is_empty());
        assert_eq!(rep_white.unique_cluster_count, 0);
        assert_eq!(rep_white.script_class, ScriptClassEstimate::Abstained);

        let blank_dark = GrayImage::new(200, 150, 12).expect("blank dark");
        let rep_dark = analyze_visual_script(&blank_dark, &cfg).expect("analyze blank dark");
        assert!(rep_dark.abstained);
        assert_eq!(rep_dark.unique_cluster_count, 0);

        // 2. High-density salt-and-pepper noise (no glyphs).
        let mut rng = 99991u64;
        let mut sp_pixels = vec![255u8; 320 * 240];
        for px in &mut sp_pixels {
            if next_f64(&mut rng) < 0.28 {
                *px = if next_f64(&mut rng) < 0.65 { 0 } else { 255 };
            }
        }
        let sp_img = GrayImage::from_pixels(320, 240, sp_pixels).expect("sp img");
        let rep_sp = analyze_visual_script(&sp_img, &cfg).expect("analyze sp");
        assert!(
            rep_sp.abstained,
            "dense salt-and-pepper noise must abstain, got {} glyphs / {} clusters",
            rep_sp.glyphs.len(),
            rep_sp.unique_cluster_count
        );
        assert!(rep_sp.glyphs.is_empty());
        assert_eq!(rep_sp.unique_cluster_count, 0);

        // 3. Uniform random grayscale pixels [0..=255].
        let mut rand_pixels = vec![0u8; 256 * 256];
        for px in &mut rand_pixels {
            *px = (next_f64(&mut rng) * 255.0) as u8;
        }
        let rand_img = GrayImage::from_pixels(256, 256, rand_pixels).expect("rand img");
        let rep_rand = analyze_visual_script(&rand_img, &cfg).expect("analyze rand");
        assert!(rep_rand.abstained);
        assert!(rep_rand.glyphs.is_empty());
        assert_eq!(rep_rand.unique_cluster_count, 0);
    }

    #[test]
    fn script_class_estimator_and_rtl_detection_work_cleanly() {
        assert_eq!(
            ScriptClassEstimator::classify_by_cluster_count(0),
            ScriptClassEstimate::Abstained
        );
        assert_eq!(
            ScriptClassEstimator::classify_by_cluster_count(18),
            ScriptClassEstimate::Abjad
        );
        assert_eq!(
            ScriptClassEstimator::classify_by_cluster_count(26),
            ScriptClassEstimate::Alphabet
        );
        assert_eq!(
            ScriptClassEstimator::classify_by_cluster_count(52),
            ScriptClassEstimate::Abugida
        );
        assert_eq!(
            ScriptClassEstimator::classify_by_cluster_count(90),
            ScriptClassEstimate::Syllabary
        );
        assert_eq!(
            ScriptClassEstimator::classify_by_cluster_count(500),
            ScriptClassEstimate::Logography
        );

        // RTL with differing line lengths -> ragged left edge, aligned right edge -> auto-detected RTL!
        let inventory = default_glyph_inventory();
        let rtl_lines = vec![
            vec![vec![0, 1, 2], vec![3, 4, 5], vec![6, 7, 8]],
            vec![vec![9, 10], vec![11, 12]],
        ];
        let cfg = RenderSheetConfig {
            direction: ScriptDirection::RightToLeft,
            ..RenderSheetConfig::default()
        };
        let rendered = render_glyph_sheet(&rtl_lines, &inventory, &cfg).expect("render rtl");
        let report = analyze_visual_script(&rendered.image, &VisualScriptConfig::default())
            .expect("analyze rtl");
        assert!(!report.abstained);
        assert_eq!(report.detected_direction, ScriptDirection::RightToLeft);
        let eval = evaluate_visual_clustering(&rendered.truth_glyphs, &report.glyphs);
        assert!(eval.reading_order_accuracy >= 0.99, "{:?}", eval);
        assert!(eval.cluster_purity >= 0.90, "{:?}", eval);
    }

    #[test]
    fn full_24_glyph_inventory_stress_and_euler_hole_diversity() {
        let inventory = default_glyph_inventory();
        assert_eq!(inventory.len(), 24);
        // 8 lines covering all 24 symbols (each appearing 3+ times) in structured words -> 88 tokens (>= 40 for ScriptEntropyProfile).
        let lines = vec![
            vec![vec![0, 1, 2], vec![3, 4, 5], vec![6, 7, 8]],
            vec![vec![9, 10, 11], vec![12, 13, 14], vec![15, 16, 17]],
            vec![vec![18, 19, 20], vec![21, 22, 23], vec![0, 4, 8]],
            vec![vec![1, 5, 9], vec![2, 6, 10], vec![3, 7, 11]],
            vec![vec![12, 16, 20], vec![13, 17, 21], vec![14, 18, 22]],
            vec![vec![15, 19, 23], vec![0, 1, 3], vec![2, 5, 7]],
            vec![vec![4, 6, 12], vec![8, 9, 14], vec![10, 11, 16]],
            vec![vec![13, 15, 18], vec![17, 20, 22], vec![19, 21, 23, 0]],
        ];

        let clean_cfg = RenderSheetConfig {
            glyph_size_px: 28.0,
            stroke_width_px: 2.2,
            padding_px: 20,
            glyph_gap_px: 8.0,
            word_gap_px: 24.0,
            line_gap_px: 16.0,
            jitter_px: 0.0,
            noise_rate: 0.0,
            seed: 55,
            ..RenderSheetConfig::default()
        };
        let clean = render_glyph_sheet(&lines, &inventory, &clean_cfg).expect("render 24 clean");
        // Round-trip through PGM P5 before analysis to prove zero truth leakage.
        let pgm = clean.image.to_pgm_bytes().expect("to pgm");
        let decoded_img = GrayImage::from_pgm_bytes(&pgm).expect("from pgm");
        let clean_rep =
            analyze_visual_script(&decoded_img, &VisualScriptConfig::default()).expect("analyze");
        assert!(!clean_rep.abstained);

        let clean_eval = evaluate_visual_clustering(&clean.truth_glyphs, &clean_rep.glyphs);
        let clean_words = evaluate_word_boundaries(&clean.truth_glyphs, &clean_rep.glyphs);
        assert!(clean_eval.cluster_purity >= 0.90, "{:?}", clean_eval);
        assert!(clean_eval.v_measure >= 0.90, "{:?}", clean_eval);
        assert!(clean_words.f1 >= 0.95, "{:?}", clean_words);
        assert_eq!(
            clean_rep.entropy_profile.total_tokens,
            clean_rep.glyphs.len()
        );

        // Verify glyphs span 0, 1, and 2 topological Euler holes.
        let hole_counts: BTreeSet<usize> = clean_rep.glyphs.iter().map(|g| g.euler_holes).collect();
        assert!(
            hole_counts.contains(&0) && hole_counts.contains(&1) && hole_counts.contains(&2),
            "expected 0, 1, and 2 Euler holes across 24 glyphs, got {:?}",
            hole_counts
        );

        // Noisy + jittered pass across all 24 symbols.
        let noisy_cfg = RenderSheetConfig {
            jitter_px: 1.2,
            noise_rate: 0.02,
            seed: 888,
            ..clean_cfg
        };
        let noisy = render_glyph_sheet(&lines, &inventory, &noisy_cfg).expect("render 24 noisy");
        let noisy_rep =
            analyze_visual_script(&noisy.image, &VisualScriptConfig::default()).expect("analyze");
        assert!(!noisy_rep.abstained);
        let noisy_eval = evaluate_visual_clustering(&noisy.truth_glyphs, &noisy_rep.glyphs);
        let noisy_words = evaluate_word_boundaries(&noisy.truth_glyphs, &noisy_rep.glyphs);
        assert!(noisy_eval.cluster_purity >= 0.85, "{:?}", noisy_eval);
        assert!(noisy_eval.v_measure >= 0.85, "{:?}", noisy_eval);
        assert!(noisy_words.f1 >= 0.85, "{:?}", noisy_words);
    }

    fn draw_glyph_into_canvas(
        pixels: &mut [u8],
        dim: (u32, u32),
        spec: &GlyphSpec,
        rect: (f32, f32, f32, f32),
        stroke_w: f32,
        colors: (u8, u8),
    ) {
        let (w, h) = dim;
        let (x0, y0, gw, gh) = rect;
        let (ink_val, bg_val) = colors;
        let mut cov = vec![0.0f32; (w as usize) * (h as usize)];
        let mut rng = 12345u64;
        let _ = rasterize_glyph_into_coverage(
            &mut cov, w, h, spec, x0, y0, gw, gh, stroke_w, 0.0, &mut rng,
        );
        for (px, &c) in pixels.iter_mut().zip(cov.iter()) {
            if c > 0.0 {
                let blend = f32::from(bg_val) * (1.0 - c) + f32::from(ink_val) * c;
                *px = blend.round().clamp(0.0, 255.0) as u8;
            }
        }
    }

    #[test]
    fn dark_framed_two_panel_card_decodes_cleanly_without_speckle_abstention() {
        let inventory = default_glyph_inventory();
        // 1. Mimic docs/eval/bank.png: dark outer border (#1E2B3E ~ luma 48) wrapping two bright
        //    cards (cream 248 and pale ice-blue 238) with dark text strokes and a center divider.
        let w = 1120u32;
        let h = 380u32;
        let mut pixels = vec![48u8; (w * h) as usize];

        let cards = [(34u32, 540u32, 248u8), (580u32, 1086u32, 238u8)];
        for &(x_lo, x_hi, card_bg) in &cards {
            for y in 34..346u32 {
                let row = (y * w) as usize;
                for x in x_lo..x_hi {
                    pixels[row + x as usize] = card_bg;
                }
            }
        }

        // Render two panels of 4 multi-glyph words each (with realistic spacing & i-dot-like symbols).
        let panel_words: [&[&[usize]]; 2] = [
            &[&[0, 5, 7], &[4, 8, 9, 10], &[1, 11, 12], &[14, 15, 16]],
            &[&[0, 5, 7], &[1, 11, 12], &[17, 18, 19], &[2, 20, 21]],
        ];
        for (p_idx, &(x_lo, _, card_bg)) in cards.iter().enumerate() {
            let mut cursor_x = x_lo as f32 + 34.0;
            let base_y = 172.0f32;
            for (wi, word) in panel_words[p_idx].iter().enumerate() {
                if wi > 0 {
                    cursor_x += 22.0;
                }
                for (gi, &g_idx) in word.iter().enumerate() {
                    if gi > 0 {
                        cursor_x += 5.0;
                    }
                    let spec = &inventory[g_idx];
                    let gw = 26.0 * spec.aspect_width;
                    draw_glyph_into_canvas(
                        &mut pixels,
                        (w, h),
                        spec,
                        (cursor_x, base_y, gw, 28.0),
                        2.5,
                        (45, card_bg),
                    );
                    cursor_x += gw;
                }
            }
        }

        let card_img = GrayImage::from_pixels(w, h, pixels).expect("valid card img");
        let rep = analyze_visual_script(&card_img, &VisualScriptConfig::default())
            .expect("analyze dark-framed card");
        assert!(
            !rep.abstained,
            "dark-framed two-panel card must not falsely abstain: {:?}",
            rep.abstention_reason
        );
        assert_eq!(rep.ink_polarity, InkPolarity::DarkOnLight);
        assert_eq!(rep.binarization_mode, "sauvola_dark_on_light");
        assert!(
            rep.estimated_skew_deg.abs() < 1.5,
            "unskewed card should not rotate: {}",
            rep.estimated_skew_deg
        );
        assert!(!rep.lines.is_empty());
        let total_words: usize = rep.lines.iter().map(|l| l.words.len()).sum();
        assert!(
            total_words >= 8,
            "inter-panel gap must not collapse intra-panel words, got {total_words} words: {:?}",
            rep.glyph_transcript
        );
        assert!(
            rep.glyphs.len() >= 24,
            "expected >= 24 decoded glyphs, got {}",
            rep.glyphs.len()
        );
        for g in &rep.glyphs {
            assert!(
                g.x >= 34 && g.x + g.w <= 1086 && g.y >= 34 && g.y + g.h <= 346,
                "outer frame leaked into glyph boxes: {g:?}"
            );
        }

        // 2. Thin closed 2px panel borders + majority-dark outer frame (>55% dark pixels).
        let mw = 640u32;
        let mh = 320u32;
        let mut maj_dark = vec![38u8; (mw * mh) as usize];
        // Bright card is only ~40% of area (120..520 x 70..250 -> 400x180 = 72k / 204.8k = 35%).
        for y in 70..250u32 {
            let row = (y * mw) as usize;
            for x in 120..520u32 {
                let on_thin_inner_box = (86..=234).contains(&y)
                    && (136..=504).contains(&x)
                    && (y <= 87 || y >= 233 || x <= 137 || x >= 503);
                maj_dark[row + x as usize] = if on_thin_inner_box { 40 } else { 246 };
            }
        }
        let mut cx = 158.0f32;
        for word in [&[0usize, 1, 2][..], &[5, 7, 10][..], &[12, 16, 20][..]] {
            for &gi in word {
                let spec = &inventory[gi];
                let gw = 26.0 * spec.aspect_width;
                draw_glyph_into_canvas(
                    &mut maj_dark,
                    (mw, mh),
                    spec,
                    (cx, 144.0, gw, 28.0),
                    2.4,
                    (36, 246),
                );
                cx += gw + 6.0;
            }
            cx += 20.0;
        }
        let maj_img = GrayImage::from_pixels(mw, mh, maj_dark).expect("maj dark");
        let maj_rep = analyze_visual_script(&maj_img, &VisualScriptConfig::default())
            .expect("analyze majority dark border");
        assert!(
            !maj_rep.abstained,
            "majority-dark border + thin closed inner frame must decode: {:?}",
            maj_rep.abstention_reason
        );
        assert_eq!(maj_rep.ink_polarity, InkPolarity::DarkOnLight);
        assert!(maj_rep.glyphs.len() >= 9);

        // 3. Negative control: dark-framed card filled ONLY with random salt-and-pepper noise MUST abstain!
        let mut noisy_card = vec![48u8; (640 * 320) as usize];
        let mut rng = 7771u64;
        for y in 40..280u32 {
            let row = (y * 640) as usize;
            for x in 40..600u32 {
                noisy_card[row + x as usize] = if next_f64(&mut rng) < 0.22 { 20 } else { 246 };
            }
        }
        let noisy_card_img = GrayImage::from_pixels(640, 320, noisy_card).expect("noisy card");
        let noisy_card_rep = analyze_visual_script(&noisy_card_img, &VisualScriptConfig::default())
            .expect("analyze noisy card");
        assert!(
            noisy_card_rep.abstained,
            "dark frame containing speckle soup must still abstain"
        );
        assert_eq!(noisy_card_rep.script_class, ScriptClassEstimate::Abstained);
    }

    #[test]
    fn skewed_vignette_sheet_deskews_and_clusters_with_high_purity() {
        let inventory = default_glyph_inventory();
        let sheet_plan = sample_multiglyph_corpus();
        let cfg = RenderSheetConfig {
            direction: ScriptDirection::LeftToRight,
            glyph_size_px: 34.0,
            stroke_width_px: 2.6,
            padding_px: 44,
            glyph_gap_px: 9.5,
            word_gap_px: 30.0,
            line_gap_px: 22.0,
            jitter_px: 0.0,
            noise_rate: 0.0,
            seed: 314,
            invert_polarity: false,
        };
        let rendered = render_glyph_sheet(&sheet_plan, &inventory, &cfg).expect("render base");

        // Forward-rotate by +6.0 degrees and apply an uneven radial vignette gradient.
        let mut skewed = rotate_gray_bilinear(&rendered.image, 6.0);
        let w = skewed.width as f64;
        let h = skewed.height as f64;
        let cx = (w - 1.0) * 0.5;
        let cy = (h - 1.0) * 0.5;
        for y in 0..skewed.height {
            let ny = (y as f64 - cy) / (h * 0.5);
            for x in 0..skewed.width {
                let nx = (x as f64 - cx) / (w * 0.5);
                let vig = (1.0 - 0.34 * (nx * nx + ny * ny)).max(0.42);
                let idx = (y as usize) * (skewed.width as usize) + (x as usize);
                skewed.pixels[idx] = (f64::from(skewed.pixels[idx]) * vig)
                    .round()
                    .clamp(0.0, 255.0) as u8;
            }
        }

        let report = analyze_visual_script(&skewed, &VisualScriptConfig::default())
            .expect("analyze skewed vignette");
        assert!(
            !report.abstained,
            "skewed vignette sheet should not abstain: {:?}",
            report.abstention_reason
        );
        assert!(
            report.estimated_skew_deg.abs() >= 3.0,
            "expected |estimated_skew_deg| >= 3.0 on +6 deg sheet, got {}",
            report.estimated_skew_deg
        );
        assert_eq!(report.binarization_mode, "sauvola_dark_on_light");
        assert_eq!(report.lines.len(), 6);

        let cluster_eval = evaluate_visual_clustering(&rendered.truth_glyphs, &report.glyphs);
        let word_eval = evaluate_word_boundaries(&rendered.truth_glyphs, &report.glyphs);
        assert!(
            cluster_eval.cluster_purity >= 0.90,
            "expected skewed vignette cluster purity >= 0.90, got {:?}",
            cluster_eval
        );
        assert!(
            word_eval.f1 >= 0.85,
            "expected skewed vignette word F1 >= 0.85, got {:?}",
            word_eval
        );

        // Inverted polarity (-6.0 deg skewed LightOnDark with uneven brightness gradient).
        let inv_rendered = render_glyph_sheet(
            &sheet_plan,
            &inventory,
            &RenderSheetConfig {
                invert_polarity: true,
                seed: 628,
                ..cfg
            },
        )
        .expect("render inv");
        let mut inv_skewed = rotate_gray_bilinear(&inv_rendered.image, -6.0);
        for y in 0..inv_skewed.height {
            let fy = y as f64 / inv_skewed.height.max(1) as f64;
            for x in 0..inv_skewed.width {
                let fx = x as f64 / inv_skewed.width.max(1) as f64;
                let idx = (y as usize) * (inv_skewed.width as usize) + (x as usize);
                let orig = f64::from(inv_skewed.pixels[idx]);
                // Raise dark background gradient up to ~115 on right/bottom while keeping bright ink bright.
                let lift = (115.0 * 0.5 * (fx + fy)) * (1.0 - orig / 255.0);
                inv_skewed.pixels[idx] = (orig + lift).round().clamp(0.0, 255.0) as u8;
            }
        }
        let inv_rep = analyze_visual_script(&inv_skewed, &VisualScriptConfig::default())
            .expect("analyze inv skewed");
        assert!(!inv_rep.abstained, "{:?}", inv_rep.abstention_reason);
        assert_eq!(inv_rep.ink_polarity, InkPolarity::LightOnDark);
        assert_eq!(inv_rep.binarization_mode, "sauvola_light_on_dark");
        assert!(inv_rep.estimated_skew_deg.abs() >= 3.0);
        let inv_eval = evaluate_visual_clustering(&inv_rendered.truth_glyphs, &inv_rep.glyphs);
        assert!(inv_eval.cluster_purity >= 0.90, "{:?}", inv_eval);
    }

    #[test]
    fn negative_controls_speckle_soup_insufficient_samples_and_serde_compat() {
        let cfg = VisualScriptConfig::default();

        // 1. Dense speckled noise soup without cohesive glyph bodies (many 2x4..3x4 flecks).
        let mut soup = vec![255u8; 320 * 240];
        let mut rng = 424242u64;
        for _ in 0..380 {
            let sx = (next_f64(&mut rng) * 310.0) as usize;
            let sy = (next_f64(&mut rng) * 230.0) as usize;
            for dy in 0..3 {
                for dx in 0..3 {
                    soup[(sy + dy) * 320 + (sx + dx)] = 10;
                }
            }
        }
        let soup_img = GrayImage::from_pixels(320, 240, soup).expect("soup img");
        let soup_rep = analyze_visual_script(&soup_img, &cfg).expect("analyze soup");
        assert!(soup_rep.abstained);
        assert_eq!(soup_rep.script_class, ScriptClassEstimate::Abstained);
        assert!(soup_rep.glyphs.is_empty());

        // 2. Insufficient sample count (only 2 glyphs < min_glyph_count = 3).
        let inventory = default_glyph_inventory();
        let two_glyphs = vec![vec![vec![0, 1]]];
        let few = render_glyph_sheet(&two_glyphs, &inventory, &RenderSheetConfig::default())
            .expect("render 2 glyphs");
        let few_rep = analyze_visual_script(&few.image, &cfg).expect("analyze 2 glyphs");
        assert!(few_rep.abstained);
        assert_eq!(few_rep.script_class, ScriptClassEstimate::Abstained);

        // 3. Backward-compatible serde deserialization when new fields are omitted.
        let sample_rep = soup_rep.clone();
        let mut val = serde_json::to_value(&sample_rep).expect("to value");
        if let Some(obj) = val.as_object_mut() {
            obj.remove("estimated_skew_deg");
            obj.remove("binarization_mode");
        }
        let legacy_json = serde_json::to_string(&val).expect("legacy json");
        let parsed: VisualScriptReport =
            serde_json::from_str(&legacy_json).expect("deserialize legacy report");
        assert_eq!(parsed.estimated_skew_deg, 0.0);
        assert_eq!(parsed.binarization_mode, "");
    }
}
