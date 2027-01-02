//! The console in the terminal UI.
//!
//! Only keys that are not used for playing notes are bound here: arrows to
//! move, Enter/Space to toggle, PageUp/PageDown to adjust, Insert for Set, Delete for Cancel and End
//! to reload the organ.

use crossterm::event::KeyCode;
use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph},
};
use rust_i18n::t;

use crate::crescendo::StepScale;
use crate::console_state::{ConsoleAction, ConsoleView, ItemView};
use crate::midi_control::ConsoleTargetKind;

/// Cursor position in the console view.
#[derive(Default)]
pub struct ConsoleTuiState {
    pub col: usize,
    pub row: usize,
}

/// What a key press in the console view asks for.
#[derive(Debug, PartialEq)]
pub enum ConsoleCommand {
    Action(ConsoleAction),
    Reload,
}

#[derive(Debug, Clone, PartialEq)]
enum Cell {
    Channel { manual: usize, channel: Option<u8>, keyboard: Option<String> },
    Stop { index: usize, name: String, on: bool, bound: bool },
    Coupler { index: usize, name: String, on: bool, bound: bool },
    Tremulant { id: String, name: String, on: bool },
    Switch { index: usize, name: String, on: bool },
    Combination { index: usize, name: String, bound: bool },
    /// `scale` is that of a crescendo
    Enclosure { index: usize, name: String, position: f32, scale: Option<StepScale>, bound: bool },
    Perspective { index: usize, name: String, level: f32, loaded: bool, enabled: bool },
}

/// The console as columns of cells: one per manual, then one for generals,
/// swell boxes and perspectives (if the organ has any).
fn columns(view: &ConsoleView) -> Vec<(String, Vec<Cell>)> {
    let mut columns: Vec<(String, Vec<Cell>)> = view
        .manuals
        .iter()
        .map(|m| {
            let mut cells = vec![Cell::Channel {
                manual: m.index,
                channel: m.channel,
                keyboard: m.keyboard.clone(),
            }];
            cells.extend(m.stops.iter().map(|s| Cell::Stop {
                index: s.index,
                name: s.name.clone(),
                on: s.active,
                bound: s.binding.is_some(),
            }));
            cells.extend(m.couplers.iter().map(|c| Cell::Coupler {
                index: c.index,
                name: c.name.clone(),
                on: c.active,
                bound: c.binding.is_some(),
            }));
            cells.extend(m.tremulants.iter().map(|t| Cell::Tremulant {
                id: t.id.clone(),
                name: t.name.clone(),
                on: t.active,
            }));
            cells.extend(m.divisionals.iter().map(combination_cell));
            let title = if m.held_keys.is_empty() {
                m.name.clone()
            } else {
                format!("{} ♪", m.name)
            };
            (title, cells)
        })
        .collect();

    let mut extras: Vec<Cell> = view.generals.iter().map(combination_cell).collect();
    extras.extend(view.switches.iter().map(|s| Cell::Switch {
        index: s.index,
        name: s.name.clone(),
        on: s.active,
    }));
    let enclosures = view.enclosures.iter().filter(|e| !e.unlisted);
    extras.extend(enclosures.map(|e| Cell::Enclosure {
        index: e.index,
        name: e.name.clone(),
        position: e.position,
        scale: e.scale().cloned(),
        bound: e.pedal.is_some(),
    }));
    extras.extend(view.perspectives.iter().map(|p| Cell::Perspective {
        index: p.index,
        name: p.name.clone(),
        level: p.level,
        loaded: p.loaded,
        enabled: p.enabled,
    }));
    if !extras.is_empty() {
        let title = if view.generals.is_empty() {
            t!("console.extras")
        } else {
            t!("console.generals")
        };
        columns.push((title.to_string(), extras));
    }
    columns
}

fn combination_cell(item: &ItemView) -> Cell {
    Cell::Combination {
        index: item.index,
        name: item.name.clone(),
        bound: item.binding.is_some(),
    }
}

/// Marks elements that have a MIDI event bound to them.
fn note_mark(bound: bool) -> &'static str {
    if bound { " ♪" } else { "" }
}

fn check(on: bool) -> &'static str {
    if on { "[x] " } else { "[ ] " }
}

fn cell_line(cell: &Cell) -> Line<'static> {
    let on_style = |color: Color| Style::default().fg(color).add_modifier(Modifier::BOLD);
    match cell {
        Cell::Channel {
            channel, keyboard, ..
        } => {
            let text = match channel {
                _ if keyboard.is_some() => format!("{} ♪", keyboard.as_deref().unwrap_or_default()),
                Some(c) => format!("{} {}", t!("console.channel"), c + 1),
                None => format!("{}: {}", t!("console.channel"), t!("console.channel_none")),
            };
            Line::from(Span::styled(text, Style::default().fg(Color::Cyan)))
        }
        Cell::Stop { name, on, bound, .. } => {
            let style = if *on { on_style(Color::Green) } else { Style::default() };
            Line::from(Span::styled(
                format!("{}{}{}", check(*on), name, note_mark(*bound)),
                style,
            ))
        }
        Cell::Coupler { name, on, bound, .. } => {
            let style = if *on {
                on_style(Color::Yellow)
            } else {
                Style::default().fg(Color::Gray)
            };
            Line::from(Span::styled(
                format!("{}{}{}", check(*on), name, note_mark(*bound)),
                style,
            ))
        }
        Cell::Tremulant { name, on, .. } | Cell::Switch { name, on, .. } => {
            let style = if *on {
                on_style(Color::Yellow)
            } else {
                Style::default().fg(Color::Gray)
            };
            Line::from(Span::styled(format!("{}{}", check(*on), name), style))
        }
        Cell::Combination { name, bound, .. } => Line::from(Span::styled(
            format!("( ) {}{}", name, note_mark(*bound)),
            Style::default().fg(Color::Magenta),
        )),
        Cell::Enclosure {
            name,
            position,
            scale,
            bound,
            ..
        } => {
            let filled = (position * 8.0).round() as usize;
            let value = match scale {
                Some(scale) => format!("{}/{}", scale.find_step(*position), scale.step_count),
                None => format!("{:>3.0}%", position * 100.0),
            };
            Line::from(format!(
                "{}{} {}{} {}",
                name,
                note_mark(*bound),
                "█".repeat(filled),
                "░".repeat(8 - filled.min(8)),
                value
            ))
        }
        Cell::Perspective { name, level, loaded, enabled, .. } => {
            let note = if *loaded {
                String::new()
            } else {
                format!(" ({})", t!("console.not_loaded"))
            };
            Line::from(format!(
                "{}{} {:>3.0}%{}",
                check(*enabled),
                name,
                level * 100.0,
                note
            ))
        }
    }
}

pub fn draw(frame: &mut Frame, area: Rect, view: &ConsoleView, state: &mut ConsoleTuiState) {
    let layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(2), Constraint::Min(1)])
        .split(area);

    let mut header = Vec::new();
    if let Some(learning) = &view.learning {
        header.push(Span::styled(
            format!("  {}", learning.instruction()),
            Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
        ));
    } else if view.capture_armed {
        header.push(Span::styled(
            format!("  {}", t!("console.set_hint")),
            Style::default().fg(Color::Red),
        ));
    } else if view.needs_reload {
        header.push(Span::styled(
            format!("  {}", t!("console.reload_hint")),
            Style::default().fg(Color::Red),
        ));
    } else {
        header.push(Span::styled(
            format!("   {}", t!("console.help_tui")),
            Style::default().fg(Color::DarkGray),
        ));
    }
    frame.render_widget(
        Paragraph::new(Line::from(header)).wrap(ratatui::widgets::Wrap { trim: true }),
        layout[0],
    );

    if !view.available {
        frame.render_widget(
            Paragraph::new(t!("console.unavailable").to_string())
                .block(Block::default().borders(Borders::ALL)),
            layout[1],
        );
        return;
    }

    let columns = columns(view);
    if columns.is_empty() {
        return;
    }
    state.col = state.col.min(columns.len() - 1);
    state.row = state.row.min(columns[state.col].1.len().saturating_sub(1));

    // Show as many columns as fit, keeping the selected one in view.
    const MIN_WIDTH: u16 = 26;
    let visible = ((layout[1].width / MIN_WIDTH).max(1) as usize).min(columns.len());
    let first = state.col.saturating_sub(visible - 1).min(columns.len() - visible);
    let areas = Layout::default()
        .direction(Direction::Horizontal)
        .constraints(vec![Constraint::Ratio(1, visible as u32); visible])
        .split(layout[1]);

    for (slot, (index, (title, cells))) in columns
        .iter()
        .enumerate()
        .skip(first)
        .take(visible)
        .enumerate()
    {
        let selected = index == state.col;
        let items: Vec<ListItem> = cells.iter().map(|c| ListItem::new(cell_line(c))).collect();
        let border = if selected {
            Style::default().fg(Color::Yellow)
        } else {
            Style::default()
        };
        let list = List::new(items)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(border)
                    .title(title.as_str()),
            )
            .highlight_style(Style::default().add_modifier(Modifier::REVERSED));
        let mut list_state = ListState::default();
        if selected {
            list_state.select(Some(state.row));
        }
        frame.render_stateful_widget(list, areas[slot], &mut list_state);
    }
}

/// Handles a key in the console view. Returns None for keys it does not use.
pub fn handle_key(
    code: KeyCode,
    view: &ConsoleView,
    state: &mut ConsoleTuiState,
) -> Option<ConsoleCommand> {
    match code {
        KeyCode::End if view.needs_reload => return Some(ConsoleCommand::Reload),
        KeyCode::Insert => {
            return Some(ConsoleCommand::Action(ConsoleAction::SetCapture {
                on: !view.capture_armed,
            }));
        }
        KeyCode::Delete => return Some(ConsoleCommand::Action(ConsoleAction::Cancel)),
        _ => {}
    }

    let columns = columns(view);
    if columns.is_empty() {
        return None;
    }
    state.col = state.col.min(columns.len() - 1);
    let rows = columns[state.col].1.len();
    state.row = state.row.min(rows.saturating_sub(1));

    match code {
        KeyCode::Left => state.col = state.col.saturating_sub(1),
        KeyCode::Right => state.col = (state.col + 1).min(columns.len() - 1),
        KeyCode::Up => state.row = state.row.saturating_sub(1),
        KeyCode::Down => state.row = (state.row + 1).min(rows.saturating_sub(1)),
        KeyCode::BackTab | KeyCode::Backspace => {
            let (target, index) = match columns[state.col].1.get(state.row)? {
                Cell::Channel { manual, .. } => (ConsoleTargetKind::Manual, *manual),
                Cell::Stop { index, .. } => (ConsoleTargetKind::Stop, *index),
                Cell::Coupler { index, .. } => (ConsoleTargetKind::Coupler, *index),
                Cell::Switch { index, .. } => (ConsoleTargetKind::Switch, *index),
                Cell::Combination { index, .. } => (ConsoleTargetKind::Combination, *index),
                Cell::Enclosure { index, .. } => (ConsoleTargetKind::Enclosure, *index),
                _ => return None,
            };
            if code == KeyCode::Backspace {
                return Some(ConsoleCommand::Action(ConsoleAction::ClearBinding {
                    target,
                    index,
                }));
            }
            // Shift+Tab steps through: learn "on" -> learn "off" -> cancel.
            let current = view
                .learning
                .as_ref()
                .filter(|l| l.target == target && l.index == index);
            let action = match current {
                None => ConsoleAction::Learn {
                    target,
                    index,
                    enable: true,
                },
                Some(l) if l.enable && target.has_off_event() => {
                    ConsoleAction::Learn {
                        target,
                        index,
                        enable: false,
                    }
                }
                Some(_) => ConsoleAction::CancelLearn,
            };
            return Some(ConsoleCommand::Action(action));
        }
        KeyCode::Enter | KeyCode::Char(' ') => {
            let action = match columns[state.col].1.get(state.row)? {
                Cell::Stop { index, .. } => ConsoleAction::ToggleStop { index: *index },
                Cell::Coupler { index, .. } => ConsoleAction::ToggleCoupler { index: *index },
                Cell::Tremulant { id, .. } => ConsoleAction::ToggleTremulant { id: id.clone() },
                Cell::Switch { index, on, .. } => ConsoleAction::SetSwitch {
                    index: *index,
                    on: !on,
                },
                Cell::Combination { index, .. } => ConsoleAction::Combination { index: *index },
                Cell::Perspective { index, enabled, .. } => ConsoleAction::SetPerspectiveEnabled {
                    index: *index,
                    on: !enabled,
                },
                Cell::Channel { .. } | Cell::Enclosure { .. } => return None,
            };
            return Some(ConsoleCommand::Action(action));
        }
        KeyCode::PageUp | KeyCode::PageDown => {
            let up = code == KeyCode::PageUp;
            let step = if up { 0.05 } else { -0.05 };
            let action = match columns[state.col].1.get(state.row)? {
                // The channel doesn't show while a keyboard is assigned
                Cell::Channel {
                    keyboard: Some(_), ..
                } => return None,
                Cell::Channel {
                    manual, channel, ..
                } => {
                    // None, 1, 2, ... 16
                    let next = match (channel, up) {
                        (None, true) => Some(0),
                        (Some(15), true) => Some(15),
                        (Some(c), true) => Some(c + 1),
                        (None, false) | (Some(0), false) => None,
                        (Some(c), false) => Some(c - 1),
                    };
                    ConsoleAction::SetManualChannel {
                        index: *manual,
                        channel: next,
                    }
                }
                Cell::Enclosure { index, position, scale, .. } => {
                    // A crescendo moves by one of its steps
                    let position = match scale {
                        Some(scale) => {
                            let current = scale.find_step(*position);
                            let next = if up { current + 1 } else { current.saturating_sub(1) };
                            scale.find_position(next.min(scale.step_count))
                        }
                        None => (position + step).clamp(0.0, 1.0),
                    };
                    ConsoleAction::SetEnclosure { index: *index, position }
                }
                Cell::Perspective { index, level, .. } => ConsoleAction::SetPerspectiveLevel {
                    index: *index,
                    level: (level + step).clamp(0.0, 2.0),
                },
                _ => return None,
            };
            return Some(ConsoleCommand::Action(action));
        }
        _ => return None,
    }
    // A cursor move: handled, nothing to apply.
    state.row = state.row.min(columns[state.col].1.len().saturating_sub(1));
    Some(ConsoleCommand::Action(ConsoleAction::SetCapture {
        on: view.capture_armed,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::console_state::tests::test_organ;
    use crate::console_state::{ConsoleSettings, ConsoleState};
    use std::collections::BTreeSet;

    fn view() -> ConsoleView {
        let organ = test_organ();
        let state = ConsoleState::new(&organ, &ConsoleSettings::default());
        state.view(&organ, &BTreeSet::new())
    }

    #[test]
    fn keys_map_to_console_actions() {
        let view = view();
        let mut state = ConsoleTuiState::default();

        // Column 0 (Pedal), row 0 is the channel; PageUp moves it up.
        assert_eq!(
            handle_key(KeyCode::PageUp, &view, &mut state),
            Some(ConsoleCommand::Action(ConsoleAction::SetManualChannel {
                index: 0,
                channel: Some(1)
            }))
        );
        // Down to the first stop and toggle it.
        handle_key(KeyCode::Down, &view, &mut state);
        assert_eq!(
            handle_key(KeyCode::Enter, &view, &mut state),
            Some(ConsoleCommand::Action(ConsoleAction::ToggleStop { index: 0 }))
        );
        // Right to the Great; its first coupler follows the two stops.
        handle_key(KeyCode::Right, &view, &mut state);
        handle_key(KeyCode::Down, &view, &mut state);
        handle_key(KeyCode::Down, &view, &mut state);
        assert_eq!(
            handle_key(KeyCode::Char(' '), &view, &mut state),
            Some(ConsoleCommand::Action(ConsoleAction::ToggleCoupler { index: 1 }))
        );
        // Last column: generals, swell boxes, perspectives.
        for _ in 0..5 {
            handle_key(KeyCode::Right, &view, &mut state);
        }
        state.row = 0;
        assert_eq!(
            handle_key(KeyCode::Enter, &view, &mut state),
            Some(ConsoleCommand::Action(ConsoleAction::Combination { index: 0 }))
        );
        handle_key(KeyCode::Down, &view, &mut state);
        assert_eq!(
            handle_key(KeyCode::PageDown, &view, &mut state),
            Some(ConsoleCommand::Action(ConsoleAction::SetEnclosure {
                index: 0,
                position: 0.95
            }))
        );

        assert_eq!(
            handle_key(KeyCode::Delete, &view, &mut state),
            Some(ConsoleCommand::Action(ConsoleAction::Cancel))
        );
        // Shift+Tab on a stop asks to learn its "on" event.
        state.col = 0;
        state.row = 1;
        assert_eq!(
            handle_key(KeyCode::BackTab, &view, &mut state),
            Some(ConsoleCommand::Action(ConsoleAction::Learn {
                target: ConsoleTargetKind::Stop,
                index: 0,
                enable: true
            }))
        );
        assert_eq!(
            handle_key(KeyCode::Backspace, &view, &mut state),
            Some(ConsoleCommand::Action(ConsoleAction::ClearBinding {
                target: ConsoleTargetKind::Stop,
                index: 0
            }))
        );
        // Letters are left alone: they play notes.
        assert_eq!(handle_key(KeyCode::Char('x'), &view, &mut state), None);
        // End only reloads when a reload is pending.
        assert_eq!(handle_key(KeyCode::End, &view, &mut state), None);
    }
}
