//! The local apply engine.
//!
//! Every change Slipstra makes to a computer goes through [`Engine`]:
//!
//! 1. **Plan**: compare the desired items with what Slipstra last applied here, and describe
//!    each step as a dry run.
//! 2. **Snapshot**: before a step runs, its [`Applier`] captures the current state.
//! 3. **Apply**: steps run in order. If one fails, the steps already done are restored in
//!    reverse order and nothing is left half-applied.
//! 4. **Timeline**: each run is saved with its snapshots, so it can be undone later.
//!
//! The engine only removes things Slipstra itself applied: the "current" side of a plan is
//! the applied state the engine keeps, never a full scan of the machine.

pub mod appliers;
pub mod paths;
pub mod shell;
pub mod timeline;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use slipstra_core::layers::{effective, DeviceContext};
use slipstra_core::plan::{diff, Action};
use slipstra_core::Item;

pub use timeline::{Entry, EntryKind, Outcome, StepRecord, Timeline};

#[derive(Debug, thiserror::Error)]
pub enum ApplyError {
    #[error("{0}")]
    Failed(String),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("no Timeline entry {0}")]
    NotFound(String),
    #[error("{0}")]
    NotUndoable(String),
}

pub type Result<T> = std::result::Result<T, ApplyError>;

pub fn failed(msg: impl Into<String>) -> ApplyError {
    ApplyError::Failed(msg.into())
}

/// Knows how to read, change and restore one kind of item on this computer.
pub trait Applier: Send + Sync {
    /// Short name, shown in the Timeline.
    fn name(&self) -> &'static str;
    /// Whether this applier owns `item`.
    fn handles(&self, item: &Item) -> bool;
    /// One line for the dry run, e.g. `install Visual Studio Code (winget)`.
    fn describe(&self, action: &Action, item: &Item) -> String;
    /// Return why the step can't run here, if it can't (wrong OS, needs admin, ...).
    fn check(&self, _action: &Action, _item: &Item) -> std::result::Result<(), String> {
        Ok(())
    }
    /// Capture the state this step would change. Opaque to the engine; passed to `restore`.
    fn capture(&self, item: &Item) -> Result<Value>;
    /// Make `item` present with its value (add or update).
    fn apply(&self, item: &Item) -> Result<()>;
    /// Take away what `apply` added.
    fn remove(&self, item: &Item) -> Result<()>;
    /// Put back the state `capture` saw.
    fn restore(&self, item: &Item, before: &Value) -> Result<()>;
    /// Whether adding `item` here would change nothing because this computer has it
    /// already (an app installed by hand, not by its package manager). Such an item is
    /// recorded as applied without a step, so nothing runs and the Timeline stays quiet.
    fn already_here(&self, _item: &Item) -> bool {
        false
    }
    /// Whether `item`, recorded as applied here, is verifiably missing from this computer
    /// now (a system restore, a reinstall, or removed by hand). Only `true` when the applier
    /// looked and is sure; "can't tell" is `false`.
    fn gone(&self, _item: &Item) -> bool {
        false
    }
}

/// One line of a dry run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedStep {
    pub item_id: String,
    pub action: Action,
    pub description: String,
    /// Set when the step will be skipped, with the reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip: Option<String>,
}

pub struct Engine {
    appliers: Vec<Box<dyn Applier>>,
    timeline: Timeline,
}

impl Engine {
    pub fn new(appliers: Vec<Box<dyn Applier>>, timeline: Timeline) -> Self {
        Self { appliers, timeline }
    }

    pub fn timeline(&self) -> &Timeline {
        &self.timeline
    }

    /// Swap in new appliers, e.g. after the app catalog changed.
    pub fn set_appliers(&mut self, appliers: Vec<Box<dyn Applier>>) {
        self.appliers = appliers;
    }

    fn applier_for(&self, item: &Item) -> Option<&dyn Applier> {
        self.appliers
            .iter()
            .find(|a| a.handles(item))
            .map(|a| a.as_ref())
    }

    /// The steps that would turn what Slipstra applied here into `desired`, with each step's
    /// item (desired for add/update, last applied for remove).
    fn steps(&self, desired: &[Item], ctx: &DeviceContext) -> Result<Vec<(Action, Item)>> {
        let want: Vec<&Item> = effective(desired, ctx);
        let applied = self.timeline.applied()?;
        let have: Vec<&Item> = applied.iter().collect();
        let by_id =
            |list: &[&Item], id: &str| list.iter().find(|i| i.id == id).map(|i| (*i).clone());
        Ok(diff(&want, &have)
            .steps
            .into_iter()
            .filter_map(|s| {
                let item = match s.action {
                    Action::Remove => by_id(&have, &s.item_id),
                    _ => by_id(&want, &s.item_id),
                }?;
                Some((s.action, item))
            })
            .collect())
    }

    fn plan_step(&self, action: &Action, item: &Item) -> PlannedStep {
        let (description, skip) = match self.applier_for(item) {
            Some(a) => (a.describe(action, item), a.check(action, item).err()),
            None => (
                format!("{} {}", verb(action), item.id),
                Some("Slipstra can't apply this kind of item yet".into()),
            ),
        };
        PlannedStep {
            item_id: item.id.clone(),
            action: action.clone(),
            description,
            skip,
        }
    }

    /// Record items that describe what's on this computer already (the person just chose to
    /// sync them from here) as applied, without running steps or adding a Timeline entry.
    /// Each id takes its effective version in `desired`; an id that isn't effective here any
    /// more drops out of the applied state and the computer is left as it is.
    pub fn adopt(&self, desired: &[Item], ctx: &DeviceContext, ids: &[String]) -> Result<()> {
        let want = effective(desired, ctx);
        let mut applied: BTreeMap<String, Item> = self
            .timeline
            .applied()?
            .into_iter()
            .map(|i| (i.id.clone(), i))
            .collect();
        for id in ids {
            match want.iter().find(|i| i.id == *id) {
                Some(i) => applied.insert(id.clone(), (*i).clone()),
                None => applied.remove(id),
            };
        }
        self.timeline.set_applied(applied.into_values().collect())
    }

    /// Look on the system for what Slipstra recorded as applied here, and forget the items
    /// that are gone, so the next plan offers them again instead of trusting the record.
    /// Returns the items forgotten. Nothing is installed or changed on the computer.
    pub fn forget_missing(&self) -> Result<Vec<Item>> {
        let applied = self.timeline.applied()?;
        let (gone, kept): (Vec<Item>, Vec<Item>) = applied
            .into_iter()
            .partition(|i| self.applier_for(i).is_some_and(|a| a.gone(i)));
        if !gone.is_empty() {
            self.timeline.set_applied(kept)?;
        }
        Ok(gone)
    }

    /// Dry run: what `apply` would do, without changing anything.
    pub fn plan(&self, desired: &[Item], ctx: &DeviceContext) -> Result<Vec<PlannedStep>> {
        Ok(self
            .steps(desired, ctx)?
            .iter()
            .filter(|(action, item)| !self.already_here(action, item))
            .map(|(action, item)| self.plan_step(action, item))
            .collect())
    }

    /// Whether this step adds something the computer has already.
    fn already_here(&self, action: &Action, item: &Item) -> bool {
        *action == Action::Add && self.applier_for(item).is_some_and(|a| a.already_here(item))
    }

    /// Apply `desired` to this computer. All-or-nothing: on the first failure every step
    /// already done is restored and the entry is saved as rolled back.
    pub fn apply(&self, desired: &[Item], ctx: &DeviceContext, source: &str) -> Result<Entry> {
        self.apply_with(desired, ctx, source, &ApplyOptions::default())
    }

    /// Apply with options: see [`ApplyOptions`].
    pub fn apply_with(
        &self,
        desired: &[Item],
        ctx: &DeviceContext,
        source: &str,
        opts: &ApplyOptions,
    ) -> Result<Entry> {
        let steps = self.steps(desired, ctx)?;
        let mut applied: BTreeMap<String, Item> = self
            .timeline
            .applied()?
            .into_iter()
            .map(|i| (i.id.clone(), i))
            .collect();
        let applied_before: Vec<Item> = applied.values().cloned().collect();
        let mut records: Vec<StepRecord> = Vec::new();
        let mut error = None;
        // Things this computer has already are recorded as applied, with no step.
        let (here, steps): (Vec<_>, Vec<_>) = steps
            .into_iter()
            .partition(|(action, item)| self.already_here(action, item));
        let total = steps.len();
        for (_, item) in here {
            applied.insert(item.id.clone(), item);
        }

        for (n, (action, item)) in steps.into_iter().enumerate() {
            if let Some(progress) = &opts.progress {
                progress(n, total, &self.plan_step(&action, &item).description);
            }
            if error.is_some() {
                records.push(StepRecord {
                    description: self.plan_step(&action, &item).description,
                    item,
                    action,
                    applier: None,
                    before: Value::Null,
                    outcome: Outcome::NotRun,
                });
                continue;
            }
            let planned = self.plan_step(&action, &item);
            let mut record = StepRecord {
                item: item.clone(),
                action: action.clone(),
                description: planned.description,
                applier: None,
                before: Value::Null,
                outcome: Outcome::Done,
            };
            let applier = match self.applier_for(&item) {
                Some(a) if planned.skip.is_none() => a,
                // Skipped steps change nothing. The item stays out of the applied state, so a
                // later run picks it up once it's supported here.
                _ => {
                    record.outcome = Outcome::Skipped {
                        reason: planned
                            .skip
                            .unwrap_or_else(|| "Slipstra can't apply this kind of item yet".into()),
                    };
                    records.push(record);
                    continue;
                }
            };
            record.applier = Some(applier.name().to_string());
            let mut captured = false;
            let result = applier.capture(&item).and_then(|before| {
                record.before = before;
                captured = true;
                match action {
                    Action::Add | Action::Update => applier.apply(&item),
                    Action::Remove => applier.remove(&item),
                }
            });
            match result {
                Ok(()) => {
                    match action {
                        Action::Remove => applied.remove(&item.id),
                        _ => applied.insert(item.id.clone(), item.clone()),
                    };
                    records.push(record);
                }
                Err(e) if opts.keep_going => {
                    // Put this one step back and carry on; it stays out of the applied
                    // state, so a later run tries it again.
                    let mut message = e.to_string();
                    let put_back = if captured {
                        applier.restore(&item, &record.before)
                    } else {
                        Ok(())
                    };
                    if let Err(r) = put_back {
                        message = format!("{message} (and putting it back failed: {r})");
                    }
                    record.outcome = Outcome::Failed { error: message };
                    records.push(record);
                }
                Err(e) => {
                    record.outcome = Outcome::Failed {
                        error: e.to_string(),
                    };
                    records.push(record);
                    error = Some(e.to_string());
                }
            }
        }
        if let Some(progress) = &opts.progress {
            progress(total, total, "");
        }

        if records
            .iter()
            .all(|r| matches!(r.outcome, Outcome::Skipped { .. }))
        {
            // Nothing changed (nothing to do, or nothing that can happen here, which sync tries
            // again every time): return an entry for the caller but keep it out of the Timeline.
            // Things found here already still count as applied.
            if applied.len() != applied_before.len() {
                self.timeline.set_applied(applied.into_values().collect())?;
            }
            return Ok(Entry::new(
                0,
                EntryKind::Applied,
                source,
                records,
                applied_before,
                None,
            ));
        }
        let kind = match &error {
            None => EntryKind::Applied,
            Some(e) => {
                self.restore_all(&mut records);
                applied = applied_before
                    .iter()
                    .map(|i| (i.id.clone(), i.clone()))
                    .collect();
                EntryKind::RolledBack { error: e.clone() }
            }
        };
        let entry = Entry::new(
            self.timeline.next_at()?,
            kind,
            source,
            records,
            applied_before,
            None,
        );
        self.timeline
            .record(&entry, applied.into_values().collect())?;
        Ok(entry)
    }

    /// Do one change that isn't part of the synced profile, like updating an app: snapshot,
    /// apply, and on failure put it back. It's recorded in the Timeline like any other change,
    /// so it can be undone, but it leaves the applied state alone.
    pub fn run_once(&self, item: &Item, source: &str) -> Result<Entry> {
        let applied_before = self.timeline.applied()?;
        let planned = self.plan_step(&Action::Update, item);
        if let Some(reason) = planned.skip {
            return Err(failed(reason));
        }
        let applier = self
            .applier_for(item)
            .ok_or_else(|| failed("Slipstra can't do this here"))?;
        let mut record = StepRecord {
            item: item.clone(),
            action: Action::Update,
            description: planned.description,
            applier: Some(applier.name().to_string()),
            before: Value::Null,
            outcome: Outcome::Done,
        };
        record.before = applier.capture(item)?;
        let kind = match applier.apply(item) {
            Ok(()) => EntryKind::Applied,
            Err(e) => {
                let mut error = e.to_string();
                record.outcome = match applier.restore(item, &record.before) {
                    Ok(()) => Outcome::Restored,
                    Err(r) => {
                        error = format!("{error} (and putting it back failed: {r})");
                        Outcome::RestoreFailed {
                            error: r.to_string(),
                        }
                    }
                };
                EntryKind::RolledBack { error }
            }
        };
        let entry = Entry::new(
            self.timeline.next_at()?,
            kind,
            source,
            vec![record],
            applied_before.clone(),
            None,
        );
        self.timeline.record(&entry, applied_before)?;
        Ok(entry)
    }

    /// Restore every `Done` step in reverse order, marking each as restored.
    fn restore_all(&self, records: &mut [StepRecord]) -> Vec<String> {
        let mut problems = Vec::new();
        for r in records.iter_mut().rev() {
            if r.outcome != Outcome::Done {
                continue;
            }
            let Some(applier) = self.applier_for(&r.item) else {
                continue;
            };
            match applier.restore(&r.item, &r.before) {
                Ok(()) => r.outcome = Outcome::Restored,
                Err(e) => {
                    problems.push(format!("{}: {e}", r.item.id));
                    r.outcome = Outcome::RestoreFailed {
                        error: e.to_string(),
                    };
                }
            }
        }
        problems
    }

    /// Undo an applied Timeline entry: restore its snapshots in reverse order and put the
    /// applied state back to what it was before that entry. Only the newest applied entry
    /// that hasn't been undone can be undone, so snapshots are never restored out of order.
    pub fn undo(&self, entry_id: &str) -> Result<Entry> {
        let target = self.timeline.get(entry_id)?;
        if target.kind != EntryKind::Applied {
            return Err(ApplyError::NotUndoable(
                "only applied changes can be undone".into(),
            ));
        }
        if target.undone_by.is_some() {
            return Err(ApplyError::NotUndoable("already undone".into()));
        }
        if let Some(newer) = self.timeline.latest_undoable()? {
            if newer.id != target.id {
                return Err(ApplyError::NotUndoable(format!(
                    "undo the newer change from {} first",
                    newer.source
                )));
            }
        }
        let mut records = target.steps.clone();
        let problems = self.restore_all(&mut records);
        let kind = if problems.is_empty() {
            EntryKind::Undo
        } else {
            EntryKind::UndoIncomplete {
                error: problems.join("; "),
            }
        };
        let current = self.timeline.applied()?;
        let entry = Entry::new(
            self.timeline.next_at()?,
            kind,
            "undo",
            records,
            current,
            Some(target.id.clone()),
        );
        self.timeline
            .record_undo(&entry, &target, target.applied_before.clone())?;
        Ok(entry)
    }
}

/// How [`Engine::apply_with`] runs.
#[derive(Default)]
pub struct ApplyOptions<'a> {
    /// Carry on past a failed step instead of rolling everything back: the failed step is
    /// put back on its own and recorded as failed. Used by Move, where one app that won't
    /// install shouldn't undo the rest of the new computer's setup.
    pub keep_going: bool,
    /// Called before each step with (steps done, total, what's next), and once at the end.
    #[allow(clippy::type_complexity)]
    pub progress: Option<&'a (dyn Fn(usize, usize, &str) + Sync)>,
}

pub fn verb(action: &Action) -> &'static str {
    match action {
        Action::Add => "add",
        Action::Update => "update",
        Action::Remove => "remove",
    }
}

/// Where downloaded file chunks are kept.
pub fn chunk_dir(data_dir: &std::path::Path) -> std::path::PathBuf {
    data_dir.join("blobs").join("file")
}

/// The engine for this computer: built-in appliers running real commands, the catalog in
/// use (built in, plus the generated one when there's a verified copy), and the Timeline in
/// `data_dir`.
pub fn open_local(data_dir: &std::path::Path) -> Result<(Engine, DeviceContext)> {
    let os = slipstra_core::Os::current();
    let ctx = DeviceContext {
        device_id: paths::device_id(data_dir)?,
        os,
    };
    Ok((
        Engine::new(local_appliers(os, data_dir), Timeline::open(data_dir)?),
        ctx,
    ))
}

/// The appliers for this computer with the catalog in use now.
pub fn local_appliers(os: slipstra_core::Os, data_dir: &std::path::Path) -> Vec<Box<dyn Applier>> {
    appliers::builtin(
        os,
        std::sync::Arc::new(shell::System),
        slipstra_catalog::current(),
        data_dir,
    )
}

#[cfg(test)]
mod tests;
