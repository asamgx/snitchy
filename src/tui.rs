use std::{collections::HashMap, time::Duration};

use anyhow::Result;
use ratatui::{
    DefaultTerminal, Frame,
    crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers},
    layout::{Alignment, Constraint, Layout, Rect},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, BorderType, Cell, Paragraph, Row, Table, TableState},
};

use crate::{
    Owners,
    cause::{Cause, Confidence},
    evidence::{Collector, Evidence},
    geo::Geo,
    history::Recorder,
    live::{Detail, Item, Key, Live, State},
    nettop::Stream,
    notice::{Notices, SignatureChecker},
    output::{destination_label, format_rate, summarise},
    usual_networks,
};

mod theme {
    use ratatui::style::Color;

    pub const BASE: Color = Color::Rgb(30, 30, 46);
    pub const SURFACE: Color = Color::Rgb(69, 71, 90);
    pub const MUTED: Color = Color::Rgb(147, 153, 178);
    pub const TEXT: Color = Color::Rgb(205, 214, 244);
    pub const MAUVE: Color = Color::Rgb(203, 166, 247);
    pub const GREEN: Color = Color::Rgb(166, 227, 161);
    pub const BLUE: Color = Color::Rgb(137, 180, 250);
    pub const PEACH: Color = Color::Rgb(250, 179, 135);
    pub const YELLOW: Color = Color::Rgb(249, 226, 175);
}

const ACTIVITY_WIDTH: u16 = 20;

pub fn run(geo: Geo, show_idle: bool, keeps_history: bool) -> Result<()> {
    let stream = Stream::start(None)?;
    let collector = Collector::start()?;
    let usual_networks = usual_networks(&geo);
    let has_history_failed = usual_networks.is_err();
    let mut view = View::new(geo, show_idle);
    view.notices = Notices::new(usual_networks.unwrap_or_default());
    view.has_history_failed = has_history_failed;
    if keeps_history {
        match Recorder::open() {
            Ok(recorder) => view.recorder = recorder,
            Err(_) => view.has_history_failed = true,
        }
    }
    let mut terminal = ratatui::try_init()?;
    let result = view.run(&mut terminal, &stream, &collector);
    ratatui::restore();
    if let Some(recorder) = &mut view.recorder {
        recorder.finish(view.live.geo())?;
    }
    result
}

struct View {
    live: Live,
    evidence: Evidence,
    notices: Notices,
    recorder: Option<Recorder>,
    has_history_failed: bool,
    is_filtering: bool,
    apps: TableState,
    first_detail: usize,
}

#[derive(Debug, PartialEq)]
enum Flow {
    Continue,
    Quit,
}

impl View {
    fn new(geo: Geo, show_idle: bool) -> Self {
        Self {
            live: Live::new(geo, show_idle),
            evidence: Evidence::default(),
            notices: Notices::default(),
            recorder: None,
            has_history_failed: false,
            is_filtering: false,
            apps: TableState::default(),
            first_detail: 0,
        }
    }

    fn run(
        &mut self,
        terminal: &mut DefaultTerminal,
        stream: &Stream,
        collector: &Collector,
    ) -> Result<()> {
        let mut owners = Owners::default();
        let mut signatures = SignatureChecker::start();
        let mut needs_draw = true;
        loop {
            if needs_draw {
                terminal.draw(|frame| self.draw(frame))?;
                needs_draw = false;
            }
            if event::poll(Duration::from_millis(100))? {
                match event::read()? {
                    Event::Key(key) if key.kind != KeyEventKind::Release => {
                        if self.handle_key(key) == Flow::Quit {
                            return Ok(());
                        }
                        needs_draw = true;
                    }
                    Event::Resize(..) => needs_draw = true,
                    _ => {}
                }
            }
            needs_draw |= collector.drain(&mut self.evidence);
            needs_draw |= signatures.drain(&mut self.notices);
            while let Some(sample) = stream.try_next()? {
                let rows = owners.resolve(sample);
                if let Some(recorder) = &mut self.recorder
                    && recorder.record(&rows, self.live.geo()).is_err()
                {
                    self.recorder = None;
                    self.has_history_failed = true;
                }
                self.live.update(rows);
                signatures.request(self.live.programs());
                needs_draw = true;
            }
        }
    }

    fn handle_key(&mut self, key: KeyEvent) -> Flow {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return Flow::Quit;
        }
        if self.is_filtering {
            self.edit_filter(key.code);
            return Flow::Continue;
        }
        match key.code {
            KeyCode::Char('q') => return Flow::Quit,
            KeyCode::Esc if self.live.filter.is_empty() => return Flow::Quit,
            KeyCode::Esc => self.live.filter.clear(),
            KeyCode::Up | KeyCode::Char('k') => self.select(-1),
            KeyCode::Down | KeyCode::Char('j') => self.select(1),
            KeyCode::Home | KeyCode::Char('g') => self.select(isize::MIN),
            KeyCode::End | KeyCode::Char('G') => self.select(isize::MAX),
            KeyCode::PageUp | KeyCode::Char('[') => {
                self.first_detail = self.first_detail.saturating_sub(5);
            }
            KeyCode::PageDown | KeyCode::Char(']') => self.first_detail += 5,
            KeyCode::Char('/') => self.is_filtering = true,
            KeyCode::Char('s') => self.live.sort = self.live.sort.next(),
            KeyCode::Char('a') => self.live.show_idle = !self.live.show_idle,
            KeyCode::Char('p' | ' ') => self.live.is_paused = !self.live.is_paused,
            _ => {}
        }
        Flow::Continue
    }

    fn edit_filter(&mut self, key: KeyCode) {
        match key {
            KeyCode::Enter => self.is_filtering = false,
            KeyCode::Esc => {
                self.is_filtering = false;
                self.live.filter.clear();
            }
            KeyCode::Backspace => {
                self.live.filter.pop();
            }
            KeyCode::Char(letter) => self.live.filter.push(letter),
            _ => {}
        }
    }

    fn select(&mut self, step: isize) {
        self.live.select(step);
        self.first_detail = 0;
    }

    fn draw(&mut self, frame: &mut Frame) {
        let background = Block::new().style(Style::new().bg(theme::BASE).fg(theme::TEXT));
        frame.render_widget(background, frame.area());
        let [header, apps, details, footer] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Fill(1),
            Constraint::Fill(1),
            Constraint::Length(1),
        ])
        .areas(frame.area());

        let items = self.live.items();
        let index = self.live.selected_index(&items);
        let notices = self.live.notices(&self.notices);
        self.draw_header(frame, header);
        self.draw_apps(frame, apps, &items, index, &notices);
        let reasons = items.get(index).and_then(|item| notices.get(&item.key));
        self.draw_details(
            frame,
            details,
            items.get(index),
            reasons.map_or(&[], Vec::as_slice),
        );
        self.draw_footer(frame, footer);
    }

    fn draw_header(&self, frame: &mut Frame, area: Rect) {
        let total = self.live.total();
        let mut line = vec![
            " snitchy ".fg(theme::MAUVE).bold(),
            format!(" ↓ {} ", format_rate(total.down_bytes_per_second)).fg(theme::GREEN),
            format!(" ↑ {} ", format_rate(total.up_bytes_per_second)).fg(theme::BLUE),
        ];
        if self.live.is_paused {
            line.push(" paused ".fg(theme::BASE).bg(theme::YELLOW));
        }
        if self.has_history_failed {
            line.push(" history is not being saved ".fg(theme::PEACH));
        }
        if !self.live.active_vpns().is_empty() {
            let vpns = self.live.active_vpns().join(" and ");
            line.push(format!(" VPN on: {vpns} repeats other apps' traffic ").fg(theme::PEACH));
        }
        frame.render_widget(Line::from(line), area);

        let hint = if self.live.has_places() {
            "IP data by DB-IP.com "
        } else {
            "Run `snitchy update-db` for countries "
        };
        let hint = Paragraph::new(hint.fg(theme::MUTED)).alignment(Alignment::Right);
        let [_, right] =
            Layout::horizontal([Constraint::Fill(1), Constraint::Length(39)]).areas(area);
        if self.live.active_vpns().is_empty() && area.width >= 90 {
            frame.render_widget(hint, right);
        }
    }

    fn draw_apps(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        items: &[Item],
        index: usize,
        notices: &HashMap<Key, Vec<String>>,
    ) {
        let title = format!(" Apps by {} ", self.live.sort.label());
        if items.is_empty() {
            let message = if !self.live.has_data() {
                "Listening..."
            } else if self.live.filter.is_empty() {
                "Nothing is using the network."
            } else {
                "No app matches the filter."
            };
            draw_message(frame, area, title, message);
            return;
        }
        let rows = items.iter().map(|item| {
            let is_tool = item.key.tool.is_some();
            let name = Style::new().add_modifier(if is_tool {
                Modifier::empty()
            } else {
                Modifier::BOLD
            });
            Row::new([
                Cell::new(name_line(item, notices.contains_key(&item.key))).style(name),
                rate_cell(item.rate.down_bytes_per_second, theme::GREEN),
                rate_cell(item.rate.up_bytes_per_second, theme::BLUE),
                Cell::new(self.activity(&item.key)).fg(theme::MAUVE),
                Cell::new(summarise(&item.countries)).fg(theme::MUTED),
            ])
        });
        let widths = [
            Constraint::Fill(3),
            Constraint::Length(10),
            Constraint::Length(10),
            Constraint::Length(ACTIVITY_WIDTH),
            Constraint::Fill(2),
        ];
        let table = Table::new(rows, widths)
            .header(header(["App", "Down", "Up", "Last 20 s", "Where"]))
            .row_highlight_style(Style::new().bg(theme::SURFACE))
            .column_spacing(2)
            .block(panel(title));
        self.apps.select(Some(index));
        frame.render_stateful_widget(table, area, &mut self.apps);
    }

    fn activity(&self, key: &Key) -> String {
        let width = usize::from(ACTIVITY_WIDTH);
        let mut recent: Vec<u64> = self.live.history(key).rev().take(width).collect();
        recent.reverse();
        format!("{:>width$}", sparkline(&recent))
    }

    fn draw_details(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        item: Option<&Item>,
        notices: &[String],
    ) {
        let Some(item) = item else {
            draw_message(frame, area, " Connections ".to_owned(), "");
            return;
        };
        let details = self.live.details(&item.key);
        self.first_detail = self.first_detail.min(details.len().saturating_sub(1));
        let block = panel(detail_title(item, details.len()));
        let inside = block.inner(area);
        frame.render_widget(block, area);

        let cause = self.live.explain(&item.key, &self.evidence);
        let mut why = notice_lines(notices);
        why.extend(cause.as_ref().map_or_default(cause_lines));
        let why_height = u16::try_from(why.len()).unwrap_or(u16::MAX);
        let [reason, connections] =
            Layout::vertical([Constraint::Max(why_height), Constraint::Min(3)]).areas(inside);
        frame.render_widget(Paragraph::new(why), reason);
        if details.is_empty() {
            frame.render_widget("No open connections.".fg(theme::MUTED), connections);
            return;
        }
        let widths = [
            Constraint::Length(6),
            Constraint::Fill(3),
            Constraint::Length(10),
            Constraint::Length(10),
            Constraint::Fill(3),
            Constraint::Fill(2),
        ];
        let rows = details.iter().skip(self.first_detail).map(detail_row);
        let names = ["", "Destination", "Down", "Up", "Owner", "Country"];
        let table = Table::new(rows, widths)
            .header(header(names))
            .column_spacing(2);
        frame.render_widget(table, connections);
    }

    fn draw_footer(&self, frame: &mut Frame, area: Rect) {
        let line = if self.is_filtering {
            Line::from(vec![
                " Filter: ".fg(theme::PEACH),
                Span::raw(&self.live.filter),
                "█".fg(theme::PEACH),
                "  enter keep  esc clear".fg(theme::MUTED),
            ])
        } else {
            let mut spans = Vec::new();
            if !self.live.filter.is_empty() {
                spans.push(format!(" Filter: {} ", self.live.filter).fg(theme::PEACH));
            }
            let idle = if self.live.show_idle {
                "hide idle"
            } else {
                "show idle"
            };
            let pause = if self.live.is_paused {
                "resume"
            } else {
                "pause"
            };
            for (key, action) in [
                ("↑↓", "select"),
                ("[ ]", "scroll"),
                ("/", "filter"),
                ("s", "sort"),
                ("a", idle),
                ("p", pause),
                ("q", "quit"),
            ] {
                spans.push(format!(" {key} ").fg(theme::MAUVE));
                spans.push(format!("{action} ").fg(theme::MUTED));
            }
            Line::from(spans)
        };
        frame.render_widget(line, area);
    }
}

fn panel(title: String) -> Block<'static> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(theme::SURFACE))
        .title(title.fg(theme::MAUVE).bold())
}

fn draw_message(frame: &mut Frame, area: Rect, title: String, message: &str) {
    let message = Paragraph::new(message.fg(theme::MUTED)).block(panel(title));
    frame.render_widget(message, area);
}

fn header<const N: usize>(names: [&'static str; N]) -> Row<'static> {
    let cells = names.map(|name| {
        let is_rate = matches!(name, "Down" | "Up");
        Line::from(name).alignment(if is_rate {
            Alignment::Right
        } else {
            Alignment::Left
        })
    });
    Row::new(cells).style(Style::new().fg(theme::MUTED))
}

fn rate_cell(bytes: u64, color: Color) -> Cell<'static> {
    let color = if bytes == 0 { theme::SURFACE } else { color };
    Cell::new(Line::from(format_rate(bytes)).alignment(Alignment::Right)).fg(color)
}

fn item_label(item: &Item) -> String {
    match (&item.key.tool, item.pids.len()) {
        (None, _) => item.key.app.clone(),
        (Some(tool), 1) => format!("  └ {tool}"),
        (Some(tool), count) => format!("  └ {tool} ({count})"),
    }
}

fn name_line(item: &Item, is_worth_a_look: bool) -> Line<'static> {
    let mut line = Line::from(item_label(item));
    if is_worth_a_look {
        line.push_span(" !".fg(theme::PEACH).bold());
    }
    line
}

fn notice_lines(notices: &[String]) -> Vec<Line<'static>> {
    notices
        .iter()
        .map(|reason| {
            Line::from(vec![
                "Worth a look: ".fg(theme::PEACH).bold(),
                Span::raw(reason.clone()),
            ])
        })
        .collect()
}

fn detail_title(item: &Item, destinations: usize) -> String {
    const MAX_PIDS: usize = 5;
    let name = item.key.tool.as_ref().unwrap_or(&item.key.app);
    let mut pids: Vec<String> = item
        .pids
        .iter()
        .take(MAX_PIDS)
        .map(i32::to_string)
        .collect();
    if item.pids.len() > MAX_PIDS {
        pids.push("...".to_owned());
    }
    let noun = if item.pids.len() == 1 { "pid" } else { "pids" };
    let plural = if destinations == 1 { "" } else { "s" };
    format!(
        " {name}: {destinations} destination{plural}, {noun} {} ",
        pids.join(", ")
    )
}

fn cause_lines(cause: &Cause) -> Vec<Line<'static>> {
    const MAX_FACTS: usize = 2;
    let color = match cause.confidence {
        Confidence::Known => theme::GREEN,
        Confidence::Likely => theme::YELLOW,
        Confidence::Unknown => theme::PEACH,
    };
    let summary = Line::from(vec![
        "Why: ".fg(theme::MAUVE).bold(),
        Span::raw(cause.summary.clone()),
        format!("  {}", cause.confidence.label()).fg(color),
    ]);
    let facts = cause.evidence.iter().take(MAX_FACTS);
    std::iter::once(summary)
        .chain(facts.map(|fact| Line::from(format!("     {fact}").fg(theme::MUTED))))
        .chain([Line::default()])
        .collect()
}

fn detail_row(detail: &Detail) -> Row<'static> {
    let destination = &detail.destination;
    let (state, color) = match detail.state {
        State::New => ("new", theme::GREEN),
        State::Open => ("", theme::TEXT),
        State::Closed => ("closed", theme::MUTED),
    };
    let mut owner = destination.network.clone().unwrap_or_default();
    if destination.uses_vpn {
        owner = format!("via VPN {owner}");
    }
    Row::new([
        Cell::new(state),
        Cell::new(destination_label(destination)),
        rate_cell(destination.rate.down_bytes_per_second, theme::GREEN),
        rate_cell(destination.rate.up_bytes_per_second, theme::BLUE),
        Cell::new(owner),
        Cell::new(destination.country.clone().unwrap_or_default()),
    ])
    .style(Style::new().fg(color))
}

fn sparkline(values: &[u64]) -> String {
    const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let highest = values.iter().copied().max().unwrap_or_default().max(1);
    values
        .iter()
        .map(|&value| {
            let level = (u128::from(value) * 7).div_ceil(u128::from(highest));
            BARS[usize::try_from(level).unwrap_or_default().min(7)]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use ratatui::{Terminal, backend::TestBackend};

    use super::*;
    use crate::live::tests::{live, row};

    fn view() -> View {
        let first = vec![
            row("Slack", None, 100, &["192.0.2.1"]),
            row("Terminal", Some("curl"), 1_500_000, &["192.0.2.2"]),
        ];
        let second = vec![
            row("Slack", None, 100, &["192.0.2.1"]),
            row("Terminal", Some("curl"), 1_500_000, &["192.0.2.3"]),
        ];
        View {
            live: live(vec![first, second]),
            ..View::new(Geo::default(), false)
        }
    }

    fn screen(view: &mut View, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| view.draw(frame)).unwrap();
        terminal.backend().to_string()
    }

    fn press(view: &mut View, keys: &str) {
        for letter in keys.chars() {
            let flow = view.handle_key(KeyEvent::from(KeyCode::Char(letter)));
            assert_eq!(flow, Flow::Continue);
        }
    }

    #[test]
    fn shows_apps_and_the_selected_apps_connections() {
        let screen = screen(&mut view(), 110, 24);
        for expected in [
            "↓ 1.5 MB/s",
            "Apps by total speed",
            "└ curl",
            "Terminal: 2 destinations, pid 1",
            "192.0.2.3:443",
            "Why: Tools running inside it: curl  Known",
        ] {
            assert!(screen.contains(expected), "{expected}\n{screen}");
        }
        assert!(!screen.contains("192.0.2.1:443"));
        let line = |text: &str| screen.lines().find(|line| line.contains(text)).unwrap();
        assert!(line("192.0.2.3").contains("new"));
        assert!(line("192.0.2.2").contains("closed"));
    }

    #[test]
    fn moves_between_apps() {
        let mut view = view();
        press(&mut view, "G");
        assert!(screen(&mut view, 110, 24).contains("Slack: 1 destination,"));
    }

    #[test]
    fn filters_while_typing() {
        let mut view = view();
        press(&mut view, "/slaq");
        assert!(screen(&mut view, 110, 24).contains("No app matches the filter."));
        view.handle_key(KeyEvent::from(KeyCode::Backspace));
        view.handle_key(KeyEvent::from(KeyCode::Enter));
        let filtered = screen(&mut view, 110, 24);
        assert!(filtered.contains("Filter: sla"));
        assert!(!filtered.contains("Terminal"));
        assert_eq!(
            view.handle_key(KeyEvent::from(KeyCode::Esc)),
            Flow::Continue
        );
        assert!(screen(&mut view, 110, 24).contains("Terminal"));
    }

    #[test]
    fn quits() {
        let control_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        for key in [KeyCode::Char('q').into(), KeyCode::Esc.into(), control_c] {
            assert_eq!(view().handle_key(key), Flow::Quit);
        }
    }

    #[test]
    fn survives_tiny_terminals() {
        for (width, height) in [(1, 1), (10, 3), (40, 8)] {
            screen(&mut view(), width, height);
        }
    }

    #[test]
    fn scales_sparklines_to_the_highest_value() {
        assert_eq!(sparkline(&[0, 1, 50, 100]), "▁▂▅█");
        assert_eq!(sparkline(&[0, 0]), "▁▁");
    }
}
