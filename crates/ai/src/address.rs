//! Where requests may go. Checked for every request, whatever the settings dialog allowed.
use std::net::IpAddr;

use ureq::http::Uri;

use crate::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// Nothing leaves this computer.
    ThisComputer,
    LocalNetwork,
    Internet,
}

/// A checked base address, such as `https://api.example.com/v1`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    origin: String,
    path: String,
    host: String,
    encrypted: bool,
    pub reach: Reach,
}

impl Address {
    pub fn parse(text: &str) -> Result<Self, Error> {
        let uri: Uri = text.trim().parse().map_err(|_| Error::Address)?;
        let authority = uri.authority().ok_or(Error::Address)?;
        let encrypted = match uri.scheme_str() {
            Some("https") => true,
            Some("http") => false,
            _ => return Err(Error::Address),
        };
        // `https://api.example.com@evil.example` looks like one host and is another.
        if authority.as_str().contains('@') || uri.query().is_some() || authority.host().is_empty()
        {
            return Err(Error::Address);
        }
        let host = authority.host().to_ascii_lowercase();
        let reach = reach(&host);
        if !encrypted && reach == Reach::Internet {
            return Err(Error::NotEncrypted);
        }
        let scheme = if encrypted { "https" } else { "http" };
        let port = authority
            .port_u16()
            .filter(|port| *port != if encrypted { 443 } else { 80 });
        let port = port.map(|port| format!(":{port}")).unwrap_or_default();
        Ok(Self {
            origin: format!("{scheme}://{host}{port}"),
            path: uri.path().trim_end_matches('/').to_string(),
            host,
            encrypted,
            reach,
        })
    }

    /// Scheme, host and port. Keys belong to an origin, so that changing the address never sends a
    /// key to another server.
    pub fn origin(&self) -> &str {
        &self.origin
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn join(&self, rest: &str) -> String {
        format!("{}{}{rest}", self.origin, self.path)
    }

    /// Whether a request may be sent.
    pub fn check(&self, offline: bool, with_key: bool) -> Result<(), Error> {
        if offline && self.reach != Reach::ThisComputer {
            return Err(Error::Offline);
        }
        if with_key && !self.encrypted && self.reach != Reach::ThisComputer {
            return Err(Error::KeyInTheClear);
        }
        Ok(())
    }
}

fn reach(host: &str) -> Reach {
    if host == "localhost" {
        return Reach::ThisComputer;
    }
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    match bare.parse::<IpAddr>() {
        Ok(ip) if ip.is_loopback() => Reach::ThisComputer,
        Ok(IpAddr::V4(ip)) if ip.is_private() || ip.is_link_local() => Reach::LocalNetwork,
        Ok(IpAddr::V6(ip)) if ip.is_unique_local() || ip.is_unicast_link_local() => {
            Reach::LocalNetwork
        }
        _ => Reach::Internet,
    }
}
