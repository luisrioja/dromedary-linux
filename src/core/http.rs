//! Thin async wrapper over reqwest shared by every service client.

use super::i18n::{tr, trf};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::{Client, Method, Url};
use serde::de::{self, DeserializeOwned, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use std::sync::LazyLock;
use std::time::Duration;

pub static CLIENT: LazyLock<Client> = LazyLock::new(|| {
    Client::builder()
        .user_agent(concat!("Dromedary/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(30))
        .pool_idle_timeout(Duration::from_secs(90))
        .build()
        .expect("HTTP client")
});

#[derive(Clone, Debug)]
pub enum Error {
    InvalidUrl,
    Status(u16, Option<String>),
    Decoding(String),
    Server(String),
    Subsonic(i64, Option<String>),
    Network(String),
    NotConfigured(&'static str),
}

pub type Result<T> = std::result::Result<T, Error>;

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::InvalidUrl => f.write_str(tr("URL no válida")),
            Error::Status(code, body) => {
                f.write_str(&trf("El servidor respondió %lld", &[code]))?;
                match body.as_deref().map(str::trim) {
                    Some(body) if !body.is_empty() => write!(f, ": {}", body.chars().take(200).collect::<String>()),
                    _ => Ok(()),
                }
            }
            Error::Decoding(message) => f.write_str(&trf("Respuesta inesperada del servidor (%@)", &[message])),
            Error::Subsonic(code, None) => f.write_str(&trf("Error de Subsonic %lld", &[code])),
            Error::Server(message) | Error::Subsonic(_, Some(message)) => f.write_str(message),
            Error::Network(message) => write!(f, "{}: {message}", tr("No se pudo conectar con el servidor")),
            Error::NotConfigured(service) => f.write_str(&trf("%@ no está configurado. Añádelo en Ajustes.", &[service])),
        }
    }
}

impl From<reqwest::Error> for Error {
    fn from(error: reqwest::Error) -> Self {
        // URLs carry credentials: never let them reach a message on screen or a log.
        let error = error.without_url();
        // The innermost cause ("connection refused") says more than the outer layers.
        let mut cause: &dyn std::error::Error = &error;
        while let Some(source) = cause.source() {
            cause = source;
        }
        Error::Network(cause.to_string())
    }
}

/// Parses what the user typed; a bare host means plain HTTP, as is usual on a home network.
pub fn parse_base_url(text: &str) -> Option<Url> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let url = if trimmed.contains("://") { Url::parse(trimmed) } else { Url::parse(&format!("http://{trimmed}")) };
    url.ok().filter(|url| matches!(url.scheme(), "http" | "https") && url.has_host())
}

#[derive(Clone, Debug)]
pub struct Http {
    base: Url,
    headers: HeaderMap,
}

pub type Query<'a> = &'a [(&'a str, &'a str)];

impl Http {
    pub fn new(base: Url) -> Self {
        Self { base, headers: HeaderMap::new() }
    }

    pub fn with_header(mut self, name: &'static str, value: &str) -> Self {
        if let Ok(mut value) = HeaderValue::from_str(value) {
            value.set_sensitive(true);
            self.headers.insert(HeaderName::from_static(name), value);
        }
        self
    }

    /// Appends to the base path, so servers behind a reverse proxy subfolder work.
    pub fn url(&self, path: &str, query: Query) -> Result<Url> {
        let base = self.base.as_str().trim_end_matches('/');
        let mut url = Url::parse(&format!("{base}/{}", path.trim_start_matches('/'))).map_err(|_| Error::InvalidUrl)?;
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        Ok(url)
    }

    pub async fn bytes<B: Serialize + ?Sized>(&self, method: Method, path: &str, query: Query<'_>, body: Option<&B>) -> Result<Vec<u8>> {
        self.request(method, path, query, body, None).await
    }

    pub async fn request<B: Serialize + ?Sized>(
        &self, method: Method, path: &str, query: Query<'_>, body: Option<&B>, timeout: Option<Duration>,
    ) -> Result<Vec<u8>> {
        // The shared client gives up after 30 s of silence; the few slow calls bring their own limit.
        static PATIENT: LazyLock<Client> = LazyLock::new(|| {
            Client::builder().connect_timeout(Duration::from_secs(10)).build().expect("HTTP client")
        });
        let client = if timeout.is_some() { &PATIENT } else { &CLIENT };
        let mut request = client.request(method, self.url(path, query)?).headers(self.headers.clone());
        if let Some(timeout) = timeout {
            request = request.timeout(timeout);
        }
        if let Some(body) = body {
            let json = serde_json::to_vec(body).map_err(|error| Error::Decoding(error.to_string()))?;
            request = request.header("content-type", "application/json").body(json);
        }
        read(request.send().await?).await
    }

    pub async fn get<T: DeserializeOwned>(&self, path: &str, query: Query<'_>) -> Result<T> {
        decode(&self.bytes(Method::GET, path, query, None::<&()>).await?)
    }
}

async fn read(response: reqwest::Response) -> Result<Vec<u8>> {
    let status = response.status();
    let body = response.bytes().await?;
    if status.is_success() { Ok(body.into()) } else { Err(Error::Status(status.as_u16(), String::from_utf8(body.into()).ok())) }
}

/// Sends the query of the URL as a form, for lists that wouldn't fit in it.
pub async fn post_form(mut url: Url) -> Result<Vec<u8>> {
    let form = url.query().unwrap_or_default().to_owned();
    url.set_query(None);
    read(CLIENT.post(url).header("content-type", "application/x-www-form-urlencoded").body(form).send().await?).await
}

pub async fn fetch(url: Url) -> Result<Vec<u8>> {
    read(CLIENT.get(url).send().await?).await
}

pub fn decode<T: DeserializeOwned>(data: &[u8]) -> Result<T> {
    serde_json::from_slice(data).map_err(|error| Error::Decoding(error.to_string()))
}

/// Some servers send `null` where a list is empty.
pub fn null_default<'de, D: Deserializer<'de>, T: Deserialize<'de> + Default>(deserializer: D) -> std::result::Result<T, D::Error> {
    Ok(Option::deserialize(deserializer)?.unwrap_or_default())
}

/// Unix seconds. Servers send ISO 8601 text or epoch milliseconds; anything unreadable counts as absent
/// instead of failing the whole response.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct Date(pub Option<i64>);

impl<'de> Deserialize<'de> for Date {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct DateVisitor;
        impl<'de> Visitor<'de> for DateVisitor {
            type Value = Date;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a date")
            }
            fn visit_unit<E: de::Error>(self) -> std::result::Result<Date, E> {
                Ok(Date(None))
            }
            fn visit_i64<E: de::Error>(self, value: i64) -> std::result::Result<Date, E> {
                Ok(Date(Some(if value > 10_000_000_000 { value / 1000 } else { value })))
            }
            fn visit_u64<E: de::Error>(self, value: u64) -> std::result::Result<Date, E> {
                self.visit_i64(value as i64)
            }
            fn visit_f64<E: de::Error>(self, value: f64) -> std::result::Result<Date, E> {
                self.visit_i64(value as i64)
            }
            fn visit_str<E: de::Error>(self, value: &str) -> std::result::Result<Date, E> {
                let parsed = time::OffsetDateTime::parse(value, &time::format_description::well_known::Rfc3339);
                // Go servers send year 1 for "never".
                Ok(Date(parsed.ok().filter(|date| date.year() > 1).map(|date| date.unix_timestamp())))
            }
        }
        deserializer.deserialize_any(DateVisitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        assert_eq!(parse_base_url(" 192.168.1.5:4533 ").unwrap().as_str(), "http://192.168.1.5:4533/");
        assert_eq!(parse_base_url("localhost:4533").unwrap().as_str(), "http://localhost:4533/");
        assert!(parse_base_url("  ").is_none());
        assert!(parse_base_url("ftp://x").is_none());
        let http = Http::new(parse_base_url("https://casa.example/musica/").unwrap());
        assert_eq!(http.url("/rest/ping", &[("u", "a b&c")]).unwrap().as_str(), "https://casa.example/musica/rest/ping?u=a+b%26c");
    }

    #[test]
    fn dates() {
        let date = |json: &str| serde_json::from_str::<Date>(json).unwrap().0;
        assert_eq!(date("\"2024-05-01T10:00:00Z\""), Some(1_714_557_600));
        assert_eq!(date("\"2024-05-01T10:00:00.123456789Z\""), Some(1_714_557_600));
        assert_eq!(date("1714557600000"), Some(1_714_557_600));
        assert_eq!(date("1714557600"), Some(1_714_557_600));
        assert_eq!(date("\"0001-01-01T00:00:00Z\""), None);
        assert_eq!(date("\"nunca\""), None);
        assert_eq!(date("null"), None);
    }
}
