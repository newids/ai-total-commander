//! Every text the user sees, Korean and English. Taken from i18n.svelte.ts; command titles are in
//! the command registry.
use std::io::ErrorKind;
use std::sync::atomic::{AtomicBool, Ordering};

use cmdr_core::{CoreError, Issue};
use serde::{Deserialize, Serialize};

use crate::format::group;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    #[default]
    Ko,
    En,
}

/// Process-wide, so that `t` works anywhere without a context. Refresh the window after changing it.
static ENGLISH: AtomicBool = AtomicBool::new(false);

pub fn lang() -> Lang {
    if ENGLISH.load(Ordering::Relaxed) { Lang::En } else { Lang::Ko }
}

pub fn set_lang(lang: Lang) {
    ENGLISH.store(lang == Lang::En, Ordering::Relaxed);
}

/// For texts that are not in the table, such as those of a single feature.
pub fn pick<'a>(ko: &'a str, en: &'a str) -> &'a str {
    if lang() == Lang::Ko { ko } else { en }
}

fn lookup(key: &str) -> Option<&'static str> {
    TEXTS.iter().find(|(k, ..)| *k == key).map(|(_, ko, en)| pick(ko, en))
}

/// An unknown key is returned as it is.
pub fn t(key: &str) -> String {
    lookup(key).unwrap_or(key).to_string()
}

pub enum Arg {
    Number(usize),
    Text(String),
}

impl From<usize> for Arg {
    fn from(n: usize) -> Self {
        Self::Number(n)
    }
}
impl From<&str> for Arg {
    fn from(s: &str) -> Self {
        Self::Text(s.into())
    }
}
impl From<String> for Arg {
    fn from(s: String) -> Self {
        Self::Text(s)
    }
}

/// Fills "{name}" placeholders: `tf("confirm.count", &[("n", 3.into())])`. Numbers are grouped.
pub fn tf(key: &str, args: &[(&str, Arg)]) -> String {
    let text = t(key);
    let mut out = String::new();
    let mut rest = text.as_str();
    while let Some((before, after)) = rest.split_once('{') {
        let Some((name, tail)) = after.split_once('}') else { break };
        out.push_str(before);
        match args.iter().find(|(k, _)| *k == name) {
            Some((_, Arg::Number(n))) => out.push_str(&group(*n as u64)),
            Some((_, Arg::Text(s))) => out.push_str(s),
            None => {}
        }
        rest = tail;
    }
    out.push_str(rest);
    out
}

/// Known codes are translated; anything else falls back to the core's own message.
pub fn issue_text(issue: &Issue) -> String {
    lookup(&format!("issue.{}", issue.code)).map_or_else(|| issue.message.clone(), Into::into)
}

/// Why something could not be read.
pub fn core_error(e: &CoreError) -> String {
    let (ko, en) = match e {
        CoreError::NotAnArchive(_) => ("ZIP 파일이 아니거나 파일이 손상되었습니다", "Not a ZIP file, or the file is damaged"),
        CoreError::BadArchive(..) => ("지원하지 않는 방식의 압축 파일입니다", "This kind of archive is not supported"),
        CoreError::Encrypted(_) => ("암호가 걸린 압축 파일은 아직 열 수 없습니다", "Archives with a password cannot be opened yet"),
        CoreError::CloudOnly(_) => ("클라우드에만 있는 파일입니다. 먼저 내려받으세요", "The file is only in the cloud. Download it first"),
        CoreError::SameFolder(_) => ("두 폴더가 같거나, 한 폴더가 다른 폴더 안에 있어 비교할 수 없습니다", "These are the same folder, or one is inside the other"),
        CoreError::Io { source, .. } if matches!(source.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            ("폴더나 파일을 찾을 수 없습니다", "There is no such file or folder")
        }
        CoreError::Io { source, .. } if source.kind() == ErrorKind::PermissionDenied => ("접근 권한이 없습니다", "Access is denied"),
        CoreError::BadPattern(_) => ("정규식이 올바르지 않습니다", "The regular expression is not valid"),
        CoreError::NotAFile(_) => ("파일이 아니라서 내용을 볼 수 없습니다", "Not a file, so there is nothing to show"),
        other => return other.to_string(),
    };
    match e {
        CoreError::Io { path, .. } => format!("{}: {path}", pick(ko, en)),
        CoreError::BadArchive(path, why) => format!("{}: {path} ({why})", pick(ko, en)),
        // The lines before the last one only point at the place.
        CoreError::BadPattern(why) => {
            let why = why.lines().last().unwrap_or_default().trim_start_matches("error: ");
            format!("{} ({why})", pick(ko, en))
        }
        other => match other.to_string().split_once(": ") {
            Some((_, path)) => format!("{}: {path}", pick(ko, en)),
            None => pick(ko, en).to_string(),
        },
    }
}

/// Operation results carry "code: detail" in one string.
pub fn result_text(message: Option<&str>) -> String {
    let message = message.unwrap_or_default();
    let known = message
        .split_once(": ")
        .and_then(|(code, detail)| Some((lookup(&format!("issue.{code}"))?, detail)));
    match known {
        Some((text, detail)) => format!("{text}: {detail}"),
        None => message.to_string(),
    }
}

const TEXTS: &[(&str, &str, &str)] = &[
    ("app.title", "Commander AI", "Commander AI"),
    ("col.name", "이름", "Name"),
    ("col.ext", "확장자", "Ext"),
    ("col.size", "크기", "Size"),
    ("col.date", "수정한 날짜", "Modified"),
    ("list.dir", "폴더", "Folder"),
    ("list.link", "링크", "Link"),
    ("list.up", "상위 폴더", "Parent folder"),
    ("list.empty", "빈 폴더입니다", "This folder is empty"),
    ("list.noMatch", "\"{q}\"와 일치하는 항목이 없습니다. Esc로 필터를 지웁니다.", "Nothing matches \"{q}\". Press Esc to clear the filter."),
    ("list.loading", "읽는 중", "Reading"),
    ("list.filter", "빠른 필터", "Quick filter"),
    ("list.label", "{side} 파일 목록, {path}", "{side} file list, {path}"),
    ("list.selected", "선택됨", "Selected"),
    ("side.left", "왼쪽", "Left"),
    ("side.right", "오른쪽", "Right"),
    ("pane.path", "경로", "Path"),
    ("pane.drives", "드라이브와 위치", "Drives and places"),
    ("pane.newTab", "새 탭", "New tab"),
    ("pane.closeTab", "탭 닫기", "Close tab"),
    ("pane.tabs", "탭", "Tabs"),
    ("pane.listError", "폴더를 열지 못했습니다", "Could not open the folder"),
    ("pane.retry", "다시 시도", "Retry"),
    ("pane.dismiss", "닫기", "Dismiss"),
    ("pane.resize", "열 너비 조절", "Resize column"),
    ("status.selected", "{n}개 선택, {size}", "{n} selected, {size}"),
    ("status.total", "폴더 {d}개, 파일 {f}개", "{d} folders, {f} files"),
    ("status.shown", "{total}개 중 {n}개 표시", "{n} of {total} shown"),
    ("kind.mkdir", "새 폴더", "New folder"),
    ("kind.copy", "복사", "Copy"),
    ("kind.move", "이동", "Move"),
    ("kind.rename", "이름 변경", "Rename"),
    ("kind.extract", "압축 풀기", "Extract"),
    ("kind.pack", "압축하기", "Pack"),
    ("kind.trash", "휴지통으로 이동", "Move to trash"),
    ("mark.mkdir", "새 폴더", "New"),
    ("mark.copy", "복사", "Copied"),
    ("mark.move", "이동", "Moved"),
    ("mark.rename", "이름 변경", "Renamed"),
    ("mark.trash", "휴지통", "Trash"),
    ("mark.conflict", "충돌", "Conflict"),
    ("mark.blocked", "차단", "Blocked"),
    ("mark.excluded", "제외됨", "Excluded"),
    ("mark.existing", "그대로", "Unchanged"),
    ("confirm.count", "항목 {n}개", "{n} item(s)"),
    ("confirm.to", "대상 폴더", "Destination"),
    ("confirm.from", "원본 폴더", "Source"),
    ("confirm.more", "외 {n}개", "and {n} more"),
    ("confirm.conflicts", "충돌 {n}개는 건너뜁니다. 기존 항목을 덮어쓰지 않습니다.", "{n} conflict(s) will be skipped. Nothing is overwritten."),
    ("confirm.blocked", "이 작업은 실행할 수 없습니다", "This operation cannot run"),
    ("confirm.nothing", "실행할 항목이 없습니다. 모두 충돌합니다.", "Nothing left to do. Every item conflicts."),
    ("confirm.highTitle", "한 번 더 확인", "Confirm again"),
    ("confirm.high", "{action}: {n}개 항목이 바뀝니다.", "{action}: {n} item(s) will change."),
    ("confirm.highNote", "위험도가 높은 작업입니다. 개수와 대상이 맞는지 확인하세요.", "This is a high-risk operation. Check the count and the target."),
    ("confirm.trashNote", "작업 기록에서 되돌릴 수 있습니다. 휴지통을 비우면 되돌릴 수 없습니다.", "You can undo this from the history until the trash is emptied."),
    ("confirm.next", "계속", "Continue"),
    ("confirm.run", "{action} 실행 ({n}개)", "{action} ({n})"),
    ("btn.cancel", "취소", "Cancel"),
    ("btn.close", "닫기", "Close"),
    ("btn.ok", "확인", "OK"),
    ("btn.run", "실행", "Run"),
    ("mkdir.title", "새 폴더", "New folder"),
    ("mkdir.label", "폴더 이름", "Folder name"),
    ("mkdir.ok", "만들기", "Create"),
    ("select.title", "패턴으로 선택", "Select by pattern"),
    ("unselect.title", "패턴으로 선택 해제", "Unselect by pattern"),
    ("select.label", "패턴 (예: *.pdf; 보고서*)", "Pattern (for example *.pdf; report*)"),
    ("rename.label", "새 이름", "New name"),
    ("progress.title", "작업 중", "Working"),
    ("progress.stopping", "중단하는 중", "Stopping"),
    ("recover.title", "끝나지 않은 작업", "Unfinished operation"),
    ("recover.run", "{time}에 시작한 작업이 끝나기 전에 앱이 종료되었습니다.", "The app closed before the operation started at {time} had finished."),
    ("recover.undo", "{time}에 시작한 작업을 되돌리던 중에 앱이 종료되었습니다.", "The app closed while the operation started at {time} was being undone."),
    ("recover.counts", "전체 {n}개 중 {done}개를 처리했고 {left}개가 남았습니다.", "{done} of {n} done, {left} left."),
    ("recover.left", "되돌리지 않은 항목이 {left}개 남았습니다.", "{left} item(s) have not been restored yet."),
    ("recover.incomplete", "복사가 끝나지 않은 항목", "Incomplete copy"),
    ("recover.incompleteNote", "계속하거나 되돌리면 이 항목은 휴지통으로 이동합니다.", "It goes to the trash if you continue or undo."),
    ("recover.continue", "남은 작업 미리보기", "Preview the rest"),
    ("recover.takeBack", "처리한 항목 되돌리기", "Undo what was done"),
    ("recover.goOn", "계속 되돌리기", "Go on undoing"),
    ("recover.leave", "그대로 두기", "Leave as is"),
    ("result.stopped", "작업을 중단했습니다", "Stopped"),
    ("result.title", "작업 결과", "Result"),
    ("result.summary", "완료 {done}개, 건너뜀 {skipped}개, 실패 {failed}개", "{done} done, {skipped} skipped, {failed} failed"),
    ("result.undoHint", "{edit.undo}로 되돌리기", "{edit.undo} to undo"),
    ("result.done", "완료", "Done"),
    ("result.skipped", "건너뜀", "Skipped"),
    ("result.failed", "실패", "Failed"),
    ("undo.title", "작업 되돌리기", "Undo operation"),
    ("undo.body", "{time}에 실행한 작업의 {n}개 항목을 원래대로 돌립니다.", "Restores {n} item(s) changed at {time}."),
    ("undo.ok", "되돌리기", "Undo"),
    ("undo.none", "되돌릴 작업이 없습니다", "There is nothing to undo"),
    ("undo.impossible", "마지막 작업은 되돌릴 수 없습니다", "The last operation cannot be undone"),
    ("undo.done", "되돌리기", "Undo"),
    ("history.title", "작업 기록", "History"),
    ("history.empty", "아직 실행한 작업이 없습니다", "No operations yet"),
    ("history.time", "시각", "Time"),
    ("history.origin", "요청", "Origin"),
    ("history.command", "작업", "Operation"),
    ("history.counts", "완료 / 전체", "Done / total"),
    ("history.failed", "실패 {n}", "{n} failed"),
    ("history.state", "상태", "State"),
    ("history.undone", "되돌림", "Undone"),
    ("history.fixed", "되돌릴 수 없음", "Not undoable"),
    ("origin.user", "직접 실행", "User"),
    ("origin.ai", "AI 계획", "AI plan"),
    ("origin.mcp", "외부 에이전트", "External agent"),
    ("view.place", "이동할 위치", "Go to"),
    ("view.placeHint", "0x4B0, 50%", "0x4B0, 50%"),
    ("view.loading", "읽는 중", "Reading"),
    ("mr.title", "여러 이름 바꾸기", "Multi-rename"),
    ("mr.nameMask", "이름 형식", "Name mask"),
    ("mr.extMask", "확장자 형식", "Extension mask"),
    ("mr.hint", "[N] 원래 이름, [E] 확장자, [C] 번호, [Y][M][D] 수정한 연·월·일", "[N] original name, [E] extension, [C] counter, [Y][M][D] date modified"),
    ("mr.search", "찾을 내용", "Search for"),
    ("mr.replace", "바꿀 내용", "Replace with"),
    ("mr.regex", "정규식", "Regular expression"),
    ("mr.caseSensitive", "대소문자 구분", "Case sensitive"),
    ("mr.includeExt", "확장자도 바꾸기", "Include extension"),
    ("mr.case", "대소문자", "Letter case"),
    ("mr.case.keep", "그대로", "Keep"),
    ("mr.case.lower", "소문자", "lower case"),
    ("mr.case.upper", "대문자", "UPPER CASE"),
    ("mr.case.title", "단어 첫 글자 대문자", "Title Case"),
    ("mr.case.extLower", "확장자만 소문자", "Lower-case extension only"),
    ("mr.start", "시작 번호", "Start at"),
    ("mr.step", "간격", "Step"),
    ("mr.digits", "자릿수", "Digits"),
    ("mr.before", "현재 이름", "Current name"),
    ("mr.after", "바뀔 이름", "New name"),
    ("mr.state", "상태", "State"),
    ("mr.noDate", "수정한 날짜를 알 수 없습니다", "The modification date is not known"),
    ("mr.changed", "변경", "Changed"),
    ("mr.same", "그대로", "Unchanged"),
    ("mr.summary", "{n}개 중 {changed}개 변경, 충돌 {bad}개", "{changed} of {n} will change, {bad} conflict(s)"),
    ("mr.badRegex", "정규식이 올바르지 않습니다", "The regular expression is not valid"),
    ("mr.next", "미리보기", "Preview"),
    ("plan.title", "미리보기: 계획 적용 후", "Preview: after the plan"),
    ("plan.virtual", "아직 실행하지 않음", "Not executed yet"),
    ("plan.bar", "작업 계획", "Plan"),
    ("plan.mkdir", "폴더 {n}개 생성", "create {n} folder(s)"),
    ("plan.copy", "항목 {n}개 복사", "copy {n} item(s)"),
    ("plan.move", "항목 {n}개 이동", "move {n} item(s)"),
    ("plan.extract", "항목 {n}개 압축 풀기", "extract {n} item(s)"),
    ("plan.pack", "압축 파일 {n}개 만들기", "make {n} archive(s)"),
    ("plan.rename", "이름 {n}개 변경", "rename {n} item(s)"),
    ("plan.trash", "{n}개 휴지통으로 이동", "trash {n} item(s)"),
    ("plan.noTrash", "삭제 없음", "nothing deleted"),
    ("plan.conflicts", "충돌 {n}개", "{n} conflict(s)"),
    ("plan.noConflicts", "충돌 없음", "no conflicts"),
    ("plan.excluded", "제외 {n}개", "{n} excluded"),
    ("plan.risk.low", "위험도 낮음", "Low risk"),
    ("plan.risk.medium", "위험도 보통", "Medium risk"),
    ("plan.risk.high", "위험도 높음", "High risk"),
    ("plan.asList", "목록으로 보기", "Show as list"),
    ("plan.asTree", "구조로 보기", "Show as tree"),
    ("plan.showExisting", "기존 항목 표시", "Show existing items"),
    ("plan.keys", "Space 제외/포함   ←→ 접기/펼치기   Enter 실행   Esc 취소", "Space exclude/include   ←→ collapse/expand   Enter run   Esc cancel"),
    ("plan.busy", "계획 미리보기를 먼저 실행하거나 취소하세요", "Run or cancel the plan preview first"),
    ("plan.command", "요청", "Request"),
    ("palette.title", "명령 팔레트", "Command palette"),
    ("palette.placeholder", "명령 이름이나 단축키", "Command name or shortcut"),
    ("palette.none", "일치하는 항목이 없습니다", "Nothing matches"),
    ("cmdline.label", "명령줄", "Command line"),
    ("cmdline.placeholder", "cd 경로, ai 요청 또는 명령 이름", "cd path, ai request, or a command name"),
    ("theme.search", "테마 이름 검색", "Search themes"),
    ("theme.problem", "색 테마를 읽지 못해 기본 테마를 씁니다. {e}", "The colour theme cannot be read, so the default one is used. {e}"),
    ("settings.search", "설정 검색", "Search settings"),
    ("meaning.question", "찾을 내용", "What to find"),
    ("meaning.hint", "예: 환불 조건이 나온 계약서", "For example: contracts that say when money is paid back"),
    ("cond.names", "이름 (예: *.pdf; 보고서*)", "Name (for example *.pdf; report*)"),
    ("cond.exclude", "제외할 이름", "Names to leave out"),
    ("cond.min", "최소 크기 (예: 10 MB)", "Smallest size (for example 10 MB)"),
    ("cond.max", "최대 크기", "Largest size"),
    ("cond.from", "수정한 날짜, 시작 (예: 2026-12-01)", "Modified from (for example 2026-12-01)"),
    ("cond.to", "수정한 날짜, 끝", "Modified until"),
    ("rule.name", "규칙 이름", "Name of the rule"),
    ("rule.names", "이름 (예: *.pdf; *회의*)", "Name (for example *.pdf; *meeting*)"),
    ("rule.exclude", "제외할 이름", "Names to leave out"),
    ("rule.days", "지난 날짜(일)", "Days old"),
    ("rule.to", "대상 폴더 (예: 사진/[Y]-[M])", "Folder (for example Pictures/[Y]-[M])"),
    ("ai.request", "요청", "Request"),
    ("ai.address", "주소", "Address"),
    ("ai.model", "모델", "Model"),
    ("ai.key", "API 키", "API key"),
    ("ai.modelSearch", "모델 이름 검색", "Search models"),
    ("ai.logSearch", "기록 검색", "Search the log"),
    ("cmdline.unknown", "알 수 없는 명령: {q}", "Unknown command: {q}"),
    ("compare.left", "왼쪽", "Left"),
    ("compare.right", "오른쪽", "Right"),
    ("compare.hint", "폴더 경로", "Path of a folder"),
    ("search.folder", "찾을 위치", "Search in"),
    ("search.name", "파일 이름", "File name"),
    ("search.nameHint", "이름의 일부 또는 *.docx;*.hwp", "Part of a name, or *.docx;*.txt"),
    ("search.text", "파일 내용", "Text in files"),
    ("search.textHint", "비워 두면 이름만 찾습니다", "Leave empty to search names only"),
    ("extract.target", "압축을 풀 폴더", "Extract to"),
    ("pack.name", "압축 파일 이름 또는 경로", "Name or path of the archive"),
    ("msg.nothing", "대상 항목이 없습니다", "No item to work on"),
    ("msg.oneFolder", "한 폴더의 항목에만 쓸 수 있습니다", "Only works on items of one folder"),
    ("transfer.target", "대상 폴더", "Target folder"),
    ("msg.noFile", "파일에서만 쓸 수 있습니다", "Only works on a file"),
    ("msg.noFiles", "정리할 파일이 없습니다", "There are no files to group"),
    ("msg.opened", "기본 앱으로 열기: {name}", "Opened with the default app: {name}"),
    ("msg.selected", "{n}개 선택", "{n} selected"),
    ("msg.notUndoable", "되돌릴 수 없음", "cannot be undone"),
    ("issue.target_exists", "같은 이름이 이미 있습니다", "An item with this name already exists"),
    ("issue.not_replaced", "새 항목으로 바꾸지 못해 그대로 두었습니다", "Left as it was, because nothing could take its place"),
    ("issue.duplicate_target", "계획 안에서 이름이 겹칩니다", "Two items get the same name"),
    ("issue.source_missing", "원본이 없습니다", "The source no longer exists"),
    ("issue.invalid_name", "사용할 수 없는 이름입니다", "This name is not allowed"),
    ("issue.outside_scope", "허용한 폴더 밖의 경로입니다", "Outside the allowed folders"),
    ("issue.blocked_path", "보호된 경로입니다", "This path is protected"),
    ("issue.root_target", "드라이브 최상위와 홈 폴더 자체는 바꿀 수 없습니다", "A drive root or the home folder itself cannot be changed"),
    ("issue.bad_scope", "이 폴더에서는 AI 계획을 실행할 수 없습니다 (드라이브 최상위, 홈, 시스템 폴더)", "AI plans cannot run here (drive root, home or system folder)"),
    ("issue.into_self", "폴더를 자기 자신 안에 넣을 수 없습니다", "A folder cannot go inside itself"),
    ("issue.rename_parent", "이름 변경은 같은 폴더 안에서만 됩니다", "A rename must stay in the same folder"),
    ("issue.parent_missing", "상위 폴더가 없습니다", "The parent folder no longer exists"),
    ("issue.not_empty", "폴더가 비어 있지 않습니다", "The folder is not empty"),
    ("issue.changed", "그 사이에 내용이 바뀌었습니다", "It changed in the meantime"),
    ("issue.cancelled", "작업을 중단해 실행하지 않았습니다", "Not run because the operation was stopped"),
    ("issue.incomplete", "복사가 끝나지 않았습니다", "The copy is incomplete"),
    ("issue.not_restorable", "휴지통에서 복원할 수 없습니다", "It cannot be restored from the trash"),
    ("issue.link_not_copied", "링크를 복사하지 못했습니다", "The link was not copied"),
    ("issue.left_out", "제외한 항목이 있습니다 (링크, 이름을 쓸 수 없는 항목)", "Some items were left out (links, names that are not allowed)"),
    ("issue.invalid_archive_op", "압축 파일로는 할 수 없는 작업입니다", "This cannot be done with an archive"),
    ("issue.unreachable", "경로에 접근할 수 없습니다", "The path cannot be reached"),
    ("issue.journal_unavailable", "작업 기록을 쓸 수 없습니다", "The journal cannot be written"),
    ("demo.command", "이 폴더의 파일을 확장자별로 정리해 줘", "Group the files in this folder by extension"),
    ("demo.reason", "확장자가 {ext}인 파일", "Files with extension {ext}"),
    ("demo.reasonNone", "확장자가 없는 파일", "Files without an extension"),
    ("demo.noExt", "확장자 없음", "No extension"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_placeholders() {
        assert_eq!(tf("confirm.count", &[("n", 1234.into())]), "항목 1,234개");
        // Inserted text is not expanded again.
        assert_eq!(tf("cmdline.unknown", &[("q", "{q}".into())]), "알 수 없는 명령: {q}");
    }

    #[test]
    fn translates_codes() {
        assert_eq!(result_text(Some("target_exists: C:\\a")), "같은 이름이 이미 있습니다: C:\\a");
        assert_eq!(result_text(Some("C: is gone")), "C: is gone");
        let issue = Issue { op_id: None, code: "x".into(), message: "raw".into() };
        assert_eq!(issue_text(&issue), "raw");
    }

    /// Catches a misspelled key, which would otherwise show up as text in the window.
    #[test]
    fn every_used_key_exists() {
        let calls = regex::Regex::new(r#"\b(?:t|tf)\(\s*"([^"]+)""#).unwrap();
        let mut dirs = vec![std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/src"))];
        while let Some(dir) = dirs.pop() {
            for item in std::fs::read_dir(dir).unwrap() {
                let path = item.unwrap().path();
                if path.is_dir() {
                    dirs.push(path);
                } else {
                    for call in calls.captures_iter(&std::fs::read_to_string(&path).unwrap()) {
                        assert!(lookup(&call[1]).is_some(), "{} in {}", &call[1], path.display());
                    }
                }
            }
        }
    }
}
