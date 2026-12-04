use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};
use tui_input::{Input, backend::crossterm::EventHandler};

use super::{Action, App, CoreEvent, Move, Overlay, Page, ToastKind, action_for, managed::failure};
use crate::{
    core::{CoreError, RuleChange, RuleEdit},
    ui::{scroll::Scroll, text::describe},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleKey {
    Add,
    Delete,
    Shift(Move),
}

#[derive(Debug, Default)]
pub struct RuleOverridesView {
    pub rules: Vec<String>,
    pub cursor: usize,
    pub scroll: Scroll,
    pub busy: bool,
    /// None as the position means the input is adding a rule.
    editing: Option<(Option<usize>, Input)>,
}

impl RuleOverridesView {
    pub fn input(&self) -> Option<&Input> {
        self.editing.as_ref().map(|(_, input)| input)
    }

    pub(super) fn cancel_input(&mut self) {
        self.editing = None;
    }
}

impl App {
    pub fn key_action(&self, event: &Event) -> Option<Action> {
        let typing = self.typing();
        if !typing
            && let Event::Key(key) = event
            && key.kind == KeyEventKind::Press
            && !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            if self.overlay == Some(Overlay::RuleOverrides) {
                let command = match key.code {
                    KeyCode::Char('a') => Some(RuleKey::Add),
                    KeyCode::Char('d') => Some(RuleKey::Delete),
                    KeyCode::Char('K') => Some(RuleKey::Shift(Move::Up)),
                    KeyCode::Char('J') => Some(RuleKey::Shift(Move::Down)),
                    _ => None,
                };
                if let Some(command) = command {
                    return Some(Action::RuleOverride(command));
                }
            } else if self.page == Page::Rules
                && self.is_managed()
                && key.code == KeyCode::Char('o')
            {
                return Some(Action::OpenRuleOverrides);
            }
        }
        action_for(event, self.page, typing)
    }

    pub(super) fn open_rule_overrides(&mut self) {
        if !self.is_managed() || self.page != Page::Rules {
            return;
        }
        self.overlay = Some(Overlay::RuleOverrides);
        self.dirty = true;
        self.load_rule_overrides();
    }

    fn load_rule_overrides(&mut self) {
        if self.rule_overrides_view.busy {
            return;
        }
        self.rule_overrides_view.busy = true;
        self.spawn_core(|core, _| async move {
            CoreEvent::RuleOverridesLoaded(core.rule_overrides().await)
        });
    }

    pub(super) fn select_rule_override(&mut self, index: usize) -> bool {
        let view = &mut self.rule_overrides_view;
        if view.busy || view.editing.is_some() || index >= view.rules.len() {
            return false;
        }
        view.cursor = index;
        true
    }

    pub(super) fn pick_rule_override(&mut self, action: &Action) {
        self.dirty = true;
        let view = &mut self.rule_overrides_view;
        if matches!(action, Action::Dismiss) {
            self.close_overlay();
        } else if !view.busy {
            if let Some((at, input)) = &mut view.editing {
                match action {
                    Action::FilterInput(key) => {
                        input.handle_event(&Event::Key(*key));
                    }
                    Action::FilterClear => view.cancel_input(),
                    Action::FilterAccept => {
                        let rule = input.value().to_owned();
                        let (change, cursor) = match *at {
                            Some(at) => (RuleChange::Set(at, rule), at),
                            None => (RuleChange::Add(rule), view.rules.len()),
                        };
                        self.edit_rule_overrides(change, cursor);
                    }
                    _ => {}
                }
            } else {
                self.act_on_rule_list(action);
            }
        }
    }

    fn act_on_rule_list(&mut self, action: &Action) {
        let view = &mut self.rule_overrides_view;
        let len = view.rules.len();
        let at = view.cursor;
        match *action {
            Action::Cursor(movement) => {
                let half = usize::from(self.size.height.saturating_sub(6).min(10) / 2).max(1);
                view.cursor = movement.apply(at, len, half);
            }
            Action::RuleOverride(RuleKey::Add) => view.editing = Some((None, Input::default())),
            Action::Confirm if at < len => {
                view.editing = Some((Some(at), Input::new(view.rules[at].clone())));
            }
            Action::RuleOverride(RuleKey::Delete) if at < len => {
                self.edit_rule_overrides(RuleChange::Remove(at), at);
            }
            Action::RuleOverride(RuleKey::Shift(movement)) => {
                let to = movement.apply(at, len, 1);
                if to != at {
                    self.edit_rule_overrides(RuleChange::Move(at, to), to);
                }
            }
            _ => {}
        }
    }

    fn edit_rule_overrides(&mut self, change: RuleChange, cursor: usize) {
        let view = &mut self.rule_overrides_view;
        view.busy = true;
        let expected = view.rules.clone();
        self.spawn_core(move |core, _| async move {
            CoreEvent::RuleOverridesEdited {
                cursor,
                result: core.edit_rule_overrides(change, Some(&expected)).await,
            }
        });
    }

    pub(super) fn on_rule_overrides_loaded(&mut self, result: Result<Vec<String>, CoreError>) {
        self.rule_overrides_view.busy = false;
        self.dirty = true;
        match result {
            Ok(rules) => {
                let view = &mut self.rule_overrides_view;
                view.cursor = view.cursor.min(rules.len().saturating_sub(1));
                view.rules = rules;
            }
            Err(err) => {
                if self.overlay == Some(Overlay::RuleOverrides) {
                    self.close_overlay();
                }
                self.toast(ToastKind::Error, failure("读取规则覆写失败", &err));
            }
        }
    }

    pub(super) fn on_rule_overrides_edited(
        &mut self,
        cursor: usize,
        result: Result<RuleEdit, CoreError>,
    ) {
        self.rule_overrides_view.busy = false;
        self.dirty = true;
        match result {
            Ok(edit) => {
                let view = &mut self.rule_overrides_view;
                view.cancel_input();
                view.cursor = cursor;
                self.on_rule_overrides_loaded(Ok(edit.rules));
                match edit.applied {
                    Ok(true) => {
                        self.reload_visited();
                        self.toast(ToastKind::Success, "规则覆写已应用".to_owned());
                    }
                    Ok(false) => self.toast(
                        ToastKind::Success,
                        "规则覆写已保存，内核启动时应用".to_owned(),
                    ),
                    Err(err) => self.toast(
                        ToastKind::Error,
                        format!("规则覆写已保存，重载失败：{}", describe(&err)),
                    ),
                }
            }
            Err(CoreError::RuleOverridesChanged) => {
                self.rule_overrides_view.cancel_input();
                self.load_rule_overrides();
                self.toast(
                    ToastKind::Error,
                    "规则覆写已在另一会话中修改，请核对列表后重试".to_owned(),
                );
            }
            Err(CoreError::Invalid(why)) => {
                self.toast(ToastKind::Error, format!("内核不接受规则覆写：{why}"));
            }
            Err(err) => self.toast(ToastKind::Error, failure("保存规则覆写失败", &err)),
        }
    }
}
