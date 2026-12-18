//! The models a local server on this PC has: Ollama (`/api/tags` on port
//! 11434) and LM Studio (`/v1/models` on port 1234), the brain's defaults.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

fn get(port: u16, path: &str) -> Result<String, String> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(800)).map_err(|_| "not running".to_string())?;
    let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
    write!(
        s,
        "GET {path} HTTP/1.0\r\nHost: localhost:{port}\r\nConnection: close\r\n\r\n"
    )
    .map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    s.take(4 << 20).read_to_end(&mut raw).map_err(|e| e.to_string())?;
    let raw = String::from_utf8_lossy(&raw);
    let (head, body) = raw.split_once("\r\n\r\n").ok_or("no answer")?;
    if head.split(' ').nth(1) != Some("200") {
        return Err("answered with an error".into());
    }
    Ok(body.to_string())
}

/// The model names the local `vendor` serves.
pub fn models(vendor: &str) -> Result<Vec<String>, String> {
    let (port, path, list, field) = match vendor {
        "ollama" => (11434, "/api/tags", "models", "name"),
        "lmstudio" => (1234, "/v1/models", "data", "id"),
        _ => return Err("not a local server".into()),
    };
    let body: serde_json::Value =
        serde_json::from_str(&get(port, path)?).map_err(|_| "answered in a way Freefall cannot read")?;
    Ok(body[list]
        .as_array()
        .map(|a| a.iter().filter_map(|m| m[field].as_str().map(str::to_string)).collect())
        .unwrap_or_default())
}
