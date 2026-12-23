use clap::ValueEnum;
use ratatui::style::Color;
use terminal_colorsaurus::{QueryOptions, background_color, foreground_color};

#[derive(Clone, Copy, Debug, Default, PartialEq, ValueEnum)]
pub enum Choice {
    /// Use the terminal's own colours and background
    #[default]
    Terminal,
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

type Rgb = (u8, u8, u8);

const PLAIN: Theme = Theme {
    base: Color::Reset,
    selected: Color::DarkGray,
    border: Color::DarkGray,
    text: Color::Reset,
    muted: Color::Reset,
    accent: Color::Magenta,
    down: Color::Green,
    up: Color::Blue,
    notice: Color::Yellow,
    caution: Color::Yellow,
};

pub struct Themes {
    terminal: Theme,
    choice: Choice,
}

impl Themes {
    pub fn load(choice: Choice) -> Self {
        let background = background_color(QueryOptions::default()).ok();
        let text = foreground_color(QueryOptions::default()).ok();
        let terminal = background.map_or(PLAIN, |background| {
            let is_light = background.perceived_lightness() > 0.5;
            let default_text = if is_light { (0, 0, 0) } else { (255, 255, 255) };
            let text = text.map_or(default_text, |text| text.scale_to_8bit());
            from_terminal(text, background.scale_to_8bit())
        });
        Self { terminal, choice }
    }

    pub fn current(&self) -> Theme {
        match self.choice {
            Choice::Terminal => self.terminal,
            Choice::Dark => DARK,
            Choice::Light => LIGHT,
        }
    }

    pub fn switch(&mut self) {
        self.choice = match self.choice {
            Choice::Terminal => Choice::Dark,
            Choice::Dark => Choice::Light,
            Choice::Light => Choice::Terminal,
        };
    }
}

fn from_terminal(text: Rgb, background: Rgb) -> Theme {
    Theme {
        selected: mix(text, background, 10),
        border: mix(text, background, 35),
        muted: mix(text, background, 88),
        ..PLAIN
    }
}

fn mix(text: Rgb, background: Rgb, text_percent: u16) -> Color {
    let blend = |text: u8, background: u8| {
        let sum = u16::from(text) * text_percent + u16::from(background) * (100 - text_percent);
        u8::try_from(sum / 100).unwrap_or(u8::MAX)
    };
    Color::Rgb(
        blend(text.0, background.0),
        blend(text.1, background.1),
        blend(text.2, background.2),
    )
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

    fn assert_readable(color: Color, background: Color) {
        let (a, b) = (luminance(color), luminance(background));
        let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
        assert!(contrast >= 4.5, "{color} on {background}: {contrast}");
    }

    #[test]
    fn text_is_readable_on_every_background() {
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
                    assert_readable(color, background);
                }
            }
        }
    }

    #[test]
    fn greys_mixed_from_terminal_colours_are_readable() {
        for (text, background) in [
            ((205, 214, 244), (30, 30, 46)),
            ((76, 79, 105), (239, 241, 245)),
            ((255, 255, 255), (0, 0, 0)),
            ((0, 0, 0), (255, 255, 255)),
        ] {
            let theme = from_terminal(text, background);
            let solid = |(red, green, blue)| Color::Rgb(red, green, blue);
            assert_readable(theme.muted, solid(background));
            assert_readable(theme.muted, theme.selected);
            assert_readable(solid(text), theme.selected);
        }
    }

    #[test]
    fn keeps_the_terminal_background() {
        assert_eq!(from_terminal((255, 255, 255), (0, 0, 0)).base, Color::Reset);
    }
}
