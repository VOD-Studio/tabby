use std::{num::NonZeroUsize, path::Path};

use clap::Subcommand;
use serde_json::{Value, json};

use crate::{
    config::Config,
    core::{CoreError, RuleChange},
};

use super::{Error, Result, managed_core, saved_result};

#[derive(Debug, Subcommand)]
pub enum Rules {
    /// 按匹配顺序列出控制器的规则
    List,
    /// 管理托管内核的前置规则，序号从 1 开始
    #[command(subcommand)]
    Override(Override),
}

#[derive(Debug, Subcommand)]
pub enum Override {
    /// 列出前置规则
    List,
    /// 在前置规则末尾添加一条规则
    Add { rule: String },
    /// 修改指定序号的规则
    Set { index: NonZeroUsize, rule: String },
    /// 删除指定序号的规则
    Remove { index: NonZeroUsize },
    /// 将规则移到指定序号
    Move {
        from: NonZeroUsize,
        to: NonZeroUsize,
    },
    /// 清空前置规则
    Clear,
}

impl Override {
    pub(super) async fn run(self, file: &Config, data: Option<&Path>) -> Result<Value> {
        let core = managed_core(file, data)?;
        let change = match self {
            Self::List => return Ok(json!(core.rule_overrides().await?)),
            Self::Add { rule } => RuleChange::Add(rule),
            Self::Set { index, rule } => RuleChange::Set(index.get() - 1, rule),
            Self::Remove { index } => RuleChange::Remove(index.get() - 1),
            Self::Move { from, to } => RuleChange::Move(from.get() - 1, to.get() - 1),
            Self::Clear => RuleChange::Clear,
        };
        let edit = core
            .edit_rule_overrides(change, None)
            .await
            .map_err(|err| match err {
                CoreError::Invalid(why) => {
                    Error::new("INVALID_CORE_CONFIG", format!("内核不接受规则覆写：{why}"))
                }
                err => err.into(),
            })?;
        saved_result(edit.applied, json!({ "rules": edit.rules }))
    }
}
