/// What can go wrong with a request. The texts for people are in the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// Not a usable address.
    Address,
    /// Plain http to somewhere outside the local network.
    NotEncrypted,
    /// A key would have crossed the network in the clear.
    KeyInTheClear,
    /// Only servers on this computer are allowed.
    Offline,
    NoModel,
    NoKey,
    /// This provider has no model for vectors.
    NoEmbeddings,
    /// The key was refused.
    Key,
    Billing(String),
    Forbidden(String),
    /// Unknown model or address.
    NotFound(String),
    TooLarge,
    RateLimited,
    /// The provider has a problem; HTTP status.
    Unavailable(u16),
    /// Any other refusal of the request by the server.
    Rejected(u16, String),
    /// Could not connect.
    Network(String),
    Timeout,
    Cancelled,
    /// The model declined to answer.
    Declined,
    /// The answer was longer than allowed.
    Cut,
    /// The answer is not what was asked for.
    BadReply(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for Error {}
