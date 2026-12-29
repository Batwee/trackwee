//! Connexion Spotify « apportez votre propre API » (BYO) en **lecture seule**.
//!
//! Implémente le flux *Authorization Code avec PKCE* sans secret côté client :
//! l'utilisateur fournit son propre *Client ID* (et éventuellement son *Client
//! Secret* pour un client confidentiel). Aucun secret n'est codé en dur dans le
//! binaire ; les jetons sont gérés par la couche qui appelle ce module.
//!
//! Portée strictement limitée à la lecture des playlists :
//! `playlist-read-private playlist-read-collaborative`. Ce module ne modifie
//! jamais le compte et ne lit aucun flux audio.

use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use crate::error::{Error, Result};

/// Point d'entrée d'autorisation OAuth Spotify.
pub const AUTHORIZE_ENDPOINT: &str = "https://accounts.spotify.com/authorize";
/// Point d'échange / rafraîchissement des jetons.
pub const TOKEN_ENDPOINT: &str = "https://accounts.spotify.com/api/token";
/// URI de redirection locale à déclarer dans le tableau de bord Spotify.
pub const REDIRECT_URI: &str = "http://127.0.0.1:8888/callback";
/// Hôte et port d'écoute du serveur de rappel local.
pub const REDIRECT_HOST: &str = "127.0.0.1";
pub const REDIRECT_PORT: u16 = 8888;
/// Portées demandées : lecture des playlists (privées et collaboratives).
pub const SCOPES: &str = "playlist-read-private playlist-read-collaborative";

const USER_AGENT: &str = "trackwee/0.2 (+https://github.com/Batwee/trackwee)";

/// Paire PKCE (`code_verifier` / `code_challenge`).
#[derive(Debug, Clone)]
pub struct Pkce {
    pub verifier: String,
    pub challenge: String,
}

/// Jetons renvoyés par le point d'échange / rafraîchissement.
#[derive(Debug, Clone)]
pub struct TokenSet {
    pub access_token: String,
    /// Present au premier échange ; Spotify peut aussi le faire tourner au
    /// rafraîchissement. `None` signifie « conserver le jeton existant ».
    pub refresh_token: Option<String>,
    /// Horodatage Unix d'expiration (avec marge de sécurité).
    pub expires_at: u64,
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: u64,
}

/// Génère une paire PKCE (`S256`).
pub fn generate_pkce() -> Pkce {
    let verifier = random_urlsafe(64);
    let challenge = code_challenge(&verifier);
    Pkce { verifier, challenge }
}

/// Valeur `state` aléatoire (protection CSRF).
pub fn new_state() -> String {
    random_urlsafe(24)
}

/// URL d'autorisation à ouvrir dans le navigateur.
pub fn authorize_url(client_id: &str, pkce: &Pkce, state: &str) -> String {
    format!(
        "{AUTHORIZE_ENDPOINT}?response_type=code&client_id={}&redirect_uri={}&scope={}\
         &code_challenge_method=S256&code_challenge={}&state={}",
        url_encode(client_id),
        url_encode(REDIRECT_URI),
        url_encode(SCOPES),
        pkce.challenge,
        url_encode(state),
    )
}

/// Attend le retour du navigateur sur le serveur de rappel local et renvoie le
/// `code` d'autorisation.
///
/// Le port [`REDIRECT_PORT`] doit être libre : la redirection déclarée dans le
/// tableau de bord Spotify pointe obligatoirement vers cette adresse locale.
pub async fn await_redirect(
    expected_state: &str,
    timeout: Duration,
    cancel: &CancellationToken,
) -> Result<String> {
    let listener = TcpListener::bind((REDIRECT_HOST, REDIRECT_PORT))
        .await
        .map_err(|error| {
            Error::OAuth(format!(
                "impossible d'écouter sur {REDIRECT_HOST}:{REDIRECT_PORT} ({error})"
            ))
        })?;

    let accepted = tokio::select! {
        _ = cancel.cancelled() => return Err(Error::Cancelled),
        result = tokio::time::timeout(timeout, listener.accept()) => result,
    };
    let (mut socket, _) = accepted
        .map_err(|_| Error::OAuth("délai d'attente de l'autorisation dépassé".to_string()))?
        .map_err(|error| Error::OAuth(error.to_string()))?;

    let mut buffer = vec![0u8; 8192];
    let read = socket.read(&mut buffer).await.unwrap_or(0);
    let request = String::from_utf8_lossy(&buffer[..read]);
    let request_line = request.lines().next().unwrap_or_default();
    let query = request_line
        .split_whitespace()
        .nth(1)
        .and_then(|target| target.split_once('?').map(|(_, query)| query.to_string()))
        .unwrap_or_default();
    let params = parse_query(&query);

    let body = "<!doctype html><html><head><meta charset=\"utf-8\"><title>TrackWee</title></head>\
        <body style=\"font-family:sans-serif;background:#0a0a0a;color:#fff;padding:48px;text-align:center\">\
        <h2>TrackWee</h2><p>Autorisation reçue. Vous pouvez fermer cet onglet et revenir à l'application.</p>\
        </body></html>";
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\n\
         Content-Length: {}\r\n\r\n{}",
        body.len(),
        body
    );
    let _ = socket.write_all(response.as_bytes()).await;
    let _ = socket.shutdown().await;

    if let Some(error) = params.get("error") {
        return Err(Error::OAuth(format!("autorisation refusée ({error})")));
    }
    if let Some(state) = params.get("state") {
        if state != expected_state {
            return Err(Error::OAuth("valeur `state` invalide (CSRF)".to_string()));
        }
    }
    params
        .get("code")
        .cloned()
        .ok_or_else(|| Error::OAuth("code d'autorisation absent".to_string()))
}

/// Échange un `code` d'autorisation contre un jeu de jetons.
pub async fn exchange_code(
    http: &reqwest::Client,
    client_id: &str,
    client_secret: Option<&str>,
    code: &str,
    verifier: &str,
) -> Result<TokenSet> {
    let secret = normalize_secret(client_secret);
    let mut form: Vec<(&str, &str)> = vec![
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", REDIRECT_URI),
        ("code_verifier", verifier),
    ];
    if secret.is_none() {
        form.push(("client_id", client_id));
    }
    let mut request = http.post(TOKEN_ENDPOINT).form(&form);
    if let Some(secret) = secret {
        request = request.basic_auth(client_id, Some(secret));
    }
    parse_token_response(request.send().await?).await
}

/// Rafraîchit un jeton d'accès à partir du `refresh_token`.
pub async fn refresh_access_token(
    http: &reqwest::Client,
    client_id: &str,
    client_secret: Option<&str>,
    refresh_token: &str,
) -> Result<TokenSet> {
    let secret = normalize_secret(client_secret);
    let mut form: Vec<(&str, &str)> = vec![
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh_token),
    ];
    if secret.is_none() {
        form.push(("client_id", client_id));
    }
    let mut request = http.post(TOKEN_ENDPOINT).form(&form);
    if let Some(secret) = secret {
        request = request.basic_auth(client_id, Some(secret));
    }
    parse_token_response(request.send().await?).await
}

/// Client HTTP partagé (User-Agent sobre, délais bornés).
pub fn http_client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(30))
        .connect_timeout(Duration::from_secs(10))
        .build()?)
}

async fn parse_token_response(response: reqwest::Response) -> Result<TokenSet> {
    if !response.status().is_success() {
        return Err(Error::TokenEndpoint {
            status: response.status().as_u16(),
        });
    }
    let token: TokenResponse = response.json().await?;
    Ok(TokenSet {
        access_token: token.access_token,
        refresh_token: token.refresh_token,
        // Marge de sécurité : n'utilise pas un jeton sur le point d'expirer.
        expires_at: unix_now() + token.expires_in.saturating_sub(60),
    })
}

/// `None` lorsqu'aucun secret exploitable n'est fourni (client public PKCE).
fn normalize_secret(secret: Option<&str>) -> Option<&str> {
    secret.map(str::trim).filter(|value| !value.is_empty())
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// Chaîne aléatoire sûre dans l'alphabet réservé aux URL (`[A-Za-z0-9-._~]`).
fn random_urlsafe(len: usize) -> String {
    use ring::rand::{SecureRandom, SystemRandom};

    const ALPHABET: &[u8] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~";
    let mut bytes = vec![0u8; len];
    // Un échec de la source aléatoire est exceptionnel : on retombe alors sur
    // une dérivation déterministe horodatée, suffisante pour ne jamais paniquer.
    if SystemRandom::new().fill(&mut bytes).is_err() {
        let seed = unix_now();
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte = (seed.wrapping_mul(index as u64 + 2654435761) & 0xFF) as u8;
        }
    }
    bytes
        .iter()
        .map(|byte| ALPHABET[*byte as usize % ALPHABET.len()] as char)
        .collect()
}

/// `code_challenge` = base64url(SHA-256(verifier)), sans remplissage.
fn code_challenge(verifier: &str) -> String {
    use ring::digest::{digest, SHA256};

    base64url_nopad(digest(&SHA256, verifier.as_bytes()).as_ref())
}

/// Encodage base64url sans remplissage (`+`→`-`, `/`→`_`, pas de `=`).
fn base64url_nopad(bytes: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity((bytes.len() + 2) / 3 * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let packed = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[((packed >> 18) & 0x3F) as usize] as char);
        out.push(ALPHABET[((packed >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[((packed >> 6) & 0x3F) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[(packed & 0x3F) as usize] as char);
        }
    }
    out
}

/// Encodage `application/x-www-form-urlencoded` des composants de requête.
fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn parse_query(query: &str) -> HashMap<String, String> {
    let mut params = HashMap::new();
    for pair in query.split('&') {
        if let Some((key, value)) = pair.split_once('=') {
            params.insert(key.to_string(), percent_decode(value));
        }
    }
    params
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).unwrap_or("");
                match u8::from_str_radix(hex, 16) {
                    Ok(byte) => {
                        out.push(byte);
                        index += 3;
                    }
                    Err(_) => {
                        out.push(bytes[index]);
                        index += 1;
                    }
                }
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_challenge_matches_rfc_vector() {
        // Vecteur de la RFC 7636 (annexe B).
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            code_challenge(verifier),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn base64url_has_no_padding() {
        assert_eq!(base64url_nopad(b"f"), "Zg");
        assert_eq!(base64url_nopad(b"fo"), "Zm8");
        assert_eq!(base64url_nopad(b"foo"), "Zm9v");
        assert!(!base64url_nopad(b"f").contains('='));
    }

    #[test]
    fn authorize_url_encodes_redirect_uri() {
        let pkce = generate_pkce();
        let url = authorize_url("mon-client", &pkce, "etat");
        assert!(url.contains("response_type=code"));
        assert!(url.contains("code_challenge_method=S256"));
        assert!(url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A8888%2Fcallback"));
        assert!(url.contains(&format!("code_challenge={}", pkce.challenge)));
    }

    #[test]
    fn query_parsing_decodes_percent_and_plus() {
        let params = parse_query("code=abc%2Fdef&state=etat+test");
        assert_eq!(params.get("code").map(String::as_str), Some("abc/def"));
        assert_eq!(params.get("state").map(String::as_str), Some("etat test"));
    }

    #[test]
    fn random_values_use_the_url_safe_alphabet() {
        let value = random_urlsafe(64);
        assert_eq!(value.chars().count(), 64);
        assert!(value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-._~".contains(c)));
    }
}
