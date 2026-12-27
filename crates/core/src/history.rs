//! Undo and redo. A project holds its clips behind `Arc`, so a snapshot of a
//! 5000-clip timeline is a list of pointers, not a copy of the clips.
use crate::model::Project;
use std::collections::VecDeque;

pub const MAX_STEPS: usize = 200;

#[derive(Default)]
pub struct History { undo: VecDeque<Project>, redo: Vec<Project>, group: Option<String> }

impl History {
    /// Remember `before`. Calls with the same `group` in a row (one slider
    /// drag, one bit of typing) become a single step.
    pub fn push(&mut self, before: &Project, group: Option<&str>) {
        if group.is_some() && self.group.as_deref() == group { return; }
        self.group = group.map(str::to_owned);
        self.redo.clear();
        self.undo.push_back(before.clone());
        if self.undo.len() > MAX_STEPS { self.undo.pop_front(); }
    }
    /// The next change starts a new step even if it has the same group.
    pub fn seal(&mut self) { self.group = None; }
    pub fn undo(&mut self, now: &mut Project) -> bool {
        self.group = None;
        let Some(p) = self.undo.pop_back() else { return false };
        self.redo.push(std::mem::replace(now, p));
        true
    }
    pub fn redo(&mut self, now: &mut Project) -> bool {
        self.group = None;
        let Some(p) = self.redo.pop() else { return false };
        self.undo.push_back(std::mem::replace(now, p));
        true
    }
    /// Forget the last remembered state (an operation that turned out to do nothing).
    pub fn drop_last(&mut self) { self.undo.pop_back(); self.group = None; }
    pub fn can_undo(&self) -> bool { !self.undo.is_empty() }
    pub fn can_redo(&self) -> bool { !self.redo.is_empty() }
    pub fn clear(&mut self) { *self = History::default(); }
}
