//! Plan validation. Everything here is enforced in code and none of it is configurable.
use crate::fsops;
use crate::paths::{self, key, same, strictly_within, within};
use crate::types::*;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

const HIGH_RISK_OPS: usize = 100;

/// One operation after validation, with links and `..` resolved.
#[derive(Clone, Debug, Default)]
pub struct Planned {
    pub source: Option<PathBuf>,
    pub target: Option<PathBuf>,
    /// Where the source's content lives before the plan starts. Differs from `source` when an
    /// earlier operation in the same plan puts it there.
    pub backing: Option<PathBuf>,
    pub conflict: Option<Issue>,
}

pub struct Analysis {
    pub report: PlanReport,
    /// Same order as the plan's operations. Only meaningful without violations.
    pub ops: Vec<Planned>,
}

/// Resolves the folder part only; the last component is what the operation acts on.
pub fn resolve_target(path: &Path) -> Result<PathBuf, String> {
    resolve_target_with(path, paths::resolve_all)
}

fn resolve_target_with(
    path: &Path,
    resolve_dir: impl FnOnce(&Path) -> Result<PathBuf, String>,
) -> Result<PathBuf, String> {
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => Ok(resolve_dir(parent)?.join(name)),
        _ => Ok(path.to_path_buf()),
    }
}

/// Like [`resolve_target`], but an existing non-link gets its real on-disk name, so that aliases such
/// as the 8.3 name `GIT~1` cannot hide what is being touched.
pub fn resolve_source(path: &Path) -> Result<PathBuf, String> {
    let located = resolve_target(path)?;
    if fsops::occupied(&located) && !paths::is_link(&located) {
        return paths::canonicalize(&located).map_err(|e| format!("{}: {e}", located.display()));
    }
    Ok(located)
}

/// True if source and target are the same item and only the letter case differs.
pub fn is_case_only_rename(source: &Path, target: &Path) -> bool {
    let (Some(a), Some(b)) = (source.file_name(), target.file_name()) else {
        return false;
    };
    if a == b || a.to_string_lossy().to_lowercase() != b.to_string_lossy().to_lowercase() {
        return false;
    }
    if !source
        .parent()
        .zip(target.parent())
        .is_some_and(|(x, y)| same(x, y))
    {
        return false;
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::MetadataExt;
        let id = |p: &Path| {
            std::fs::symlink_metadata(p)
                .map(|m| (m.dev(), m.ino()))
                .ok()
        };
        id(source).is_some() && id(source) == id(target)
    }
    #[cfg(not(target_os = "macos"))]
    {
        cfg!(windows)
    }
}

fn system_dirs() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        let var = |name: &str| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        };
        let mut dirs: Vec<PathBuf> = [
            "SystemRoot",
            "ProgramFiles",
            "ProgramFiles(x86)",
            "ProgramW6432",
            "ProgramData",
        ]
        .into_iter()
        .filter_map(var)
        .collect();
        // The environment can be altered or incomplete; the usual locations are always protected.
        let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        for name in [
            "Windows",
            "Program Files",
            "Program Files (x86)",
            "ProgramData",
        ] {
            dirs.push(PathBuf::from(format!("{drive}\\{name}")));
        }
        dirs
    }
    #[cfg(unix)]
    {
        [
            "/etc",
            "/usr",
            "/bin",
            "/sbin",
            "/lib",
            "/lib64",
            "/var",
            "/System",
            "/Library",
            "/boot",
            "/dev",
            "/proc",
            "/sys",
            "/private/etc",
            "/private/var",
        ]
        .into_iter()
        .map(PathBuf::from)
        .collect()
    }
}

/// Whether the fixed blocklist covers a path, by its name. Such items are not shown to a model.
pub fn is_protected(path: &Path) -> bool {
    blocked_name(path).is_some()
}

/// Why a path is on the fixed blocklist, looking at names only.
fn blocked_name(path: &Path) -> Option<String> {
    for component in path.components() {
        let std::path::Component::Normal(raw) = component else {
            continue;
        };
        let name = raw.to_string_lossy().to_lowercase();
        let blocked = matches!(name.as_str(), ".ssh" | ".aws" | ".gnupg" | ".git" | ".env")
            || [".env.", "id_rsa", "id_ed25519"]
                .iter()
                .any(|p| name.starts_with(p))
            || [".pem", ".key", ".pfx", ".p12", ".kdbx"]
                .iter()
                .any(|s| name.ends_with(s));
        if blocked {
            return Some(raw.to_string_lossy().into_owned());
        }
    }
    let last = path.file_name()?.to_string_lossy().into_owned();
    // Browser credential stores are files; a folder called "Cookies" may hold recipes.
    let store = matches!(
        last.to_lowercase().as_str(),
        "login data" | "login data-journal" | "cookies" | "cookies-journal"
    );
    (store && !std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())).then_some(last)
}

struct Context {
    home: Option<PathBuf>,
    system: Vec<PathBuf>,
}

impl Context {
    fn new() -> Self {
        let real = |p: PathBuf| paths::canonicalize(&p).unwrap_or(p);
        Self {
            home: std::env::home_dir().filter(|h| h.is_absolute()).map(real),
            system: system_dirs().into_iter().map(real).collect(),
        }
    }

    /// The home folder or one of its parents.
    fn holds_home(&self, path: &Path) -> bool {
        self.home.as_ref().is_some_and(|home| within(home, path))
    }

    fn in_system_dir(&self, path: &Path) -> bool {
        self.system.iter().any(|dir| within(path, dir))
    }

    fn scope_root(&self, raw: &str) -> Result<PathBuf, String> {
        let forbidden =
            || format!("scope may not be a drive root, the home folder or a system folder: {raw}");
        if Path::new(raw).is_absolute() && Path::new(raw).parent().is_none() {
            return Err(forbidden());
        }
        // Unlike an operation path, a scope folder may be written with a trailing separator.
        if let Some((_, message)) =
            paths::syntax_problem(raw.trim_end_matches(std::path::is_separator))
        {
            return Err(message);
        }
        let root = paths::canonicalize(Path::new(raw)).map_err(|e| format!("{raw}: {e}"))?;
        if !root.is_dir() {
            return Err(format!("scope is not a folder: {raw}"));
        }
        if root.parent().is_none() || self.holds_home(&root) || self.in_system_dir(&root) {
            return Err(forbidden());
        }
        Ok(root)
    }
}

/// Virtual view of the filesystem while the plan is replayed, so that chains such as
/// "a -> tmp, b -> a, tmp -> b" are not reported as conflicts.
#[derive(Default)]
struct Overlay {
    effects: HashMap<PathBuf, Vec<(usize, Effect)>>,
}

enum Effect {
    Removed,
    NewDir,
    ContentOf(PathBuf),
}

enum Found {
    Missing,
    NewDir,
    Real(PathBuf),
}

impl Overlay {
    fn add(&mut self, index: usize, path: &Path, effect: Effect) {
        self.effects
            .entry(key(path))
            .or_default()
            .push((index, effect));
    }

    fn find(&self, path: &Path) -> Found {
        let mut path = path.to_path_buf();
        let mut before = usize::MAX;
        loop {
            // The latest operation that touched the path or one of its parents decides.
            let mut latest: Option<(usize, &Effect, &Path)> = None;
            if !self.effects.is_empty() {
                for ancestor in path.ancestors() {
                    let effects = self.effects.get(&key(ancestor));
                    let hit = effects.and_then(|list| list.iter().rev().find(|(i, _)| *i < before));
                    if let Some((i, effect)) = hit
                        && latest.is_none_or(|(best, ..)| *i > best)
                    {
                        latest = Some((*i, effect, ancestor));
                    }
                }
            }
            match latest {
                None if fsops::occupied(&path) => return Found::Real(path),
                None | Some((_, Effect::Removed, _)) => return Found::Missing,
                Some((_, Effect::NewDir, at)) => {
                    return if at == path {
                        Found::NewDir
                    } else {
                        Found::Missing
                    };
                }
                Some((i, Effect::ContentOf(origin), at)) => {
                    let rest = path.strip_prefix(at).unwrap_or(Path::new("")).to_path_buf();
                    path = if rest.as_os_str().is_empty() {
                        origin.clone()
                    } else {
                        origin.join(rest)
                    };
                    before = i;
                }
            }
        }
    }

    fn exists(&self, path: &Path) -> bool {
        !matches!(self.find(path), Found::Missing)
    }
}

pub fn analyze(plan: &Plan) -> Analysis {
    let ctx = Context::new();
    let mut violations = Vec::new();
    let restricted = plan.origin != Origin::User;
    let mut scopes = Vec::new();
    if restricted {
        if plan.scope_roots.is_empty() {
            violations.push(issue(
                None,
                "bad_scope",
                "the plan names no scope folder".into(),
            ));
        }
        for raw in &plan.scope_roots {
            match ctx.scope_root(raw) {
                Ok(root) => scopes.push(root),
                Err(message) => violations.push(issue(None, "bad_scope", message)),
            }
        }
    }

    let mut dirs: HashMap<PathBuf, Result<PathBuf, String>> = HashMap::new();
    let mut ops: Vec<Planned> = Vec::with_capacity(plan.operations.len());
    for op in &plan.operations {
        let mut check = OpCheck {
            ctx: &ctx,
            scopes: restricted.then_some(&scopes),
            op,
            violations: &mut violations,
        };
        let mut planned = Planned::default();
        if op.kind != OpKind::Mkdir {
            planned.source = check.path(op.source.as_deref(), true, &mut dirs);
        }
        if op.kind != OpKind::Trash {
            planned.target = check.path(op.target.as_deref(), false, &mut dirs);
        }
        let archive = matches!(op.kind, OpKind::Extract | OpKind::Pack);
        if archive {
            check.items();
        }
        check.pair(&planned);
        ops.push(planned);
    }

    if violations.is_empty() {
        find_conflicts(plan, &mut ops);
        keep_unreplaced(plan, &mut ops);
    }
    let reasons = risk_reasons(plan, &ops);
    let report = PlanReport {
        risk: match (plan.operations.is_empty(), reasons.is_empty()) {
            (true, _) => Risk::Low,
            (_, true) => Risk::Medium,
            (_, false) => Risk::High,
        },
        reasons,
        violations,
        conflicts: ops.iter().filter_map(|p| p.conflict.clone()).collect(),
        counts: count(plan),
    };
    Analysis { report, ops }
}

fn issue(op: Option<&Operation>, code: &str, message: String) -> Issue {
    Issue {
        op_id: op.map(|o| o.id.clone()),
        code: code.into(),
        message,
    }
}

struct OpCheck<'a> {
    ctx: &'a Context,
    /// None for the user's own operations.
    scopes: Option<&'a Vec<PathBuf>>,
    op: &'a Operation,
    violations: &'a mut Vec<Issue>,
}

impl OpCheck<'_> {
    fn reject(&mut self, code: &str, message: String) {
        self.violations.push(issue(Some(self.op), code, message));
    }

    fn path(
        &mut self,
        raw: Option<&str>,
        is_source: bool,
        dirs: &mut HashMap<PathBuf, Result<PathBuf, String>>,
    ) -> Option<PathBuf> {
        let Some(raw) = raw else {
            let which = if is_source { "source" } else { "target" };
            self.reject("invalid_name", format!("{which} is missing"));
            return None;
        };
        if let Some((code, message)) = paths::syntax_problem(raw) {
            self.reject(code, message);
            return None;
        }
        let raw_path = Path::new(raw);
        // Packing only reads, and the folder may be any.
        let packs = is_source && self.op.kind == OpKind::Pack;
        if raw_path.parent().is_none() && !packs {
            self.reject(
                "root_target",
                format!("a filesystem root cannot be changed: {raw}"),
            );
            return None;
        }
        let located = resolve_target_with(raw_path, |dir| {
            dirs.entry(dir.to_path_buf())
                .or_insert_with(|| paths::resolve_all(dir))
                .clone()
        });
        let resolved = if is_source {
            located.and_then(|p| resolve_source(&p))
        } else {
            located
        };
        let resolved = match resolved {
            Ok(path) => path,
            // A model must not get the benefit of the doubt; for a person this ends as "source_missing".
            Err(message) if self.scopes.is_some() => {
                self.reject("outside_scope", format!("{raw}: {message}"));
                return None;
            }
            Err(_) => return Some(raw_path.to_path_buf()),
        };
        if resolved.to_str().is_none() {
            self.reject("invalid_name", format!("path is not valid Unicode: {raw}"));
            return None;
        }
        if (resolved.parent().is_none() && !packs)
            || (is_source && !packs && self.ctx.holds_home(&resolved))
        {
            self.reject(
                "root_target",
                format!("a filesystem root or the home folder cannot be changed: {raw}"),
            );
            return None;
        }
        if let Some(scopes) = self.scopes {
            if let Some(name) = blocked_name(raw_path).or_else(|| blocked_name(&resolved)) {
                self.reject("blocked_path", format!("protected item '{name}': {raw}"));
            } else if self.ctx.in_system_dir(&resolved) {
                self.reject("blocked_path", format!("system folder: {raw}"));
            }
            // The scope folder itself is not inside the scope.
            if !scopes.iter().any(|root| strictly_within(&resolved, root)) {
                self.reject(
                    "outside_scope",
                    format!("outside the allowed folders: {raw}"),
                );
            }
        }
        Some(resolved)
    }

    fn items(&mut self) {
        let items = &self.op.items;
        let problem = match self.op.kind {
            _ if self.scopes.is_some() => "only the person may use archives",
            OpKind::Extract if items.len() != 1 => "one item is extracted at a time",
            OpKind::Pack if items.is_empty() => "nothing to pack",
            OpKind::Pack
                if items.iter().any(|name| {
                    matches!(name.as_str(), "." | "..") || paths::name_problem(name).is_some()
                }) =>
            {
                "items are names in one folder"
            }
            _ => return,
        };
        self.reject("invalid_archive_op", problem.into());
    }

    fn pair(&mut self, planned: &Planned) {
        let (Some(source), Some(target)) = (&planned.source, &planned.target) else {
            return;
        };
        match self.op.kind {
            OpKind::Rename => {
                let same_parent = source
                    .parent()
                    .zip(target.parent())
                    .is_some_and(|(a, b)| same(a, b));
                if !same_parent {
                    self.reject(
                        "rename_parent",
                        "a rename must stay in the same folder".into(),
                    );
                }
            }
            OpKind::Copy | OpKind::Move if strictly_within(target, source) => {
                self.reject(
                    "into_self",
                    format!("cannot place a folder inside itself: {}", target.display()),
                );
            }
            OpKind::Pack
                if (self.op.items.iter()).any(|name| within(target, &source.join(name))) =>
            {
                self.reject(
                    "into_self",
                    format!("cannot pack a folder into itself: {}", target.display()),
                );
            }
            _ => {}
        }
    }
}

fn find_conflicts(plan: &Plan, ops: &mut [Planned]) {
    let mut overlay = Overlay::default();
    let mut targets = HashSet::new();
    for (i, (op, planned)) in plan.operations.iter().zip(ops.iter_mut()).enumerate() {
        let mut conflict = None;
        if let Some(source) = &planned.source {
            match overlay.find(source) {
                Found::Missing => conflict = Some(("source_missing", source)),
                Found::NewDir => {}
                Found::Real(path) => {
                    if op.source_stat.is_some_and(|seen| !seen.matches(&path)) {
                        conflict = Some(("changed", source));
                    }
                    planned.backing = Some(path);
                }
            }
        }
        if let Some(target) = &planned.target {
            let first_use = targets.insert(key(target));
            if conflict.is_some() {
            } else if !first_use {
                conflict = Some(("duplicate_target", target));
            } else if overlay.exists(target)
                && !planned
                    .source
                    .as_ref()
                    .is_some_and(|source| is_case_only_rename(source, target))
            {
                conflict = Some(("target_exists", target));
            }
        }
        if let Some((code, path)) = conflict {
            planned.conflict = Some(issue(Some(op), code, path.display().to_string()));
            continue;
        }
        if let Some(target) = &planned.target {
            for parent in target.ancestors().skip(1) {
                if overlay.exists(parent) {
                    break;
                }
                overlay.add(i, parent, Effect::NewDir);
            }
        }
        let stays = matches!(op.kind, OpKind::Copy | OpKind::Extract | OpKind::Pack);
        if let Some(source) = planned.source.as_ref().filter(|_| !stays) {
            overlay.add(i, source, Effect::Removed);
        }
        if let Some(target) = &planned.target {
            // What comes out of an archive is not known here.
            let archive = matches!(op.kind, OpKind::Extract | OpKind::Pack);
            let effect = match &planned.source {
                Some(source) if !archive => Effect::ContentOf(source.clone()),
                _ => Effect::NewDir,
            };
            overlay.add(i, target, effect);
        }
    }
}

/// An item that is trashed to make room stays if nothing can take its place.
fn keep_unreplaced(plan: &Plan, ops: &mut [Planned]) {
    // Whether one of the later operations puts something there.
    let mut filled: HashMap<PathBuf, bool> = HashMap::new();
    for (op, planned) in plan.operations.iter().zip(ops.iter_mut()).rev() {
        if let Some(target) = &planned.target {
            *filled.entry(key(target)).or_default() |= planned.conflict.is_none();
        }
        if let Some(source) = planned.source.as_ref().filter(|_| op.kind == OpKind::Trash)
            && planned.conflict.is_none()
            && filled.get(&key(source)) == Some(&false)
        {
            let message = source.display().to_string();
            planned.conflict = Some(issue(Some(op), "not_replaced", message));
        }
    }
}

fn count(plan: &Plan) -> Counts {
    let mut counts = Counts::default();
    for op in &plan.operations {
        match op.kind {
            OpKind::Mkdir => counts.mkdir += 1,
            OpKind::Copy => counts.copy += 1,
            OpKind::Move => counts.move_ += 1,
            OpKind::Rename => counts.rename += 1,
            OpKind::Trash => counts.trash += 1,
            OpKind::Extract => counts.extract += 1,
            OpKind::Pack => counts.pack += 1,
        }
    }
    counts
}

/// People know what they ask for with a key, so a second question for every copy into a synced folder
/// would only teach them to agree. What a model or another program proposes is judged more strictly.
fn risk_reasons(plan: &Plan, ops: &[Planned]) -> Vec<RiskReason> {
    let mut reasons = Vec::new();
    let mut add = |reason, applies: bool| {
        if applies {
            reasons.push(reason);
        }
    };
    let all = || plan.operations.iter().zip(ops);
    add(
        RiskReason::ManyItems,
        plan.operations.len() >= HIGH_RISK_OPS,
    );
    add(
        RiskReason::Trash,
        all().any(|(op, _)| op.kind == OpKind::Trash),
    );
    add(
        RiskReason::OtherVolume,
        all().any(|(op, planned)| {
            op.kind == OpKind::Move
                && planned
                    .source
                    .as_ref()
                    .zip(planned.target.as_ref())
                    .is_some_and(|(source, target)| !paths::same_volume(source, target))
        }),
    );
    if plan.origin != Origin::User {
        let made: HashSet<PathBuf> = all()
            .filter(|(op, _)| op.kind == OpKind::Mkdir)
            .filter_map(|(_, planned)| planned.target.as_deref().map(key))
            .collect();
        let nested = |dir: &PathBuf| dir.parent().is_some_and(|parent| made.contains(parent));
        let moves_folder = |(op, planned): (&Operation, &Planned)| {
            op.kind == OpKind::Move
                && planned
                    .source
                    .as_deref()
                    .is_some_and(|p| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir()))
        };
        add(
            RiskReason::Structure,
            made.iter().any(nested) || all().any(moves_folder),
        );
        let synced = SyncedFolders::new();
        add(
            RiskReason::Synced,
            ops.iter()
                .flat_map(|planned| [&planned.source, &planned.target])
                .flatten()
                .any(|path| synced.contain(path)),
        );
    }
    reasons
}

/// The folders that OneDrive, Dropbox, iCloud and Google Drive use unless told otherwise. One that
/// was put somewhere else is only known for OneDrive on Windows.
struct SyncedFolders {
    home: Option<PathBuf>,
    named: Vec<PathBuf>,
}

impl SyncedFolders {
    fn new() -> Self {
        let real = |p: PathBuf| paths::canonicalize(&p).unwrap_or(p);
        let named = ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"];
        Self {
            home: std::env::home_dir().filter(|h| h.is_absolute()).map(real),
            named: named
                .iter()
                .filter_map(std::env::var_os)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute() && p.parent().is_some())
                .map(real)
                .collect(),
        }
    }

    fn contain(&self, path: &Path) -> bool {
        if self.named.iter().any(|dir| within(path, dir)) {
            return true;
        }
        let Some(home) = &self.home else { return false };
        let (path, home) = (key(path), key(home));
        let Ok(rest) = path.strip_prefix(&home) else {
            return false;
        };
        let mut parts = rest
            .components()
            .map(|c| c.as_os_str().to_string_lossy().to_lowercase());
        let first = parts.next().unwrap_or_default();
        match first.as_str() {
            "icloud drive" | "iclouddrive" | "google drive" | "googledrive" => true,
            "library" => matches!(
                parts.next().as_deref(),
                Some("cloudstorage" | "mobile documents")
            ),
            // "OneDrive - Company", "Dropbox (Personal)"
            _ => ["onedrive", "dropbox"].iter().any(|name| {
                first
                    .strip_prefix(name)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '-', '(']))
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synced_folders() {
        let root = if cfg!(windows) { r"C:\" } else { "/" };
        let home = Path::new(root).join("u").join("me");
        let synced = SyncedFolders {
            home: Some(home.clone()),
            named: vec![Path::new(root).join("work").join("Cloud")],
        };
        for path in [
            "OneDrive/a",
            "OneDrive - Company/a",
            "Dropbox (Personal)/a",
            "Library/CloudStorage/x/a",
            "iCloudDrive",
            "Google Drive/b",
        ] {
            assert!(synced.contain(&home.join(path)), "{path}");
        }
        for path in ["Documents/OneDrive/a", "onedrives/a", "Library/x", "a", ""] {
            assert!(!synced.contain(&home.join(path)), "{path}");
        }
        assert!(synced.contain(&Path::new(root).join("work").join("Cloud").join("a")));
        assert!(!synced.contain(&Path::new(root).join("OneDrive")));
    }
}
