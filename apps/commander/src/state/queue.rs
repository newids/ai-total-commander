//! Which jobs may run now, and how far a job is. Logic without a window; see `features/queue.rs`.
use std::collections::{BTreeSet, VecDeque};
use std::time::{Duration, Instant};

use cmdr_core::{OpKind, Plan};

use crate::paths::{dirname, fold, join};

/// The places a job reads or changes. Jobs with a place in common keep their order.
pub enum Touches {
    /// It is not known, so it may be anything.
    All,
    Paths(BTreeSet<String>),
}

impl Touches {
    pub fn of(plan: &Plan) -> Self {
        let mut paths = BTreeSet::new();
        for o in &plan.operations {
            let source = o.source.as_deref();
            match source {
                Some(folder) if o.kind == OpKind::Pack => paths.extend(o.items.iter().map(|name| join(folder, name))),
                _ => paths.extend(source.map(String::from)),
            }
            paths.extend(o.target.clone());
        }
        Self::Paths(paths.iter().map(|p| fold(p)).collect())
    }

    /// Whether a place of one is a place of the other, lies in it or holds it.
    pub fn meets(&self, other: &Self) -> bool {
        let (Self::Paths(a), Self::Paths(b)) = (self, other) else { return true };
        let (few, many) = if a.len() < b.len() { (a, b) } else { (b, a) };
        few.iter().any(|path| {
            let inside = join(path, "");
            std::iter::successors(Some(path.as_str()), |up| dirname(up)).any(|up| many.contains(up))
                || many.range(inside.clone()..).next().is_some_and(|next| next.starts_with(&inside))
        })
    }
}

/// What decides when a job may run.
pub struct Need {
    /// Copies the content of files. One such job runs at a time, so that they do not slow each other
    /// down on the same disk.
    pub heavy: bool,
    pub touches: Touches,
}

impl Need {
    /// Whether this one has to wait until `ahead` is done.
    fn waits_for(&self, ahead: &Self) -> bool {
        (self.heavy && ahead.heavy) || self.touches.meets(&ahead.touches)
    }
}

/// The first job that may start. `jobs` are the unfinished ones in order, with whether they run.
pub fn next_to_start(jobs: &[(bool, &Need)]) -> Option<usize> {
    (0..jobs.len()).find(|&at| {
        let (running, need) = jobs[at];
        let ahead = jobs.iter().enumerate().filter(|(i, (running, _))| *i != at && (*running || *i < at));
        !running && !ahead.into_iter().any(|(_, (_, other))| need.waits_for(other))
    })
}

/// Where a waiting job goes when the person wants it next, if that changes anything. It cannot pass
/// a job that it has a place in common with: the copy of a file has to come before its deletion.
pub fn place_first(jobs: &[(bool, &Need)], at: usize) -> Option<usize> {
    let first = jobs.iter().position(|(running, _)| !running)?;
    let free = !jobs[first..at.max(first)].iter().any(|(_, other)| jobs[at].1.touches.meets(&other.touches));
    (first < at && free).then_some(first)
}

/// Bytes per second over the last seconds.
#[derive(Default)]
pub struct Speed(VecDeque<(Instant, u64)>);

impl Speed {
    const SPAN: Duration = Duration::from_secs(4);

    pub fn note(&mut self, now: Instant, bytes: u64) {
        while self.0.len() > 2 && now - self.0[0].0 > Self::SPAN {
            self.0.pop_front();
        }
        self.0.push_back((now, bytes));
    }

    /// After a pause the time before it does not count.
    pub fn restart(&mut self) {
        self.0.clear();
    }

    /// None until there is enough to go by.
    pub fn per_second(&self) -> Option<u64> {
        let ((start, from), (end, to)) = (self.0.front()?, self.0.back()?);
        let time = (*end - *start).as_secs_f64();
        (time >= 0.8).then(|| ((to - from) as f64 / time) as u64)
    }
}

/// From 0 to 1. By bytes where they are known, because files differ in size.
pub fn part(bytes: u64, total_bytes: Option<u64>, done: usize, total: usize) -> f32 {
    match total_bytes.filter(|all| *all > 0) {
        Some(all) => (bytes as f64 / all as f64).min(1.) as f32,
        None if total > 0 => done as f32 / total as f32,
        None => 0.,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn need(heavy: bool, paths: &[&str]) -> Need {
        Need { heavy, touches: Touches::Paths(paths.iter().map(|p| fold(p)).collect()) }
    }

    #[test]
    fn places_meet_when_one_holds_the_other() {
        let meets = |a: &[&str], b: &[&str]| {
            let (a, b) = (need(false, a).touches, need(false, b).touches);
            assert_eq!(a.meets(&b), b.meets(&a));
            a.meets(&b)
        };
        assert!(meets(&["/a/b"], &["/x", "/A/b"]));
        assert!(meets(&["/a"], &["/a/b/c", "/x"]));
        assert!(meets(&["/"], &["/a"]));
        assert!(meets(&[r"C:\a"], &[r"c:\a\b"]));
        assert!(meets(&[r"C:\"], &[r"C:\a\b"]));
        assert!(!meets(&["/a/b"], &["/a/bc", "/a/b.txt", "/a/a"]));
        assert!(!meets(&[], &["/a"]));
        assert!(need(false, &["/a"]).touches.meets(&Touches::All));
    }

    #[test]
    fn one_copy_at_a_time_and_quick_jobs_beside_it() {
        let copy = need(true, &["/a/x", "/b/x"]);
        let other_copy = need(true, &["/a/y", "/b/y"]);
        let mkdir = need(false, &["/c"]);
        let delete_waiting = need(false, &["/a/y"]);
        let undo = Need { heavy: true, touches: Touches::All };
        assert_eq!(next_to_start(&[]), None);
        assert_eq!(next_to_start(&[(false, &copy), (false, &other_copy)]), Some(0));
        assert_eq!(next_to_start(&[(true, &copy), (false, &other_copy)]), None);
        assert_eq!(next_to_start(&[(true, &copy), (false, &other_copy), (false, &mkdir)]), Some(2));
        // The file is still to be copied.
        assert_eq!(next_to_start(&[(true, &copy), (false, &other_copy), (false, &delete_waiting)]), None);
        assert_eq!(next_to_start(&[(true, &mkdir), (false, &undo)]), None);
        assert_eq!(next_to_start(&[(false, &undo), (false, &mkdir)]), Some(0));
        // A quick job that started first does not hold up a copy elsewhere.
        assert_eq!(next_to_start(&[(false, &copy), (true, &mkdir)]), Some(0));
    }

    #[test]
    fn a_job_passes_only_what_it_has_nothing_in_common_with() {
        let (a, b, c) = (need(true, &["/a"]), need(true, &["/b"]), need(true, &["/c"]));
        let delete_b = need(false, &["/b/x"]);
        assert_eq!(place_first(&[(true, &a), (false, &b), (false, &c)], 2), Some(1));
        assert_eq!(place_first(&[(true, &a), (false, &b), (false, &c)], 1), None);
        assert_eq!(place_first(&[(true, &a), (false, &b), (false, &delete_b)], 2), None);
        assert_eq!(place_first(&[(true, &a)], 0), None);
    }

    #[test]
    fn speed_over_the_last_seconds() {
        let start = Instant::now();
        let mut speed = Speed::default();
        speed.note(start, 0);
        assert_eq!(speed.per_second(), None);
        for tenth in 1..=100u64 {
            // Ten times as fast after five seconds.
            let bytes = if tenth <= 50 { tenth * 10 } else { 500 + (tenth - 50) * 100 };
            speed.note(start + Duration::from_millis(tenth * 100), bytes);
        }
        assert_eq!(speed.per_second(), Some(1000));
        speed.restart();
        assert_eq!(speed.per_second(), None);
    }

    #[test]
    fn progress() {
        assert_eq!(part(50, Some(200), 9, 10), 0.25);
        assert_eq!(part(300, Some(200), 1, 10), 1.);
        assert_eq!(part(0, Some(0), 1, 4), 0.25);
        assert_eq!(part(0, None, 0, 0), 0.);
    }
}
