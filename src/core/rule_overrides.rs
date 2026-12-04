use std::sync::PoisonError;

use crate::api::error::ApiError;

use super::{CoreError, ManagedCore, files::write_private, runtime, settings::CoreSettings};

/// An edit of the prepend list. Positions are zero-based.
#[derive(Debug)]
pub enum RuleChange {
    Add(String),
    Set(usize, String),
    Remove(usize),
    Move(usize, usize),
    Clear,
}

fn rule_line(rule: &str) -> Result<String, CoreError> {
    let rule = rule.trim();
    if rule.is_empty() || rule.contains(['\n', '\r', '\0']) {
        return Err(CoreError::RuleLine);
    }
    Ok(rule.to_owned())
}

impl RuleChange {
    fn apply(self, rules: &mut Vec<String>) -> Result<(), CoreError> {
        let check = |at: usize| {
            (at < rules.len())
                .then_some(at)
                .ok_or_else(|| CoreError::RuleIndex(at.saturating_add(1)))
        };
        match self {
            Self::Add(rule) => {
                let rule = rule_line(&rule)?;
                if !rules.contains(&rule) {
                    rules.push(rule);
                }
            }
            Self::Set(at, rule) => {
                let at = check(at)?;
                rules[at] = rule_line(&rule)?;
            }
            Self::Remove(at) => {
                rules.remove(check(at)?);
            }
            Self::Move(from, to) => {
                let (from, to) = (check(from)?, check(to)?);
                let rule = rules.remove(from);
                rules.insert(to, rule);
            }
            Self::Clear => rules.clear(),
        }
        Ok(())
    }
}

/// A saved rule edit and the running controller's reply, if there was one.
#[derive(Debug)]
pub struct RuleEdit {
    pub rules: Vec<String>,
    pub applied: Result<bool, ApiError>,
}

impl ManagedCore {
    /// Reads the latest committed list, including edits by another process.
    pub async fn rule_overrides(&self) -> Result<Vec<String>, CoreError> {
        let _guard = self.lock_current().await?;
        Ok(self.settings().prepend_rules)
    }

    /// Validates and saves an edit while holding the managed-core writer lock.
    /// An interactive editor supplies the list it was displaying so that a
    /// concurrent edit cannot redirect a positional operation.
    pub async fn edit_rule_overrides(
        &self,
        change: RuleChange,
        expected: Option<&[String]>,
    ) -> Result<RuleEdit, CoreError> {
        let _guard = self.lock_current().await?;
        let previous = self.settings();
        if expected.is_some_and(|rules| rules != previous.prepend_rules) {
            return Err(CoreError::RuleOverridesChanged);
        }
        let mut next = previous.clone();
        change.apply(&mut next.prepend_rules)?;
        let base = self.base_profile(&self.subscriptions()?)?;
        let text = runtime::render(&base, &next, &self.state)
            .map_err(|_| CoreError::UnsupportedProfile)?;
        self.validate_rule_config(&text).await?;
        self.save_rule_config(&previous, &next, &text)?;
        Ok(RuleEdit {
            rules: next.prepend_rules,
            applied: self.reload_if_running().await,
        })
    }

    /// Checks the effective configuration before replacing either live file.
    pub(super) async fn validate_rule_config(&self, text: &str) -> Result<(), CoreError> {
        if let Some(complaint) = self.check_text("rules", text).await? {
            return Err(CoreError::Invalid(complaint));
        }
        Ok(())
    }

    fn save_rule_config(
        &self,
        previous: &CoreSettings,
        next: &CoreSettings,
        text: &str,
    ) -> Result<(), CoreError> {
        let path = self.paths.settings();
        next.save(&path)
            .map_err(|err| CoreError::io("cannot write settings.toml", err))?;
        if let Err(err) = write_private(&self.paths.config(), text) {
            if let Err(restore) = previous.save(&path) {
                self.refresh_settings()?;
                return Err(CoreError::io(
                    "cannot restore settings.toml after a failed config write",
                    std::io::Error::other(format!("{err}; {restore}")),
                ));
            }
            return Err(CoreError::io("cannot write the kernel's config", err));
        }
        *self.settings.lock().unwrap_or_else(PoisonError::into_inner) = next.clone();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::core::testing::{Recorder, answer, core_at, free_port, scratch};

    #[tokio::test]
    async fn a_stale_editor_cannot_remove_a_rule_from_a_new_order() {
        let dir = scratch("rule-overrides-concurrent");
        let runner = Recorder::new(|_| answer(0, ""));
        let port = free_port();
        let editor = core_at(&dir, port, &runner, false);
        let cli = core_at(&dir, port, &runner, false);
        let first = "DOMAIN,first.test,DIRECT";
        let second = "DOMAIN,second.test,DIRECT";
        for rule in [first, second] {
            cli.edit_rule_overrides(RuleChange::Add(rule.to_owned()), None)
                .await
                .unwrap();
        }
        let shown = editor.rule_overrides().await.unwrap();
        cli.edit_rule_overrides(RuleChange::Move(0, 1), None)
            .await
            .unwrap();
        let error = editor
            .edit_rule_overrides(RuleChange::Remove(0), Some(&shown))
            .await
            .unwrap_err();
        assert!(matches!(error, CoreError::RuleOverridesChanged));
        assert_eq!(editor.rule_overrides().await.unwrap(), [second, first]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn a_failed_runtime_write_restores_the_saved_overrides() {
        let dir = scratch("rule-overrides-write-failed");
        let runner = Recorder::new(|_| answer(0, ""));
        let core = core_at(&dir, free_port(), &runner, false);
        let rule = "DOMAIN,first.test,DIRECT";
        core.edit_rule_overrides(RuleChange::Add(rule.to_owned()), None)
            .await
            .unwrap();
        let config = core.paths.config();
        fs::remove_file(&config).unwrap();
        fs::create_dir(&config).unwrap();

        let error = core
            .edit_rule_overrides(RuleChange::Clear, None)
            .await
            .unwrap_err();
        assert!(matches!(error, CoreError::Io { .. }));
        assert_eq!(core.rule_overrides().await.unwrap(), [rule]);
        fs::remove_dir_all(dir).unwrap();
    }
}
