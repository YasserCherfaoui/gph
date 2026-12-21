use std::io;
use std::time::Duration;

use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use gph_core::{Index, LinkEntry, SearchHit, Vault};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph, Wrap};
use ratatui::{Frame, Terminal};
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Normal,
    Edit,
    Search,
    NewNote,
}

struct TerminalGuard;

impl TerminalGuard {
    fn enter() -> Result<(Self, Terminal<CrosstermBackend<io::Stdout>>)> {
        enable_raw_mode()?;
        let mut stdout = io::stdout();
        execute!(stdout, EnterAlternateScreen)?;
        let backend = CrosstermBackend::new(stdout);
        let terminal = Terminal::new(backend)?;
        Ok((Self, terminal))
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen);
    }
}

struct App {
    vault: Vault,
    index: Index,
    mode: Mode,
    notes: Vec<String>,
    list_state: ListState,
    active_path: Option<String>,
    editor_lines: Vec<String>,
    cursor_row: usize,
    cursor_col: usize, // char index within editor_lines[cursor_row]
    scroll_y: u16,
    dirty: bool,
    backlinks: Vec<LinkEntry>,
    search_query: String,
    search_results: Vec<SearchHit>,
    search_state: ListState,
    new_note_title: String,
    status: String,
    should_quit: bool,
}

impl App {
    fn new(vault: Vault, index: Index) -> Result<Self> {
        let notes: Vec<String> = index.list_notes()?.into_iter().map(|n| n.path).collect();
        let mut list_state = ListState::default();
        if !notes.is_empty() {
            list_state.select(Some(0));
        }

        let mut app = Self {
            vault,
            index,
            mode: Mode::Normal,
            notes,
            list_state,
            active_path: None,
            editor_lines: vec![String::new()],
            cursor_row: 0,
            cursor_col: 0,
            scroll_y: 0,
            dirty: false,
            backlinks: Vec::new(),
            search_query: String::new(),
            search_results: Vec::new(),
            search_state: ListState::default(),
            new_note_title: String::new(),
            status: "Ready — q:quit  /:search  e:edit  n:new  d:daily".to_string(),
            should_quit: false,
        };

        if let Some(first) = app.notes.first().cloned() {
            app.open_note(&first)?;
        }
        Ok(app)
    }

    fn reload_notes(&mut self, select_path: Option<&str>) -> Result<()> {
        self.index.sync(&self.vault)?;
        self.notes = self
            .index
            .list_notes()?
            .into_iter()
            .map(|n| n.path)
            .collect();
        if let Some(target) = select_path {
            if let Some(pos) = self.notes.iter().position(|p| p == target) {
                self.list_state.select(Some(pos));
                return Ok(());
            }
        }
        if self.notes.is_empty() {
            self.list_state.select(None);
        } else {
            let idx = self
                .list_state
                .selected()
                .unwrap_or(0)
                .min(self.notes.len() - 1);
            self.list_state.select(Some(idx));
        }
        Ok(())
    }

    fn open_note(&mut self, rel_path: &str) -> Result<()> {
        let content = self.vault.read_note(rel_path)?;
        let lines: Vec<String> = if content.is_empty() {
            vec![String::new()]
        } else {
            content.lines().map(ToString::to_string).collect()
        };
        self.active_path = Some(rel_path.to_string());
        self.editor_lines = lines;
        self.cursor_row = 0;
        self.cursor_col = 0;
        self.scroll_y = 0;
        self.dirty = false;
        self.backlinks = self
            .index
            .get_links(rel_path)?
            .map(|l| l.backlinks)
            .unwrap_or_default();
        if let Some(pos) = self.notes.iter().position(|p| p == rel_path) {
            self.list_state.select(Some(pos));
        }
        self.status = format!("Opened {rel_path}");
        Ok(())
    }

    fn save_active_note(&mut self) -> Result<()> {
        let Some(path) = self.active_path.clone() else {
            return Ok(());
        };
        let mut content = self.editor_lines.join("\n");
        content.push('\n');
        self.vault.write_note(&path, &content)?;
        self.index.refresh_note(&self.vault, &path)?;
        self.backlinks = self
            .index
            .get_links(&path)?
            .map(|l| l.backlinks)
            .unwrap_or_default();
        self.dirty = false;
        self.status = format!("Saved {path}");
        Ok(())
    }

    fn update_search_results(&mut self) {
        match self.index.search(&self.search_query, 20) {
            Ok(hits) => {
                self.search_results = hits;
                if self.search_results.is_empty() {
                    self.search_state.select(None);
                } else {
                    self.search_state.select(Some(0));
                }
            }
            Err(err) => {
                self.search_results.clear();
                self.search_state.select(None);
                self.status = format!("Search error: {err}");
            }
        }
    }

    fn handle_key(&mut self, key: KeyEvent) {
        if key.kind != KeyEventKind::Press {
            return;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.should_quit = true;
            return;
        }

        match self.mode {
            Mode::Normal => self.handle_normal_key(key),
            Mode::Edit => self.handle_edit_key(key),
            Mode::Search => self.handle_search_key(key),
            Mode::NewNote => self.handle_new_note_key(key),
        }
    }

    fn handle_normal_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('q') => self.should_quit = true,
            KeyCode::Char('/') => {
                self.mode = Mode::Search;
                self.search_query.clear();
                self.search_results.clear();
                self.search_state.select(None);
                self.status = "Search — type to filter, Enter:open, Esc:cancel".to_string();
            }
            KeyCode::Char('e') => {
                if self.active_path.is_some() {
                    self.mode = Mode::Edit;
                    self.status = "EDIT — Ctrl+S:save  Esc:done".to_string();
                } else {
                    self.status = "No note selected (press n to create one)".to_string();
                }
            }
            KeyCode::Char('n') => {
                self.mode = Mode::NewNote;
                self.new_note_title.clear();
                self.status = "New note — type title, Enter:create, Esc:cancel".to_string();
            }
            KeyCode::Char('d') => match self.vault.ensure_daily_note(None) {
                Ok((path, created)) => {
                    if let Err(err) = self.reload_notes(Some(&path)) {
                        self.status = format!("Error syncing vault: {err}");
                        return;
                    }
                    if let Err(err) = self.open_note(&path) {
                        self.status = format!("Error opening daily note: {err}");
                        return;
                    }
                    self.status = if created {
                        format!("Created daily note {path}")
                    } else {
                        format!("Opened daily note {path}")
                    };
                }
                Err(err) => self.status = format!("Daily note error: {err}"),
            },
            KeyCode::Down | KeyCode::Char('j') => {
                if !self.notes.is_empty() {
                    let next = self
                        .list_state
                        .selected()
                        .map(|i| (i + 1).min(self.notes.len() - 1))
                        .unwrap_or(0);
                    self.list_state.select(Some(next));
                    let path = self.notes[next].clone();
                    if let Err(err) = self.open_note(&path) {
                        self.status = format!("Error opening note: {err}");
                    }
                }
            }
            KeyCode::Up | KeyCode::Char('k') => {
                if !self.notes.is_empty() {
                    let prev = self
                        .list_state
                        .selected()
                        .map(|i| i.saturating_sub(1))
                        .unwrap_or(0);
                    self.list_state.select(Some(prev));
                    let path = self.notes[prev].clone();
                    if let Err(err) = self.open_note(&path) {
                        self.status = format!("Error opening note: {err}");
                    }
                }
            }
            KeyCode::PageDown => {
                self.scroll_y = self.scroll_y.saturating_add(10);
            }
            KeyCode::PageUp => {
                self.scroll_y = self.scroll_y.saturating_sub(10);
            }
            KeyCode::Enter => {
                if let Some(sel) = self.list_state.selected() {
                    if let Some(path) = self.notes.get(sel).cloned() {
                        if let Err(err) = self.open_note(&path) {
                            self.status = format!("Error opening note: {err}");
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn handle_edit_key(&mut self, key: KeyEvent) {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('s') {
            if let Err(err) = self.save_active_note() {
                self.status = format!("Save error: {err}");
            }
            return;
        }
        match key.code {
            KeyCode::Esc => {
                self.mode = Mode::Normal;
                if self.dirty {
                    self.status = "Normal (unsaved changes) — e:edit  q:quit".to_string();
                } else {
                    self.status = "Normal — q:quit  /:search  e:edit  n:new  d:daily".to_string();
                }
            }
            KeyCode::Left => {
                if self.cursor_col > 0 {
                    self.cursor_col -= 1;
                } else if self.cursor_row > 0 {
                    self.cursor_row -= 1;
                    self.cursor_col = self.editor_lines[self.cursor_row].chars().count();
                }
            }
            KeyCode::Right => {
                let len = self.editor_lines[self.cursor_row].chars().count();
                if self.cursor_col < len {
                    self.cursor_col += 1;
                } else if self.cursor_row + 1 < self.editor_lines.len() {
                    self.cursor_row += 1;
                    self.cursor_col = 0;
                }
            }
            KeyCode::Up => {
                if self.cursor_row > 0 {
                    self.cursor_row -= 1;
                    let len = self.editor_lines[self.cursor_row].chars().count();
                    self.cursor_col = self.cursor_col.min(len);
                }
            }
            KeyCode::Down => {
                if self.cursor_row + 1 < self.editor_lines.len() {
                    self.cursor_row += 1;
                    let len = self.editor_lines[self.cursor_row].chars().count();
                    self.cursor_col = self.cursor_col.min(len);
                }
            }
            KeyCode::Home => self.cursor_col = 0,
            KeyCode::End => self.cursor_col = self.editor_lines[self.cursor_row].chars().count(),
            KeyCode::Enter => {
                let line = &self.editor_lines[self.cursor_row];
                let byte_idx = char_to_byte_idx(line, self.cursor_col);
                let tail = line[byte_idx..].to_string();
                self.editor_lines[self.cursor_row].truncate(byte_idx);
                self.cursor_row += 1;
                self.editor_lines.insert(self.cursor_row, tail);
                self.cursor_col = 0;
                self.dirty = true;
            }
            KeyCode::Backspace => {
                if self.cursor_col > 0 {
                    let line = &mut self.editor_lines[self.cursor_row];
                    let start = char_to_byte_idx(line, self.cursor_col - 1);
                    let end = char_to_byte_idx(line, self.cursor_col);
                    line.replace_range(start..end, "");
                    self.cursor_col -= 1;
                    self.dirty = true;
                } else if self.cursor_row > 0 {
                    let current = self.editor_lines.remove(self.cursor_row);
                    self.cursor_row -= 1;
                    self.cursor_col = self.editor_lines[self.cursor_row].chars().count();
                    self.editor_lines[self.cursor_row].push_str(&current);
                    self.dirty = true;
                }
            }
            KeyCode::Delete => {
                let len = self.editor_lines[self.cursor_row].chars().count();
                if self.cursor_col < len {
                    let line = &mut self.editor_lines[self.cursor_row];
                    let start = char_to_byte_idx(line, self.cursor_col);
                    let end = char_to_byte_idx(line, self.cursor_col + 1);
                    line.replace_range(start..end, "");
                    self.dirty = true;
                } else if self.cursor_row + 1 < self.editor_lines.len() {
                    let next = self.editor_lines.remove(self.cursor_row + 1);
                    self.editor_lines[self.cursor_row].push_str(&next);
                    self.dirty = true;
                }
            }
            KeyCode::Char(ch) => {
                let line = &mut self.editor_lines[self.cursor_row];
                let byte_idx = char_to_byte_idx(line, self.cursor_col);
                line.insert(byte_idx, ch);
                self.cursor_col += 1;
                self.dirty = true;
            }
            _ => {}
        }
    }

    fn handle_search_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                self.mode = Mode::Normal;
                self.status = "Search cancelled".to_string();
            }
            KeyCode::Down => {
                if !self.search_results.is_empty() {
                    let next = self
                        .search_state
                        .selected()
                        .map(|i| (i + 1).min(self.search_results.len() - 1))
                        .unwrap_or(0);
                    self.search_state.select(Some(next));
                }
            }
            KeyCode::Up => {
                if !self.search_results.is_empty() {
                    let prev = self
                        .search_state
                        .selected()
                        .map(|i| i.saturating_sub(1))
                        .unwrap_or(0);
                    self.search_state.select(Some(prev));
                }
            }
            KeyCode::Backspace => {
                self.search_query.pop();
                self.update_search_results();
            }
            KeyCode::Enter => {
                if let Some(sel) = self.search_state.selected() {
                    if let Some(hit) = self.search_results.get(sel) {
                        let path = hit.path.clone();
                        self.mode = Mode::Normal;
                        if let Err(err) = self.open_note(&path) {
                            self.status = format!("Error opening search hit: {err}");
                        }
                        return;
                    }
                }
                self.mode = Mode::Normal;
            }
            KeyCode::Char(ch) => {
                self.search_query.push(ch);
                self.update_search_results();
            }
            _ => {}
        }
    }

    fn handle_new_note_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                self.mode = Mode::Normal;
                self.status = "New note cancelled".to_string();
            }
            KeyCode::Backspace => {
                self.new_note_title.pop();
            }
            KeyCode::Enter => {
                let title = self.new_note_title.trim().to_string();
                if title.is_empty() {
                    self.status = "Title cannot be empty".to_string();
                    return;
                }
                match self.vault.create_note(&title) {
                    Ok(path) => {
                        if let Err(err) = self.reload_notes(Some(&path)) {
                            self.status = format!("Sync error: {err}");
                            return;
                        }
                        if let Err(err) = self.open_note(&path) {
                            self.status = format!("Open error: {err}");
                            return;
                        }
                        self.mode = Mode::Edit;
                        self.cursor_row = self.editor_lines.len().saturating_sub(1);
                        self.cursor_col = self.editor_lines[self.cursor_row].chars().count();
                        self.status = format!("Created {path} — editing (Ctrl+S:save)");
                    }
                    Err(err) => {
                        self.status = format!("Create error: {err}");
                        self.mode = Mode::Normal;
                    }
                }
            }
            KeyCode::Char(ch) => {
                self.new_note_title.push(ch);
            }
            _ => {}
        }
    }
}

fn char_to_byte_idx(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(i, _)| i)
        .unwrap_or(s.len())
}

/// Launch the interactive `ratatui` TUI.
pub fn run(vault: Vault, index: Index) -> Result<()> {
    let (_guard, mut terminal) = TerminalGuard::enter()?;
    let mut app = App::new(vault, index)?;

    while !app.should_quit {
        terminal.draw(|f| draw_ui(f, &mut app))?;
        if event::poll(Duration::from_millis(100))? {
            if let Event::Key(key) = event::read()? {
                app.handle_key(key);
            }
        }
    }

    Ok(())
}

fn draw_ui(f: &mut Frame, app: &mut App) {
    let outer = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(3), Constraint::Length(1)])
        .split(f.area());

    let main_cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(28), Constraint::Percentage(72)])
        .split(outer[0]);

    let right_rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Percentage(76), Constraint::Percentage(24)])
        .split(main_cols[1]);

    // Left sidebar: vault notes list
    let items: Vec<ListItem> = app
        .notes
        .iter()
        .map(|p| ListItem::new(Line::from(p.as_str())))
        .collect();
    let list = List::new(items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(format!(" Notes ({}) ", app.notes.len())),
        )
        .highlight_style(
            Style::default()
                .bg(Color::Blue)
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▸ ");
    f.render_stateful_widget(list, main_cols[0], &mut app.list_state);

    // Right top: Markdown viewer / editor
    let mode_badge = match app.mode {
        Mode::Edit => " [EDIT] ",
        _ => "",
    };
    let dirty_mark = if app.dirty { "*" } else { "" };
    let note_title = app
        .active_path
        .as_deref()
        .map(|p| format!(" {p}{dirty_mark}{mode_badge} "))
        .unwrap_or_else(|| " No Note Selected ".to_string());

    let mut active_fence_lang: Option<String> = None;
    let editor_lines: Vec<Line> = app
        .editor_lines
        .iter()
        .enumerate()
        .map(|(row_idx, line)| {
            if app.mode == Mode::Edit {
                let is_active = row_idx == app.cursor_row;
                let gutter_style = if is_active {
                    Style::default().fg(Color::Yellow)
                } else {
                    Style::default().fg(Color::DarkGray)
                };
                let text_style = if is_active {
                    Style::default()
                } else if line.starts_with('#') {
                    Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                };
                Line::from(vec![
                    Span::styled(format!("{:>3} │ ", row_idx + 1), gutter_style),
                    Span::styled(line.as_str(), text_style),
                ])
            } else {
                let trimmed = line.trim_start();
                if let Some(rest) = trimmed.strip_prefix("```") {
                    if active_fence_lang.is_some() {
                        active_fence_lang = None;
                        return Line::from(Span::styled(
                            line.as_str(),
                            Style::default().fg(Color::DarkGray),
                        ));
                    } else {
                        let lang = rest.trim().to_ascii_lowercase();
                        active_fence_lang = Some(lang.clone());
                        let label = if lang == "mermaid" {
                            "── mermaid diagram ──".to_string()
                        } else if lang.is_empty() {
                            line.clone()
                        } else {
                            format!("── {lang} ──")
                        };
                        return Line::from(Span::styled(
                            label,
                            Style::default()
                                .fg(Color::Magenta)
                                .add_modifier(Modifier::BOLD),
                        ));
                    }
                }
                if let Some(ref lang) = active_fence_lang {
                    if lang == "mermaid" {
                        let color = if line.contains("-->") || line.contains("->") {
                            Color::Cyan
                        } else {
                            Color::White
                        };
                        return Line::from(vec![
                            Span::styled("│ ", Style::default().fg(Color::DarkGray)),
                            Span::styled(line.as_str(), Style::default().fg(color)),
                        ]);
                    }
                    let highlighted = gph_core::highlight_code(lang, line, true);
                    if let Some(spans) = highlighted.into_iter().next() {
                        let styled: Vec<Span> = spans
                            .into_iter()
                            .map(|s| {
                                let r = ((s.rgb >> 16) & 0xff) as u8;
                                let g = ((s.rgb >> 8) & 0xff) as u8;
                                let b = (s.rgb & 0xff) as u8;
                                Span::styled(s.text, Style::default().fg(Color::Rgb(r, g, b)))
                            })
                            .collect();
                        return Line::from(styled);
                    }
                }
                let style = if line.starts_with('#') {
                    Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                };
                Line::from(Span::styled(line.as_str(), style))
            }
        })
        .collect();

    // Compute exact scroll offsets and display-width cursor position in Edit mode.
    let inner_height = right_rows[0].height.saturating_sub(2);
    let inner_width = right_rows[0].width.saturating_sub(2);
    let gutter_width: u16 = 6; // "{:>3} │ "
    let mut scroll_x: u16 = 0;

    let (cursor_x, cursor_y) = if app.mode == Mode::Edit && inner_height > 0 {
        // Auto-scroll vertically so cursor_row stays visible.
        if (app.cursor_row as u16) < app.scroll_y {
            app.scroll_y = app.cursor_row as u16;
        } else if (app.cursor_row as u16) >= app.scroll_y.saturating_add(inner_height) {
            app.scroll_y = (app.cursor_row as u16).saturating_sub(inner_height - 1);
        }
        let line = app
            .editor_lines
            .get(app.cursor_row)
            .map(String::as_str)
            .unwrap_or("");
        let byte_idx = char_to_byte_idx(line, app.cursor_col);
        let col_display_width = UnicodeWidthStr::width(&line[..byte_idx]) as u16;
        let text_area_width = inner_width.saturating_sub(gutter_width);
        if text_area_width > 0 && col_display_width >= text_area_width {
            scroll_x = col_display_width.saturating_sub(text_area_width.saturating_sub(1));
        }
        let x = right_rows[0]
            .x
            .saturating_add(1)
            .saturating_add(gutter_width)
            .saturating_add(col_display_width.saturating_sub(scroll_x));
        let y = right_rows[0]
            .y
            .saturating_add(1)
            .saturating_add((app.cursor_row as u16).saturating_sub(app.scroll_y));
        (Some(x), Some(y))
    } else {
        (None, None)
    };

    let mut editor = Paragraph::new(editor_lines)
        .block(Block::default().borders(Borders::ALL).title(note_title))
        .scroll((app.scroll_y, scroll_x));
    if app.mode != Mode::Edit {
        editor = editor.wrap(Wrap { trim: false });
    }
    f.render_widget(editor, right_rows[0]);

    if let (Some(x), Some(y)) = (cursor_x, cursor_y) {
        if x < right_rows[0].x + right_rows[0].width.saturating_sub(1)
            && y < right_rows[0].y + right_rows[0].height.saturating_sub(1)
        {
            f.set_cursor_position((x, y));
        }
    }

    // Right bottom: Backlinks panel
    let backlink_items: Vec<ListItem> = if app.backlinks.is_empty() {
        vec![ListItem::new(Span::styled(
            "No backlinks yet.",
            Style::default().fg(Color::DarkGray),
        ))]
    } else {
        app.backlinks
            .iter()
            .map(|b| ListItem::new(format!("← {}", b.note_path)))
            .collect()
    };
    let backlinks = List::new(backlink_items).block(
        Block::default()
            .borders(Borders::ALL)
            .title(format!(" Backlinks ({}) ", app.backlinks.len())),
    );
    f.render_widget(backlinks, right_rows[1]);

    // Status bar
    let status = Paragraph::new(format!(" {}", app.status)).style(
        Style::default()
            .bg(Color::DarkGray)
            .fg(Color::White),
    );
    f.render_widget(status, outer[1]);

    // Popups
    match app.mode {
        Mode::Search => draw_search_popup(f, app),
        Mode::NewNote => draw_new_note_popup(f, app),
        _ => {}
    }
}

fn draw_search_popup(f: &mut Frame, app: &mut App) {
    let area = centered_rect(65, 55, f.area());
    f.render_widget(Clear, area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(3)])
        .split(area);

    let input = Paragraph::new(app.search_query.as_str()).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Instant Search (/) "),
    );
    f.render_widget(input, chunks[0]);

    let items: Vec<ListItem> = app
        .search_results
        .iter()
        .map(|h| ListItem::new(format!("{} — {}", h.path, h.title)))
        .collect();
    let results = List::new(items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(format!(" Results ({}) ", app.search_results.len())),
        )
        .highlight_style(
            Style::default()
                .bg(Color::Cyan)
                .fg(Color::Black)
                .add_modifier(Modifier::BOLD),
        );
    f.render_stateful_widget(results, chunks[1], &mut app.search_state);
}

fn draw_new_note_popup(f: &mut Frame, app: &App) {
    let area = centered_rect(50, 18, f.area());
    f.render_widget(Clear, area);
    let input = Paragraph::new(app.new_note_title.as_str()).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" New Note Title "),
    );
    f.render_widget(input, area);
}

fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let vert = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(r);
    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(vert[1])[1]
}
