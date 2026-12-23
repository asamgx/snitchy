use std::{collections::HashMap, io::stdout, panic, time::Duration};

use anyhow::Result;
use ratatui::{
    DefaultTerminal, Frame,
    crossterm::{
        event::{
            self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
            KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
        },
        execute,
    },
    layout::{Alignment, Constraint, Layout, Position, Rect},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span, Text},
    widgets::{Block, BorderType, Cell, Clear, Paragraph, Row, Table, TableState},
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
    text::{fit, fit_middle, wrap},
    theme::{Theme, Themes},
    usual_networks,
};

const SIDE_BY_SIDE_WIDTH: u16 = 150;
const COLUMN_SPACING: u16 = 2;
const RATE_WIDTH: u16 = 10;
const PAGE: usize = 5;

const HELP: [(&str, &str); 14] = [
    ("↑ ↓  j k", "Select an app"),
    ("g  G", "Go to the first or last app"),
    ("[  ]", "Scroll the connections"),
    ("/", "Filter by app, address, owner or country"),
    ("s", "Change the order"),
    ("a", "Show or hide idle apps"),
    ("p", "Pause or resume"),
    ("t", "Switch colours: terminal, dark, light"),
    ("q", "Quit"),
    ("Mouse", "Click an app, or scroll either list"),
    ("", "Hold Shift or Option to select text"),
    ("!", "Worth a look: select the app to see why"),
    ("Known", "Reported by macOS, or certain"),
    ("Likely", "The evidence is older or indirect"),
];

pub fn run(geo: Geo, themes: Themes, show_idle: bool, keeps_history: bool) -> Result<()> {
    let stream = Stream::start(None)?;
    let collector = Collector::start()?;
    let usual_networks = usual_networks(&geo);
    let has_history_failed = usual_networks.is_err();
    let mut view = View::new(geo, themes, show_idle);
    view.notices = Notices::new(usual_networks.unwrap_or_default());
    view.has_history_failed = has_history_failed;
    if keeps_history {
        match Recorder::open() {
            Ok(recorder) => view.recorder = recorder,
            Err(_) => view.has_history_failed = true,
        }
    }
    let mut terminal = ratatui::try_init()?;
    release_mouse_on_panic();
    let result = execute!(stdout(), EnableMouseCapture)
        .map_err(Into::into)
        .and_then(|()| view.run(&mut terminal, &stream, &collector));
    let _ = execute!(stdout(), DisableMouseCapture);
    ratatui::restore();
    if let Some(recorder) = &mut view.recorder {
        recorder.finish(view.live.geo())?;
    }
    result
}

fn release_mouse_on_panic() {
    let previous = panic::take_hook();
    panic::set_hook(Box::new(move |details| {
        let _ = execute!(stdout(), DisableMouseCapture);
        previous(details);
    }));
}

struct View {
    live: Live,
    themes: Themes,
    evidence: Evidence,
    notices: Notices,
    recorder: Option<Recorder>,
    has_history_failed: bool,
    is_filtering: bool,
    is_help_open: bool,
    app_rows: Rect,
    details_area: Rect,
    apps: TableState,
    first_detail: usize,
}

#[derive(Debug, PartialEq)]
enum Flow {
    Continue,
    Quit,
}

impl View {
    fn new(geo: Geo, themes: Themes, show_idle: bool) -> Self {
        Self {
            live: Live::new(geo, show_idle),
            themes,
            evidence: Evidence::default(),
            notices: Notices::default(),
            recorder: None,
            has_history_failed: false,
            is_filtering: false,
            is_help_open: false,
            app_rows: Rect::default(),
            details_area: Rect::default(),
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
            let mut wait = Duration::from_millis(100);
            while event::poll(wait)? {
                wait = Duration::ZERO;
                match event::read()? {
                    Event::Key(key) if key.kind != KeyEventKind::Release => {
                        if self.handle_key(key) == Flow::Quit {
                            return Ok(());
                        }
                        needs_draw = true;
                    }
                    Event::Mouse(mouse) => needs_draw |= self.handle_mouse(mouse),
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
        if self.is_help_open {
            self.is_help_open = false;
            return Flow::Continue;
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
                self.first_detail = self.first_detail.saturating_sub(PAGE);
            }
            KeyCode::PageDown | KeyCode::Char(']') => self.first_detail += PAGE,
            KeyCode::Char('/') => self.is_filtering = true,
            KeyCode::Char('?' | 'h') => self.is_help_open = true,
            KeyCode::Char('s') => self.live.sort = self.live.sort.next(),
            KeyCode::Char('a') => self.live.show_idle = !self.live.show_idle,
            KeyCode::Char('p' | ' ') => self.live.is_paused = !self.live.is_paused,
            KeyCode::Char('t') => self.themes.switch(),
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

    fn handle_mouse(&mut self, mouse: MouseEvent) -> bool {
        let position = Position::new(mouse.column, mouse.row);
        let is_click = mouse.kind == MouseEventKind::Down(MouseButton::Left);
        if self.is_help_open {
            self.is_help_open = !is_click;
            return is_click;
        }
        let is_over_details = self.details_area.contains(position);
        match mouse.kind {
            MouseEventKind::ScrollDown if is_over_details => self.first_detail += 1,
            MouseEventKind::ScrollUp if is_over_details => {
                self.first_detail = self.first_detail.saturating_sub(1);
            }
            MouseEventKind::ScrollDown => self.select(1),
            MouseEventKind::ScrollUp => self.select(-1),
            MouseEventKind::Down(MouseButton::Left) if self.app_rows.contains(position) => {
                let row = usize::from(position.y - self.app_rows.y) + self.apps.offset();
                self.live.select_index(row);
                self.first_detail = 0;
            }
            _ => return false,
        }
        true
    }

    fn select(&mut self, step: isize) {
        self.live.select(step);
        self.first_detail = 0;
    }

    fn draw(&mut self, frame: &mut Frame) {
        let background = Style::new()
            .bg(self.themes.current().base)
            .fg(self.themes.current().text);
        frame.render_widget(Block::new().style(background), frame.area());
        let [header, body, footer] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Fill(1),
            Constraint::Length(1),
        ])
        .areas(frame.area());
        let halves = [Constraint::Fill(1), Constraint::Fill(1)];
        let [apps, details] = if body.width >= SIDE_BY_SIDE_WIDTH {
            Layout::horizontal(halves).areas(body)
        } else {
            Layout::vertical(halves).areas(body)
        };

        let items = self.live.items();
        let index = self.live.selected_index(&items);
        let notices = self.live.notices(&self.notices);
        self.draw_header(frame, header);
        self.draw_apps(frame, apps, &items, index, &notices);
        let reasons = items.get(index).and_then(|item| notices.get(&item.key));
        let reasons = reasons.map_or(&[][..], Vec::as_slice);
        self.draw_details(frame, details, items.get(index), reasons);
        self.draw_footer(frame, footer);
        if self.is_help_open {
            self.draw_help(frame);
        }
    }

    fn draw_header(&self, frame: &mut Frame, area: Rect) {
        let theme = self.themes.current();
        let total = self.live.total();
        let mut line = Line::from(vec![
            " snitchy ".fg(theme.accent).bold(),
            format!(" ↓ {} ", format_rate(total.down_bytes_per_second)).fg(theme.down),
            format!(" ↑ {} ", format_rate(total.up_bytes_per_second)).fg(theme.up),
        ]);
        if self.live.is_paused {
            line.push_span(" paused ".fg(theme.caution).reversed());
        }
        if self.has_history_failed {
            line.push_span(" history is not being saved ".fg(theme.notice));
        }
        if !self.live.active_vpns().is_empty() {
            let vpns = self.live.active_vpns().join(" and ");
            line.push_span(
                format!(" VPN on: {vpns} repeats other apps' traffic ").fg(theme.notice),
            );
        }

        let hint = if self.live.has_places() {
            "IP data by DB-IP.com "
        } else {
            "Run `snitchy update-db` for countries "
        };
        let hint = Line::from(hint.fg(theme.muted)).right_aligned();
        if line.width() + hint.width() < usize::from(area.width) {
            frame.render_widget(hint, area);
        }
        let used = u16::try_from(line.width())
            .unwrap_or(u16::MAX)
            .min(area.width);
        frame.render_widget(
            line,
            Rect {
                width: used,
                ..area
            },
        );
    }

    fn draw_apps(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        items: &[Item],
        index: usize,
        notices: &HashMap<Key, Vec<String>>,
    ) {
        let theme = self.themes.current();
        let title = format!(" Apps by {} ", self.live.sort.label());
        let block = panel(theme, title);
        let inside = block.inner(area);
        self.app_rows = Rect::default();
        if items.is_empty() {
            let message = if !self.live.has_data() {
                "Listening for traffic...".to_owned()
            } else if self.live.filter.is_empty() {
                "Nothing is using the network right now. Press a to show idle apps.".to_owned()
            } else {
                format!(
                    "No app matches \"{}\". Press esc to clear the filter.",
                    self.live.filter
                )
            };
            let message = wrap(&message, inside.width.into(), inside.width.into()).join("\n");
            let message = Paragraph::new(message.fg(theme.muted)).block(block);
            frame.render_widget(message, area);
            return;
        }

        let activity = match inside.width {
            0..90 => 0,
            90..110 => 10,
            _ => 20,
        };
        let has_place = inside.width >= 60;
        let mut columns = vec![
            ("App".to_owned(), Constraint::Fill(3)),
            ("Down".to_owned(), Constraint::Length(RATE_WIDTH)),
            ("Up".to_owned(), Constraint::Length(RATE_WIDTH)),
        ];
        if activity > 0 {
            let name = format!("Last {activity} s");
            columns.push((name, Constraint::Length(activity)));
        }
        if has_place {
            columns.push(("Where".to_owned(), Constraint::Fill(2)));
        }
        let widths = column_widths(&columns, inside.width);

        let rows = items.iter().map(|item| {
            let name = Style::new().add_modifier(if item.key.tool.is_some() {
                Modifier::empty()
            } else {
                Modifier::BOLD
            });
            let is_marked = notices.contains_key(&item.key);
            let mut cells = vec![
                Cell::new(name_line(theme, item, is_marked, widths[0].into())).style(name),
                rate_cell(theme, item.rate.down_bytes_per_second, theme.down),
                rate_cell(theme, item.rate.up_bytes_per_second, theme.up),
            ];
            if activity > 0 {
                cells.push(Cell::new(self.activity(&item.key, activity.into())).fg(theme.accent));
            }
            if has_place {
                let width = widths.last().copied().unwrap_or_default();
                let place = fit(&summarise(&item.countries), width.into());
                cells.push(Cell::new(place).fg(theme.muted));
            }
            Row::new(cells)
        });
        let table = Table::new(rows, widths.iter().map(|&width| Constraint::Length(width)))
            .header(header(theme, &columns))
            .row_highlight_style(Style::new().bg(theme.selected))
            .column_spacing(COLUMN_SPACING);
        self.apps.select(Some(index));
        frame.render_widget(block, area);
        frame.render_stateful_widget(table, inside, &mut self.apps);

        let shown = items.len().saturating_sub(self.apps.offset());
        self.app_rows = Rect {
            y: inside.y.saturating_add(1),
            height: inside
                .height
                .saturating_sub(1)
                .min(u16::try_from(shown).unwrap_or(u16::MAX)),
            ..inside
        };
    }

    fn activity(&self, key: &Key, width: usize) -> String {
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
        let theme = self.themes.current();
        self.details_area = area;
        let Some(item) = item else {
            frame.render_widget(panel(theme, " Connections ".to_owned()), area);
            return;
        };
        let details = self.live.details(&item.key);
        let block = panel(theme, detail_title(item, details.len()));
        let inside = block.inner(area);
        frame.render_widget(block, area);

        let cause = self.live.explain(&item.key, &self.evidence);
        let mut about: Vec<Line> = notices
            .iter()
            .flat_map(|reason| {
                let label = "Worth a look: ".fg(theme.notice).bold();
                labelled(label, reason, theme.text, inside.width)
            })
            .collect();
        about.extend(
            cause
                .iter()
                .flat_map(|cause| cause_lines(theme, cause, inside.width)),
        );
        about.extend(labelled(
            "Processes: ".fg(theme.muted),
            &process_summary(item),
            theme.muted,
            inside.width,
        ));
        about.push(Line::default());
        let about_height = u16::try_from(about.len()).unwrap_or(u16::MAX);
        let [top, connections] =
            Layout::vertical([Constraint::Max(about_height), Constraint::Min(3)]).areas(inside);
        frame.render_widget(Paragraph::new(about), top);
        if details.is_empty() {
            frame.render_widget("No open connections.".fg(theme.muted), connections);
            return;
        }
        let visible = usize::from(connections.height.saturating_sub(1));
        self.first_detail = self.first_detail.min(details.len().saturating_sub(visible));
        let shown = &details[self.first_detail..];
        frame.render_widget(
            connection_table(theme, shown, connections.width),
            connections,
        );
    }

    fn draw_footer(&self, frame: &mut Frame, area: Rect) {
        let theme = self.themes.current();
        if self.is_filtering {
            let line = Line::from(vec![
                " Filter: ".fg(theme.notice),
                Span::raw(&self.live.filter),
                "█".fg(theme.notice),
                "  enter keep  esc clear".fg(theme.muted),
            ]);
            frame.render_widget(line, area);
            return;
        }
        let mut line = Line::default();
        if !self.live.filter.is_empty() {
            line.push_span(format!(" Filter: {} ", self.live.filter).fg(theme.notice));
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
            ("?", "help"),
            ("q", "quit"),
            ("↑↓", "select"),
            ("/", "filter"),
            ("s", "sort"),
            ("a", idle),
            ("p", pause),
            ("[ ]", "scroll"),
            ("t", "theme"),
        ] {
            let key = format!(" {key} ").fg(theme.accent);
            let action = format!("{action} ").fg(theme.muted);
            if line.width() + key.width() + action.width() > usize::from(area.width) {
                break;
            }
            line.push_span(key);
            line.push_span(action);
        }
        frame.render_widget(line, area);
    }

    fn draw_help(&self, frame: &mut Frame) {
        const KEY_WIDTH: usize = 10;
        let theme = self.themes.current();
        let mut lines: Vec<Line> = HELP
            .iter()
            .map(|(key, action)| {
                let key = format!(" {key:KEY_WIDTH$}").fg(theme.accent);
                Line::from(vec![key, Span::raw(*action)])
            })
            .collect();
        lines.push(Line::default());
        lines.push(
            " IP data by DB-IP.com. Press any key to close."
                .fg(theme.muted)
                .into(),
        );
        let text = Text::from(lines);
        let size = |length: usize| u16::try_from(length + 2).unwrap_or(u16::MAX);
        let area = frame.area().centered(
            Constraint::Length(size(text.width() + 1)),
            Constraint::Length(size(text.height())),
        );
        let background = Style::new().bg(theme.base).fg(theme.text);
        let block = panel(theme, " Help ".to_owned()).style(background);
        frame.render_widget(Clear, area);
        frame.render_widget(Paragraph::new(text).block(block), area);
    }
}

fn panel(theme: Theme, title: String) -> Block<'static> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(theme.border))
        .title(title.fg(theme.accent).bold())
}

fn column_widths(columns: &[(String, Constraint)], width: u16) -> Vec<u16> {
    Layout::horizontal(columns.iter().map(|(_, width)| *width))
        .spacing(COLUMN_SPACING)
        .split(Rect::new(0, 0, width, 1))
        .iter()
        .map(|column| column.width)
        .collect()
}

fn header(theme: Theme, columns: &[(String, Constraint)]) -> Row<'static> {
    let cells = columns.iter().map(|(name, _)| {
        let is_rate = matches!(name.as_str(), "Down" | "Up" | "Speed");
        Line::from(name.clone()).alignment(if is_rate {
            Alignment::Right
        } else {
            Alignment::Left
        })
    });
    Row::new(cells).style(Style::new().fg(theme.muted))
}

fn rate_cell(theme: Theme, bytes: u64, color: Color) -> Cell<'static> {
    let (rate, color) = if bytes == 0 {
        ("–".to_owned(), theme.muted)
    } else {
        (format_rate(bytes), color)
    };
    Cell::new(Line::from(rate).alignment(Alignment::Right)).fg(color)
}

fn item_label(item: &Item) -> String {
    match (&item.key.tool, item.pids.len()) {
        (None, _) => item.key.app.clone(),
        (Some(tool), 1) => format!("  └ {tool}"),
        (Some(tool), count) => format!("  └ {tool} ({count})"),
    }
}

fn name_line(theme: Theme, item: &Item, is_worth_a_look: bool, width: usize) -> Line<'static> {
    const MARK: &str = " !";
    if !is_worth_a_look {
        return Line::from(fit(&item_label(item), width));
    }
    let name = fit(&item_label(item), width.saturating_sub(MARK.len()));
    Line::from(vec![Span::raw(name), MARK.fg(theme.notice).bold()])
}

fn detail_title(item: &Item, destinations: usize) -> String {
    let name = item.key.tool.as_ref().unwrap_or(&item.key.app);
    let plural = if destinations == 1 { "" } else { "s" };
    format!(" {name}: {destinations} destination{plural} ")
}

fn process_summary(item: &Item) -> String {
    const MAX_SHOWN: usize = 4;
    let shorten = |names: Vec<String>| {
        let hidden = names.len().saturating_sub(MAX_SHOWN);
        let shown = names[..names.len() - hidden].join(", ");
        if hidden == 0 {
            shown
        } else {
            format!("{shown} +{hidden} more")
        }
    };
    let noun = if item.pids.len() == 1 { "pid" } else { "pids" };
    let pids = shorten(item.pids.iter().map(i32::to_string).collect());
    format!("{} ({noun} {pids})", shorten(item.processes.clone()))
}

fn labelled(label: Span<'static>, text: &str, color: Color, width: u16) -> Vec<Line<'static>> {
    const INDENT: usize = 5;
    let width = usize::from(width);
    let first = width.saturating_sub(label.width());
    let mut lines = wrap(text, first, width.saturating_sub(INDENT)).into_iter();
    let start = lines.next().unwrap_or_default().fg(color);
    let rest = lines.map(|line| Line::from(format!("{:INDENT$}{line}", "").fg(color)));
    std::iter::once(Line::from(vec![label, start]))
        .chain(rest)
        .collect()
}

fn cause_lines(theme: Theme, cause: &Cause, width: u16) -> Vec<Line<'static>> {
    const MAX_FACTS: usize = 2;
    let color = match cause.confidence {
        Confidence::Known => theme.down,
        Confidence::Likely => theme.caution,
        Confidence::Unknown => theme.notice,
    };
    let label = "Why: ".fg(theme.accent).bold();
    let mut lines = labelled(label, &cause.summary, theme.text, width);
    let confidence = format!("  {}", cause.confidence.label()).fg(color);
    match lines.last_mut() {
        Some(last) if last.width() + confidence.width() <= usize::from(width) => {
            last.push_span(confidence);
        }
        _ => lines.push(Line::from(vec!["   ".into(), confidence])),
    }
    for fact in cause.evidence.iter().take(MAX_FACTS) {
        lines.extend(labelled("     ".into(), fact, theme.muted, width));
    }
    lines
}

fn connection_table(theme: Theme, details: &[Detail], width: u16) -> Table<'static> {
    let has_owner = width >= 60;
    let has_state = width >= 90;
    let longest = details
        .iter()
        .map(|detail| destination_label(&detail.destination).len())
        .max()
        .unwrap_or_default();
    let address = u16::try_from(longest.max(11))
        .unwrap_or(u16::MAX)
        .min(width * 2 / 5);
    let mut columns = Vec::new();
    if has_state {
        columns.push((String::new(), Constraint::Length(6)));
    }
    if has_owner {
        columns.extend([
            ("Destination".to_owned(), Constraint::Length(address)),
            ("Down".to_owned(), Constraint::Length(RATE_WIDTH)),
            ("Up".to_owned(), Constraint::Length(RATE_WIDTH)),
            ("Owner".to_owned(), Constraint::Fill(3)),
            ("Country".to_owned(), Constraint::Fill(2)),
        ]);
    } else {
        columns.extend([
            ("Destination".to_owned(), Constraint::Fill(3)),
            ("Speed".to_owned(), Constraint::Length(RATE_WIDTH)),
            ("Country".to_owned(), Constraint::Fill(2)),
        ]);
    }
    let widths = column_widths(&columns, width);

    let rows = details.iter().map(|detail| {
        let destination = &detail.destination;
        let (state, color) = match detail.state {
            State::New => ("new", theme.down),
            State::Open => ("", theme.text),
            State::Closed => ("closed", theme.muted),
        };
        let mut cells = Vec::new();
        if has_state {
            cells.push(Cell::new(state));
        }
        let port_length = destination.port.map_or(0, |port| format!(":{port}").len());
        let address = widths[cells.len()].into();
        let label = destination_label(destination);
        cells.push(Cell::new(fit_middle(&label, address, port_length)));
        let rate = destination.rate;
        if has_owner {
            let mut owner = destination.network.clone().unwrap_or_default();
            if destination.uses_vpn {
                owner = format!("via VPN {owner}");
            }
            cells.push(rate_cell(theme, rate.down_bytes_per_second, theme.down));
            cells.push(rate_cell(theme, rate.up_bytes_per_second, theme.up));
            cells.push(Cell::new(fit(&owner, widths[cells.len()].into())));
        } else {
            cells.push(rate_cell(theme, rate.total(), theme.text));
        }
        let country = destination.country.clone().unwrap_or_default();
        cells.push(Cell::new(fit(&country, widths[cells.len()].into())));
        Row::new(cells).style(Style::new().fg(color))
    });
    Table::new(rows, widths.iter().map(|&width| Constraint::Length(width)))
        .header(header(theme, &columns))
        .column_spacing(COLUMN_SPACING)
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
    use crate::{
        live::tests::{live, row},
        theme::Choice,
    };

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
            ..View::new(Geo::default(), Themes::load(Choice::Dark), false)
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
            "Terminal: 2 destinations",
            "Processes: Terminal (pid 1)",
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
        assert!(screen(&mut view, 110, 24).contains("Slack: 1 destination "));
    }

    #[test]
    fn filters_while_typing() {
        let mut view = view();
        press(&mut view, "/slaq");
        assert!(screen(&mut view, 110, 24).contains("No app matches \"slaq\"."));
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
    fn keeps_names_and_places_readable_when_narrow() {
        let narrow = screen(&mut view(), 46, 24);
        for expected in ["Terminal", "└ curl", "192.0.2.3:443", "Country"] {
            assert!(narrow.contains(expected), "{expected}\n{narrow}");
        }
    }

    #[test]
    fn puts_panels_side_by_side_when_wide() {
        let is_side_by_side = |width| {
            let screen = screen(&mut view(), width, 20);
            let title = |line: &str| line.contains("Apps by") && line.contains("Terminal: 2");
            screen.lines().any(title)
        };
        assert!(is_side_by_side(160));
        assert!(!is_side_by_side(120));
    }

    #[test]
    fn opens_and_closes_help() {
        let mut view = view();
        press(&mut view, "?");
        assert!(screen(&mut view, 80, 24).contains("Change the order"));
        press(&mut view, "q");
        assert!(!screen(&mut view, 80, 24).contains("Change the order"));
    }

    #[test]
    fn selects_apps_with_the_mouse() {
        let mut view = view();
        let before = screen(&mut view, 110, 24);
        let row = before
            .lines()
            .position(|line| line.contains("│Slack"))
            .unwrap();
        let mouse = |kind, row| MouseEvent {
            kind,
            column: 5,
            row: u16::try_from(row).unwrap(),
            modifiers: KeyModifiers::NONE,
        };
        assert!(view.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Left), row)));
        assert!(screen(&mut view, 110, 24).contains("Slack: 1 destination "));
        assert!(view.handle_mouse(mouse(MouseEventKind::ScrollUp, row)));
        assert!(screen(&mut view, 110, 24).contains(" curl: 2 destinations "));
        assert!(!view.handle_mouse(mouse(MouseEventKind::Moved, row)));
        assert!(!view.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Left), 0)));
    }

    #[test]
    fn scales_sparklines_to_the_highest_value() {
        assert_eq!(sparkline(&[0, 1, 50, 100]), "▁▂▅█");
        assert_eq!(sparkline(&[0, 0]), "▁▁");
    }
}
