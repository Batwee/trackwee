//! Réglages persistants de l'interface.
//!
//! Le fichier est écrit dans le dossier de configuration natif fourni par
//! `directories` : Windows `%APPDATA%\batwee\trackwee\config`, macOS
//! `~/Library/Application Support/io.batwee.trackwee` et Linux `~/.config/trackwee`
//! (ou `$XDG_CONFIG_HOME`). Comme ce sont des réglages d'utilisateur — et non un
//! cache jetable — ils ne sont pas rangés dans le dossier de cache.
//!
//! Lecture et écriture sont « au mieux » : un fichier absent ou illisible fait
//! repartir des valeurs par défaut, et une écriture impossible ne doit jamais
//! interrompre l'application.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::i18n::Lang;
use trackwee::config::OutputFormat;

/// Playlist YouTube sauvegardée par l'utilisateur (lien + activation).
///
/// YouTube Sync n'a pas de compte à interroger : chaque playlist est retenue
/// par son lien, et son dossier est associé via le registre de synchronisation
/// (clé = identifiant de playlist). Le lien est conservé pour re-résoudre la
/// playlist à tout moment (vérification des nouveautés).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct YouTubeSavedPlaylist {
    /// Identifiant de playlist YouTube (paramètre `list=…`).
    pub id: String,
    /// Lien d'origine, tel que sauvegardé par l'utilisateur.
    pub url: String,
    /// Dernier nom résolu (via yt-dlp) ; vide tant que la playlist n'a pas été
    /// vérifiée.
    #[serde(default)]
    pub name: String,
    /// Synchronisation d'arrière-plan activée pour cette playlist.
    #[serde(default)]
    pub activated: bool,
}

/// Réglages que l'utilisateur retrouve d'un lancement à l'autre.
///
/// Tous les champs sont optionnels : un champ absent du fichier conserve la
/// valeur par défaut de l'application.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Dossier de sortie retenu.
    pub out_dir: Option<String>,
    /// Format audio retenu.
    pub format: Option<OutputFormat>,
    /// Nombre de pistes traitées simultanément.
    pub concurrency: Option<u32>,
    /// Langue choisie ; langue du système au premier lancement.
    pub lang: Option<Lang>,
    /// Spotify Sync — identifiant d'application (BYO API), saisi par l'utilisateur.
    pub spotify_client_id: Option<String>,
    /// Spotify Sync — secret d'application optionnel (client confidentiel PKCE).
    /// Stocké localement en clair : l'utilisateur reste maître de sa machine.
    pub spotify_client_secret: Option<String>,
    /// Spotify Sync — jeton de rafraîchissement OAuth, conservé pour ne pas
    /// redemander l'autorisation à chaque lancement. Révoqué à la déconnexion.
    pub spotify_refresh_token: Option<String>,
    /// Spotify Sync — jeton d'accès courant, conservé pour reprendre la session
    /// au lancement suivant sans nouvel échange OAuth.
    pub spotify_access_token: Option<String>,
    /// Spotify Sync — horodatage Unix d'expiration du jeton d'accès.
    pub spotify_token_expires_at: Option<u64>,
    /// Spotify Sync — horodatage Unix d'entrée du premier identifiant
    /// d'application : sert au compte à rebours de validité (180 jours).
    pub spotify_api_created_at: Option<u64>,
    /// Spotify Sync — identifiant d'application auquel se rapporte
    /// `spotify_api_created_at` (le compteur repart si l'identifiant change).
    pub spotify_api_client_id: Option<String>,
    /// Spotify Sync — identifiants des playlists dont la synchronisation
    /// d'arrière-plan a été activée. Restaurés au lancement : une fois la liste
    /// du compte rechargée, leur statut « synchronisée » réapparaît.
    pub spotify_sync_activated: Option<Vec<String>>,
    /// YouTube Sync — playlists sauvegardées par leur lien, avec leur état
    /// d'activation de synchronisation d'arrière-plan.
    pub youtube_sync_playlists: Option<Vec<YouTubeSavedPlaylist>>,
    /// Version (deux composantes, ex. « 1.3 ») d'une release GitHub déjà
    /// ignorée par l'utilisateur : la bannière de mise à jour ne réapparaîtra
    /// que pour une version strictement plus récente.
    pub latest_release_dismissed: Option<String>,
}

impl Settings {
    /// Charge les réglages enregistrés ; valeurs par défaut si le fichier est
    /// absent, illisible ou invalide.
    pub fn load() -> Self {
        settings_path()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default()
    }

    /// Enregistre les réglages (écriture « au mieux », jamais bloquante).
    ///
    /// Le fichier peut contenir des jetons OAuth : sur les systèmes Unix ses
    /// droits sont restreints au propriétaire (`0600`), et son dossier à `0700`.
    pub fn save(&self) {
        let Some(path) = settings_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            if std::fs::create_dir_all(parent).is_err() {
                return;
            }
            restrict_permissions(parent, 0o700);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            if std::fs::write(&path, json).is_ok() {
                restrict_permissions(&path, 0o600);
            }
        }
    }
}

/// Restreint les droits d'un chemin à son propriétaire (Unix uniquement).
///
/// Sans effet ailleurs : Windows et macOS utilisent d'autres mécanismes
/// (ACL, trousseau) qui ne se pilotent pas par ces bits de permission.
fn restrict_permissions(path: &std::path::Path, mode: u32) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
    }
}

/// `…/config/settings.json` dans l'emplacement natif de la plateforme.
fn settings_path() -> Option<PathBuf> {
    directories::ProjectDirs::from("io", "batwee", "trackwee")
        .map(|dirs| dirs.config_dir().join("settings.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let settings = Settings {
            out_dir: Some("/tmp/out".to_string()),
            format: Some(OutputFormat::Flac),
            concurrency: Some(4),
            lang: Some(Lang::Es),
            spotify_client_id: Some("client".to_string()),
            spotify_client_secret: Some("secret".to_string()),
            spotify_refresh_token: Some("refresh".to_string()),
            spotify_access_token: Some("access".to_string()),
            spotify_token_expires_at: Some(1_700_000_000),
            spotify_api_created_at: Some(1_690_000_000),
            spotify_api_client_id: Some("client".to_string()),
            spotify_sync_activated: Some(vec!["playlist-a".to_string(), "playlist-b".to_string()]),
            youtube_sync_playlists: Some(vec![YouTubeSavedPlaylist {
                id: "PL123".to_string(),
                url: "https://www.youtube.com/playlist?list=PL123".to_string(),
                name: "Ma playlist".to_string(),
                activated: true,
            }]),
            latest_release_dismissed: Some("1.3".to_string()),
        };
        let raw = serde_json::to_string(&settings).expect("sérialisation");
        let parsed: Settings = serde_json::from_str(&raw).expect("désérialisation");
        assert_eq!(parsed.out_dir.as_deref(), Some("/tmp/out"));
        assert_eq!(parsed.format, Some(OutputFormat::Flac));
        assert_eq!(parsed.concurrency, Some(4));
        assert_eq!(parsed.lang, Some(Lang::Es));
        assert_eq!(parsed.spotify_client_id.as_deref(), Some("client"));
        assert_eq!(parsed.spotify_client_secret.as_deref(), Some("secret"));
        assert_eq!(parsed.spotify_refresh_token.as_deref(), Some("refresh"));
        assert_eq!(parsed.spotify_access_token.as_deref(), Some("access"));
        assert_eq!(parsed.spotify_token_expires_at, Some(1_700_000_000));
        assert_eq!(parsed.spotify_api_created_at, Some(1_690_000_000));
        assert_eq!(parsed.spotify_api_client_id.as_deref(), Some("client"));
        assert_eq!(
            parsed.spotify_sync_activated.as_deref(),
            Some(["playlist-a".to_string(), "playlist-b".to_string()].as_slice())
        );
        let youtube = parsed
            .youtube_sync_playlists
            .as_deref()
            .expect("playlists YouTube");
        assert_eq!(youtube.len(), 1);
        assert_eq!(youtube[0].id, "PL123");
        assert_eq!(youtube[0].name, "Ma playlist");
        assert!(youtube[0].activated);
        assert_eq!(parsed.latest_release_dismissed.as_deref(), Some("1.3"));
    }

    #[test]
    fn missing_fields_keep_defaults() {
        let empty: Settings = serde_json::from_str("{}").expect("objet vide");
        assert!(empty.out_dir.is_none() && empty.format.is_none());
        assert!(empty.latest_release_dismissed.is_none());
    }

    /// Un fichier écrit par une version plus récente (champ inconnu) reste
    /// lisible : la migration est douce, aucune fonctionnalité ne casse.
    #[test]
    fn unknown_fields_are_ignored() {
        let raw = r#"{"out_dir":"/tmp/out","future_option":42}"#;
        let parsed: Settings = serde_json::from_str(raw).expect("champ inconnu toléré");
        assert_eq!(parsed.out_dir.as_deref(), Some("/tmp/out"));
    }
}
