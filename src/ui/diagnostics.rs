//! Full operation errors and repository warnings, with a shared footer summary.
use super::{BASE, GREEN, MUTED, RED, SAPPHIRE, TEXT, YELLOW, panel};
use crate::manager::Snapshot;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::Style,
    text::{Line, Span},
    widgets::{Clear, Paragraph},
};

struct Entry {
    error: bool,
    message: String,
}

#[derive(Default)]
pub(super) struct Diagnostics {
    pub open: bool,
    entries: Vec<Entry>,
    scroll: u16,
}
impl Diagnostics {
    pub fn update(&mut self, snapshot: &Snapshot) {
        self.entries = snapshot
            .errors
            .iter()
            .map(|message| Entry {
                error: true,
                message: message.clone(),
            })
            .chain(snapshot.inventory.warnings.iter().map(|message| Entry {
                error: false,
                message: message.clone(),
            }))
            .collect();
        self.scroll = 0;
    }
    pub fn failure(&mut self, message: String) {
        self.entries.push(Entry {
            error: true,
            message,
        });
        self.scroll = 0;
    }
    pub fn has_errors(&self) -> bool {
        self.entries.iter().any(|entry| entry.error)
    }
    fn summary(&self) -> Line<'static> {
        let errors = self.entries.iter().filter(|entry| entry.error).count();
        let warnings = self.entries.len() - errors;
        let mut spans = Vec::new();
        for (count, label, color) in [(errors, "error", RED), (warnings, "warning", YELLOW)] {
            if count > 0 {
                if !spans.is_empty() {
                    spans.push(Span::styled(" · ", Style::default().fg(MUTED)));
                }
                spans.push(Span::styled(
                    format!("{count} {label}{}", if count == 1 { "" } else { "s" }),
                    Style::default().fg(color),
                ));
            }
        }
        Line::from(spans)
    }
    pub fn indicator(&self, shortcut: bool) -> Line<'static> {
        let mut spans = vec![Span::styled("Diagnostics", Style::default().fg(SAPPHIRE))];
        if shortcut {
            spans.push(Span::styled(": ", Style::default().fg(SAPPHIRE)));
            spans.push(Span::styled("e", Style::default().fg(MUTED)));
        }
        if !self.entries.is_empty() {
            spans.push(Span::styled(" · ", Style::default().fg(MUTED)));
            spans.extend(self.summary().spans);
        }
        Line::from(spans)
    }
    pub fn key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc | KeyCode::Char('e') => self.open = false,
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
        let block = panel("Diagnostics", true)
            .title_bottom(Line::styled(
                " ↑/↓ Scroll · PgUp/PgDn · Home/End · Esc Close ",
                Style::default().fg(MUTED),
            ))
            .style(Style::default().bg(BASE).fg(TEXT));
        let inner = block.inner(area);
        let sections = Layout::vertical([Constraint::Length(2), Constraint::Min(0)]).split(inner);
        frame.render_widget(Clear, area);
        frame.render_widget(block, area);
        let summary = if self.entries.is_empty() {
            Line::styled("No errors or warnings.", Style::default().fg(GREEN))
        } else {
            let mut spans = vec![Span::styled(
                "Latest operation · ",
                Style::default().fg(MUTED),
            )];
            spans.extend(self.summary().spans);
            Line::from(spans)
        };
        frame.render_widget(Paragraph::new(summary), sections[0]);

        // Pre-wrap to clamp scrolling to the rendered height, keeping severity
        // labels styled and the summary visible while the details scroll.
        let mut lines = Vec::new();
        for entry in &self.entries {
            lines.push(Line::styled(
                if entry.error { "Error" } else { "Warning" },
                Style::default()
                    .fg(if entry.error { RED } else { YELLOW })
                    .bold(),
            ));
            for line in entry.message.lines() {
                lines.extend(
                    textwrap::wrap(line, sections[1].width.max(1) as usize)
                        .into_iter()
                        .map(|line| Line::raw(line.into_owned())),
                );
            }
            lines.push(Line::default());
        }
        let max = lines
            .len()
            .saturating_sub(sections[1].height as usize)
            .min(u16::MAX as usize) as u16;
        self.scroll = self.scroll.min(max);
        frame.render_widget(Paragraph::new(lines).scroll((self.scroll, 0)), sections[1]);
    }
}
