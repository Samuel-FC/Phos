//! Video modes a connector offers, and the one that fits a screen.

/// A video mode (`IDeckLinkDisplayMode`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplayMode {
    /// Its `BMDDisplayMode` code (a four-character code: `Hp50`).
    pub code: u32,
    /// The driver's name for it: "1080p50".
    pub name: String,
    pub width: u32,
    pub height: u32,
    /// Frame duration and time scale: 1000 / 50000 is 50 frames a second.
    pub duration: i64,
    pub scale: i64,
    /// Whole frames (progressive or PsF), not fields.
    pub progressive: bool,
}

impl DisplayMode {
    /// The mode's code as text ("Hp50"), as settings store it.
    pub fn fourcc(&self) -> String {
        fourcc(self.code)
    }

    /// Frames a second (25.0, 59.94…).
    pub fn fps(&self) -> f64 {
        if self.duration > 0 {
            self.scale as f64 / self.duration as f64
        } else {
            0.0
        }
    }

    /// Whether it runs at `num / den` frames a second exactly.
    pub fn runs_at(&self, num: i64, den: i64) -> bool {
        self.scale * den == self.duration * num
    }
}

/// A `BMDDisplayMode` code as text ("Hp50").
pub fn fourcc(code: u32) -> String {
    code.to_be_bytes().iter().map(|&b| char::from(b)).collect()
}

/// A `BMDDisplayMode` code from text ("Hp50"), if it is four characters.
pub fn parse_fourcc(text: &str) -> Option<u32> {
    let bytes: [u8; 4] = text.as_bytes().try_into().ok()?;
    Some(u32::from_be_bytes(bytes))
}

/// The mode that fits a screen of `width` × `height` at `num / den` frames
/// a second best: the same size and rate, else the same rate at the closest
/// size (the same shape first), else the same size, else the first whole-
/// frame mode. Interlaced modes are only taken when nothing else is there.
pub fn pick(
    modes: &[DisplayMode],
    width: u32,
    height: u32,
    num: i64,
    den: i64,
) -> Option<&DisplayMode> {
    let same_shape = |m: &DisplayMode| {
        u64::from(m.width) * u64::from(height) == u64::from(m.height) * u64::from(width)
    };
    let distance = |m: &DisplayMode| m.width.abs_diff(width) + m.height.abs_diff(height);
    let progressive = || modes.iter().filter(|m| m.progressive);
    progressive()
        .find(|m| m.width == width && m.height == height && m.runs_at(num, den))
        .or_else(|| {
            progressive()
                .filter(|m| m.runs_at(num, den))
                .min_by_key(|m| (!same_shape(m), distance(m)))
        })
        .or_else(|| progressive().find(|m| m.width == width && m.height == height))
        .or_else(|| progressive().next())
        .or_else(|| modes.first())
}

/// The smallest whole-frame mode at `num / den` frames a second that holds
/// a screen of `width` × `height` pixel for pixel (FB-43: a 3072×1152 LED
/// wall at 50 fps → 2160p50), else what [`pick`] picks.
pub fn pick_holding(
    modes: &[DisplayMode],
    width: u32,
    height: u32,
    num: i64,
    den: i64,
) -> Option<&DisplayMode> {
    modes
        .iter()
        .filter(|m| m.progressive && m.runs_at(num, den))
        .filter(|m| m.width >= width && m.height >= height)
        .min_by_key(|m| u64::from(m.width) * u64::from(m.height))
        .or_else(|| pick(modes, width, height, num, den))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(
        code: &str,
        width: u32,
        height: u32,
        scale: i64,
        duration: i64,
        progressive: bool,
    ) -> DisplayMode {
        DisplayMode {
            code: parse_fourcc(code).unwrap_or_default(),
            name: code.to_owned(),
            width,
            height,
            duration,
            scale,
            progressive,
        }
    }

    fn modes() -> Vec<DisplayMode> {
        vec![
            mode("Hi50", 1920, 1080, 25000, 1000, false),
            mode("Hp25", 1920, 1080, 25000, 1000, true),
            mode("Hp50", 1920, 1080, 50000, 1000, true),
            mode("Hp59", 1920, 1080, 60000, 1001, true),
            mode("hp50", 1280, 720, 50000, 1000, true),
            mode("4k50", 3840, 2160, 50000, 1000, true),
        ]
    }

    #[test]
    fn codes_read_as_text_and_back() {
        assert_eq!(fourcc(0x4870_3530), "Hp50");
        assert_eq!(parse_fourcc("Hp50"), Some(0x4870_3530));
        assert_eq!(parse_fourcc("too long"), None);
    }

    #[test]
    fn a_screen_gets_its_own_size_and_rate() {
        let modes = modes();
        let code = |w, h, num, den| pick(&modes, w, h, num, den).map(DisplayMode::fourcc);
        assert_eq!(code(1920, 1080, 50, 1).as_deref(), Some("Hp50"));
        assert_eq!(code(1920, 1080, 60000, 1001).as_deref(), Some("Hp59"));
        assert_eq!(code(3840, 2160, 50, 1).as_deref(), Some("4k50"));
        // 25 fps takes the progressive mode, never 1080i50.
        assert_eq!(code(1920, 1080, 25, 1).as_deref(), Some("Hp25"));
        // No 1920×1200: the closest size at the same rate.
        assert_eq!(code(1920, 1200, 50, 1).as_deref(), Some("Hp50"));
        // 1280×720 at 30: no such rate, so the same size.
        assert_eq!(code(1280, 720, 30, 1).as_deref(), Some("hp50"));
        assert!(modes[5].runs_at(50, 1) && (modes[3].fps() - 59.94).abs() < 0.01);
    }

    #[test]
    fn a_screen_placed_top_left_gets_the_smallest_mode_that_holds_it() {
        let modes = modes();
        let code = |w, h, num, den| pick_holding(&modes, w, h, num, den).map(DisplayMode::fourcc);
        assert_eq!(code(3072, 1152, 50, 1).as_deref(), Some("4k50"));
        assert_eq!(code(1280, 720, 50, 1).as_deref(), Some("hp50"));
        assert_eq!(code(1600, 900, 50, 1).as_deref(), Some("Hp50"));
        // Bigger than any mode: the best fit, cut off.
        assert_eq!(code(7680, 2160, 50, 1).as_deref(), Some("4k50"));
    }
}
