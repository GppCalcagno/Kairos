//! Google sign-in (desktop OAuth with PKCE and a loopback redirect) and the few
//! Google Drive calls the sync needs. Scope `drive.file`: Kairos only sees the
//! files it created itself, never the rest of the user's Drive.
//!
//! The OAuth client id/secret are compiled in from KAIROS_GOOGLE_CLIENT_ID /
//! KAIROS_GOOGLE_CLIENT_SECRET (see build.rs): they are not in the public repo.

use base64::Engine;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const USERINFO_URL: &str = "https://openidconnect.googleapis.com/v1/userinfo";
const DRIVE_URL: &str = "https://www.googleapis.com/drive/v3/files";
const UPLOAD_URL: &str = "https://www.googleapis.com/upload/drive/v3/files";
const SCOPES: &str = "https://www.googleapis.com/auth/drive.file openid email";
const FOLDER_MIME: &str = "application/vnd.google-apps.folder";
/// How long we wait for the user to finish signing in in the browser.
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(5 * 60);

pub type R<T> = Result<T, String>;

/// The OAuth client compiled into this build, if any.
pub fn client() -> Option<(&'static str, &'static str)> {
    match (option_env!("KAIROS_GOOGLE_CLIENT_ID"), option_env!("KAIROS_GOOGLE_CLIENT_SECRET")) {
        (Some(id), Some(secret)) if !id.is_empty() && !secret.is_empty() => Some((id, secret)),
        _ => None,
    }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(60)))
        .http_status_as_error(false)
        .build()
        .into()
}

/// Turns an HTTP error status into a readable error (with Google's message).
fn ok(mut resp: ureq::http::Response<ureq::Body>) -> R<ureq::http::Response<ureq::Body>> {
    let status = resp.status().as_u16();
    if status < 400 {
        return Ok(resp);
    }
    let body = resp.body_mut().read_to_string().unwrap_or_default();
    Err(format!("Google error {status}: {}", body.chars().take(300).collect::<String>()))
}

// ---------- Refresh token in the OS keychain ----------

fn keyring_entry() -> R<keyring::Entry> {
    let service = if cfg!(debug_assertions) { "dev.peppos.kairos-dev" } else { "dev.peppos.kairos" };
    keyring::Entry::new(service, "google-refresh-token").map_err(|e| e.to_string())
}

pub fn load_refresh_token() -> Option<String> {
    keyring_entry().ok()?.get_password().ok()
}

pub fn save_refresh_token(token: &str) -> R<()> {
    keyring_entry()?.set_password(token).map_err(|e| e.to_string())
}

pub fn delete_refresh_token() -> R<()> {
    removed(keyring_entry()?.delete_credential())
}

/// Nothing to remove is fine: what matters is that the token is gone.
fn removed(result: keyring::Result<()>) -> R<()> {
    match result {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_real_failure_keeps_the_sign_in() {
        assert!(removed(Ok(())).is_ok());
        assert!(removed(Err(keyring::Error::NoEntry)).is_ok()); // already absent
        assert!(removed(Err(keyring::Error::NoStorageAccess("locked".into()))).is_err());
    }
}

// ---------- Sign in ----------

#[derive(Deserialize)]
struct TokenReply {
    access_token: String,
    expires_in: u64,
    refresh_token: Option<String>,
}

pub struct SignIn {
    pub refresh_token: String,
    pub email: Option<String>,
}

fn b64url(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// Opens the Google sign-in page (through `open_url`) and waits for the browser
/// to come back to a local port with the authorization code.
pub fn sign_in(open_url: impl Fn(&str) -> R<()>) -> R<SignIn> {
    let (client_id, client_secret) = client().ok_or("Google sync is not set up in this build.")?;
    // PKCE: a random secret only this process knows, sent hashed to Google.
    let verifier = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
    let challenge = b64url(&Sha256::digest(verifier.as_bytes()));
    let state = uuid::Uuid::new_v4().simple().to_string();

    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let redirect = format!("http://127.0.0.1:{}", listener.local_addr().map_err(|e| e.to_string())?.port());
    let url = url::Url::parse_with_params(
        AUTH_URL,
        &[
            ("client_id", client_id),
            ("redirect_uri", redirect.as_str()),
            ("response_type", "code"),
            ("scope", SCOPES),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
            ("state", state.as_str()),
            ("access_type", "offline"),
            ("prompt", "consent"),
        ],
    )
    .map_err(|e| e.to_string())?;
    open_url(url.as_str())?;

    let code = wait_for_code(&listener, &state)?;
    let reply: TokenReply = ok(agent().post(TOKEN_URL).send_form([
        ("code", code.as_str()),
        ("client_id", client_id),
        ("client_secret", client_secret),
        ("redirect_uri", redirect.as_str()),
        ("grant_type", "authorization_code"),
        ("code_verifier", verifier.as_str()),
    ])
    .map_err(|e| e.to_string())?)?
    .body_mut()
    .read_json()
    .map_err(|e| e.to_string())?;
    let refresh_token = reply.refresh_token.ok_or("Google did not return a refresh token.")?;
    let email = user_email(&reply.access_token).ok();
    Ok(SignIn { refresh_token, email })
}

/// Accepts the browser's redirect on the loopback port and returns the code.
fn wait_for_code(listener: &TcpListener, expected_state: &str) -> R<String> {
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let deadline = Instant::now() + SIGN_IN_TIMEOUT;
    loop {
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut buf = [0u8; 8192];
                let n = stream.read(&mut buf).unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..n]);
                // "GET /?state=...&code=... HTTP/1.1"
                let path = request.split_whitespace().nth(1).unwrap_or("/");
                let params: Vec<(String, String)> = url::Url::parse(&format!("http://localhost{path}"))
                    .map(|u| u.query_pairs().into_owned().collect())
                    .unwrap_or_default();
                let get = |k: &str| params.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone());
                if get("state").is_none() && get("code").is_none() && get("error").is_none() {
                    continue; // e.g. the browser asking for /favicon.ico
                }
                let result = match (get("state"), get("code"), get("error")) {
                    (_, _, Some(err)) => Err(format!("Google sign-in was cancelled ({err}).")),
                    (Some(s), Some(code), _) if s == expected_state => Ok(code),
                    _ => Err("Unexpected answer from Google sign-in.".to_string()),
                };
                let page = if result.is_ok() {
                    "Kairos is connected to Google Drive. You can close this tab."
                } else {
                    "Kairos could not connect to Google Drive. You can close this tab and try again."
                };
                let html = format!(
                    "<!doctype html><meta charset=utf-8><title>Kairos</title>\
                     <body style=\"font-family:-apple-system,Segoe UI,sans-serif;display:grid;place-items:center;height:90vh\">\
                     <p style=\"font-size:18px\">🦉 {page}</p>"
                );
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
                    html.len()
                );
                return result;
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() > deadline {
                    return Err("Google sign-in timed out.".into());
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            Err(e) => return Err(e.to_string()),
        }
    }
}

#[derive(Deserialize)]
struct UserInfo {
    email: Option<String>,
}

fn user_email(access_token: &str) -> R<String> {
    let info: UserInfo = ok(agent()
        .get(USERINFO_URL)
        .header("Authorization", format!("Bearer {access_token}"))
        .call()
        .map_err(|e| e.to_string())?)?
    .body_mut()
    .read_json()
    .map_err(|e| e.to_string())?;
    info.email.ok_or_else(|| "no email".to_string())
}

/// Error text used when the refresh token no longer works (revoked, expired).
pub const SIGNED_OUT: &str = "Google access was revoked or expired: connect again.";

/// A fresh access token from the stored refresh token, with its expiry in Unix
/// ms (wall clock: on macOS `Instant` stops while the computer sleeps).
pub fn access_token(refresh_token: &str) -> R<(String, i64)> {
    let (client_id, client_secret) = client().ok_or("Google sync is not set up in this build.")?;
    let resp = agent()
        .post(TOKEN_URL)
        .send_form([
            ("refresh_token", refresh_token),
            ("client_id", client_id),
            ("client_secret", client_secret),
            ("grant_type", "refresh_token"),
        ])
        .map_err(|e| e.to_string())?;
    if resp.status().as_u16() == 400 || resp.status().as_u16() == 401 {
        return Err(SIGNED_OUT.into());
    }
    let reply: TokenReply = ok(resp)?.body_mut().read_json().map_err(|e| e.to_string())?;
    // Renew a minute early.
    let valid_until = crate::db::now_ms() + reply.expires_in.saturating_sub(60) as i64 * 1000;
    Ok((reply.access_token, valid_until))
}

// ---------- Drive ----------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveFile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub modified_time: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileList {
    files: Vec<DriveFile>,
    next_page_token: Option<String>,
}

pub struct Drive {
    agent: ureq::Agent,
    bearer: String,
}

impl Drive {
    pub fn new(access_token: &str) -> Self {
        Drive { agent: agent(), bearer: format!("Bearer {access_token}") }
    }

    fn list(&self, query: &str) -> R<Vec<DriveFile>> {
        let mut files = Vec::new();
        let mut page: Option<String> = None;
        loop {
            let mut req = self
                .agent
                .get(DRIVE_URL)
                .header("Authorization", &self.bearer)
                .query("q", query)
                .query("fields", "nextPageToken,files(id,name,modifiedTime)")
                .query("pageSize", "1000")
                // Oldest first: if two "Kairos" folders exist, every computer picks the same one.
                .query("orderBy", "createdTime")
                .query("spaces", "drive");
            if let Some(p) = &page {
                req = req.query("pageToken", p);
            }
            let list: FileList = ok(req.call().map_err(|e| e.to_string())?)?
                .body_mut()
                .read_json()
                .map_err(|e| e.to_string())?;
            files.extend(list.files);
            match list.next_page_token {
                Some(p) => page = Some(p),
                None => return Ok(files),
            }
        }
    }

    /// The app's folder in "My Drive" (created on first sync).
    pub fn folder(&self, name: &str) -> R<String> {
        let q = format!("name = '{name}' and mimeType = '{FOLDER_MIME}' and 'root' in parents and trashed = false");
        if let Some(f) = self.list(&q)?.into_iter().next() {
            return Ok(f.id);
        }
        let created: DriveFile = ok(self
            .agent
            .post(DRIVE_URL)
            .header("Authorization", &self.bearer)
            .query("fields", "id,name,modifiedTime")
            .send_json(serde_json::json!({ "name": name, "mimeType": FOLDER_MIME, "parents": ["root"] }))
            .map_err(|e| e.to_string())?)?
        .body_mut()
        .read_json()
        .map_err(|e| e.to_string())?;
        Ok(created.id)
    }

    pub fn files_in(&self, folder_id: &str) -> R<Vec<DriveFile>> {
        self.list(&format!("'{folder_id}' in parents and trashed = false"))
    }

    pub fn download(&self, file_id: &str) -> R<Vec<u8>> {
        ok(self
            .agent
            .get(format!("{DRIVE_URL}/{file_id}"))
            .header("Authorization", &self.bearer)
            .query("alt", "media")
            .call()
            .map_err(|e| e.to_string())?)?
        .body_mut()
        .with_config()
        .limit(200 * 1024 * 1024)
        .read_to_vec()
        .map_err(|e| e.to_string())
    }

    /// Creates a file in the folder (metadata + content in one multipart request).
    /// `modified_time`: the date to give it, instead of now.
    pub fn create(&self, folder_id: &str, name: &str, mime: &str, content: &[u8], modified_time: Option<&str>) -> R<()> {
        let boundary = format!("kairos-{}", uuid::Uuid::new_v4().simple());
        let mut meta = serde_json::json!({ "name": name, "parents": [folder_id] });
        if let Some(t) = modified_time {
            meta["modifiedTime"] = t.into();
        }
        let mut body = Vec::with_capacity(content.len() + 512);
        body.extend_from_slice(
            format!("--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{meta}\r\n--{boundary}\r\nContent-Type: {mime}\r\n\r\n")
                .as_bytes(),
        );
        body.extend_from_slice(content);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        ok(self
            .agent
            .post(UPLOAD_URL)
            .header("Authorization", &self.bearer)
            .header("Content-Type", format!("multipart/related; boundary={boundary}"))
            .query("uploadType", "multipart")
            .query("fields", "id")
            .send(body)
            .map_err(|e| e.to_string())?)?;
        Ok(())
    }

    /// Replaces the content of an existing file.
    pub fn update(&self, file_id: &str, mime: &str, content: &[u8]) -> R<()> {
        ok(self
            .agent
            .patch(format!("{UPLOAD_URL}/{file_id}"))
            .header("Authorization", &self.bearer)
            .header("Content-Type", mime)
            .query("uploadType", "media")
            .query("fields", "id")
            .send(content)
            .map_err(|e| e.to_string())?)?;
        Ok(())
    }

    /// Deletes a file for good, with all its older versions (no trash).
    pub fn delete(&self, file_id: &str) -> R<()> {
        ok(self
            .agent
            .delete(format!("{DRIVE_URL}/{file_id}"))
            .header("Authorization", &self.bearer)
            .call()
            .map_err(|e| e.to_string())?)?;
        Ok(())
    }
}
