//! Lecture des métadonnées de playlist via l'API officielle Spotify.
//!
//! - **Nominal** : *Client Credentials* sur `api.spotify.com` (données
//!   complètes : artistes, album, durée, ISRC, pochette).
//! - **Fallback** : si aucun identifiant n'est configuré, la page publique
//!   `open.spotify.com` est analysée (balises Open Graph + `__NEXT_DATA__`).
//!   Le rendu étant majoritairement côté client, ce repli ne garantit ni la
//!   liste complète des pistes ni leur exhaustivité : à utiliser en dépannage.
//!
//! Aucun contournement de DRM : ce module ne lit que des métadonnées.

use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use tokio::sync::Mutex;

use crate::config::Credentials;
use crate::error::{Error, Result};
use crate::models::{Playlist, Track};

pub const TOKEN_ENDPOINT: &str = "https://accounts.spotify.com/api/token";
pub const API_BASE: &str = "https://api.spotify.com/v1";
pub const WEB_BASE: &str = "https://open.spotify.com/playlist";
const USER_AGENT: &str = "trackwee/0.1 (+https://github.com/Batwee/trackwee)";

/// Extrait l'identifiant de playlist d'une URL, d'une URI ou d'un identifiant brut.
pub fn extract_playlist_id(input: &str) -> Result<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(Error::InvalidPlaylistReference(input.to_string()));
    }

    // URI Spotify : spotify:playlist:<id>
    if let Some(rest) = trimmed.strip_prefix("spotify:") {
        let mut parts = rest.split(':');
        let kind = parts.next().unwrap_or_default();
        let id = parts.next().unwrap_or_default();
        if kind.eq_ignore_ascii_case("playlist") && is_playlist_id(id) {
            return Ok(id.to_string());
        }
        return Err(Error::InvalidPlaylistReference(input.to_string()));
    }

    // Identifiant brut (colonne « copier l'identifiant »).
    if !trimmed.contains('/') {
        let candidate = trimmed.split(['?', '#']).next().unwrap_or(trimmed);
        return if is_playlist_id(candidate) {
            Ok(candidate.to_string())
        } else {
            Err(Error::InvalidPlaylistReference(input.to_string()))
        };
    }

    let without_query = trimmed.split(['?', '#']).next().unwrap_or(trimmed);
    let segments: Vec<&str> = without_query.split('/').filter(|s| !s.is_empty()).collect();
    for (index, segment) in segments.iter().enumerate() {
        // Gère `open.spotify.com/intl-fr/playlist/<id>` et `/embed/playlist/<id>`.
        if segment.eq_ignore_ascii_case("playlist") {
            if let Some(id) = segments.get(index + 1) {
                if is_playlist_id(id) {
                    return Ok((*id).to_string());
                }
            }
        }
    }
    Err(Error::InvalidPlaylistReference(input.to_string()))
}

fn is_playlist_id(id: &str) -> bool {
    id.len() == 22 && id.chars().all(|c| c.is_ascii_alphanumeric())
}

/// Jeton d'accès mis en cache en mémoire et, au mieux, sur disque.
#[derive(Debug, Clone)]
struct CachedToken {
    value: String,
    expires_at: u64,
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    access_token: String,
    expires_in: u64,
}

#[derive(Debug, Deserialize)]
struct SpotifyImage {
    url: String,
}

#[derive(Debug, Deserialize)]
struct SpotifyOwner {
    display_name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SpotifyArtist {
    name: String,
}

#[derive(Debug, Deserialize)]
struct SpotifyAlbum {
    name: String,
    #[serde(default)]
    release_date: Option<String>,
    #[serde(default)]
    images: Vec<SpotifyImage>,
}

#[derive(Debug, Deserialize)]
struct SpotifyExternalIds {
    #[serde(default)]
    isrc: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SpotifyTrack {
    #[serde(default)]
    id: Option<String>,
    name: String,
    #[serde(default)]
    duration_ms: u64,
    #[serde(default)]
    track_number: Option<u32>,
    #[serde(default)]
    disc_number: Option<u32>,
    #[serde(default)]
    artists: Vec<SpotifyArtist>,
    #[serde(default)]
    album: Option<SpotifyAlbum>,
    #[serde(default)]
    external_ids: Option<SpotifyExternalIds>,
}

#[derive(Debug, Deserialize)]
struct PlaylistEntry {
    /// Objet piste depuis l'API de février 2026 (champ renommé `track` → `item`).
    #[serde(default)]
    item: Option<SpotifyTrack>,
    /// Ancien nom du champ, conservé comme **booléen** par la nouvelle API : on
    /// désérialise donc sans hypothèse de type et on ne retient que les objets.
    #[serde(default)]
    track: Option<serde_json::Value>,
    #[serde(default)]
    is_local: bool,
}

impl PlaylistEntry {
    /// Objet piste, quelle que soit la version de l'API (`item` ou `track`).
    fn track_object(self) -> Option<SpotifyTrack> {
        if let Some(track) = self.item {
            return Some(track);
        }
        match self.track {
            Some(value) if value.is_object() => serde_json::from_value(value).ok(),
            _ => None,
        }
    }
}

#[derive(Debug, Deserialize)]
struct PagingTracks {
    #[serde(default)]
    items: Vec<PlaylistEntry>,
    #[serde(default)]
    next: Option<String>,
}

/// Compteur de pistes d'une playlist renvoyé par `/me/playlists`.
#[derive(Debug, Deserialize, Default)]
struct TrackTotal {
    #[serde(default)]
    total: u32,
}

/// Entrée de la page `/me/playlists` (playlist de l'utilisateur connecté).
#[derive(Debug, Deserialize)]
struct UserPlaylistItem {
    id: String,
    name: String,
    #[serde(default)]
    owner: Option<SpotifyOwner>,
    #[serde(default)]
    collaborative: bool,
    /// Compteur de pistes : `tracks` avant 2026, renommé `items` depuis.
    #[serde(default)]
    tracks: Option<TrackTotal>,
    #[serde(default)]
    items: Option<TrackTotal>,
}

#[derive(Debug, Deserialize)]
struct PlaylistsPage {
    #[serde(default)]
    items: Vec<UserPlaylistItem>,
    #[serde(default)]
    next: Option<String>,
}

/// Résumé d'une playlist du compte (lecture seule, sans les pistes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserPlaylistInfo {
    pub id: String,
    pub name: String,
    pub owner: Option<String>,
    /// Nombre de titres déclaré par l'API (inclut les pistes locales/indisponibles).
    pub track_count: u32,
    pub collaborative: bool,
}

#[derive(Debug, Deserialize)]
struct SpotifyPlaylist {
    id: String,
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    owner: Option<SpotifyOwner>,
    #[serde(default)]
    images: Vec<SpotifyImage>,
    /// Première page de pistes, sous `tracks` avant 2026.
    #[serde(default)]
    tracks: Option<PagingTracks>,
    /// Même page, renommée `items` par l'API depuis février 2026.
    #[serde(default)]
    items: Option<PagingTracks>,
}

/// Client Spotify (Client Credentials, sans inscription utilisateur).
pub struct SpotifyClient {
    http: reqwest::Client,
    credentials: Option<Credentials>,
    /// Jeton OAuth utilisateur (PKCE) : court-circuite l'authentification
    /// Client Credentials et donne accès aux playlists du compte (`/me/...`).
    user_token: Option<String>,
    token: Mutex<Option<CachedToken>>,
}

impl SpotifyClient {
    /// Client authentifié, capable d'utiliser le repli HTML si besoin.
    pub fn new(credentials: Option<Credentials>) -> Result<Self> {
        Ok(Self {
            http: Self::build_http()?,
            credentials,
            user_token: None,
            token: Mutex::new(None),
        })
    }

    /// Client utilisant un jeton d'accès OAuth (flux PKCE) déjà obtenu.
    ///
    /// Le jeton est fourni tel quel (l'appelant gère son rafraîchissement) :
    /// il n'est jamais persisté par ce module.
    pub fn with_access_token(access_token: impl Into<String>) -> Result<Self> {
        Ok(Self {
            http: Self::build_http()?,
            credentials: None,
            user_token: Some(access_token.into()),
            token: Mutex::new(None),
        })
    }

    fn build_http() -> Result<reqwest::Client> {
        Ok(reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(10))
            .build()?)
    }

    /// `true` si un jeton utilisateur ou des identifiants permettent d'appeler
    /// l'API officielle.
    pub fn is_authenticated(&self) -> bool {
        self.user_token.is_some() || self.credentials.as_ref().is_some_and(Credentials::is_complete)
    }

    /// Playlists du compte connecté (paginées, lecture seule).
    ///
    /// Nécessite un jeton utilisateur : les identifiants Client Credentials ne
    /// donnent pas accès aux playlists privées d'un compte.
    pub async fn list_user_playlists(&self) -> Result<Vec<UserPlaylistInfo>> {
        if self.user_token.is_none() {
            return Err(Error::MissingCredentials);
        }
        let token = self.access_token().await?;
        let mut next = Some(format!("{API_BASE}/me/playlists?limit=50"));
        let mut playlists = Vec::new();
        while let Some(url) = next {
            let response = self.authorized_get(&url, &token).await?;
            let page: PlaylistsPage = response.json().await?;
            for item in page.items {
                // Compteur lu sous `items` (2026) ou `tracks` (avant).
                let track_count = item.tracks.or(item.items).map(|t| t.total).unwrap_or(0);
                playlists.push(UserPlaylistInfo {
                    id: item.id,
                    name: item.name,
                    owner: item.owner.and_then(|owner| owner.display_name),
                    track_count,
                    collaborative: item.collaborative,
                });
            }
            next = page.next;
        }
        Ok(playlists)
    }

    /// Récupère la playlist, en choisissant automatiquement le mode disponible.
    pub async fn fetch_playlist(&self, reference: &str) -> Result<Playlist> {
        let id = extract_playlist_id(reference)?;
        if self.is_authenticated() {
            self.fetch_via_api(&id).await
        } else {
            self.fetch_public_playlist(&id).await
        }
    }

    /// Chemin nominal : API officielle, paginée.
    pub async fn fetch_via_api(&self, playlist_id: &str) -> Result<Playlist> {
        let token = self.access_token().await?;

        let first_url = format!("{API_BASE}/playlists/{playlist_id}");
        let response = self.authorized_get(&first_url, &token).await?;
        let mut playlist: SpotifyPlaylist = response.json().await?;

        let mut tracks = Vec::new();
        let mut position = 0u32;

        // La première page est embarquée dans la réponse de la playlist
        // (`tracks` avant 2026, `items` depuis) ; les suivantes forment un objet
        // de pagination autonome, d'où deux désérialisations distinctes.
        if let Some(page) = playlist.tracks.take().or_else(|| playlist.items.take()) {
            push_entries(&mut tracks, &mut position, page.items);
            let mut next = page.next;
            while let Some(url) = next {
                let response = self.authorized_get(&url, &token).await?;
                let page: PagingTracks = response.json().await?;
                push_entries(&mut tracks, &mut position, page.items);
                next = page.next;
            }
        }

        if tracks.is_empty() {
            return Err(Error::EmptyPlaylist);
        }

        Ok(Playlist {
            id: playlist.id,
            name: playlist.name,
            description: playlist.description,
            owner: playlist.owner.and_then(|owner| owner.display_name),
            cover_url: playlist.images.into_iter().next().map(|image| image.url),
            declared_track_count: Some(tracks.len() as u32),
            tracks,
        })
    }

    /// Repli public : analyse de la page HTML (Open Graph + `__NEXT_DATA__`).
    pub async fn fetch_public_playlist(&self, playlist_id: &str) -> Result<Playlist> {
        let url = format!("{WEB_BASE}/{playlist_id}");
        let response = self
            .http
            .get(&url)
            .header(reqwest::header::ACCEPT, "text/html")
            .send()
            .await?;

        if !response.status().is_success() {
            return Err(Error::SpotifyApi {
                status: response.status().as_u16(),
            });
        }
        let html = response.text().await?;
        let metadata = parse_public_metadata(&html)
            .ok_or_else(|| Error::PublicMetadataUnavailable(playlist_id.to_string()))?;

        let tracks = parse_next_data_tracks(&html).unwrap_or_default();
        Ok(Playlist {
            id: playlist_id.to_string(),
            name: metadata.title.unwrap_or_else(|| playlist_id.to_string()),
            description: metadata.description.clone(),
            owner: metadata.owner,
            cover_url: metadata.image,
            declared_track_count: metadata
                .track_count
                .or_else(|| (!tracks.is_empty()).then_some(tracks.len() as u32)),
            tracks,
        })
    }

    async fn authorized_get(&self, url: &str, token: &str) -> Result<reqwest::Response> {
        let response = self
            .http
            .get(url)
            .bearer_auth(token)
            .send()
            .await?;
        if !response.status().is_success() {
            return Err(Error::SpotifyApi {
                status: response.status().as_u16(),
            });
        }
        Ok(response)
    }

    /// Jeton Client Credentials, mis en cache jusqu'à 60 s avant expiration.
    ///
    /// Lorsqu'un jeton utilisateur (OAuth PKCE) est présent, il est renvoyé tel
    /// quel : la gestion de son rafraîchissement incombe à l'appelant.
    async fn access_token(&self) -> Result<String> {
        if let Some(token) = &self.user_token {
            return Ok(token.clone());
        }
        let credentials = self
            .credentials
            .as_ref()
            .filter(|c| c.is_complete())
            .ok_or(Error::MissingCredentials)?;

        let mut guard = self.token.lock().await;
        let now = unix_now();
        if let Some(cached) = guard.as_ref() {
            if cached.expires_at > now {
                return Ok(cached.value.clone());
            }
        }
        if let Some(disk) = load_disk_token() {
            if disk.expires_at > now {
                let value = disk.value.clone();
                *guard = Some(disk);
                return Ok(value);
            }
        }

        let response = self
            .http
            .post(TOKEN_ENDPOINT)
            .basic_auth(&credentials.client_id, Some(&credentials.client_secret))
            .form(&[("grant_type", "client_credentials")])
            .send()
            .await?;

        if !response.status().is_success() {
            return Err(Error::TokenEndpoint {
                status: response.status().as_u16(),
            });
        }
        let token: TokenResponse = response.json().await?;
        let cached = CachedToken {
            value: token.access_token,
            // Marge de sécurité : évite d'utiliser un jeton expiré en vol.
            expires_at: now + token.expires_in.saturating_sub(60),
        };
        store_disk_token(&cached);
        let value = cached.value.clone();
        *guard = Some(cached);
        Ok(value)
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn token_cache_path() -> Option<PathBuf> {
    directories::ProjectDirs::from("io", "batwee", "trackwee")
        .map(|dirs| dirs.cache_dir().join("spotify-token.json"))
}

#[derive(serde::Serialize, serde::Deserialize)]
struct DiskToken {
    value: String,
    expires_at: u64,
}

fn load_disk_token() -> Option<CachedToken> {
    let path = token_cache_path()?;
    let raw = std::fs::read_to_string(path).ok()?;
    let token: DiskToken = serde_json::from_str(&raw).ok()?;
    Some(CachedToken {
        value: token.value,
        expires_at: token.expires_at,
    })
}

/// Écriture « au mieux » : un cache inaccessible ne doit pas bloquer l'exécution.
fn store_disk_token(token: &CachedToken) {
    let Some(path) = token_cache_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let payload = DiskToken {
        value: token.value.clone(),
        expires_at: token.expires_at,
    };
    if let Ok(json) = serde_json::to_string(&payload) {
        let _ = std::fs::write(path, json);
    }
}

/// Ajoute les pistes d'une page en conservant la numérotation d'origine (les
/// entrées locales ou supprimées consomment une position sans être ajoutées).
fn push_entries(tracks: &mut Vec<Track>, position: &mut u32, entries: Vec<PlaylistEntry>) {
    for entry in entries {
        *position += 1;
        let is_local = entry.is_local;
        if let Some(track) = entry.track_object() {
            tracks.push(convert_track(track, *position, is_local));
        }
    }
}

fn convert_track(track: SpotifyTrack, position: u32, is_local: bool) -> Track {
    let album = track.album;
    Track {
        position,
        title: track.name,
        artists: track.artists.into_iter().map(|a| a.name).collect(),
        album: album.as_ref().map(|a| a.name.clone()),
        duration_ms: (track.duration_ms > 0).then_some(track.duration_ms),
        isrc: track.external_ids.and_then(|ids| ids.isrc),
        track_number: track.track_number,
        disc_number: track.disc_number,
        release_date: album.as_ref().and_then(|a| a.release_date.clone()),
        cover_url: album
            .as_ref()
            .and_then(|a| a.images.first().map(|image| image.url.clone())),
        source_id: if is_local {
            None
        } else {
            track.id
        },
    }
}

/// Métadonnées publiques extraites du HTML de la page playlist.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PublicPlaylistMetadata {
    pub title: Option<String>,
    pub description: Option<String>,
    pub image: Option<String>,
    pub owner: Option<String>,
    pub track_count: Option<u32>,
}

/// Extrait les balises Open Graph (et déduit le nombre de pistes).
pub fn parse_public_metadata(html: &str) -> Option<PublicPlaylistMetadata> {
    let title = meta_content(html, "og:title");
    let description = meta_content(html, "og:description");
    let image = meta_content(html, "og:image");

    if title.is_none() && description.is_none() && image.is_none() {
        return None;
    }

    let track_count = description.as_deref().and_then(extract_track_count);
    Some(PublicPlaylistMetadata {
        title,
        description,
        image,
        // Le propriétaire n'apparaît pas dans les balises Open Graph.
        owner: None,
        track_count,
    })
}

/// Recherche `<meta property="key" content="…">` (attributs dans n'importe quel ordre).
pub fn meta_content(html: &str, key: &str) -> Option<String> {
    let mut cursor = 0usize;
    while let Some(start) = html[cursor..].find("<meta").map(|i| i + cursor) {
        let end = html[start..]
            .find('>')
            .map(|i| i + start)
            .unwrap_or(html.len());
        let tag = &html[start..end];
        cursor = end.max(start + 5);

        if !tag.contains(key) {
            continue;
        }
        if let Some(value) = attribute(tag, "content") {
            if !value.trim().is_empty() {
                return Some(unescape_html(value.trim()));
            }
        }
        if cursor >= html.len() {
            break;
        }
    }
    None
}

fn attribute(tag: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=");
    let start = tag.find(&needle)? + needle.len();
    let rest = tag[start..].trim_start();
    let quote = rest.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let rest = &rest[1..];
    let end = rest.find(quote)?;
    Some(rest[..end].to_string())
}

fn unescape_html(input: &str) -> String {
    input
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
}

/// Déduit un nombre de pistes d'une description type « 50 songs » / « 50 titres ».
pub fn extract_track_count(description: &str) -> Option<u32> {
    let mut digits = String::new();
    for c in description.chars() {
        if c.is_ascii_digit() {
            digits.push(c);
        } else if !digits.is_empty() {
            let lowered = description.to_lowercase();
            let is_count = lowered.contains("song") || lowered.contains("titre") || lowered.contains("track");
            return if is_count { digits.parse().ok() } else { None };
        }
    }
    None
}

/// Extraire les pistes de la charge `__NEXT_DATA__` (repli, structure non contractuelle).
pub fn parse_next_data_tracks(html: &str) -> Option<Vec<Track>> {
    let marker = "__NEXT_DATA__";
    let marker_index = html.find(marker)?;
    let script_start = html[marker_index..].find('>')? + marker_index + 1;
    let script_end = html[script_start..].find("</script>")? + script_start;
    let json = &html[script_start..script_end];

    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    let mut collected = Vec::new();
    collect_tracks(&value, &mut collected);
    if collected.is_empty() {
        return None;
    }

    // Dédoublonne en conservant l'ordre d'apparition.
    let mut seen = std::collections::HashSet::new();
    let mut tracks: Vec<Track> = Vec::new();
    for mut track in collected {
        let key = format!("{}|{}", track.title.to_lowercase(), track.artist_line().to_lowercase());
        if seen.insert(key) {
            track.position = tracks.len() as u32 + 1;
            tracks.push(track);
        }
    }
    Some(tracks)
}

/// Parcours récursif tolérant : un objet est une piste s'il porte un `name`
/// et soit une durée, soit une liste d'artistes.
fn collect_tracks(value: &serde_json::Value, out: &mut Vec<Track>) {
    match value {
        serde_json::Value::Object(map) => {
            if let Some(track) = track_from_object(map) {
                out.push(track);
            }
            for child in map.values() {
                collect_tracks(child, out);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                collect_tracks(item, out);
            }
        }
        _ => {}
    }
}

fn track_from_object(map: &serde_json::Map<String, serde_json::Value>) -> Option<Track> {
    let name = map.get("name")?.as_str()?.trim();
    if name.is_empty() {
        return None;
    }
    let duration_ms = map
        .get("duration_ms")
        .or_else(|| map.get("duration"))
        .and_then(|v| v.as_u64());
    let artists: Vec<String> = map
        .get("artists")
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    item.get("name")
                        .and_then(|n| n.as_str())
                        .map(str::to_string)
                        .or_else(|| item.as_str().map(str::to_string))
                })
                .collect()
        })
        .unwrap_or_default();

    // Évite de capturer des objets de navigation (playlists, albums sans piste).
    if duration_ms.is_none() && artists.is_empty() {
        return None;
    }

    Some(Track {
        position: 0,
        title: name.to_string(),
        artists,
        duration_ms,
        album: map
            .get("album")
            .or_else(|| map.get("albumOfTrack"))
            .and_then(|album| {
                album
                    .get("name")
                    .and_then(|n| n.as_str())
                    .or_else(|| album.as_str())
            })
            .map(str::to_string),
        source_id: map.get("id").and_then(|v| v.as_str()).map(str::to_string),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_id_from_playlist_urls() {
        let id = "37i9dQZF1DXcBWIGoYBM5M";
        for input in [
            format!("https://open.spotify.com/playlist/{id}"),
            format!("https://open.spotify.com/playlist/{id}?si=abcdef123456"),
            format!("https://open.spotify.com/intl-fr/playlist/{id}"),
            format!("https://open.spotify.com/embed/playlist/{id}"),
            format!("spotify:playlist:{id}"),
            id.to_string(),
            format!("  {id}  "),
            format!("http://localhost:8080/proxy/open.spotify.com/playlist/{id}#frag"),
        ] {
            assert_eq!(extract_playlist_id(&input).unwrap(), id, "entrée: {input}");
        }
    }

    #[test]
    fn rejects_non_playlist_references() {
        for input in [
            "",
            "https://open.spotify.com/album/37i9dQZF1DXcBWIGoYBM5M",
            "https://open.spotify.com/track/37i9dQZF1DXcBWIGoYBM5M",
            "spotify:track:37i9dQZF1DXcBWIGoYBM5M",
            "ceci n'est pas une url",
            "https://open.spotify.com/playlist/trop-court",
        ] {
            assert!(extract_playlist_id(input).is_err(), "entrée: {input}");
        }
    }

    #[test]
    fn parses_open_graph_metadata() {
        let html = r#"
            <html><head>
            <meta property="og:title" content="Mes hits &amp; compagnie">
            <meta content="50 songs · 2 h 45 min" property="og:description">
            <meta property="og:image" content="https://i.scdn.co/image/abc">
            </head></html>
        "#;
        let metadata = parse_public_metadata(html).expect("métadonnées attendues");
        assert_eq!(metadata.title.as_deref(), Some("Mes hits & compagnie"));
        assert_eq!(metadata.image.as_deref(), Some("https://i.scdn.co/image/abc"));
        assert_eq!(metadata.track_count, Some(50));
    }

    #[test]
    fn metadata_absent_when_no_og_tags() {
        assert!(parse_public_metadata("<html><body>rien</body></html>").is_none());
    }

    #[test]
    fn parses_tracks_from_next_data_payload() {
        let html = r#"
            <html><body>
            <script id="__NEXT_DATA__" type="application/json">
            {"props":{"pageProps":{"playlist":{"name":"Ma playlist","tracks":[
              {"name":"Imagine","duration_ms":183000,"artists":[{"name":"John Lennon"}]},
              {"name":"Imagine (Remix)","duration_ms":200000,"artists":[{"name":"John Lennon"}]}
            ]}}}}
            </script></body></html>
        "#;
        let tracks = parse_next_data_tracks(html).expect("pistes attendues");
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].position, 1);
        assert_eq!(tracks[0].title, "Imagine");
        assert_eq!(tracks[0].artists, vec!["John Lennon".to_string()]);
        assert_eq!(tracks[0].duration_ms, Some(183_000));
        assert_eq!(tracks[1].position, 2);
    }

    #[test]
    fn next_data_absent_returns_none() {
        assert!(parse_next_data_tracks("<html></html>").is_none());
    }

    #[test]
    fn track_count_extraction_requires_a_count_word() {
        assert_eq!(extract_track_count("50 songs · 2 h 45 min"), Some(50));
        assert_eq!(extract_track_count("120 titres · 8 h"), Some(120));
        assert_eq!(extract_track_count("2 h 45 min"), None);
    }

    #[test]
    fn anonymous_client_is_not_authenticated() {
        let client = SpotifyClient::new(None).unwrap();
        assert!(!client.is_authenticated());
    }

    #[test]
    fn convert_track_maps_spotify_fields() {
        let spotify_track: SpotifyTrack = serde_json::from_value(serde_json::json!({
            "id": "abc",
            "name": "Éléphant",
            "duration_ms": 210000,
            "track_number": 3,
            "disc_number": 1,
            "artists": [{"name": "Étienne Daho"}],
            "album": {"name": "Pop Satori", "release_date": "1986-04-01", "images": [{"url": "u"}]},
            "external_ids": {"isrc": "FRZ019500123"}
        }))
        .unwrap();

        let track = convert_track(spotify_track, 4, false);
        assert_eq!(track.position, 4);
        assert_eq!(track.title, "Éléphant");
        assert_eq!(track.artists, vec!["Étienne Daho".to_string()]);
        assert_eq!(track.album.as_deref(), Some("Pop Satori"));
        assert_eq!(track.isrc.as_deref(), Some("FRZ019500123"));
        assert_eq!(track.release_date.as_deref(), Some("1986-04-01"));
        assert_eq!(track.cover_url.as_deref(), Some("u"));
    }
}
