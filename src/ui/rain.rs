//! Digital rain.

use std::time::{SystemTime, UNIX_EPOCH};

use super::canvas::{Canvas, Style};

/// Half-width katakana and digits: all exactly one terminal column wide.
const GLYPHS: &str = "ｦｧｨｩｪｫｬｭｮｯｱｲｳｴｵｶｷｸｹｺｻｼｽｾｿﾀﾁﾂﾃﾄﾅﾆﾇﾈﾉﾊﾋﾌﾍﾎﾏﾐﾑﾒﾓﾔﾕﾖﾗﾘﾙﾚﾛﾜﾝ0123456789:=*+<>";

struct Drop {
    head: f32,
    speed: f32,
    length: f32,
}

pub struct Rain {
    width: usize,
    height: usize,
    drops: Vec<Drop>,
    glyphs: Vec<char>,
    alphabet: Vec<char>,
    rng: Rng,
}

impl Rain {
    pub fn new(width: usize, height: usize) -> Self {
        let mut rain = Self {
            width: 0,
            height: 0,
            drops: Vec::new(),
            glyphs: Vec::new(),
            alphabet: GLYPHS.chars().collect(),
            rng: Rng::from_clock(),
        };
        rain.resize(width, height);
        rain
    }

    pub fn resize(&mut self, width: usize, height: usize) {
        self.width = width;
        self.height = height;
        self.glyphs = (0..width * height).map(|_| self.random_glyph()).collect();
        self.drops = (0..width)
            .map(|_| {
                let mut drop = self.spawn_drop();
                // Start mid-fall so the screen is alive from the first frame.
                drop.head = self.rng.range(-(height as f32), height as f32);
                drop
            })
            .collect();
    }

    pub fn tick(&mut self) {
        for index in 0..self.drops.len() {
            self.drops[index].head += self.drops[index].speed;
            if self.drops[index].head - self.drops[index].length > self.height as f32 {
                self.drops[index] = self.spawn_drop();
            }
        }
        for _ in 0..self.glyphs.len() / 40 {
            let index = self.rng.below(self.glyphs.len());
            self.glyphs[index] = self.random_glyph();
        }
    }

    /// Paints the rain; `dim` keeps it in the background behind other content.
    pub fn draw(&self, canvas: &mut Canvas, dim: bool) {
        for (x, drop) in self.drops.iter().enumerate() {
            let head = drop.head.floor() as i64;
            for distance in 0..drop.length as i64 {
                let y = head - distance;
                if y < 0 || y >= self.height as i64 {
                    continue;
                }
                let glyph = self.glyphs[y as usize * self.width + x];
                let style = shade(distance as f32, drop.length, dim);
                canvas.set(x, y as usize, glyph, style);
            }
        }
    }

    fn spawn_drop(&mut self) -> Drop {
        let height = self.height.max(1) as f32;
        Drop {
            head: -self.rng.range(0.0, height * 1.5),
            speed: self.rng.range(0.35, 1.1),
            length: self.rng.range(5.0, (height * 0.8).max(6.0)),
        }
    }

    fn random_glyph(&mut self) -> char {
        self.alphabet[self.rng.below(self.alphabet.len())]
    }
}

/// White-hot head, green trail fading to black.
fn shade(distance: f32, length: f32, dim: bool) -> Style {
    let fade = distance / length;
    if dim {
        return Style::fg(match fade {
            _ if distance < 1.0 => 34,
            f if f < 0.4 => 28,
            _ => 22,
        });
    }
    match fade {
        _ if distance < 1.0 => Style::fg(231).bold(),
        _ if distance < 2.0 => Style::fg(157),
        f if f < 0.3 => Style::fg(46),
        f if f < 0.5 => Style::fg(40),
        f if f < 0.7 => Style::fg(34),
        f if f < 0.9 => Style::fg(28),
        _ => Style::fg(22),
    }
}

/// xorshift64*: plenty for falling glyphs, and no dependency.
struct Rng(u64);

impl Rng {
    fn from_clock() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64);
        Self(nanos | 1)
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound.max(1) as u64) as usize
    }

    fn range(&mut self, low: f32, high: f32) -> f32 {
        let unit = (self.next() >> 40) as f32 / (1u64 << 24) as f32;
        low + unit * (high - low)
    }
}

#[cfg(test)]
mod tests {
    use unicode_width::UnicodeWidthChar;

    use super::*;

    #[test]
    fn every_glyph_is_one_column_wide() {
        for glyph in GLYPHS.chars() {
            assert_eq!(glyph.width(), Some(1), "{glyph:?}");
        }
    }

    #[test]
    fn rain_survives_ticks_resizes_and_tiny_screens() {
        for (width, height) in [(80, 24), (1, 1), (0, 0), (3, 200)] {
            let mut rain = Rain::new(width, height);
            let mut canvas = Canvas::new(width, height);
            for _ in 0..500 {
                rain.tick();
                rain.draw(&mut canvas, false);
                rain.draw(&mut canvas, true);
            }
            rain.resize(height, width);
            rain.tick();
        }
    }

    #[test]
    fn rain_actually_falls() {
        let mut rain = Rain::new(40, 20);
        let mut canvas = Canvas::new(40, 20);
        for _ in 0..30 {
            rain.tick();
        }
        rain.draw(&mut canvas, false);
        assert!(canvas.text().chars().any(|ch| GLYPHS.contains(ch)));
    }
}
