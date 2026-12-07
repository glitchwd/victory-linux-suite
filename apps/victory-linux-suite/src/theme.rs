//! The logo's look: colour palette, animation and speed. All three are user choices
//! saved in the config file (`config.json`) and edited from the `T` modal.

use ratatui::style::Color;
use serde::{Deserialize, Serialize};

/// The logo's colour palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemePalette {
    #[serde(alias = "vice_city")]
    Sunset,
    CyberNeon,
    Bloodline,
    Stealth,
}

impl ThemePalette {
    pub fn next(self) -> Self {
        match self {
            Self::Sunset => Self::CyberNeon,
            Self::CyberNeon => Self::Bloodline,
            Self::Bloodline => Self::Stealth,
            Self::Stealth => Self::Sunset,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Sunset => "Sunset (Pink)",
            Self::CyberNeon => "Cyber Neon",
            Self::Bloodline => "Bloodline (Crimson)",
            Self::Stealth => "Stealth (Mono)",
        }
    }

    /// Six colours, one per logo row.
    pub fn colors(self) -> [Color; 6] {
        match self {
            Self::Sunset => [
                Color::Rgb(255, 42, 133),
                Color::Rgb(255, 94, 126),
                Color::Rgb(255, 159, 67),
                Color::Rgb(199, 125, 255),
                Color::Rgb(123, 44, 191),
                Color::Rgb(80, 38, 120),
            ],
            Self::CyberNeon => [
                Color::Rgb(0, 255, 159),
                Color::Rgb(0, 240, 255),
                Color::Rgb(56, 189, 248),
                Color::Rgb(99, 102, 241),
                Color::Rgb(168, 85, 247),
                Color::Rgb(76, 29, 149),
            ],
            Self::Bloodline => [
                Color::Rgb(255, 51, 102),
                Color::Rgb(239, 68, 68),
                Color::Rgb(249, 115, 22),
                Color::Rgb(251, 191, 36),
                Color::Rgb(185, 28, 28),
                Color::Rgb(127, 29, 29),
            ],
            Self::Stealth => [
                Color::Rgb(248, 250, 252),
                Color::Rgb(203, 213, 225),
                Color::Rgb(148, 163, 184),
                Color::Rgb(100, 116, 139),
                Color::Rgb(71, 85, 105),
                Color::Rgb(51, 65, 85),
            ],
        }
    }
}

/// How the logo's colours move.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnimMode {
    Wave,
    Pulse,
    Static,
}

impl AnimMode {
    pub fn next(self) -> Self {
        match self {
            Self::Wave => Self::Pulse,
            Self::Pulse => Self::Static,
            Self::Static => Self::Wave,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Wave => "Wave (Scrolling)",
            Self::Pulse => "Pulse (Breathing)",
            Self::Static => "Static",
        }
    }
}

/// Speed 0..=2, shown as Slow / Normal / Fast.
pub fn speed_label(speed: u8) -> &'static str {
    match speed {
        0 => "Slow",
        1 => "Normal",
        _ => "Fast",
    }
}

/// The colour of one logo row, given the palette, the animation and the current tick.
pub fn row_color(palette: ThemePalette, mode: AnimMode, speed: u8, tick: u64, row: usize) -> Color {
    let base = palette.colors();
    let divisor = 4 - u64::from(speed.min(2));
    let step = (tick / divisor.max(1)) as usize;
    match mode {
        AnimMode::Static => base[row],
        AnimMode::Wave => base[(row + step) % base.len()],
        AnimMode::Pulse => {
            let phase = (step % 8) as f32;
            let factor = 0.65 + 0.35 * (1.0 - ((phase - 4.0).abs() / 4.0));
            match base[row] {
                Color::Rgb(r, g, b) => Color::Rgb(
                    (f32::from(r) * factor) as u8,
                    (f32::from(g) * factor) as u8,
                    (f32::from(b) * factor) as u8,
                ),
                other => other,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palettes_and_modes_cycle_all_the_way_round() {
        let mut palette = ThemePalette::Sunset;
        for _ in 0..4 {
            palette = palette.next();
        }
        assert_eq!(palette, ThemePalette::Sunset);

        let mut mode = AnimMode::Wave;
        for _ in 0..3 {
            mode = mode.next();
        }
        assert_eq!(mode, AnimMode::Wave);
    }

    #[test]
    fn static_keeps_each_row_on_its_own_colour_and_wave_moves_it() {
        let p = ThemePalette::Sunset;
        let base = p.colors();
        assert_eq!(row_color(p, AnimMode::Static, 1, 0, 2), base[2]);
        assert_eq!(row_color(p, AnimMode::Static, 1, 99, 2), base[2]);
        // One wave step at the fastest speed shifts every row by one.
        assert_eq!(row_color(p, AnimMode::Wave, 2, 2, 0), base[1]);
    }
}
