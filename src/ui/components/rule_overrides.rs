use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::{
    app::App,
    format::truncate,
    ui::{
        components::{popup, scrollbar},
        hit::Target,
    },
};

pub fn render(frame: &mut Frame, area: Rect, app: &App) {
    let theme = app.theme;
    let view = &app.rule_overrides_view;
    let area = Rect {
        height: area.height.saturating_sub(2),
        ..area
    };
    let count = u16::try_from(view.rules.len().clamp(3, 10)).unwrap_or(10);
    let rect = popup::modal(app, area, 78, count + 4);
    let muted = Style::new().fg(theme.muted);
    let status = view.busy.then(|| Span::styled("处理中…", muted));
    let inner = popup::panel(frame, rect, theme.accent, Some("规则覆写"), status);
    let [heading, list, editor] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(inner);
    frame.render_widget(Line::styled("从上到下匹配，优先于订阅规则", muted), heading);

    let window = view
        .scroll
        .window(view.cursor, view.rules.len(), usize::from(list.height));
    if view.rules.is_empty() && !view.busy {
        frame.render_widget(Line::styled("暂无前置规则", muted), list);
    }
    for (row, index) in window.clone().enumerate() {
        let row = Rect {
            y: list.y + u16::try_from(row).unwrap_or_default(),
            height: 1,
            ..list
        };
        let number = format!("{}  ", index + 1);
        let width = usize::from(row.width).saturating_sub(number.width());
        frame.render_widget(
            Line::from(vec![
                Span::styled(number, muted),
                Span::styled(
                    truncate(&view.rules[index], width),
                    Style::new().fg(theme.fg),
                ),
            ]),
            row,
        );
        app.hits.add(row, Target::RuleOverride(index));
        if index == view.cursor {
            theme.paint_cursor(frame.buffer_mut(), row);
        }
    }
    scrollbar::list(
        frame,
        &app.hits,
        scrollbar::in_popup(list),
        &window,
        view.rules.len(),
        theme.accent,
    );
    if view.input().is_some() {
        render_editor(frame, editor, app);
    }
}

fn render_editor(frame: &mut Frame, area: Rect, app: &App) {
    let view = &app.rule_overrides_view;
    let theme = app.theme;
    let Some(input) = view.input() else {
        return;
    };
    let label = "规则 ";
    let room = usize::from(area.width).saturating_sub(label.width() + 1);
    let scroll = input.visual_scroll(room);
    let mut skipped = 0;
    let visible: String = input
        .value()
        .chars()
        .skip_while(|ch| {
            if skipped >= scroll {
                return false;
            }
            skipped += ch.width().unwrap_or(0);
            true
        })
        .collect();
    frame.render_widget(
        Line::from(vec![
            Span::styled(label, Style::new().fg(theme.accent)),
            Span::styled(
                truncate(&visible, room + 1),
                Style::new().fg(theme.fg).add_modifier(Modifier::UNDERLINED),
            ),
        ]),
        area,
    );
    if !view.busy {
        let at = label.width() + input.visual_cursor().saturating_sub(skipped).min(room);
        frame.set_cursor_position((area.x + u16::try_from(at).unwrap_or_default(), area.y));
    }
}
