//! What can be taken over from wincmd.ini, the settings of Total Commander: the keys in [Shortcuts]
//! and the folders in [DirMenu]. The file is only read.
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::commands::{Command, by_id};

/// Far larger than any real one.
const MAX_BYTES: u64 = 8 * 1024 * 1024;

/// Total Commander's commands that have a counterpart. Those that only resemble one of ours are left
/// out, so that a key never does something else than before.
const COMMANDS: [(&str, &str); 35] = [
    ("cm_List", "file.view"),
    ("cm_ListInternalOnly", "file.view"),
    ("cm_Copy", "file.copy"),
    ("cm_RenMov", "file.move"),
    ("cm_MoveOnly", "file.move"),
    ("cm_RenameOnly", "file.rename"),
    ("cm_RenameSingleFile", "file.rename"),
    ("cm_MultiRenameFiles", "file.multiRename"),
    ("cm_MkDir", "file.mkdir"),
    ("cm_Delete", "file.trash"),
    ("cm_PackFiles", "archive.pack"),
    ("cm_UnpackFiles", "archive.extract"),
    ("cm_SearchFor", "search.files"),
    ("cm_FileSync", "compare.folders"),
    ("cm_SpreadSelection", "select.add"),
    ("cm_ShrinkSelection", "select.remove"),
    ("cm_ExchangeSelection", "select.invert"),
    ("cm_ExchangeSelBoth", "select.invert"),
    ("cm_SelectAll", "select.all"),
    ("cm_SelectAllBoth", "select.all"),
    ("cm_GoToParent", "nav.parent"),
    ("cm_RereadSource", "nav.refresh"),
    ("cm_EditPath", "nav.path"),
    ("cm_LeftOpenDrives", "nav.rootsLeft"),
    ("cm_RightOpenDrives", "nav.rootsRight"),
    ("cm_DirectoryHotlist", "layout.favorites"),
    ("cm_FocusCmdLine", "app.cmdline"),
    ("cm_SrcQuickview", "layout.preview"),
    ("cm_SrcThumbs", "layout.icons"),
    ("cm_SrcLong", "layout.list"),
    ("cm_OpenNewTab", "tab.new"),
    ("cm_CloseCurrentTab", "tab.close"),
    ("cm_SwitchToNextTab", "tab.next"),
    ("cm_CommandBrowser", "app.palette"),
    ("cm_Config", "app.settings"),
];

/// Why a key is not taken over.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KeyProblem {
    /// There is no such command here.
    Command,
    /// The command has parameters, which ours do not take.
    Parameters,
    /// The name of the key is unknown, or depends on the keyboard.
    Key,
    /// The key types a character, which starts the filter here.
    Types,
    /// The key has to keep its meaning: Enter, Esc, Tab, the arrows, Alt+F4.
    Fixed,
    WindowsKey,
    /// An earlier line has the same key.
    Twice,
    /// The key does this already.
    Same,
}

#[derive(Clone, PartialEq, Debug)]
pub struct KeyItem {
    /// As in the file.
    pub key: String,
    pub source: String,
    /// The key as the app names it, and the command it will run. Both are set without a problem.
    pub chord: Option<String>,
    pub command: Option<&'static str>,
    pub problem: Option<KeyProblem>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FolderProblem {
    /// The entry does something else than going to a folder.
    Other,
    /// The path has a variable that is not known here.
    Variable,
    /// Not the full path of a folder on this kind of computer.
    Path,
    Known,
}

#[derive(Clone, PartialEq, Debug)]
pub struct FolderItem {
    /// With the submenus it is in, such as "Work / Reports".
    pub name: String,
    pub path: String,
    pub problem: Option<FolderProblem>,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Import {
    pub keys: Vec<KeyItem>,
    pub folders: Vec<FolderItem>,
    /// Another file that a section is in.
    pub others: Vec<String>,
}

#[derive(Default)]
struct Ini(Vec<(String, Vec<(String, String)>)>);

impl Ini {
    fn parse(bytes: &[u8]) -> Self {
        // Names outside the code page are in UTF-8 in the middle of a file in another encoding.
        let wide = matches!(bytes, [0xFF, 0xFE, ..] | [0xFE, 0xFF, ..]);
        let lines: Vec<String> = if wide {
            let text = cmdr_core::decode_text(bytes, false).unwrap_or_default();
            text.lines().map(String::from).collect()
        } else {
            let lines = bytes.split(|b| matches!(b, b'\n' | b'\r'));
            lines.filter_map(|line| cmdr_core::decode_text(line, false)).collect()
        };
        let mut ini = Self::default();
        for line in lines {
            let line = line.replace('\u{feff}', "");
            let line = line.trim();
            if line.starts_with(';') {
                continue;
            }
            if let Some(name) = line.strip_prefix('[').and_then(|rest| rest.split_once(']')) {
                ini.0.push((name.0.trim().into(), Vec::new()));
            } else if let (Some((key, value)), Some(section)) = (line.split_once('='), ini.0.last_mut()) {
                section.1.push((key.trim().into(), value.trim().into()));
            }
        }
        ini
    }

    /// The lines of a section. Windows reads the first one of that name, whatever its case.
    fn section(&self, name: &str) -> &[(String, String)] {
        self.0.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map_or(&[], |(_, lines)| lines)
    }

    fn get(&self, section: &str, key: &str) -> Option<&str> {
        find(self.section(section), key)
    }
}

fn find<'a>(lines: &'a [(String, String)], key: &str) -> Option<&'a str> {
    lines.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, value)| value.as_str())
}

/// The values of %NAME% in the file.
pub type Variables<'a> = &'a dyn Fn(&str) -> Option<String>;

/// None if a variable is not known.
fn expand(text: &str, variables: Variables) -> Option<String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('%') {
        let (name, after) = after.split_once('%')?;
        out += before;
        out += &if name.is_empty() { "%".into() } else { variables(name)? };
        rest = after;
    }
    Some(out + rest)
}

/// Reads the file, and the ones that its sections are kept in.
pub fn read(path: &Path, variables: Variables, known: &[String]) -> std::io::Result<Import> {
    let ini = Ini::parse(&bytes(path)?);
    let folder = path.parent().unwrap_or(Path::new("")).to_path_buf();
    // The file is in the folder of the program in a portable installation.
    let program = || {
        let here = ["totalcmd64.exe", "totalcmd.exe"].iter().any(|name| folder.join(name).is_file());
        here.then(|| folder.to_string_lossy().into_owned())
    };
    let variables = |name: &str| match variables(name) {
        None if name.eq_ignore_ascii_case("COMMANDER_PATH") => program(),
        value => value,
    };
    let mut others = Vec::new();
    let mut section = |name: &str| -> std::io::Result<Vec<(String, String)>> {
        let other = match ini.get(name, "RedirectSection") {
            None | Some("" | "0") => return Ok(ini.section(name).to_vec()),
            Some("1") => ini.get("Configuration", "AlternateUserIni").unwrap_or_default(),
            Some(file) => file,
        };
        let other = expand(other, &variables).filter(|file| !file.is_empty());
        let other = folder.join(other.ok_or(std::io::ErrorKind::NotFound)?);
        let lines = Ini::parse(&bytes(&other)?).section(name).to_vec();
        let other = other.to_string_lossy().into_owned();
        if !others.contains(&other) {
            others.push(other);
        }
        Ok(lines)
    };
    let (keys, windows, menu) = (section("Shortcuts")?, section("ShortcutsWin")?, section("DirMenu")?);
    Ok(Import { keys: keys_of(&keys, &windows), folders: folders_of(&menu, &variables, known, cfg!(windows)), others })
}

fn bytes(path: &Path) -> std::io::Result<Vec<u8>> {
    let meta = std::fs::metadata(path)?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    std::fs::read(path)
}

fn counterpart(source: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|(name, _)| name.eq_ignore_ascii_case(source)).and_then(|(_, id)| by_id(id))
}

fn keys_of(keys: &[(String, String)], windows: &[(String, String)]) -> Vec<KeyItem> {
    let is_key = |line: &&(String, String)| {
        let name = line.0.to_ascii_lowercase();
        !line.1.is_empty() && name != "redirectsection" && !name.ends_with("_params")
    };
    let mut seen = HashSet::new();
    let plain = keys.iter().filter(is_key).map(|(key, source)| {
        let command = counterpart(source);
        let (chord, mut problem) = match chord(key) {
            Ok(chord) => (Some(chord), None),
            Err(problem) => (None, Some(problem)),
        };
        if command.is_none() {
            problem = Some(KeyProblem::Command);
        } else if find(keys, &format!("{key}_params")).is_some_and(|text| !text.is_empty()) {
            problem = Some(KeyProblem::Parameters);
        }
        if chord.as_ref().is_some_and(|chord| !seen.insert(chord.clone())) {
            problem = Some(KeyProblem::Twice);
        }
        KeyItem { key: key.clone(), source: source.clone(), chord, command: command.map(|c| c.id), problem }
    });
    let windows = windows.iter().filter(is_key).map(|(key, source)| KeyItem {
        key: format!("Win+{key}"),
        source: source.clone(),
        chord: None,
        command: counterpart(source).map(|c| c.id),
        problem: Some(KeyProblem::WindowsKey),
    });
    plain.chain(windows).collect()
}

/// "CS+F5" as "Ctrl+Shift+F5".
fn chord(key: &str) -> Result<String, KeyProblem> {
    let upper = key.to_uppercase();
    let is_modifiers = |text: &str| !text.is_empty() && text.chars().all(|c| "CAS".contains(c));
    let (modifiers, key) = match upper.split_once('+') {
        Some((modifiers, key)) if is_modifiers(modifiers) => (modifiers, key.trim()),
        _ => ("", upper.as_str()),
    };
    let [ctrl, alt, shift] = ['C', 'A', 'S'].map(|c| modifiers.contains(c));
    let name = match key {
        "UP" => "Up",
        "DOWN" => "Down",
        "LEFT" => "Left",
        "RIGHT" => "Right",
        "PGUP" | "PAGEUP" => "PageUp",
        "PGDN" | "PAGEDOWN" => "PageDown",
        "HOME" => "Home",
        "END" => "End",
        "INS" | "INSERT" => "Insert",
        "DEL" | "DELETE" => "Delete",
        "ENTER" | "RETURN" => "Enter",
        "BACKSPACE" | "BKSP" | "BACK" => "Backspace",
        "TAB" => "Tab",
        "SPACE" => "Space",
        "ESC" | "ESCAPE" => "Escape",
        "NUM+" | "NUM +" => "NumAdd",
        "NUM-" | "NUM -" => "NumSubtract",
        "NUM*" | "NUM *" => "NumMultiply",
        "OEM_+" => "=",
        _ => {
            let sign = key.strip_prefix("OEM_").filter(|sign| sign.len() == 1);
            let one = |text: &str| text.len() == 1 && text.as_bytes()[0].is_ascii_alphanumeric();
            let number = key.strip_prefix('F').and_then(|n| n.parse::<u8>().ok());
            match sign {
                Some(sign) => sign,
                None if one(key) || number.is_some_and(|n| (1..=24).contains(&n)) => key,
                None => return Err(KeyProblem::Key),
            }
        }
    };
    let types = name.len() == 1 || name == "Space";
    if types && !ctrl && !alt {
        return Err(KeyProblem::Types);
    }
    // With Shift the key is reported as the character it types, which depends on the keyboard.
    if shift && name.len() == 1 && !name.as_bytes()[0].is_ascii_alphabetic() {
        return Err(KeyProblem::Key);
    }
    let mut chord = String::new();
    for (held, text) in [(ctrl, "Ctrl+"), (alt, "Alt+"), (shift, "Shift+")] {
        if held {
            chord += text;
        }
    }
    chord += name;
    let moves = crate::commands::built_in(&chord).is_some_and(|c| {
        c.id.starts_with("cursor.") || ["app.escape", "nav.open", "pane.switch"].contains(&c.id)
    });
    let fixed = ["Left", "Right", "Alt+F4", "Alt+Tab", "Alt+Escape", "Ctrl+Escape", "Ctrl+Alt+Delete"];
    if moves || fixed.contains(&chord.as_str()) { Err(KeyProblem::Fixed) } else { Ok(chord) }
}

fn folders_of(lines: &[(String, String)], variables: Variables, known: &[String], windows: bool) -> Vec<FolderItem> {
    let number = |(key, _): &(String, String)| key.to_ascii_lowercase().strip_prefix("menu")?.parse::<u32>().ok();
    let mut entries: Vec<_> = lines.iter().filter_map(|line| Some((number(line)?, line.1.as_str()))).collect();
    entries.sort_by_key(|(n, _)| *n);
    entries.dedup_by_key(|(n, _)| *n);
    let same = |path: &str| if windows { path.to_lowercase() } else { path.to_string() };
    let mut seen: HashSet<String> = known.iter().map(|path| same(path)).collect();
    let mut menus: Vec<String> = Vec::new();
    let mut folders = Vec::new();
    for (n, title) in entries {
        match title {
            "--" => drop(menus.pop()),
            "-" | "" => {}
            _ if title.starts_with('-') => menus.push(plain(&title[1..])),
            _ => {
                let command = find(lines, &format!("cmd{n}")).unwrap_or_default();
                let (path, mut problem) = match folder(command, variables, windows) {
                    Ok(path) => (path, None),
                    Err(problem) => (command.to_string(), Some(problem)),
                };
                if problem.is_none() && !seen.insert(same(&path)) {
                    problem = Some(FolderProblem::Known);
                }
                let name = menus.iter().cloned().chain([plain(title)]).collect::<Vec<_>>().join(" / ");
                folders.push(FolderItem { name, path, problem });
            }
        }
    }
    folders
}

/// Without the "&" before the letter that chooses an entry.
fn plain(title: &str) -> String {
    title.replace("&&", "\0").replace('&', "").replace('\0', "&").trim().to_string()
}

/// The folder of "cd C:\Work".
fn folder(command: &str, variables: Variables, windows: bool) -> Result<String, FolderProblem> {
    let is_cd = command.get(..2).is_some_and(|cd| cd.eq_ignore_ascii_case("cd"));
    let rest = command.get(2..).filter(|rest| is_cd && rest.starts_with([' ', '\t', '"'])).ok_or(FolderProblem::Other)?;
    let path = expand(rest.trim().trim_matches('"').trim(), variables).ok_or(FolderProblem::Variable)?;
    let path = if windows { path.replace('/', "\\") } else { path };
    let separator = if windows { '\\' } else { '/' };
    let (root, rest) = match path.as_bytes() {
        [b'/', ..] if !windows => path.split_at(1),
        [drive, b':'] if windows && drive.is_ascii_alphabetic() => return Ok(path + "\\"),
        [drive, b':', b'\\', ..] if windows && drive.is_ascii_alphabetic() => path.split_at(3),
        // Three are the start of a plugin, "?" and "." that of a device.
        [b'\\', b'\\', next, ..] if windows && !b"\\?.".contains(next) && path[2..].contains('\\') => path.split_at(2),
        _ => return Err(FolderProblem::Path),
    };
    let rest = rest.trim_end_matches(separator);
    let bad = |part: &str| part.is_empty() || part == "." || part == ".." || part.contains(['*', '?']);
    if !rest.is_empty() && rest.split(separator).any(bad) {
        return Err(FolderProblem::Path);
    }
    Ok(format!("{root}{rest}"))
}

/// Where the file may be, the most likely place first. Empty when there is none.
pub fn locations(variables: Variables) -> Vec<PathBuf> {
    let mut all = Vec::new();
    all.extend(variables("COMMANDER_INI").map(PathBuf::from));
    #[cfg(windows)]
    for root in [windows_registry::CURRENT_USER, windows_registry::LOCAL_MACHINE] {
        let Ok(key) = root.open(r"Software\Ghisler\Total Commander") else { continue };
        let program = key.get_string("InstallDir").ok().and_then(|dir| expand(&dir, variables)).map(PathBuf::from);
        if let Some(file) = key.get_string("IniFileName").ok().and_then(|file| expand(&file, variables)) {
            // A bare name is in the folder of Windows, and ".\" is the one of the program.
            let base = if file.contains('\\') { program.clone() } else { variables("SystemRoot").map(PathBuf::from) };
            all.extend(base.map(|base| base.join(file.trim_start_matches(r".\"))).filter(|path| path.is_absolute()));
        }
        all.extend(program.map(|dir| dir.join("wincmd.ini")));
    }
    all.extend(variables("APPDATA").map(|dir| Path::new(&dir).join("GHISLER").join("wincmd.ini")));
    all.retain(|path| path.is_file());
    all
}

/// The variables of Windows, and the folder of Total Commander.
pub fn variable(name: &str) -> Option<String> {
    if name.contains(['=', '\0']) {
        return None;
    }
    let value = std::env::var(name).ok().filter(|value| !value.is_empty());
    #[cfg(windows)]
    if value.is_none() && name.eq_ignore_ascii_case("COMMANDER_PATH") {
        let key = windows_registry::CURRENT_USER.open(r"Software\Ghisler\Total Commander").ok()?;
        return key.get_string("InstallDir").ok().filter(|dir| !dir.contains('%'));
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none(_: &str) -> Option<String> {
        None
    }

    fn keys(text: &str) -> Vec<KeyItem> {
        let ini = Ini::parse(text.as_bytes());
        keys_of(ini.section("Shortcuts"), ini.section("ShortcutsWin"))
    }

    #[test]
    fn counterparts_exist() {
        for (name, id) in COMMANDS {
            assert!(by_id(id).is_some(), "{name}: {id}");
        }
    }

    #[test]
    fn names_of_keys() {
        for (key, expected) in [
            ("F2", "F2"),
            ("CAS+F12", "Ctrl+Alt+Shift+F12"),
            ("SC+a", "Ctrl+Shift+A"),
            ("A+A", "Alt+A"),
            ("C+C", "Ctrl+C"),
            ("C+PGDN", "Ctrl+PageDown"),
            ("CA+LEFT", "Ctrl+Alt+Left"),
            ("NUM+", "NumAdd"),
            ("S+NUM*", "Shift+NumMultiply"),
            ("C+OEM_,", "Ctrl+,"),
            ("C+OEM_+", "Ctrl+="),
            ("C+1", "Ctrl+1"),
            ("INS", "Insert"),
        ] {
            assert_eq!(chord(key).as_deref(), Ok(expected), "{key}");
        }
        for (key, problem) in [
            ("N", KeyProblem::Types),
            ("S+Z", KeyProblem::Types),
            ("S+OEM_+", KeyProblem::Types),
            ("SPACE", KeyProblem::Types),
            ("CS+1", KeyProblem::Key),
            ("C+OEM_102", KeyProblem::Key),
            ("F99", KeyProblem::Key),
            ("C+", KeyProblem::Key),
            ("", KeyProblem::Key),
            ("ENTER", KeyProblem::Fixed),
            ("ESC", KeyProblem::Fixed),
            ("TAB", KeyProblem::Fixed),
            ("DOWN", KeyProblem::Fixed),
            ("LEFT", KeyProblem::Fixed),
            ("A+F4", KeyProblem::Fixed),
        ] {
            assert_eq!(chord(key), Err(problem), "{key}");
        }
    }

    #[test]
    fn reads_keys() {
        let found = keys(
            "[Configuration]\nF1=cm_Copy\n[shortcuts]\n; C+X=cm_Copy\nF2=cm_RenameOnly\nA+A= cm_SwitchDirSort\n\
             C+F = cm_searchfor\nC+W=cm_Copy\nC+W_params=x\nS+C+F5=em_Mine\nF2=cm_Copy\nF3=\n[ShortcutsWin]\nF=cm_SearchFor\n",
        );
        let short: Vec<_> = found.iter().map(|k| (k.key.as_str(), k.command, k.problem)).collect();
        assert_eq!(
            short,
            [
                ("F2", Some("file.rename"), None),
                ("A+A", None, Some(KeyProblem::Command)),
                ("C+F", Some("search.files"), None),
                ("C+W", Some("file.copy"), Some(KeyProblem::Parameters)),
                ("S+C+F5", None, Some(KeyProblem::Command)),
                ("F2", Some("file.copy"), Some(KeyProblem::Twice)),
                ("Win+F", Some("search.files"), Some(KeyProblem::WindowsKey)),
            ]
        );
    }

    #[test]
    fn reads_folders() {
        let text = "[DirMenu]\nmenu1=&Downloads\ncmd1=cd \"c:\\Down loads\\\"\nmenu2=-\nmenu3=-Work && play\nmenu4=-&Deep\n\
             menu5=NAS\ncmd5=cd \\\\10.1.1.1\\share\\x\npath5=c:\\\nmenu6=--\nmenu7=Root\ncmd7=CD d:\nmenu8=--\n\
             menu10=Shell\ncmd10=\"powershell.exe \"\nmenu9=Var\ncmd9=cd %HOME%/a\nmenu11=Lost\ncmd11=cd %$X%\\a\n\
             menu12=Again\ncmd12=cd C:\\down loads\nmenu13=Plugin\ncmd13=cd \\\\\\Registry\nmenu14=Icons\ncmd14=cd c:\\a\\*.ico\n\
             menu15=Up\ncmd15=cd c:\\a\\..\\b\nmenu16=Dir\ncmd16=cdrom\n";
        let ini = Ini::parse(text.as_bytes());
        let home = |name: &str| (name == "HOME").then(|| "C:\\Users\\x".to_string());
        let found = folders_of(ini.section("DirMenu"), &home, &["D:\\".into()], true);
        let short: Vec<_> = found.iter().map(|f| (f.name.as_str(), f.path.as_str(), f.problem)).collect();
        assert_eq!(
            short,
            [
                ("Downloads", r"c:\Down loads", None),
                ("Work & play / Deep / NAS", r"\\10.1.1.1\share\x", None),
                ("Work & play / Root", r"d:\", Some(FolderProblem::Known)),
                ("Var", r"C:\Users\x\a", None),
                ("Shell", "\"powershell.exe \"", Some(FolderProblem::Other)),
                ("Lost", r"cd %$X%\a", Some(FolderProblem::Variable)),
                ("Again", r"C:\down loads", Some(FolderProblem::Known)),
                ("Plugin", r"cd \\\Registry", Some(FolderProblem::Path)),
                ("Icons", r"cd c:\a\*.ico", Some(FolderProblem::Path)),
                ("Up", r"cd c:\a\..\b", Some(FolderProblem::Path)),
                ("Dir", "cdrom", Some(FolderProblem::Other)),
            ]
        );
        assert_eq!(folder("cd /home/x/", &none, false).as_deref(), Ok("/home/x"));
        assert_eq!(folder("cd /", &none, false).as_deref(), Ok("/"));
        assert_eq!(folder(r"cd c:\x", &none, false), Err(FolderProblem::Path));
    }

    #[test]
    fn variables_in_paths() {
        let one = |name: &str| (name == "A").then(|| "x".to_string());
        assert_eq!(expand("%A%\\100%%", &one).as_deref(), Some("x\\100%"));
        assert_eq!(expand("%B%", &one), None);
        assert_eq!(expand("50%", &one), None);
    }

    #[test]
    fn encodings() {
        // "한글" in CP949, then the same in UTF-8 after a byte order mark in the same file.
        let mut bytes = b"[DirMenu]\r\nmenu1=".to_vec();
        bytes.extend([0xC7, 0xD1, 0xB1, 0xDB]);
        bytes.extend("\r\nmenu2=\u{feff}한글\r\n".as_bytes());
        let ini = Ini::parse(&bytes);
        assert_eq!((ini.get("DirMenu", "menu1"), ini.get("dirmenu", "MENU2")), (Some("한글"), Some("한글")));
        let wide: Vec<u8> = "\u{feff}[a]\r\nb=한글".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(Ini::parse(&wide).get("a", "b"), Some("한글"));
    }

    #[test]
    fn sections_in_other_files() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        let main = "[Configuration]\nAlternateUserIni=user.ini\n[Shortcuts]\nRedirectSection=1\n[DirMenu]\nRedirectSection=%D%\\menu.ini\n";
        let main = if cfg!(windows) { main.to_string() } else { main.replace('\\', "/") };
        std::fs::write(at("wincmd.ini"), &main).unwrap();
        std::fs::write(at("user.ini"), "[Shortcuts]\nF2=cm_RenameOnly\n").unwrap();
        let here = dir.path().to_string_lossy().into_owned();
        let variables = |name: &str| (name == "D").then(|| here.clone());
        let missing = read(&at("wincmd.ini"), &variables, &[]).unwrap_err();
        assert_eq!(missing.kind(), std::io::ErrorKind::NotFound);
        std::fs::write(at("menu.ini"), format!("[DirMenu]\nmenu1=Here\ncmd1=cd {here}\n")).unwrap();
        let found = read(&at("wincmd.ini"), &variables, &[]).unwrap();
        assert_eq!((found.keys.len(), found.folders.len(), found.others.len()), (1, 1, 2));
        assert_eq!(found.folders[0], FolderItem { name: "Here".into(), path: here.clone(), problem: None });
        assert_eq!(std::fs::read_to_string(at("wincmd.ini")).unwrap(), main);
    }
}
