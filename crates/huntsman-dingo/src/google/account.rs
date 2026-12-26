//! User-consented Google Drive metadata access using Google's documented
//! TV / limited-input device OAuth flow. Only the drive.file scope is used.
#![forbid(unsafe_code)]

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::{
    aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey},
    digest, pbkdf2,
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    num::NonZeroU32,
    path::PathBuf,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const DEVICE_CODE_URL: &str = "https://oauth2.googleapis.com/device/code";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const DRIVE_FILES_URL: &str = "https://www.googleapis.com/drive/v3/files";
const USERINFO_URL: &str = "https://openidconnect.googleapis.com/v1/userinfo";
const DRIVE_FILE_SCOPE: &str = "https://www.googleapis.com/auth/drive.file";
const MAX_OAUTH_BODY: usize = 256 * 1024;
const MAX_DRIVE_BODY: usize = 2 * 1024 * 1024;
const MAX_DRIVE_PAGES: usize = 5;
const MAX_DRIVE_FILES: usize = 500;
const VAULT_VERSION: u8 = 1;
const PBKDF2_ITERATIONS: u32 = 600_000;
const VAULT_AAD: &[u8] = b"Huntsman-Dingo Google token vault v1";

#[derive(Serialize, Deserialize)]
struct TokenVault {
    client_id: String,
    client_secret: Option<String>,
    refresh_token: String,
    scopes: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct VaultEnvelope {
    version: u8,
    salt: String,
    nonce: String,
    ciphertext: String,
}

#[derive(Deserialize)]
struct DeviceCodeResponse {
    device_code: String,
    user_code: String,
    verification_url: String,
    expires_in: u64,
    interval: u64,
}

#[derive(Deserialize)]
struct OAuthTokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    token_type: Option<String>,
}

#[derive(Deserialize)]
struct OAuthErrorResponse {
    error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GoogleAccountProfile {
    pub sub: String,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub email_verified: Option<bool>,
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GoogleDriveFile {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(rename = "mimeType", default)]
    pub mime_type: Option<String>,
    #[serde(rename = "modifiedTime", default)]
    pub modified_time: Option<String>,
    #[serde(rename = "webViewLink", default)]
    pub web_view_link: Option<String>,
    #[serde(default)]
    pub size: Option<String>,
}

#[derive(Deserialize)]
struct DriveListResponse {
    #[serde(default)]
    files: Vec<GoogleDriveFile>,
    #[serde(rename = "nextPageToken")]
    next_page_token: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GoogleDriveSnapshot {
    pub provider: String,
    pub source_url: String,
    pub observed_at_utc: u64,
    pub authorized_scope: String,
    pub account: Option<GoogleAccountProfile>,
    pub page_count: usize,
    pub truncated: bool,
    pub response_sha256: String,
    pub files: Vec<GoogleDriveFile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GooglePersonName {
    #[serde(rename = "displayName", default)]
    pub display_name: Option<String>,
    #[serde(rename = "givenName", default)]
    pub given_name: Option<String>,
    #[serde(rename = "familyName", default)]
    pub family_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GooglePersonEmail {
    pub value: String,
    #[serde(rename = "type", default)]
    pub email_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GooglePublicPerson {
    #[serde(rename = "resourceName")]
    pub resource_name: String,
    #[serde(default)]
    pub names: Vec<GooglePersonName>,
    #[serde(rename = "emailAddresses", default)]
    pub email_addresses: Vec<GooglePersonEmail>,
    #[serde(default)]
    pub metadata: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GooglePersonSnapshot {
    pub provider: String,
    pub source_url: String,
    pub observed_at_utc: u64,
    pub requested_account_id: String,
    pub response_sha256: String,
    pub profile: GooglePublicPerson,
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(8))
        .timeout_read(Duration::from_secs(15))
        .redirects(0)
        .build()
}

fn read_bounded(response: ureq::Response, limit: usize) -> Result<Vec<u8>, String> {
    let mut body = Vec::new();
    response
        .into_reader()
        .take((limit + 1) as u64)
        .read_to_end(&mut body)
        .map_err(|_| "failed to read Google API response")?;
    if body.len() > limit {
        return Err("Google API response exceeded configured size limit".into());
    }
    Ok(body)
}

fn parse_json<T: for<'de> Deserialize<'de>>(
    response: ureq::Response,
    limit: usize,
) -> Result<T, String> {
    let content_type = response.header("Content-Type").unwrap_or("");
    if !content_type
        .to_ascii_lowercase()
        .starts_with("application/json")
    {
        return Err("Google API returned a non-JSON response".into());
    }
    let body = read_bounded(response, limit)?;
    serde_json::from_slice(&body).map_err(|_| "Google API returned invalid JSON".into())
}

fn oauth_error(response: ureq::Response) -> String {
    let status = response.status();
    let body = read_bounded(response, MAX_OAUTH_BODY).unwrap_or_default();
    let code = serde_json::from_slice::<OAuthErrorResponse>(&body)
        .map(|value| value.error)
        .unwrap_or_else(|_| "unclassified_error".to_string());
    format!("Google OAuth returned HTTP {status} ({code})")
}

fn now_utc() -> Result<u64, String> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .map_err(|_| "system clock is before the Unix epoch".into())
}

fn vault_path() -> Result<PathBuf, String> {
    let root = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .ok_or("HOME or XDG_CONFIG_HOME is required for the Google token vault")?;
    let directory = root.join("huntsman-dingo");
    fs::create_dir_all(&directory)
        .map_err(|_| "could not create private Google vault directory")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))
            .map_err(|_| "could not secure Google vault directory permissions")?;
    }
    Ok(directory.join("google-vault.json"))
}

fn passphrase() -> Result<String, String> {
    let value = std::env::var("HUNTSMAN_GOOGLE_VAULT_PASSPHRASE")
        .map_err(|_| "set HUNTSMAN_GOOGLE_VAULT_PASSPHRASE using a hidden terminal prompt")?;
    if value.len() < 12 || value.len() > 4096 || value.chars().any(char::is_control) {
        return Err("Google vault passphrase must be 12..=4096 printable bytes".into());
    }
    Ok(value)
}

fn derive_key(password: &str, salt: &[u8]) -> [u8; 32] {
    let mut key = [0_u8; 32];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        NonZeroU32::new(PBKDF2_ITERATIONS).unwrap_or(NonZeroU32::MIN),
        salt,
        password.as_bytes(),
        &mut key,
    );
    key
}

fn seal_vault(vault: &TokenVault, password: &str) -> Result<VaultEnvelope, String> {
    let rng = SystemRandom::new();
    let mut salt = [0_u8; 16];
    let mut nonce_bytes = [0_u8; 12];
    rng.fill(&mut salt)
        .map_err(|_| "secure random generation failed")?;
    rng.fill(&mut nonce_bytes)
        .map_err(|_| "secure random generation failed")?;

    let key_bytes = derive_key(password, &salt);
    let key = UnboundKey::new(&AES_256_GCM, &key_bytes)
        .map_err(|_| "could not initialise Google vault encryption")?;
    let sealing_key = LessSafeKey::new(key);
    let nonce = Nonce::assume_unique_for_key(nonce_bytes);
    let mut plaintext =
        serde_json::to_vec(vault).map_err(|_| "could not serialize Google credentials")?;
    sealing_key
        .seal_in_place_append_tag(nonce, Aad::from(VAULT_AAD), &mut plaintext)
        .map_err(|_| "could not encrypt Google credentials")?;

    Ok(VaultEnvelope {
        version: VAULT_VERSION,
        salt: URL_SAFE_NO_PAD.encode(salt),
        nonce: URL_SAFE_NO_PAD.encode(nonce_bytes),
        ciphertext: URL_SAFE_NO_PAD.encode(plaintext),
    })
}

fn open_vault(envelope: VaultEnvelope, password: &str) -> Result<TokenVault, String> {
    if envelope.version != VAULT_VERSION {
        return Err("unsupported Google vault format version".into());
    }
    let salt = URL_SAFE_NO_PAD
        .decode(envelope.salt)
        .map_err(|_| "invalid Google vault salt")?;
    let nonce_bytes = URL_SAFE_NO_PAD
        .decode(envelope.nonce)
        .map_err(|_| "invalid Google vault nonce")?;
    let mut ciphertext = URL_SAFE_NO_PAD
        .decode(envelope.ciphertext)
        .map_err(|_| "invalid Google vault ciphertext")?;
    if salt.len() != 16 || nonce_bytes.len() != 12 || ciphertext.len() > MAX_OAUTH_BODY {
        return Err("Google vault envelope failed validation".into());
    }
    let key_bytes = derive_key(password, &salt);
    let key = UnboundKey::new(&AES_256_GCM, &key_bytes)
        .map_err(|_| "could not initialise Google vault decryption")?;
    let opening_key = LessSafeKey::new(key);
    let mut nonce = [0_u8; 12];
    nonce.copy_from_slice(&nonce_bytes);
    let plaintext = opening_key
        .open_in_place(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(VAULT_AAD),
            &mut ciphertext,
        )
        .map_err(
            |_| "Google vault authentication failed; check the passphrase or file integrity",
        )?;
    serde_json::from_slice(plaintext)
        .map_err(|_| "decrypted Google vault data was invalid".to_string())
}

fn save_vault(vault: &TokenVault, password: &str) -> Result<(), String> {
    let path = vault_path()?;
    let envelope = seal_vault(vault, password)?;
    let bytes = serde_json::to_vec(&envelope).map_err(|_| "could not serialize Google vault")?;
    let temporary = path.with_extension("json.tmp");
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&temporary)
        .map_err(|_| "could not create encrypted Google vault")?;
    file.write_all(&bytes)
        .map_err(|_| "could not write encrypted Google vault")?;
    file.sync_all()
        .map_err(|_| "could not sync encrypted Google vault")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&temporary, fs::Permissions::from_mode(0o600))
            .map_err(|_| "could not secure Google vault file permissions")?;
    }
    fs::rename(&temporary, &path).map_err(|_| "could not atomically install Google vault")?;
    Ok(())
}

fn load_vault(password: &str) -> Result<TokenVault, String> {
    let path = vault_path()?;
    let metadata =
        fs::metadata(&path).map_err(|_| "Google vault not found; authorize Drive first")?;
    if metadata.len() > MAX_OAUTH_BODY as u64 {
        return Err("Google vault exceeds configured size limit".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o077 != 0 {
            return Err(
                "Google vault permissions are too broad; set the vault file to mode 0600".into(),
            );
        }
    }
    let file = File::open(path).map_err(|_| "could not open Google vault")?;
    let mut bytes = Vec::new();
    file.take((MAX_OAUTH_BODY + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| "could not read Google vault")?;
    if bytes.len() > MAX_OAUTH_BODY {
        return Err("Google vault exceeds configured size limit".into());
    }
    let envelope: VaultEnvelope =
        serde_json::from_slice(&bytes).map_err(|_| "Google vault format is invalid")?;
    open_vault(envelope, password)
}

fn device_code(
    client_id: &str,
    client_secret: Option<&str>,
) -> Result<DeviceCodeResponse, String> {
    if client_id.is_empty() || client_id.len() > 512 || client_id.chars().any(char::is_control) {
        return Err("Google OAuth client ID is invalid".into());
    }
    if client_secret.is_some_and(|secret| {
        secret.is_empty() || secret.len() > 1024 || secret.chars().any(char::is_control)
    }) {
        return Err("Google OAuth client secret is invalid".into());
    }
    let mut form = vec![
        ("client_id", client_id),
        (
            "scope",
            "openid email profile https://www.googleapis.com/auth/drive.file",
        ),
    ];
    if let Some(secret) = client_secret {
        form.push(("client_secret", secret));
    }
    match agent().post(DEVICE_CODE_URL).send_form(&form) {
        Ok(response) => parse_json(response, MAX_OAUTH_BODY),
        Err(ureq::Error::Status(_, response)) => Err(oauth_error(response)),
        Err(_) => Err("Google device authorization request failed".into()),
    }
}

fn poll_device_token(
    client_id: &str,
    client_secret: Option<&str>,
    device: &DeviceCodeResponse,
) -> Result<OAuthTokenResponse, String> {
    if device.device_code.is_empty()
        || device.user_code.is_empty()
        || !device.verification_url.starts_with("https://")
        || device.expires_in == 0
        || device.expires_in > 3600
    {
        return Err("Google returned an invalid device authorization response".into());
    }

    println!("Authorize Huntsman-Dingo in your browser:");
    println!("{}", device.verification_url);
    println!("Enter code: {}", device.user_code);
    println!("Waiting for Google account consent...");

    let deadline = Instant::now() + Duration::from_secs(device.expires_in);
    let mut interval = device.interval.clamp(5, 60);
    while Instant::now() < deadline {
        thread::sleep(Duration::from_secs(interval));
        let mut form = vec![
            ("client_id", client_id),
            ("device_code", device.device_code.as_str()),
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
        ];
        if let Some(secret) = client_secret {
            form.push(("client_secret", secret));
        }
        match agent().post(TOKEN_URL).send_form(&form) {
            Ok(response) => {
                let token: OAuthTokenResponse = parse_json(response, MAX_OAUTH_BODY)?;
                if token.token_type.as_deref() != Some("Bearer") || token.access_token.is_empty() {
                    return Err("Google returned an invalid token response".into());
                }
                let scopes = token.scope.as_deref().unwrap_or("");
                if !scopes
                    .split_whitespace()
                    .any(|scope| scope == DRIVE_FILE_SCOPE)
                {
                    return Err("Google consent did not grant the required drive.file scope".into());
                }
                if token.refresh_token.as_deref().unwrap_or("").is_empty() {
                    return Err("Google did not issue a refresh token; re-authorize with offline access if supported".into());
                }
                return Ok(token);
            }
            Err(ureq::Error::Status(400 | 403 | 428, response)) => {
                let body = read_bounded(response, MAX_OAUTH_BODY).unwrap_or_default();
                let error = serde_json::from_slice::<OAuthErrorResponse>(&body)
                    .map(|value| value.error)
                    .unwrap_or_default();
                match error.as_str() {
                    "authorization_pending" => continue,
                    "slow_down" => {
                        interval = interval.saturating_add(5).min(60);
                        continue;
                    }
                    "access_denied" => return Err("Google account authorization was denied".into()),
                    "expired_token" => return Err("Google device authorization expired".into()),
                    _ => return Err("Google device authorization failed".into()),
                }
            }
            Err(_) => return Err("Google token polling request failed".into()),
        }
    }
    Err("Google device authorization timed out".into())
}

pub fn authorize_drive(client_id: &str, client_secret: Option<&str>) -> Result<(), String> {
    let password = passphrase()?;
    let device = device_code(client_id, client_secret)?;
    let token = poll_device_token(client_id, client_secret, &device)?;
    let scopes = token
        .scope
        .unwrap_or_else(|| DRIVE_FILE_SCOPE.to_string())
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    let vault = TokenVault {
        client_id: client_id.to_owned(),
        client_secret: client_secret.map(str::to_owned),
        refresh_token: token.refresh_token.unwrap_or_default(),
        scopes,
    };
    save_vault(&vault, &password)?;
    println!("Encrypted Google Drive authorization stored in the private Huntsman-Dingo vault.");
    Ok(())
}

fn refresh_access_token(vault: &mut TokenVault) -> Result<String, String> {
    if !vault.scopes.iter().any(|scope| scope == DRIVE_FILE_SCOPE) {
        return Err("stored Google grant does not include drive.file".into());
    }
    let mut form = vec![
        ("client_id", vault.client_id.as_str()),
        ("refresh_token", vault.refresh_token.as_str()),
        ("grant_type", "refresh_token"),
    ];
    if let Some(secret) = vault.client_secret.as_deref() {
        form.push(("client_secret", secret));
    }
    let token: OAuthTokenResponse = match agent().post(TOKEN_URL).send_form(&form) {
        Ok(response) => parse_json(response, MAX_OAUTH_BODY)?,
        Err(ureq::Error::Status(_, response)) => return Err(oauth_error(response)),
        Err(_) => return Err("Google token refresh request failed".into()),
    };
    if token.token_type.as_deref() != Some("Bearer") || token.access_token.is_empty() {
        return Err("Google returned an invalid refreshed access token".into());
    }
    if let Some(refresh_token) = token.refresh_token {
        if !refresh_token.is_empty() {
            vault.refresh_token = refresh_token;
            save_vault(vault, &passphrase()?)?;
        }
    }
    Ok(token.access_token)
}

fn user_profile(access_token: &str) -> Option<GoogleAccountProfile> {
    let response = agent()
        .get(USERINFO_URL)
        .set("Authorization", &format!("Bearer {access_token}"))
        .call()
        .ok()?;
    parse_json(response, MAX_OAUTH_BODY).ok()
}

fn encode_form_component(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => {
                encoded.push(char::from(byte));
            }
            b' ' => encoded.push('+'),
            _ => {
                use std::fmt::Write as _;
                let _ = write!(encoded, "%{byte:02X}");
            }
        }
    }
    encoded
}

fn encode_query(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(key, value)| {
            format!(
                "{}={}",
                encode_form_component(key),
                encode_form_component(value)
            )
        })
        .collect::<Vec<_>>()
        .join("&")
}

pub fn list_drive_files() -> Result<GoogleDriveSnapshot, String> {
    let password = passphrase()?;
    let mut vault = load_vault(&password)?;
    let access_token = refresh_access_token(&mut vault)?;
    let account = user_profile(&access_token);

    let fields = "nextPageToken,files(id,name,mimeType,modifiedTime,webViewLink,size)";
    let mut page_token = String::new();
    let mut files = Vec::new();
    let mut raw_responses = Vec::new();
    let mut page_count = 0;
    let mut truncated = false;

    for page in 0..MAX_DRIVE_PAGES {
        let mut params = vec![
            ("pageSize", "100"),
            ("spaces", "drive"),
            ("q", "trashed = false"),
            ("fields", fields),
        ];
        if !page_token.is_empty() {
            params.push(("pageToken", page_token.as_str()));
        }
        let query = encode_query(&params);
        let url = format!("{DRIVE_FILES_URL}?{query}");
        let response = match agent()
            .get(&url)
            .set("Authorization", &format!("Bearer {access_token}"))
            .call()
        {
            Ok(response) => response,
            Err(ureq::Error::Status(status, _)) => {
                return Err(format!("Google Drive API returned HTTP {status}"));
            }
            Err(_) => return Err("Google Drive API request failed".into()),
        };
        if !response
            .header("Content-Type")
            .unwrap_or("")
            .to_ascii_lowercase()
            .starts_with("application/json")
        {
            return Err("Google Drive API returned a non-JSON response".into());
        }
        let body = read_bounded(response, MAX_DRIVE_BODY)?;
        raw_responses.extend_from_slice(&(body.len() as u64).to_be_bytes());
        raw_responses.extend_from_slice(&body);
        let result: DriveListResponse =
            serde_json::from_slice(&body).map_err(|_| "Google Drive API returned invalid JSON")?;
        page_count += 1;
        files.extend(result.files);
        let has_next_page = result.next_page_token.is_some();
        if files.len() >= MAX_DRIVE_FILES {
            files.truncate(MAX_DRIVE_FILES);
            truncated = has_next_page;
            break;
        }
        match result.next_page_token {
            Some(next) if next.len() <= 4096 && page + 1 < MAX_DRIVE_PAGES => {
                page_token = next;
            }
            Some(next) if next.len() > 4096 => {
                return Err("Google Drive API returned an oversized page token".into());
            }
            Some(_) => {
                truncated = true;
                break;
            }
            None => break,
        }
    }

    let response_sha256 = digest::digest(&digest::SHA256, &raw_responses);
    Ok(GoogleDriveSnapshot {
        provider: "Google Drive API v3".into(),
        source_url: DRIVE_FILES_URL.into(),
        observed_at_utc: now_utc()?,
        authorized_scope: DRIVE_FILE_SCOPE.into(),
        account,
        page_count,
        truncated,
        response_sha256: response_sha256
            .as_ref()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
        files,
    })
}

fn validate_google_account_id(account_id: &str) -> Result<(), &'static str> {
    if account_id.is_empty()
        || account_id.len() > 64
        || !account_id.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err("Google account ID must contain 1..=64 decimal digits");
    }
    Ok(())
}

/// Retrieve only public profile data for a Google Account ID using the
/// documented People API people.get method. Private fields are not requested
/// through privileged scopes and may be omitted by Google.
pub fn lookup_public_google_account(
    account_id: &str,
    api_key: Option<&str>,
) -> Result<GooglePersonSnapshot, String> {
    validate_google_account_id(account_id).map_err(str::to_owned)?;
    let source_url = format!("https://people.googleapis.com/v1/people/{account_id}");
    let fields = "names,emailAddresses,metadata";
    let mut params = vec![("personFields", fields)];
    if let Some(key) = api_key {
        if key.is_empty() || key.len() > 512 || key.chars().any(char::is_control) {
            return Err("GOOGLE_API_KEY is invalid".into());
        }
        params.push(("key", key));
    }
    let url = format!("{source_url}?{}", encode_query(&params));
    let response = match agent().get(&url).call() {
        Ok(response) => response,
        Err(ureq::Error::Status(status, _)) => {
            return Err(format!("Google People API returned HTTP {status}"));
        }
        Err(_) => return Err("Google People API request failed".into()),
    };
    if !response
        .header("Content-Type")
        .unwrap_or("")
        .to_ascii_lowercase()
        .starts_with("application/json")
    {
        return Err("Google People API returned a non-JSON response".into());
    }
    let body = read_bounded(response, MAX_OAUTH_BODY)?;
    let response_sha256 = digest::digest(&digest::SHA256, &body);
    let profile: GooglePublicPerson = serde_json::from_slice(&body)
        .map_err(|_| "Google People API returned invalid profile JSON")?;
    if profile.resource_name != format!("people/{account_id}") {
        return Err("Google People API returned a mismatched account resource".into());
    }
    Ok(GooglePersonSnapshot {
        provider: "Google People API v1".into(),
        source_url,
        observed_at_utc: now_utc()?,
        requested_account_id: account_id.to_owned(),
        response_sha256: response_sha256
            .as_ref()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
        profile,
    })
}

pub fn capability_report() -> serde_json::Value {
    serde_json::json!({
        "google_drive": {
            "status": "implemented",
            "authorization": "user-consented OAuth device flow",
            "scope": DRIVE_FILE_SCOPE,
            "coverage": "only files created by or explicitly opened/shared with Huntsman-Dingo"
        },
        "gmail": {
            "status": "blocked_for_device_flow",
            "reason": "Google's documented device flow does not allow Gmail API scopes; Gmail read scopes are restricted and require a separately reviewed supported authorization design."
        },
        "gaia_id": {
            "status": "documented_public_profile_lookup",
            "api": "Google People API v1 people.get",
            "endpoint": "https://people.googleapis.com/v1/people/{account_id}",
            "authorization": "No OAuth authorization required for public profile data",
            "limits": "Only public profile fields are returned; private fields remain access-controlled and may be absent."
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drive_file_scope_is_the_only_drive_data_scope() {
        assert_eq!(
            DRIVE_FILE_SCOPE,
            "https://www.googleapis.com/auth/drive.file"
        );
        assert!(!DRIVE_FILE_SCOPE.contains("readonly"));
        assert!(!DRIVE_FILE_SCOPE.ends_with("/drive"));
    }

    #[test]
    fn drive_query_is_encoded_and_trashed_files_are_excluded() {
        let query = encode_query(&[
            ("q", "trashed = false"),
            ("fields", "files(id,name)"),
            ("pageSize", "100"),
        ]);
        assert!(query.contains("q=trashed+%3D+false"));
        assert!(query.contains("fields=files%28id%2Cname%29"));
        assert!(query.contains("pageSize=100"));
    }

    #[test]
    fn drive_response_parses_selected_metadata_only() -> Result<(), Box<dyn std::error::Error>> {
        let input = br#"{
            "files": [{
                "id": "file-123",
                "name": "report.pdf",
                "mimeType": "application/pdf",
                "modifiedTime": "2026-12-26T00:00:00Z",
                "webViewLink": "https://drive.google.com/file/d/file-123/view",
                "size": "1024"
            }]
        }"#;
        let response: DriveListResponse = serde_json::from_slice(input)?;
        assert_eq!(response.files.len(), 1);
        assert_eq!(response.files[0].name.as_deref(), Some("report.pdf"));
        assert_eq!(response.files[0].size.as_deref(), Some("1024"));
        Ok(())
    }

    #[test]
    fn validates_numeric_google_account_ids() {
        assert!(validate_google_account_id("12345678901234567890").is_ok());
        assert!(validate_google_account_id("").is_err());
        assert!(validate_google_account_id("abc123").is_err());
        assert!(validate_google_account_id("123/456").is_err());
        assert!(validate_google_account_id(&"1".repeat(65)).is_err());
    }

    #[test]
    fn parses_documented_public_people_profile() -> Result<(), Box<dyn std::error::Error>> {
        let input = br#"{
            "resourceName": "people/12345678901234567890",
            "names": [{"displayName": "Example Person"}],
            "emailAddresses": [{"value": "public@example.org", "type": "home"}],
            "metadata": {"sources": [{"type": "PROFILE", "id": "12345678901234567890"}]}
        }"#;
        let profile: GooglePublicPerson = serde_json::from_slice(input)?;
        assert_eq!(profile.resource_name, "people/12345678901234567890");
        assert_eq!(
            profile.names[0].display_name.as_deref(),
            Some("Example Person")
        );
        assert_eq!(profile.email_addresses[0].value, "public@example.org");
        Ok(())
    }

    #[test]
    fn vault_round_trip_and_authentication() -> Result<(), Box<dyn std::error::Error>> {
        let vault = TokenVault {
            client_id: "client-id".into(),
            client_secret: None,
            refresh_token: "refresh-token-secret".into(),
            scopes: vec![DRIVE_FILE_SCOPE.into()],
        };
        let envelope = seal_vault(&vault, "correct horse battery staple")?;
        let decrypted = open_vault(envelope, "correct horse battery staple")?;
        assert_eq!(decrypted.refresh_token, "refresh-token-secret");
        assert!(
            open_vault(
                seal_vault(&vault, "correct horse battery staple")?,
                "incorrect password"
            )
            .is_err()
        );
        Ok(())
    }
}
