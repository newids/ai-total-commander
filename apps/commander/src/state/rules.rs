//! Saved rules: conditions with a folder to move or copy to, and rename presets. They run without AI,
//! and always through the preview. A rule can be made from a plan, so that the same kind of files does
//! not need a model again.
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use cmdr_core::{Entry, OpKind, Operation, Plan};
use jiff::civil::Date;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::features::multi_rename::Spec;
use crate::format::local_day;
use crate::i18n::{pick, t};
use crate::matching::globs;
use crate::paths::{basename, dirname, fold, is_valid_name, join, nfc, split_ext};
use crate::plan::op;

const FILE: &str = "rules.json";
pub const MOST_STEPS: usize = 20;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    pub id: String,
    pub name: String,
    #[serde(flatten)]
    pub kind: Kind,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Kind {
    /// The first step that fits an item decides.
    Sort { steps: Vec<Step> },
    Rename { spec: Spec },
}

/// The texts are those of the dialog.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Step {
    /// "*.pdf; 보고서*". Empty for any name.
    pub names: String,
    pub exclude: String,
    /// Only what was last changed at least that many days ago. Empty for any date.
    pub days: String,
    pub copy: bool,
    /// Where to: below the folder the rule runs in, or a full path. "[Y]", "[M]", "[D]" stand for the
    /// date of the item and "[E]" for its extension.
    pub to: String,
}

impl Rule {
    pub fn new(name: &str, kind: Kind) -> Self {
        Self { id: uuid::Uuid::new_v4().to_string(), name: name.trim().into(), kind }
    }
}

/// An error if there is a file that cannot be read: it must not be replaced by an empty one.
pub fn load(dir: &Path) -> io::Result<Vec<Rule>> {
    match std::fs::read_to_string(dir.join(FILE)) {
        Ok(text) => Ok(serde_json::from_str(&text)?),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

pub fn store(dir: &Path, rules: &[Rule]) -> io::Result<()> {
    // Through a second file, so that a crash cannot leave half of it.
    let draft = dir.join("rules.json.new");
    std::fs::write(&draft, serde_json::to_string_pretty(rules)?)?;
    std::fs::rename(draft, dir.join(FILE))
}

/// Adds the rule, or puts it in the place of the one with the same id.
pub fn save(dir: &Path, rule: Rule) -> io::Result<()> {
    let mut rules = load(dir)?;
    match rules.iter_mut().find(|r| r.id == rule.id) {
        Some(old) => *old = rule,
        None => rules.push(rule),
    }
    store(dir, &rules)
}

// ---- running ----

/// The field of a step that cannot be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bad {
    /// It would take every file.
    Empty,
    Days,
    To,
}

struct Ready {
    names: Option<Regex>,
    exclude: Option<Regex>,
    days: Option<i64>,
    copy: bool,
    to: String,
}

impl Step {
    fn ready(&self) -> Result<Ready, Bad> {
        let days = match self.days.trim() {
            "" => None,
            text => Some(text.parse().ok().filter(|n| (0..=36500).contains(n)).ok_or(Bad::Days)?),
        };
        // "*.*" means everything in Total Commander, including names without a dot.
        let names = |text: &str| globs(&text.replace("*.*", "*"));
        let ready =
            Ready { names: names(&self.names), exclude: names(&self.exclude), days, copy: self.copy, to: self.to.trim().into() };
        if ready.names.is_none() && ready.days.is_none() {
            return Err(Bad::Empty);
        }
        let sample = place(&ready.to, Some(Date::constant(2026, 12, 31)), "pdf").ok_or(Bad::To)?;
        if sample == Path::new("") { Err(Bad::To) } else { Ok(ready) }
    }
}

/// A folder from its pattern: relative, or a full path. None if a part is not a name for a folder or
/// needs a date that the item does not have.
fn place(to: &str, day: Option<Date>, ext: &str) -> Option<PathBuf> {
    let mut text = to.to_string();
    for (mask, part) in [("[Y]", day.map(|d| format!("{:04}", d.year()))), ("[M]", day.map(|d| format!("{:02}", d.month()))), ("[D]", day.map(|d| format!("{:02}", d.day())))] {
        if text.contains(mask) {
            text = text.replace(mask, &part?);
        }
    }
    if text.contains("[E]") {
        let none = t("demo.noExt");
        text = text.replace("[E]", if ext.is_empty() { &none } else { ext });
    }
    let separators: &[char] = if cfg!(windows) { &['/', '\\'] } else { &['/'] };
    let absolute = Path::new(&text).is_absolute();
    if !absolute {
        let parts = text.split(separators).map(str::trim).filter(|part| !part.is_empty());
        let parts: Option<Vec<_>> = parts.map(|part| is_valid_name(part).then_some(part)).collect();
        return Some(parts?.into_iter().collect());
    }
    let path = PathBuf::from(&text);
    let fits = path.components().all(|part| match part {
        std::path::Component::Normal(name) => is_valid_name(&name.to_string_lossy()),
        std::path::Component::ParentDir => false,
        _ => true,
    });
    // Not the top of a drive. By its components, for the separators of the system.
    (fits && path.parent().is_some()).then(|| path.components().collect())
}

/// What a rule does to a folder.
#[derive(Debug, Default)]
pub struct Sorted {
    pub operations: Vec<Operation>,
    /// Files that fit a step.
    pub fitting: usize,
    /// Files that fit but have no place to go, such as one without a date.
    pub placeless: usize,
}

/// `entries` are items of `folder`. Only files are moved: a folder could be the one they go to. Fails
/// with the step that cannot be used. Looks at the disk for folders that exist.
pub fn sort(steps: &[Step], folder: &str, entries: &[Entry], now_ms: i64) -> Result<Sorted, (usize, Bad)> {
    let ready: Result<Vec<_>, _> = steps.iter().enumerate().map(|(i, step)| step.ready().map_err(|bad| (i, bad))).collect();
    let ready = ready?;
    let mut sorted = Sorted::default();
    // Folders that were looked at: many files go to the same one.
    let (mut made, mut seen) = (HashSet::new(), HashSet::new());
    for e in entries.iter().filter(|e| !e.is_dir && !e.is_symlink && !e.hidden) {
        let name = nfc(&e.name);
        let fits = |s: &&Ready| {
            s.names.as_ref().is_none_or(|re| re.is_match(&name))
                && !s.exclude.as_ref().is_some_and(|re| re.is_match(&name))
                && s.days.is_none_or(|days| e.modified_ms.is_some_and(|ms| now_ms - ms >= days * 86_400_000))
        };
        let Some(step) = ready.iter().find(fits) else { continue };
        sorted.fitting += 1;
        let ext = split_ext(&e.name, false).1.to_lowercase();
        let Some(place) = place(&step.to, e.modified_ms.and_then(local_day), &ext) else {
            sorted.placeless += 1;
            continue;
        };
        let dir = Path::new(folder).join(place);
        let reason = Some(format!("{}: {}", pick("조건", "Condition"), describe(step, steps, &ready)));
        let new = seen.insert(dir.clone());
        let missing: Vec<_> =
            dir.ancestors().take_while(|dir| new && !dir.exists()).map(Path::to_path_buf).collect();
        for dir in missing.into_iter().rev() {
            let text = dir.to_string_lossy().into_owned();
            if made.insert(fold(&text)) {
                sorted.operations.push(Operation { reason: reason.clone(), ..op(OpKind::Mkdir, None, Some(text)) });
            }
        }
        let target = join(&dir.to_string_lossy(), &e.name);
        if fold(&target) != fold(&e.path) {
            let kind = if step.copy { OpKind::Copy } else { OpKind::Move };
            sorted.operations.push(Operation { reason, ..op(kind, Some(&e.path), Some(target)) });
        }
    }
    Ok(sorted)
}

fn describe(step: &Ready, steps: &[Step], ready: &[Ready]) -> String {
    let at = ready.iter().position(|r| std::ptr::eq(r, step)).unwrap_or(0);
    steps[at].describe()
}

impl Step {
    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        if !self.names.trim().is_empty() {
            parts.push(self.names.trim().to_string());
        }
        if !self.exclude.trim().is_empty() {
            parts.push(format!("{} {}", pick("제외", "without"), self.exclude.trim()));
        }
        if !self.days.trim().is_empty() {
            let days = self.days.trim();
            parts.push(pick(&format!("수정한 지 {days}일 이상"), &format!("{days} days or older")).to_string());
        }
        parts.join(", ")
    }
}

// ---- from a plan ----

/// Steps that would do what a plan does.
#[derive(Debug, Default, PartialEq)]
pub struct Draft {
    pub steps: Vec<Step>,
    /// Operations that steps cannot express, such as new names.
    pub not_covered: usize,
    /// The first steps whose conditions also fit files that the plan puts elsewhere.
    pub unsure: bool,
}

struct Group {
    copy: bool,
    to: String,
    names: Vec<String>,
}

impl Group {
    fn extensions(&self) -> BTreeSet<String> {
        self.names.iter().map(|name| split_ext(name, false).1.to_lowercase()).collect()
    }

    /// A word that all names have and none of the others.
    fn word(&self, others: &[&Group]) -> Option<String> {
        let words = |name: &str| -> Vec<String> {
            let stem = fold(split_ext(name, false).0);
            let parts = stem.split(|c: char| !c.is_alphabetic()).filter(|w| w.chars().count() >= 2);
            parts.map(Into::into).collect()
        };
        let mut common = words(self.names.first()?);
        common.retain(|word| {
            self.names.iter().all(|name| fold(name).contains(word))
                && !others.iter().any(|other| other.names.iter().any(|name| fold(name).contains(word)))
        });
        common.into_iter().max_by_key(|word| word.chars().count())
    }
}

/// The date of an item in the name of a folder, written as masks: "2026-12" → "[Y]-[M]".
fn with_masks(to: &str, day: Date) -> String {
    let Some(at) = to.find(&format!("{:04}", day.year())) else { return to.into() };
    let mut out = format!("{}[Y]", &to[..at]);
    let mut rest = &to[at + 4..];
    for (mask, text) in [("[M]", format!("{:02}", day.month())), ("[D]", format!("{:02}", day.day()))] {
        let Some(at) = rest.find(&text) else { break };
        out += &rest[..at];
        out += mask;
        rest = &rest[at + 2..];
    }
    out + rest
}

pub fn from_plan(plan: &Plan) -> Draft {
    let mut draft = Draft::default();
    let moves = |o: &&Operation| matches!(o.kind, OpKind::Move | OpKind::Copy);
    let first = plan.operations.iter().find(moves).and_then(|o| dirname(o.source.as_deref()?));
    let Some(base) = first else { return Draft { not_covered: plan.operations.len(), ..draft } };
    // By the folder as it is written in the plan, with the same folder written with masks.
    let mut literal: BTreeMap<(bool, String), (Vec<String>, Option<String>)> = BTreeMap::new();
    for o in &plan.operations {
        let (Some(source), Some(target), OpKind::Move | OpKind::Copy) = (&o.source, &o.target, o.kind) else {
            // Folders are made when they are needed.
            draft.not_covered += usize::from(o.kind != OpKind::Mkdir);
            continue;
        };
        let dir = dirname(target).unwrap_or_default();
        // Without a date in the plan it was not a file that can be read, or a folder.
        let day = o.source_stat.and_then(|stat| local_day(stat.mtime_ns? / 1_000_000));
        if dirname(source) != Some(base) || basename(source) != basename(target) || fold(dir) == fold(base) {
            draft.not_covered += 1;
            continue;
        }
        let to = match Path::new(dir).strip_prefix(base) {
            Ok(below) => below.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"),
            Err(_) => dir.to_string(),
        };
        let masked = day.map(|day| with_masks(&to, day)).filter(|masked| *masked != to);
        let group = literal.entry((o.kind == OpKind::Copy, to)).or_insert_with(|| (Vec::new(), masked.clone()));
        group.0.push(basename(source).to_string());
        if group.1 != masked {
            group.1 = None;
        }
    }
    // Masks only if several folders are the same with them: one alone may be called that by chance.
    let shared = |copy: bool, masked: &str| {
        literal.iter().filter(|((c, _), (_, m))| *c == copy && m.as_deref() == Some(masked)).count() > 1
    };
    let mut groups: Vec<Group> = Vec::new();
    for ((copy, to), (names, masked)) in &literal {
        let to = masked.as_ref().filter(|masked| shared(*copy, masked)).unwrap_or(to);
        match groups.iter_mut().find(|g| g.copy == *copy && g.to == *to) {
            Some(group) => group.names.extend(names.iter().cloned()),
            None => groups.push(Group { copy: *copy, to: to.clone(), names: names.clone() }),
        }
    }
    let mut by_word = Vec::new();
    let mut by_extension = Vec::new();
    for (i, group) in groups.iter().enumerate() {
        let extensions = group.extensions();
        let others: Vec<_> = groups.iter().enumerate().filter(|(at, _)| *at != i).map(|(_, g)| g).collect();
        let overlaps = others.iter().any(|other| !other.extensions().is_disjoint(&extensions));
        let word = group.word(&others).filter(|_| overlaps);
        let names = match &word {
            Some(word) => format!("*{word}*"),
            None => {
                let pattern = |ext: &String| match ext.as_str() {
                    // No pattern stands for "no extension", so the names themselves.
                    "" => group.names.iter().filter(|n| split_ext(n, false).1.is_empty()).cloned().collect::<Vec<_>>().join("; "),
                    ext => format!("*.{ext}"),
                };
                extensions.iter().map(pattern).collect::<Vec<_>>().join("; ")
            }
        };
        let step = Step { names, copy: group.copy, to: group.to.clone(), ..Step::default() };
        if word.is_some() { by_word.push(step) } else { by_extension.push((step, extensions)) }
    }
    // Words first, because what they leave over is what the extensions are for. Two groups that only
    // differ in something else cannot be told apart.
    let mut seen = BTreeSet::new();
    draft.unsure = by_extension.iter().any(|(_, all)| all.iter().any(|ext| !seen.insert(ext.clone())));
    draft.steps = by_word;
    draft.steps.extend(by_extension.into_iter().map(|(step, _)| step));
    let left = draft.steps.len().saturating_sub(MOST_STEPS);
    draft.steps.truncate(MOST_STEPS);
    draft.unsure |= left > 0;
    draft
}

#[cfg(test)]
mod tests {
    use cmdr_core::SourceStat;

    use super::*;
    use crate::format::day_start;
    use crate::plan::{transfer, user_plan};

    fn file(dir: &Path, name: &str, day: Date) -> Entry {
        Entry {
            name: name.into(),
            path: dir.join(name).to_string_lossy().into_owned(),
            is_dir: false,
            is_symlink: false,
            hidden: name.starts_with('.'),
            size: 1,
            modified_ms: day_start(day),
        }
    }

    const DEC: Date = Date::constant(2026, 12, 5);
    const NOV: Date = Date::constant(2026, 11, 30);

    fn step(names: &str, to: &str) -> Step {
        Step { names: names.into(), to: to.into(), ..Step::default() }
    }

    /// Where the items go, below the folder, and the folders that are made.
    fn targets(sorted: &Sorted, dir: &Path) -> Vec<String> {
        let below = |o: &Operation| {
            let path = Path::new(o.target.as_deref().unwrap()).strip_prefix(dir).unwrap().to_path_buf();
            let text = path.to_string_lossy().replace('\\', "/");
            if o.kind == OpKind::Mkdir { format!("{text}/") } else { text }
        };
        sorted.operations.iter().map(below).collect()
    }

    #[test]
    fn the_first_step_that_fits_decides() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        std::fs::create_dir(dir.join("문서")).unwrap();
        let entries: Vec<_> =
            [("계약_1.pdf", NOV), ("b.pdf", DEC), ("c.JPG", NOV), ("d.txt", DEC), (".e.pdf", DEC)].map(|(n, d)| file(dir, n, d)).into();
        let steps = [step("*계약*", "계약/[Y]"), step("*.pdf", "문서"), step("*.jpg; *.png", "사진/[Y]-[M]/[E]")];
        let folder = dir.to_string_lossy();
        let sorted = sort(&steps, &folder, &entries, 0).unwrap();
        assert_eq!(
            targets(&sorted, dir),
            ["계약/", "계약/2026/", "계약/2026/계약_1.pdf", "문서/b.pdf", "사진/", "사진/2026-11/", "사진/2026-11/jpg/", "사진/2026-11/jpg/c.JPG"]
        );
        assert_eq!((sorted.fitting, sorted.placeless), (3, 0));

        // By age, leaving some out.
        let old = Step { days: "5".into(), exclude: "b*".into(), ..step("", "오래된 파일") };
        let sorted = sort(&[old], &folder, &entries, day_start(DEC).unwrap()).unwrap();
        assert_eq!(sorted.fitting, 2);
        let undated = Entry { modified_ms: None, ..entries[0].clone() };
        assert_eq!(sort(&steps, &folder, &[undated], 0).unwrap().placeless, 1);
    }

    #[test]
    fn steps_that_cannot_be_used() {
        let bad = |step: Step| sort(&[step], "/f", &[], 0).map(|_| ()).map_err(|(_, bad)| bad);
        assert_eq!(bad(step("", "문서")), Err(Bad::Empty));
        assert_eq!(bad(step(" ; ", "문서")), Err(Bad::Empty));
        for to in ["", "..", "a/../..", "a/b?c", "CON", "[Y]:"] {
            assert_eq!(bad(step("*", to)), Err(Bad::To), "{to}");
        }
        assert_eq!(bad(Step { days: "내일".into(), ..step("*", "a") }), Err(Bad::Days));
        assert_eq!(bad(Step { days: "-1".into(), ..step("*", "a") }), Err(Bad::Days));
        assert_eq!(bad(Step { days: "30".into(), ..step("", "a/[E]") }), Ok(()));
    }

    fn plan(dir: &Path, moves: &[(&str, Date, &str)]) -> Plan {
        let ops = moves.iter().flat_map(|(name, day, to)| {
            let mut ops = transfer(OpKind::Move, &[file(dir, name, *day)], &dir.join(to).to_string_lossy());
            ops[0].source_stat = Some(SourceStat { size: 1, mtime_ns: day_start(*day).map(|ms| ms * 1_000_000) });
            ops
        });
        user_plan(ops.collect(), String::new())
    }

    fn short(draft: &Draft) -> Vec<(&str, &str)> {
        draft.steps.iter().map(|s| (s.names.as_str(), s.to.as_str())).collect()
    }

    #[test]
    fn a_plan_becomes_steps() {
        let dir = Path::new(if cfg!(windows) { r"C:\f" } else { "/f" });
        let draft = from_plan(&plan(dir, &[("a.pdf", DEC, "문서"), ("b.DOCX", DEC, "문서"), ("c.jpg", DEC, "사진")]));
        assert_eq!(short(&draft), [("*.docx; *.pdf", "문서"), ("*.jpg", "사진")]);
        assert!(!draft.unsure && draft.not_covered == 0);

        // The same kind of file in two places: by a word in the name.
        let moves = [("회의록_1.pdf", DEC, "회의"), ("2026 회의록.pdf", NOV, "회의"), ("b.pdf", DEC, "문서")];
        let draft = from_plan(&plan(dir, &moves));
        assert_eq!(short(&draft), [("*회의록*", "회의"), ("*.pdf", "문서")]);
        assert!(!draft.unsure);

        let draft = from_plan(&plan(dir, &[("1.pdf", DEC, "x"), ("2.pdf", DEC, "y")]));
        assert!(draft.unsure, "{draft:?}");

        // By month.
        let draft = from_plan(&plan(dir, &[("1.png", DEC, "사진/2026-12"), ("2.png", NOV, "사진/2026-11")]));
        assert_eq!(short(&draft), [("*.png", "사진/[Y]-[M]")]);
        let draft = from_plan(&plan(dir, &[("1.png", DEC, "사진/2026-12")]));
        assert_eq!(short(&draft), [("*.png", "사진/2026-12")]);
    }

    #[test]
    fn what_steps_cannot_express_is_counted() {
        let dir = Path::new(if cfg!(windows) { r"C:\f" } else { "/f" });
        let mut plan = plan(dir, &[("a.pdf", DEC, "문서"), ("b.pdf", DEC, "문서")]);
        plan.operations[1].target = Some(dir.join("문서").join("new.pdf").to_string_lossy().into_owned());
        plan.operations.push(op(OpKind::Trash, Some("/f/x"), None));
        plan.operations.push(op(OpKind::Mkdir, None, Some("/f/y".into())));
        let draft = from_plan(&plan);
        assert_eq!((draft.steps.len(), draft.not_covered), (1, 2));
        let none = from_plan(&user_plan(vec![op(OpKind::Trash, Some("/f/x"), None)], String::new()));
        assert_eq!((none.steps.len(), none.not_covered), (0, 1));
    }

    #[test]
    fn they_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load(dir.path()).unwrap().is_empty());
        let sorting = Rule::new(" 다운로드 ", Kind::Sort { steps: vec![step("*.pdf", "문서")] });
        let preset = Rule::new("날짜", Kind::Rename { spec: Spec::default() });
        save(dir.path(), sorting.clone()).unwrap();
        save(dir.path(), preset.clone()).unwrap();
        let renamed = Rule { name: "새 이름".into(), ..sorting };
        save(dir.path(), renamed.clone()).unwrap();
        assert_eq!(load(dir.path()).unwrap(), [renamed, preset]);
        // A damaged file is not replaced.
        std::fs::write(dir.path().join(FILE), "[{").unwrap();
        assert!(save(dir.path(), Rule::new("x", Kind::Sort { steps: vec![] })).is_err());
        assert_eq!(std::fs::read_to_string(dir.path().join(FILE)).unwrap(), "[{");
    }
}
