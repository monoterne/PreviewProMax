//! Tabs displaying the same document share one ordered edit history in this window.
//! Only extraction needs the worker. Later gestures wait behind it, including Undo.
use super::{Annotations, Drawing, Event, Selection, Tab, Viewer};
use crate::{
    annotations::{Markup, Style},
    i18n::tr,
};
use gpui::{Context, Window};
use std::collections::VecDeque;

pub enum Operation {
    Draw(Drawing),
    Erase(usize, [f32; 2], [f32; 2]),
    Resolve(Selection, Option<Style>),
    Mark(Vec<Markup>, bool),
    Clear,
    Undo,
    Redo,
}

pub(super) struct History {
    pub annotations: Annotations,
    pending: VecDeque<Operation>,
    owner: u64,
}

impl History {
    pub(super) fn new(annotations: Annotations) -> Self {
        Self {
            annotations,
            pending: VecDeque::new(),
            owner: 0,
        }
    }

    pub(super) fn saving(&self) -> bool {
        !self.pending.is_empty()
    }
    pub(super) fn owned_by(&self, id: u64) -> bool {
        self.saving() && self.owner == id
    }
    fn advance(&mut self, tab: &Tab) -> anyhow::Result<Option<&'static str>> {
        let mut message = None;
        while let Some(op) = self.pending.pop_front() {
            match op {
                Operation::Resolve(selection, style) => {
                    self.owner = tab.id;
                    tab.engine.as_ref().unwrap().markup(
                        tab.id,
                        selection.start,
                        selection.end,
                        style.unwrap_or_default(),
                    );
                    self.pending.push_front(op);
                    break;
                }
                Operation::Mark(items, remove) => {
                    if remove {
                        self.annotations.remove(&items)?;
                    } else {
                        self.annotations.mark(items)?;
                    }
                }
                Operation::Draw(d) => {
                    self.annotations.draw(d)?;
                }
                Operation::Erase(n, p, size) => {
                    self.annotations.erase(n, p, size)?;
                }
                Operation::Clear => {
                    self.annotations.remove_all()?;
                }
                Operation::Undo => {
                    if self.annotations.undo()? {
                        message = Some(tr("editUndone"));
                    }
                }
                Operation::Redo => {
                    if self.annotations.redo()? {
                        message = Some(tr("editRedone"));
                    }
                }
            }
        }
        Ok(message)
    }

    pub(super) fn resolved(
        &mut self,
        tab: &Tab,
        items: Vec<Markup>,
    ) -> anyhow::Result<Option<&'static str>> {
        let Some(Operation::Resolve(_, style)) = self.pending.pop_front() else {
            anyhow::bail!("unexpected selection result")
        };
        self.pending
            .push_front(Operation::Mark(items, style.is_none()));
        self.advance(tab)
    }
}

impl Viewer {
    pub fn edits(&self) -> Option<&Annotations> {
        self.histories
            .get(&self.tab().info.as_ref()?.fingerprint)
            .map(|h| &h.annotations)
    }

    pub fn edit(&mut self, operation: Operation, w: &Window, cx: &mut Context<Self>) {
        let tab = &self.tabs[self.active];
        let Some(info) = &tab.info else { return };
        let Some(history) = self.histories.get_mut(&info.fingerprint) else {
            self.message(tr("unableToSaveMarkup"), w, cx);
            return;
        };
        history.pending.push_back(operation);
        if history.pending.len() == 1 {
            let result = history.advance(tab);
            self.edit_result(self.active, result, w, cx);
        }
    }

    pub(super) fn edit_result(
        &mut self,
        index: usize,
        result: anyhow::Result<Option<&'static str>>,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Err(error) => {
                // In particular, do not undo an earlier edit if this selection failed.
                if let Some(history) = self.tabs[index]
                    .info
                    .as_ref()
                    .and_then(|i| self.histories.get_mut(&i.fingerprint))
                {
                    history.pending.clear();
                }
                eprintln!("{error}");
                self.message(tr("unableToSaveMarkup"), w, cx);
            }
            Ok(Some(text)) if index == self.active => self.message(text, w, cx),
            _ => {}
        }
        cx.notify();
    }

    // GPUI destroys windows before polling asynchronous quit handlers. Drain only
    // outstanding writes while their workers and receivers are still alive.
    pub(super) fn finish_writes(&mut self, index: usize) -> anyhow::Result<()> {
        let tab = &self.tabs[index];
        let Some(history) = tab
            .info
            .as_ref()
            .and_then(|i| self.histories.get_mut(&i.fingerprint))
        else {
            return Ok(());
        };
        if history.pending.is_empty() || history.owner != tab.id {
            return Ok(());
        }
        tab.engine.as_ref().unwrap().pause(true);
        let events = tab.events.as_ref().unwrap();
        while !history.pending.is_empty() {
            // The foreground listener can still own the next wakeup, but cannot
            // run during shutdown. A second blocking receiver would miss it.
            let event = match events.try_recv() {
                Ok(event) => event,
                Err(async_channel::TryRecvError::Empty) => {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                    continue;
                }
                Err(async_channel::TryRecvError::Closed) => anyhow::bail!("document worker closed"),
            };
            match event {
                Event::Markup(_, items) => {
                    history.resolved(tab, items)?;
                }
                Event::MarkupFailed(_, error) | Event::Failed(error) => anyhow::bail!("{error}"),
                _ => {}
            }
        }
        Ok(())
    }
}
