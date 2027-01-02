//! Texts as vectors: texts that mean something similar get similar ones. Unlike the other tasks this
//! one sends the contents of documents, so it has its own service in the settings and its own consent.
use cmdr_core::Cancel;
use serde_json::{Value, json};

use crate::{Client, Error, Provider, Secret, Service, Usage};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    Document,
    Question,
}

/// Numbers in a vector of OpenAI, whose models can shorten theirs. A third of the full length loses
/// little.
const LENGTH: u32 = 512;

/// Names the model. Vectors can be compared only if this is the same.
pub fn space(service: &Service) -> String {
    format!("{} {}", service.address.origin(), service.model)
}

/// Some models were trained with a mark for what a text is, and find less without it.
fn marked(model: &str, purpose: Purpose, text: &str) -> String {
    let model = model.to_lowercase();
    let question = purpose == Purpose::Question;
    let mark = if model.contains("embeddinggemma") {
        if question {
            "task: search result | query: "
        } else {
            "title: none | text: "
        }
    } else if model.contains("nomic-embed") {
        if question {
            "search_query: "
        } else {
            "search_document: "
        }
    } else if model.contains("qwen3-embedding") && question {
        "Instruct: Given a web search query, retrieve relevant passages that answer the query\nQuery:"
    } else {
        ""
    };
    format!("{mark}{text}")
}

fn body(service: &Service, texts: &[String], purpose: Purpose) -> Value {
    let input: Vec<_> = texts
        .iter()
        .map(|text| marked(&service.model, purpose, text))
        .collect();
    let mut body = json!({ "model": service.model, "input": input });
    if service.provider == Provider::OpenAi && service.model.starts_with("text-embedding-3") {
        body["dimensions"] = LENGTH.into();
    }
    body
}

/// In the order of the texts.
fn vectors(reply: &str, texts: usize) -> Result<(Vec<Vec<f32>>, Usage), Error> {
    let bad = |text: &str| Error::BadReply(text.into());
    let reply: Value = serde_json::from_str(reply).map_err(|e| bad(&e.to_string()))?;
    let data = reply["data"].as_array().ok_or_else(|| bad("no vectors"))?;
    let mut out = vec![Vec::new(); texts];
    for (at, item) in data.iter().enumerate() {
        let at = item["index"].as_u64().map_or(at, |i| i as usize);
        let numbers = item["embedding"]
            .as_array()
            .ok_or_else(|| bad("no vector"))?;
        let numbers: Option<Vec<_>> = numbers.iter().map(|n| Some(n.as_f64()? as f32)).collect();
        *out.get_mut(at).ok_or_else(|| bad("too many vectors"))? =
            numbers.ok_or_else(|| bad("not a number"))?;
    }
    let length = out.first().map_or(0, Vec::len);
    if length == 0 || out.iter().any(|v| v.len() != length) {
        return Err(bad("vectors are missing"));
    }
    let input = reply["usage"]["prompt_tokens"].as_u64().unwrap_or_default();
    Ok((out, Usage { input, output: 0 }))
}

impl Client {
    /// One vector for each text, all of the same length. Blocking.
    pub fn embed(
        &self,
        service: &Service,
        key: Option<&Secret>,
        texts: &[String],
        purpose: Purpose,
        cancel: &Cancel,
    ) -> Result<(Vec<Vec<f32>>, Usage), Error> {
        if service.provider == Provider::Anthropic {
            return Err(Error::NoEmbeddings);
        }
        let url = service.address.join("/embeddings");
        let reply = self.post(service, key, &url, &body(service, texts, purpose), cancel)?;
        vectors(&reply, texts.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Address;

    fn service(provider: Provider, model: &str) -> Service {
        let address = Address::parse("http://localhost:1/v1").unwrap();
        Service {
            provider,
            address,
            model: model.into(),
        }
    }

    #[test]
    fn bodies() {
        let texts = ["환불".to_string()];
        let openai = service(Provider::OpenAi, "text-embedding-3-small");
        assert_eq!(
            body(&openai, &texts, Purpose::Question),
            json!({ "model": "text-embedding-3-small", "input": ["환불"], "dimensions": 512 })
        );
        let local = service(Provider::Compatible, "embeddinggemma:300m");
        let input = |purpose| body(&local, &texts, purpose)["input"][0].clone();
        assert_eq!(input(Purpose::Document), "title: none | text: 환불");
        assert_eq!(
            input(Purpose::Question),
            "task: search result | query: 환불"
        );
        assert_eq!(space(&local), "http://localhost:1 embeddinggemma:300m");
    }

    #[test]
    fn replies() {
        let reply = r#"{"data":[{"index":1,"embedding":[0,1]},{"index":0,"embedding":[1,0.5]}],"usage":{"prompt_tokens":7}}"#;
        let (out, usage) = vectors(reply, 2).unwrap();
        assert_eq!((out, usage.input), (vec![vec![1., 0.5], vec![0., 1.]], 7));
        for (bad, n) in [
            (reply, 3),
            (reply, 1),
            ("{}", 1),
            (r#"{"data":[{"embedding":["x"]}]}"#, 1),
            (r#"{"data":[{"embedding":[]}]}"#, 1),
        ] {
            assert!(matches!(vectors(bad, n), Err(Error::BadReply(_))), "{bad}");
        }
    }
}
