use esotereel_lib::plugin::PluginLoader;
use esotereel_lib::project::Project;
use esotereel_lib::project::command::CommandHistory;
use esotereel_lib::project::ids::TimelineId;

use crate::project::commands::{
    HistoryDirection, execute_command, execute_command_undo, history_entry_applicable,
};

#[derive(Debug)]
pub struct HistoryStack {
    undo_stack: Vec<CommandHistory>,
    redo_stack: Vec<CommandHistory>,
    max_size: usize,
}

impl Default for HistoryStack {
    fn default() -> Self {
        Self::new(100)
    }
}

impl HistoryStack {
    pub fn new(max_size: usize) -> Self {
        Self {
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            max_size,
        }
    }

    pub fn push(&mut self, command: CommandHistory) {
        // 新しいコマンドがプッシュされたらredoスタックをクリア
        self.redo_stack.clear();

        // 最大サイズを超える場合は古いコマンドを削除
        if self.undo_stack.len() >= self.max_size {
            self.undo_stack.remove(0);
        }

        self.undo_stack.push(command);
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn undo(&mut self) -> Option<CommandHistory> {
        if let Some(command) = self.undo_stack.pop() {
            self.redo_stack.push(command.clone());
            Some(command)
        } else {
            None
        }
    }

    pub fn redo(&mut self) -> Option<CommandHistory> {
        if let Some(command) = self.redo_stack.pop() {
            self.undo_stack.push(command.clone());
            Some(command)
        } else {
            None
        }
    }

    pub fn clear(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    pub fn undo_count(&self) -> usize {
        self.undo_stack.len()
    }

    pub fn redo_count(&self) -> usize {
        self.redo_stack.len()
    }

    /// 直前の undo 候補コマンドを返す（能力ベースのメディアパス解決用）。
    pub fn last_undo(&self) -> Option<&CommandHistory> {
        self.undo_stack.last()
    }

    /// 直前の redo 候補コマンドを返す（能力ベースのメディアパス解決用）。
    pub fn last_redo(&self) -> Option<&CommandHistory> {
        self.redo_stack.last()
    }
}

pub fn execute_command_with_history(
    project: &mut Project,
    timeline_id: TimelineId,
    mut command: CommandHistory,
    history: &mut HistoryStack,
    loader: &PluginLoader,
) -> anyhow::Result<()> {
    // コマンドを実行
    execute_command(project, timeline_id, &mut command, loader)?;

    // 履歴に追加
    history.push(command);

    Ok(())
}

/// 自接続の直近操作を1件 undo
/// 他接続変更済みエントリは捨てて次候補へ（`history_entry_applicable`、相手の作業を上書きしないため）。
/// 照合通過後の適用失敗も捨てる（残すと以後の undo が永久に塞がるため）
/// 適用できた時点で1件だけ戻して終了
pub fn undo_command(
    project: &mut Project,
    timeline_id: TimelineId,
    history: &mut HistoryStack,
    loader: &PluginLoader,
) -> anyhow::Result<()> {
    while let Some(command) = history.undo_stack.pop() {
        if !history_entry_applicable(
            project,
            timeline_id,
            &command,
            HistoryDirection::Undo,
            loader,
        ) {
            log::info!("undo: skipping stale history entry: {command:?}");
            continue;
        }
        match execute_command_undo(project, timeline_id, command.clone(), loader) {
            Ok(()) => {
                history.redo_stack.push(command);
                return Ok(());
            }
            Err(e) => {
                log::warn!("undo: dropping inapplicable history entry {command:?}: {e:#}");
            }
        }
    }
    Ok(())
}

/// 自分の接続の直近の undo を1件やり直します。競合時の扱いは
/// `undo_command` と同じです。
pub fn redo_command(
    project: &mut Project,
    timeline_id: TimelineId,
    history: &mut HistoryStack,
    loader: &PluginLoader,
) -> anyhow::Result<()> {
    while let Some(mut command) = history.redo_stack.pop() {
        if !history_entry_applicable(
            project,
            timeline_id,
            &command,
            HistoryDirection::Redo,
            loader,
        ) {
            log::info!("redo: skipping stale history entry: {command:?}");
            continue;
        }
        match execute_command(project, timeline_id, &mut command, loader) {
            Ok(()) => {
                history.undo_stack.push(command);
                return Ok(());
            }
            Err(e) => {
                log::warn!("redo: dropping inapplicable history entry {command:?}: {e:#}");
            }
        }
    }
    Ok(())
}
