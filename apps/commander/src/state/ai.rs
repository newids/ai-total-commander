//! Settings of the AI features, and the texts for what can go wrong. Keys are not here but in the
//! credential store of the system.
use std::collections::BTreeMap;

use cmdr_ai::{Address, Error, Provider, Reach, Service};
use serde::{Deserialize, Serialize};

use crate::i18n::pick;

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AiSettings {
    /// Off until the person turns it on. Nothing is sent or read before that.
    pub enabled: bool,
    /// Only servers on this computer.
    pub offline: bool,
    /// Answers requests.
    #[serde(flatten)]
    pub chat: Place,
    /// Makes vectors of texts, for finding documents by meaning.
    #[serde(deserialize_with = "embedding")]
    pub embedding: Place,
}

/// Never a provider without such models, also if the file leaves it out.
fn embedding<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Place, D::Error> {
    let mut place = Place::deserialize(from)?;
    if !Purpose::Embedding.providers().contains(&place.provider) {
        place.provider = Provider::OpenAi;
    }
    Ok(place)
}

impl Default for AiSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            offline: false,
            chat: Place::default(),
            // Anthropic has no model for this.
            embedding: Place { provider: Provider::OpenAi, ..Place::default() },
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Purpose {
    Chat,
    Embedding,
}

impl Purpose {
    pub fn providers(self) -> &'static [Provider] {
        match self {
            Self::Chat => &Provider::ALL,
            Self::Embedding => &[Provider::OpenAi, Provider::Compatible],
        }
    }
}

/// Where a model is.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Place {
    pub provider: Provider,
    /// Of [`Provider::Compatible`]. The others have a fixed one.
    pub address: String,
    /// Keyed by [`provider_key`].
    pub models: BTreeMap<String, String>,
}

impl Default for Place {
    fn default() -> Self {
        Self {
            provider: Provider::default(),
            address: Provider::Compatible.default_address().into(),
            models: BTreeMap::new(),
        }
    }
}

impl Place {
    pub fn model(&self) -> &str {
        self.models.get(provider_key(self.provider)).map_or("", String::as_str)
    }

    fn service(&self, offline: bool) -> Result<Service, Error> {
        let fixed = self.provider != Provider::Compatible;
        let address = Address::parse(if fixed { self.provider.default_address() } else { &self.address })?;
        address.check(offline, false)?;
        let model = self.model().to_string();
        if model.is_empty() {
            return Err(Error::NoModel);
        }
        Ok(Service { provider: self.provider, address, model })
    }
}

impl AiSettings {
    pub fn place(&self, purpose: Purpose) -> &Place {
        match purpose {
            Purpose::Chat => &self.chat,
            Purpose::Embedding => &self.embedding,
        }
    }

    pub fn place_mut(&mut self, purpose: Purpose) -> &mut Place {
        match purpose {
            Purpose::Chat => &mut self.chat,
            Purpose::Embedding => &mut self.embedding,
        }
    }

    pub fn service(&self, purpose: Purpose) -> Result<Service, Error> {
        self.place(purpose).service(self.offline)
    }
}

pub fn provider_key(provider: Provider) -> &'static str {
    match provider {
        Provider::Anthropic => "anthropic",
        Provider::OpenAi => "openai",
        Provider::Compatible => "compatible",
    }
}

pub fn provider_name(provider: Provider) -> &'static str {
    match provider {
        Provider::Anthropic => "Anthropic",
        Provider::OpenAi => "OpenAI",
        Provider::Compatible => pick("OpenAI 호환 서버", "OpenAI-compatible"),
    }
}

/// Where the provider says what it does with the data.
pub fn policy(provider: Provider) -> Option<&'static str> {
    match provider {
        Provider::Anthropic => Some("https://www.anthropic.com/legal/privacy"),
        Provider::OpenAi => Some("https://openai.com/policies/privacy-policy/"),
        Provider::Compatible => None,
    }
}

pub fn reach_text(reach: Reach) -> &'static str {
    match reach {
        Reach::ThisComputer => pick("이 컴퓨터", "this computer"),
        Reach::LocalNetwork => pick("내부 네트워크", "local network"),
        Reach::Internet => pick("인터넷", "internet"),
    }
}

pub fn error_text(error: &Error) -> String {
    let with = |text: &str, detail: &str| if detail.is_empty() { text.to_string() } else { format!("{text}: {detail}") };
    let text = match error {
        Error::Address => pick("주소를 읽을 수 없습니다. https://로 시작하는 주소를 입력하세요", "Not an address. Enter one that begins with https://"),
        Error::NotEncrypted => pick(
            "인터넷에 있는 서버에는 https 주소만 쓸 수 있습니다",
            "A server on the internet needs an https address",
        ),
        Error::KeyInTheClear => pick(
            "암호화되지 않은 주소로는 API 키를 보내지 않습니다. https 주소를 쓰거나 키를 지우세요",
            "API keys are not sent to an address without encryption. Use https or delete the key",
        ),
        Error::Offline => pick(
            "오프라인 모드에서는 이 컴퓨터의 서버만 쓸 수 있습니다",
            "In offline mode only servers on this computer can be used",
        ),
        Error::NoModel => pick("모델을 선택하세요", "Choose a model"),
        Error::NoKey => pick("API 키가 없습니다", "There is no API key"),
        Error::NoEmbeddings => pick(
            "이 제공자에는 임베딩 모델이 없습니다",
            "This provider has no embedding models",
        ),
        Error::Key => pick("제공자가 API 키를 거절했습니다", "The provider refused the API key"),
        Error::Billing(e) => return with(pick("사용 한도 또는 결제 문제입니다", "A problem with credit or billing"), e),
        Error::Forbidden(e) => return with(pick("이 키로는 쓸 수 없습니다", "Not allowed with this key"), e),
        Error::NotFound(e) => return with(pick("모델 또는 주소를 찾을 수 없습니다", "Model or address not found"), e),
        Error::TooLarge => pick("요청이 너무 큽니다. 항목을 줄이세요", "The request is too large. Use fewer items"),
        Error::RateLimited => pick("요청이 너무 잦습니다. 잠시 후 다시 시도하세요", "Too many requests. Try again later"),
        Error::Unavailable(status) => {
            return format!("{} (HTTP {status})", pick("제공자 서버에 문제가 있습니다", "The provider has a problem"));
        }
        Error::Rejected(status, e) => {
            return with(&format!("{} (HTTP {status})", pick("서버가 요청을 거절했습니다", "The server refused the request")), e);
        }
        Error::Network(e) => return with(pick("연결하지 못했습니다", "Could not connect"), e),
        Error::Timeout => pick("응답 시간이 초과되었습니다", "No answer in time"),
        Error::Cancelled => pick("요청을 취소했습니다", "The request was cancelled"),
        Error::Declined => pick("모델이 답변을 거부했습니다", "The model declined to answer"),
        Error::Cut => pick("답변이 길어 중간에 끊겼습니다. 항목을 줄이세요", "The answer was cut off. Use fewer items"),
        Error::BadReply(e) => return with(pick("답변 형식이 올바르지 않습니다", "The answer has the wrong form"), e),
    };
    text.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_and_empty_at_first() {
        let ai: AiSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(ai, AiSettings::default());
        assert!(!ai.enabled);
        assert_eq!(ai.service(Purpose::Chat), Err(Error::NoModel));
        assert_eq!(ai.embedding.provider, Provider::OpenAi);
    }

    #[test]
    fn settings_of_earlier_versions() {
        let old = r#"{"enabled":true,"provider":"compatible","address":"http://localhost:1/v1","models":{"compatible":"m"}}"#;
        let ai: AiSettings = serde_json::from_str(old).unwrap();
        assert!(ai.enabled);
        assert_eq!(ai.service(Purpose::Chat).unwrap().address.origin(), "http://localhost:1");
        assert_eq!(ai.service(Purpose::Embedding), Err(Error::NoModel));
        let ai: AiSettings = serde_json::from_str(r#"{"embedding":{}}"#).unwrap();
        assert_eq!(ai.embedding.provider, Provider::OpenAi);
        let again: AiSettings = serde_json::from_str(&serde_json::to_string(&ai).unwrap()).unwrap();
        assert_eq!(again, ai);
    }

    #[test]
    fn only_compatible_servers_have_an_address_of_their_own() {
        let mut ai = AiSettings::default();
        ai.chat.address = "http://localhost:1/v1".into();
        ai.chat.models.insert("anthropic".into(), "m".into());
        assert_eq!(ai.service(Purpose::Chat).unwrap().address.host(), "api.anthropic.com");
        ai.offline = true;
        assert_eq!(ai.service(Purpose::Chat), Err(Error::Offline));
        ai.chat.provider = Provider::Compatible;
        ai.chat.models.insert("compatible".into(), "m".into());
        assert_eq!(ai.service(Purpose::Chat).unwrap().address.origin(), "http://localhost:1");
    }
}
