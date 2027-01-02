//! What the server and the app share: the settings, the submitted plans, what became of them, and a
//! record of what agents asked for.
use std::fs::{self, File, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use cmdr_core::{OpKind, Operation, Origin, Plan};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

/// Operations of one plan. More than a person would look through.
pub const MOST_OPERATIONS: usize = 2000;
/// Plans that may wait for the person at the same time.
pub const MOST_WAITING: usize = 10;
const LARGEST_PLAN: u64 = 8 * 1024 * 1024;
const KEEP_PLANS: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// Entries of the record. Older ones are dropped once there are twice as many.
const KEEP_RECORD: usize = 500;

/// What the person allows.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// Off until the person turns it on.
    pub enabled: bool,
    /// The only folder that agents can use.
    pub folder: Option<String>,
    /// Offline mode of the app. What an agent does with a text is out of its control, so it gets none.
    pub offline: bool,
}

/// A plan as an agent submitted it.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Submission {
    pub id: String,
    /// The name the agent gives itself. Anyone can claim any name.
    pub client: String,
    pub summary: String,
    pub time_ms: i64,
    pub operations: Vec<Operation>,
}

impl Submission {
    /// For the engine to check. `folder` comes from the settings of the app, not from the agent.
    /// None if it has operations that agents cannot ask for.
    pub fn plan(&self, folder: &str) -> Option<Plan> {
        let usual = |o: &Operation| !matches!(o.kind, OpKind::Extract | OpKind::Pack);
        let fits = (1..=MOST_OPERATIONS).contains(&self.operations.len());
        (fits && self.operations.iter().all(usual)).then(|| Plan {
            id: self.id.clone(),
            origin: Origin::Mcp,
            command: Some(format!("mcp:{}: {}", self.client, self.summary)),
            scope_roots: vec![folder.into()],
            operations: self.operations.clone(),
            resumes: None,
        })
    }
}

/// What became of a plan.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "state",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum State {
    /// The person has not decided yet. `conflicts` tells which operations would be skipped.
    WaitingForApproval {
        conflicts: Vec<String>,
    },
    /// It breaks a rule, so the person does not get to see it.
    Refused {
        problems: Vec<String>,
    },
    Declined,
    Running,
    Finished {
        done: usize,
        skipped: usize,
        failed: usize,
        /// Operations the person took out of the plan.
        left_out: usize,
    },
    /// The app was closed before the plan had finished.
    Interrupted,
}

impl State {
    pub fn is_final(&self) -> bool {
        !matches!(self, Self::WaitingForApproval { .. } | Self::Running)
    }
}

/// Something an agent asked for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Access {
    pub time_ms: i64,
    pub client: String,
    pub tool: String,
    /// The path or the words.
    pub about: String,
    pub refused: bool,
}

/// The folder `mcp` in the data folder of the app.
#[derive(Clone, Debug)]
pub struct Relay {
    dir: PathBuf,
}

impl Relay {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            dir: data_dir.join("mcp"),
        }
    }

    pub fn settings(&self) -> Settings {
        read(&self.dir.join("settings.json"), 1024 * 1024).unwrap_or_default()
    }

    pub fn set_settings(&self, settings: &Settings) -> io::Result<()> {
        self.make()?;
        write(&self.dir, "settings.json", settings)
    }

    fn plans(&self) -> PathBuf {
        self.dir.join("plans")
    }

    /// Plans hold the names of files, so nobody else may read them.
    fn make(&self) -> io::Result<()> {
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.recursive(true).create(self.plans())
    }

    // ---- the app is there ----

    /// Held by the window that takes care of the plans. None if another one does.
    pub fn attend(&self) -> Option<File> {
        self.make().ok()?;
        let file = self.lock_file().ok()?;
        file.try_lock().ok()?;
        Some(file)
    }

    pub(crate) fn attended(&self) -> bool {
        let Ok(file) = self.lock_file() else {
            return false;
        };
        matches!(file.try_lock_shared(), Err(TryLockError::WouldBlock))
    }

    fn lock_file(&self) -> io::Result<File> {
        File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .read(true)
            .open(self.dir.join("app.lock"))
    }

    // ---- plans ----

    pub fn submit(&self, submission: &Submission) -> io::Result<()> {
        self.make()?;
        write(
            &self.plans(),
            &format!("{}.json", submission.id),
            submission,
        )
    }

    /// The plans that are not over, oldest first, with what is known about them.
    pub fn open(&self) -> Vec<(Submission, Option<State>)> {
        let Ok(items) = fs::read_dir(self.plans()) else {
            return Vec::new();
        };
        let mut found: Vec<_> = items
            .flatten()
            .filter_map(|item| {
                let name = item.file_name().into_string().ok()?;
                let id = name.strip_suffix(".json").filter(|id| is_id(id))?;
                let state = self.state(id);
                if state.as_ref().is_some_and(State::is_final) {
                    return None;
                }
                let submission: Submission = read(&item.path(), LARGEST_PLAN)?;
                (submission.id == id).then_some((submission, state))
            })
            .collect();
        found.sort_by_key(|(submission, _)| submission.time_ms);
        found
    }

    pub fn state(&self, id: &str) -> Option<State> {
        if !is_id(id) {
            return None;
        }
        read(&self.plans().join(format!("{id}.state")), LARGEST_PLAN)
    }

    pub fn set_state(&self, id: &str, state: &State) -> io::Result<()> {
        if !is_id(id) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        write(&self.plans(), &format!("{id}.state"), state)
    }

    pub(crate) fn knows(&self, id: &str) -> bool {
        is_id(id) && self.plans().join(format!("{id}.json")).is_file()
    }

    /// Deletes plans nobody asks about any more.
    pub fn clean(&self) {
        for item in fs::read_dir(self.plans()).into_iter().flatten().flatten() {
            let age = item
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|then| SystemTime::now().duration_since(then).ok());
            let name = item.file_name();
            let ours = name
                .to_str()
                .and_then(|n| n.split('.').next())
                .is_some_and(is_id);
            if ours && age.is_some_and(|age| age > KEEP_PLANS) {
                fs::remove_file(item.path()).ok();
            }
        }
    }

    // ---- the record ----

    pub(crate) fn note(&self, access: &Access) -> io::Result<()> {
        self.make()?;
        let path = self.dir.join("record.jsonl");
        let mut line = serde_json::to_string(access)?;
        line.push('\n');
        let mut file = File::options().create(true).append(true).open(&path)?;
        file.write_all(line.as_bytes())?;
        drop(file);
        let text = fs::read_to_string(&path)?;
        let lines: Vec<_> = text.lines().collect();
        if lines.len() > 2 * KEEP_RECORD {
            let draft = self.dir.join(format!("record.{}.new", std::process::id()));
            fs::write(&draft, lines[lines.len() - KEEP_RECORD..].join("\n") + "\n")?;
            fs::rename(draft, path)?;
        }
        Ok(())
    }

    /// Newest first.
    pub fn record(&self) -> Vec<Access> {
        let text = fs::read_to_string(self.dir.join("record.jsonl")).unwrap_or_default();
        text.lines()
            .rev()
            .filter_map(|line| serde_json::from_str(line).ok())
            .take(KEEP_RECORD)
            .collect()
    }
}

/// An id becomes part of a file name, so it must not be a path.
fn is_id(text: &str) -> bool {
    uuid::Uuid::try_parse(text).is_ok_and(|id| id.to_string() == text)
}

fn read<T: DeserializeOwned>(path: &Path, largest: u64) -> Option<T> {
    if fs::metadata(path).ok()?.len() > largest {
        return None;
    }
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

/// Through a second file, so that the other process never sees half of it.
fn write<T: Serialize>(dir: &Path, name: &str, value: &T) -> io::Result<()> {
    let draft = dir.join(format!("{name}.{}.new", std::process::id()));
    fs::write(&draft, serde_json::to_vec_pretty(value)?)?;
    fs::rename(draft, dir.join(name))
}
