//! What to do with the differences between two folders. Logic without a window; see
//! `features/compare.rs`.
use cmdr_core::{ItemKind, Likeness, OpKind, Operation, Pair, Side};

use crate::i18n::pick;
use crate::plan::op;

/// What is proposed for all differences. The person can change it for each.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Mode {
    /// The newer file goes to the other side, and so does what is missing there.
    #[default]
    Both,
    /// Brings the right one up to date, without removing anything.
    Update,
    /// Makes the right one like the left one.
    Mirror,
}

impl Mode {
    pub const ALL: [Self; 3] = [Self::Both, Self::Update, Self::Mirror];

    pub fn label(self) -> &'static str {
        match self {
            Self::Both => pick("양쪽 모두 최신으로", "Update both"),
            Self::Update => pick("오른쪽만 최신으로", "Update the right one"),
            Self::Mirror => pick("오른쪽을 왼쪽과 똑같이", "Make the right one like the left"),
        }
    }

    pub fn explain(self) -> &'static str {
        match self {
            Self::Both => pick(
                "한쪽에만 있거나 더 최신인 항목을 반대쪽으로 복사합니다. 어느 쪽이 최신인지 알 수 없으면 건너뜁니다.",
                "Copies what is missing or newer to the other side. Skips items when it is not clear which one is newer.",
            ),
            Self::Update => pick(
                "왼쪽에만 있거나 왼쪽이 더 최신인 항목을 오른쪽으로 복사합니다. 오른쪽에만 있는 항목은 그대로 둡니다.",
                "Copies what is missing on the right or newer on the left. Leaves what is only on the right.",
            ),
            Self::Mirror => pick(
                "다른 항목을 모두 왼쪽 것으로 바꾸고, 오른쪽에만 있는 항목은 휴지통으로 옮깁니다.",
                "Replaces all that differs with the left one, and moves what is only on the right to the trash.",
            ),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Skip,
    ToRight,
    ToLeft,
    TrashLeft,
    TrashRight,
}

impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Self::Skip => pick("건너뛰기", "Skip"),
            Self::ToRight => pick("오른쪽으로", "To the right"),
            Self::ToLeft => pick("왼쪽으로", "To the left"),
            Self::TrashLeft | Self::TrashRight => pick("휴지통으로", "To the trash"),
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Skip => "excluded",
            Self::ToRight => "move",
            Self::ToLeft => "move-left",
            Self::TrashLeft | Self::TrashRight => "trash",
        }
    }
}

/// The actions that make sense, in the order a click goes through them. Skipping is the first one.
pub fn choices(pair: &Pair) -> Vec<Action> {
    let skip = Action::Skip;
    let ok = |side: &Side| match side.kind {
        ItemKind::Other => false,
        // One that could not be read.
        ItemKind::Folder => pair.state != Likeness::Unknown,
        ItemKind::File | ItemKind::Link => true,
    };
    match (&pair.on_left, &pair.on_right) {
        _ if pair.state == Likeness::Same => vec![skip],
        (Some(a), Some(b)) if ok(a) && ok(b) => vec![skip, Action::ToRight, Action::ToLeft],
        (Some(a), None) if ok(a) => vec![skip, Action::ToRight, Action::TrashLeft],
        (None, Some(b)) if ok(b) => vec![skip, Action::ToLeft, Action::TrashRight],
        _ => vec![skip],
    }
}

pub fn propose(mode: Mode, pair: &Pair) -> Action {
    use Likeness::{Clash, Different, LeftNewer, OnlyLeft, OnlyRight, RightNewer, Same, Unknown};
    let action = match (mode, pair.state) {
        (_, Same | Unknown) => Action::Skip,
        (_, OnlyLeft | LeftNewer) => Action::ToRight,
        (Mode::Both, OnlyRight | RightNewer) => Action::ToLeft,
        (Mode::Mirror, OnlyRight) => Action::TrashRight,
        (Mode::Mirror, RightNewer | Different | Clash) => Action::ToRight,
        (Mode::Both | Mode::Update, _) => Action::Skip,
    };
    if choices(pair).contains(&action) { action } else { Action::Skip }
}

/// Whether a newer file would be replaced by an older one.
pub fn replaces_newer(pair: &Pair, action: Action) -> bool {
    matches!(
        (pair.state, action),
        (Likeness::RightNewer, Action::ToRight) | (Likeness::LeftNewer, Action::ToLeft)
    )
}

/// What is in the way goes to the trash first; the copy then takes its place.
pub fn operations<'a>(chosen: impl Iterator<Item = (&'a Pair, Action)>) -> Vec<Operation> {
    let mut ops = Vec::new();
    for (pair, action) in chosen {
        let (left, right) = ((&pair.left, pair.on_left), (&pair.right, pair.on_right));
        let (from, to) = match action {
            Action::Skip => continue,
            Action::ToRight => (Some(left), right),
            Action::ToLeft => (Some(right), left),
            Action::TrashLeft => (None, left),
            Action::TrashRight => (None, right),
        };
        if let (path, Some(side)) = to {
            let reason = from.map(|_| pick("새 항목으로 바꾸기 위해 옮김", "Makes room for the new one").to_string());
            let trash = op(OpKind::Trash, Some(path), None);
            // What the person decided about. Anything else there by now is left alone.
            ops.push(Operation { reason, source_stat: side.stat, ..trash });
        }
        if let Some((path, side)) = from {
            let copy = op(OpKind::Copy, Some(path), Some(to.0.clone()));
            ops.push(Operation { source_stat: side.and_then(|side| side.stat), ..copy });
        }
    }
    ops
}

#[cfg(test)]
mod tests {
    use cmdr_core::SourceStat;

    use super::*;

    fn pair(state: Likeness, left: Option<ItemKind>, right: Option<ItemKind>) -> Pair {
        let side = |kind, size| Side {
            kind,
            stat: (kind == ItemKind::File).then_some(SourceStat { size, mtime_ns: Some(0) }),
            online_only: false,
        };
        Pair {
            path: "x".into(),
            left: "/l/x".into(),
            right: "/r/x".into(),
            on_left: left.map(|kind| side(kind, 1)),
            on_right: right.map(|kind| side(kind, 2)),
            state,
        }
    }

    #[test]
    fn modes_propose() {
        use Action::{Skip, ToLeft, ToRight, TrashRight};
        use ItemKind::{File, Folder};
        let f = Some(File);
        for (pair, expected) in [
            (pair(Likeness::Same, f, f), [Skip; 3]),
            (pair(Likeness::LeftNewer, f, f), [ToRight; 3]),
            (pair(Likeness::RightNewer, f, f), [ToLeft, Skip, ToRight]),
            (pair(Likeness::Different, f, f), [Skip, Skip, ToRight]),
            (pair(Likeness::OnlyLeft, Some(Folder), None), [ToRight; 3]),
            (pair(Likeness::OnlyRight, None, f), [ToLeft, Skip, TrashRight]),
            (pair(Likeness::Clash, f, Some(Folder)), [Skip, Skip, ToRight]),
            (pair(Likeness::Unknown, f, f), [Skip; 3]),
            (pair(Likeness::Clash, f, Some(ItemKind::Other)), [Skip; 3]),
            (pair(Likeness::OnlyLeft, Some(ItemKind::Other), None), [Skip; 3]),
        ] {
            assert_eq!(Mode::ALL.map(|mode| propose(mode, &pair)), expected, "{pair:?}");
        }
        // Folders that could not be read are never touched.
        assert_eq!(choices(&pair(Likeness::Unknown, Some(Folder), Some(Folder))), [Skip]);
    }

    #[test]
    fn replacing_trashes_first() {
        let f = Some(ItemKind::File);
        let newer = pair(Likeness::LeftNewer, f, f);
        let ops = operations([(&newer, Action::ToRight)].into_iter());
        assert_eq!((ops[0].kind, ops[0].source.as_deref()), (OpKind::Trash, Some("/r/x")));
        assert_eq!(ops[0].source_stat.unwrap().size, 2);
        assert_eq!((ops[1].kind, ops[1].source.as_deref()), (OpKind::Copy, Some("/l/x")));
        assert_eq!((ops[1].target.as_deref(), ops[1].source_stat.unwrap().size), (Some("/r/x"), 1));

        assert!(!replaces_newer(&newer, Action::ToRight));
        assert!(replaces_newer(&newer, Action::ToLeft));

        let only = pair(Likeness::OnlyRight, None, f);
        let kinds = |action| operations([(&only, action)].into_iter()).iter().map(|o| o.kind).collect::<Vec<_>>();
        assert_eq!(kinds(Action::ToLeft), [OpKind::Copy]);
        assert_eq!(kinds(Action::TrashRight), [OpKind::Trash]);
        assert!(kinds(Action::Skip).is_empty());
    }
}
