//! One request to a provider. Blocking: call it on a thread of its own.
use std::io::{BufRead, BufReader, Read};
use std::sync::Arc;
use std::time::Duration;

use cmdr_core::Cancel;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use ureq::http::Response;
use ureq::tls::{RootCerts, TlsConfig};
use ureq::{Agent, Body, Proxy};

use crate::wire::{Collected, status_error};
use crate::{Address, Error, Reach, Secret, Service};

/// The longest answer and the longest line in it that are read.
const MAX_REPLY: u64 = 8 * 1024 * 1024;
/// Waits before the second and the third attempt, unless the server names a time.
const WAITS: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(3)];
const LONGEST_WAIT: Duration = Duration::from_secs(20);

pub struct Request {
    pub system: String,
    pub content: String,
    /// Name and JSON schema of the answer. Every property must be required, and
    /// `additionalProperties` false.
    pub schema: Option<(&'static str, Value)>,
    pub max_tokens: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    /// Tokens.
    pub input: u64,
    pub output: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    pub text: String,
    pub usage: Usage,
}

/// Applies the same rules to every provider: see [`Address::check`]. Besides that no redirects,
/// because they could take the key or the contents somewhere else.
#[derive(Clone, Copy, Debug, Default)]
pub struct Client {
    /// Only servers on this computer.
    pub offline: bool,
}

impl Client {
    /// The models the provider offers, newest first where it says so. Sends nothing but the key.
    pub fn models(&self, service: &Service, key: Option<&Secret>) -> Result<Vec<String>, Error> {
        self.check(service, key)?;
        let url = service.models_url();
        let mut call = agent(&service.address, Duration::from_secs(30)).get(&url);
        for (name, value) in service.headers(key.map(Secret::expose)) {
            call = call.header(name, value);
        }
        let response = call.call().map_err(transport_error)?;
        let (status, body) = read_all(response)?;
        if status != 200 {
            return Err(hide(status_error(status, &body), key));
        }
        let body: Value =
            serde_json::from_str(&body).map_err(|e| Error::BadReply(e.to_string()))?;
        let list = body["data"]
            .as_array()
            .ok_or_else(|| Error::BadReply("no model list".into()))?;
        Ok(list
            .iter()
            .filter_map(|m| m["id"].as_str().map(Into::into))
            .collect())
    }

    /// Sends a request and waits for the whole answer. `progress` gets the number of characters
    /// received so far.
    pub fn send(
        &self,
        service: &Service,
        key: Option<&Secret>,
        request: &Request,
        cancel: &Cancel,
        progress: &mut dyn FnMut(usize),
    ) -> Result<Reply, Error> {
        self.check(service, key)?;
        if service.model.trim().is_empty() {
            return Err(Error::NoModel);
        }
        let (url, body) = (service.send_url(), service.body(request));
        let response = self.request(service, key, &url, &body, "text/event-stream", cancel)?;
        let mut collected = Collected::default();
        let mut lines = BufReader::new(response.into_body().into_reader().take(MAX_REPLY));
        let mut line = String::new();
        while !collected.done {
            line.clear();
            let n = lines.read_line(&mut line).map_err(|e| match e.kind() {
                std::io::ErrorKind::TimedOut => Error::Timeout,
                _ => Error::Network(e.to_string()),
            })?;
            if cancel.requested() {
                return Err(Error::Cancelled);
            }
            if n == 0 {
                break;
            }
            // Every provider puts one event on one data line.
            let Some(data) = line.trim_end().strip_prefix("data:") else {
                continue;
            };
            let before = collected.received;
            let event = collected.event(service.provider, data.trim_start());
            event.map_err(|e| hide(e, key))?;
            if collected.received != before {
                progress(collected.received);
            }
        }
        collected.check()?;
        let text = match request.schema {
            Some(_) => collected.blocks.pop().unwrap_or_default(),
            None => collected.blocks.concat(),
        };
        Ok(Reply {
            text,
            usage: collected.usage,
        })
    }

    /// Posts `body` and returns the whole answer.
    pub(crate) fn post(
        &self,
        service: &Service,
        key: Option<&Secret>,
        url: &str,
        body: &Value,
        cancel: &Cancel,
    ) -> Result<String, Error> {
        self.check(service, key)?;
        if service.model.trim().is_empty() {
            return Err(Error::NoModel);
        }
        let response = self.request(service, key, url, body, "application/json", cancel)?;
        let (_, text) = read_all(response)?;
        Ok(text)
    }

    /// Until the server accepts it, or refuses for good.
    fn request(
        &self,
        service: &Service,
        key: Option<&Secret>,
        url: &str,
        body: &Value,
        accept: &str,
        cancel: &Cancel,
    ) -> Result<Response<Body>, Error> {
        let body = body.to_string();
        let agent = agent(&service.address, Duration::from_secs(600));
        let mut waits = WAITS.into_iter();
        loop {
            if cancel.requested() {
                return Err(Error::Cancelled);
            }
            let mut call = agent
                .post(url)
                .header("content-type", "application/json")
                .header("accept", accept);
            for (name, value) in service.headers(key.map(Secret::expose)) {
                call = call.header(name, value);
            }
            let response = call.send(&body).map_err(transport_error)?;
            if response.status() == 200 {
                return Ok(response);
            }
            let wait = retry_after(&response);
            let (status, text) = read_all(response)?;
            let error = hide(status_error(status, &text), key);
            // Nothing was answered yet, so asking again is safe.
            let again = matches!(error, Error::RateLimited | Error::Unavailable(_));
            match waits.next().map(|usual| wait.unwrap_or(usual)) {
                Some(wait) if again && wait <= LONGEST_WAIT => sleep(wait, cancel)?,
                _ => return Err(error),
            }
        }
    }

    fn check(&self, service: &Service, key: Option<&Secret>) -> Result<(), Error> {
        service.address.check(self.offline, key.is_some())?;
        if service.needs_key() && key.is_none() {
            return Err(Error::NoKey);
        }
        Ok(())
    }
}

// The other one that rustls offers needs CMake and NASM to build.
#[expect(deprecated, reason = "only for lacking post-quantum key exchange")]
fn agent(address: &Address, whole: Duration) -> Agent {
    let tls = TlsConfig::builder()
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    let mut config = Agent::config_builder()
        .tls_config(tls)
        .http_status_as_error(false)
        .max_redirects(0)
        .max_redirects_will_error(false)
        .user_agent("CommanderAI")
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(whole));
    // What is meant for this computer or the local network must not go to a proxy.
    if address.reach != Reach::Internet {
        config = config.proxy(None::<Proxy>);
    }
    config.build().into()
}

fn read_all(response: Response<Body>) -> Result<(u16, String), Error> {
    let status = response.status().as_u16();
    let mut body = Vec::new();
    let mut reader = response.into_body().into_reader().take(MAX_REPLY);
    reader
        .read_to_end(&mut body)
        .map_err(|e| Error::Network(e.to_string()))?;
    Ok((status, String::from_utf8_lossy(&body).into_owned()))
}

fn retry_after(response: &Response<Body>) -> Option<Duration> {
    let value = response.headers().get("retry-after")?.to_str().ok()?;
    value.trim().parse().ok().map(Duration::from_secs)
}

fn sleep(time: Duration, cancel: &Cancel) -> Result<(), Error> {
    let step = Duration::from_millis(100);
    let mut left = time;
    while !left.is_zero() {
        if cancel.requested() {
            return Err(Error::Cancelled);
        }
        std::thread::sleep(left.min(step));
        left = left.saturating_sub(step);
    }
    Ok(())
}

fn transport_error(e: ureq::Error) -> Error {
    match e {
        ureq::Error::Timeout(_) => Error::Timeout,
        other => Error::Network(other.to_string()),
    }
}

/// Some servers repeat the key in their message.
fn hide(error: Error, key: Option<&Secret>) -> Error {
    let Some(key) = key else { return error };
    let clean = |text: String| text.replace(key.expose(), "***");
    match error {
        Error::Billing(t) => Error::Billing(clean(t)),
        Error::Forbidden(t) => Error::Forbidden(clean(t)),
        Error::NotFound(t) => Error::NotFound(clean(t)),
        Error::Rejected(status, t) => Error::Rejected(status, clean(t)),
        other => other,
    }
}
