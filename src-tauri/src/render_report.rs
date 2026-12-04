//! Uploads one consented rendering report. The page builds the zip and shows it before asking;
//! Rust posts it so the webview's content security policy stays closed to outside hosts, as for
//! analytics. This command keeps no consent state of its own.

use tauri::ipc::{InvokeBody, Request};

/// Matches the frontend's per-document cap, plus the zip and screenshot around it.
const MAX_BODY: usize = 45 * 1024 * 1024;

pub(crate) fn endpoint(url: &str) -> Result<String, String> {
    let url = url.trim();
    let (secure, rest) = if let Some(rest) = url.strip_prefix("https://") {
        (true, rest)
    } else if let Some(rest) = url.strip_prefix("http://") {
        (false, rest)
    } else {
        return Err("The report service must use https.".into());
    };
    let Some((authority, path)) = rest.split_once('/') else {
        return Err("The report service URL must end in /reports.".into());
    };
    let valid_authority = !authority.is_empty()
        && authority
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':'));
    if path != "reports" || !valid_authority {
        return Err("The report service URL must be a plain /reports endpoint.".into());
    }
    if !secure {
        let host = authority.split(':').next().unwrap_or_default();
        if host != "localhost" && host != "127.0.0.1" {
            return Err("Only localhost report services may use http.".into());
        }
    }
    Ok(url.into())
}

/// Receives the report zip as a raw IPC body and posts it unchanged. `x-url` names the service's
/// `/reports` endpoint, so a test or self-hosted build can use another one.
#[tauri::command]
pub async fn render_report_send(request: Request<'_>) -> Result<serde_json::Value, String> {
    let url = request
        .headers()
        .get("x-url")
        .and_then(|v| v.to_str().ok())
        .ok_or("Missing report service URL")?;
    let url = endpoint(url)?;
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err("Expected the report zip".into());
    };
    if bytes.is_empty() {
        return Err("The report is empty.".into());
    }
    if bytes.len() > MAX_BODY {
        return Err("The report is too large.".into());
    }
    if !bytes.starts_with(b"PK\x03\x04") && !bytes.starts_with(b"PK\x05\x06") {
        return Err("The report is not a zip file.".into());
    }
    let body = bytes.clone();
    let text = tauri::async_runtime::spawn_blocking(move || {
        let mut response = crate::files::download_agent()
            .post(&url)
            .header("User-Agent", "Writan")
            .header("Content-Type", "application/zip")
            .send(body.as_slice())
            .map_err(|e| format!("The report couldn't be sent: {e}"))?;
        let status = response.status().as_u16();
        let text = response
            .body_mut()
            .with_config()
            .limit(16 * 1024)
            .read_to_string()
            .map_err(|e| format!("The report service's answer couldn't be read: {e}"))?;
        if !(200..300).contains(&status) {
            return Err(format!("The report service answered {status}."));
        }
        Ok(text)
    })
    .await
    .map_err(|e| e.to_string())??;
    serde_json::from_str(&text).map_err(|_| "The report service answered badly.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_accepts_https_origins_and_local_tests() {
        assert_eq!(
            endpoint("https://writan-report.example.workers.dev/reports").unwrap(),
            "https://writan-report.example.workers.dev/reports"
        );
        assert_eq!(
            endpoint("http://localhost:8787/reports").unwrap(),
            "http://localhost:8787/reports"
        );
        assert!(endpoint("http://example.com/reports").is_err());
        assert!(endpoint("http://localhost.evil/reports").is_err());
        assert!(endpoint("https://example.com/a/b").is_err());
        assert!(endpoint("https://example.com").is_err());
    }
}
