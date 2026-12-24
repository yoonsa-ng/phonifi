//! One small question over HTTP to something in the home network.

use anyhow::{bail, Context};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// What is asked for here is a few kilobytes. The rest is not read.
const LARGEST_ANSWER: u64 = 64 * 1024;

/// `http://host:port/path` in its three parts. Nothing else is accepted.
pub fn split_url(url: &str) -> anyhow::Result<(&str, u16, &str)> {
    let rest = url.strip_prefix("http://").context("must begin with http://")?;
    let (place, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let (host, port) = match place.rsplit_once(':') {
        Some((host, port)) => (host, port.parse().context("has a port that is no number")?),
        None => (place, 80),
    };
    let plain = |c: char| c.is_ascii_alphanumeric() || ".-_".contains(c);
    if host.is_empty() || !host.chars().all(plain) || !url.chars().all(|c| c.is_ascii_graphic()) {
        bail!("must be http://name-or-address:port/path");
    }
    Ok((host, port, if path.is_empty() { "/" } else { path }))
}

/// The text at `url`. HTTP/1.0, so that the answer comes in one piece and the
/// connection ends with it. Follows no redirects. The caller limits the time.
pub async fn fetch(url: &str) -> anyhow::Result<String> {
    let (host, port, path) = split_url(url)?;
    let mut line = TcpStream::connect((host, port)).await?;
    line.write_all(format!("GET {path} HTTP/1.0\r\nHost: {host}:{port}\r\nAccept: */*\r\n\r\n").as_bytes()).await?;
    let mut answer = Vec::new();
    line.take(LARGEST_ANSWER).read_to_end(&mut answer).await?;
    let answer = String::from_utf8_lossy(&answer);
    let (head, body) = answer.split_once("\r\n\r\n").context("no answer")?;
    if head.split_whitespace().nth(1) != Some("200") {
        bail!("refused");
    }
    Ok(body.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_addresses() {
        assert_eq!(split_url("http://127.0.0.1:8791/status").unwrap(), ("127.0.0.1", 8791, "/status"));
        assert_eq!(split_url("http://printer").unwrap(), ("printer", 80, "/"));
        for bad in [
            "https://printer/",
            "printer/status",
            "http:///x",
            "http://a:b/",
            "http://u@h/",
            "http://h/a b",
            "http://h/\r\nX: y",
        ] {
            assert!(split_url(bad).is_err(), "{bad}");
        }
    }
}
