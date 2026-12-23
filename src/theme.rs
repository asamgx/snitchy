use clap::ValueEnum;
use ratatui::style::Color;
use terminal_colorsaurus::{QueryOptions, background_color};

#[derive(Clone, Copy, Debug, Default, PartialEq, ValueEnum)]
pub enum Choice {
    /// Match the terminal's background
    #[default]
    Auto,
    Dark,
    Light,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub base: Color,
    pub selected: Color,
    pub border: Color,
    pub text: Color,
    pub muted: Color,
    pub accent: Color,
    pub down: Color,
    pub up: Color,
    pub notice: Color,
    pub caution: Color,
}

pub const DARK: Theme = Theme {
    base: Color::Rgb(30, 30, 46),
    selected: Color::Rgb(49, 50, 68),
    border: Color::Rgb(88, 91, 112),
    text: Color::Rgb(205, 214, 244),
    muted: Color::Rgb(166, 173, 200),
    accent: Color::Rgb(203, 166, 247),
    down: Color::Rgb(166, 227, 161),
    up: Color::Rgb(137, 180, 250),
    notice: Color::Rgb(250, 179, 135),
    caution: Color::Rgb(249, 226, 175),
};

pub const LIGHT: Theme = Theme {
    base: Color::Rgb(239, 241, 245),
    selected: Color::Rgb(220, 224, 232),
    border: Color::Rgb(156, 160, 176),
    text: Color::Rgb(76, 79, 105),
    muted: Color::Rgb(92, 95, 119),
    accent: Color::Rgb(125, 45, 225),
    down: Color::Rgb(35, 105, 20),
    up: Color::Rgb(25, 85, 210),
    notice: Color::Rgb(165, 60, 0),
    caution: Color::Rgb(125, 80, 0),
};

impl Theme {
    pub fn load(choice: Choice) -> Self {
        let is_light = match choice {
            Choice::Dark => false,
            Choice::Light => true,
            Choice::Auto => has_light_background(),
        };
        if is_light { LIGHT } else { DARK }
    }

    pub fn other(self) -> Self {
        if self == DARK { LIGHT } else { DARK }
    }
}

fn has_light_background() -> bool {
    background_color(QueryOptions::default())
        .is_ok_and(|background| background.perceived_lightness() > 0.5)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(color: Color) -> f64 {
        let Color::Rgb(red, green, blue) = color else {
            panic!("{color} has no fixed brightness");
        };
        let linear = |part: u8| {
            let part = f64::from(part) / 255.0;
            if part <= 0.040_45 {
                part / 12.92
            } else {
                ((part + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(red) + 0.7152 * linear(green) + 0.0722 * linear(blue)
    }

    #[test]
    fn text_is_readable_on_every_background() {
        const READABLE: f64 = 4.5;
        for theme in [DARK, LIGHT] {
            for background in [theme.base, theme.selected] {
                for color in [
                    theme.text,
                    theme.muted,
                    theme.accent,
                    theme.down,
                    theme.up,
                    theme.notice,
                    theme.caution,
                ] {
                    let (a, b) = (luminance(color), luminance(background));
                    let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                    assert!(contrast >= READABLE, "{color} on {background}: {contrast}");
                }
            }
        }
    }
}
