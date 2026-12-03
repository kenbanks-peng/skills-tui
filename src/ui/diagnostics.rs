//! Full operation errors and repository warnings, independent of the status line.
use super::{BASE, MUTED, TEXT, panel};
use crate::manager::Snapshot;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    Frame,
    layout::Rect,
    style::Style,
    text::Line,
    widgets::{Clear, Paragraph},
};

#[derive(Default)]
pub(super) struct Diagnostics {
    pub open: bool,
    entries: Vec<String>,
    scroll: u16,
}
impl Diagnostics {
    pub fn update(&mut self, snapshot: &Snapshot) {
        self.entries = snapshot
            .errors
            .iter()
            .map(|e| format!("ERROR: {e}"))
            .chain(
                snapshot
                    .inventory
                    .warnings
                    .iter()
                    .map(|w| format!("WARNING: {w}")),
            )
            .collect();
        self.scroll = 0;
    }
    pub fn failure(&mut self, message: String) {
        self.entries.push(format!("ERROR: {message}"));
        self.scroll = 0;
    }
    pub fn key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc | KeyCode::Char('d') => self.open = false,
            KeyCode::Up | KeyCode::Char('k') => self.scroll = self.scroll.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => self.scroll = self.scroll.saturating_add(1),
            KeyCode::PageUp => self.scroll = self.scroll.saturating_sub(10),
            KeyCode::PageDown => self.scroll = self.scroll.saturating_add(10),
            KeyCode::Home => self.scroll = 0,
            KeyCode::End => self.scroll = u16::MAX,
            _ => {}
        }
    }
    pub fn draw(&mut self, frame: &mut Frame) {
        let area = frame.area();
        let area = Rect::new(
            area.x + 2,
            area.y + 1,
            area.width.saturating_sub(4),
            area.height.saturating_sub(2),
        );
        let block = panel("Diagnostics · ↑/↓ PgUp/PgDn Home/End · Esc: close", true)
            .style(Style::default().bg(BASE).fg(TEXT));
        let inner = block.inner(area);
        let mut lines = vec![
            Line::styled(
                "Latest operation: repository errors include their source; deployment errors include agent, scope and path.",
                Style::default().fg(MUTED),
            ),
            Line::default(),
        ];
        if self.entries.is_empty() {
            lines.push(Line::raw("No errors or warnings."));
        } else {
            for entry in &self.entries {
                lines.extend(entry.lines().map(|line| Line::raw(line.to_owned())));
                lines.push(Line::default());
            }
        }
        // Pre-wrap so scrolling can clamp to the real rendered line count
        // without relying on ratatui's unstable rendered-line-info API.
        let lines = lines
            .iter()
            .flat_map(|line| {
                textwrap::wrap(&line.to_string(), inner.width.max(1) as usize)
                    .into_iter()
                    .map(|line| Line::raw(line.into_owned()))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let max = lines
            .len()
            .saturating_sub(inner.height as usize)
            .min(u16::MAX as usize) as u16;
        let paragraph = Paragraph::new(lines);
        self.scroll = self.scroll.min(max);
        frame.render_widget(Clear, area);
        frame.render_widget(paragraph.scroll((self.scroll, 0)).block(block), area);
    }
}
