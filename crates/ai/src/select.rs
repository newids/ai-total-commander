//! From a sentence such as "PDFs of this month over 10 MB" to conditions. Only the sentence and the
//! date are sent, nothing about the files. The app shows the conditions and applies them itself, so
//! the same conditions always find the same files.
use jiff::civil::Date;
use serde::Deserialize;
use serde_json::json;

use crate::{Error, Request, json_part, note};

const MAX_PATTERNS: usize = 100;

const SYSTEM: &str = "\
You turn a request into conditions that pick items in a folder of a file manager. The person checks \
the conditions before they are used. You do not see the files.

The message is a JSON object. `request` is what the person wants, `today` is the date and weekday. \
Answer with:
- `names`: patterns for the name, with * and ?. An item fits if one of them matches the whole name, \
upper and lower case alike. For a kind of file list its common extensions, such as \"*.jpg\". For a \
word in the name write \"*word*\". Empty if any name is fine.
- `exclude`: patterns for names that must not be picked. Usually empty.
- `kind`: \"file\", \"folder\" or \"any\". Use \"file\" if the request is about a kind of file or a size.
- `min_bytes`, `max_bytes`: the size, or null. 1 KB is 1024 bytes.
- `from`, `to`: the first and last day of the modification date as YYYY-MM-DD, both included, or null. \
Weeks begin on Monday.
- `unsupported`: null, or one plain sentence in the language of the request about what these \
conditions cannot express, such as the contents of files. Still fill in the rest.";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemKind {
    #[default]
    Any,
    File,
    Folder,
}

/// None and empty fields set no condition.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Conditions {
    pub names: Vec<String>,
    pub exclude: Vec<String>,
    pub kind: ItemKind,
    pub min_bytes: Option<u64>,
    pub max_bytes: Option<u64>,
    /// Modification date, both days included.
    pub from: Option<Date>,
    pub to: Option<Date>,
    /// What the request asks for besides, in the words of the model.
    pub unsupported: Option<String>,
}

impl Conditions {
    /// Everything would fit.
    pub fn is_empty(&self) -> bool {
        let rest = Self {
            unsupported: self.unsupported.clone(),
            ..Self::default()
        };
        *self == rest
    }
}

#[derive(Deserialize)]
struct Answer {
    names: Vec<String>,
    exclude: Vec<String>,
    kind: ItemKind,
    min_bytes: Option<u64>,
    max_bytes: Option<u64>,
    from: Option<String>,
    to: Option<String>,
    unsupported: Option<String>,
}

pub fn request(text: &str) -> Request {
    let patterns = json!({ "type": "array", "items": { "type": "string" } });
    let number = json!({ "type": ["integer", "null"] });
    let string = json!({ "type": ["string", "null"] });
    let schema = json!({
        "type": "object",
        "properties": {
            "names": patterns,
            "exclude": patterns,
            "kind": { "type": "string", "enum": ["any", "file", "folder"] },
            "min_bytes": number,
            "max_bytes": number,
            "from": string,
            "to": string,
            "unsupported": string,
        },
        "required": ["names", "exclude", "kind", "min_bytes", "max_bytes", "from", "to", "unsupported"],
        "additionalProperties": false,
    });
    let today = jiff::Zoned::now();
    Request {
        system: SYSTEM.to_string(),
        content: format!(
            "{{\n\"request\": {},\n\"today\": \"{}\"\n}}",
            json!(text.trim()),
            today.strftime("%Y-%m-%d %A"),
        ),
        schema: Some(("conditions", schema)),
        max_tokens: 8_000,
    }
}

pub fn conditions(answer: &str) -> Result<Conditions, Error> {
    let answer: Answer =
        serde_json::from_str(json_part(answer)).map_err(|e| Error::BadReply(e.to_string()))?;
    let day = |text: Option<String>| match text.as_deref().map(str::trim) {
        None | Some("") => Ok(None),
        Some(text) => text
            .parse::<Date>()
            .map(Some)
            .map_err(|_| Error::BadReply(text.chars().take(40).collect())),
    };
    Ok(Conditions {
        names: patterns(answer.names),
        exclude: patterns(answer.exclude),
        kind: answer.kind,
        min_bytes: answer.min_bytes.filter(|&n| n > 0),
        max_bytes: answer.max_bytes,
        from: day(answer.from)?,
        to: day(answer.to)?,
        unsupported: note(answer.unsupported),
    })
}

/// The app writes them in one line, separated by ";" or ",", so those become "any one character".
/// "*" alone is no condition, and it would make the other patterns pointless.
fn patterns(all: Vec<String>) -> Vec<String> {
    let all: Vec<String> = all
        .iter()
        .map(|p| p.trim().replace([';', ','], "?"))
        .filter(|p| !p.is_empty() && !p.chars().any(char::is_control))
        .take(MAX_PATTERNS)
        .collect();
    if all.iter().any(|p| p.chars().all(|c| c == '*')) {
        return Vec::new();
    }
    all
}
