//! Conditions that pick items in a list: name, kind, size and modification date. They are kept as the
//! texts of the dialog, so that what a person sees is exactly what is applied.
use cmdr_ai::select::{Conditions, ItemKind};
use cmdr_core::Entry;
use jiff::civil::Date;
use regex::Regex;

use crate::format::{day_start, format_size};
use crate::i18n::{Lang, lang, pick};
use crate::matching::globs;
use crate::paths::nfc;

pub const NAMES: usize = 0;
pub const EXCLUDE: usize = 1;
pub const MIN: usize = 2;
pub const MAX: usize = 3;
pub const FROM: usize = 4;
pub const TO: usize = 5;

/// What is typed in the dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Typed {
    pub texts: [String; 6],
    pub files: bool,
    pub folders: bool,
}

impl Default for Typed {
    fn default() -> Self {
        Self { texts: Default::default(), files: true, folders: true }
    }
}

impl From<&Conditions> for Typed {
    fn from(c: &Conditions) -> Self {
        let size = |n: Option<u64>| n.map(exact_size).unwrap_or_default();
        let day = |d: Option<Date>| d.map(|d| d.to_string()).unwrap_or_default();
        Self {
            texts: [
                c.names.join("; "),
                c.exclude.join("; "),
                size(c.min_bytes),
                size(c.max_bytes),
                day(c.from),
                day(c.to),
            ],
            files: c.kind != ItemKind::Folder,
            folders: c.kind != ItemKind::File,
        }
    }
}

impl Typed {
    /// Fails with the field that cannot be read.
    pub fn read(&self) -> Result<Filter, usize> {
        let size = |at: usize| match self.texts[at].trim() {
            "" => Ok(None),
            text => parse_size(text).map(Some).ok_or(at),
        };
        let day = |at: usize| match self.texts[at].trim() {
            "" => Ok(None),
            text => parse_day(text).map(Some).ok_or(at),
        };
        // "*.*" means everything in Total Commander, including names without a dot.
        let names = |at: usize| globs(&self.texts[at].replace("*.*", "*"));
        let to = match day(TO)? {
            Some(day) => Some(day.tomorrow().ok().and_then(day_start).ok_or(TO)?),
            None => None,
        };
        let filter = Filter {
            names: names(NAMES),
            exclude: names(EXCLUDE),
            files: self.files,
            folders: self.folders,
            min: size(MIN)?,
            max: size(MAX)?,
            from: day(FROM)?.map(|day| day_start(day).ok_or(FROM)).transpose()?,
            before: to,
            typed: self.clone(),
        };
        Ok(filter)
    }
}

/// Conditions ready to use.
#[derive(Clone, Debug)]
pub struct Filter {
    names: Option<Regex>,
    exclude: Option<Regex>,
    files: bool,
    folders: bool,
    min: Option<u64>,
    max: Option<u64>,
    /// Milliseconds.
    from: Option<i64>,
    before: Option<i64>,
    typed: Typed,
}

impl Filter {
    pub fn typed(&self) -> &Typed {
        &self.typed
    }

    /// Everything fits.
    pub fn is_empty(&self) -> bool {
        self.names.is_none()
            && self.exclude.is_none()
            && self.files
            && self.folders
            && [self.min, self.max] == [None; 2]
            && [self.from, self.before] == [None; 2]
    }

    /// The size of a folder is not known, so it never fits a condition on the size. Neither does an
    /// item without a date fit one on the date.
    pub fn fits(&self, e: &Entry) -> bool {
        let name = nfc(&e.name);
        let sized = self.min.is_some() || self.max.is_some();
        let dated = self.from.is_some() || self.before.is_some();
        (if e.is_dir { self.folders && !sized } else { self.files })
            && self.names.as_ref().is_none_or(|re| re.is_match(&name))
            && !self.exclude.as_ref().is_some_and(|re| re.is_match(&name))
            && self.min.is_none_or(|n| e.size >= n)
            && self.max.is_none_or(|n| e.size <= n)
            && (!dated
                || e.modified_ms.is_some_and(|ms| {
                    self.from.is_none_or(|from| ms >= from) && self.before.is_none_or(|before| ms < before)
                }))
    }

    /// For the line under the list.
    pub fn describe(&self) -> String {
        let text = |at: usize| self.typed.texts[at].trim();
        let ko = lang() == Lang::Ko;
        let range = |from: &str, to: &str| match (from.is_empty(), to.is_empty()) {
            (true, true) => None,
            (false, true) if ko => Some(format!("{from} 이상")),
            (true, false) if ko => Some(format!("{to} 이하")),
            (false, true) => Some(format!("from {from}")),
            (true, false) => Some(format!("up to {to}")),
            (false, false) => Some(format!("{from} ~ {to}")),
        };
        let size = |n: Option<u64>| n.map(format_size).unwrap_or_default();
        let days = match (text(FROM), text(TO)) {
            (from, "") if ko && !from.is_empty() => Some(format!("{from}부터")),
            ("", to) if ko && !to.is_empty() => Some(format!("{to}까지")),
            (from, to) => range(from, to),
        };
        let parts = [
            (!self.folders).then(|| pick("파일만", "files only").to_string()),
            (!self.files).then(|| pick("폴더만", "folders only").to_string()),
            self.names.is_some().then(|| format!("{} {}", pick("이름", "name"), text(NAMES))),
            self.exclude.is_some().then(|| format!("{} {}", pick("제외", "without"), text(EXCLUDE))),
            range(&size(self.min), &size(self.max)).map(|r| format!("{} {r}", pick("크기", "size"))),
            days.map(|r| format!("{} {r}", pick("수정한 날짜", "modified"))),
        ];
        parts.into_iter().flatten().collect::<Vec<_>>().join(", ")
    }
}

const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];

/// In the largest unit that loses nothing: 10 MB, but 1500 B.
fn exact_size(bytes: u64) -> String {
    let unit = (0..UNITS.len()).rev().find(|&i| bytes >= 1 << (10 * i) && bytes.is_multiple_of(1 << (10 * i)));
    let unit = unit.unwrap_or(0);
    format!("{} {}", bytes >> (10 * unit), UNITS[unit])
}

/// "500", "10MB", "1.5 g", "1,000 kb"
fn parse_size(text: &str) -> Option<u64> {
    let text = text.replace([',', ' '], "").to_uppercase();
    let digits = text.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(text.len());
    let (number, unit) = text.split_at(digits);
    let unit = match unit {
        "" => 0,
        unit => UNITS.iter().position(|u| *u == unit || (unit.len() == 1 && u.starts_with(unit)))?,
    };
    let scale = 1u64 << (10 * unit);
    match number.parse::<u64>() {
        Ok(n) => n.checked_mul(scale),
        Err(_) => {
            let n = number.parse::<f64>().ok()? * scale as f64;
            (n < u64::MAX as f64).then_some(n as u64)
        }
    }
}

/// "2026-12-01", also with dots or slashes and without the zeros.
fn parse_day(text: &str) -> Option<Date> {
    let parts: Vec<_> = text.trim_end_matches('.').split(['-', '.', '/']).map(str::trim).collect();
    let [year, month, day] = parts[..] else { return None };
    Date::new(year.parse().ok().filter(|y| *y >= 1000)?, month.parse().ok()?, day.parse().ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::tests::entry;

    fn file(name: &str, size: u64, day: Option<&str>) -> Entry {
        let modified_ms = day.map(|d| day_start(d.parse().unwrap()).unwrap());
        Entry { size, modified_ms, ..entry(&format!(r"C:\d\{name}"), false) }
    }

    #[test]
    fn sizes() {
        for (text, n) in [("500", 500), ("10MB", 10 << 20), ("1.5 g", 3 << 29), ("1,000 kb", 1000 << 10), ("0", 0)] {
            assert_eq!(parse_size(text), Some(n), "{text}");
        }
        for bad in ["MB", "10 mbit", "-1", "1.2.3", "99999999999 TB", "ten"] {
            assert_eq!(parse_size(bad), None, "{bad}");
        }
        for n in [0, 1, 1500, 10 << 20, (1 << 20) + 1, 3 << 29] {
            assert_eq!(parse_size(&exact_size(n)), Some(n));
        }
        assert_eq!(exact_size(10 << 20), "10 MB");
    }

    #[test]
    fn days() {
        let day = jiff::civil::date(2026, 12, 1);
        for text in ["2026-12-01", "2026.12.1", "2026. 12. 1.", "2026/12/01"] {
            assert_eq!(parse_day(text), Some(day), "{text}");
        }
        for bad in ["2026-13-01", "12-01", "26-12-01", "soon"] {
            assert_eq!(parse_day(bad), None, "{bad}");
        }
    }

    #[test]
    fn conditions_pick_items() {
        let conditions = Conditions {
            names: vec!["*.pdf".into(), "보고서*".into()],
            exclude: vec!["*초안*".into()],
            kind: ItemKind::File,
            min_bytes: Some(10 << 20),
            from: Some(jiff::civil::date(2026, 12, 1)),
            to: Some(jiff::civil::date(2026, 12, 31)),
            ..Default::default()
        };
        let typed = Typed::from(&conditions);
        assert_eq!(typed.texts, ["*.pdf; 보고서*", "*초안*", "10 MB", "", "2026-12-01", "2026-12-31"]);
        let filter = typed.read().unwrap();
        let big = 10 << 20;
        let fits = |e: Entry| filter.fits(&e);
        assert!(fits(file("a.PDF", big, Some("2026-12-31"))));
        assert!(fits(file("보고서.hwp", big, Some("2026-12-01"))));
        assert!(!fits(file("a.pdf", big - 1, Some("2026-12-31"))));
        assert!(!fits(file("a.pdf", big, Some("2027-01-01"))));
        assert!(!fits(file("a.pdf", big, Some("2026-11-30"))));
        assert!(!fits(file("a.pdf", big, None)));
        assert!(!fits(file("보고서 초안.pdf", big, Some("2026-12-31"))));
        assert!(!fits(file("a.txt", big, Some("2026-12-31"))));
    }

    #[test]
    fn empty_and_wrong_fields() {
        let all = Typed::default().read().unwrap();
        assert!(all.is_empty() && all.fits(&entry(r"C:\d\x", true)));
        let with = |at: usize, text: &str| {
            let mut typed = Typed::default();
            typed.texts[at] = text.into();
            typed
        };
        assert_eq!(with(MAX, "x").read().unwrap_err(), MAX);
        assert_eq!(with(TO, "x").read().unwrap_err(), TO);
        // A folder has no known size.
        assert!(!with(MAX, "1 MB").read().unwrap().fits(&entry(r"C:\d\x", true)));
        let folders = Typed { files: false, ..Typed::default() }.read().unwrap();
        assert!(folders.fits(&entry(r"C:\d\x", true)) && !folders.fits(&file("a", 0, None)));
    }
}
